#!/usr/bin/env python3
"""Merge a pull request only when that exact commit has a green `graphhelm/reached-tests` mark.

Run it from a checkout of current `main`. Exit 0: this run's merge call merged it. 1: no merge reported.
2: bad arguments. 3: `gh` never answered the merge, so look at the pull request. 4: the pull request was
already merged when this run asked, or when `gh` read it for the merge, so this run merged nothing.

Left: somebody merges after `gh` itself read the pull request as open. `gh` then sends the request and
passes on the error GitHub gives, so the run ends with 1 and `gh`'s reason; nobody has observed that answer.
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
NOT_MERGED, UNKNOWN, ALREADY_MERGED = 1, 3, 4
# The marker's own reader, in a child of its own: one limit covers it and everything `gh` starts.
# The pull request is read last, so that little time is left for it to change before the merge.
READER = ("import json, sys; sys.path.insert(0, sys.argv[1]); import pr_mark; "
          "marks = pr_mark.marks_of(sys.argv[2], sys.argv[3]); state = marks[0]['state'] if marks else None; "
          "pull = json.loads(pr_mark.gh('api', f'repos/{sys.argv[2]}/pulls/{sys.argv[4]}')); "
          "print(json.dumps([state, pull]))")
NEXT = {
    None: "Wait for the marker to run this head, or name it with `python tools/reached-tests/pr_mark.py --pr {pr}`.",
    "pending": "The run is not over: wait for it, then run this again.",
    "failure": "Fix the step the mark names, push, and merge the new head once it is green.",
    "error": (f"The run gave no verdict. The marker makes {pr_mark.ATTEMPTS} attempts and after that runs it again "
              "only when its own judging code changes: wait for a new mark, or name it with "
              "`python tools/reached-tests/pr_mark.py --pr {pr}`."),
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


def asked(github, sha, number):
    """What GitHub says before a merge: (the state of the newest mark on `sha` or None, the pull request).

    RuntimeError or ValueError when unread.
    """
    code, out, err = bounded([sys.executable, "-I", "-c", READER, str(HERE), github, sha, number], READ_SECONDS)
    if code is None:
        raise RuntimeError(f"gh gave no answer in {READ_SECONDS:g} seconds")
    if code:
        raise RuntimeError(err.splitlines()[-1] if err else f"the reader ended with exit code {code}")
    state, pull = json.loads(out)
    if not isinstance(pull, dict) or not isinstance(pull.get("merged"), bool):
        raise ValueError("the answer about the pull request does not say whether it is merged")
    return state, pull


def shaped(pattern, wanted):
    def check(text):
        if not re.fullmatch(pattern, text):
            raise argparse.ArgumentTypeError(f"{wanted}, not {text!r}")
        return text
    return check


def refuse(reason):
    print(f"merge_if_green: not merged: {reason}", file=sys.stderr)
    return NOT_MERGED


def already_merged(how):
    print(f"merge_if_green: already merged: {how}. This run merged nothing: whoever merged it records it. If an "
          "earlier run of yours ended with 3 or was cut off, read the message of the merge commit; when it carries "
          "your own identity line, the merge is yours and you record it.", file=sys.stderr)
    return ALREADY_MERGED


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
        state, pull = asked(args.github, args.commit, args.number)
    except (RuntimeError, OSError, ValueError) as error:
        return refuse(f"the mark on {short} or pull request {args.number} could not be read ({error}). "
                      "Check `gh`, then run this again.")
    if pull["merged"]:  # before the mark: the marker no longer visits a merged pull request
        by = (pull.get("merged_by") or {}).get("login") or "an account GitHub does not name"
        return already_merged(f"pull request {args.number} was merged before this run asked, by {by} at "
                              f"{pull.get('merged_at')}, as commit {str(pull.get('merge_commit_sha'))[:8]} from head "
                              f"{str((pull.get('head') or {}).get('sha'))[:8]}")
    if state != "success":
        named = "no mark" if state is None else state
        step = NEXT.get(state if isinstance(state, str) else None, "Only a `success` mark merges.")
        return refuse(f"{short} has {named} for `{pr_mark.CONTEXT}`. {step.format(pr=args.number)}")
    program = shutil.which("gh")
    if not program:
        return refuse("gh was not found on PATH. Install it, then run this again.")
    command = [program, "pr", "merge", args.number, "-R", args.github, "--squash",
               "--match-head-commit", args.commit, "--subject", args.subject, "--body", args.body]
    # Said before the call: a command that is killed says nothing afterwards, and `gh` may live on.
    print(f"merge_if_green: asking gh to merge pull request {args.number} at {short}. If this command is stopped "
          "before it says how that ended, the merge may still happen: look at the pull request before doing "
          "anything else.", file=sys.stderr, flush=True)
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
    # `gh` ends with 0 and sends no merge when it reads the pull request as merged; without a terminal
    # that sentence is what it writes then, and a merge it did make writes nothing.
    if f"#{args.number} was already merged" in err:
        return already_merged(f"gh read pull request {args.number} as merged and sent no merge; its words are above")
    print(f"merge_if_green: gh accepted the merge of pull request {args.number} at {short}.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
