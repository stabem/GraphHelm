#!/usr/bin/env python3
"""One pass: give each open pull request head the commit status `graphhelm/reached-tests`.

The runner beside this file judges, on a checkout of its own at the exact head. A head from another
repository runs only when `--pr` names it: its code would run on this machine.
`--override <PR> --reason "<why>"` is the owner passing the current head by hand.
"""
import argparse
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
DESCRIPTION_LIMIT = 140  # GitHub refuses a longer status description
OVERRIDE = "owner override: "  # a success that starts so is the owner's word, not a run's
LANE = "pr-mark"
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
    "owed": lambda value: (isinstance(value, list) and len(value) == 2  # [state, description] to post
                           and value[0] in ("success", "failure", "error") and isinstance(value[1], str)),
}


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


def verdict(report, sha, attempt):
    """(state, description) from the runner's report; only a finished run of `sha` is green or red."""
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
    return "error", f"no verdict, run {words.get(status, 'incomplete')} (attempt {attempt})"


def stop_tree(child):
    """End the runner this pass started, with everything it started."""
    if os.name == "nt":
        subprocess.run(["taskkill", "/T", "/F", "/PID", str(child.pid)], capture_output=True,
                       timeout=60, creationflags=nightly.NO_WINDOW)
    else:
        os.killpg(child.pid, signal.SIGKILL)
    child.wait(timeout=60)


def run_runner(args, tree, work, base, sha, mode):
    """Run the runner beside this file on `tree`; return its report, or {} when it wrote none."""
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
        try:
            child.wait(timeout=args.timeout)
        except subprocess.TimeoutExpired:
            stop_tree(child)
            return {"status": "budgetExceeded"}
    try:
        return json.loads(output.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}


def checkout(args, work, number, sha):
    """The pass's own clean tree at `sha`. A tree a run left dirty is set aside, never cleaned."""
    tree = work / "tree"
    nightly.git(args.repo, "fetch", "--quiet", "origin", f"pull/{number}/head")
    if tree.exists() and nightly.git(tree, "status", "--porcelain"):
        aside = work / f"tree-dirty-{time.time_ns()}"
        nightly.git(args.repo, "worktree", "move", str(tree), str(aside))
        print(f"pr_mark: an earlier run left the tree dirty; set aside as {aside.name}")
    if tree.exists():
        nightly.prepare_tree(args.repo, tree, sha)
    else:  # --force takes over this path's own stale record; a prune would drop other sessions' too
        nightly.git(args.repo, "worktree", "add", "--force", "--detach", str(tree), sha)
    return tree


def select(args, pulls, state):
    """The heads this pass runs, as dicts; posts what an earlier pass still owes."""
    chosen = []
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
                if marks and marks[0]["state"] == "pending":
                    post(args, sha, "error", f"no verdict after {attempts} attempts that did not finish")
                continue
        red = bool(record.get("red")) or any(mark["state"] == "failure" for mark in marks)
        chosen.append({"number": pull["number"], "sha": sha, "attempts": attempts, "red": red})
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


def one_pass(args, work):
    """Plan every chosen head, mark it queued, then run them smallest plan first."""
    pulls = open_pulls(args)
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
    nightly.git(args.repo, "fetch", "--quiet", "origin", "main")
    base = nightly.git(args.repo, "rev-parse", "origin/main")
    broken = 0
    planned = []
    for item in queue:
        try:
            record = state[item["sha"]]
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
    save()
    if args.dry_run:
        return 1 if broken else 0
    # A head with no plan fails fast or not at all, so it goes first.
    for item in sorted(planned, key=lambda item: (item["steps"] or 0, item["number"])):
        sha, record = item["sha"], state[item["sha"]]
        try:
            record["attempts"] = item["attempts"] + 1
            save()  # counted before the checkout, so a failed one or a killed pass still counts
            try:
                tree = checkout(args, work, item["number"], sha)
            except FAILURES as error:
                broken += 1
                print(f"pr_mark: pull request {item['number']} could not be checked out: {error}")
                report = {"status": "blocked"}
            else:
                if not post_unless_overridden(args, sha, "pending", "running the reached tests"):
                    continue
                report = run_runner(args, tree, work, base, sha, [])
            status, description = verdict(report, sha, record["attempts"])
            record["red"] = item["red"] or status == "failure"
            if item["red"]:
                description = f"earlier attempt was red; {description}"
            record["owed"] = [status, description]
            save()
            post_unless_overridden(args, sha, status, description)
            del record["owed"]
            save()
        except FAILURES as error:
            broken += 1
            print(f"pr_mark: pull request {item['number']} has no verdict: {error}")
    return 1 if broken else 0


def follow_main(args):
    """Move the checkout holding this file to origin/main; True when it moved."""
    own = HERE.parents[1]
    if nightly.git(own, "rev-parse", "--abbrev-ref", "HEAD") != "HEAD":
        raise RuntimeError("--follow-main moves only a detached checkout made for it")
    nightly.git(own, "fetch", "--quiet", "origin", "main")
    sha = nightly.git(own, "rev-parse", "origin/main")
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
        sys.stdout = sys.stderr = (work / "pr-mark.log").open("a", encoding="utf-8", buffering=1)
    lock = nightly.NightlyLock(work / "pr-mark.lock")
    try:
        lock.__enter__()
    except RuntimeError:
        print("pr_mark: another pass is running")
        return 0
    moved = False
    try:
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
