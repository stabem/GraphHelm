---
name: keel-merge
description: "Use when merging a change you approved under Keel: what to recheck at the merge and what to record after it."
---

How to use this skill:

- First run: if the project has no `KEEL.md` at its root, install Keel into it with
  `python <this plugin>/setup/keel_setup.py <project root>` (the plugin folder is two levels above
  this skill's folder). It copies `KEEL.md` and the `keel/` step files into the project, offline. Run
  again later, it replaces a Keel file the project never edited (one equal to a past bundled version)
  with the bundled copy and says `updated <name>`; a file the project changed, or one newer than this
  plugin knows, is kept. It adds a marked pointer line to `CLAUDE.md` and `AGENTS.md`. It also sets
  `advisorModel` in the project's `.claude/settings.json` and keeps any value already there; pass
  `--no-advisor` to skip that write, or `--advisor <model>` to choose the model.
- Read the project's own `KEEL.md` at its root when one exists, and the `keel/` step files it names.
  Before that step has run, read https://github.com/stabem/GraphHelm/blob/main/KEEL.md and the step
  files under https://github.com/stabem/GraphHelm/blob/main/keel/. The text below is the bundled copy.
- In the text below, `keel/KEEL_PLAN.md`, `keel/KEEL_EXEC.md`, `keel/KEEL_REVIEW.md` and
  `keel/KEEL_MERGE.md` are this plugin's `keel-plan`, `keel-exec`, `keel-review` and `keel-merge`
  skills, and `KEEL.md` is its `keel` skill. `docs/keel/KEEL_SPEC.md` exists only in the GraphHelm
  repository.
- If the `graphhelm` CLI is on PATH, run `graphhelm keel check --diff <base>..<head> --card <card>`
  for the rules marked as measured. If it is not, the reviewer checks those rules by reading and says
  so in the review.
- Nothing here needs a GraphHelm Runtime, MCP server, task records or journeys. Where the text names
  them, they apply only inside GraphHelm: elsewhere, prove the promise with the project's own test
  runner.

<!-- keel source: keel/KEEL_MERGE.md (generated; edit the source, then run tools/keel-plugin/sync_keel_plugin.py) -->

# KEEL_MERGE

Step 4. Only the reviewer who approved merges. Read [`KEEL.md`](https://github.com/stabem/GraphHelm/blob/main/KEEL.md) first.

1. **Pin the head.** `gh pr view <N> --json headRefOid` must equal the sha the review named, and
   no BLOCK on that head is left unanswered. Merge exactly that commit. When the project names its
   own merge command (in its delivery text, or `mergeCommand` in `.graphhelm/keel-guard.json`), run
   that one for this sha; a project that names none runs
   `gh pr merge <N> --squash --match-head-commit <sha>`.
2. **Main gets one full reached plan nightly.** Two changes that pass alone can break together.
   The orchestrator owns the nightly run on main, under the shared build slot and outside declared
   benchmark windows. Do not run the full plan per PR, per merge or hourly. Preserve any failed
   receipt and open a P0 linked to the responsible PR after identifying it from evidence; fix red
   main first with a revert or fix-forward PR. Scheduling and observed execution are separate
   operational work: this rule does not install a job or change an existing runner's cadence.
3. **Closing keywords** in the body and the commits must match what the change closes. Never
   write a closing keyword (`close`, `fix`, `resolve` and their forms) next to an issue you do not
   mean to close, not even inside a negation; write `Refs #N` instead.
4. **Check after.** Read what landed, then run the change's main proof on main and confirm it is
   green. If it is red, the merge is not delivered: fix main first.
5. **Clean up the PR.** After the merge lands the merger runs `graphhelm workspace sweep --apply --merged-branch <branch> --repo <repo> --pr <N> --head <sha> [--target <dir>]... [--keep-worktree <dir>]`: it stops the processes inside the PR's worktrees, unlinks links without following them, saves uncommitted work to `D:/_merge-leftovers/<N>/`, and removes every worktree and review checkout of the PR (any lane's), the named per-PR targets and the local branch (unless a pull request is stacked on it: `gh pr list --base <branch> --state open`). Exception: a lane's single reused review worktree, named by `--keep-worktree`, is kept with its shared target; only its checkout of the PR is moved to `origin/main` (#1456). It also keeps a standing checkout, one detached and locked as `graphhelm standing worktree`, which belongs to a scheduled job. Then it runs `graphhelm workspace sweep --all --apply --repo <repo>` (#1578), which removes whatever any earlier PR left behind on the machine: every worktree, local branch and build cache of a merged or closed PR (or clean, pushed and idle for 24 hours), across every slot and target root and `.claude/worktrees`, followed by `git worktree prune`. It saves dirty work to `D:/_merge-leftovers/<worktree>/` first, skips and reports a locked worktree, never touches a directory a live process holds or unmerged unpushed work, and never follows a link. Run it without `--apply` first to read what it would remove. To delete any other single worktree or directory, run `graphhelm workspace remove <dir>` (#1663), which never follows a link; never `rm -rf`, `Remove-Item -Recurse` or `git worktree remove --force` a tree that may hold a junction, because they follow `apps/studio/node_modules` into the owner checkout.

**Delivered** means merged into `main` and `main` green on the change's main proof. An open pull
request is not delivered.

## What comes next

| After this | Next skill | Who acts |
|---|---|---|
| Merged at the pinned head and read back on main | done; then the cleanup sweep | merger (the approving reviewer) |
| Main red after the merge | keel-plan for the fix | owner's coordinator decides; author writes the fix |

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
