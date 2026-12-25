# Delivery process: GraphHelm + Keel

This is the only process for changing this repository. How code is written is
[Keel](../../KEEL.md); this page says how a change gets from an issue to `main`.

## 1. Issue

Every change starts from a GitHub issue. The branch is `issue-<N>-<short-kebab-description>`.
New community issues receive `needs-triage`. A maintainer assigns exactly one workflow label
(`current-wave`, `in-flight`, `tech-debt` or `product-vision`) and removes `needs-triage` when the
issue is classified; maintainer-created issues may start with their workflow label.

### Naming: issue and PR titles the owner can read

The Team tab shows each task as its issue number, title and one summary line, and each PR by its
title. They are read at a glance, so:

- **Issue title:** `<Area>: <what changes for the user>`, plain words, at most 50 characters, no
  file names, codes or issue numbers. Areas: Studio, Journeys, Keel, Runtime, Build, Skills, Docs.
  Example: `Studio: Team tab shows task titles`.
- **PR title:** `type(area): <what changes for the user>`, at most 60 characters, the same plain
  words, because the squash commit takes it. Example: `feat(studio): team tab shows task titles`.
- **First line of every issue and PR body:** `Summary: <one sentence, at most 100 characters, who
  gets what>`. The identity line follows it, and technical detail goes below.

`task_record.py` reads the title and the `Summary:` line with `gh` on `claimed` and `pr_opened`
(`--title`, `--summary`, `--no-github`); one that is too long is warned about and still recorded.

## 2. Keel card

How much card a change needs, and what goes in it, is [keel/KEEL_PLAN.md](../../keel/KEEL_PLAN.md).

## 3. Work

Follow the four Keel moves: start from the promise, start from the card and search on purpose, add
only the surface the promise needs, prove with the smallest adequate observer. Before review, the
author runs the tests of the touched crates/files and their direct tests, plus fmt, the source guard
and clippy on touched Rust crates, and lists each command and result. Push as soon as the fix and
its red-to-green regression proof exist, not after a broad batch, and finish the scoped checks on
that pushed head. A changed head needs fresh proof for the affected scope.

The full reached plan is not a PR gate; it runs once nightly on main.
[KEEL_MERGE.md](../../keel/KEEL_MERGE.md) step 2 says who runs it, when, and what a red run does.

**Pull request status.** `graphhelm/reached-tests` on a head is the reached plan, run by `main`'s
runner: `success`, `failure` (first failing step named) or `error` (no verdict: retried twice, then
once per change of the judging code, at most 10 runs). A head replaced while its run was going can
keep the mark `pending`. The merge command (§5) reads it. A head from another repository would run
its code here, so it stays unmarked until `python tools/reached-tests/pr_mark.py --pr <N>` names it.
Turn marking on with `tools/reached-tests/register_pr_mark.ps1`, off with `-Remove`.

**Retire the path you replace.** The rule and its `Retirement:` entry are in
[KEEL_EXEC.md](../../keel/KEEL_EXEC.md) (Write). To check it here, before opening the PR:

- Search from the actual entry points and check dynamic registrations, public consumers, manual
  commands, other platforms and persisted/wire contracts before calling a candidate unused. A rename
  alone does not make its target dead, and test-only calls are leads, not proof. When an index is
  stale or partial, read the source and report the remaining coverage gap.
- The entry goes in the PR body, not in a new card or schema field, and names the inspected
  paths/symbols and the evidence at the committed head; an **unobserved** candidate also names its
  risk and follow-up. If nothing became orphaned, say what was checked: a bare "none" is no
  evidence.
- Widen the card to the exact paths of confirmed dead candidates; unrelated older debt gets a
  separate task. A documented compatibility or migration obligation is a reason to retain, with its
  retirement condition; speculative future use is not.
- Removing a test still needs the `test-audit` deletion record and covering observer.
- Run only reached checks, with no test to keep a dead export alive and no full build, repository
  scan or new tool dependency for this record. `keel check` has no dead-code detector, so author and
  reviewer check it.

For journey execution evidence, [`keel test validation`](../keel/KEEL_TEST_VALIDATION.md)
can collect it in isolated fixtures; no gate, and missing coverage is unknown.

**Which tests a change reaches** is computed:
`python tools/reached-tests/reached_tests.py [--base origin/main] [--head HEAD]` reads the diff and
the workspace graph and prints the commands; its docstring and code hold the reach rules. A source
change lists the crate and its dependents; PR proof narrows it as below and documents the
selection. The `INSTALL.md` walk is `UNOBSERVED` unless its `graphhelm` was built from the head
(`--graphhelm` is used as given).

**One test budget for authors and reviewers:**

- Use `reached_tests.py` to find candidate checks, then select the touched scope and its direct
  tests. Check any "not mapped" path by hand. If the computed set misses an obligation, name the
  extra check and why it is needed in the card before running it.
- A full-package or whole-suite run is allowed only when the card names it and explains why, even
  when the script prints a whole-package command. Lanes do not pass `--allow-whole-package` by
  default (#1608): the whole `graphhelm-cli` package runs nightly on main (#1540), which reports a
  red on the board.
- Run Studio checks (`vitest`, `tsc`, npm scripts) only when `apps/studio` or something it imports
  is reached. Run `npm ci --prefer-offline --no-audit --no-fund` in that worktree's `apps/studio`
  only when `node_modules` is missing or `package-lock.json` changed. Use `vitest --maxWorkers=1`,
  including for related tests, to keep load low.
- Run journey previews only for flows whose file changed or whose screens the diff changes. A card
  may name more flows, saying why.
- Every cargo build, test and clippy run goes through the build slot ([LANES.md](LANES.md) §3). Run
  clippy only on touched crates; name and justify any broader lint scope in the card. Rust tests
  use `-- --test-threads=2`.
- Docs-only changes need only the applicable docs guards and `git diff --check`, not Rust builds,
  Studio checks or journey previews.
- Broad audits and all-journey coverage are explicit work, not feedback for every edit.

For scoped PR proof, retain a receipt with the exact head and base SHA, commands, scope,
environment and passed/failed/skipped/unobserved results.
A proportional `run_reached.py` JSON report (its `--output` file) serves; a PR does not require the
full plan. A rerun with the same `--output` reuses a step only if it passed, HEAD stayed, the tree
was clean and commit tree, command, cwd, tools and environment match. Preflight checks free disk, a
relative `CARGO_TARGET_DIR` and the browser toolchain path (`--skip-preflight` runs anyway). Raw
receipts stay in PR attachments/comments or untracked `.graphhelm/`, not source control.

**Without a Runtime** (a cloud or CI session with no `.graphhelm/` and no Runtime to post to), the
delivery runs on the CLI alone: put `Promise:`, `Scope:` and `Proof:` lines in the PR body, save it
to a file, run `graphhelm keel check --diff origin/main..HEAD --card <body.md> [--prove-new-tests]`
and paste its verdict into the body. Runtime records cannot be posted there, so say
`OBSERVER_MISSING: Runtime records (no Runtime in this session)` in the body instead of skipping
silently, and do not claim that Studio, the Stop and edit locks or the Runtime signals were
observed.

**Journey proof for screens (a signal, not yet a gate).** A PR whose scope touches a
journey screen runs `graphhelm journey replay <id>` at the head for each journey its card names and
pastes the JSON summary (paths observed, captured signal ids). `keel check` warns with
`keel.journey.card_missing_journey` and `keel.journey.replay_not_green` until that is true; both
stay warnings until the first end-to-end replay here has run.

**Before/after captures for screens (guidance, not a gate).** When the card's scope touches a
journey screen's `scopePaths` (`.graphhelm/journeys/<contractId>.json`), link in the PR body, for
each touched screen, a capture at the base and one at the head:
`graphhelm journey capture ... --contract <contractId> --step <stepId> --image <png> --pr <N> --phase before|after`,
with `--events`, `--execution`, `--keyring` and `--key-id`; or
`tools/playwright-observer/playwright_observe.py --journey <contractId>` (same four) for the head
ones. Name the journeys in the card (`journeys: [contractId]`, or a `Journeys:` line in the PR
body); `graphhelm keel check` then warns, without blocking, about a touched screen with no fresh
capture at the head (give it the same four: without them it reads none and warns for each). A PR
without captures merges like any other, and the review says what was not observed.

### The agent verifies; the user never does

Done means an observer proved the user-visible promise, run by the agent. A reply that asks the
user to verify ("try it in the app", "please test", "vai lá e testa", "me avisa se funcionou")
is not a delivery: run the journey observer yourself and report what it saw. When the change is
deployed, replay the journey against the deployed site after the deploy, not only at the head.
With no observer that can reach it, follow `OBSERVER_MISSING` in
[`keel/KEEL_EXEC.md`](../../keel/KEEL_EXEC.md). Only a product decision (approve a design, choose an
option) goes to the user. The plugin's Stop hook `plugins/graphhelm/hooks/handoff_stop_hook.py`
refuses such a reply once. Before asking for review, quote the diff-hygiene status line in the PR
body ([`keel/KEEL_EXEC.md`](../../keel/KEEL_EXEC.md), Hand off).

### Priority and delivery time

An owner-reported bug takes the P0 lane: assign its reviewer before the first push, give it the
next build-slot turn, and target merge within four hours. A holding lane yields at the next safe
boundary, saving its checkpoint and receipt; never kill an unknown process or discard work.
Normal work targets merge within one day. These targets never replace proof or independent review.
The release approver ([RELEASE.md](RELEASE.md)) reports for each merged PR the issue-to-first-push,
push-to-review-start and review-start-to-merge intervals. Record unavailable timestamps as
unobserved.

## 4. One review, by another session or a blind subagent

- The reviewer did not write the change; a **blind subagent**, when used, is spawned for the review
  only. What its brief may carry, who is not blind, and who runs the long builds and tests when a
  subagent reviews, is [`keel/KEEL_REVIEW.md`](../../keel/KEEL_REVIEW.md).
- Load probes, and whether a reviewer may create load, follow [LANES.md](LANES.md) §3.
- An orchestrator spawns the `keel` plugin's `keel-author`, `keel-reviewer` and `keel-scout` agent
  types (and `graphhelm:keel-journey-qa`) instead of a general-purpose agent, which starts with a
  much larger context.
- The review's first line names the reviewer and the head sha it read:
  `Session: <ListAgents name [ref]> · Head: <sha8>`, with `(blind subagent)` after the session
  name when a subagent reviews.
- **The review is dispatched in the turn the author returns (#1772),** because a finished PR
  otherwise sits idle: an orchestrator that gets a subagent author's report with an open PR spawns
  the blind reviewer in that same turn, with the PR number and the head sha from the report, and
  records `review_assigned`.
- **A BLOCK stands for the head it names.** The author answers it by pushing a fix (a new head) or
  by replying on the PR with why it does not hold; only then may a new reviewer be asked. Asking
  another reviewer about the same head until one approves is not a review.
- **Every review reads the PR's earlier comments first.** When a BLOCK is open on the head under
  review, the review names that BLOCK and says whether it still holds and why; an APPROVE that does
  not answer an open BLOCK on the same head is not a pass, and the merge (§5) waits for that answer.
  Reading the PR's own comments is part of the review, not a finding handed over in a brief.
- **One review for every kind of change**, including security,
  persistence, concurrency and destructive changes, until the owner raises it. A change that touches
  a `keel.yaml` invariant class still needs the isolated tests `keel/KEEL_EXEC.md` asks for, with
  their failure list; the review checks they are there. For a user-visible change the reviewer also
  runs `graphhelm journey replay` for each journey the card names, on the head, and pastes its
  summary.
- The reviewer **reuses the author's exact-head receipt** (§3) and reruns only one or two tests the
  risk needs; for persistence, permissions, compatibility or security changes, the tests those paths
  reach, not the whole plan ([`KEEL_REVIEW.md`](../../keel/KEEL_REVIEW.md) step 2). Missing, stale,
  red or pending evidence requires repair of that scope. The review still examines the diff, earlier
  comments and the proof, security and compatibility risks included.
- **The reviewer runs the Keel check on the head under review and pastes its output** in the
  review: `graphhelm --json keel check --diff <base>..<head> --card <card.json> --body <body.md>`,
  where `<base>` is the merge base with `main`, the card is the PR body's card saved as JSON
  ([`docs/keel/KEEL_CHECK.md`](../keel/KEEL_CHECK.md) has the shape) and `<body.md>` is the saved PR
  body. On `keel.scope.path_outside_card` (exit 2) the author widens the card in the PR body (and
  says why) or removes the change. Counts and warnings are signals, not a verdict.
  A change whose row in §2 needs no card is checked without `--card` (counts only).
- **A change to Rust code also runs the lints on the crates it touches**, by the author, because
  tests alone do not catch a lint:
  `cargo +1.97.1 fmt --all -- --check` and, through the build slot,
  `cargo +1.97.1 clippy --locked -p <crate> --all-targets --all-features -- -D warnings` for each
  touched crate. If a manifest, lockfile or shared-crate change needs broader lint coverage, the
  card names that scope and explains why before a workspace run (`--workspace` instead of `-p`).
- **A change to any Rust file also runs the workspace-wide source guards**, because they read every
  crate's text and so are reached by any edit: `cargo +1.97.1 test --locked -p graphhelm-protocols
  --test authored_strings_across_the_workspace`.
- **Reuse preparation, not verdicts.** The author may hand the unchanged worktree and its warm
  isolated target to the reviewer for sequential use, and stops all writes and Cargo commands there.
  The reviewer verifies the remote, exact committed head, clean tree, toolchain/profile/features and
  target path, runs the reached commands independently through the slot, then checks head and clean
  tree again; if any identity changes, the result does not cover the requested head. Do not point a
  second worktree at that target, copy Cargo fingerprints, or execute binaries from an unverified
  artifact directory. A separate reviewer target stays valid when the handoff cannot be made, at an
  explicit cold cost.
- Run tests from the **committed** head, not a dirty tree: a check that compares the branch with
  `main` (the freeze rule) sees nothing before the commit exists.
- For a change that displaces a production caller, check its `Retirement:` record against the
  pinned diff and source. Answer missing evidence or known dead leftovers before approving;
  uncertainty may receive `APPROVE-WITH-RISK` only with the specific gap and follow-up named.
  Use the existing review, not another reviewer or a new build gate.
- The verdict is a word in the comment text: `APPROVE`, `APPROVE-WITH-RISK` (name the risk) or
  `BLOCK` (name the defect). GitHub review state stays `COMMENTED`, because every session shares
  one account.
- A deadline consulted once per iteration bounds the iterations, not the wall time: before
  approving a budget, ask what the longest thing between two checks can be; an unbounded call there
  makes the deadline advisory, and the constant must say so where it is defined.
- If the head moves after the review, the review covers only the sha it named. A prose-only edit of
  the PR body does not move the head and does not void the review.

## 5. Merge, by the reviewer

The reviewer who approved merges (a blind subagent included). There is no separate gate run and no
separate presser: the Keel checks the reviewer runs (`KEEL.md`), and the mark and Keel check the merge
command below reads, are what block, and a blocking finding is a `BLOCK`.

The steps, cleanup included, are in [`keel/KEEL_MERGE.md`](../../keel/KEEL_MERGE.md).

Merge here with
`python tools/reached-tests/merge_if_green.py <N> <sha> --subject "<text>" --body "<text>"`, run
from a checkout of current `main`, so that a branch cannot bring its own version of the rule and an
old branch still has the command: it merges nothing unless the newest `graphhelm/reached-tests` mark
on that commit is `success` and `graphhelm keel check` passes on it (#3164). A check that could not
run refuses too, and the refusal says why. The owner's mark override does not skip the check.

The command runs the check itself, with the `graphhelm` on `PATH` (so its rules are that
program's): it fetches the head into `--repo` (default: the current directory) without writing a
ref, compares it with `origin`'s base branch as it is then, and passes the pull request body as
`--body`. The card is that body; when it holds no card, the one committed at
`.graphhelm/cards/issue-<N>.json` on the head. Docs, or at most 5 lines outside docs, need no card
(the Stop hook's rule). A `gh pr merge` typed by hand or the GitHub page is not stopped. Two
checks run from here:

1. Closing check:
  `ci/closing-keywords.ps1 -Number <N> -Repository stabem/GraphHelm -Closes <issues>`. It reads the
  body and the commit messages; their union must equal the intent (the keyword rule is
  `keel/KEEL_MERGE.md`).
2. Read what landed: `git log -1 --format=%B origin/main` and `gh issue view` for every closed
   issue. Corrections go in a follow-up comment on the same PR.

Delivered is defined once, in [`keel/KEEL_MERGE.md`](../../keel/KEEL_MERGE.md). Releasing is a later
step. A plugin pull request that changes a group's shipped files bumps that group's version:
[`RELEASE.md`](RELEASE.md), "Versions between releases".

### Task records

`task_record.py merged` refuses unless GitHub confirms `MERGED` with a matching merge SHA.

Where a Runtime execution coordinates the lanes, each step that writes an identity
line also records the matching `task.*` signal, so the Studio draws each task's graph from
records, not prose. The signal's `type` is the kind, its `source` is
`{"type":"user","id":"<your lane>"}` and its `description` is one `graphhelm-task-event-v1`
document (`extensions/builtin/graphhelm-development-contracts/schemas/task-event.schema.json`),
which the Runtime validates:

| Step | Kind | Fields besides `schema`, `taskId`, `revision`, `at` |
|---|---|---|
| take the issue (§1), read and confirmed per LANES.md §4 "One issue lock" | `task.claimed` | `issue`, `lane`, `branch`, optional `plan`, `repo`, `journeys`, `parallel` (a second slice on its own branch), `leaseSeconds`. A held issue is refused (`GHCLI003`); a lane's own re-claim is admitted |
| release your own pre-PR claim | `task.released` | `lane`, exact `claimSequence`, `reason`; a claim with a PR is not released |
| release another lane's lapsed claim (Stop reconciler) | `task.released` | the same for that lane, plus `releasedBy: graphhelm`, signed only by `graphhelm` |
| release any open slice by key (owner actor only: `graphhelm execution signal`, or `/signal` with `X-GraphHelm-Actor-Type: owner`) | `task.released` | `lane` (the slice's), `sliceKey` (as the tasks route serves it), `reason`, `releasedBy` |
| retire or restore lanes (owner only) | `task.lane_retired` | `lanes` (1-64), `retired`, `reason`. While retired, a lane's open slices read `orphaned` and the Runtime refuses its records |
| plan it, **right after the claim** (§2) | `task.planned` | `lane`, `classes`, `reviews`, `proof`, `critic` `{mode, passScore, maxRounds}`, `summary` |
| say an open pre-PR claim is alive (the Stop reconciler does it each turn end) | `task.heartbeat` | `lane`; needs an open pre-PR claim, one per 300 s per task |
| open the PR (§3), and **again after every push** to it | `task.pr_opened` | `pr`, `headSha`, `journeys`, `lane`, optional `repo` |
| ask a reviewer (§4) | `task.review_assigned` | `pr`, `headSha`, `reviewer`, `ordinal` (1 or 2) |
| post the verdict (§4) | `task.review_verdict` | `pr`, `headSha`, `reviewer`, `verdict`, `commentUrl` |
| report current-review start, wait or resume | `task.review_activity` | `repo`, `pr`, full `headSha`, `reviewer` (the signer), current `reviewContextSequence`, a newer `revision`, `activity` (`waiting` with a one-line `reason`; `started` or `resumed` without). Never renews a lease or changes verdict or owner |
| merge and read what landed (§5) | `task.merged` | `pr`, `mergeSha`, `closes` (exactly the issues the squash closed), `merger` |
| a PR closed without a merge (the Stop reconciler records it; by hand only to repair) | `task.closed` | `pr`, `reason` (`superseded` or `abandoned`), `by` (the superseding PR, or the PR itself) |
| grade the design, once per round, when the plan says `critic: design` | `task.critic_verdict` | `round`, `score`, `passScore`, `maxRounds`, `verdict`, `designRef`, `lane`, `reasons` |
| refresh the Lanes Backlog (the coordinator, #1469): the open `current-wave` issues no open PR closes, at most 25; `taskId` is `backlog`, the newest record wins | `task.queued` | `issues` (each `issue`, `title`, `openedAt`), `repo` |
| record an owner request (#1792) in the owner's words; opens no slice | `task.request_recorded` | `requestId` (`taskId` is `request-<requestId>`), `ask`, optional `title`, `recordedBy`; a later record replaces the ask |
| link an issue opened for a recorded request | `task.request_linked` | `requestId`, `issue`, `linkedBy`, optional `requestExecutionId` (a request recorded in another run) |
| frames of one journey run at the PR head (#1839): the PR's author only, for a journey the PR names | `task.journey_frames` | `pr`, `headSha`, `journey`, `result`, `ranAt`, `screens` (1 to 4), `lane`, plus one PNG attachment per screen; a new head clears them |
| hand a draft flow to journey QA, or answer it (#2940): `requested` only by the slice's author, `pass` and `reject` never by it | `task.journey_qa` | `flow`, `verdict` (`requested`, `pass`, `reject`), optional `digest` (never verified), `by`; `reject` makes the next step `implement` |

Judge claims and lanes by `GET /v1/executions/<id>/tasks`, never by a threshold of your own. The
Runtime hands a request with no linked issue to a free lane as an owner `operator_note`; that lane
opens the issue, claims it and records `request_linked`. A hand-off with no link lapses
(`GRAPHHELM_DISPATCH_LEASE_SECONDS`, default 600) and goes to another lane, at most 3 in all. A lane
that recorded a request, or never owned or reviewed a slice, is never handed one.
`task_record.py --help` says how to read the requests reply.

`taskId` is `issue-<N>` for the whole life of the task. An issue worked in several PRs is one
task with one slice per PR: record `task.claimed` with the new slice's own branch before its
`pr_opened`, so that merging one slice never hides the next. On `claimed`, name `repo`
(`stabem/GraphHelm`, for the Studio's links) and the journey the issue serves (a stem of
`.graphhelm/journeys/*.journey.yaml`), and pass `--assigned-by` when an order came from someone.

**Plan is a recorded step:** a claimed task shows **Plan** lit until its `task.planned` arrives,
then **Implement**, or first **Critic** when the plan's `critic.mode` is `design`; one recorded
after the PR opened does not move the task back.
`task_record.py planned --summary "<one line, at most 300 characters>"` takes the other fields from
`graphhelm keel plan`, so they are the planner's decision, never retyped.

The Runtime refuses (`GHCLI038_ACTOR_MISMATCH`) a `task.*` signal whose `source.id`, `lane`,
verdict `reviewer` or `merger` is not the recording actor.

**The lane recipe: one command per step.** Lanes share one MCP
registration, so record each step with `tools/task-record/task_record.py`, which POSTs
`/v1/executions/<execution>/signal` with `X-GraphHelm-Actor: <lane>`. The command for each step is
the table in LANES.md §4. The script derives a critic round's verdict from its score and round;
`exhausted` needs a person.

- **Token.** **The value sent for a `task.*` record is the lane's own credential**,
  `<events>.agent.<lane>.token`, which the owner or orchestrator mints once per lane and execution
  (`graphhelm tasks credential`; `task_record.py` prints the full command when the file is missing,
  and `--allow-shared-token` sends the shared token instead). `--token-file` names the Runtime's
  `.graphhelm/events.agent.token`, relative by default, so from a lane worktree pass the absolute
  path. A Runtime started with `serve --require-lane-credential` refuses the shared token; to switch
  that on, upgrade the Runtime, mint one credential per lane, then restart with the flag. Never use
  the owner's `events.token` as a lane record's bearer.
- **Defaults.** `--url` (loopback only) is `http://127.0.0.1:8793`, `--repo` is `stabem/GraphHelm`,
  and the execution comes from `--execution` or a `team.json` binding, never a fallback.
- **Every push is a `pr_opened`**, because a verdict counts only on a head that has one. It requires
  `--reviewer` and records `review_assigned` too; record `review_assigned` alone only when the
  reviewer changes.
- **Retries.** Re-running a step that may have landed is safe (`already recorded`), and any changed
  value is a new record.
- **Limit.** Every credential file belongs to one OS user, so a session that reads another lane's
  file can sign as that lane: hand each lane only its own path.

The MCP `signal` tool signs as the lane when a call names `lane` and `credentialFile`; that is the
door for `task.*` records, and a call without them is refused for a lane's record.
`task_record.py … --dry-run` prints the exact signal to send. `graphhelm execution signal` writes as
`owner-cli` and is not a lane door.

### The pipeline autopilot

`graphhelm serve --autopilot <file.json>` (#2005) starts an agent to fix a broken delivery stage;
`serve --help` names the stages. The stages are
`core/execution/src/autopilot.rs`; the waits, caps, file fields and defaults, pause conditions and
the environment the agent inherits (an allow list, so no provider key passes and there is no paid
fallback; `env.allow` adds names) are `apps/cli/src/commands/serve/autopilot.rs`. Its `launcher`
argv may hold `{lane}`, `{role}` and `{brief}`. Shortest file, beside its prompt files:

    {"execution": "team", "launcher": ["claude", "-p", "--permission-mode", "acceptEdits"],
     "prompts": {"author": "author.md", "reviewer": "reviewer.md", "merger": "merger.md"}}

## 6. Housekeeping

Lanes sharing one machine also follow [LANES.md](LANES.md).

- A session removes only what it created, by name: its worktree, its branch, its scratch
  directory. A worktree or directory is removed with `graphhelm workspace remove <dir>`, which
  never follows a junction (#1663). Never sweep other sessions' worktrees or branches, and never run
  `git worktree prune` by hand. The one exception is `graphhelm workspace sweep --all`, which the
  merger and the scheduled job run by rule ([LANES.md](LANES.md) §2, #1578).
- A lane's worktree is `<root>/<lane>/<task>/wt`, made by `graphhelm workspace claim` (LANES.md
  §2). Outside lanes, worktrees live under `<repo>/.worktrees/<branch>` (or the tool's own root,
  such as `.claude/worktrees/`). Put scratch and cargo targets in a task-specific directory outside
  the repository. Follow any stricter local disk policy supplied by the owner.

## 7. Traps that produced false readings

- A failed `git fetch` leaves the ref at its old value and the next `rev-parse` succeeds. Check the
  fetch's exit code.
- Bash: `$?` after a pipe belongs to the last command. Never pipe a run whose exit code matters;
  redirect to a file and read the file separately.
- MSYS mangles some `<ref>:<path>` shapes; use `MSYS_NO_PATHCONV=1` or the blob sha.
- `git ls-tree` without `--full-tree` is scoped to the current directory and returns empty with
  exit code 0.
- A zero produced by your own filter measures the filter. Put a known positive in the same command.

Old-process note names in comments and specs resolve in
[ARCHIVE_NAMES.md](ARCHIVE_NAMES.md).
