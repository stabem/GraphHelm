"""Drive pr_mark.py by its command line: a temporary repository, a fake `gh`, a fake runner beside it."""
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
sys.path.insert(0, str(HERE))
import pr_mark  # noqa: E402  (found beside this file)

FAKE_GH = r'''
import json, sys
from pathlib import Path
store = Path(__file__).with_name("gh.json")
data = json.loads(store.read_text(encoding="utf-8"))
args = sys.argv[1:]
if args[:2] == ["pr", "list"]:
    print(json.dumps(data["pulls"]))
elif args[:2] == ["pr", "view"]:
    if data.get("viewFails"):
        sys.exit("HTTP 502")
    shown = [pull for pull in data["pulls"] if str(pull["number"]) == args[2]]
    print(json.dumps({"state": "OPEN" if shown else "CLOSED",
                      "headRefOid": shown[0]["headRefOid"] if shown else None}))
elif args[0] == "api" and "--method" in args:
    body = json.load(sys.stdin)
    data["statuses"].setdefault(args[1].rsplit("/", 1)[1], []).insert(0, body)
    store.write_text(json.dumps(data), encoding="utf-8")
elif args[0] == "api":
    print(json.dumps(data["statuses"].get(args[1].split("/")[-2], [])))
else:
    sys.exit("unexpected gh " + " ".join(args))
'''

FAKE_RUNNER = r'''
import json, os, subprocess, sys, time
from pathlib import Path
beside = Path(__file__).parent
RULE = False  # a test turns this on: the missing selector rule has landed
args = sys.argv[1:]
value = lambda flag: args[args.index(flag) + 1]
tree, head = Path(value("--repo")), value("--head")
actual = subprocess.run(["git", "-C", str(tree), "rev-parse", "HEAD"], capture_output=True, text=True,
                        timeout=60, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0)).stdout.strip()
plan = json.loads((tree / "plan.json").read_text(encoding="utf-8"))
with (beside / "bases.log").open("a", encoding="utf-8") as log:
    log.write(f"{'plan' if '--plan' in args else 'run'} {head} {value('--base')}\n")
if "--plan" in args:
    steps = plan["steps"]
    if steps == "diff":  # one step for each file that differs from the base the pass named
        changed = subprocess.run(["git", "-C", str(tree), "diff", "--name-only", value("--base") + "..." + head],
                                 capture_output=True, text=True, timeout=60, check=True,
                                 creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0)).stdout.split()
        steps = len(changed)
    report = {"status": "planned", "plan": {"steps": [{}] * steps}}
else:
    with (beside / "runs.log").open("a", encoding="utf-8") as log:
        log.write(head + "\n")
    (beside / "env.json").write_text(json.dumps(dict(os.environ)), encoding="utf-8")
    (beside / "base.txt").write_text(value("--base"), encoding="utf-8")
    act = plan["act"]
    if "main" in plan:  # origin's main moves while this head runs; an empty value takes it away
        ref = "refs/heads/main"
        moved = ["update-ref", ref, plan["main"]] if plan["main"] else ["update-ref", "-d", ref]
        subprocess.run(["git", "-C", str(beside.parents[2] / "origin.git"), *moved], timeout=60, check=True,
                       creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
    if act == "arrive":  # another pull request is opened while this one runs
        data = json.loads((beside / "gh.json").read_text(encoding="utf-8"))
        data["pulls"].append(plan["arrives"])
        (beside / "gh.json").write_text(json.dumps(data), encoding="utf-8")
    if act == "crash":
        sys.exit(3)
    if act == "wait":
        while not (beside / "release").exists():
            time.sleep(0.05)
        (beside / "released").write_text("", encoding="utf-8")
    if act == "push":
        data = json.loads((beside / "gh.json").read_text(encoding="utf-8"))
        data["pulls"][0]["headRefOid"] = plan["next"]
        (beside / "gh.json").write_text(json.dumps(data), encoding="utf-8")
    if act == "litter":
        (tree / "litter.txt").write_text("left behind", encoding="utf-8")
    long = [r"C:\Program Files\Py\python.exe", "/home/someone/wt/tools/test_a.py",
            r"--config=C:\Users\someone\c.toml", "open('D:/gh/x/y.py')", "open('C:/Users/John Doe/x.py')",
            "open('/home/John Doe/z.py')", "tools/test_b.py"] + ["filter_word"] * 30
    done = [{"index": 0, "argv": ["cargo", "fmt"], "returncode": 0}]
    if act == "red":
        done.append({"index": 1, "argv": long, "returncode": 1})
    status = {"red": "failed", "incomplete": "incomplete", "budget": "budgetExceeded"}.get(act, "passed")
    report = {"status": status, "completed": done, "error": r"secret detail C:\Users\someone"}
    if act == "norule" and not RULE:
        report = {"status": "incomplete", "error": "selector returned unmapped paths"}
    report.update(plan.get("report", {}))
report.update({"headBefore": actual, "headAfter": actual})
report.update({key: "0" * 40 for key in plan.get("elsewhere", [])})
Path(value("--output")).write_text(json.dumps(report), encoding="utf-8")
'''


def run(*command, cwd=None, env=None, timeout=120):
    return subprocess.run([str(part) for part in command], cwd=cwd, env=env, capture_output=True, text=True,
                          encoding="utf-8", stdin=subprocess.DEVNULL, timeout=timeout, creationflags=NO_WINDOW)


class World:
    """One origin with pull request refs, its primary clone, and a copy of the poller with fakes beside it."""

    def __init__(self, root):
        self.root = root
        self.tools = root / "poller" / "tools" / "reached-tests"
        self.tools.mkdir(parents=True)
        for name in ("pr_mark.py", "main_whole_run.py"):
            shutil.copy(HERE / name, self.tools / name)
        (self.tools / "run_reached.py").write_text(FAKE_RUNNER, encoding="utf-8")
        (self.tools / "gh.py").write_text(FAKE_GH, encoding="utf-8")
        self.data = {"pulls": [], "statuses": {}}
        self.save()
        binary = root / "bin"
        binary.mkdir()
        if os.name == "nt":
            (binary / "gh.cmd").write_text(f'@"{sys.executable}" "{self.tools / "gh.py"}" %*\n', encoding="utf-8")
        else:
            (binary / "gh").write_text(f'#!/bin/sh\nexec "{sys.executable}" "{self.tools / "gh.py"}" "$@"\n',
                                       encoding="utf-8")
            (binary / "gh").chmod(0o755)
        self.env = dict(os.environ, PATH=str(binary) + os.pathsep + os.environ["PATH"],
                        GIT_AUTHOR_NAME="Fixture", GIT_AUTHOR_EMAIL="fixture@example.invalid",
                        GIT_COMMITTER_NAME="Fixture", GIT_COMMITTER_EMAIL="fixture@example.invalid")
        for name in ("MAIN_WHOLE_RUN_REEXEC", "PYTHONDONTWRITEBYTECODE"):  # the scheduled task has neither
            self.env.pop(name, None)
        origin, self.repo, self.seed = root / "origin.git", root / "primary", root / "seed"
        self.git(root, "init", "--bare", "--initial-branch=main", origin)
        self.git(root, "clone", origin, self.seed)
        self.main = self.commit({"plan.json": {"steps": 1, "act": "green"}}, branch="main")
        self.git(root, "clone", origin, self.repo)

    def git(self, cwd, *args):
        done = run("git", "-c", "core.hooksPath=NUL", *args, cwd=cwd, env=self.env)
        if done.returncode:
            raise AssertionError(done.stderr)
        return done.stdout.strip()

    def commit(self, files, branch):
        self.git(self.seed, "checkout", "-B", branch)
        for name, value in files.items():
            path = self.seed / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(value if isinstance(value, str) else json.dumps(value), encoding="utf-8")
        self.git(self.seed, "add", ".")
        self.git(self.seed, "commit", "--allow-empty", "-m", "fixture")
        self.git(self.seed, "push", "--force", "origin", branch)
        return self.git(self.seed, "rev-parse", "HEAD")

    def pull(self, number, act, steps=1, fork=False, **extra):
        self.git(self.seed, "checkout", "-B", f"pr-{number}", self.main)
        sha = self.commit({"plan.json": dict(act=act, steps=steps, **extra), "n": str(number)}, f"pr-{number}")
        self.git(self.seed, "push", "--force", "origin", f"{sha}:refs/pull/{number}/head")
        self.load()
        self.data["pulls"] = [p for p in self.data["pulls"] if p["number"] != number]
        self.data["pulls"].append({"number": number, "headRefOid": sha, "isCrossRepository": fork})
        self.save()
        return sha

    def load(self):
        self.data = json.loads((self.tools / "gh.json").read_text(encoding="utf-8"))

    def save(self):
        (self.tools / "gh.json").write_text(json.dumps(self.data), encoding="utf-8")

    def command(self, *extra, script=None):
        return [sys.executable, str(script or self.tools / "pr_mark.py"), "--repo", str(self.repo),
                "--root", str(self.root / "slots"), *extra]

    def mark(self, *extra, env=None, script=None):
        return run(*self.command(*extra, script=script), env=dict(self.env, **(env or {})))

    def constant(self, name, value):
        """Give the copy of the poller another value for one module constant."""
        script = self.tools / "pr_mark.py"
        lines = script.read_text(encoding="utf-8").split("\n")
        hit = [index for index, line in enumerate(lines) if line.startswith(f"{name} = ")]
        assert len(hit) == 1, name
        lines[hit[0]] = f"{name} = {value}"
        script.write_text("\n".join(lines), encoding="utf-8")

    def marks(self, sha):
        """(state, description) oldest first."""
        self.load()
        return [(row["state"], row["description"]) for row in reversed(self.data["statuses"].get(sha, []))]

    def newer_main(self, files):
        """A commit of `files` new files on top of main, held by origin and not yet main."""
        return self.commit({f"main-{index}": "main gained this" for index in range(files)}, "next")

    def bases(self, sha):
        """(plan or run, base) for each call of the runner on `sha`, oldest first."""
        lines = (self.tools / "bases.log").read_text(encoding="utf-8").splitlines()
        return [(mode, base) for mode, head, base in map(str.split, lines) if head == sha]

    def runs(self):
        log = self.tools / "runs.log"
        return log.read_text(encoding="utf-8").split() if log.exists() else []


class PullRequestMarks(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="pr mark ", ignore_cleanup_errors=True)
        self.addCleanup(temp.cleanup)
        self.world = World(Path(temp.name))

    def ok(self, done):
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        return done

    def test_green_and_red_are_marked_smallest_plan_first_and_never_run_again(self):
        world = self.world
        red = world.pull(1, "red", steps=9)
        green = world.pull(2, "green", steps=2)
        self.ok(world.mark())
        self.assertEqual(world.runs(), [green, red])
        self.assertEqual(world.marks(green), [("pending", "queued: 2 steps"), ("pending", "running the reached tests"),
                                              ("success", "passed: 1 steps")])
        state, words = world.marks(red)[-1]
        self.assertEqual(state, "failure")
        self.assertTrue(words.startswith("failed: python.exe test_a.py --config=c.toml open('y.py') open('x.py') open('z.py') "
                                         "tools/test_b.py filter_word"), words)
        self.assertEqual(len(words), 140)
        self.assertNotIn("someone", words)
        self.assertNotIn("Doe", words)
        self.ok(world.mark())
        self.assertEqual(world.runs(), [green, red])

    def test_a_short_head_that_arrives_during_a_run_goes_before_a_longer_waiting_one(self):
        world = self.world
        short = world.pull(3, "green", steps=2)
        arrives = world.data["pulls"].pop()
        world.save()
        first = world.pull(1, "arrive", steps=1, arrives=arrives)
        longer = world.pull(2, "green", steps=9)
        self.ok(world.mark())
        self.assertEqual(world.runs(), [first, short, longer])

    def test_a_head_that_arrives_after_main_moved_is_planned_and_run_on_the_new_main(self):
        world = self.world
        old = world.main
        world.main = newer = world.newer_main(20)
        short = world.pull(3, "green", steps="diff")
        arrives = world.data["pulls"].pop()
        world.save()
        world.main = old
        first = world.pull(1, "arrive", steps=1, arrives=arrives, main=newer)
        longer = world.pull(2, "green", steps=9)
        self.ok(world.mark())
        self.assertEqual(world.marks(short)[0], ("pending", "queued: 2 steps"))
        self.assertEqual(world.bases(short), [("plan", newer), ("run", newer)])
        self.assertEqual(world.bases(longer), [("plan", old), ("run", old)])
        self.assertEqual(world.runs(), [first, short, longer])

    def test_a_head_that_arrives_while_main_cannot_be_read_is_taken_in_at_the_next_reading(self):
        world = self.world
        old = world.main
        world.main = newer = world.newer_main(20)
        late = world.pull(4, "green", steps="diff")
        arrives = world.data["pulls"].pop()
        world.save()
        world.main = old
        first = world.pull(1, "arrive", steps=1, arrives=arrives, main="")
        second = world.pull(2, "green", steps=5, main=newer)
        third = world.pull(3, "green", steps=9)
        self.ok(world.mark())
        self.assertEqual(world.runs(), [first, second, late, third])
        self.assertEqual(world.bases(late), [("plan", newer), ("run", newer)])
        self.assertEqual([words for _, words in world.marks(late) if words.startswith("queued")], ["queued: 2 steps"])

    def test_a_head_that_waited_more_than_two_hours_goes_before_a_shorter_one(self):
        world = self.world
        long = world.pull(1, "green", steps=9)
        short = world.pull(2, "green", steps=2)
        work = world.root / "slots" / "pr-mark"
        work.mkdir(parents=True)
        (work / "state.json").write_text(json.dumps({long: {"since": time.time() - 3 * 3600}}), encoding="utf-8")
        self.ok(world.mark())
        self.assertEqual(world.runs(), [long, short])

    def until(self, condition):
        deadline = time.monotonic() + 60
        while not condition():
            self.assertLess(time.monotonic(), deadline, "the pass or its runner never got there")
            time.sleep(0.05)

    def test_a_run_stops_when_its_pull_request_moves_on_or_closes(self):
        for change in ("moved", "closed"):
            with self.subTest(change=change):
                self.setUp()
                world = self.world
                world.constant("WATCH_SECONDS", 1)
                sha = world.pull(1, "wait")
                release = world.tools / "release"
                running = subprocess.Popen(world.command(), env=world.env, stdout=subprocess.DEVNULL,
                                           stderr=subprocess.DEVNULL, creationflags=NO_WINDOW)
                try:
                    self.until(world.runs)
                    world.load()
                    if change == "moved":
                        world.data["pulls"][0]["headRefOid"] = "1" * 40
                    else:
                        world.data["pulls"] = []
                    world.save()
                    self.assertEqual(running.wait(timeout=60), 0)  # nobody released the runner
                    release.write_text("", encoding="utf-8")
                    time.sleep(2)  # a runner still alive would notice the release at once
                    self.assertFalse((world.tools / "released").exists())
                finally:
                    release.write_text("", encoding="utf-8")
                    running.wait(timeout=60)
                self.assertEqual(world.marks(sha)[-1],
                                 ("pending", "stopped: the pull request no longer shows this head"))
                record = json.loads((world.root / "slots" / "pr-mark" / "state.json").read_text(encoding="utf-8"))
                self.assertNotIn("attempts", record[sha])

    def test_a_github_that_does_not_answer_never_stops_a_run(self):
        world = self.world
        world.constant("WATCH_SECONDS", 1)
        sha = world.pull(1, "wait")
        world.load()
        world.data["viewFails"] = True
        world.save()
        log = world.root / "pass.log"
        with log.open("wb") as stream:
            running = subprocess.Popen(world.command(), env=dict(world.env, PYTHONUNBUFFERED="1"), stdout=stream,
                                       stderr=subprocess.STDOUT, creationflags=NO_WINDOW)
            try:
                self.until(lambda: log.read_bytes().count(b"no answer") >= 2 or running.poll() is not None)
            finally:
                (world.tools / "release").write_text("", encoding="utf-8")
                running.wait(timeout=60)
        self.assertEqual(world.marks(sha)[-1], ("success", "passed: 1 steps"))

    def test_no_verdict_is_an_error_retried_twice_and_no_more(self):
        world = self.world
        unknown = "incomplete: cause not recognised, see the pass report"
        heads = {unknown: world.pull(1, "incomplete"), "out of budget": world.pull(2, "budget"),
                 "crashed without a report": world.pull(3, "crash")}
        for _ in range(4):
            self.ok(world.mark())
        for words, sha in heads.items():
            errors = [text for state, text in world.marks(sha) if state == "error"]
            self.assertEqual(errors, [f"no verdict, run {words} (attempt {n})" for n in (1, 2, 3)])
            self.assertEqual(world.runs().count(sha), 3)

    def test_a_report_for_another_head_is_no_verdict(self):
        world = self.world
        heads = [world.pull(1, "green", elsewhere=["headBefore"]), world.pull(2, "green", elsewhere=["headAfter"]),
                 world.pull(3, "red", elsewhere=["headBefore", "headAfter"])]
        self.ok(world.mark())
        for sha in heads:
            self.assertEqual(world.marks(sha)[-1],
                             ("error", "no verdict, run incomplete: the report is for another head (attempt 1)"))

    def test_a_checkout_that_keeps_failing_ends_in_error_and_stays_there(self):
        world = self.world
        planned = world.pull(1, "incomplete")  # its plan is cached before its ref goes away
        unplanned = world.pull(2, "green")
        healthy = world.pull(3, "green")
        origin = world.root / "origin.git"
        world.git(origin, "update-ref", "-d", "refs/pull/2/head")
        world.mark()
        self.assertEqual([state for state, _ in world.marks(healthy)][-1:], ["success"])
        world.git(origin, "update-ref", "-d", "refs/pull/1/head")
        for _ in range(3):
            world.mark()
        settled = [world.marks(planned), world.marks(unplanned)]
        world.mark()
        self.assertEqual([world.marks(planned), world.marks(unplanned)], settled)
        blocked = "no verdict, run blocked before any step: the head could not be checked out (attempt {})"
        unknown = "no verdict, run incomplete: cause not recognised, see the pass report (attempt 1)"
        for marks, first in zip(settled, (unknown, blocked.format(1))):
            self.assertEqual([words for state, words in marks if state == "error"],
                             [first, blocked.format(2), blocked.format(3)])
            self.assertEqual(marks[-1][0], "error")

    def test_a_rerun_by_hand_says_an_earlier_attempt_was_red(self):
        world = self.world
        sha = world.pull(1, "red")
        other = world.pull(2, "green")
        self.ok(world.mark())
        self.ok(world.mark("--pr", "1"))
        self.assertEqual(world.runs().count(sha), 2)
        self.assertEqual(world.runs().count(other), 1)
        self.assertTrue(world.marks(sha)[-1][1].startswith("earlier attempt was red; failed: "))

    def test_a_fork_head_runs_only_when_its_pull_request_is_named(self):
        world = self.world
        sha = world.pull(7, "green", fork=True)
        self.ok(world.mark())
        self.assertEqual((world.runs(), world.marks(sha)), ([], []))
        self.ok(world.mark("--pr", "7"))
        self.assertEqual(world.marks(sha)[-1][0], "success")

    def test_a_head_that_moves_during_the_run_keeps_the_verdict_of_what_ran(self):
        world = self.world
        new = world.pull(1, "red")
        world.git(world.seed, "push", "origin", f"{new}:refs/heads/kept")
        old = world.pull(1, "push", next=new)
        world.git(world.seed, "push", "--force", "origin", f"{old}:refs/pull/1/head")
        self.ok(world.mark())
        self.assertEqual(world.marks(old)[-1][0], "success")
        self.assertEqual(world.marks(new), [])
        world.git(world.seed, "push", "--force", "origin", f"{new}:refs/pull/1/head")
        self.ok(world.mark())
        self.assertEqual(world.marks(new)[-1][0], "failure")

    def test_a_second_pass_leaves_while_one_runs(self):
        world = self.world
        sha = world.pull(1, "wait")
        first = subprocess.Popen(world.command(), env=world.env, stdout=subprocess.DEVNULL,
                                 stderr=subprocess.DEVNULL, creationflags=NO_WINDOW)
        try:
            deadline = time.monotonic() + 60
            while not world.runs():
                self.assertLess(time.monotonic(), deadline, "the first pass never started its run")
                time.sleep(0.05)
            before = world.marks(sha)
            second = self.ok(world.mark())
            self.assertIn("another pass is running", second.stdout)
            self.assertEqual(world.marks(sha), before)
        finally:
            (world.tools / "release").write_text("", encoding="utf-8")
            first.wait(timeout=60)
        self.assertEqual(world.marks(sha)[-1][0], "success")

    def test_the_tests_get_no_token_or_key(self):
        world = self.world
        world.pull(1, "green")
        planted = {"GH_TOKEN": "x", "GITHUB_TOKEN": "x", "ANTHROPIC_API_KEY": "x", "NPM_TOKEN": "x",
                   "DB_PASSWORD": "x", "CLIENT_SECRET": "x", "AZURE_PAT": "x", "SENTRY_DSN": "x",
                   "PGPASS": "x", "PRIVATEKEY": "x", "api-key": "x"}
        self.ok(world.mark(env=planted))
        seen = json.loads((world.tools / "env.json").read_text(encoding="utf-8"))
        self.assertEqual(sorted({name.upper() for name in planted} & {name.upper() for name in seen}), [])
        self.assertIn("PATH", {name.upper() for name in seen})

    def test_a_tree_left_dirty_is_set_aside_and_the_next_head_still_runs(self):
        world = self.world
        first = world.pull(1, "litter", steps=1)
        second = world.pull(2, "green", steps=2)
        self.ok(world.mark())
        self.assertEqual(world.marks(first)[-1][0], "success")
        self.assertEqual(world.marks(second)[-1][0], "success")
        aside = list((world.root / "slots" / "pr-mark").glob("tree-dirty-*"))
        self.assertEqual([(path / "litter.txt").read_text(encoding="utf-8") for path in aside], ["left behind"])
        self.assertEqual(self.locks(), {"tree": pr_mark.nightly.STANDING_LOCK})  # the aside one is let go

    def locks(self):
        """{worktree folder name: lock reason} of the locked worktrees of the primary clone."""
        found, name = {}, None
        for line in self.world.git(self.world.repo, "worktree", "list", "--porcelain").splitlines():
            if line.startswith("worktree "):
                name = Path(line[len("worktree "):]).name
            elif line.startswith("locked"):
                found[name] = line[len("locked "):]
        return found

    def test_the_pass_tree_is_locked_as_standing_when_made_and_when_already_there(self):
        world = self.world
        world.pull(1, "green")
        self.ok(world.mark())
        self.assertEqual(self.locks(), {"tree": pr_mark.nightly.STANDING_LOCK})
        tree = world.root / "slots" / "pr-mark" / "tree"
        world.git(world.repo, "worktree", "unlock", tree)  # as a tree made before the lock existed
        self.ok(world.mark())  # nothing new to mark
        self.assertEqual(world.runs(), [world.data["pulls"][0]["headRefOid"]])
        self.assertEqual(self.locks(), {"tree": pr_mark.nightly.STANDING_LOCK})

    def test_the_merge_sweep_reads_the_same_lock_reason(self):
        sweep = HERE.parents[1] / "apps" / "cli" / "src" / "commands" / "workspace_merged.rs"
        self.assertIn(f'const STANDING_LOCK: &str = "{pr_mark.nightly.STANDING_LOCK}";',
                      sweep.read_text(encoding="utf-8"))

    def test_a_marked_head_whose_rerun_was_interrupted_runs_again(self):
        world = self.world
        sha = world.pull(1, "green")
        self.ok(world.mark())
        world.load()
        interrupted = {"state": "pending", "context": "graphhelm/reached-tests", "description": "running"}
        world.data["statuses"][sha].insert(0, interrupted)
        world.save()
        self.ok(world.mark())
        self.assertEqual(world.runs(), [sha, sha])
        self.assertEqual(world.marks(sha)[-1], ("success", "passed: 1 steps"))
        world.load()  # GitHub answers null for a status posted without a description
        world.data["statuses"][sha].insert(0, dict(interrupted, state="success", description=None))
        world.save()
        self.ok(world.mark())
        self.assertEqual(world.runs(), [sha, sha])

    def test_a_broken_state_file_is_set_aside_and_only_tested_heads_turn_green(self):
        world = self.world
        work = world.root / "slots" / "pr-mark"
        work.mkdir(parents=True)
        red = world.pull(1, "red")
        self.ok(world.mark())
        broken = ['{"cut', "null", "[]", '{"%s": 3}' % red, '{"%s": {"owed": ["success", "x"]' % red]
        for number, text in enumerate(broken, 2):
            sha = world.pull(number, "green")
            (work / "state.json").write_text(text, encoding="utf-8")
            done = self.ok(world.mark())
            self.assertIn("state.json is broken", done.stdout)
            self.assertEqual(world.marks(sha)[-1], ("success", "passed: 1 steps"))
        self.assertEqual(world.marks(red)[-1][0], "failure")
        self.assertEqual(len(world.runs()), 1 + len(broken))
        self.assertEqual(sorted(path.read_text(encoding="utf-8") for path in work.glob("state-broken-*")),
                         sorted(broken))

    def test_a_record_with_a_wrong_field_sets_the_state_file_aside_and_every_head_runs(self):
        records = [{"attempts": "x"}, {"owed": "x"}, {"owed": ["success"]}, {"steps": "many"}, {"red": "no"},
                   {"owed": ["success", 3]}, {"owed": ["done", "x"]}]
        for record in records:
            with self.subTest(record=record):
                self.setUp()
                world = self.world
                heads = [world.pull(1, "green"), world.pull(2, "green")]  # two plans, so the sort compares them
                work = world.root / "slots" / "pr-mark"
                work.mkdir(parents=True)
                text = json.dumps({heads[0]: record})
                (work / "state.json").write_text(text, encoding="utf-8")
                done = self.ok(world.mark())
                self.assertIn("state.json is broken", done.stdout)
                self.assertEqual([world.marks(sha)[-1] for sha in heads], [("success", "passed: 1 steps")] * 2)
                self.ok(world.mark())
                self.assertEqual(sorted(world.runs()), sorted(heads))
                self.assertEqual([path.read_text(encoding="utf-8") for path in work.glob("state-broken-*")], [text])

    def test_an_unknown_field_in_a_record_is_ignored_and_the_record_still_counts(self):
        world = self.world
        sha = world.pull(1, "green")
        work = world.root / "slots" / "pr-mark"
        work.mkdir(parents=True)
        record = {"attempts": 1, "steps": 7, "red": True, "added later": {"any": "shape"}}
        (work / "state.json").write_text(json.dumps({sha: record}), encoding="utf-8")
        done = self.ok(world.mark())
        self.assertNotIn("state.json is broken", done.stdout)
        self.assertEqual(world.marks(sha)[0], ("pending", "queued: 7 steps"))
        self.assertEqual(world.marks(sha)[-1], ("success", "earlier attempt was red; passed: 1 steps"))

    def test_a_pass_touches_no_worktree_but_its_own(self):
        world = self.world
        other = world.root / "other session"
        world.git(world.repo, "worktree", "add", "--detach", other, "origin/main")
        other.rename(world.root / "away")  # its folder is missing while the pass runs
        first = world.pull(1, "green")
        self.ok(world.mark())
        self.assertIn("other session", world.git(world.repo, "worktree", "list", "--porcelain"))
        shutil.rmtree(world.root / "slots" / "pr-mark" / "tree")  # its own tree, still recorded
        second = world.pull(2, "green")
        self.ok(world.mark())
        self.assertEqual([world.marks(sha)[-1][0] for sha in (first, second)], ["success", "success"])

    def test_an_override_greens_the_current_head_with_its_reason_and_no_other(self):
        world = self.world
        sha = world.pull(1, "red")
        self.ok(world.mark())
        before = world.marks(sha)
        for reason in ([], ["--reason", "  "], ["--reason", "x" * 125]):
            self.assertEqual(world.mark("--override", "1", *reason).returncode, 2)
        for number in ("0", "9"):
            self.assertEqual(world.mark("--override", number, "--reason", "no such pull").returncode, 1)
        dry = self.ok(world.mark("--override", "1", "--reason", "flaky  runner", "--dry-run"))
        self.assertIn(f"would post success on {sha[:8]}: owner override: flaky runner", dry.stdout)
        self.assertEqual(world.marks(sha), before)
        self.ok(world.mark("--override", "1", "--reason", "x" * 124))
        overridden = ("success", "owner override: " + "x" * 124)
        self.assertEqual(world.marks(sha)[-1], overridden)
        self.ok(world.mark())
        self.assertEqual((world.runs(), world.marks(sha)[-1]), ([sha], overridden))
        newer = world.pull(1, "red", steps=2)
        self.ok(world.mark())
        self.assertEqual(world.marks(newer)[-1][0], "failure")
        self.ok(world.mark("--override", "1", "--reason", "go"))
        self.ok(world.mark("--pr", "1"))
        self.assertEqual(world.runs().count(newer), 2)
        self.assertTrue(world.marks(newer)[-1][1].startswith("earlier attempt was red; failed: "))

    def test_a_running_pass_neither_paints_over_an_override_nor_runs_an_overridden_head(self):
        world = self.world
        running = world.pull(1, "wait", steps=1)
        waiting = world.pull(2, "green", steps=2)
        first = subprocess.Popen(world.command(), env=world.env, stdout=subprocess.DEVNULL,
                                 stderr=subprocess.DEVNULL, creationflags=NO_WINDOW)
        try:
            deadline = time.monotonic() + 60
            while not world.runs():
                self.assertLess(time.monotonic(), deadline, "the pass never started its run")
                time.sleep(0.05)
            for number in ("1", "2"):
                self.ok(world.mark("--override", number, "--reason", "ship it"))
        finally:
            (world.tools / "release").write_text("", encoding="utf-8")
            first.wait(timeout=60)
        overridden = ("success", "owner override: ship it")
        self.assertEqual([world.marks(sha)[-1] for sha in (running, waiting)], [overridden, overridden])
        self.assertEqual(world.runs(), [running])

    def test_a_verdict_still_owed_from_before_an_override_is_dropped(self):
        world = self.world
        sha = world.pull(1, "green")
        work = world.root / "slots" / "pr-mark"
        work.mkdir(parents=True)
        (work / "state.json").write_text(json.dumps({sha: {"owed": ["failure", "failed: old"]}}), encoding="utf-8")
        self.ok(world.mark("--override", "1", "--reason", "ship it"))
        self.ok(world.mark())
        self.assertEqual(world.marks(sha), [("success", "owner override: ship it")])
        self.ok(world.mark("--pr", "1"))  # runs again instead of posting what it owed
        self.assertEqual((world.runs(), world.marks(sha)[-1]), ([sha], ("success", "passed: 1 steps")))

    def git_dir(self, tree):
        return Path(self.world.git(tree, "rev-parse", "--absolute-git-dir"))

    def with_a_pass_tree(self):
        """A world whose pass tree exists; returns that tree and its git folder."""
        self.world.pull(1, "green")
        self.ok(self.world.mark())
        tree = self.world.root / "slots" / "pr-mark" / "tree"
        return tree, self.git_dir(tree)

    def test_locks_a_killed_git_left_in_the_pass_tree_are_removed_and_no_others(self):
        world = self.world
        _, own = self.with_a_pass_tree()
        other = world.root / "other session"
        world.git(world.repo, "worktree", "add", "--detach", other, "origin/main")
        foreign = [world.repo / ".git" / "index.lock", self.git_dir(other) / "index.lock"]
        for path in [own / "index.lock", own / "HEAD.lock", *foreign]:
            path.write_text("", encoding="utf-8")
        sha = world.pull(2, "green")
        self.ok(world.mark())
        self.assertEqual(world.marks(sha)[-1], ("success", "passed: 1 steps"))
        self.assertEqual([path.exists() for path in foreign], [True, True])

    def test_a_lock_that_cannot_be_removed_leaves_the_head_without_a_verdict_and_says_so(self):
        world = self.world
        _, own = self.with_a_pass_tree()
        (own / "index.lock").mkdir()  # no pass can unlink a folder, on any platform
        (own / "index.lock" / "kept").write_text("", encoding="utf-8")
        sha = world.pull(2, "green")
        self.assertEqual(world.mark().returncode, 1)
        self.assertEqual(world.marks(sha)[-1], ("error", "no verdict, run blocked before any step: "
                                                "the pass tree has a lock that cannot be removed (attempt 1)"))
        self.assertTrue((own / "index.lock" / "kept").exists())

    def test_a_pass_killed_while_it_made_its_tree_heals(self):
        for dot_git_written in (True, False):
            with self.subTest(dot_git_written=dot_git_written):
                self.setUp()
                world = self.world
                tree, own = self.with_a_pass_tree()
                (own / "locked").write_text("initializing", encoding="utf-8")  # what `worktree add` holds
                (own / "index").unlink()
                if not dot_git_written:
                    (tree / ".git").unlink()
                sha = world.pull(2, "green")
                self.ok(world.mark())
                self.assertEqual(world.marks(sha)[-1], ("success", "passed: 1 steps"))

    def test_a_tree_whose_git_folder_lost_head_or_commondir_is_rebuilt(self):
        for lost in ("HEAD", "commondir"):
            with self.subTest(lost=lost):
                self.setUp()
                world = self.world
                _, own = self.with_a_pass_tree()
                (own / lost).unlink()
                sha = world.pull(2, "green")
                self.ok(world.mark())
                self.assertEqual(world.marks(sha)[-1], ("success", "passed: 1 steps"))

    def test_a_tree_whose_git_files_were_left_full_of_nul_bytes_is_rebuilt(self):
        for name in ("HEAD", "commondir", "index", ".git"):
            with self.subTest(name=name):
                self.setUp()
                world = self.world
                tree, own = self.with_a_pass_tree()
                path = tree / name if name == ".git" else own / name
                size = path.stat().st_size
                with path.open("r+b") as stream:  # git hides `.git`, and Windows refuses to truncate a hidden file
                    stream.write(bytes(size))
                self.assertEqual(path.read_bytes(), bytes(size))
                sha = world.pull(2, "green")
                self.ok(world.mark())
                self.assertEqual(world.marks(sha)[-1], ("success", "passed: 1 steps"))

    def test_an_empty_commondir_in_the_pass_tree_stops_no_mark(self):
        world = self.world
        _, own = self.with_a_pass_tree()
        (own / "commondir").write_bytes(b"")  # git in the main repository dies on this one too
        heads = [world.pull(2, "green"), world.pull(3, "green")]
        self.ok(world.mark())
        self.assertEqual([world.marks(sha)[-1] for sha in heads], [("success", "passed: 1 steps")] * 2)

    def test_a_lock_left_on_origin_main_stops_no_mark(self):
        world = self.world
        lock = world.repo / ".git" / "refs" / "remotes" / "origin" / "main.lock"
        lock.parent.mkdir(parents=True, exist_ok=True)
        lock.write_text("", encoding="utf-8")
        newer = world.commit({"later": "main moved, so a fetch wants to move origin/main"}, branch="main")
        sha = world.pull(1, "green")
        self.ok(world.mark())
        self.assertEqual(world.marks(sha)[-1], ("success", "passed: 1 steps"))
        self.assertEqual((world.tools / "base.txt").read_text(encoding="utf-8"), newer)
        self.assertTrue(lock.exists())

    def test_a_spent_head_runs_again_only_when_the_judging_code_changes(self):
        world = self.world
        sha = world.pull(1, "norule")
        for _ in range(4):
            self.ok(world.mark())
        no_rule = "no verdict, run incomplete: a changed file has no test rule (attempt {})"
        self.assertEqual(world.marks(sha)[-1], ("error", no_rule.format(3)))
        for name in ("test_later.py", "later.json"):  # neither judges a head
            (world.tools / name).write_text("{}", encoding="utf-8")
        self.ok(world.mark())
        self.assertEqual(len(world.runs()), 3)
        runner = world.tools / "run_reached.py"
        runner.write_text(FAKE_RUNNER.replace("RULE = False", "RULE = True"), encoding="utf-8")
        self.ok(world.mark())
        self.ok(world.mark())
        self.assertEqual(len(world.runs()), 4)
        self.assertEqual(world.marks(sha)[-1], ("success", "passed: 1 steps"))

    def test_a_head_spent_before_the_judge_was_recorded_runs_once_more(self):
        world = self.world
        sha = world.pull(1, "green")
        work = world.root / "slots" / "pr-mark"
        work.mkdir(parents=True)
        (work / "state.json").write_text(json.dumps({sha: {"attempts": 3}}), encoding="utf-8")
        self.ok(world.mark())
        self.ok(world.mark())
        self.assertEqual((world.runs(), world.marks(sha)[-1]), ([sha], ("success", "passed: 1 steps")))

    def test_one_head_never_costs_more_than_ten_runs(self):
        world = self.world
        sha = world.pull(1, "norule")
        for _ in range(3):
            self.ok(world.mark())
        for change in range(9):
            (world.tools / "run_reached.py").write_text(f"{FAKE_RUNNER}# change {change}\n", encoding="utf-8")
            self.ok(world.mark())
        self.assertEqual(len(world.runs()), 10)
        self.assertEqual(world.marks(sha)[-1][0], "error")

    def test_attempts_spent_while_the_mark_is_pending_end_in_error(self):
        world = self.world
        sha = world.pull(1, "wait")
        release, released = world.tools / "release", world.tools / "released"

        def until(condition):
            deadline = time.monotonic() + 60
            while not condition():
                self.assertLess(time.monotonic(), deadline, "the pass or its runner never got there")
                time.sleep(0.05)

        for attempt in (1, 2, 3):
            cut = subprocess.Popen(world.command(), env=world.env, stdout=subprocess.DEVNULL,
                                   stderr=subprocess.DEVNULL, creationflags=NO_WINDOW)
            try:
                until(lambda: len(world.runs()) == attempt)
            finally:
                cut.kill()
                cut.wait(timeout=60)
                release.write_text("", encoding="utf-8")  # lets the runner it left behind end
            until(released.exists)
            release.unlink()
            released.unlink()
            self.assertEqual(world.marks(sha)[-1], ("pending", "running the reached tests"))
        self.ok(world.mark())
        self.assertEqual(world.marks(sha)[-1], ("error", "no verdict after 3 attempts that did not finish"))
        self.assertEqual(len(world.runs()), 3)

    def test_a_mark_with_no_verdict_names_a_known_reason_and_no_detail_of_the_machine(self):
        world = self.world
        private = r" C:\Users\someone\x, 3.2 GB free"

        def incomplete(**extra):
            return dict({"status": "incomplete", "error": None}, **extra)

        cases = {
            "incomplete: a changed file has no runnable test":
                incomplete(error="selector returned unsupported targets; no steps executed:" + private),
            "incomplete: the tree was not clean": incomplete(error="worktree is not clean; tracked" + private),
            "incomplete: a step left the tree dirty": incomplete(error="worktree became dirty while running"),
            "incomplete: the head moved during the run": incomplete(error="HEAD changed while running"),
            "incomplete: a step ran zero tests": incomplete(error="step 2 unittest discovered zero tests"),
            "incomplete: the head's CLI was not built":
                incomplete(error="graphhelm-cli was not built from the head:" + private),
            "incomplete: a step could not be observed": incomplete(skipped=[{"index": 0}]),
            "blocked before any step: the preflight check failed":
                {"status": "blocked", "error": None, "preflight": {"problems": ["disk:" + private]}},
            "incomplete: cause not recognised, see the pass report": incomplete(error=private),
        }
        heads = {words: world.pull(number, "say", report=report)
                 for number, (words, report) in enumerate(cases.items(), 1)}
        work = world.root / "slots" / "pr-mark"
        work.mkdir(parents=True)  # the longest mark: an earlier attempt of each head was red
        (work / "state.json").write_text(json.dumps({sha: {"red": True} for sha in heads.values()}),
                                         encoding="utf-8")
        self.ok(world.mark())
        for words, sha in heads.items():
            text = f"earlier attempt was red; no verdict, run {words} (attempt 1)"
            self.assertLessEqual(len(text), 140)
            self.assertEqual(world.marks(sha)[-1], ("error", text))

    def test_an_override_whose_reason_the_console_cannot_print_succeeds_once(self):
        world = self.world
        sha = world.pull(1, "green")
        done = self.ok(world.mark("--override", "1", "--reason", "a \u2192 b", env={"PYTHONIOENCODING": "ascii"}))
        self.assertNotIn("override failed", done.stdout)
        self.assertEqual(world.marks(sha), [("success", "owner override: a \u2192 b")])

    def test_dry_run_prints_and_posts_nothing(self):
        world = self.world
        sha = world.pull(1, "green", steps=4)
        done = self.ok(world.mark("--dry-run"))
        self.assertIn(f"would post pending on {sha[:8]}: queued: 4 steps", done.stdout)
        self.assertEqual((world.runs(), world.marks(sha)), ([], []))

    def test_follow_main_runs_what_origin_main_holds_now(self):
        world = self.world
        files = {f"tools/reached-tests/{name}": (world.tools / name).read_text(encoding="utf-8")
                 for name in ("pr_mark.py", "main_whole_run.py", "run_reached.py", "gh.py")}
        world.commit(dict(files, **{".gitignore": "__pycache__/\n"}), branch="main")
        world.git(world.repo, "fetch", "origin", "main")
        follower = world.root / "follower"
        world.git(world.repo, "worktree", "add", "--detach", follower, "origin/main")
        newer = files["tools/reached-tests/pr_mark.py"].replace('f"passed: {', 'f"newer passed: {')
        world.commit({"tools/reached-tests/pr_mark.py": newer}, branch="main")
        sha = world.pull(1, "green")
        lock = world.repo / ".git" / "refs" / "remotes" / "origin" / "main.lock"
        lock.write_text("", encoding="utf-8")  # the scheduled pass follows main past it
        for name in ("gh.json", "runs.log"):
            (follower / "tools" / "reached-tests" / name).unlink(missing_ok=True)
        # The fake gh stays where it is; the follower's runner reads its plan from the pull request tree.
        self.ok(world.mark("--follow-main", script=follower / "tools" / "reached-tests" / "pr_mark.py"))
        self.assertEqual(world.marks(sha)[-1], ("success", "newer passed: 1 steps"))

    def test_follow_main_refuses_a_checkout_on_a_branch(self):
        world = self.world
        sha = world.pull(1, "green")
        inside = world.seed / "tools" / "reached-tests"
        inside.mkdir(parents=True)
        for name in ("pr_mark.py", "main_whole_run.py"):
            shutil.copy(world.tools / name, inside / name)
        before = world.git(world.seed, "rev-parse", "HEAD")
        done = world.mark("--follow-main", script=inside / "pr_mark.py")
        self.assertEqual(done.returncode, 1, done.stdout)
        self.assertIn("detached checkout", done.stdout)
        self.assertEqual(world.git(world.seed, "rev-parse", "HEAD"), before)
        self.assertEqual(world.marks(sha), [])


class DamagedPassTree(unittest.TestCase):
    def test_each_git_file_of_a_tree_missing_empty_or_holding_garbage_is_judged(self):
        expected = {  # damaged when missing, empty, holding garbage
            ".git": (True, True, True),
            "HEAD": (True, True, True),
            "commondir": (True, True, True),
            "index": (False, True, True),  # git answers for an absent index
        }
        with tempfile.TemporaryDirectory(prefix="pr mark tree ", ignore_cleanup_errors=True) as temp:
            repo = Path(temp) / "repo"

            def git(cwd, *args):
                done = run("git", "-c", "core.hooksPath=NUL", "-c", "user.name=Fixture",
                           "-c", "user.email=fixture@example.invalid", *args, cwd=cwd)
                self.assertEqual(done.returncode, 0, done.stderr)
                return done.stdout.strip()

            git(temp, "init", "--initial-branch=main", repo)
            git(repo, "commit", "--allow-empty", "-m", "fixture")
            intact = repo / "intact"  # every tree is inside a repository, which must never answer for it
            git(repo, "worktree", "add", "--detach", intact)
            self.assertFalse(pr_mark.damaged(intact))
            for name, answers in expected.items():
                for how, answer in zip(("missing", "empty", "garbage"), answers):
                    with self.subTest(name=name, how=how):
                        tree = repo / f"{name.strip('.')}-{how}"
                        git(repo, "worktree", "add", "--detach", tree)
                        own = Path(git(tree, "rev-parse", "--absolute-git-dir"))
                        path = tree / name if name == ".git" else own / name
                        path.unlink()  # git hides `.git`, and Windows refuses to truncate a hidden file
                        if how != "missing":
                            path.write_bytes(b"" if how == "empty" else b"garbage\n")
                        self.assertEqual(pr_mark.damaged(tree), answer)
                        shutil.rmtree(own, ignore_errors=True)  # an empty commondir would stop the next `add`


@unittest.skipUnless(os.name == "nt", "Windows Task Scheduler contract")
class ScheduledTask(unittest.TestCase):
    def test_register_runs_a_following_checkout_and_remove_unregisters(self):
        with tempfile.TemporaryDirectory(prefix="pr mark task ", ignore_cleanup_errors=True) as temp:
            world = World(Path(temp))
            world.commit({"tools/reached-tests/pr_mark.py": "# fixture\n"}, branch="main")
            # Only the OS scheduler is doubled; the task it is handed is built by the real cmdlets.
            observer = world.root / "observe.ps1"
            observer.write_text(r'''param($Script, $Repo, $Root, $Pythonw)
Import-Module ScheduledTasks
function Register-ScheduledTask { param($TaskName, $Action, $Trigger, $Settings, $Principal, [switch]$Force)
    [pscustomobject]@{Arguments=$Action.Arguments; Execute=$Action.Execute; Every=$Trigger.Repetition.Interval
        Instances="$($Settings.MultipleInstances)"; Hidden=$Settings.Hidden; User=$Principal.UserId
        Level="$($Principal.RunLevel)"} | ConvertTo-Json -Compress | Write-Host }
function Get-ScheduledTask { 'present' }
function Unregister-ScheduledTask { param($TaskName, [switch]$Confirm) Write-Host "removed $TaskName" }
& $Script -Repo $Repo -Root $Root -Pythonw $Pythonw
git -C (Join-Path $Root 'pr-mark\main') worktree list --porcelain | Select-String '^locked' | ForEach-Object { Write-Host $_.Line }
git -C $Repo worktree add --quiet --lock --reason 'graphhelm standing worktree' --detach (Join-Path $Root 'pr-mark\tree') origin/main
& $Script -Root $Root -Remove
''', encoding="utf-8")
            done = run("powershell.exe", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File",
                       observer, HERE / "register_pr_mark.ps1", world.repo, world.root / "slots",
                       shutil.which("pythonw.exe"), env=world.env)
            self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
            registered, locked, removed = done.stdout.strip().splitlines()
            self.assertEqual(locked, "locked pr_mark scheduled task")
            task = json.loads(registered)
            follower = world.root.resolve() / "slots" / "pr-mark" / "main"
            self.assertIn("--follow-main", task["Arguments"])
            self.assertIn(str(follower / "tools" / "reached-tests" / "pr_mark.py").lower(), task["Arguments"].lower())
            self.assertTrue(task["Execute"].lower().endswith("pythonw.exe"))
            self.assertEqual((task["Every"], task["Instances"], task["Hidden"], task["Level"]),
                             ("PT5M", "IgnoreNew", True, "Limited"))
            self.assertEqual(world.git(follower, "rev-parse", "--abbrev-ref", "HEAD"), "HEAD")
            self.assertEqual(removed, "removed GraphHelm pull request status")
            listed = world.git(world.repo, "worktree", "list", "--porcelain")
            self.assertNotIn("locked", listed)


if __name__ == "__main__":
    unittest.main()
