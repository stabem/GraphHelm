"""Drive merge_if_green.py by its command line against a stand-in `gh` that answers from fixed data.

The stand-in is alone on the PATH the tool gets, starts no program by name and never reaches GitHub.
"""
import json
import os
from pathlib import Path
import shutil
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
act = plan["api"] if args[0] == "api" else plan["merge"]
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


def alive(pid):
    if os.name != "nt":
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            return False
        return True
    import ctypes
    kernel = ctypes.windll.kernel32
    handle = kernel.OpenProcess(0x00100000, False, pid)  # SYNCHRONIZE
    if not handle:
        return False
    running = kernel.WaitForSingleObject(handle, 0) == 0x102  # WAIT_TIMEOUT
    kernel.CloseHandle(handle)
    return running


class Merge(unittest.TestCase):
    def merge(self, api, merge=None, arguments=None, limits=None, installed=True):
        """Run the tool once; return (the finished process, the stand-in's calls)."""
        for name in ("calls.jsonl", "pids.json"):
            (BIN / name).unlink(missing_ok=True)
        (BIN / "plan.json").write_text(json.dumps({"api": api, "merge": merge or {}}), encoding="utf-8")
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
            done = subprocess.run([*command, *arguments], cwd=empty, env=env, capture_output=True, text=True,
                                  errors="replace", stdin=subprocess.DEVNULL, timeout=80, creationflags=NO_WINDOW)
            self.assertEqual(list(scratch.iterdir()), [], "nothing is left behind")
        log = BIN / "calls.jsonl"
        calls = log.read_text(encoding="utf-8").splitlines() if log.exists() else []
        return done, [json.loads(line) for line in calls]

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
                self.assertEqual(calls, [API, MERGE])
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
                self.assertEqual(calls, [API])
                self.assertIn(f"not merged: {SHA[:8]} has {state}", done.stderr)

    def test_an_unreadable_answer_makes_no_merge_call(self):
        rows = {"not JSON": {"out": "<html>502</html>"},
                "JSON of another shape": {"out": '{"message": "Not Found"}'},
                "a row with no state": {"out": json.dumps([{"context": CONTEXT}])},
                "gh fails": {"exit": 1, "err": "HTTP 502\n", **marks(("success", CONTEXT))}}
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
            self.assertEqual((done.returncode, calls), (1, [API, MERGE]), done.stdout + done.stderr)
            self.assertIn("Head branch was modified", done.stderr)
            self.assertNotIn("UNKNOWN", done.stderr)
        with self.subTest("gh never answers the merge"):
            done, calls = self.merge(green, merge={"hang": True}, limits=(30, 8))
            self.assertEqual((done.returncode, calls), (3, [API, MERGE]), done.stdout + done.stderr)
            self.assertIn("UNKNOWN", done.stderr)
            self.assert_stopped()


if __name__ == "__main__":
    unittest.main()
