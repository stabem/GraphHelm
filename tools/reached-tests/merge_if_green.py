#!/usr/bin/env python3
"""Merge a pull request only when that exact commit has a green `graphhelm/reached-tests` mark.

Run it from a checkout of current `main`. Exit 0: merged. 1: no merge reported. 2: bad arguments.
3: `gh` never answered the merge, so look at the pull request.
"""
import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

import pr_mark
from main_whole_run import NO_WINDOW

HERE = Path(__file__).resolve().parent
READ_SECONDS = 30  # for the whole reading part
MERGE_SECONDS = 120
NOT_MERGED, UNKNOWN = 1, 3
# The marker's own reader, in a child of its own: one limit covers it and everything `gh` starts.
READER = ("import json, sys; sys.path.insert(0, sys.argv[1]); import pr_mark; "
          "marks = pr_mark.marks_of(sys.argv[2], sys.argv[3]); "
          "print(json.dumps(marks[0]['state'] if marks else None))")
NEXT = {
    None: "Wait for the marker to run this head, or name it with `python tools/reached-tests/pr_mark.py --pr {pr}`.",
    "pending": "The run is not over: wait for it, then run this again.",
    "failure": "Fix the step the mark names, push, and merge the new head once it is green.",
    "error": "The run gave no verdict: wait for the marker to retry, then run this again.",
}


def bounded(argv, seconds):
    """Run `argv` hidden: (exit code, stdout, stderr); the code is None when it did not end in time."""
    # Files, not pipes: something `gh` started may hold a pipe open long after `gh` is gone.
    with tempfile.TemporaryFile() as out, tempfile.TemporaryFile() as err:
        child = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=out, stderr=err,
                                 creationflags=NO_WINDOW, start_new_session=os.name != "nt")
        try:
            code = child.wait(timeout=seconds)
        except subprocess.TimeoutExpired:
            code = None
            try:
                pr_mark.stop_tree(child)
            except (OSError, subprocess.SubprocessError) as error:  # the answer is still "no answer"
                print(f"merge_if_green: could not stop process {child.pid}: {error}", file=sys.stderr)
        texts = []
        for stream in (out, err):
            stream.seek(0)
            texts.append(stream.read().decode("utf-8", "replace").strip())
    return (code, *texts)


def newest_state(github, sha):
    """The state of the newest mark on `sha`, or None when it has none; RuntimeError when unread."""
    code, out, err = bounded([sys.executable, "-I", "-c", READER, str(HERE), github, sha], READ_SECONDS)
    if code is None:
        raise RuntimeError(f"gh gave no answer in {READ_SECONDS:g} seconds")
    if code:
        raise RuntimeError(err.splitlines()[-1] if err else f"the reader ended with exit code {code}")
    return json.loads(out)


def shaped(pattern, wanted):
    def check(text):
        if not re.fullmatch(pattern, text):
            raise argparse.ArgumentTypeError(f"{wanted}, not {text!r}")
        return text
    return check


def refuse(reason):
    print(f"merge_if_green: not merged: {reason}", file=sys.stderr)
    return NOT_MERGED


def main(argv=None):
    for stream in (sys.stdout, sys.stderr):  # printing gh's words must not fail after a merge
        stream.reconfigure(errors="backslashreplace")
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("number", type=shaped("[1-9][0-9]*", "the pull request number is a positive whole number"))
    ap.add_argument("commit", type=shaped("[0-9a-fA-F]{40}", "the commit is its 40 hex characters"))
    ap.add_argument("--subject", required=True, help="subject of the squash commit")
    ap.add_argument("--body", required=True, help="body of the squash commit")
    ap.add_argument("--github", default="stabem/GraphHelm")
    args = ap.parse_args(argv)
    short = args.commit[:8]
    try:
        state = newest_state(args.github, args.commit)
    except (RuntimeError, OSError, ValueError) as error:
        return refuse(f"the mark on {short} could not be read ({error}). Check `gh`, then run this again.")
    if state != "success":
        named = "no mark" if state is None else state
        step = NEXT.get(state if isinstance(state, str) else None, "Only a `success` mark merges.")
        return refuse(f"{short} has {named} for `{pr_mark.CONTEXT}`. {step.format(pr=args.number)}")
    program = shutil.which("gh")
    if not program:
        return refuse("gh was not found on PATH. Install it, then run this again.")
    command = [program, "pr", "merge", args.number, "-R", args.github, "--squash",
               "--match-head-commit", args.commit, "--subject", args.subject, "--body", args.body]
    try:
        code, out, err = bounded(command, MERGE_SECONDS)
    except OSError as error:
        return refuse(f"gh could not be started ({error}).")
    if out:
        print(out)
    if err:
        print(err, file=sys.stderr)
    if code is None:
        print(f"merge_if_green: UNKNOWN: gh gave no answer to the merge in {MERGE_SECONDS:g} seconds. Pull request "
              f"{args.number} may or may not be merged: look at it before doing anything else.", file=sys.stderr)
        return UNKNOWN
    if code:
        print(f"merge_if_green: gh pr merge failed (exit code {code}); its reason is above. Look at pull request "
              f"{args.number} before trying again.", file=sys.stderr)
        return NOT_MERGED
    print(f"merge_if_green: gh accepted the merge of pull request {args.number} at {short}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
