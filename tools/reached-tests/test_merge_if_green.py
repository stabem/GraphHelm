"""Drive merge_if_green.py by its command line against a stand-in `gh` and `graphhelm` with fixed answers.

The stand-ins, and git, are on the PATH the tool gets; `origin` is a folder of this test. Nothing reaches GitHub.
"""
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest

NO_WINDOW = subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0
HERE = Path(__file__).resolve().parent
TOOL = HERE / "merge_if_green.py"
CONTEXT = "graphhelm/reached-tests"
REPOSITORY = "example/fixture"
SUBJECT = 'feat: "quoted" & %PATH% é (#7)'
BODY = "first line\n\nsecond: não perde nada \"aqui\"\n- and this\n\nCloses #7\n"
CARD = '{"promise": "p", "scopePaths": ["a.py"], "proof": "t"}'
PULL = ["api", f"repos/{REPOSITORY}/pulls/7"]
# `main` with shorter limits, so a silent `gh` does not cost the real ones.
SHORTER = ("import sys; sys.path.insert(0, sys.argv[1]); import merge_if_green as tool; "
           "tool.READ_SECONDS, tool.MERGE_SECONDS = float(sys.argv[2]), float(sys.argv[3]); "
           "tool.KEEL_SECONDS = float(sys.argv[4]); sys.exit(tool.main(sys.argv[5:]))")

STAND_IN = r'''
import json, os, subprocess, sys, time
from pathlib import Path
here = Path(__file__).resolve().parent
args = sys.argv[1:]
plan = json.loads((here / "plan.json").read_text(encoding="utf-8"))
with (here / "calls.jsonl").open("a", encoding="utf-8") as log:
    log.write(json.dumps(args) + "\n")
act = plan["merge"] if args[0] != "api" else plan["pull" if "/pulls/" in args[1] else "api"]
if act.get("hang"):
    child = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(90)"],
                             creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
    (here / "pids.json").write_text(json.dumps([os.getpid(), child.pid]), encoding="utf-8")
    time.sleep(90)
sys.stdout.buffer.write(act.get("out", "").encode("utf-8"))
sys.stderr.write(act.get("err", ""))
sys.exit(act.get("exit", 0))
'''

KEEL_STAND_IN = r'''
import json, os, subprocess, sys, time
from pathlib import Path
here = Path(__file__).resolve().parent
args = sys.argv[1:]
plan = json.loads((here / "plan.json").read_text(encoding="utf-8"))["keel"]
files = {flag: Path(args[args.index(flag) + 1]).read_text(encoding="utf-8")
         for flag in ("--card", "--body") if flag in args}
log = here / "keel.jsonl"
turn = len(log.read_text(encoding="utf-8").splitlines()) if log.exists() else 0
with log.open("a", encoding="utf-8") as out:
    out.write(json.dumps({"args": args, **files}) + "\n")
act = plan[min(turn, len(plan) - 1)]
if act.get("hang"):
    child = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(90)"],
                             creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
    (here / "pids.json").write_text(json.dumps([os.getpid(), child.pid]), encoding="utf-8")
    time.sleep(90)
head = args[args.index("--diff") + 1].split("..")[1]
sys.stdout.write(act["out"].replace("HEAD_SHA", head))
sys.exit(act.get("exit", 0))
'''

# Windows: a `.cmd` cuts an argument at its first line break, so the stand-in is a real program that
# hands its own command line, untouched, to the script.
FORWARDER = r'''using System;
using System.Diagnostics;
class Gh {
    static int Main() {
        string line = Environment.CommandLine;
        int end = line[0] == '"' ? line.IndexOf('"', 1) + 1 : line.IndexOf(' ');
        var start = new ProcessStartInfo(@"PYTHON", "\"SCRIPT\"" + line.Substring(end));
        start.UseShellExecute = false;
        var child = Process.Start(start);
        child.WaitForExit();
        return child.ExitCode;
    }
}
'''


def git(folder, *args):
    env = {name: value for name, value in os.environ.items() if not name.startswith("GIT_")}
    return subprocess.run(["git", "-C", str(folder), "-c", "user.name=t", "-c", "user.email=t@example.invalid",
                           "-c", "core.autocrlf=false", *args], env=env, check=True, capture_output=True,
                          text=True, timeout=60, creationflags=NO_WINDOW).stdout.strip()


def commit(folder, files):
    for name, text in files.items():
        (folder / name).parent.mkdir(parents=True, exist_ok=True)
        (folder / name).write_text(text, encoding="utf-8")
    git(folder, "add", "-A")
    git(folder, "commit", "-q", "-m", "c")
    return git(folder, "rev-parse", "HEAD")


def repository(root):
    """An origin whose `main` moved on after the branch, and a clone that does not hold the pull request."""
    global CLONE, TIP, DOCS, SHA, API, MERGE, OPEN, GIT_FOLDER, MOVES
    GIT_FOLDER = Path(shutil.which("git")).parent
    if os.name == "nt":  # Git's `cmd` launcher sets up its own PATH; the programs beside it need more than one folder
        GIT_FOLDER = Path(git(root, "--exec-path")).parents[2] / "cmd"
    origin, work, CLONE = root / "origin", root / "work", root / "clone"
    origin.mkdir()
    git(origin, "init", "-q", "--bare", "-b", "main")
    git(root, "clone", "-q", str(origin), str(work))
    git(work, "checkout", "-q", "-b", "main")
    commit(work, {"a.py": "x = 1\n" * 10, "n.md": "words\n"})
    git(work, "push", "-q", "origin", "main")
    git(root, "clone", "-q", str(origin), str(CLONE))
    git(work, "checkout", "-q", "-b", "issue-5-x")
    DOCS = commit(work, {"README.md": "words\n" * 20})
    SHA = commit(work, {"a.py": "x = 2\n" * 20, ".graphhelm/cards/issue-5.json": CARD})
    MOVES = {}  # heads that owe a card with 5 changed lines or fewer, each cut from the first commit of `main`

    def move(*args, edit=None, content="x = 1\n" * 9 + "x = 2\n", executable=None):
        """One git command, then maybe other bytes in `edit`, then maybe the executable bit on `executable`."""
        if args:
            git(work, *args)
        if edit:
            (work / edit).write_text(content, encoding="utf-8")  # as `commit` wrote the base
            git(work, "add", edit)
        if executable:  # after the last `git add`, which could read the mode back from the disk
            git(work, "update-index", "--chmod=+x", executable)
        git(work, "commit", "-q", "-m", "a move")
        return git(work, "rev-parse", "HEAD")

    for name, change in {
            "a pure rename": {"args": ("mv", "a.py", "c.py")},
            "a rename into docs": {"args": ("mv", "a.py", "a.md")},
            "a rename with one changed line": {"args": ("mv", "a.py", "c.py"), "edit": "c.py"},
            "a mode change": {"executable": "a.py"},
            "a mode change with one changed line": {"edit": "a.py", "executable": "a.py"},
            "a mode change of a doc": {"executable": "n.md"},
            "an empty new file": {"edit": "empty.py", "content": ""},
            "a binary file": {"edit": "blob.bin", "content": "\0\1"},
            "a doc renamed to a doc": {"args": ("mv", "n.md", "m.md")},
            "a doc edit beside a pure rename": {"args": ("mv", "a.py", "c.py"), "edit": "n.md",
                                                "content": "other words\n"}}.items():
        git(work, "checkout", "-qf", "--detach", "main")
        MOVES[name] = move(*change.pop("args", ()), **change)
    git(work, "checkout", "-qf", "issue-5-x")
    git(work, "merge", "-q", "-s", "ours", "-m", "keep the other heads reachable", *MOVES.values())
    git(work, "push", "-q", "origin", "HEAD:refs/pull/7/head")
    git(work, "checkout", "-q", "main")
    TIP = commit(work, {"b.py": "y = 1\n"})
    git(work, "push", "-q", "origin", "main")
    API = ["api", f"repos/{REPOSITORY}/commits/{SHA}/statuses?per_page=100"]
    MERGE = ["pr", "merge", "7", "-R", REPOSITORY, "--squash", "--match-head-commit", SHA,
             "--subject", SUBJECT, "--body", BODY]
    # An open pull request carries a commit id too (GitHub's test merge); only `merged` says it landed.
    OPEN = pull(False, merged_at=None, merged_by=None, merge_commit_sha="d" * 40,
                head={"sha": SHA, "ref": "issue-5-x"}, base={"ref": "main"}, body="the pull request body é\n")


def stand_in(name, text):
    script = BIN / f"stand_in_{name}.py"
    script.write_text(text, encoding="utf-8")
    if os.name == "nt":
        source = BIN / f"{name}.cs"
        source.write_text(FORWARDER.replace("PYTHON", Path(sys.executable).as_posix())
                          .replace("SCRIPT", script.as_posix()), encoding="utf-8")
        compiler = Path(os.environ["WINDIR"], "Microsoft.NET", "Framework64", "v4.0.30319", "csc.exe")
        subprocess.run([str(compiler), "/nologo", f"/out:{BIN / name}.exe", str(source)], check=True,
                       capture_output=True, timeout=120, creationflags=NO_WINDOW)
    else:
        (BIN / name).write_text(f'#!/bin/sh\nexec "{sys.executable}" "{script}" "$@"\n', encoding="utf-8")
        (BIN / name).chmod(0o755)


def setUpModule():
    global BIN
    folder = tempfile.TemporaryDirectory(prefix="merge if green gh ", ignore_cleanup_errors=True)
    unittest.addModuleCleanup(folder.cleanup)
    root = Path(folder.name).resolve()
    BIN = root / "bin"
    BIN.mkdir()
    stand_in("gh", STAND_IN)
    stand_in("graphhelm", KEEL_STAND_IN)
    if os.name != "nt":
        (BIN / "git").symlink_to(shutil.which("git"))
    repository(root)


def marks(*rows):
    """GitHub's answer for a commit: (state, context) rows, newest first."""
    return {"out": json.dumps([{"state": state, "context": context, "description": "x"} for state, context in rows])}


def pull(merged, **fields):
    """GitHub's answer for the pull request."""
    return {"out": json.dumps({"merged": merged, **fields})}


def answer(code=0, findings=(), **data):
    """What `graphhelm keel check` says; HEAD_SHA becomes the head it was asked about."""
    return {"exit": code, "out": json.dumps({"ok": code == 0, "diagnostics": [], "data": {
        "findings": list(findings), "refused": code == 2, "recommendation": {"head": "HEAD_SHA"}, **data}})}


PASS = answer()
NO_CARD_IN_BODY = {"exit": 3, "out": json.dumps({"ok": False, "diagnostics": [
    {"path": "/card", "message": "markdown card lacks scopePaths"}]})}


def alive(pid):
    if os.name != "nt":
        try:
            os.kill(pid, 0)  # succeeds too on an ended process that nobody has reaped
        except ProcessLookupError:
            return False
        try:
            status = Path(f"/proc/{pid}/status").read_text(encoding="utf-8", errors="replace")
        except (FileNotFoundError, ProcessLookupError):
            return not Path("/proc/self").exists()  # no /proc: the signal's answer stands
        return "\nState:\tZ" not in status
    import ctypes
    kernel = ctypes.windll.kernel32
    handle = kernel.OpenProcess(0x00100000, False, pid)  # SYNCHRONIZE
    if not handle:
        return False
    running = kernel.WaitForSingleObject(handle, 0) == 0x102  # WAIT_TIMEOUT
    kernel.CloseHandle(handle)
    return running


class Merge(unittest.TestCase):
    def merge(self, api, merge=None, arguments=None, limits=None, installed=True, pull_request=None,
              killed=False, keel=(PASS,), head=None):
        """Run the tool once; return (the finished process, the stand-in's calls).

        `killed`: end the tool itself while the stand-in holds the merge call.
        """
        pull_request, head = pull_request or OPEN, head or SHA
        for name in ("calls.jsonl", "keel.jsonl", "pids.json"):
            (BIN / name).unlink(missing_ok=True)
        (BIN / "plan.json").write_text(
            json.dumps({"api": api, "pull": pull_request, "merge": merge or {}, "keel": keel}), encoding="utf-8")
        with tempfile.TemporaryDirectory(prefix="merge if green run ") as temp:
            empty, scratch = Path(temp) / "empty", Path(temp) / "scratch"
            empty.mkdir()
            scratch.mkdir()
            path = str(BIN if installed else empty)
            if os.name == "nt":  # `taskkill`, which stops a silent gh, is found on PATH
                path += os.pathsep + str(Path(os.environ["SystemRoot"], "System32"))
                if installed:  # git's own folder holds no gh and no graphhelm
                    path += os.pathsep + str(GIT_FOLDER)
            found = shutil.which("gh", path=path)
            self.assertEqual(Path(found).parent if found else None, BIN if installed else None,
                             "only the stand-in may answer")
            env = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
            env = dict(env, PATH=path, TMP=str(scratch), TEMP=str(scratch), TMPDIR=str(scratch))
            env.pop("PYTHONIOENCODING", None)
            command = ([sys.executable, str(TOOL)] if limits is None
                       else [sys.executable, "-c", SHORTER, str(HERE), *map(str, [*limits, 60][:3])])
            arguments = arguments or ["7", head, "--subject", SUBJECT, "--body", BODY, "--github", REPOSITORY]
            run = self.killed_while_merging if killed else subprocess.run
            done = run([*command, *arguments], cwd=CLONE, env=env, capture_output=True, text=True,
                       errors="replace", stdin=subprocess.DEVNULL, timeout=80, creationflags=NO_WINDOW)
            self.assertEqual(list(scratch.iterdir()), [], "nothing is left behind")
        keel_log = BIN / "keel.jsonl"
        self.checked = ([json.loads(line) for line in keel_log.read_text(encoding="utf-8").splitlines()]
                        if keel_log.exists() else [])
        log = BIN / "calls.jsonl"
        calls = log.read_text(encoding="utf-8").splitlines() if log.exists() else []
        return done, [json.loads(line) for line in calls]

    def killed_while_merging(self, command, *, timeout, cwd, env, stdin, creationflags, **captured):
        """`subprocess.run`, except that the tool is killed once the merge call is running."""
        # A file, not a pipe: the stand-in outlives the tool and may hold a pipe open.
        with tempfile.TemporaryFile() as err:
            tool = subprocess.Popen(command, cwd=cwd, env=env, stdin=stdin, stdout=subprocess.DEVNULL,
                                    stderr=err, creationflags=NO_WINDOW)
            try:
                deadline = time.monotonic() + timeout
                while not (BIN / "pids.json").exists() and time.monotonic() < deadline:
                    time.sleep(0.1)
                time.sleep(0.5)  # the file is written whole before the stand-in sleeps
            finally:
                tool.kill()
                tool.wait(timeout=30)
            for pid in json.loads((BIN / "pids.json").read_text(encoding="utf-8")):
                try:
                    os.kill(pid, signal.SIGTERM)  # the stand-in and its child, started by this test
                except OSError:
                    pass  # already ended
            self.assert_stopped()
            # On Windows the forwarder holds the tool's temporary files until it has ended too.
            scratch = Path(env["TMP"])
            deadline = time.monotonic() + 10
            while any(scratch.iterdir()) and time.monotonic() < deadline:
                time.sleep(0.1)
            err.seek(0)
            return subprocess.CompletedProcess(command, tool.returncode, "", err.read().decode("utf-8", "replace"))

    def assert_stopped(self):
        pids = json.loads((BIN / "pids.json").read_text(encoding="utf-8"))
        deadline = time.monotonic() + 10
        while any(map(alive, pids)) and time.monotonic() < deadline:
            time.sleep(0.1)
        self.assertEqual([pid for pid in pids if alive(pid)], [], "the stand-in and its child are gone")

    def test_a_green_mark_merges_that_commit_once(self):
        rows = {"a run's success": marks(("success", CONTEXT)),
                "an owner override above a failure": {"out": json.dumps(
                    [{"state": "success", "context": CONTEXT, "description": "owner override: flaky disk"},
                     {"state": "failure", "context": CONTEXT, "description": "failed: x"}])}}
        for name, api in rows.items():
            with self.subTest(name):
                done, calls = self.merge(api, merge={"out": "✓ Squashed and merged — é\n"})
                self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
                self.assertEqual(calls, [API, PULL, MERGE])
                self.assertIn("Squashed and merged", done.stdout)
                [checked] = self.checked
                self.assertEqual(checked["args"][:6],
                                 ["--json", "keel", "check", "--diff", f"{TIP}..{SHA}", "--card"])
                self.assertEqual(checked["--card"], "the pull request body é\n")
                self.assertEqual(checked["--body"], "the pull request body é\n")
        for command in (("status", "--porcelain"), ("for-each-ref", "refs/pull")):
            self.assertEqual(git(CLONE, *command), "", "the checkout and its refs are as they were")

    def test_a_blocking_finding_refuses_and_names_the_rule_and_the_path(self):
        refused = answer(2, findings=[
            {"rule": "keel.scope.path_outside_card", "path": "a.py", "detail": "outside", "blocking": True},
            {"rule": "keel.surface.signal", "path": "z", "detail": "d", "blocking": False}])
        done, calls = self.merge(marks(("success", CONTEXT)), keel=[refused])
        self.assertEqual((done.returncode, calls), (1, [API, PULL]), done.stdout + done.stderr)
        self.assertIn("keel.scope.path_outside_card a.py: outside", done.stderr)
        self.assertNotIn("keel.surface.signal", done.stderr)

    def test_a_check_that_gave_no_pass_refuses(self):
        rows = {"not JSON": {"out": "panic", "exit": 101},
                "input error": {"exit": 3, "out": json.dumps({"diagnostics": [{"path": "/diff", "message": "no"}]})},
                "exit 2 and no finding": answer(2),
                "exit 0 but refused": answer(refused=True),
                "exit 0 and nothing else": {"out": "{}"},
                "another head": answer(recommendation={"head": "f" * 40})}
        for name, said in rows.items():
            with self.subTest(name):
                done, calls = self.merge(marks(("success", CONTEXT)), keel=[said])
                self.assertEqual((done.returncode, calls), (1, [API, PULL]), done.stdout + done.stderr)
                self.assertIn(f"run `graphhelm --json keel check --diff {TIP}..{SHA}", done.stderr)
        with self.subTest("a head origin does not hold"):
            done, calls = self.merge(marks(("success", CONTEXT)), head="0" * 40)
            self.assertEqual((done.returncode, self.checked), (1, []), done.stdout + done.stderr)
            self.assertNotIn("pr", [call[0] for call in calls])
            self.assertIn("00000000 is not in pull request 7 at origin: name the head it has now", done.stderr)
        with self.subTest("graphhelm is missing"):
            program = BIN / ("graphhelm.exe" if os.name == "nt" else "graphhelm")
            aside = program.rename(BIN / "aside")
            try:
                done, calls = self.merge(marks(("success", CONTEXT)))
            finally:
                aside.rename(program)
            self.assertEqual((done.returncode, calls), (1, [API, PULL]), done.stdout + done.stderr)
            self.assertIn("graphhelm was not found on PATH; install it (INSTALL.md)", done.stderr)
        with self.subTest("the check never answers"):
            done, calls = self.merge(marks(("success", CONTEXT)), keel=[{"hang": True}], limits=(30, 30, 10))
            self.assertEqual((done.returncode, calls), (1, [API, PULL]), done.stdout + done.stderr)
            self.assertIn("no answer within 10 seconds: run this again", done.stderr)
            self.assert_stopped()

    def test_where_the_card_comes_from(self):
        green = marks(("success", CONTEXT))
        with self.subTest("a docs change needs no card"):
            done, _ = self.merge(green, head=DOCS)
            self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
            [checked] = self.checked
            self.assertNotIn("--card", checked["args"])
            self.assertIn("--body", checked["args"])
        with self.subTest("the committed card when the body holds none"):
            done, calls = self.merge(green, keel=[NO_CARD_IN_BODY, PASS])
            self.assertEqual((done.returncode, calls), (0, [API, PULL, MERGE]), done.stdout + done.stderr)
            self.assertEqual(self.checked[1]["--card"], CARD)
        with self.subTest("no card anywhere"):
            other = json.loads(OPEN["out"])
            other["head"]["ref"] = "issue-9-none"
            done, calls = self.merge(green, keel=[NO_CARD_IN_BODY], pull_request={"out": json.dumps(other)})
            self.assertEqual((done.returncode, calls), (1, [API, PULL]), done.stdout + done.stderr)
            self.assertIn("no card", done.stderr)

    def test_a_change_that_lines_do_not_show_still_owes_a_card(self):
        for name, head in MOVES.items():
            with self.subTest(name):
                done, _ = self.merge(marks(("success", CONTEXT)), head=head)
                self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
                [checked] = self.checked
                self.assertEqual("--card" in checked["args"], name != "a doc renamed to a doc", checked["args"])

    def test_a_passing_check_says_what_it_judged(self):
        green = marks(("success", CONTEXT))
        rows = {"a card in the body": ({}, "3 file(s) changed, card: the pull request body"),
                "the committed card": ({"keel": [NO_CARD_IN_BODY, PASS]},
                                       "3 file(s) changed, card: .graphhelm/cards/issue-5.json"),
                "none owed": ({"head": DOCS}, "1 file(s) changed, card: none owed")}
        for name, (given, said) in rows.items():
            with self.subTest(name):
                done, _ = self.merge(green, **given)
                head = given.get("head", SHA)
                self.assertIn(f"keel check passed on {head[:8]}: {said}.", done.stderr)

    def test_a_card_that_cannot_be_read_is_reported_and_never_replaced(self):
        unreadable = {"exit": 3, "out": json.dumps({"ok": False, "diagnostics": [
            {"code": "keel.card.list_unreadable", "path": "/card", "message": "`Scope:` line cannot be read"}]})}
        short = {"exit": 3, "out": json.dumps({"ok": False, "diagnostics": [
            {"path": "/proof", "message": "document is below the minimum length"}]})}
        for said, shown in ((unreadable, "/card: `Scope:` line cannot be read"),
                            (short, "/proof: document is below the minimum length")):
            with self.subTest(shown):
                done, calls = self.merge(marks(("success", CONTEXT)), keel=[said, PASS])
                self.assertEqual((done.returncode, calls), (1, [API, PULL]), done.stdout + done.stderr)
                self.assertEqual(len(self.checked), 1, "the committed card must not stand in")
                self.assertIn(shown, done.stderr)

    def test_any_other_mark_makes_no_merge_call_and_names_the_state(self):
        rows = {"failure": (marks(("failure", CONTEXT)), "failure"),
                "error": (marks(("error", CONTEXT)), "error"),
                "pending": (marks(("pending", CONTEXT)), "pending"),
                "no mark": (marks(), "no mark"),
                "green under another name": (marks(("success", CONTEXT + "-x"), ("success", "ci")), "no mark"),
                "older success below a newer failure": (marks(("failure", CONTEXT), ("success", CONTEXT)),
                                                        "failure")}
        for name, (api, state) in rows.items():
            with self.subTest(name):
                done, calls = self.merge(api)
                self.assertEqual(done.returncode, 1, done.stdout + done.stderr)
                self.assertEqual(calls, [API, PULL])
                self.assertIn(f"not merged: {SHA[:8]} has {state}", done.stderr)
                if state == "error":
                    for part in ("3 attempts", "judging code changes", "pr_mark.py --pr 7"):
                        self.assertIn(part, done.stderr)

    def test_an_already_merged_pull_request_is_not_merged_by_this_run(self):
        merged = pull(True, merged_at="2026-01-02T03:04:05Z", merged_by={"login": "someone"},
                      merge_commit_sha="c" * 40, head={"sha": "b" * 40})
        for name, api in {"green": marks(("success", CONTEXT)), "no mark": marks()}.items():
            with self.subTest(name):
                done, calls = self.merge(api, pull_request=merged)
                self.assertEqual(done.returncode, 4, done.stdout + done.stderr)
                self.assertEqual(calls, [API, PULL])
                for part in ("already merged", "by someone", "2026-01-02T03:04:05Z", "commit cccccccc",
                             "head bbbbbbbb", "This run merged nothing"):
                    self.assertIn(part, done.stderr)

    def test_after_a_merge_call_that_ended_0_only_ghs_own_word_says_nothing_was_merged(self):
        rows = {"already merged": ("! Pull request example/fixture#7 was already merged", 4),
                "gh says nothing": ("", 0),
                "another line": ("warning: a newer gh is available", 0)}
        for name, (line, code) in rows.items():
            with self.subTest(name):
                done, calls = self.merge(marks(("success", CONTEXT)), merge={"err": line + "\n"})
                self.assertEqual((done.returncode, calls), (code, [API, PULL, MERGE]), done.stdout + done.stderr)
                self.assertIn(line, done.stderr)
                self.assertEqual("gh accepted the merge" in done.stdout, code == 0, done.stdout)
                if code:
                    self.assertIn("This run merged nothing", done.stderr)
                    self.assertIn("your own identity line", done.stderr)
                    self.assertNotIn("dddddddd", done.stderr)  # the open pull request's test merge

    def test_an_unreadable_answer_makes_no_merge_call(self):
        rows = {"not JSON": {"out": "<html>502</html>"},
                "JSON of another shape": {"out": '{"message": "Not Found"}'},
                "a row with no state": {"out": json.dumps([{"context": CONTEXT}])},
                "gh fails": {"exit": 1, "err": "HTTP 502\n", **marks(("success", CONTEXT))}}
        pulls = {"pull request: gh fails": {"exit": 1, "err": "HTTP 502\n", **pull(False)},
                 "pull request: no `merged` field": {"out": '{"message": "Not Found"}'}}
        for name, answer in pulls.items():
            with self.subTest(name):
                done, calls = self.merge(marks(("success", CONTEXT)), pull_request=answer)
                self.assertEqual((done.returncode, calls), (1, [API, PULL]), done.stdout + done.stderr)
                self.assertIn("could not be read", done.stderr)
        for name, api in rows.items():
            with self.subTest(name):
                done, calls = self.merge(api)
                self.assertEqual(done.returncode, 1, done.stdout + done.stderr)
                self.assertEqual(calls, [API])
                self.assertIn("could not be read", done.stderr)
        with self.subTest("gh is missing"):
            done, calls = self.merge(marks(("success", CONTEXT)), installed=False)
            self.assertEqual((done.returncode, calls), (1, []), done.stdout + done.stderr)
            self.assertIn("gh was not found", done.stderr)
        with self.subTest("gh never answers"):
            began = time.monotonic()
            done, calls = self.merge({"hang": True}, limits=(8, 30))
            self.assertLess(time.monotonic() - began, 60)
            self.assertEqual((done.returncode, calls), (1, [API]), done.stdout + done.stderr)
            self.assertIn("no answer in 8 seconds", done.stderr)
            self.assert_stopped()

    def test_a_bad_number_or_commit_calls_nothing(self):
        rows = [(number, SHA) for number in ("0", "-1", "+7", "1_0", "seven")]
        rows += [("7", commit) for commit in (SHA[:39], SHA + "0", SHA[:39] + "g", "HEAD")]
        for number, commit in rows:
            with self.subTest(number=number, commit=commit):
                done, calls = self.merge(marks(("success", CONTEXT)),
                                         arguments=[number, commit, "--subject", "s", "--body", "b"])
                self.assertEqual((done.returncode, calls), (2, []), done.stdout + done.stderr)

    def test_a_refused_merge_and_a_silent_one_are_told_apart(self):
        green = marks(("success", CONTEXT))
        with self.subTest("gh refuses"):
            done, calls = self.merge(green, merge={"exit": 1, "err": "Head branch was modified\n"})
            self.assertEqual((done.returncode, calls), (1, [API, PULL, MERGE]), done.stdout + done.stderr)
            self.assertIn("Head branch was modified", done.stderr)
            self.assertNotIn("UNKNOWN", done.stderr)
        with self.subTest("gh never answers the merge"):
            done, calls = self.merge(green, merge={"hang": True}, limits=(30, 8))
            self.assertEqual((done.returncode, calls), (3, [API, PULL, MERGE]), done.stdout + done.stderr)
            self.assertIn("UNKNOWN", done.stderr)
            self.assert_stopped()
        with self.subTest("the command is killed during the merge"):
            done, calls = self.merge(green, merge={"hang": True}, killed=True)
            self.assertEqual(calls, [API, PULL, MERGE])
            self.assertNotEqual(done.returncode, 0)
            self.assertIn("the merge may still happen", done.stderr)


class Alive(unittest.TestCase):
    def test_an_ended_child_nobody_reaped_is_not_running(self):
        child = subprocess.Popen([sys.executable, "-c", "import sys; sys.stdin.read()"], stdin=subprocess.PIPE,
                                 creationflags=NO_WINDOW)
        try:
            self.assertTrue(alive(child.pid))
            child.stdin.close()  # it ends; nothing here may call `poll` or `wait`, which would reap it
            deadline = time.monotonic() + 30
            while alive(child.pid) and time.monotonic() < deadline:
                time.sleep(0.1)
            self.assertFalse(alive(child.pid))
        finally:
            child.kill()
            child.wait(timeout=30)


if __name__ == "__main__":
    unittest.main()
