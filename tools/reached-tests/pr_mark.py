#!/usr/bin/env python3
"""One pass: give each open pull request head the commit status `graphhelm/reached-tests`.

The runner beside this file judges, on a checkout of its own at the exact head. A head from another
repository runs only when `--pr` names it: its code would run on this machine.
`--override <PR> --reason "<why>"` is the owner passing the current head by hand.
"""
import argparse
import hashlib
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import time
from pathlib import Path

import main_whole_run as nightly

HERE = Path(__file__).resolve().parent
CONTEXT = "graphhelm/reached-tests"
ATTEMPTS = 3  # the first run and at most two retries of an `error`
MOST_RUNS = 10  # after ATTEMPTS, one run for each change of the judging code, never past this
DESCRIPTION_LIMIT = 140  # GitHub refuses a longer status description
OVERRIDE = "owner override: "  # a success that starts so is the owner's word, not a run's
LANE = "pr-mark"
WATCH_SECONDS = 60  # how often a running head is checked against its pull request
LONG_WAIT_SECONDS = 2 * 3600  # a head that waited longer goes before every shorter one
WHOLE_REASON = "A pull request status covers everything the change reaches"
SECRET_PARTS = {"PAT", "AUTH"}  # only as a whole word of the name: PATH and GIT_AUTHOR_NAME must pass
SECRET_WORDS = ("TOKEN", "SECRET", "PASS", "KEY", "CREDENTIAL", "COOKIE", "DSN")
LEADING_PATH = re.compile(r"^([^=]*=)?(?:[A-Za-z]:[\\/]|[\\/]).*[\\/]")
# A drive root, or a `/` root that opens a quoted string; folder names may hold spaces and apostrophes.
EMBEDDED_PATH = re.compile(r"(?:[A-Za-z]:[\\/]|(?<=['\"(=])/)(?:[^\\/\"]*[\\/])*")
FAILURES = (RuntimeError, OSError, ValueError, subprocess.SubprocessError)
# Every field a pass reads from a head's record, and what it must hold; any other field is ignored.
RECORD_FIELDS = {
    "attempts": lambda value: type(value) is int and value >= 0,  # `type`: JSON true is not a count
    "steps": lambda value: type(value) is int and value >= 0,
    "red": lambda value: type(value) is bool,
    "judge": lambda value: isinstance(value, str),  # the code that judged the last counted attempt
    "since": lambda value: type(value) in (int, float),  # when the head began to wait for a verdict
    "owed": lambda value: (isinstance(value, list) and len(value) == 2  # [state, description] to post
                           and value[0] in ("success", "failure", "error") and isinstance(value[1], str)),
}
# Why a run has no verdict: the runner's own words on the left, what the public mark says on the right.
# Nothing else from a report reaches a status, so no path or machine detail can.
CAUSES = (
    ("selector returned unmapped paths", "a changed file has no test rule"),
    ("selector returned unsupported targets", "a changed file has no runnable test"),
    ("worktree is not clean", "the tree was not clean"),
    ("worktree became dirty", "a step left the tree dirty"),
    ("HEAD changed while running", "the head moved during the run"),
    ("unittest discovered zero tests", "a step ran zero tests"),
    ("graphhelm-cli was not built", "the head's CLI was not built"),
    ("graphhelm-cli build left no program", "the head's CLI was not built"),
)


class StuckLock(RuntimeError):
    """A lock in the pass tree's own git folder that could not be removed."""


def clean_env(environment):
    """The environment the pull request's code gets: nothing named like a token or a key."""
    def secret(name):
        upper = name.upper()
        return (upper.startswith(("GH_", "GITHUB_")) or bool(SECRET_PARTS & set(re.split(r"[^A-Z0-9]+", upper)))
                or any(word in upper for word in SECRET_WORDS))

    return {name: value for name, value in environment.items()
            if not secret(name) and name != "MAIN_WHOLE_RUN_REEXEC"}


def gh(*args, payload=None):
    program = shutil.which("gh")
    if not program:
        raise RuntimeError("gh was not found on PATH")
    done = subprocess.run([program, *args], input=payload or "", capture_output=True, text=True,
                          encoding="utf-8", timeout=60, creationflags=nightly.NO_WINDOW)
    if done.returncode:
        raise RuntimeError(f"gh {args[0]} failed: {done.stderr.strip()[:200]}")
    return done.stdout


def marks_of(github, sha):
    """This context's statuses on `sha`, newest first."""
    rows = json.loads(gh("api", f"repos/{github}/commits/{sha}/statuses?per_page=100"))
    return [row for row in rows if row.get("context") == CONTEXT]


def post(args, sha, state, description):
    description = description[:DESCRIPTION_LIMIT]
    if args.dry_run:
        print(f"pr_mark: would post {state} on {sha[:8]}: {description}")
        return
    gh("api", f"repos/{args.github}/statuses/{sha}", "--method", "POST", "--input", "-",
       payload=json.dumps({"state": state, "context": CONTEXT, "description": description}))
    print(f"pr_mark: {state} on {sha[:8]}: {description}")


def is_override(marks):
    return bool(marks) and marks[0]["state"] == "success" and (marks[0]["description"] or "").startswith(OVERRIDE)


def post_unless_overridden(args, sha, state, description):
    """Post a pass's status, unless the owner overrode the head while the pass held it; True when posted."""
    if is_override(marks_of(args.github, sha)):
        print(f"pr_mark: {sha[:8]} has an owner override; left as it is")
        return False
    post(args, sha, state, description)
    return True


def step_name(argv):
    """A step's command with every absolute path cut to its last name."""
    return " ".join(EMBEDDED_PATH.sub("", LEADING_PATH.sub(r"\1", str(word))) for word in argv)


def cause(report, sha):
    """Why the runner's report holds no verdict, in this file's words; None when the status says it all."""
    error = str(report.get("error") or "")
    for said, words in CAUSES:
        if said in error:
            return words
    if any((report.get(key) or sha) != sha for key in ("headBefore", "headAfter")):
        return "the report is for another head"
    completed = report.get("completed") or []
    if report.get("skipped") or any(entry.get("unobserved") for entry in completed):
        return "a step could not be observed"
    if (report.get("preflight") or {}).get("problems"):
        return "the preflight check failed"
    if report.get("status", "crashed") in ("budgetExceeded", "crashed"):
        return None
    return "cause not recognised, see the pass report"


def verdict(report, sha, attempt, why=None):
    """(state, description) from the runner's report; only a finished run of `sha` is green or red.

    `why` is the pass's own reason, for a run that never reached the runner."""
    status = report.get("status", "crashed")
    completed = report.get("completed") or []
    if report.get("headBefore") == sha and report.get("headAfter") == sha:
        if status == "passed":
            return "success", f"passed: {len(completed)} steps"
        if status == "failed":
            red = ([entry for entry in completed if entry.get("returncode") != 0]
                   or [entry for entry in completed if entry.get("error") or entry.get("zeroTests")])
            return "failure", "failed: " + (step_name(red[0]["argv"]) if red else "no step was named")
    words = {"incomplete": "incomplete", "blocked": "blocked before any step",
             "budgetExceeded": "out of budget", "crashed": "crashed without a report"}
    why = why or cause(report, sha)
    named = f": {why}" if why else ""
    return "error", f"no verdict, run {words.get(status, 'incomplete')}{named} (attempt {attempt})"


def stop_tree(child):
    """End the runner this pass started, with everything it started."""
    if os.name == "nt":
        subprocess.run(["taskkill", "/T", "/F", "/PID", str(child.pid)], capture_output=True,
                       timeout=60, creationflags=nightly.NO_WINDOW)
    else:
        os.killpg(child.pid, signal.SIGKILL)
    child.wait(timeout=60)


def still_shows(args, number, sha):
    """False only when GitHub answers that the pull request is closed or shows another head."""
    try:
        pull = json.loads(gh("pr", "view", str(number), "--repo", args.github, "--json", "state,headRefOid"))
        return (pull["state"], pull["headRefOid"]) == ("OPEN", sha)
    except (*FAILURES, KeyError, TypeError) as error:
        print(f"pr_mark: no answer whether pull request {number} moved, so its run goes on: {error}")
        return True


def run_runner(args, tree, work, base, sha, mode, wanted=None):
    """Run the runner beside this file on `tree`; return its report, or {} when it wrote none.

    `wanted` is asked while the runner runs; once it says no, the whole run is stopped."""
    reports = work / "reports"
    reports.mkdir(parents=True, exist_ok=True)
    output = reports / f"{sha}{'-plan' if '--plan' in mode else ''}.json"
    output.unlink(missing_ok=True)  # an earlier attempt's report must not answer for this one
    python = Path(sys.executable)
    if python.name.lower() == "pythonw.exe":
        python = python.with_name("python.exe")  # hidden console that the steps' own children inherit
    command = [str(python), str(HERE / "run_reached.py"), "--repo", str(tree), "--base", base, "--head", sha,
               "--root", args.root, "--lane", LANE, "--output", str(output), "--no-resume",
               "--allow-whole-package", WHOLE_REASON,
               "--budget-seconds", repr(nightly.child_budget(args.timeout)), *mode]
    with output.with_suffix(".log").open("wb") as log:
        child = subprocess.Popen(command, stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT,
                                 env=clean_env(os.environ), creationflags=nightly.NO_WINDOW,
                                 start_new_session=os.name != "nt")
        deadline = time.monotonic() + args.timeout
        while True:
            left = max(0, deadline - time.monotonic())
            try:
                child.wait(timeout=left if wanted is None else min(left, WATCH_SECONDS))
                break
            except subprocess.TimeoutExpired:
                if wanted is None or time.monotonic() >= deadline:
                    stop_tree(child)
                    return {"status": "budgetExceeded"}
                if not wanted() and child.poll() is None:  # a run that just ended keeps its verdict
                    stop_tree(child)
                    return {"status": "replaced"}
    try:
        return json.loads(output.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}


def clear_left_locks(tree):
    """Remove what a git process killed in the pass tree left locked.

    Only the git folder of this very worktree is touched, and the caller holds the pass lock."""
    top, own, common = (Path(line) for line in nightly.git(
        tree, "rev-parse", "--path-format=absolute", "--show-toplevel", "--git-dir", "--git-common-dir").splitlines())
    if not (os.path.samefile(top, tree) and os.path.samefile(own.parent, common / "worktrees")):
        raise RuntimeError("the pass tree is not a worktree of its own")
    left = [own / "index.lock", own / "HEAD.lock"]
    held = own / "locked"  # `worktree add` holds this until its checkout is done
    if held.is_file() and held.read_text(encoding="utf-8", errors="replace").strip() == "initializing":
        left.append(held)
    for path in left:
        try:
            path.unlink()
        except FileNotFoundError:
            continue
        except OSError as error:
            raise StuckLock(f"cannot remove {path.name} of the pass tree: {error}") from error
        print(f"pr_mark: removed {path.name}, left in the pass tree by a run that was cut short")


def damaged(tree):
    """True when git cannot answer about `tree`.

    A power cut can leave a git file missing, empty or full of NUL bytes, and no git command heals that.
    The git folder is pinned to the tree's own `.git`, so no parent folder can answer for it."""
    try:
        nightly.git(tree, f"--git-dir={tree / '.git'}", f"--work-tree={tree}", "status", "--porcelain")
    except FAILURES:
        return True
    return False


def set_damaged_tree_aside(repo, work):
    """Move a damaged pass tree out of the way. Runs before every other git command of the pass."""
    tree = work / "tree"
    if not tree.exists() or not damaged(tree):
        return
    common = Path(nightly.git(repo, "rev-parse", "--path-format=absolute", "--git-common-dir"))
    for named in common.glob("worktrees/*/gitdir"):  # found from here: the tree's `.git` may be the lost file
        if Path(named.read_text(encoding="utf-8", errors="replace").strip()) == tree / ".git":
            # An empty one stops `fetch` in the repository; a missing one stops nothing.
            (named.parent / "commondir").unlink(missing_ok=True)
    aside = work / f"tree-dirty-{time.time_ns()}"
    try:
        os.replace(tree, aside)
    except OSError as error:  # a file held open: the pass goes on, so `checkout` marks each head
        print(f"pr_mark: git cannot answer about the pass tree, and it cannot be set aside: {error}")
        return
    print(f"pr_mark: git cannot answer about the pass tree; set aside as {aside.name}")


def checkout(args, work, number, sha):
    """The pass's own clean tree at `sha`. A tree a run left dirty is set aside, never cleaned."""
    tree = work / "tree"
    nightly.git(args.repo, "fetch", "--quiet", "origin", f"pull/{number}/head")
    if tree.exists():
        clear_left_locks(tree)
        if nightly.git(tree, "status", "--porcelain"):
            aside = work / f"tree-dirty-{time.time_ns()}"
            lock = Path(nightly.git(tree, "rev-parse", "--path-format=absolute", "--git-dir")) / "locked"
            if lock.is_file() and lock.read_text(encoding="utf-8").strip() == nightly.STANDING_LOCK:
                # Set aside, it serves no pull request any more: unlocked, a cleanup may take it.
                nightly.git(args.repo, "worktree", "unlock", str(tree))
            nightly.git(args.repo, "worktree", "move", str(tree), str(aside))
            print(f"pr_mark: an earlier run left the tree dirty; set aside as {aside.name}")
    if tree.exists():
        nightly.prepare_tree(args.repo, tree, sha)
    else:  # twice forced takes over this path's own stale record, locked or not; a prune drops others' too
        nightly.git(args.repo, "worktree", "add", "--force", "--force", "--lock", "--reason", nightly.STANDING_LOCK,
                    "--detach", str(tree), sha)
    return tree


def judge_print():
    """A fingerprint of the code that judges a head: the Python files beside this one, tests left out."""
    digest = hashlib.sha256()
    for path in sorted(HERE.glob("*.py")):
        if not path.name.startswith("test_"):
            digest.update(path.name.encode() + b"\0" + path.read_bytes() + b"\0")
    return digest.hexdigest()


def select(args, pulls, state):
    """The heads this pass runs, as dicts; posts what an earlier pass still owes."""
    chosen = []
    judge = judge_print()
    for pull in pulls:
        sha = pull["headRefOid"]
        record = state.setdefault(sha, {})
        marks = marks_of(args.github, sha)
        if is_override(marks):
            record.pop("owed", None)  # a verdict from before the override must not paint over it
        owed = record.get("owed")
        if owed and not args.dry_run:
            post(args, sha, *owed)
            del record["owed"]
            continue
        errors = sum(mark["state"] == "error" for mark in marks)
        attempts = max(record.get("attempts", 0), errors)
        if not args.pr:
            if marks and marks[0]["state"] in ("success", "failure"):  # newest: a later `pending` is unfinished
                continue
            if attempts >= ATTEMPTS:
                # What was missing may have landed; only a change of the judging code can tell.
                if attempts >= MOST_RUNS or record.get("judge") == judge:
                    if marks and marks[0]["state"] == "pending":
                        post(args, sha, "error", f"no verdict after {attempts} attempts that did not finish")
                    continue
                record.pop("steps", None)  # the plan was the earlier code's
        red = bool(record.get("red")) or any(mark["state"] == "failure" for mark in marks)
        chosen.append({"number": pull["number"], "sha": sha, "attempts": attempts, "red": red, "judge": judge})
    return chosen


def open_pulls(args):
    """The open pull requests, or only the one the command line names."""
    pulls = json.loads(gh("pr", "list", "--repo", args.github, "--state", "open", "--limit", "200",
                          "--json", "number,headRefOid,isCrossRepository"))
    number = args.override if args.pr is None else args.pr
    if number is not None:
        pulls = [pull for pull in pulls if pull["number"] == number]
        if not pulls:
            raise RuntimeError(f"pull request {number} is not open")
    return pulls


def usable(record):
    return isinstance(record, dict) and all(fits(record[name]) for name, fits in RECORD_FIELDS.items()
                                            if name in record)


def load_state(state_file, dry_run):
    """What earlier passes recorded; a broken file is kept aside for a person, never guessed from."""
    try:
        state = json.loads(state_file.read_text(encoding="utf-8"))
    except FileNotFoundError:
        return {}
    except ValueError:
        state = None  # not JSON: judged below with the wrong shapes
    if isinstance(state, dict) and all(map(usable, state.values())):
        return state
    aside = state_file.with_name(f"state-broken-{time.time_ns()}.json")
    if not dry_run:
        os.replace(state_file, aside)
    print(f"pr_mark: state.json is broken; {'would set it' if dry_run else 'set it'} aside as {aside.name}")
    return {}


def latest_main(repo):
    """origin's main, fetched without writing a ref, so no lock on `refs/remotes/origin/main` can stop it."""
    sha = nightly.git(repo, "ls-remote", "--exit-code", "origin", "refs/heads/main").split()[0]
    nightly.git(repo, "fetch", "--quiet", "--no-tags", "--refmap=", "origin", "refs/heads/main")
    return sha


def queue_up(args, work, state, base, queue):
    """Plan each head on `base`, keep that base with it and mark it queued; return those to run and the failures."""
    broken = 0
    planned = []
    for item in queue:
        try:
            record = state[item["sha"]]
            item["base"] = base  # what it was planned on is what it runs on
            item["since"] = record.setdefault("since", time.time())
            if "steps" not in record:
                try:
                    tree = checkout(args, work, item["number"], item["sha"])
                    report = run_runner(args, tree, work, base, item["sha"], ["--plan"])
                    if report.get("status") == "planned":
                        record["steps"] = len(report["plan"]["steps"])
                except FAILURES as error:  # the head stays queued, so its run counts the attempt
                    broken += 1
                    print(f"pr_mark: pull request {item['number']} has no plan: {error}")
            item["steps"] = record.get("steps")
            size = "plan unknown" if item["steps"] is None else f"{item['steps']} steps"
            if args.pr:  # by hand: this run replaces an earlier override
                post(args, item["sha"], "pending", f"queued: {size}")
            elif not post_unless_overridden(args, item["sha"], "pending", f"queued: {size}"):
                continue
            planned.append(item)
        except FAILURES as error:
            broken += 1
            print(f"pr_mark: pull request {item['number']} skipped: {error}")
    return planned, broken


def run_head(args, work, state, item, save):
    """Run one queued head and mark its verdict; return how many things failed."""
    broken = 0
    sha, record = item["sha"], state[item["sha"]]
    try:
        before = dict(record)
        record["attempts"], record["judge"] = item["attempts"] + 1, item["judge"]
        save()  # counted before the checkout, so a failed one or a killed pass still counts
        why = None
        try:
            tree = checkout(args, work, item["number"], sha)
        except FAILURES as error:
            broken += 1
            print(f"pr_mark: pull request {item['number']} could not be checked out: {error}")
            report = {"status": "blocked"}
            why = ("the pass tree has a lock that cannot be removed" if isinstance(error, StuckLock)
                   else "the head could not be checked out")
        else:
            if not post_unless_overridden(args, sha, "pending", "running the reached tests"):
                return broken
            report = run_runner(args, tree, work, item["base"], sha, [],
                                wanted=lambda: still_shows(args, item["number"], sha))
            if report.get("status") == "replaced":  # no verdict for this head, and no attempt spent
                record.clear()
                record.update(before)
                save()
                post_unless_overridden(args, sha, "pending", "stopped: the pull request no longer shows this head")
                return broken
        status, description = verdict(report, sha, record["attempts"], why)
        if status == "error" and report.get("error"):  # the whole of it stays on this machine
            print(f"pr_mark: {sha[:8]} has no verdict: {report['error']}")
        record["red"] = item["red"] or status == "failure"
        if item["red"]:
            description = f"earlier attempt was red; {description}"
        record.pop("since", None)  # it has its mark; a retry starts to wait anew
        record["owed"] = [status, description]
        save()
        post_unless_overridden(args, sha, status, description)
        del record["owed"]
        save()
    except FAILURES as error:
        broken += 1
        print(f"pr_mark: pull request {item['number']} has no verdict: {error}")
    return broken


def turn(item, now):
    """Sort key: heads that waited long, oldest first; then the smallest plan.

    A head with no plan fails fast or not at all, so it counts as the smallest."""
    long = now - item["since"] > LONG_WAIT_SECONDS
    return (not long, item["since"] if long else 0, item["steps"] or 0, item["number"])


def take_in(args, work, state, waiting, seen):
    """The queue as GitHub shows it now: replaced heads dropped, heads that came since added.

    A head that came is planned on the main of now. Without that answer the queue stays as it is."""
    try:
        pulls = open_pulls(args)
        fresh = [pull for pull in pulls if pull["headRefOid"] not in seen and not pull["isCrossRepository"]]
        chosen = select(args, fresh, state)
        base = latest_main(args.repo) if chosen else None  # after the list: a head there may sit on a newer main
    except FAILURES as error:
        print(f"pr_mark: the queue could not be read again, so it stays as it is: {error}")
        return waiting, 0
    seen.update(pull["headRefOid"] for pull in fresh)
    planned, broken = queue_up(args, work, state, base, chosen)
    current = {pull["headRefOid"] for pull in pulls}
    return [item for item in waiting if item["sha"] in current] + planned, broken


def one_pass(args, work):
    """Plan every chosen head, mark it queued, then run one at a time, asking before each which is next."""
    pulls = open_pulls(args)
    seen = {pull["headRefOid"] for pull in pulls}
    state_file = work / "state.json"
    state = load_state(state_file, args.dry_run)
    if not args.pr:
        state = {pull["headRefOid"]: state.get(pull["headRefOid"], {}) for pull in pulls}
        pulls = [pull for pull in pulls if not pull["isCrossRepository"]]

    def save():
        if not args.dry_run:
            nightly.atomic_json(state_file, state)

    queue = select(args, pulls, state)
    save()
    if not queue:
        print("pr_mark: no head to run")
        return 0
    planned, broken = queue_up(args, work, state, latest_main(args.repo), queue)
    save()
    if args.dry_run:
        return 1 if broken else 0
    while planned:
        now = time.time()
        item = min(planned, key=lambda item: turn(item, now))
        planned.remove(item)
        broken += run_head(args, work, state, item, save)
        if planned and not args.pr:  # a head that came during the run may be the shortest
            planned, failed = take_in(args, work, state, planned, seen)
            broken += failed
            save()
    return 1 if broken else 0


def follow_main(args):
    """Move the checkout holding this file to origin/main; True when it moved."""
    own = HERE.parents[1]
    if nightly.git(own, "rev-parse", "--abbrev-ref", "HEAD") != "HEAD":
        raise RuntimeError("--follow-main moves only a detached checkout made for it")
    sha = latest_main(own)
    if nightly.git(own, "rev-parse", "HEAD") == sha:
        return False
    nightly.prepare_tree(args.repo, own, sha)
    return True


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    ap.add_argument("--repo", default=".", help="a checkout of the repository (fetched; its files are not changed)")
    ap.add_argument("--github", default="stabem/GraphHelm")
    ap.add_argument("--root", default="D:/gh", help="build-slot root; the pass keeps its files in <root>/pr-mark")
    named = ap.add_mutually_exclusive_group()
    named.add_argument("--pr", type=int, help="only this pull request, run again even if it is already marked")
    named.add_argument("--override", type=int, metavar="PR", help="mark its current head green on the owner's word")
    ap.add_argument("--reason", help="why the owner overrides; it becomes the status description")
    ap.add_argument("--dry-run", action="store_true", help="plan, print what would be posted, post nothing")
    ap.add_argument("--timeout", type=float, default=3600, help="hard limit in seconds for one head")
    ap.add_argument("--follow-main", action="store_true", help="first move this file's checkout to origin/main")
    args = ap.parse_args(argv)
    for stream in (sys.stdout, sys.stderr):  # a line the console cannot print must not fail what it reports
        if stream:  # pythonw has none
            stream.reconfigure(errors="backslashreplace")
    if args.override is None and args.reason is not None:
        ap.error("--reason goes with --override")
    if args.override is not None:  # takes no lock and no state: a pass may hold them for hours
        reason = " ".join((args.reason or "").split())
        room = DESCRIPTION_LIMIT - len(OVERRIDE)
        if not 0 < len(reason) <= room:  # refused, not cut: the description is the only record of the reason
            ap.error(f'--override needs --reason "<why>" of 1 to {room} characters; this one has {len(reason)}')
        try:
            post(args, open_pulls(args)[0]["headRefOid"], "success", OVERRIDE + reason)
        except FAILURES as error:
            print(f"pr_mark: override failed: {error}")
            return 1
        return 0
    work = Path(args.root).resolve() / "pr-mark"
    work.mkdir(parents=True, exist_ok=True)
    if sys.stdout is None:  # pythonw: the scheduled task has no console, so keep a log
        sys.stdout = sys.stderr = (work / "pr-mark.log").open("a", encoding="utf-8", errors="backslashreplace",
                                                              buffering=1)
    lock = nightly.NightlyLock(work / "pr-mark.lock")
    try:
        lock.__enter__()
    except RuntimeError:
        print("pr_mark: another pass is running")
        return 0
    moved = False
    try:
        set_damaged_tree_aside(args.repo, work)
        # Every pass, also one with nothing to mark: a tree made before this lock existed gets it here (#3158).
        if (work / "tree").exists() and not damaged(work / "tree"):
            nightly.keep_standing(args.repo, work / "tree")
        if args.follow_main and not os.environ.get("MAIN_WHOLE_RUN_REEXEC"):
            moved = follow_main(args)
        if not moved:
            return one_pass(args, work)
    except FAILURES as error:
        print(f"pr_mark: pass failed: {error}")
        return 1
    finally:
        lock.__exit__()
    # The new copy takes the lock itself, so it starts after this one let go.
    done = nightly.reexec(Path(__file__).resolve(), list(sys.argv[1:] if argv is None else argv), 12 * 3600)
    print(done.stdout + done.stderr, end="")
    return done.returncode


if __name__ == "__main__":
    raise SystemExit(main())
