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

FAKE_GH = r'''
import json, sys
from pathlib import Path
store = Path(__file__).with_name("gh.json")
data = json.loads(store.read_text(encoding="utf-8"))
args = sys.argv[1:]
if args[:2] == ["pr", "list"]:
    print(json.dumps(data["pulls"]))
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
args = sys.argv[1:]
value = lambda flag: args[args.index(flag) + 1]
tree, head = Path(value("--repo")), value("--head")
actual = subprocess.run(["git", "-C", str(tree), "rev-parse", "HEAD"], capture_output=True, text=True,
                        timeout=60, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0)).stdout.strip()
plan = json.loads((tree / "plan.json").read_text(encoding="utf-8"))
if "--plan" in args:
    report = {"status": "planned", "plan": {"steps": [{}] * plan["steps"]}}
else:
    with (beside / "runs.log").open("a", encoding="utf-8") as log:
        log.write(head + "\n")
    (beside / "env.json").write_text(json.dumps(dict(os.environ)), encoding="utf-8")
    act = plan["act"]
    if act == "crash":
        sys.exit(3)
    if act == "wait":
        while not (beside / "release").exists():
            time.sleep(0.05)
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

    def marks(self, sha):
        """(state, description) oldest first."""
        self.load()
        return [(row["state"], row["description"]) for row in reversed(self.data["statuses"].get(sha, []))]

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

    def test_no_verdict_is_an_error_retried_twice_and_no_more(self):
        world = self.world
        heads = {"incomplete": world.pull(1, "incomplete"), "out of budget": world.pull(2, "budget"),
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
            self.assertEqual(world.marks(sha)[-1], ("error", "no verdict, run incomplete (attempt 1)"))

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
        blocked = "no verdict, run blocked before any step (attempt {})"
        for marks, first in zip(settled, ("no verdict, run incomplete (attempt 1)", blocked.format(1))):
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
