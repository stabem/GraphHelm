---
name: merge
description: "Merge an approved PR at the exact head the review read, check its closing keywords, read back what landed, and release the workspace. Use only as the PR's approving reviewer, right after the approval."
---

# Merge

Step 5 of the per-task graph (`docs/process/DELIVERY.md` §5). Only the approving reviewer merges.

**Load the project's `KEEL.md` and `keel/KEEL_MERGE.md` first, when the project has them; their rules bind and win over this skill where they differ.**

## Emits and reads

- Reads: the approval comment (its head sha), the PR body and commit messages.
- Emits: the squash merge, and the record `task.merged` after reading what landed, signed as
  your own lane: `python tools/task-record/task_record.py --lane <you> merged --issue <N> --pr <P> --merge-sha <sha> --closes <N>...` (exactly the issues the squash closed; leave `--closes` out for a `Refs` PR)
  (from a GraphHelm checkout; token and defaults: `docs/process/DELIVERY.md` "Task records").
  Record it only after **your own** merge command (step 3) exited 0 without "already merged", and
  `gh pr view <N> --json mergeCommit` names the commit you then read. Never chain the record after
  the merge command with `&&`: "already merged" (another lane merged first) does not stop the chain, and
  a wrong record cannot be retracted. All lanes share one GitHub account, so `mergedBy` cannot
  name the lane (#469).

## Method

1. Pin the head: `gh pr view <N> --json headRefOid` must equal the sha the approval named, and no
   BLOCK on that head is left unanswered. If the head moved, the approval does not cover it.
   The orchestrator owns one full reached plan nightly on main, under the shared build slot
   and outside declared benchmark windows, never per PR, per merge or hourly. Preserve a failed
   receipt and open a P0 linked to the responsible PR after identifying it from evidence.
   Fix red main first (revert or fix-forward PR). This rule does not install a nightly job or
   change an existing runner's cadence.
2. Closing check: the union of closing keywords in the body and commits must equal the intent
   (`ci/closing-keywords.ps1 -Number <N> -Repository <owner/repo> -Closes <issues>` in GraphHelm).
   Use `Refs #N` for an issue that must stay open.
3. Merge that sha. When the project names its own merge command (in its delivery text, or
   `mergeCommand` in `.graphhelm/keel-guard.json`), run that one; a project that names none runs
   `gh pr merge <N> --squash --match-head-commit <sha>`. Delete the branch unless another PR is
   stacked on it (`gh pr list --base <branch> --state open`).
4. Read what landed: `git log -1 --format=%B origin/main` and `gh issue view` for every closed
   issue. Corrections go in a follow-up comment on the same PR.
5. Clean up the PR: run `graphhelm workspace sweep --apply --merged-branch <branch> --repo <repo> --pr <N> --head <sha> [--target <dir>]... [--keep-worktree <dir>]`; it stops the processes inside the PR's worktrees, unlinks links without following them, saves uncommitted work to `D:/_merge-leftovers/<N>/`, and removes every worktree and review checkout of the PR (any lane's), the named per-PR targets and the local branch. Exception: a lane's single reused review worktree, named by `--keep-worktree`, is kept with its shared target; only its checkout of the PR is moved to `origin/main` (#1456).

## Completion

Delivered means merged into `main` and read back, not an open PR.

## What comes next

| After this | Next skill | Who acts |
|---|---|---|
| Merged at the pinned head and read back on main | done; the merger runs the cleanup sweep | merger (the approving reviewer) |
| Head moved after approval | blind-review on the new head | assigned reviewer |

## If in doubt

| Situation | Skill |
|---|---|
| New task, no plan yet | task-plan |
| Writing code for a claimed task | implement |
| Proving a journey | journey-prove |
| Asked to review a PR | blind-review |
| Got a BLOCK on your head | implement (same branch) |
| Approved and you are the reviewer | merge |
| Unsure what the next step is | graphhelm-work (asks GraphHelm next) |
