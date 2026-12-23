---
name: implement
description: "Plan and write a bounded change under Keel in one step: decide the paths, promise and proof kind, write the card, stay inside the card's paths, gather only the context the promise needs and cite it, add only what the promise needs, and keep a failing-first test only for invariants. Use for a bounded code change; a change that touches a journey screen or needs a design critic invokes task-plan first."
---

# Implement

The per-task graph is issue, plan, implement, prove, review, merge. For a bounded code change this
skill carries the plan and the implementation together. The binding rules are Keel's: load the
`keel:keel` skill first (plugin `keel`); without that plugin, read the project's own `KEEL.md`.
This skill adds what to do around them.

**Load the project's `KEEL.md` and `keel/KEEL_EXEC.md` first, when the project has them; their rules bind and win over this skill where they differ.**

## Plan first (one turn, no code)

1. Read the issue. Write the **promise** as one user-visible sentence, and the **paths** the change
   needs (files or directories, no globs). Start from the promise and search on purpose; do not
   list the tree.
2. Pick the card row (`keel/KEEL_PLAN.md`): docs/config/one-line/test-only, bounded code change, new
   public surface, or persistence/permissions/compatibility/security/external effects. A full-card row
   (new public surface or the last row) stops here and invokes `task-plan`, which runs the design critic.
3. Pick the proof: a path inside some journey step's `screen.scopePaths` → `journey` (stop here and
   invoke `task-plan`, which names the journeys and the critic); an invariant the user cannot see
   (schema, digest, concurrency, security) → `tests`; both kinds of promise → `both`; docs only →
   `none`. Reviews: 1 for every class today. `keel` is always in `skills` for code.
4. Put the promise, paths and proof command in the PR body as the Keel card. Outside an execution,
   a hand-written card is a card, not a persisted record.

## Emits and reads

- Reads the task's `keel.plan` record (or the card in the PR body): paths, promise, proof, skills.
- Records the Keel card as a `keel.card` signal (shape: `docs/keel/RECORDS.md`) when working in a
  GraphHelm execution; outside one, `.graphhelm/cards/issue-<N>.json` (the issue of your
  `issue-<N>-...` branch; never the shared `.graphhelm/keel-card.json`).
- Records the task steps it owns, one command each, signed as your own lane (from a GraphHelm
  checkout; `docs/process/DELIVERY.md` "Task records" has the token and the defaults):
  - on taking the issue: `python tools/task-record/task_record.py --lane <you> claimed --issue <N> --branch <branch>`
  - name the issue and the PR by the standard (`docs/process/DELIVERY.md` "Naming": issue
    `<Area>: <what changes>` ≤ 50, PR `type(area): <what changes>` ≤ 60, each body starting with
    `Summary: <one sentence>`); `claimed` and `pr_opened` read them from GitHub for the Team tab
  - after `gh pr create` **and after every push to the PR** (each fix head): `python tools/task-record/task_record.py --lane <you> pr_opened --issue <N> --pr <P> --head <sha> --reviewer <reviewer>` (records the review assignment in the same call)
  - only when the reviewer changes: `python tools/task-record/task_record.py --lane <you> review_assigned --issue <N> --pr <P> --head <sha> --reviewer <reviewer>`

  A verdict counts only on a head that has a `pr_opened` record; without it the Studio shows it
  as a verdict on an unrecorded head.

  The Runtime refuses a record whose lane is not the recorder (`GHCLI038_ACTOR_MISMATCH`).

## Method

**Before the first code edit, write the card.** Outside an execution, create
`.graphhelm/cards/issue-<N>.json` (N = your branch's issue; the hooks read it first, #1548) with
the Write tool (not a shell command), with the three required
fields: `{"promise": "<one sentence>", "scopePaths": ["<file or dir>"], "proof": "<command>"}`
(full shape: `docs/keel/KEEL_CHECK.md`). Edit code with Edit or Write, not shell scripts: the Keel
edit gate sees only those.

1. Work in your own worktree (`graphhelm workspace claim --root <root> --lane <lane> --task <n>
   --repo <repo>` creates it and records the claim). Never edit another session's checkout.
2. Gather context on purpose: open what the card names, then search for the exact symbol or
   caller. Cite each fact you rely on by file and line; say what you did not read. Do not dump
   the tree into the context.
3. Follow Keel: stay inside the paths, extend before adding, keep callers working. Name in the PR
   every early exit before the new rule (the review checks it: "Reach of each new rule" in
   `keel/KEEL_REVIEW.md`).
4. Tests: when the plan's proof is `tests` or `both`, write the test first, see it fail on the
   parent, then fix. Run the `test-audit` gate on every new or changed test. When the proof is
   `journey`, do not add unit tests for what the journey observes; `journey-prove` (#381) proves it.
5. Run the tests the change reaches, plus the repository's lints for touched code. List each
   command and its result in the PR body (passed, failed, skipped, unobserved, separately).
   The existing test files of every module you changed are reached tests: run them, not only
   your new ones.
6. Open the PR: summary, `Closes #N` (only issues you mean to close), the card, tests run, and
   the identity line `Session: <name> · Head: <sha8>` on every comment and commit body.

## Completion

Done when the PR is open at a committed head whose listed tests were run on that head. A claim
you did not observe ends with `OBSERVER_MISSING: <what>`.

Next, prove the promise: invoke `journey-prove` when the plan's proof is `journey` or `both`;
for `tests`, the listed test run on the head is the proof. Then the change goes to one review.

## What comes next

| After this | Next skill | Who acts |
|---|---|---|
| PR open, proof kind is journey or both | journey-prove | author |
| PR open, proof kind is tests (listed tests green on head) | blind-review | assigned reviewer, not the author |
| BLOCK on your head | implement on the same branch, then a new review on the new head | author |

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
| Unsure about the whole flow | graphhelm-guide |
