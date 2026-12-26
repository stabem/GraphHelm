"""Stop contract against a real Runtime with a disposable sealed event store.

Cost: a few seconds, installed graphhelm, one loopback port; no builds or real Runtime.
"""
import hashlib
import io
import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import re
import signal
import shutil
import subprocess
import sys
import tempfile
import time
import threading
import unittest
from unittest import mock
import urllib.error
import urllib.request

sys.path.append(str(Path(__file__).resolve().parent / "tests"))
import hook_fence  # noqa: E402,F401 - this run's own Runtime, team file and home (#3146)

from plugins.graphhelm.hooks import tasks_reconcile
from plugins.graphhelm.hooks import session_hook

# Owner rule: children run hidden in the calling terminal, never in a new console window.
NO_WINDOW = subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0

# #3111: the longest a test waits for what only has to happen; it catches a hang, it measures nothing.
HANG_BOUND = 60.0

# #2279: how long cleanup waits for a stopped process to be gone; past it, the test fails. The wait
# ends when the process is gone, so this only catches a hang (#3114); time_scale() multiplies it.
WAITER_STOP_BOUND = HANG_BOUND

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
MANIFESTS = (HERE / "hooks.json", HERE / "codex-hooks.json",
             REPO / "plugins/graphhelm-codex-hooks/hooks/codex-hooks.json")


def lane_stop_hook_module():
    if str(HERE) not in sys.path:
        sys.path.insert(0, str(HERE))  # lane_stop_hook imports its siblings bare, as the hosts run it
    import lane_stop_hook
    return lane_stop_hook


def time_scale() -> int:
    """#1199: `GRAPHHELM_TEST_TIME_SCALE` (LANES.md §3) multiplies this file's wall-clock ceilings
    (the 300-note reminder budget, the Stop hang catcher) when the slot's outer script declares a
    loaded machine: a whole number from 1 to 20. Any other value is a named error, never a silent
    1, the same rule as apps/cli/tests/support/time_scale.rs. Product budgets never read it."""
    raw = os.environ.get("GRAPHHELM_TEST_TIME_SCALE", "1")
    if not raw.isdigit() or not 1 <= int(raw) <= 20:
        raise ValueError(f"GRAPHHELM_TEST_TIME_SCALE={raw!r} is not a whole number from 1 to 20")
    return int(raw)


class TimeScaleTests(unittest.TestCase):
    """#1199: the shared-machine knob is honoured and a malformed one is a named red."""

    def test_time_scale_reads_the_declared_factor_and_refuses_anything_else(self):
        with mock.patch.dict(os.environ, {"GRAPHHELM_TEST_TIME_SCALE": "3"}):
            self.assertEqual(time_scale(), 3)
        with mock.patch.dict(os.environ, {}):
            os.environ.pop("GRAPHHELM_TEST_TIME_SCALE", None)
            self.assertEqual(time_scale(), 1)
        for bad in ("fast", "0", "21", "2.5", ""):
            with self.subTest(value=bad), mock.patch.dict(os.environ, {"GRAPHHELM_TEST_TIME_SCALE": bad}):
                with self.assertRaises(ValueError) as refused:
                    time_scale()
                self.assertIn("GRAPHHELM_TEST_TIME_SCALE", str(refused.exception))


class ClosedIssueLeaseTests(unittest.TestCase):
    """#1556: closed #1309 kept gh-claude-14's lease 13082 and gh-claude-20's 13124 because a
    lane's release reaches only its latest claim. The reconciler now ends, as graphhelm, every lease
    on an issue GitHub reports closed, any lane, naming each claim; an open issue's lease stays.
    Offline: GitHub and the Runtime post are replaced."""

    def test_every_lease_on_a_closed_issue_is_released_as_graphhelm_and_an_open_one_is_kept(self):
        view = {"leases": [
            {"taskId": "issue-1309", "lane": "gh-claude-14", "claimSequence": 13082},
            {"taskId": "issue-1309", "lane": "gh-claude-20", "claimSequence": 13124},
            {"taskId": "issue-1556", "lane": "gh-claude-20", "claimSequence": 45461},
        ]}
        states = {1309: "CLOSED", 1556: "OPEN"}
        looked = []

        def lookup(issue, repo):
            looked.append(issue)
            return {"state": states[issue]}

        with mock.patch.object(tasks_reconcile, "post_end") as post_end:
            out = tasks_reconcile.release_closed_issues(view, "http://127.0.0.1:1", lambda lane: f"cred-{lane}",
                                                        "gh-team", "stabem/GraphHelm", lookup=lookup)
        self.assertEqual(sorted(looked), [1309, 1556], "GitHub is read once per issue")
        posted = [(call.args[1], call.args[6], call.args[7]) for call in post_end.call_args_list]
        self.assertEqual(posted, [
            ("cred-graphhelm", "graphhelm", {"lane": "gh-claude-14", "claimSequence": 13082,
                                             "releasedBy": "graphhelm", "reason": "issue #1309 closed on GitHub"}),
            ("cred-graphhelm", "graphhelm", {"lane": "gh-claude-20", "claimSequence": 13124,
                                             "releasedBy": "graphhelm", "reason": "issue #1309 closed on GitHub"}),
        ])
        self.assertEqual([item["claimSequence"] for item in out["released"]], [13082, 13124])
        self.assertEqual(out["refused"], [])

    def test_a_task_in_the_view_whose_pr_merged_on_github_gets_its_merge_recorded(self):
        """#2701: the projection holds a task with no merge record (no pr_opened was ever read for
        it); GitHub says its PR is merged, so the merge is recorded and no fix step stays."""
        view = {"tasks": [
            {"taskId": "issue-2591", "pr": 2591, "mergeSha": None, "blockedBy": {"reviewer": "x"}},
            {"taskId": "issue-2000", "pr": 2000, "mergeSha": "b" * 40, "blockedBy": None},
            {"taskId": "issue-2700", "pr": 2700, "mergeSha": None, "blockedBy": None},
        ]}
        sha = "c" * 40

        def lookup(pr, repo):
            return {"state": "MERGED", "mergedAt": "2026-11-07T00:00:00Z", "mergeCommit": {"oid": sha},
                    "closingIssuesReferences": [{"number": 2591}]} if pr == 2591 else {"state": "OPEN"}

        with mock.patch.object(tasks_reconcile, "post") as post:
            out = tasks_reconcile.record_unrecorded_merges(
                view, "http://127.0.0.1:1", lambda actor: f"cred-{actor}", "gh-team", "stabem/GraphHelm",
                lookup=lookup, skip={2700 + 1})
        self.assertEqual([call.args[3] for call in post.call_args_list], [2591], "only the merged PR is recorded")
        self.assertEqual(post.call_args.args[6], sha)
        self.assertEqual(out, [2591])

    def test_a_pr_not_reported_merged_is_never_recorded_even_with_a_merge_commit_in_the_reply(self):
        """#2707: the state check alone must keep it out; the reply carries a valid merge sha and closes list."""
        view = {"tasks": [{"taskId": f"issue-{n}", "pr": n, "mergeSha": None} for n in (2801, 2802)]}
        sha = "d" * 40

        def lookup(pr, repo):
            return {"state": "OPEN" if pr == 2801 else "CLOSED", "mergeCommit": {"oid": sha},
                    "closingIssuesReferences": [{"number": pr}]}

        with mock.patch.object(tasks_reconcile, "post") as post:
            out = tasks_reconcile.record_unrecorded_merges(
                view, "http://127.0.0.1:1", lambda actor: f"cred-{actor}", "gh-team", "stabem/GraphHelm",
                lookup=lookup)
        post.assert_not_called()
        self.assertEqual(out, [])

    def test_at_most_max_prs_per_stop_prs_are_read_and_recorded_in_one_run(self):
        """#2707: more merged tasks than the cap; the rest wait for the next run."""
        total = tasks_reconcile.MAX_PRS_PER_STOP + 5
        view = {"tasks": [{"taskId": f"issue-{n}", "pr": n, "mergeSha": None} for n in range(3000, 3000 + total)]}
        looked = []

        def lookup(pr, repo):
            looked.append(pr)
            return {"state": "MERGED", "mergeCommit": {"oid": "e" * 40}, "closingIssuesReferences": []}

        with mock.patch.object(tasks_reconcile, "post") as post:
            out = tasks_reconcile.record_unrecorded_merges(
                view, "http://127.0.0.1:1", lambda actor: f"cred-{actor}", "gh-team", "stabem/GraphHelm",
                lookup=lookup)
        self.assertEqual(len(looked), tasks_reconcile.MAX_PRS_PER_STOP, "GitHub is read at most the cap")
        self.assertEqual(post.call_count, tasks_reconcile.MAX_PRS_PER_STOP)
        self.assertEqual(out, list(range(3000, 3000 + tasks_reconcile.MAX_PRS_PER_STOP)))

    def test_an_overdue_lease_already_released_for_its_closed_issue_is_not_released_twice(self):
        view = {"leases": [{"taskId": "issue-1309", "lane": "gh-claude-14", "claimSequence": 13082,
                            "overdue": True, "leaseSeconds": 1800, "expiresAt": "x"}]}
        with mock.patch.object(tasks_reconcile, "post_end") as post_end:
            out = tasks_reconcile.release_overdue(view, "http://127.0.0.1:1", lambda lane: lane, "gh-team",
                                                  "stabem/GraphHelm", skip={("gh-claude-14", 13082)})
        post_end.assert_not_called()
        self.assertEqual(out, {"released": [], "refused": []})


class ReconcileRuntimeTimeoutTests(unittest.TestCase):
    """#1632: the scheduled board sync waits for a slow Runtime; the Stop path keeps its 2 s / 3 s.
    Offline: `urlopen` is replaced and refuses, so only the timeout each call asked for is seen."""

    def timeouts(self, *extra):
        token = Path(self.enterContext(tempfile.TemporaryDirectory())) / "events.agent.graphhelm.token"
        token.write_text("tok", encoding="utf-8")
        seen = []
        devnull = open(os.devnull, "w", encoding="utf-8")
        self.addCleanup(devnull.close)

        def refuse(request, *args, **kwargs):
            seen.append(kwargs.get("timeout"))
            raise urllib.error.URLError("offline")

        argv = ["tasks_reconcile.py", "--execution", "gh-team", "--url", "http://127.0.0.1:1",
                "--token-file", str(token), "--repo", "stabem/GraphHelm", "--lane", "graphhelm", *extra]
        with mock.patch.object(sys, "argv", argv), \
                mock.patch.object(tasks_reconcile, "_urlopen", side_effect=refuse), \
                mock.patch.object(sys, "stderr", new=devnull):
            self.assertEqual(tasks_reconcile.main(), 1)
        return seen

    def test_runtime_timeout_sets_every_runtime_call_and_its_absence_keeps_the_stop_budget(self):
        self.assertEqual(self.timeouts("--runtime-timeout", "45"), [45.0])
        self.assertEqual(self.timeouts(), [2])


class ReconcileRunBudgetTests(unittest.TestCase):
    """#1687: the scheduled board sync hung for hours on a slow Runtime because only each request
    was bounded. `--run-budget` bounds the whole run: every request gets at most what is left, and
    the run ends with an error the log names once the budget is spent. Offline: `urlopen` answers
    an endless journal slowly."""

    def test_the_whole_run_stops_at_its_budget_and_says_so(self):
        folder = Path(self.enterContext(tempfile.TemporaryDirectory()))
        token = folder / "events.agent.graphhelm.token"
        token.write_text("tok", encoding="utf-8")
        log = folder / "sync.log"
        seen = []
        sequence = [0]

        class Reply(io.BytesIO):
            pass

        def slow_endless(request, *args, **kwargs):
            seen.append(kwargs.get("timeout"))
            time.sleep(0.1)
            sequence[0] += 1
            page = {"data": {"events": [{"sequence": sequence[0], "kind": {"type": "noise"}}],
                             "head": 10 ** 9}}
            return Reply(json.dumps(page).encode())

        argv = ["tasks_reconcile.py", "--execution", "gh-team", "--url", "http://127.0.0.1:1",
                "--token-file", str(token), "--repo", "stabem/GraphHelm", "--lane", "graphhelm",
                "--runtime-timeout", "60", "--run-budget", "0.5", "--log", str(log)]
        devnull = open(os.devnull, "w", encoding="utf-8")
        self.addCleanup(devnull.close)
        started = time.monotonic()
        with mock.patch.object(sys, "argv", argv), \
                mock.patch.object(tasks_reconcile, "_urlopen", side_effect=slow_endless), \
                mock.patch.object(sys, "stderr", new=devnull):
            self.assertEqual(tasks_reconcile.main(), 1)
        self.assertLess(time.monotonic() - started, 5, "the run must end near its budget")
        self.assertTrue(seen and all(timeout <= 0.5 for timeout in seen), seen)
        self.assertIn("run budget", log.read_text(encoding="utf-8"))

    def test_a_logged_run_writes_its_start_before_anything_can_kill_it(self):
        """#1687: the task scheduler killed a hung run (0x41306) and the log kept no trace of it,
        because main() wrote only once reconcile() returned. The start line comes first."""
        folder = Path(self.enterContext(tempfile.TemporaryDirectory()))
        token = folder / "events.agent.graphhelm.token"
        token.write_text("tok", encoding="utf-8")
        log = folder / "sync.log"
        argv = ["tasks_reconcile.py", "--execution", "gh-team", "--url", "http://127.0.0.1:1",
                "--token-file", str(token), "--repo", "stabem/GraphHelm", "--lane", "graphhelm",
                "--runtime-timeout", "45", "--log", str(log)]
        devnull = open(os.devnull, "w", encoding="utf-8")
        self.addCleanup(devnull.close)
        with mock.patch.object(sys, "argv", argv), \
                mock.patch.object(tasks_reconcile, "_urlopen",
                                  side_effect=urllib.error.URLError("offline")), \
                mock.patch.object(sys, "stderr", new=devnull):
            self.assertEqual(tasks_reconcile.main(), 1)
        lines = log.read_text(encoding="utf-8").splitlines()
        self.assertEqual(len(lines), 2, lines)
        self.assertIn("tasks reconcile: start", lines[0])
        self.assertIn("runtime-timeout 45", lines[0])
        self.assertIn("offline", lines[1])


def read_body(handler):
    """The bytes the client posted, none for a GET. A stand-in reads them before it answers: a close
    with bytes unread resets the connection, and the client sends the body after the head."""
    return handler.rfile.read(int(handler.headers.get("Content-Length", 0)))


class RedirectSink(BaseHTTPRequestHandler):
    seen = []

    def do_GET(self):
        read_body(self)
        self.seen.append(self.headers.get("Authorization"))
        raw = json.dumps({"ok": True, "data": {}}).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

    do_POST = do_GET

    def log_message(self, *_):
        pass


class RedirectFront(BaseHTTPRequestHandler):
    target = ""

    def do_GET(self):
        read_body(self)
        self.send_response(302)
        self.send_header("Location", self.target + self.path)
        self.send_header("Content-Length", "0")
        self.end_headers()

    do_POST = do_GET

    def log_message(self, *_):
        pass


class ReconcileRedirectTests(unittest.TestCase):
    def test_a_redirect_is_refused_and_the_token_goes_nowhere_else(self):
        """A redirect used to be followed with the bearer token still attached."""
        RedirectSink.seen = []
        sink = ThreadingHTTPServer(("127.0.0.1", 0), RedirectSink)
        front = ThreadingHTTPServer(("127.0.0.1", 0), RedirectFront)
        RedirectFront.target = f"http://127.0.0.1:{sink.server_port}"
        for server in (sink, front):
            threading.Thread(target=server.serve_forever, daemon=True).start()
        base = f"http://127.0.0.1:{front.server_port}"
        try:
            with self.assertRaises(urllib.error.HTTPError, msg="the redirect was followed") as refused:
                tasks_reconcile.get(base + "/v1/executions/e/tasks", "secret-token-value", "lane-a")
            with self.assertRaises(urllib.error.HTTPError, msg="the redirect was followed"):
                tasks_reconcile.post_end(base, "secret-token-value", "e", "merged", "issue-1",
                                         "stabem/GraphHelm", "lane-a", {"pr": 1})
        finally:
            for server in (sink, front):
                server.shutdown()
                server.server_close()
        self.assertEqual(refused.exception.code, 302)
        self.assertEqual(RedirectSink.seen, [])


class ReconciledDigestTests(unittest.TestCase):
    """#1195: an unchanged reconcile reply is not posted again. Offline: `request` is replaced."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        token = Path(self.tmp.name) / "events.agent.token"
        token.write_text("tok", encoding="utf-8")
        self.bound = ("lane-test", str(token), "http://127.0.0.1:1", "http://127.0.0.1:1", None)
        self.memory = Path(self.tmp.name) / "state" / "session.reconciled"

    def test_unchanged_reply_posts_once_per_session_and_a_changed_reply_posts_again(self):
        # On the parent every call POSTs (the second one earns a 409 the hook swallows): a refused
        # request on every quiet Stop. Cost: four in-process calls, no network.
        if str(HERE) not in sys.path:
            sys.path.insert(0, str(HERE))  # lane_stop_hook imports its siblings bare, as the hosts run it
        import lane_stop_hook
        quiet = {"merged": [], "closed": [], "released": [], "heartbeat": {"sent": [], "refused": []}, "inspected": 0}
        busy = {**quiet, "merged": [9001]}
        with mock.patch.object(lane_stop_hook, "request", return_value={"ok": True, "data": {}}) as post:
            lane_stop_hook.record_reconciled(self.bound, "codex-4", quiet, self.memory)
            lane_stop_hook.record_reconciled(self.bound, "codex-4", quiet, self.memory)
            self.assertEqual(post.call_count, 1, "an unchanged reply was posted again")
            lane_stop_hook.record_reconciled(self.bound, "codex-4", busy, self.memory)
            self.assertEqual(post.call_count, 2, "a changed reply must be posted")
            lane_stop_hook.record_reconciled(self.bound, "codex-4", busy, self.memory)
            self.assertEqual(post.call_count, 2)
        # A session with no memory of the reply (fresh state) posts it; the Runtime's 409 for a key
        # it already holds is "recorded", not an error, and is remembered so the next Stop is quiet.
        fresh = Path(self.tmp.name) / "state" / "other.reconciled"
        conflict = urllib.error.HTTPError("http://127.0.0.1:1", 409, "conflict", {}, None)
        with mock.patch.object(lane_stop_hook, "request", side_effect=conflict) as post:
            lane_stop_hook.record_reconciled(self.bound, "codex-4", busy, fresh)
            lane_stop_hook.record_reconciled(self.bound, "codex-4", busy, fresh)
            self.assertEqual(post.call_count, 1)


def now_as_identity():
    """This instant in the unit of `session_hook._process_identity` on Windows (FILETIME), with a
    second of margin for the coarse wall clock."""
    return int((time.time() - 1 + 11_644_473_600) * 10_000_000)


def waiter_ids(directory):
    """The ids of the waiters a test started, as (named now by a pid file, ever logged). The
    `started:<pid>` line outlives the pid file a waiter deletes when it exits."""
    named, logged = set(), set()
    for path in Path(directory).rglob("*.waiter.pid"):
        try:
            pid = int(path.read_text(encoding="ascii"))
            started = path.with_suffix(".started")
            if not started.exists() or started.read_text(encoding="ascii") == session_hook._process_identity(pid):
                named.add(pid)
        except (OSError, ValueError):
            continue
    for path in Path(directory).rglob("*.waiter.log"):
        try:
            logged.update(map(int, re.findall(r"^started:(\d+)$", path.read_text(encoding="utf-8"), re.M)))
        except OSError:
            continue
    return named, logged


def parent_ids():
    """pid -> parent pid of every process, from one Windows snapshot taken in this process: no child
    process to start, so no time limit that a busy computer can run out."""
    import ctypes
    from ctypes import wintypes

    class Entry(ctypes.Structure):
        _fields_ = [("size", wintypes.DWORD), ("usage", wintypes.DWORD), ("pid", wintypes.DWORD),
                    ("heap", ctypes.c_size_t), ("module", wintypes.DWORD), ("threads", wintypes.DWORD),
                    ("parent", wintypes.DWORD), ("priority", wintypes.LONG), ("flags", wintypes.DWORD),
                    ("exe", ctypes.c_wchar * 260)]

    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.CreateToolhelp32Snapshot.restype = wintypes.HANDLE
    kernel.CreateToolhelp32Snapshot.argtypes = [wintypes.DWORD, wintypes.DWORD]
    for step in (kernel.Process32FirstW, kernel.Process32NextW):
        step.argtypes = [wintypes.HANDLE, ctypes.POINTER(Entry)]
    kernel.CloseHandle.argtypes = [wintypes.HANDLE]
    snapshot = kernel.CreateToolhelp32Snapshot(0x2, 0)  # TH32CS_SNAPPROCESS
    if snapshot == wintypes.HANDLE(-1).value:
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        entry = Entry(size=ctypes.sizeof(Entry))
        found = {}
        more = kernel.Process32FirstW(snapshot, ctypes.byref(entry))
        while more:
            found[entry.pid] = entry.parent
            more = kernel.Process32NextW(snapshot, ctypes.byref(entry))
        return found
    finally:
        kernel.CloseHandle(snapshot)


def stop_trees(stop, since, leads=frozenset()):
    """Windows: stop the processes `stop` and everything below them or below `leads`, by id, from one
    snapshot taken before anything is stopped. A lead that something holds by now is left alone and
    one that nothing holds only leads to its children: a lead is never stopped. Neither is a process
    created before `since`, or this one."""
    parents = parent_ids()
    ours = {os.getpid()}
    stop = {pid for pid in stop if pid > 4} - ours
    leads = {pid for pid in leads if pid > 4 and pid not in parents} - ours
    found = stop | leads
    while True:
        children = {pid for pid, parent in parents.items() if parent in found} - found - ours
        if not children:
            break
        found |= children
    for pid in found - (leads - stop):
        identity = session_hook._process_identity(pid)
        if identity is not None and int(identity) >= since:
            session_hook._terminate_process(pid)


def stop_what_waiters_started(directory, since):
    """#1459: the waiter deletes its own pid file when it exits, but the `wake-wait` child it parked
    in is then an orphan that no pid file names (and `taskkill /T` cannot reach it, its parent is
    gone). It still holds files in the temp dir. Stop the test's waiters and everything below them,
    by id. A live process is a waiter only when a pid file names it now; a logged id is only a lead
    to the children of a waiter that is gone. On Windows a process created before `since` is never
    stopped; the POSIX branch signals each waiter's process group and does not read `since`."""
    named, logged = waiter_ids(directory)
    if os.name != "nt":
        for pid in named | {pid for pid in logged if not session_hook._pid_alive(pid)}:
            if pid > 4 and pid != os.getpid():  # a waiter leads its own session; its children stay in it
                try:
                    os.killpg(pid, signal.SIGKILL)
                except OSError:
                    continue
        return
    stop_trees(named, since, leads=logged)


def stop_waiter_pid(pid, since):
    # #3111: the stop is made in this process. A helper such as `taskkill` has a time limit that a
    # busy computer runs out, and then nobody has asked the waiter to stop.
    if os.name == "nt":
        stop_trees({pid}, since)
    elif session_hook._pid_alive(pid):
        os.kill(pid, signal.SIGTERM)
    # #2279: slowness is accepted (the exit itself can take seconds under build load), a
    # leftover process is not: past the bound the test fails and names the pid.
    deadline = time.monotonic() + WAITER_STOP_BOUND * time_scale()
    while session_hook._pid_alive(pid) and time.monotonic() < deadline:
        time.sleep(0.05)
    if session_hook._pid_alive(pid):
        raise AssertionError(f"waiter {pid} survived cleanup")


def remove_busy_tmp(tmp, stop_writers, seconds=HANG_BOUND):
    """#1459: a waiter (or its scan child) that wrote its pid file after the first stop_waiters can
    still be writing in the test's temp dir, and Windows refuses the delete (WinError 145/32). Stop
    the writers again and retry for a bounded time; if the directory still will not go, fail and
    name what is left instead of hiding it."""
    deadline = time.monotonic() + seconds
    while True:
        stop_writers()
        try:
            tmp.cleanup()
            return
        except OSError as error:
            if time.monotonic() >= deadline:
                left = sorted(str(p.relative_to(tmp.name)) for p in Path(tmp.name).rglob("*"))[:20]
                raise AssertionError(f"temp dir still busy after {seconds} s ({error}); left: {left}") from error
            time.sleep(0.2)


class BusyTempCleanupTests(unittest.TestCase):
    def test_a_child_whose_waiter_is_gone_and_holds_a_file_is_stopped(self):
        since = now_as_identity()
        tmp = tempfile.TemporaryDirectory()
        held = Path(tmp.name) / "orphan.log"
        hold = "import sys,time; f=open(sys.argv[1],'w'); time.sleep(120)"
        # A stand-in waiter: it logs its start as the real one does, parks a child that holds a file
        # in the dir, and is gone before the cleanup runs.
        waiter = ("import os,pathlib,subprocess,sys,time\n"
                  "held = pathlib.Path(sys.argv[2])\n"
                  "held.with_name('s.waiter.log').write_text(f'started:{os.getpid()}\\n')\n"
                  "child = subprocess.Popen([sys.executable, '-c', sys.argv[1], str(held)], stdin=subprocess.DEVNULL,\n"
                  "                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, creationflags=int(sys.argv[3]))\n"
                  "while not held.exists() and child.poll() is None:\n"
                  "    time.sleep(0.05)\n"
                  "print(child.pid)\n")
        bystander = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(120)"], creationflags=NO_WINDOW)
        orphan = None
        try:
            run = subprocess.run([sys.executable, "-c", waiter, hold, str(held), str(NO_WINDOW)], capture_output=True,
                                 text=True, timeout=HANG_BOUND, check=True, creationflags=NO_WINDOW,
                                 start_new_session=os.name != "nt")
            orphan = int(run.stdout)
            # A log line alone never names a live process: its id may have been reused since.
            held.with_name("b.waiter.log").write_text(f"started:{bystander.pid}\n")
            self.assertTrue(session_hook._pid_alive(orphan), "the orphan was gone before the cleanup")
            remove_busy_tmp(tmp, lambda: stop_what_waiters_started(tmp.name, since),
                            seconds=WAITER_STOP_BOUND * time_scale())
            self.assertFalse(Path(tmp.name).exists())
            deadline = time.monotonic() + WAITER_STOP_BOUND * time_scale()
            while session_hook._pid_alive(orphan) and time.monotonic() < deadline:
                time.sleep(0.05)
            self.assertFalse(session_hook._pid_alive(orphan), "the orphan survived cleanup")
            self.assertIsNone(bystander.poll(), "cleanup stopped a process no waiter started")
        finally:
            if orphan is not None and session_hook._pid_alive(orphan):
                session_hook._terminate_process(orphan)
            bystander.kill()
            bystander.wait(timeout=WAITER_STOP_BOUND * time_scale())

    @unittest.skipUnless(os.name == "nt", "only the Windows clean-up reads a process snapshot")
    def test_a_logged_id_the_snapshot_misses_is_never_stopped(self):
        # The id of a dead waiter can be given to a new process between the snapshot and the stop.
        since = now_as_identity()
        reused = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(120)"], creationflags=NO_WINDOW)
        self.addCleanup(reused.wait)
        self.addCleanup(reused.kill)
        with tempfile.TemporaryDirectory() as directory:
            Path(directory, "b.waiter.log").write_text(f"started:{reused.pid}\n")
            snapshot = {pid: parent for pid, parent in parent_ids().items() if pid != reused.pid}
            with mock.patch.object(sys.modules[__name__], "parent_ids", return_value=snapshot), \
                    mock.patch.object(session_hook, "_terminate_process",
                                      wraps=session_hook._terminate_process) as terminate:
                stop_what_waiters_started(directory, since)
        # The stop is decided by the time the call returns: ask what it was told to stop, not how
        # long the process outlives it.
        self.assertNotIn(mock.call(reused.pid), terminate.call_args_list, "a logged id was stopped")

    def test_a_file_released_shortly_after_cleanup_starts_is_still_removed(self):
        tmp = tempfile.TemporaryDirectory()
        held = (Path(tmp.name) / "late-writer" / "waiter.log")
        held.parent.mkdir()
        handle = held.open("w")
        threading.Timer(0.5, handle.close).start()
        remove_busy_tmp(tmp, lambda: None, seconds=5)
        self.assertFalse(Path(tmp.name).exists())

    @unittest.skipUnless(os.name == "nt", "an open file blocks a delete only on Windows")
    def test_a_writer_that_never_stops_fails_and_names_the_file(self):
        tmp = tempfile.TemporaryDirectory()
        held = Path(tmp.name) / "stuck.log"
        handle = held.open("w")
        try:
            with self.assertRaises(AssertionError) as caught:
                remove_busy_tmp(tmp, lambda: None, seconds=0.5)
            self.assertIn("stuck.log", str(caught.exception))
        finally:
            handle.close()
            tmp.cleanup()


class LaneStopTests(unittest.TestCase):
    def setUp(self):
        self.real_state_root = session_hook._state_root()
        self.real_state_before = set(self.real_state_root.iterdir()) if self.real_state_root.exists() else set()
        self.addCleanup(self.assert_real_state_unchanged)
        self.started = now_as_identity()
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.remove_tmp)
        root = Path(self.tmp.name)
        self.env = {**os.environ, "GRAPHHELM_EVENTS_KEY": "12" * 32,
                    "GRAPHHELM_EXECUTION_ID": "lane-test", "GRAPHHELM_ACTOR": "codex-4",
                    "LOCALAPPDATA": str(root / "local"),
                    "XDG_STATE_HOME": str(root / "xdg-state")}
        # #2740: a lane's own opt-out (settings.local.json env) must not leak into the hooks under test.
        self.env.pop("GRAPHHELM_NO_WAITER", None)
        self.cli = os.environ.get("GRAPHHELM_CLI") or shutil.which("graphhelm")
        self.assertIsNotNone(self.cli, "installed graphhelm is required")
        keyring = root / "keyring"
        keyring.mkdir()
        self.run_cli("gateway", "keyring", "init", "--keyring", str(keyring), "--key-id", "test")
        events = root / "events"
        self.env["GRAPHHELM_EVENTS_DIR"] = str(events)
        self.env["GRAPHHELM_CLI"] = self.cli
        self.hook_state_dir = root / "hook-state"
        self.env["GRAPHHELM_HOOK_STATE_DIR"] = str(self.hook_state_dir)
        self.run_cli("execution", "start", "--file", str(REPO / "examples/graphs/software-feature.yaml"),
                     "--events", str(events), "--execution", "lane-test", "--mode", "manual", "--held")
        self.log = (root / "runtime.log").open("w+")
        self.addCleanup(self.log.close)
        self.server = subprocess.Popen([self.cli, "serve", "--events", str(events), "--bind", "127.0.0.1:0",
                                        "--keyring", str(keyring), "--key-id", "test"],
                                       env=self.env, stdout=self.log, stderr=subprocess.STDOUT, creationflags=NO_WINDOW)
        self.addCleanup(self.stop_server)
        self.addCleanup(self.stop_waiters)
        deadline = time.monotonic() + HANG_BOUND
        while time.monotonic() < deadline:
            self.log.seek(0)
            line = self.log.readline()
            if line:
                self.url = "http://" + json.loads(line)["data"]["address"]
                break
            time.sleep(0.05)
        else:
            self.fail("temporary Runtime did not start")
        self.assertNotEqual(self.url, "http://127.0.0.1:8793")
        self.env.update(GRAPHHELM_RUNTIME_URL=self.url,
                        GRAPHHELM_TOKEN_FILE=str(root / "events.agent.token"))
        self.owner_token = (root / "events.token").read_text().strip()
        # #1148: a task.* record is written only with the lane's credential (never the shared
        # agent token), minted by the owner once per lane; the reconciler writes `merged` as
        # `graphhelm` and `closed`/`released` as the lane. Requires an upgraded CLI.
        for lane in ("graphhelm", "codex-4"):
            self.run_cli("tasks", "credential", "--lane", lane, "--execution", "lane-test",
                         "--token-file", str(root / "events.token"))
        self.env.pop("GRAPHHELM_SESSION_ID", None)

    def lane_credential(self, lane):
        return (Path(self.env["GRAPHHELM_TOKEN_FILE"]).with_name(f"events.agent.{lane}.token")
                .read_text().strip())

    def stop_server(self):
        self.server.terminate()
        self.server.wait(timeout=HANG_BOUND)

    def stop_waiters(self):
        """Stop only waiter processes recorded in this test's disposable state directory."""
        for pid_file in self.hook_state_dir.glob("*.waiter.pid"):
            try:
                pid = int(pid_file.read_text())
                stop_waiter_pid(pid, self.started)
                self.assertFalse(session_hook._pid_alive(pid), f"waiter {pid} survived cleanup")
                pid_file.unlink(missing_ok=True)
            except (OSError, ValueError):
                pass
        stop_what_waiters_started(self.tmp.name, self.started)

    def remove_tmp(self):
        remove_busy_tmp(self.tmp, self.stop_waiters if hasattr(self, "hook_state_dir") else (lambda: None))

    def assert_real_state_unchanged(self):
        after = set(self.real_state_root.iterdir()) if self.real_state_root.exists() else set()
        created = after - self.real_state_before
        own_state = {path.stem for path in created if path.suffix == ".json"
                     and self.url in path.read_text(encoding="utf-8", errors="replace")}
        self.assertFalse(own_state,
                         "hook test wrote into the real state directory")

    def test_cleanup_fails_naming_the_pid_when_a_waiter_survives(self):
        # #2279 break-once: slowness is accepted, a leftover process is not. A child that the stop
        # never reaches (here the stop is stubbed to do nothing) must make the cleanup fail.
        child = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(60)"],
                                 creationflags=NO_WINDOW)
        self.addCleanup(child.wait)
        self.addCleanup(child.kill)
        with mock.patch.object(session_hook, "_terminate_process"), \
                mock.patch.object(sys.modules[__name__], "WAITER_STOP_BOUND", 0.5):
            with self.assertRaises(AssertionError) as raised:
                stop_waiter_pid(child.pid, self.started)
        self.assertIn(f"waiter {child.pid} survived cleanup", str(raised.exception))

    @unittest.skipUnless(os.name == "nt", "taskkill is a Windows command")
    def test_a_slow_taskkill_still_leaves_no_waiter_alive(self):
        # #3111: a busy computer ran `taskkill` past its limit, so nobody asked the waiter to stop.
        waiter = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(60)"],
                                  creationflags=NO_WINDOW)
        self.addCleanup(waiter.wait)
        self.addCleanup(waiter.kill)
        self.hook_state_dir.mkdir(exist_ok=True)
        (self.hook_state_dir / "slow.waiter.pid").write_text(str(waiter.pid), encoding="ascii")
        with mock.patch.object(subprocess, "run", side_effect=subprocess.TimeoutExpired("taskkill", 5)):
            self.stop_waiters()
        self.assertFalse(session_hook._pid_alive(waiter.pid), "the waiter survived cleanup")

    def run_cli(self, *args):
        result = subprocess.run([self.cli, *args], env=self.env, capture_output=True, text=True, timeout=HANG_BOUND, creationflags=NO_WINDOW)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_reconcile_reads_send_the_bound_lane_actor_header(self):
        self.claim(766)
        token = Path(self.env["GRAPHHELM_TOKEN_FILE"]).read_text(encoding="utf-8").strip()
        requests = []
        urlopen = tasks_reconcile._urlopen

        def capture(request, *args, **kwargs):
            requests.append(request)
            return urlopen(request, *args, **kwargs)

        with mock.patch.object(tasks_reconcile, "_urlopen", side_effect=capture):
            tasks_reconcile.records(self.url, token, "lane-test", "codex-4")

        self.assertIsInstance(tasks_reconcile.head(self.url, token, "lane-test"), int,
                              "an absent lane remains valid with the existing shared read token")
        self.assertGreaterEqual(len(requests), 2, "reconcile should read events and their sealed evidence")
        self.assertTrue(all(request.get_header("X-graphhelm-actor") == "codex-4" for request in requests),
                        [request.headers for request in requests])

    def test_bound_reconcile_tasks_view_releases_one_closed_foreign_claim_once(self):
        self.claim(766)
        args = self.reconcile_args()
        args.lane = "graphhelm"
        token = self.lane_credential(args.lane)
        Path(args.token_file).write_text(token, encoding="utf-8")
        view = tasks_reconcile.get(self.url + "/v1/executions/lane-test/tasks", token, args.lane)
        claim = next(item for item in view["leases"] if item["taskId"] == "issue-766")
        self.assertFalse(claim["overdue"], "closed-issue proof does not fabricate an overdue lease")
        with mock.patch.object(tasks_reconcile, "github_issue", return_value={"state": "CLOSED"}):
            first = tasks_reconcile.reconcile(args)
            second = tasks_reconcile.reconcile(args)
        self.assertEqual(first["closedIssues"], {"released": [
            {"taskId": "issue-766", "lane": "codex-4", "claimSequence": claim["claimSequence"]}], "refused": []})
        self.assertEqual(second["closedIssues"], {"released": [], "refused": []})
        found = tasks_reconcile.records(args.url, token, args.execution, args.lane)
        releases = [(doc, event["actor"]["id"]) for kind, doc, event in found if kind == "task.released"]
        self.assertEqual(len(releases), 1)
        doc, actor = releases[0]
        self.assertEqual((actor, doc["lane"], doc["releasedBy"], doc["claimSequence"], doc["reason"]),
                         ("graphhelm", "codex-4", "graphhelm", claim["claimSequence"], "issue #766 closed on GitHub"))
        self.assertEqual(tasks_reconcile.get(self.url + "/v1/executions/lane-test/tasks", token, args.lane)["leases"], [])

    def test_bound_reconcile_heartbeat_reads_head_without_borrowing_write_authority(self):
        self.claim(766)
        args = self.reconcile_args()
        token = self.lane_credential("codex-4")
        Path(args.token_file).write_text(token, encoding="utf-8")
        path = self.url + "/v1/executions/lane-test/events?after=0&limit=512"
        for lane, execution in ((None, "lane-test"), ("graphhelm", "lane-test"),
                                ("codex-4", "another-execution")):
            with self.subTest(lane=lane, execution=execution):
                with self.assertRaises(urllib.error.HTTPError) as refused:
                    tasks_reconcile.get(path.replace("/lane-test/", f"/{execution}/"), token, lane)
                self.assertEqual(refused.exception.code, 401)
        before = tasks_reconcile.get(path, token, args.lane)
        refused = tasks_reconcile.post_end(self.url, token, "lane-test", "heartbeat", "issue-766",
                                           "stabem/GraphHelm", "graphhelm", {"lane": "graphhelm"})
        self.assertFalse(refused["ok"])
        self.assertEqual([item["code"] for item in refused["diagnostics"]], ["GHCLI007_SERVE_UNAUTHORIZED"])
        self.assertEqual(tasks_reconcile.get(path, token, args.lane)["head"], before["head"])
        with mock.patch.object(tasks_reconcile, "github_issue",
                               return_value={"state": "OPEN", "assignees": []}):
            first = tasks_reconcile.reconcile(args)
            second = tasks_reconcile.reconcile(args)
        self.assertEqual(first["heartbeat"], {"sent": [766], "refused": []})
        self.assertEqual(second["heartbeat"]["sent"], [])
        self.assertEqual([item["issue"] for item in second["heartbeat"]["refused"]], [766])
        page = tasks_reconcile.get(path, token, args.lane)
        beats = [event for event in page["events"] if event["kind"]["type"] == "signal_recorded"
                 and event["kind"]["data"].get("kind") == "task.heartbeat"]
        self.assertEqual([event["actor"]["id"] for event in beats], ["codex-4"])

    def test_reconcile_reads_each_sealed_record_once_across_runs(self):
        """#1687: each run used to page the whole journal and open every sealed task record again,
        so its cost grew with history until the scheduled sync never finished. With a record cache
        the next run reads only what was appended since, and a new record is still read."""
        self.claim(766)
        token = Path(self.env["GRAPHHELM_TOKEN_FILE"]).read_text(encoding="utf-8").strip()
        cache = Path(self.tmp.name) / "records.cache.json"
        opened = []
        urlopen = tasks_reconcile._urlopen

        def capture(request, *args, **kwargs):
            if "/evidence/" in request.full_url:
                opened.append(request.full_url)
            return urlopen(request, *args, **kwargs)

        def shape(found):
            return [(kind, doc, event["sequence"]) for kind, doc, event in found]

        with mock.patch.object(tasks_reconcile, "_urlopen", side_effect=capture):
            first = shape(tasks_reconcile.records(self.url, token, "lane-test", cache=cache))
            read_first = len(opened)
            second = shape(tasks_reconcile.records(self.url, token, "lane-test", cache=cache))
            self.assertEqual(len(opened), read_first, "a sealed record already read is not fetched again")
            self.claim(767)
            third = shape(tasks_reconcile.records(self.url, token, "lane-test", cache=cache))
        self.assertGreaterEqual(read_first, 1)
        self.assertEqual(second, first)
        self.assertEqual(len(opened), read_first + 1, "only the new record is fetched")
        self.assertEqual(third[:len(first)], first)
        self.assertEqual([doc["taskId"] for kind, doc, _ in third[len(first):]], ["issue-767"])

        # #1691 review: the cache keeps identifiers, never a task document, and is private.
        stored = json.loads(cache.read_text(encoding="utf-8"))
        for _, doc, _ in stored["records"]:
            self.assertLessEqual(set(doc), set(tasks_reconcile.CACHED_FIELDS), doc)
        self.assertNotIn("branch", cache.read_text(encoding="utf-8"))
        if os.name != "nt":
            self.assertEqual(cache.stat().st_mode & 0o777, 0o600)

        # #1691 review: a cache whose anchor the journal no longer holds is not believed.
        stored["anchor"] = "sha256:" + "0" * 64
        cache.write_text(json.dumps(stored), encoding="utf-8")
        before = len(opened)
        with mock.patch.object(tasks_reconcile, "_urlopen", side_effect=capture):
            fourth = shape(tasks_reconcile.records(self.url, token, "lane-test", cache=cache))
        self.assertEqual(len(opened) - before, len(third), "a foreign anchor reads every record again")
        self.assertEqual(fourth, third)

    def note(self, signal_id, to=None, reply=None, actor="owner"):
        signal = {"id": signal_id, "source": {"type": "user", "id": actor}, "type": "operator_note",
                  "severity": "low", "description": "Status please" if not reply else "Status recorded",
                  "evidence": ["lane-test"], "emittedAt": "2026-10-10T00:00:00Z"}
        if to:
            signal["to"] = to
        if reply:
            signal["replyTo"] = reply
        token = self.owner_token if actor == "owner" else Path(self.env["GRAPHHELM_TOKEN_FILE"]).read_text().strip()
        req = urllib.request.Request(self.url + "/v1/executions/lane-test/signal",
              data=json.dumps({"signal": signal}).encode(), headers={"Authorization": "Bearer " + token,
              "Content-Type": "application/json", "Idempotency-Key": signal_id,
              "X-GraphHelm-Actor": actor, "X-GraphHelm-Actor-Type": "owner" if actor == "owner" else "agent"})
        with urllib.request.urlopen(req, timeout=HANG_BOUND) as response:
            self.assertTrue(json.load(response)["ok"])

    def test_reconcile_records_github_merge_once(self):
        """A fake gh MERGED reply closes one recorded PR in the disposable Runtime."""
        sha = "a" * 40
        reply = {"state": "MERGED", "mergeCommit": {"oid": sha},
                 "closingIssuesReferences": []}
        now = "2026-10-10T00:00:00Z"
        document = {"schema": "graphhelm-task-event-v1", "taskId": "issue-766",
                    "revision": 2, "at": now, "pr": 9001, "headSha": "b" * 40,
                    "journeys": [], "lane": "codex-4", "repo": "stabem/GraphHelm"}
        signal = {"id": "pr-9001-opened", "source": {"type": "user", "id": "codex-4"},
                  "type": "task.pr_opened", "severity": "low", "description": json.dumps(document),
                  "evidence": ["https://github.com/stabem/GraphHelm/pull/9001"], "emittedAt": now}
        token = self.lane_credential("codex-4")
        request = urllib.request.Request(self.url + "/v1/executions/lane-test/signal",
                  data=json.dumps({"signal": signal}).encode(), headers={"Authorization": "Bearer " + token,
                  "Content-Type": "application/json", "Idempotency-Key": "pr-9001-opened",
                  "X-GraphHelm-Actor": "codex-4", "X-GraphHelm-Actor-Type": "agent"})
        with urllib.request.urlopen(request, timeout=HANG_BOUND) as response:
            self.assertTrue(json.load(response)["ok"])
        args = type("Args", (), {"execution": "lane-test", "url": self.url,
                    "token_file": self.env["GRAPHHELM_TOKEN_FILE"],
                    "repo": "stabem/GraphHelm", "lane": "codex-4"})()
        with mock.patch.object(tasks_reconcile, "github", return_value=reply) as github:
            self.assertEqual(tasks_reconcile.reconcile(args)["merged"], [9001])
            self.assertEqual(tasks_reconcile.reconcile(args)["merged"], [])
        github.assert_called_once_with(9001, "stabem/GraphHelm")

    def test_reconcile_finishes_a_pr_opened_by_another_lane(self):
        """#1520: a stopping lane records the merge or close of a PR some other lane opened."""
        args = self.reconcile_args()
        opened = ("task.pr_opened", {"taskId": "issue-766", "pr": 9001,
                  "lane": "codex-9", "repo": "stabem/GraphHelm"}, {})
        merged = {"state": "MERGED", "mergeCommit": {"oid": "a" * 40}, "closingIssuesReferences": []}
        with mock.patch.object(tasks_reconcile, "records", return_value=[opened]),              mock.patch.object(tasks_reconcile, "github", return_value=merged),              mock.patch.object(tasks_reconcile, "post") as post:
            self.assertEqual(tasks_reconcile.reconcile(args)["merged"], [9001])
        post.assert_called_once()

    def test_one_unreadable_pr_does_not_abort_the_reconcile_and_the_batch_is_capped(self):
        """#1520: a failing `gh pr view` is skipped; only the oldest MAX_PRS_PER_STOP are read."""
        args = self.reconcile_args()
        events = [("task.pr_opened", {"taskId": f"issue-{n}", "pr": n, "lane": "codex-9",
                   "repo": "stabem/GraphHelm"}, {}) for n in range(1, 31)]
        merged = {"state": "MERGED", "mergeCommit": {"oid": "a" * 40}, "closingIssuesReferences": []}

        def view(pr, repo):
            if pr == 1:
                raise subprocess.TimeoutExpired("gh", 3)
            return merged
        with mock.patch.object(tasks_reconcile, "records", return_value=events),              mock.patch.object(tasks_reconcile, "github", side_effect=view) as github,              mock.patch.object(tasks_reconcile, "post"):
            result = tasks_reconcile.reconcile(args)
        self.assertEqual(result["unreadable"], [1])
        self.assertEqual(result["merged"], list(range(2, 21)))
        self.assertEqual(github.call_count, 20)

    def test_reconcile_ignores_opened_pr_from_another_repository(self):
        args = type("Args", (), {"execution": "lane-test", "url": self.url,
                    "token_file": self.env["GRAPHHELM_TOKEN_FILE"],
                    "repo": "stabem/GraphHelm", "lane": "codex-4"})()
        opened = ("task.pr_opened", {"taskId": "issue-766", "pr": 9001,
                  "lane": "codex-4", "repo": "someone/else"}, {})
        with mock.patch.object(tasks_reconcile, "records", return_value=[opened]), \
             mock.patch.object(tasks_reconcile, "github") as github:
            self.assertEqual(tasks_reconcile.reconcile(args)["inspected"], 0)
        github.assert_not_called()

    def test_merged_pr_in_other_repository_does_not_suppress_opened_pr(self):
        args = type("Args", (), {"execution": "lane-test", "url": self.url,
                    "token_file": self.env["GRAPHHELM_TOKEN_FILE"],
                    "repo": "stabem/GraphHelm", "lane": "codex-4"})()
        events = [("task.merged", {"taskId": "issue-766", "pr": 9001,
                   "repo": "someone/else"}, {}),
                  ("task.pr_opened", {"taskId": "issue-766", "pr": 9001,
                   "lane": "codex-4", "repo": "stabem/GraphHelm"}, {})]
        reply = {"state": "OPEN", "mergeCommit": None, "closingIssuesReferences": []}
        with mock.patch.object(tasks_reconcile, "records", return_value=events), \
             mock.patch.object(tasks_reconcile, "github", return_value=reply) as github:
            self.assertEqual(tasks_reconcile.reconcile(args)["inspected"], 1)
        github.assert_called_once_with(9001, "stabem/GraphHelm")

    def test_backlog_over_the_cap_is_rotated_so_every_pr_is_checked_within_two_stops(self):
        args = type("Args", (), {"execution": "lane-test", "url": self.url,
                    "token_file": self.env["GRAPHHELM_TOKEN_FILE"],
                    "repo": "stabem/GraphHelm", "lane": "codex-rot"})()
        events = [("task.pr_opened", {"taskId": f"issue-{n}", "pr": n, "lane": "codex-4",
                   "repo": "stabem/GraphHelm"}, {}) for n in range(9001, 9026)]
        seen = []

        def still_open(pr, repo):
            seen.append(pr)
            return {"state": "OPEN", "mergedAt": None, "body": ""}
        for _ in range(2):
            with mock.patch.object(tasks_reconcile, "records", return_value=events),                  mock.patch.object(tasks_reconcile, "github", side_effect=still_open):
                tasks_reconcile.reconcile(args)
        self.assertLessEqual(len(seen) - len(set(seen)), tasks_reconcile.MAX_PRS_PER_STOP)
        self.assertEqual(set(seen), set(range(9001, 9026)))

    def test_closed_unmerged_pr_without_lane_does_not_post_or_crash(self):
        args = type("Args", (), {"execution": "lane-test", "url": self.url,
                    "token_file": self.env["GRAPHHELM_TOKEN_FILE"],
                    "repo": "stabem/GraphHelm", "lane": None})()
        opened = ("task.pr_opened", {"taskId": "issue-766", "pr": 9001,
                  "lane": "codex-4", "repo": "stabem/GraphHelm"}, {})
        with mock.patch.object(tasks_reconcile, "records", return_value=[opened]), \
             mock.patch.object(tasks_reconcile, "github", return_value={"state": "CLOSED", "mergedAt": None, "body": ""}), \
             mock.patch.object(tasks_reconcile, "post_end") as post_end:
            result = tasks_reconcile.reconcile(args)
        self.assertEqual(result["closed"], [])
        post_end.assert_not_called()
    def test_closed_unmerged_pr_is_recorded_once(self):
        args = type("Args", (), {"execution": "lane-test", "url": self.url,
                    "token_file": self.env["GRAPHHELM_TOKEN_FILE"],
                    "repo": "stabem/GraphHelm", "lane": "codex-4"})()
        now = "2026-10-10T00:00:00Z"
        document = {"schema": "graphhelm-task-event-v1", "taskId": "issue-766",
                    "revision": 2, "at": now, "pr": 9001, "headSha": "b" * 40,
                    "journeys": [], "lane": "codex-4", "repo": "stabem/GraphHelm"}
        signal = {"id": "pr-9001-opened", "source": {"type": "user", "id": "codex-4"},
                  "type": "task.pr_opened", "severity": "low", "description": json.dumps(document),
                  "evidence": ["https://github.com/stabem/GraphHelm/pull/9001"], "emittedAt": now}
        token = self.lane_credential("codex-4")
        request = urllib.request.Request(self.url + "/v1/executions/lane-test/signal",
                  data=json.dumps({"signal": signal}).encode(), headers={"Authorization": "Bearer " + token,
                  "Content-Type": "application/json", "Idempotency-Key": "pr-9001-opened",
                  "X-GraphHelm-Actor": "codex-4", "X-GraphHelm-Actor-Type": "agent"})
        with urllib.request.urlopen(request, timeout=HANG_BOUND) as response:
            self.assertTrue(json.load(response)["ok"])
        with mock.patch.object(tasks_reconcile, "github", return_value={"state": "CLOSED", "mergedAt": None, "body": "Superseded by #9002"}):
            result = tasks_reconcile.reconcile(args)
        self.assertEqual(result["closed"], [9001])
        with mock.patch.object(tasks_reconcile, "github") as github:
            self.assertEqual(tasks_reconcile.reconcile(args)["closed"], [])
        github.assert_not_called()
        found = tasks_reconcile.records(args.url, Path(args.token_file).read_text().strip(), args.execution)
        closes = [(kind, doc["revision"], doc["reason"], doc["by"]) for kind, doc, _ in found if kind == "task.closed"]
        self.assertEqual(closes, [("task.closed", 6, "superseded", 9002)])
        # #1544: `observed` is kept when the Runtime under test admits it; an older Runtime gets the
        # close without it (post_closed's fallback). Either way the close is recorded exactly once.
        self.assertIn([doc.get("observed") for kind, doc, _ in found if kind == "task.closed"], ([True], [None]))

    def test_an_observed_close_falls_back_without_the_field_on_an_older_runtime(self):
        """#1544: a Runtime that predates `observed` answers 400; the close is re-sent without it.
        Any other refusal still raises. Cost: no Runtime, two mocked posts."""
        import urllib.error
        calls = []

        def refuse_observed(base, token, execution, kind, task_id, repo, lane, fields, revision=None):
            calls.append(dict(fields))
            if "observed" in fields:
                raise urllib.error.HTTPError("http://127.0.0.1/x", 400, "Bad Request", {}, None)

        with mock.patch.object(tasks_reconcile, "post_end", side_effect=refuse_observed):
            tasks_reconcile.post_closed("http://127.0.0.1:1", "t", "run", "issue-7", "o/r", "lane-a",
                                        {"pr": 7, "reason": "abandoned", "by": 7})
        self.assertEqual(calls, [{"pr": 7, "reason": "abandoned", "by": 7, "observed": True},
                                 {"pr": 7, "reason": "abandoned", "by": 7}])

        def fail(*_args, **_kwargs):
            raise urllib.error.HTTPError("http://127.0.0.1/x", 500, "Server Error", {}, None)

        with mock.patch.object(tasks_reconcile, "post_end", side_effect=fail),              self.assertRaisesRegex(ValueError, "HTTP 500"):
            tasks_reconcile.post_closed("http://127.0.0.1:1", "t", "run", "issue-7", "o/r", "lane-a",
                                        {"pr": 7, "reason": "abandoned", "by": 7})

    def test_a_laneless_scheduled_run_makes_the_board_follow_github(self):
        """#1628: the hidden scheduled run (`--lane graphhelm --adopt-opened`, no lane stopping)
        records, on the disposable Runtime, a merged PR, a closed PR and the forgotten pr_opened
        of an open PR whose `Closes #N` names an open claim. gh is the fixture; admission is real.
        #3199: a PR from another repository, or one whose origin gh did not state, names the same
        claim first and is never adopted."""
        now = "2026-10-10T00:00:00Z"
        token = self.lane_credential("codex-4")

        def opened(issue, pr):
            doc = {"schema": "graphhelm-task-event-v1", "taskId": f"issue-{issue}", "revision": 2, "at": now,
                   "pr": pr, "headSha": "b" * 40, "journeys": [], "lane": "codex-4", "repo": "stabem/GraphHelm"}
            signal = {"id": f"pr-{pr}-opened", "source": {"type": "user", "id": "codex-4"},
                      "type": "task.pr_opened", "severity": "low", "description": json.dumps(doc),
                      "evidence": [f"https://github.com/stabem/GraphHelm/pull/{pr}"], "emittedAt": now}
            req = urllib.request.Request(self.url + "/v1/executions/lane-test/signal",
                  data=json.dumps({"signal": signal}).encode(), headers={"Authorization": "Bearer " + token,
                  "Content-Type": "application/json", "Idempotency-Key": f"pr-{pr}-opened",
                  "X-GraphHelm-Actor": "codex-4", "X-GraphHelm-Actor-Type": "agent"})
            with urllib.request.urlopen(req, timeout=HANG_BOUND) as response:
                self.assertTrue(json.load(response)["ok"])
        self.claim(766)
        opened(766, 9001)
        self.claim(767)
        opened(767, 9002)
        self.claim(768)  # no pr_opened: the lane forgot it
        states = {9001: {"state": "MERGED", "mergedAt": now, "mergeCommit": {"oid": "a" * 40},
                         "closingIssuesReferences": [{"number": 766}]},
                  9002: {"state": "CLOSED", "mergedAt": None, "body": ""}}
        open_prs = [{"number": 8001, "headRefOid": "e" * 40, "closingIssuesReferences": [{"number": 768}],
                     "isCrossRepository": True},
                    {"number": 8002, "headRefOid": "f" * 40, "closingIssuesReferences": [{"number": 768}]},
                    {"number": 9003, "headRefOid": "c" * 40, "closingIssuesReferences": [{"number": 768}],
                     "isCrossRepository": False},
                    {"number": 9004, "headRefOid": "d" * 40, "closingIssuesReferences": [{"number": 999}],
                     "isCrossRepository": False}]

        def gh(argv, **_):  # like the real one, it answers only the fields asked for
            self.assertEqual(argv[:3], ["gh", "pr", "list"])
            asked = argv[argv.index("--json") + 1].split(",")
            rows = [{name: row[name] for name in asked if name in row} for row in open_prs]
            return subprocess.CompletedProcess(argv, 0, json.dumps(rows), "")
        args = type("Args", (), {"execution": "lane-test", "url": self.url,
                    "token_file": self.env["GRAPHHELM_TOKEN_FILE"], "repo": "stabem/GraphHelm",
                    "lane": "graphhelm", "adopt_opened": True})()
        with mock.patch.object(tasks_reconcile, "github", side_effect=lambda pr, repo: states[pr]),              mock.patch.object(tasks_reconcile, "github_issue", return_value={"state": "OPEN", "assignees": []}),              mock.patch.object(tasks_reconcile.subprocess, "run", side_effect=gh):
            result = tasks_reconcile.reconcile(args)
        self.assertEqual((result["merged"], result["closed"], result["adopted"]),
                         ([9001], [9002], {"opened": [9003], "refused": []}))
        found = tasks_reconcile.records(args.url, Path(args.token_file).read_text().strip(), args.execution)
        ends = sorted((kind, doc["pr"]) for kind, doc, _ in found if kind != "task.claimed")
        self.assertEqual(ends, [("task.closed", 9002), ("task.merged", 9001), ("task.pr_opened", 9001),
                                ("task.pr_opened", 9002), ("task.pr_opened", 9003)])
        adopted = [(doc["lane"], doc["taskId"], event["actor"]["id"]) for kind, doc, event in found
                   if kind == "task.pr_opened" and doc["pr"] == 9003]
        self.assertEqual(adopted, [("codex-4", "issue-768", "codex-4")])

    def reconcile_args(self):
        return type("Args", (), {"execution": "lane-test", "url": self.url,
                    "token_file": self.env["GRAPHHELM_TOKEN_FILE"],
                    "repo": "stabem/GraphHelm", "lane": "codex-4"})()

    def claim(self, issue):
        """Record codex-4's `task.claimed` for the issue on the temporary Runtime."""
        now = "2026-10-10T00:00:00Z"
        doc = {"schema": "graphhelm-task-event-v1", "taskId": f"issue-{issue}", "revision": 1,
               "at": now, "lane": "codex-4", "branch": f"issue-{issue}-test", "repo": "stabem/GraphHelm",
               "issue": issue}
        token = self.lane_credential("codex-4")
        signal = {"id": f"claim-{issue}", "source": {"type": "user", "id": "codex-4"},
                  "type": "task.claimed", "severity": "low", "description": json.dumps(doc),
                  "evidence": [f"https://github.com/stabem/GraphHelm/issues/{issue}"], "emittedAt": now}
        req = urllib.request.Request(self.url + "/v1/executions/lane-test/signal",
            data=json.dumps({"signal": signal}).encode(), headers={"Authorization": "Bearer " + token,
            "Content-Type": "application/json", "Idempotency-Key": f"claim-{issue}",
            "X-GraphHelm-Actor": "codex-4", "X-GraphHelm-Actor-Type": "agent"})
        try:
            response = urllib.request.urlopen(req, timeout=HANG_BOUND)
        except urllib.error.HTTPError as error:
            self.fail(f"claim request failed: HTTP {error.code}: {error.read().decode('utf-8', 'replace')}")
        with response:
            answer = json.load(response)
            self.assertTrue(answer["ok"], answer)

    def test_reconcile_releases_an_overdue_claim_as_graphhelm_and_skips_live_ones(self):
        # #1193: the tasks route reports each open pre-PR claim's lease; the reconciler releases
        # the overdue ones as graphhelm (releasedBy), with the lane's credential never involved,
        # and leaves live leases and malformed entries alone. Cost: no Runtime, one mocked call.
        view = {"executionId": "lane-test", "headSequence": 9, "tasks": [], "records": [], "rejected": 0,
                "leases": [
                    {"key": "issue-766#claim-1", "taskId": "issue-766", "lane": "codex-4", "claimSequence": 7,
                     "leaseSeconds": 1800, "expiresAt": "2026-10-14T03:30:00Z", "overdue": True},
                    {"key": "issue-767#claim-1", "taskId": "issue-767", "lane": "codex-5", "claimSequence": 8,
                     "leaseSeconds": 1800, "expiresAt": "2026-10-14T04:30:00Z", "overdue": False},
                    {"key": "bad", "taskId": "issue-768", "lane": "codex-6", "claimSequence": "9", "overdue": True}]}
        credentials = {}
        with mock.patch.object(tasks_reconcile, "post_end") as post_end:
            out = tasks_reconcile.release_overdue(view, "http://127.0.0.1:1", lambda actor: credentials.setdefault(actor, f"cred-{actor}"),
                                                  "lane-test", "stabem/GraphHelm")
        self.assertEqual(out, {"released": [{"taskId": "issue-766", "lane": "codex-4", "claimSequence": 7}], "refused": []})
        self.assertEqual(post_end.call_count, 1)
        args = post_end.call_args.args
        self.assertEqual(args[:2], ("http://127.0.0.1:1", "cred-graphhelm"))
        self.assertEqual(args[2:7], ("lane-test", "released", "issue-766", "stabem/GraphHelm", "graphhelm"))
        self.assertEqual(args[7]["lane"], "codex-4")
        self.assertEqual(args[7]["claimSequence"], 7)
        self.assertEqual(args[7]["releasedBy"], "graphhelm")
        self.assertIn("1800 s lapsed at 2026-10-14T03:30:00Z", args[7]["reason"])
        self.assertEqual(list(credentials), ["graphhelm"])
        # An older Runtime without leases, or an unreachable route (no view), releases nothing and raises nothing.
        for older in ({"tasks": []}, None):
            self.assertEqual(tasks_reconcile.release_overdue(older, "http://127.0.0.1:1", lambda a: "c", "lane-test", "r"),
                             {"released": [], "refused": []})

    def test_reconcile_reports_stalled_prs_with_their_owner(self):
        # #1235: the tasks route's `stalls` (an open PR idle past the budget, with the lane that
        # owes the next step) ride the reconcile reply, so `tasks.reconciled` records them; an
        # older Runtime without the field reports none. Cost: no Runtime, no calls.
        stall = {"key": "issue-1136#pr-1136", "taskId": "issue-1136", "pr": 1136, "reason": "block_unanswered",
                 "owner": "codex-1", "idleSince": "2026-10-13T14:00:00Z", "idleSeconds": 75600}
        self.assertEqual(tasks_reconcile.stalled({"stalls": [stall, "junk"]}),
                         [{key: stall[key] for key in ("taskId", "pr", "reason", "owner", "idleSince", "idleSeconds")}])
        self.assertEqual(tasks_reconcile.stalled({"tasks": []}), [])
        self.assertEqual(tasks_reconcile.stalled(None), [])

    def test_stop_reconcile_heartbeats_an_open_claim_and_the_runtime_owns_the_cooldown(self):
        # #1147: a live lane heartbeats without being told. The first Stop reconcile lands one
        # task.heartbeat for the open pre-PR claim; the second, inside 300 s, is refused by the
        # Runtime's own rule and reconcile still succeeds. On the parent, reconcile has no
        # `heartbeat` key and no heartbeat event exists. Cost: one claim, two reconciles and one
        # event read against the temporary Runtime, under a second.
        args = self.reconcile_args()
        self.claim(766)
        with mock.patch.object(tasks_reconcile, "github_issue", return_value={"state": "OPEN", "assignees": []}):
            first = tasks_reconcile.reconcile(args)
            second = tasks_reconcile.reconcile(args)
        self.assertEqual(first["heartbeat"], {"sent": [766], "refused": []})
        self.assertEqual(second["heartbeat"]["sent"], [])
        self.assertEqual([entry["issue"] for entry in second["heartbeat"]["refused"]], [766])
        self.assertIn("300 seconds", second["heartbeat"]["refused"][0]["message"])
        token = Path(args.token_file).read_text().strip()
        page = tasks_reconcile.get(self.url + "/v1/executions/lane-test/events?after=0&limit=512", token)
        self.assertLessEqual(page["head"], 512, "test execution outgrew one page")
        heartbeats = [event for event in page["events"]
                      if event["kind"]["type"] == "signal_recorded"
                      and event["kind"]["data"].get("kind") == "task.heartbeat"]
        self.assertEqual([event["actor"]["id"] for event in heartbeats], ["codex-4"])

    def test_released_claim_is_recorded_once(self):
        args = self.reconcile_args()
        self.claim(766)
        with mock.patch.object(tasks_reconcile, "github_issue", return_value={"state": "CLOSED", "assignees": []}):
            self.assertEqual(tasks_reconcile.reconcile(args)["released"], [766])
            self.assertEqual(tasks_reconcile.reconcile(args)["released"], [])

    def test_reassigned_issue_releases_only_an_open_claim(self):
        args = type("Args", (), {"execution": "lane-test", "url": self.url,
                    "token_file": self.env["GRAPHHELM_TOKEN_FILE"],
                    "repo": "stabem/GraphHelm", "lane": "codex-4"})()
        claim = ("task.claimed", {"taskId": "issue-766", "lane": "codex-4",
                 "repo": "stabem/GraphHelm"}, {"sequence": 12})
        with mock.patch.object(tasks_reconcile, "records", return_value=[claim]), \
             mock.patch.object(tasks_reconcile, "github_issue", return_value={"state": "OPEN", "assignees": [{"login": "other-lane"}]}), \
             mock.patch.object(tasks_reconcile, "post_end") as post:
            self.assertEqual(tasks_reconcile.reconcile(args)["released"], [766])
        self.assertEqual(post.call_args.args[-1], {"lane": "codex-4", "claimSequence": 12,
                                                   "reason": "Issue reassigned"})

    def test_latest_release_closes_all_earlier_claims_for_same_issue(self):
        args = type("Args", (), {"execution": "lane-test", "url": self.url,
                    "token_file": self.env["GRAPHHELM_TOKEN_FILE"],
                    "repo": "stabem/GraphHelm", "lane": "codex-4"})()
        records = [("task.claimed", {"taskId": "issue-766", "lane": "codex-4",
                    "repo": "stabem/GraphHelm"}, {"sequence": n}) for n in (12, 14)]
        records.append(("task.released", {"taskId": "issue-766", "lane": "codex-4",
                        "repo": "stabem/GraphHelm", "claimSequence": 14}, {"sequence": 15}))
        with mock.patch.object(tasks_reconcile, "records", return_value=records), \
             mock.patch.object(tasks_reconcile, "github_issue", return_value={"state": "CLOSED", "assignees": []}), \
             mock.patch.object(tasks_reconcile, "post_end") as post:
            self.assertEqual(tasks_reconcile.reconcile(args)["released"], [])
        post.assert_not_called()

    def test_release_from_another_issue_does_not_hide_claim(self):
        args = type("Args", (), {"execution": "lane-test", "url": self.url,
                    "token_file": self.env["GRAPHHELM_TOKEN_FILE"],
                    "repo": "stabem/GraphHelm", "lane": "codex-4"})()
        records = [("task.claimed", {"taskId": "issue-766", "lane": "codex-4",
                    "repo": "stabem/GraphHelm"}, {"sequence": 12}),
                   ("task.released", {"taskId": "issue-999", "lane": "codex-4",
                    "repo": "stabem/GraphHelm", "claimSequence": 12}, {"sequence": 13})]
        with mock.patch.object(tasks_reconcile, "records", return_value=records), \
             mock.patch.object(tasks_reconcile, "github_issue", return_value={"state": "CLOSED", "assignees": []}), \
             mock.patch.object(tasks_reconcile, "post_end") as post:
            self.assertEqual(tasks_reconcile.reconcile(args)["released"], [766])
        self.assertEqual(post.call_args.args[-1]["claimSequence"], 12)

    def test_codex_lane_stop_hook_is_byte_identical(self):
        # #1181: the Codex companion carried its own lane_stop_hook.py (hard-coded host), so a fix
        # in one copy did not reach the other. Cost: two file reads.
        claude_copy = (HERE / "lane_stop_hook.py").read_bytes()
        codex_copy = (REPO / "plugins/graphhelm-codex-hooks/hooks/lane_stop_hook.py").read_bytes()
        self.assertEqual(claude_copy, codex_copy, "plugins/graphhelm-codex-hooks/hooks/lane_stop_hook.py differs")

    def test_stop_invokes_configured_cli_reconciliation_and_records_its_reply(self):
        # #1181: the reconciler's JSON was discarded; now a Stop records it as a `tasks.reconciled`
        # signal by the lane. On the parent no such event exists. Cost: one Stop, one event read.
        root = Path(self.tmp.name)
        subprocess.run(["git", "init", "-q", str(root)], check=True, capture_output=True, creationflags=NO_WINDOW)
        subprocess.run(["git", "-C", str(root), "remote", "add", "origin",
                        "git@github.com:stabem/GraphHelm.git"], check=True, capture_output=True, creationflags=NO_WINDOW)
        output = root / "cli-args.txt"
        script = root / "record_cli.py"
        reply = {"ok": True, "command": "tasks.reconcile",
                 "data": {"merged": [9001], "closed": [], "released": [], "heartbeat": {"sent": [766], "refused": []}, "inspected": 1}}
        script.write_text("import sys\nfrom pathlib import Path\n"
                          f"Path({str(output)!r}).open('a').write(' '.join(sys.argv[1:]) + '\\n')\n"
                          f"print({json.dumps(reply)!r})\n")
        if os.name == "nt":
            cli = root / "configured-graphhelm.cmd"
            cli.write_text(f'@echo off\r\n"{sys.executable}" "{script}" %*\r\n')
        else:
            cli = root / "configured-graphhelm"
            cli.write_text(f'#!/bin/sh\nexec "{sys.executable}" "{script}" "$@"\n')
            cli.chmod(0o755)
        self.env["GRAPHHELM_CLI"] = str(cli)
        result = subprocess.run([sys.executable, str(HERE / "lane_stop_hook.py")],
            input=json.dumps({"cwd": str(root), "session_id": "test-session",
                              "stop_hook_active": True}), text=True, capture_output=True,
            env=self.env, timeout=HANG_BOUND, creationflags=NO_WINDOW)
        self.assertEqual(result.returncode, 0, result.stderr)
        calls = output.read_text().splitlines()
        reconcile = next((call for call in calls if call.startswith("tasks reconcile ")), "")
        self.assertIn("tasks reconcile --execution lane-test", reconcile)
        self.assertIn("--lane codex-4", reconcile)
        self.assertIn("--repo stabem/GraphHelm", reconcile)
        token = Path(self.env["GRAPHHELM_TOKEN_FILE"]).read_text().strip()
        page = tasks_reconcile.get(self.url + "/v1/executions/lane-test/events?after=0&limit=512", token)
        recorded = [event for event in page["events"]
                    if event["kind"]["type"] == "signal_recorded"
                    and event["kind"]["data"].get("kind") == "tasks.reconciled"]
        self.assertEqual([event["actor"]["id"] for event in recorded], ["codex-4"])
        evidence_id = recorded[0]["evidenceRefs"][0]["evidenceId"]
        content = tasks_reconcile.get(self.url + f"/v1/executions/lane-test/evidence/{evidence_id}", token)["content"]
        self.assertEqual(json.loads(json.loads(content)["description"]), reply["data"])

    def stop(self, manifest, active=False, session="test-session"):
        # Drive the registered Stop commands, not an unregistered helper. On the parent
        # the Keel hook allows this repeated stop and the addressed note is lost.
        results = []
        manifest = HERE / manifest
        for group in json.loads(manifest.read_text())["hooks"].get("Stop", []):
            for hook in group["hooks"]:
                if hook.get("asyncRewake"):  # #1058: background rewake, driven by its own tests
                    continue
                name = re.search(r"/hooks/([a-z_]+\.py)", hook["command"]).group(1)
                started = time.monotonic()
                args = ["--host=codex"] if "--host=codex" in hook["command"] else []
                result = subprocess.run([sys.executable, str(manifest.parent / name), *args], env=self.env,
                    input=json.dumps({"cwd": self.tmp.name, "session_id": session, "stop_hook_active": active}),
                    text=True, capture_output=True, timeout=HANG_BOUND * time_scale(), creationflags=NO_WINDOW)
                if name in ("lane_stop_hook.py", "stop_hook.py"):  # #1278: one process on Claude
                    self.reminder_seconds = time.monotonic() - started
                self.assertEqual(result.returncode, 0, result.stderr)
                if result.stdout.strip():
                    results.append(json.loads(result.stdout))
        return results

    def test_desktop_session_identity_resolves_from_team_binding(self):
        self.env.pop("GRAPHHELM_EXECUTION_ID")
        self.env.pop("GRAPHHELM_RUNTIME_URL")
        self.env.pop("GRAPHHELM_TOKEN_FILE")
        self.env.pop("GRAPHHELM_ACTOR")
        self.env.pop("GRAPHHELM_EVENTS_KEY", None)
        root = Path(self.tmp.name)
        repo = root / "repo"
        (repo / ".graphhelm").mkdir(parents=True)
        (repo / ".graphhelm/team.json").write_text(json.dumps({
            "executionId": "lane-test", "runtimeUrl": self.url,
            "tokenFile": str(root / "events.agent.token")}))
        home = root / "home"
        self.env["HOME"] = str(home)
        self.env["USERPROFILE"] = str(home)
        self.env["GRAPHHELM_EVENTS_KEY"] = "12" * 32
        self.note("request-desktop", to="codex-4")
        start = {"hook_event_name": "SessionStart", "session_id": "session-desktop",
                 "session_title": "codex-4 - journeys", "cwd": str(repo)}
        start_result = subprocess.run([sys.executable, str(HERE / "session_hook.py"),
            "start", "--host", "claude"], input=json.dumps(start), text=True,
            capture_output=True, env=self.env, timeout=HANG_BOUND, creationflags=NO_WINDOW)
        self.assertEqual(start_result.returncode, 0, start_result.stderr)
        lane_file = home / ".graphhelm/lane-sessions/session-desktop.json"
        self.assertTrue(lane_file.exists())
        self.assertEqual(json.loads(lane_file.read_text())["actor"], "codex-4")
        stop_result = subprocess.run([sys.executable, str(HERE / "lane_stop_hook.py")],
            input=json.dumps({"session_id": "session-desktop", "cwd": str(repo)}),
            text=True, capture_output=True, env=self.env, timeout=HANG_BOUND, creationflags=NO_WINDOW)
        self.assertEqual(stop_result.returncode, 0, stop_result.stderr)
        self.assertEqual(json.loads(stop_result.stdout)["decision"], "block")

        # Session identity is scoped to the session ID even in the same checkout.
        self.note("request-other", to="codex-4")
        other_start = {**start, "session_id": "session-other", "session_title": "codex-5"}
        subprocess.run([sys.executable, str(HERE / "session_hook.py"), "start", "--host", "claude"],
            input=json.dumps(other_start), text=True, capture_output=True, env=self.env,
            timeout=HANG_BOUND, check=True, creationflags=NO_WINDOW)
        other_stop = subprocess.run([sys.executable, str(HERE / "lane_stop_hook.py")],
            input=json.dumps({"session_id": "session-other", "cwd": str(repo)}),
            text=True, capture_output=True, env=self.env, timeout=HANG_BOUND, check=True, creationflags=NO_WINDOW)
        self.assertEqual(other_stop.stdout, "")

        # Invalid titles write no lane identity; absent or incomplete team binding allows.
        invalid_start = {**start, "session_id": "invalid-title", "session_title": "free text title"}
        subprocess.run([sys.executable, str(HERE / "session_hook.py"), "start", "--host", "claude"],
            input=json.dumps(invalid_start), text=True, capture_output=True, env=self.env,
            timeout=HANG_BOUND, check=True, creationflags=NO_WINDOW)
        self.assertFalse((home / ".graphhelm/lane-sessions/invalid-title.json").exists())
        no_identity = subprocess.run([sys.executable, str(HERE / "lane_stop_hook.py")],
            input=json.dumps({"session_id": "invalid-title", "cwd": str(repo)}),
            text=True, capture_output=True, env=self.env, timeout=HANG_BOUND, check=True, creationflags=NO_WINDOW)
        self.assertEqual(no_identity.stdout, "")
        (home / ".graphhelm/lane-sessions/old-session.json").write_text(json.dumps({"actor": "codex-4"}))
        old_time = time.time() - 8 * 24 * 60 * 60
        os.utime(home / ".graphhelm/lane-sessions/old-session.json", (old_time, old_time))
        subprocess.run([sys.executable, str(HERE / "session_hook.py"), "start", "--host", "claude"],
            input=json.dumps({**start, "session_id": "prune-trigger", "session_title": "codex-4"}),
            text=True, capture_output=True, env=self.env, timeout=HANG_BOUND, check=True, creationflags=NO_WINDOW)
        self.assertFalse((home / ".graphhelm/lane-sessions/old-session.json").exists())
        (repo / ".graphhelm/team.json").unlink()
        missing_team = subprocess.run([sys.executable, str(HERE / "lane_stop_hook.py")],
            input=json.dumps({"session_id": "session-desktop", "cwd": str(repo)}),
            text=True, capture_output=True, env=self.env, timeout=HANG_BOUND, check=True, creationflags=NO_WINDOW)
        self.assertEqual(missing_team.stdout, "")

    def test_session_end_removes_desktop_lane_identity(self):
        root = Path(self.tmp.name)
        home = root / "home"
        self.env["HOME"] = str(home)
        self.env["USERPROFILE"] = str(home)
        self.env.pop("GRAPHHELM_ACTOR", None)
        self.env.pop("GRAPHHELM_EXECUTION_ID", None)
        self.env.pop("GRAPHHELM_RUNTIME_URL", None)
        self.env.pop("GRAPHHELM_TOKEN_FILE", None)
        self.env.pop("GRAPHHELM_EVENTS_KEY", None)
        payload = {"hook_event_name": "SessionStart", "session_id": "ended-session",
                   "session_title": "codex-4", "cwd": str(root)}
        start = subprocess.run([sys.executable, str(HERE / "session_hook.py"), "start", "--host", "claude"],
            input=json.dumps(payload), text=True, capture_output=True, env=self.env, timeout=HANG_BOUND, creationflags=NO_WINDOW)
        self.assertEqual(start.returncode, 0, start.stderr)
        lane_file = home / ".graphhelm/lane-sessions/ended-session.json"
        self.assertTrue(lane_file.exists())
        end = subprocess.run([sys.executable, str(HERE / "session_hook.py"), "end", "--host", "claude"],
            input=json.dumps({"hook_event_name": "SessionEnd", "session_id": "ended-session"}),
            text=True, capture_output=True, env=self.env, timeout=HANG_BOUND, creationflags=NO_WINDOW)
        self.assertEqual(end.returncode, 0, end.stderr)
        self.assertFalse(lane_file.exists())

    def test_env_binding_wins_over_desktop_session_identity(self):
        self.env.pop("GRAPHHELM_EVENTS_KEY", None)
        root = Path(self.tmp.name)
        home = root / "home"
        self.env["HOME"] = str(home)
        self.env["USERPROFILE"] = str(home)
        self.env.pop("GRAPHHELM_EXECUTION_ID", None)
        self.env.pop("GRAPHHELM_RUNTIME_URL", None)
        self.env.pop("GRAPHHELM_TOKEN_FILE", None)
        self.env["GRAPHHELM_ACTOR"] = "codex-5"
        (home / ".graphhelm/lane-sessions").mkdir(parents=True)
        (home / ".graphhelm/lane-sessions/env-wins.json").write_text(
            json.dumps({"actor": "codex-4", "at": "2026-10-10T00:00:00Z"}))
        self.env.update(GRAPHHELM_EXECUTION_ID="lane-test", GRAPHHELM_RUNTIME_URL=self.url,
                        GRAPHHELM_TOKEN_FILE=str(root / "events.agent.token"))
        self.note("env-wins-note", to="codex-5")
        result = subprocess.run([sys.executable, str(HERE / "lane_stop_hook.py")],
            input=json.dumps({"session_id": "env-wins", "cwd": str(root)}), text=True,
            capture_output=True, env=self.env, timeout=HANG_BOUND, creationflags=NO_WINDOW)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout)["decision"], "block")

    def test_addressed_pending_note_blocks_once_then_allows_reentry(self):
        self.note("request-1", to="codex-4")
        for manifest in MANIFESTS:
            with self.subTest(manifest=manifest):
                decisions = self.stop(manifest)
                self.assertTrue(any(d.get("decision") == "block" for d in decisions), decisions)
                self.assertIn("read the notes addressed to you", decisions[-1]["reason"])
                self.assertEqual(self.stop(manifest, active=True), [])

    def test_slow_event_pages_still_remind_at_stop(self):
        """A 1.5 s head and page read must fit the Stop scan budget."""
        class Handler(BaseHTTPRequestHandler):
            def do_POST(self):
                read_body(self)
                self.send_error(501)

            def do_GET(self):
                if "/events?" not in self.path:
                    self.send_error(404)
                    return
                time.sleep(1.5)
                events = [] if "limit=1" in self.path else [{
                    "sequence": 1, "actor": {"type": "owner", "id": "owner"},
                    "kind": {"type": "signal_recorded", "data": {
                        "kind": "operator_note", "executionId": "lane-test",
                        "signalId": "slow-request", "to": "codex-4"}}}]
                body = json.dumps({"ok": True, "data": {"head": 1, "events": events}}).encode()
                self.send_response(200)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, *_args):
                pass

        server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.env["GRAPHHELM_RUNTIME_URL"] = f"http://127.0.0.1:{server.server_port}"
        for manifest in (HERE / "codex-hooks.json", MANIFESTS[2]):
            with self.subTest(manifest=manifest):
                decisions = self.stop(manifest)
                self.assertTrue(decisions, "slow addressed note was missed")
                self.assertEqual(decisions[-1]["decision"], "block")

    def test_non_github_origins_still_remind_about_unread_notes(self):
        self.note("origin-note", to="codex-4")
        root = Path(self.tmp.name)
        subprocess.run(["git", "init", "-q", str(root)], check=True, capture_output=True, creationflags=NO_WINDOW)
        for remote in ("ssh://git@github.com/stabem/GraphHelm.git", "https://gitlab.com/a/b.git"):
            with self.subTest(remote=remote):
                subprocess.run(["git", "-C", str(root), "remote", "remove", "origin"], capture_output=True, creationflags=NO_WINDOW)
                subprocess.run(["git", "-C", str(root), "remote", "add", "origin", remote], check=True, creationflags=NO_WINDOW)
                for manifest in MANIFESTS:
                    with self.subTest(manifest=manifest):
                        decisions = self.stop(manifest)
                        self.assertTrue(any(d.get("decision") == "block" for d in decisions), decisions)

    def test_runtime_down_allows_stop(self):
        self.stop_server()
        for manifest in MANIFESTS:
            with self.subTest(manifest=manifest):
                self.assertEqual(self.stop(manifest), [])

    def test_tail_window_and_unreadable_stream(self):
        # HTTP I/O fixture: an append-only execution past the scan cap, malformed
        # JSON, or a stalled peer. No bulk writes or load on any Runtime.
        mode = "long"
        calls = []
        content = json.dumps({"id": "recent-note", "type": "operator_note", "to": "codex-4"})
        digest = hashlib.sha256(content.encode()).hexdigest()

        class Handler(BaseHTTPRequestHandler):
            def do_POST(self):
                read_body(self)
                self.send_error(501)

            def do_GET(self):
                from urllib.parse import parse_qs, urlparse
                calls.append(self.path)
                if mode == "busy":
                    time.sleep(0.05)  # measured team HTTP latency, not CPU load
                if mode == "stall":
                    time.sleep(4)
                    return
                if mode == "invalid":
                    body = b"not json"
                elif "/evidence/" in self.path:
                    evidence_id = self.path.rsplit("/", 1)[-1]
                    envelope = content
                    if mode == "busy":
                        envelope = json.dumps({"id": evidence_id, "type": "operator_note",
                            "to": "codex-4" if evidence_id == "note-4097" else "codex-5"})
                    body = json.dumps({"ok": True, "data": {"evidenceId": evidence_id,
                        "mediaType": "application/json", "content": envelope,
                        "contentSha256": hashlib.sha256(envelope.encode()).hexdigest()}}).encode()
                elif "/events?" not in self.path:  # the ready-step lookup: nothing to report
                    body = json.dumps({"ok": True, "data": {}}).encode()
                else:
                    after = int(parse_qs(urlparse(self.path).query)["after"][0])
                    limit = int(parse_qs(urlparse(self.path).query)["limit"][0])
                    events = [
                        {"sequence": n, "kind": {"type": "execution_started"}}
                        for n in range(after + 1, min(after + limit, 4097) + 1)]
                    if mode == "busy":
                        for event in events:
                            n = event["sequence"]
                            if n > 3797:
                                to = "codex-4" if n == 4097 else "codex-5"
                                envelope = json.dumps({"id": f"note-{n}", "type": "operator_note", "to": to})
                                note_digest = hashlib.sha256(envelope.encode()).hexdigest()
                                event["scope"] = {"projectId": "test", "executionId": "lane-test"}
                                event["correlationId"] = "x" * 128
                                event["causationId"] = "y" * 128
                                event["idempotencyKey"] = "z" * 128
                                event.update(kind={"type": "signal_recorded", "data": {
                                    "kind": "operator_note", "executionId": "lane-test",
                                    "signalId": f"note-{n}", "to": to,
                                    "envelopeSha256": note_digest}}, evidenceRefs=[{
                                        "evidenceId": f"note-{n}", "contentSha256": note_digest}])
                    if mode == "recent" and events and events[-1]["sequence"] == 4097:
                        events[-1] = {"sequence": 4097, "kind": {"type": "signal_recorded",
                            "data": {"kind": "operator_note", "executionId": "lane-test",
                                     "signalId": "recent-note", "to": "codex-4", "envelopeSha256": digest}},
                            "evidenceRefs": [{"evidenceId": "recent-evidence", "contentSha256": digest}]}
                    body = json.dumps({"ok": True, "data": {"head": 4097, "events": events}}).encode()
                    if mode == "busy" and events and events[-1]["sequence"] == 4097:
                        assert len(body) > 256 * 1024  # realistic page exceeds the session-hook cap
                try:
                    self.send_response(200)
                    self.end_headers()
                    self.wfile.write(body)
                except ConnectionError:
                    pass  # expected when the bounded child times out

            def log_message(self, *_args):
                pass

        server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        unanswered = []  # requests the stand-in raised on; a client that hung up is not one

        def record_unanswered(*_args):
            if not isinstance(sys.exc_info()[1], ConnectionError):
                unanswered.append(repr(sys.exc_info()[1]))

        server.handle_error = record_unanswered
        self.addCleanup(lambda: self.assertEqual(unanswered, []))
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.env["GRAPHHELM_RUNTIME_URL"] = f"http://127.0.0.1:{server.server_port}"
        # #1199: the span below is the Stop hook's reminder path (waiter arm + the scan child's
        # event pages at 50 ms each; the cwd has no git remote, so no reconcile runs). 2.0 s is
        # its budget on an idle machine; it is reported below, and the assertion is the GET count.
        budget = 2.0 * time_scale()
        for mode in ("busy", "recent", "long", "invalid", "stall"):
            for manifest in MANIFESTS:
                with self.subTest(mode=mode, manifest=manifest):
                    if mode in ("busy", "recent"):
                        calls.clear()
                        decisions = self.stop(manifest)
                        elapsed = self.reminder_seconds
                        self.assertTrue(any(d.get("decision") == "block" for d in decisions), decisions)
                        if mode == "busy":
                            # #1459: the promise is the tail window (a bounded number of event
                            # pages), which a count observes; the seconds are only reported, since
                            # a loaded host stretches them without the hook reading one page more.
                            self.assertLessEqual(len(calls), 12, calls)
                            self.assertFalse(any("/evidence/" in call for call in calls), calls)
                            print(f"300 notes: {manifest.name}: {elapsed:.3f}s of {budget:.1f}s, {len(calls)} event GETs", flush=True)
                        self.assertEqual(self.stop(manifest, active=True), [])
                    else:
                        self.assertEqual(self.stop(manifest), [])

    def rewake(self, session="test-session"):
        rewakes = [hook for group in json.loads((HERE / "hooks.json").read_text())["hooks"]["Stop"]
                   for hook in group["hooks"] if hook.get("asyncRewake")]
        self.assertEqual(len(rewakes), 1, "Claude registers one background rewake on Stop")
        self.assertIn("/hooks/lane_stop_hook.py\" --rewake", rewakes[0]["command"])
        child = subprocess.Popen([sys.executable, str(HERE / "lane_stop_hook.py"), "--rewake"], env=self.env,
                                 stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                 text=True, creationflags=NO_WINDOW)
        self.addCleanup(lambda: child.poll() is None and (child.kill(), child.wait(timeout=HANG_BOUND)))
        child.stdin.write(json.dumps({"cwd": self.tmp.name, "session_id": session}))
        child.stdin.close()
        return child

    def test_an_openbot_lane_starts_no_background_rewake(self):
        # #2714: an OpenBot lane is woken by the Runtime's webhook; a rewake waiting outside
        # OpenBot cannot start its turn, so it would only leak a process. The control first: the
        # same setup for a lane outside OpenBot has its rewake waiting (a pid file, still alive),
        # so the openbot- lane's immediate exit below is the rule, not an unbound lane.
        self.assertEqual(self.stop(MANIFESTS[0]), [])
        pid_files = lambda: list(self.hook_state_dir.glob("*.rewake.pid"))  # noqa: E731
        control = self.rewake()
        end = time.monotonic() + HANG_BOUND * time_scale()
        while not pid_files() and time.monotonic() < end:
            time.sleep(0.2)
        self.assertTrue(pid_files(), "a lane outside OpenBot has its rewake waiting")
        self.assertIsNone(control.poll())
        control.kill()
        control.wait(timeout=HANG_BOUND)
        for stale in pid_files():
            stale.unlink()
        self.env["GRAPHHELM_ACTOR"] = "openbot-sasuke"
        child = self.rewake()
        try:
            _out, err = child.communicate(timeout=HANG_BOUND * time_scale())
        except subprocess.TimeoutExpired:
            self.fail("an openbot- lane's rewake kept waiting instead of exiting")
        self.assertEqual(child.returncode, 0, err)
        self.assertEqual(pid_files(), [], "no rewake owner was recorded for an openbot- lane")

    def rewake_leaves_a_pid_file(self, **env):
        """Starts a rewake with `env` added; True when it records an owner (it waits), False when it exits."""
        pid_files = lambda: list(self.hook_state_dir.glob("*.rewake.pid"))  # noqa: E731
        self.assertEqual(self.stop(MANIFESTS[0]), [])
        self.env.update(env)
        child = self.rewake()
        end = time.monotonic() + HANG_BOUND * time_scale()
        while child.poll() is None and not pid_files() and time.monotonic() < end:
            time.sleep(0.2)
        waiting = child.poll() is None and bool(pid_files())
        if child.poll() is None:
            child.kill()
            child.wait(timeout=HANG_BOUND)
        for stale in pid_files():
            stale.unlink()
        return waiting

    def test_an_actor_that_only_contains_openbot_dash_still_has_its_rewake(self):
        # #2740: the opt-out is a PREFIX match. A substring match would turn this lane's rewake off.
        self.assertTrue(self.rewake_leaves_a_pid_file(GRAPHHELM_ACTOR="gh-openbot-x"),
                        "an actor that merely contains openbot- keeps its rewake")

    def test_no_waiter_set_to_zero_does_not_opt_out(self):
        # #2740: only GRAPHHELM_NO_WAITER=1 opts out; 0 must not.
        self.assertTrue(self.rewake_leaves_a_pid_file(GRAPHHELM_NO_WAITER="0"),
                        "GRAPHHELM_NO_WAITER=0 keeps the rewake")

    def test_an_idle_lane_is_woken_by_a_note_addressed_to_it(self):
        # #1058: the journey. The lane's turn ends (Stop starts its waiter and the background
        # rewake), it sits idle, the owner asks it; the rewake exits 2, which wakes the host,
        # in seconds (the waiter's ring), not at the fallback scan.
        self.assertEqual(self.stop(MANIFESTS[0]), [])
        child = self.rewake()
        # #2740: since #2699 the rewake's first scan runs at once. Post the note only after that
        # scan has logged, so the wake below comes from the waiter's ring and not from that scan.
        end = time.monotonic() + 25 * time_scale()
        while not list(self.hook_state_dir.glob("*.rewake.log")) and time.monotonic() < end:
            time.sleep(0.1)
        self.assertTrue(list(self.hook_state_dir.glob("*.rewake.log")), "the rewake never took its first scan")
        self.note("status-1", to="codex-4")
        asked = time.monotonic()
        try:
            _out, err = child.communicate(timeout=25 * time_scale())
        except subprocess.TimeoutExpired:
            self.fail("an idle lane was not woken by a note addressed to it")
        latency = time.monotonic() - asked
        self.assertEqual(child.returncode, 2, err)
        self.assertIn("addressed to your lane", err)
        # #2152: the wake carries the note's own text, so the lane can act on it directly.
        self.assertIn("status-1: Status please", err)
        print(f"rewake latency after the note: {latency:.2f}s", flush=True)
        self.assertLess(latency, 10 * time_scale(), "woken within seconds of the note")
        # #2152: the waiter (one process) touched the very file this rewake (another) polls, and
        # the scan it caused left its line: trigger=ring, not the fallback.
        logs = list(self.hook_state_dir.glob("*.rewake.log"))
        self.assertEqual(len(logs), 1, logs)
        self.assertRegex(logs[0].read_text(encoding="utf-8").splitlines()[-1], r" trigger=ring outcome=wake ms=\d+$")
        # Woken once for that note: the next rewake does not repeat it, but a new ask wakes it.
        again = self.rewake()
        self.note("room-1")
        time.sleep(2)
        self.assertIsNone(again.poll(), "a note it was already woken for must not wake it again")
        self.note("status-2", to="codex-4")
        _out, err = again.communicate(timeout=25 * time_scale())
        self.assertEqual(again.returncode, 2, err)

    def test_a_failed_rewake_scan_is_logged_and_retried_within_seconds(self):
        # #2152: a scan that raised used to vanish (`except Exception: continue`) and the lane
        # waited for the next ring or the 30 s fallback. Now it leaves a line naming the exception
        # class and is retried after REWAKE_RETRY_SECONDS.
        module = lane_stop_hook_module()
        self.assertEqual(self.stop(MANIFESTS[0]), [])
        found = {"note-1": {"kind": {"data": {}}}}
        with mock.patch.dict(os.environ, self.env, clear=True),                 mock.patch.object(module, "REWAKE_FALLBACK_SECONDS", 0.5),                 mock.patch.object(module, "scan_notes", side_effect=[TimeoutError("slow"), (found, False)]),                 mock.patch.object(sys, "stderr", io.StringIO()) as err:
            started = time.monotonic()
            code = module.rewake({"cwd": self.tmp.name, "session_id": "retry-session"})
            elapsed = time.monotonic() - started
        self.assertEqual(code, 2)
        self.assertIn("note-1: (text unavailable", err.getvalue())
        self.assertLess(elapsed, 0.5 + module.REWAKE_RETRY_SECONDS + 2 * time_scale())
        lines = next(self.hook_state_dir.glob("*.rewake.log")).read_text(encoding="utf-8").splitlines()
        self.assertRegex(lines[0], r" trigger=fallback outcome=error ms=\d+ error=TimeoutError$")
        self.assertRegex(lines[1], r" trigger=retry outcome=wake ms=\d+$")

    def test_a_failed_scan_is_retried_with_a_growing_delay_up_to_a_cap(self):
        # #2697: a fixed 2 s retry from dozens of lanes kept a slow Runtime saturated.
        module = lane_stop_hook_module()
        self.assertEqual([module.rewake_retry_delay(n) for n in (1, 2, 3, 4)], [2.0, 4.0, 8.0, 16.0])
        self.assertEqual(module.rewake_retry_delay(50), module.REWAKE_RETRY_MAX_SECONDS)

    def test_a_later_scan_reads_only_what_is_new_and_flags_a_ready_hint(self):
        # #2697: the first scan costs a head call plus pages; the next one is a single small page.
        module = lane_stop_hook_module()
        bound = ("exec-1", "token-file", "http://127.0.0.1:1", "http://127.0.0.1:1", None)
        calls = []

        def fake_request(url, token, method, body=None, headers=None, timeout=1.0, max_reply=0):
            calls.append(url)
            if "limit=1" in url:
                return {"data": {"head": 10, "events": []}}
            after = int(url.split("after=")[1].split("&")[0])
            events = [{"sequence": 11, "actor": {"id": "x"}, "kind": {"type": "signal_recorded",
                       "data": {"kind": "task.review_assigned", "executionId": "exec-1", "signalId": "s-11"}}}] if after < 11 else []
            return {"data": {"head": 11, "events": events}}

        state = {}
        with mock.patch.dict(os.environ, {"GRAPHHELM_ACTOR": "lane-a"}),                 mock.patch.object(module, "binding", return_value=bound),                 mock.patch.object(module, "token_from_file", return_value="t"),                 mock.patch.object(module, "request", side_effect=fake_request):
            _notes, hint = module.scan_notes({}, state)
            first_calls = len(calls)
            _notes, hint_again = module.scan_notes({}, state)
        self.assertTrue(hint)
        self.assertFalse(hint_again)
        self.assertEqual(first_calls, 2)  # head, then the page that reaches it
        self.assertEqual(len(calls) - first_calls, 1)  # incremental: one small page, no head call
        self.assertTrue(all("after=0&limit=1" not in url for url in calls[first_calls:]))

    def test_a_ring_with_a_ready_step_wakes_an_idle_lane_once(self):
        # #2697: an assigned review is not a note; rewake used to look at notes only.
        module = lane_stop_hook_module()
        self.assertEqual(self.stop(MANIFESTS[0]), [])
        step = {"issue": 2678, "step": "review", "head": "db1e805c" + "0" * 32, "reason": "assigned review of PR 2691"}
        with mock.patch.dict(os.environ, self.env, clear=True),                 mock.patch.object(module, "REWAKE_FALLBACK_SECONDS", 0.3),                 mock.patch.object(module, "scan_notes", return_value=({}, True)),                 mock.patch.object(module, "_lookup_ready", return_value=[step]),                 mock.patch.object(sys, "stderr", io.StringIO()) as err:
            code = module.rewake({"cwd": self.tmp.name, "session_id": "step-session"})
        self.assertEqual(code, 2)
        self.assertIn("assigned review of PR 2691", err.getvalue())
        self.assertIn("db1e805c", err.getvalue())
        notified = next(self.hook_state_dir.glob("*.rewake.notified")).read_text(encoding="utf-8")
        self.assertIn("step:2678:review:", notified)  # a second rewake for the same head stays quiet

    def test_a_ready_step_already_woken_for_does_not_wake_again(self):
        module = lane_stop_hook_module()
        self.assertEqual(self.stop(MANIFESTS[0]), [])
        step = {"issue": 2678, "step": "review", "head": "a" * 40, "reason": "assigned review of PR 2691"}
        env = {"GRAPHHELM_REWAKE_TEST": "1"}
        with mock.patch.dict(os.environ, {**self.env, **env}, clear=True),                 mock.patch.object(module, "REWAKE_FALLBACK_SECONDS", 0.2),                 mock.patch.object(module, "scan_notes", return_value=({}, True)),                 mock.patch.object(module, "_lookup_ready", return_value=[step]),                 mock.patch.object(sys, "stderr", io.StringIO()):
            self.assertEqual(module.rewake({"cwd": self.tmp.name, "session_id": "again-session"}), 2)
        outcome = []

        def second():
            with mock.patch.dict(os.environ, {**self.env, **env}, clear=True),                     mock.patch.object(module, "REWAKE_FALLBACK_SECONDS", 0.2),                     mock.patch.object(module, "scan_notes", return_value=({}, True)),                     mock.patch.object(module, "_lookup_ready", return_value=[step]),                     mock.patch.object(sys, "stderr", io.StringIO()):
                outcome.append(module.rewake({"cwd": self.tmp.name, "session_id": "again-session"}))

        worker = threading.Thread(target=second, daemon=True)
        worker.start()
        worker.join(2.0)
        self.assertTrue(worker.is_alive(), "the same ready step woke the lane a second time")
        # supersede the waiting rewake so the thread ends
        (next(self.hook_state_dir.glob("*.rewake.pid"))).write_text("0", encoding="ascii")
        worker.join(5.0)

    def test_a_note_that_is_itself_a_reply_does_not_ask_for_a_reply(self):
        # #2697: replies addressed to a lane were counted as requests the lane had to answer.
        module = lane_stop_hook_module()
        bound = ("exec-1", "token-file", "http://127.0.0.1:1", "http://127.0.0.1:1", None)

        def note(sequence, signal_id, reply_to=None):
            data = {"kind": "operator_note", "executionId": "exec-1", "signalId": signal_id, "to": "lane-a"}
            if reply_to:
                data["replyTo"] = reply_to
            return {"sequence": sequence, "actor": {"id": "lane-b", "type": "agent"},
                    "kind": {"type": "signal_recorded", "data": data}}

        def fake_request(url, token, method, body=None, headers=None, timeout=1.0, max_reply=0):
            if "limit=1" in url:
                return {"data": {"head": 2, "events": []}}
            return {"data": {"head": 2, "events": [note(1, "ask-1"), note(2, "answer-1", reply_to="earlier")]}}

        with mock.patch.dict(os.environ, {"GRAPHHELM_ACTOR": "lane-a"}),                 mock.patch.object(module, "binding", return_value=bound),                 mock.patch.object(module, "token_from_file", return_value="t"),                 mock.patch.object(module, "request", side_effect=fake_request):
            notes, _hint = module.scan_notes({}, {})
        self.assertEqual(sorted(notes), ["ask-1"])

    def test_a_rewake_first_scan_takes_the_head_in_one_request_with_the_long_budget(self):
        # #2699: with the Runtime at seconds per request, head + a 4096-event window never fit 5 s.
        module = lane_stop_hook_module()
        bound = ("exec-1", "token-file", "http://127.0.0.1:1", "http://127.0.0.1:1", None)
        calls = []

        def fake_request(url, token, method, body=None, headers=None, timeout=1.0, max_reply=0):
            calls.append((url, timeout))
            if "limit=1" in url:
                return {"data": {"head": 9000, "events": []}}
            return {"data": {"head": 9000, "events": [{"sequence": 9000, "actor": {"id": "x"}, "kind": {"type": "wake_lease"}}]}}

        state = {}
        with mock.patch.dict(os.environ, {"GRAPHHELM_ACTOR": "lane-a"}),                 mock.patch.object(module, "binding", return_value=bound),                 mock.patch.object(module, "token_from_file", return_value="t"),                 mock.patch.object(module, "request", side_effect=fake_request):
            notes, hint = module.scan_notes({}, state, budget=module.REWAKE_SCAN_BUDGET_SECONDS, from_head=True)
        self.assertEqual((notes, hint), ({}, False))
        self.assertEqual(len(calls), 2)  # the head call, then one page of the short look-back
        self.assertTrue(all("after=0&limit=1" not in url or i == 0 for i, (url, _t) in enumerate(calls)))
        self.assertIn(f"after={9000 - module.REWAKE_LOOKBACK_EVENTS}&", calls[1][0])  # no 4096-event window
        self.assertGreater(calls[0][1], module.SCAN_BUDGET_SECONDS)  # more than the Stop hook's 5 s
        self.assertEqual(state["after"], 9000)

    def test_the_rewake_ready_lookup_waits_as_long_as_its_scan(self):
        module = lane_stop_hook_module()
        with mock.patch.object(module, "_lookup_ready", return_value=[]) as lookup:
            module._lookup_ready_for_rewake({"cwd": "x"})
        lookup.assert_called_once_with({"cwd": "x"}, module.REWAKE_SCAN_BUDGET_SECONDS)
        self.assertGreater(module.REWAKE_SCAN_BUDGET_SECONDS, module.LOOKUP_BUDGET_SECONDS)

    def test_a_rewake_makes_its_first_scan_at_once_not_after_the_fallback_interval(self):
        module = lane_stop_hook_module()
        self.assertEqual(self.stop(MANIFESTS[0]), [])
        found = {"note-1": {"kind": {"data": {}}}}
        with mock.patch.dict(os.environ, self.env, clear=True),                 mock.patch.object(module, "REWAKE_FALLBACK_SECONDS", 120.0),                 mock.patch.object(module, "scan_notes", return_value=(found, False)),                 mock.patch.object(sys, "stderr", io.StringIO()):
            started = time.monotonic()
            code = module.rewake({"cwd": self.tmp.name, "session_id": "first-scan-session"})
            elapsed = time.monotonic() - started
        self.assertEqual(code, 2)
        self.assertLess(elapsed, 20 * time_scale())  # far under the 120 s fallback

    def test_no_addressed_note_allows_stop(self):
        self.note("other-1", to="codex-5")
        self.note("room-1")
        self.assertEqual(self.stop(MANIFESTS[0]), [])
        request = urllib.request.Request(self.url + "/v1/executions/lane-test",
                  headers={"Authorization": "Bearer " + self.owner_token})
        with urllib.request.urlopen(request, timeout=HANG_BOUND) as response:
            self.assertIn("codex-4", json.load(response)["data"]["wakeListeners"])

    def test_session_waiter_survives_unrelated_append_and_catches_ask(self):
        session = "session-wake-test"
        script = HERE / "session_hook.py"
        payload = {"hook_event_name": "SessionStart", "session_id": session}
        result = subprocess.run([sys.executable, str(script), "start", "--host", "codex"],
                                input=json.dumps(payload), text=True, env=self.env,
                                capture_output=True, timeout=HANG_BOUND, creationflags=NO_WINDOW)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("UNOBSERVED", result.stdout)
        pid_files = list(Path(self.env.get("GRAPHHELM_HOOK_STATE_DIR", "")).glob("*.waiter.pid"))
        self.assertEqual(len(pid_files), 1)
        pid = int(pid_files[0].read_text())
        def stop_waiter():
            stop_waiter_pid(pid, self.started)
        self.addCleanup(stop_waiter)
        self.assertTrue(session_hook._pid_alive(pid), "wake waiter exited before an append")
        again = subprocess.run([sys.executable, str(script), "start", "--host", "codex"],
                               input=json.dumps(payload), text=True, env=self.env,
                               capture_output=True, timeout=HANG_BOUND, creationflags=NO_WINDOW)
        self.assertEqual(again.returncode, 0, again.stderr)
        self.assertEqual(int(pid_files[0].read_text()), pid)
        self.note("other-2", to="codex-5")
        self.assertTrue(session_hook._pid_alive(pid), "wake waiter exited after unrelated append")
        request = urllib.request.Request(self.url + "/v1/executions/lane-test",
                  headers={"Authorization": "Bearer " + self.owner_token})
        with urllib.request.urlopen(request, timeout=HANG_BOUND) as response:
            self.assertIn("codex-4", json.load(response)["data"]["wakeListeners"])
        # Repeated unrelated rings must leave a listener, including after a
        # waiter exits and Stop has to replace it for this same session.
        stop_waiter_pid(pid, self.started)
        deadline = time.monotonic() + HANG_BOUND
        while session_hook._pid_alive(pid) and time.monotonic() < deadline:
            time.sleep(0.05)
        self.assertFalse(session_hook._pid_alive(pid))
        self.assertEqual(self.stop(MANIFESTS[1], session=session), [])
        replacement = int(pid_files[0].read_text())
        self.assertNotEqual(replacement, pid)
        self.addCleanup(lambda: stop_waiter_pid(replacement, self.started))
        for cycle in range(3):
            self.note(f"other-cycle-{cycle}", to="codex-5")
            deadline = time.monotonic() + HANG_BOUND
            while time.monotonic() < deadline:
                with urllib.request.urlopen(request, timeout=HANG_BOUND) as response:
                    if "codex-4" in json.load(response)["data"]["wakeListeners"]:
                        break
                time.sleep(0.05)
            else:
                self.fail(f"lane lost its wake listener after cycle {cycle}")
        self.note("request-2", to="codex-4")
        self.assertTrue(any(d.get("decision") == "block" for d in self.stop(MANIFESTS[0])))

    def test_shell_launched_waiter_survives_parent_and_stale_heartbeat_until_session_end(self):
        """A quiet live session stays armed; SessionEnd, not heartbeat age, stops its waiter."""
        script = HERE / "session_hook.py"
        payload = json.dumps({"hook_event_name": "SessionStart", "session_id": "shell-host"})
        for shell in (["cmd", "/c"] if os.name == "nt" else ["bash", "-c"] for _ in (0,)):
            command = subprocess.list2cmdline([sys.executable, str(script), "start", "--host", "codex"])
            host_code = ("import subprocess,sys,time; "
                         "p=subprocess.run(sys.argv[1:3]+[sys.argv[3]],input=sys.argv[4],text=True,"
                         f"capture_output=True,timeout={HANG_BOUND}); "
                         "print(p.returncode, flush=True); time.sleep(30)")
            host = subprocess.Popen([sys.executable, "-c", host_code, *shell, command, payload],
                                    env=self.env, stdout=subprocess.PIPE, text=True,
                                    creationflags=NO_WINDOW)
            self.addCleanup(lambda p=host: p.kill() if p.poll() is None else None)
            self.addCleanup(host.stdout.close)
            self.assertEqual(host.stdout.readline().strip(), "0")
            pid_files = list(Path(self.env["GRAPHHELM_HOOK_STATE_DIR"]).glob("*.waiter.pid"))
            self.assertEqual(len(pid_files), 1)
            pid = int(pid_files[0].read_text())
            self.addCleanup(lambda p=pid: stop_waiter_pid(p, self.started))
            self.assertTrue(session_hook._pid_alive(pid), "waiter died with hook shell")
            host.kill()
            host.wait(timeout=HANG_BOUND)
            self.note("host-exit-wake", to="codex-5")
            time.sleep(1)
            self.assertTrue(session_hook._pid_alive(pid), "waiter died with launcher")
            heartbeat = pid_files[0].with_suffix(".alive")
            os.utime(heartbeat, (time.time() - 1900, time.time() - 1900))
            self.note("heartbeat-aged-wake", to="codex-5")
            request = urllib.request.Request(self.url + "/v1/executions/lane-test",
                      headers={"Authorization": "Bearer " + self.owner_token})
            deadline = time.monotonic() + HANG_BOUND
            while time.monotonic() < deadline:
                with urllib.request.urlopen(request, timeout=HANG_BOUND) as response:
                    if "codex-4" in json.load(response)["data"]["wakeListeners"]:
                        break
                time.sleep(0.05)
            else:
                self.fail("live lane lost its wake listener after heartbeat age")
            self.assertTrue(session_hook._pid_alive(pid), "waiter stopped because heartbeat aged")

            ended = subprocess.run([sys.executable, str(script), "end", "--host", "codex"],
                                   input=json.dumps({"hook_event_name": "SessionEnd", "session_id": "shell-host"}),
                                   text=True, env=self.env, capture_output=True, timeout=HANG_BOUND,
                                   creationflags=NO_WINDOW)
            self.assertEqual(ended.returncode, 0, ended.stderr)
            deadline = time.monotonic() + HANG_BOUND
            while session_hook._pid_alive(pid) and time.monotonic() < deadline:
                time.sleep(0.05)
            self.assertFalse(session_hook._pid_alive(pid), "SessionEnd did not stop waiter")

    def test_only_own_reply_clears_pending_note(self):
        self.note("request-1", to="codex-4")
        self.note("wrong-reply", reply="request-1", actor="codex-5")
        self.assertTrue(any(d.get("decision") == "block" for d in self.stop("hooks.json")))
        self.note("own-reply", reply="request-1", actor="codex-4")
        self.assertEqual(self.stop("hooks.json"), [])
        self.note("request-2", to="codex-4")
        self.assertEqual(self.stop("hooks.json")[-1]["decision"], "block")

    def test_a_note_older_than_the_bounded_age_is_skipped_and_named(self):
        # #2684: the Runtime stamps a note's event on receipt, so age is made by a tiny bound.
        self.env["GRAPHHELM_NOTE_MAX_AGE_SECONDS"] = "1"
        self.note("old-request", to="codex-4")
        time.sleep(2.5)
        self.assertEqual(self.stop("hooks.json"), [])

    def test_a_recent_note_still_blocks_with_the_default_bound(self):
        self.note("fresh-request", to="codex-4")
        self.assertEqual(self.stop("hooks.json")[-1]["decision"], "block")

    def test_note_is_stale_reads_the_runtime_nanosecond_stamp(self):
        import lane_stop_hook
        from datetime import datetime, timezone
        now = datetime(2026, 11, 9, tzinfo=timezone.utc)
        self.assertTrue(lane_stop_hook.note_is_stale({"occurredAt": "2026-10-30T00:58:45.688350500Z"}, now))
        self.assertFalse(lane_stop_hook.note_is_stale({"occurredAt": "2026-11-08T12:00:00.5Z"}, now))
        self.assertFalse(lane_stop_hook.note_is_stale({"occurredAt": "not a time"}, now))
        self.assertFalse(lane_stop_hook.note_is_stale({}, now))


class ReconcileRefusedRecordTests(unittest.TestCase):
    """#3027: a Runtime that refuses one record with an HTTP error costs that record, not the run.
    A stub Runtime on loopback answers 409 to the first write and 200 to the others; GitHub and the
    journal are fixtures; the reconciler runs through main() with its --log."""

    def run_against_stub(self, refuse_first):
        folder = Path(self.enterContext(tempfile.TemporaryDirectory()))
        token = folder / "events.agent.graphhelm.token"
        token.write_text("secret-token-value", encoding="utf-8")
        log = folder / "sync.log"
        written = []

        class Stub(BaseHTTPRequestHandler):
            def do_POST(self):
                body = json.loads(read_body(self))
                written.append(json.loads(body["signal"]["description"])["pr"])
                refuse = refuse_first and len(written) == 1
                payload = ({"ok": False, "diagnostics": [{"severity": "error", "code": "GHE003_STUB_CONFLICT",
                                                          "message": "secret-token-value"}]}
                           if refuse else {"ok": True})
                self.send_response(409 if refuse else 200)
                self.end_headers()
                self.wfile.write(json.dumps(payload).encode())

            def log_message(self, *_args):
                pass

        server = ThreadingHTTPServer(("127.0.0.1", 0), Stub)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        found = [("task.pr_opened", {"taskId": f"issue-{pr}", "pr": pr, "repo": "o/r", "lane": "x"}, {})
                 for pr in (11, 12, 13)]
        merged = {"state": "MERGED", "mergeCommit": {"oid": "a" * 40}, "mergedAt": "2026-01-01T00:00:00Z",
                  "closingIssuesReferences": []}
        argv = ["tasks_reconcile.py", "--execution", "gh-team", "--url", f"http://127.0.0.1:{server.server_port}",
                "--token-file", str(token), "--repo", "o/r", "--lane", "graphhelm", "--log", str(log)]
        out, err = io.StringIO(), io.StringIO()
        with mock.patch.object(sys, "argv", argv), \
                mock.patch.object(tasks_reconcile, "records", return_value=found), \
                mock.patch.object(tasks_reconcile, "github", return_value=merged), \
                mock.patch.object(sys, "stdout", new=out), mock.patch.object(sys, "stderr", new=err):
            code = tasks_reconcile.main()
        return code, out.getvalue(), err.getvalue(), log.read_text(encoding="utf-8"), written

    def test_one_refused_record_is_named_and_the_others_are_recorded(self):
        code, out, err, log, written = self.run_against_stub(refuse_first=True)
        self.assertEqual(written, [11, 12, 13])
        reply = json.loads(out)
        self.assertEqual(reply["merged"], [12, 13])
        self.assertEqual(reply["refused"], [{"kind": "merged", "taskId": "issue-11", "status": 409,
                                             "code": "GHE003_STUB_CONFLICT", "pr": 11}])
        self.assertNotEqual(code, 0)
        self.assertIn("GHE003_STUB_CONFLICT", log)
        self.assertNotIn("secret-token-value", out + err + log)

    def test_a_refused_release_is_also_listed_for_the_run_and_keeps_its_own_entry(self):
        refusal = urllib.error.HTTPError("http://127.0.0.1/x", 409, "Conflict", {}, io.BytesIO(
            b'{"diagnostics":[{"code":"GHE003_STUB_CONFLICT"}]}'))
        view = {"leases": [{"lane": "codex-1", "taskId": "issue-5", "claimSequence": 3, "overdue": True}]}
        report = []
        with mock.patch.object(tasks_reconcile, "post_end", side_effect=refusal):
            out = tasks_reconcile.release_overdue(view, "http://127.0.0.1:1", lambda actor: "t", "run",
                                                  "o/r", report=report)
        self.assertEqual(len(out["refused"]), 1)
        self.assertEqual(report, [{"kind": "released", "taskId": "issue-5", "status": 409,
                                   "code": "GHE003_STUB_CONFLICT"}])

    def test_a_run_the_runtime_accepts_prints_no_refused_field_and_exits_zero(self):
        code, out, _err, _log, _written = self.run_against_stub(refuse_first=False)
        reply = json.loads(out)
        self.assertEqual((code, reply["merged"], "refused" in reply), (0, [11, 12, 13], False))


if __name__ == "__main__":
    unittest.main()
