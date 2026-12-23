"""Drive merge_if_green.py by its command line against a stand-in `gh` that answers from fixed data.

The stand-in is alone on the PATH the tool gets, starts no program by name and never reaches GitHub.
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
SHA = "0123456789abcdef0123456789abcdef01234567"
REPOSITORY = "example/fixture"
SUBJECT = 'feat: "quoted" & %PATH% é (#7)'
BODY = "first line\n\nsecond: não perde nada \"aqui\"\n- and this\n\nCloses #7\n"
API = ["api", f"repos/{REPOSITORY}/commits/{SHA}/statuses?per_page=100"]
PULL = ["api", f"repos/{REPOSITORY}/pulls/7"]
MERGE = ["pr", "merge", "7", "-R", REPOSITORY, "--squash", "--match-head-commit", SHA,
         "--subject", SUBJECT, "--body", BODY]
# `main` with shorter limits, so a silent `gh` does not cost the real ones.
SHORTER = ("import sys; sys.path.insert(0, sys.argv[1]); import merge_if_green as tool; "
           "tool.READ_SECONDS, tool.MERGE_SECONDS = float(sys.argv[2]), float(sys.argv[3]); "
           "sys.exit(tool.main(sys.argv[4:]))")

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


def setUpModule():
    global BIN
    folder = tempfile.TemporaryDirectory(prefix="merge if green gh ")
    unittest.addModuleCleanup(folder.cleanup)
    BIN = Path(folder.name).resolve()
    script = BIN / "stand_in.py"
    script.write_text(STAND_IN, encoding="utf-8")
    if os.name == "nt":
        source = BIN / "gh.cs"
        source.write_text(FORWARDER.replace("PYTHON", Path(sys.executable).as_posix())
                          .replace("SCRIPT", script.as_posix()), encoding="utf-8")
        compiler = Path(os.environ["WINDIR"], "Microsoft.NET", "Framework64", "v4.0.30319", "csc.exe")
        subprocess.run([str(compiler), "/nologo", f"/out:{BIN / 'gh.exe'}", str(source)], check=True,
                       capture_output=True, timeout=120, creationflags=NO_WINDOW)
    else:
        (BIN / "gh").write_text(f'#!/bin/sh\nexec "{sys.executable}" "{script}" "$@"\n', encoding="utf-8")
        (BIN / "gh").chmod(0o755)


def marks(*rows):
    """GitHub's answer for a commit: (state, context) rows, newest first."""
    return {"out": json.dumps([{"state": state, "context": context, "description": "x"} for state, context in rows])}


def pull(merged, **fields):
    """GitHub's answer for the pull request."""
    return {"out": json.dumps({"merged": merged, **fields})}


# An open pull request carries a commit id too (GitHub's test merge); only `merged` says it landed.
OPEN = pull(False, merged_at=None, merged_by=None, merge_commit_sha="d" * 40, head={"sha": SHA})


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
    def merge(self, api, merge=None, arguments=None, limits=None, installed=True, pull_request=OPEN,
              killed=False):
        """Run the tool once; return (the finished process, the stand-in's calls).

        `killed`: end the tool itself while the stand-in holds the merge call.
        """
        for name in ("calls.jsonl", "pids.json"):
            (BIN / name).unlink(missing_ok=True)
        (BIN / "plan.json").write_text(json.dumps({"api": api, "pull": pull_request, "merge": merge or {}}),
                                     encoding="utf-8")
        with tempfile.TemporaryDirectory(prefix="merge if green run ") as temp:
            empty, scratch = Path(temp) / "empty", Path(temp) / "scratch"
            empty.mkdir()
            scratch.mkdir()
            path = str(BIN if installed else empty)
            if os.name == "nt":  # `taskkill`, which stops a silent gh, is found on PATH
                path += os.pathsep + str(Path(os.environ["SystemRoot"], "System32"))
            found = shutil.which("gh", path=path)
            self.assertEqual(Path(found).parent if found else None, BIN if installed else None,
                             "only the stand-in may answer")
            env = dict(os.environ, PATH=path, TMP=str(scratch), TEMP=str(scratch), TMPDIR=str(scratch))
            env.pop("PYTHONIOENCODING", None)
            command = ([sys.executable, str(TOOL)] if limits is None
                       else [sys.executable, "-c", SHORTER, str(HERE), *map(str, limits)])
            arguments = arguments or ["7", SHA, "--subject", SUBJECT, "--body", BODY, "--github", REPOSITORY]
            run = self.killed_while_merging if killed else subprocess.run
            done = run([*command, *arguments], cwd=empty, env=env, capture_output=True, text=True,
                       errors="replace", stdin=subprocess.DEVNULL, timeout=80, creationflags=NO_WINDOW)
            self.assertEqual(list(scratch.iterdir()), [], "nothing is left behind")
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
