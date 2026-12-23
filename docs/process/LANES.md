# Lanes: many agent sessions on one machine

A **lane** is one agent session working this repository beside others on one machine, under one
GitHub account. This page holds what that sharing adds to [DELIVERY.md](DELIVERY.md).

`<lane>` is your session name, exactly as `ListAgents` prints it. `<root>` is the lane root. `<checkout>` is the owner's checkout, the one the Runtime serves.

## 1. Who decides

- Your session name is your address. Rename the chat to exactly `<lane>`.
- The coordinator gives orders and go-aheads. Report to it with `SendMessage`; never wait for the
  owner.
- On start, send `<lane> ready` plus one line on what you read first, then wait for an order.
- Read [`AGENTS.md`](../../AGENTS.md) and its [reading map](../../AGENTS.md#reading-map-by-step) before any work.
- **Only the coordinator assigns a reviewer**, one per PR. Do not pick one or review a PR you were
  not assigned; when none was named, ask. The assigned reviewer merges (DELIVERY.md §5).
- A lane holds at most **one implementation task, one review in progress and one waiting slot
  ticket**. With a review open, it starts no new implementation plan until the verdict (#1470).
- If a review of record already exists for your assigned head, tell the coordinator; add no second one.
- The coordinator picks each subagent's model and effort by task kind, never above the owner's
  roster (item 4 of the `graphhelm-team` skill).

## 2. Where a lane writes

- Everything of yours lives under `<root>/<lane>/`: worktrees, scripts, logs, temp files.
- Never write in `<checkout>`, `.claude/launch.json` included, or in the root of its drive. Read it
  and run its tools freely. Start a dev server from your own folder and open it with
  `preview_start {url}`.
- No bare `git stash`: every worktree shares the stash, so another lane can pop yours. Commit to
  your branch instead.
- One new worktree per task, cut from `origin/main`. Claim it so the Runtime can manage its
  lifetime, and release it when done. The worktree is `<root>/<lane>/<task>/wt`; one made with
  `git worktree add` is never reclaimed as a workspace.

      graphhelm workspace claim --root <root> --lane <lane> --task <issue> --repo <checkout> --base origin/main --branch issue-<N>-<slug>
      graphhelm workspace release --root <root> --lane <lane> --task <issue>

- **Remove a worktree or directory only with `graphhelm workspace remove <dir>`** (#1663).
  `node_modules` can be a junction into the owner's copy, and `Remove-Item -Recurse`, `rm -rf` and
  `git worktree remove --force` all follow it and delete the owner's files. Exit 3 means it could
  not finish.
- After a merge the merger cleans up the PR's worktrees and branch with
  `workspace sweep --merged-branch` ([KEEL_MERGE.md](../../keel/KEEL_MERGE.md) step 5).
- Otherwise remove only what you created, by name, and never touch another lane's ticket. The one
  sweep that removes by rule and prunes is `graphhelm workspace sweep --all [--apply]` (#1578).
  Without `--apply` it only reports.

**Jobs the orchestrator registers, once each.** Both run hidden, from a `pythonw` action, which has
no console; the sweep's action starts the CLI with `CREATE_NO_WINDOW`. Set `IgnoreNew`, and never an interval shorter
than the time limit, or a slow run restarts back to back.

- Machine sweep: `workspace sweep --all --apply --repo <checkout>` every two hours, limit two hours.
- Board sync (#1628), one job per execution, so merges and closes are recorded when no lane stops
  again: `plugins/graphhelm/hooks/tasks_reconcile.py --execution <execution> --url <runtime url> --token-file <graphhelm lane token> --repo <owner/repo> --lane graphhelm --adopt-opened --runtime-timeout 60 --log <file>`.
  Mint that token first with
  `graphhelm tasks credential --lane graphhelm --execution <execution> --token-file <owner token>`.
  Run it every 30 minutes, limit 15. `board_sync.stale` in the tasks reply means this job is missing.

## 3. Builds: one slot for the whole machine

Every Cargo build, test or clippy run goes through the build slot, urgent or not. One heavy build
runs at a time, and benchmark windows are respected. Which checks to run is DELIVERY.md §3;
docs-only work does not use the slot.

    graphhelm workspace slot --root <root> --lane <lane> --jobs 6 --label <what> -- cargo +1.97.1 test --locked -p graphhelm-cli --test cli -- --test-threads=2 keel_check::

- The slot refuses, before queueing, anything but a direct, scoped `cargo build`, `test` or
  `clippy` (one package and target per test; its refusal says what to change). Keep scripts and
  wrappers outside it. Benchmarks, load generators and store seeding run inside it too, because
  they load the machine like a build.
- A `cargo check` outside the slot uses `CARGO_TARGET_DIR=<root>/<lane>/target-check`.
- `npm ci --prefer-offline --no-audit --no-fund`, `vitest --maxWorkers=1`, `tsc` and standalone
  journey previews run outside the slot, one at a time. Cargo-based browser observers stay inside
  it with two test threads.
- Keep the slot's target warm. Do not export `CARGO_TARGET_DIR`, use `--shared-target` or run
  `cargo clean`: shared mutable artifacts can vouch for another worktree's code.
- `GRAPHHELM_TEST_TIME_SCALE=3`, set before the slot call, scales child-test hang catchers (1-20),
  never product budgets.
- **Never end a turn idle because a build waits.** Write code or the PR body, or read your review.
- After a reboot every background run is dead. Queue it again.

**Turns and jobs**

- **One waiting ticket per lane.**
- **Review and merge go first (#1470):** reviewers and mergers pass `--stage review` or `merge`
  (also to `run_reached.py`). It never preempts the holder, and an owner `--priority` waiter still
  goes first.
- Owner-reported P0 bugs take the next turn. The coordinator
  assigns their reviewer before the push; the holder yields safely, keeping a checkpoint and receipt.
- One root builds with up to `--jobs 16`; all roots building together share 24. A run that does not
  fit waits, and one asking for more than the whole budget is refused. A `jobs-budget` file in the
  admission directory overrides 24.
- Every GraphHelm build and `graphhelm update` shares that budget, so an older CLI or raw Cargo
  escapes it. `GRAPHHELM_BUILD_ADMISSION_DIR` moves the ledger (absolute path only).

**Load probes**

- No CPU stress tests on the shared machine, with one exception: a load probe, when the pull
  request's promise is about time or load. Only its owner runs it (the author, or a lane the
  coordinator names), inside the slot. Record its process ids; only its creator stops it. It never
  runs during another lane's benchmark or timed run, checked from the running processes.
- A blind reviewer creates no load by default: it reads the author's probe receipt and repeats only
  the probe the PR states, with its run count and duration. No stated count and duration, no repeat.

**Targets and disk**

- `<root>/.graphhelm-workspaces/slot-targets.json` (`targetRoot`, `cap` per lane, `minFreeGb`)
  makes the slot choose the build directory, so scripts export none. `cap` defaults to 3 and
  `minFreeGb` to 20 (0 disables the floor). A worktree directory name
  must be lowercase letters, digits, `.`, `_` or `-`.
- A run past the lane's `cap`, or still below `minFreeGb` after reclaim, is refused and names what
  to clear. `graphhelm workspace slot status` shows holders, waiters, targets and free space.
  Sweeps reclaim targets of gone or merged worktrees.
- Changing `targetRoot` moves nothing. Remove retired lanes' old directories by hand, never one a
  live process builds in.
- `run_reached.py --pr <number>` shares one warm target per PR. No sweep owns those targets (#2521).

**Reached runner (optional)**

    python tools/reached-tests/run_reached.py --repo . --base origin/main --head HEAD --root <root> --lane <lane> --output <outside-repo>/feedback.json

- It runs its whole computed plan. When that is broader than the PR needs, save the proportional
  command receipts instead. What a reviewer reruns, and the nightly full plan on main that no PR
  waits for, are DELIVERY.md §3–4.
- Pin the CLI with `--graphhelm <absolute path>` or `GRAPHHELM_CLI`. A running agent keeps its old
  launcher, so pass the path again. Keep the Runtime's executable and launch settings separate.
- It batches up to four adjacent Cargo steps per lease (`--no-batch-slot` for one each). Each
  step takes `--jobs 6` by default. Never put the outer runner inside the slot.
- Browser observers need `GRAPHHELM_JOURNEY_TOOLCHAIN_PROJECT` (a toolchain with
  `@playwright/test`); without it they are `UNOBSERVED` and the run is `incomplete`.
- The budget is 900 seconds (`--budget-seconds`), waiting included. A late, failed or incomplete
  run is not a pass: report the miss, and never drop a required check to fit. Long audits and
  experiments run as separate commands, experiments in an agreed quiet window.
- Do not pass `--allow-whole-package` by default (#1608). An exception needs its reason in the card and in that argument.
- The scheduled main whole run starts the runner in the primary checkout, never a lane worktree.
  Repair only that task's action, with
  `tools/reached-tests/register_main_whole_run.ps1 -Repo <checkout> -RunnerArguments @(...)`
  (`-WhatIf` first).

## 4. Task records

The owner's Studio Team tab is drawn from these records; their fields and rules are in DELIVERY.md
"Task records". From a lane worktree the token path must be absolute:

    T="python <checkout>/tools/task-record/task_record.py --repo <owner/repo> --token-file <checkout>/.graphhelm/events.agent.token --lane <lane>"

| When | Command |
|---|---|
| Start a task | `$T --issue N claimed --branch B --journeys <contractId>` (`--assigned-by <who>` if ordered; lease 1800 s, `--lease-seconds`; `--agent-kind`, `--agent-model` name the lane) |
| Right after the claim, before code | `$T --issue N planned --summary "<plan in one line>"` (`--paths <scope...>`, at most 64, else from git) |
| Give up your own pre-PR claim | `$T --issue N released --claim-sequence <seq> --release-reason "<why>"` |
| Keep the claim alive (the Stop hook does it) | `$T --issue N heartbeat` |
| Open a PR, and again after **every** push (also records `review_assigned`) | `$T --issue N pr_opened --pr P --head SHA --reviewer <reviewer> --journeys <contractId>` |
| Change the reviewer without a push | `$T --issue N review_assigned --pr P --head SHA --reviewer <other>` |
| Reviewer, after posting the verdict | `$T --issue N review_verdict --pr P --head SHA --verdict APPROVE\|APPROVE-WITH-RISK\|BLOCK --comment-url URL` |
| Reviewer: ack, wait or resume (below) | `$T --issue N review_activity --repo <owner/repo> --pr P --head FULL_SHA --review-context-sequence C --revision R --activity started` |
| Merger, only after your own `python tools/reached-tests/merge_if_green.py` run exits 0; if an earlier run of yours ended with 3 or was cut off, read the message of the merge commit, and when it carries your own identity line the merge is yours and you record it | `$T --issue N merged --pr P --merge-sha SHA --closes <issues the squash closed>` |
| PR closed unmerged (the reconciler does it; by hand only to repair) | `$T --issue N closed --pr P --reason superseded\|abandoned --by <PR>` |
| Design round when the plan says `critic: design` | `$T --issue N critic_verdict --round R --score 0-10 --design-ref <path> --reason "<why>"` |
| Coordinator: refresh the Lanes Backlog (#1469) | `$T queued` |
| Owner: retire or restore lanes (owner token) | `$T lane_retired --lanes a,b --retired true\|false --reason "<why>"` |
| Orchestrator: record an owner request, in the owner's words | `$T request_recorded --request-id <id> --ask "<ask>" [--title "<short>"]` |
| Orchestrator: link an issue opened for it | `$T --issue N request_linked --request-id <id>` |
| After `graphhelm journey preview <id> --project <worktree>` at your head | `$T --issue N journey_frames --pr P --head <sha> --journey <id> --preview-project <worktree>` |
| Author: hand a draft flow to journey QA | `$T --issue N journey_qa --flow <id> --qa-verdict requested [--digest <flow digest>]` |
| Journey QA, never the author (`reject` sends back to `implement`) | `$T --issue N journey_qa --flow <id> --qa-verdict pass\|reject [--digest <flow digest>]` |

- **Reviewer ack:** `--activity started` within 30 minutes of the assignment, before any build or
  test (#2421), or the Runtime re-routes the review (`reviewer_silent`). Later, record a deliberate
  wait with `--activity waiting --reason "<observed wait>"` and `resumed` (no reason), each with
  the next revision. That command submits by itself; with the MCP server you may `--dry-run` it and
  send it with `signal`. Confirm it in the tasks reply. An older Runtime's refusal has no fallback.
- `--closes` is recorded as given: name every issue the squash closed, none for a `Refs` PR. All
  lanes merge under one account, so the exit code of your own `python tools/reached-tests/merge_if_green.py`
  run is the evidence. If an earlier run of yours ended with 3 or was cut off, read the message of the
  merge commit; when it carries your own identity line, the merge is yours and you record it.
- **Record only as yourself.** The tool sends your lane credential
  (`graphhelm tasks credential`, once per lane) and without one sends nothing.
  `--allow-shared-token` sends the shared token instead, which a Runtime started with
  `--require-lane-credential` refuses.

**One issue lock.** The only lock for an issue is the Runtime `task.claimed` record on the team execution.

- Before assigning, an orchestrator reads `GET /v1/executions/<execution>/tasks?issue=<N>`, the
  issue's last comments and open PRs.
- A lane records `claimed` before its first edit and confirms it with that GET. No confirmation, or
  a timed-out claim, means no edit.
- A refused claim means stop. Take over only through an `assignedBy` handover.
- `--parallel` claims a distinct second PR of one issue on its own branch (#2298), never to work
  beside a holder on the same change.

### Benchmark declarations

`proof_recorded --issue N --proof-file <json>` records a bounded external benchmark declaration
(schema `graphhelm.benchmark-proof/1`); `proofs --issue N` reads them. Its fields are `runId`,
`harnessCommit`, `arms` (`name`, `commit`), `frozenDigest`, `artifacts` (`reference`, `sha256`),
`verdict` (`passed`, `failed`, `inconclusive`, `unobserved`), `limitations`, `deviations` and
`predecessor` (`null` on the first).

- It is testimony: nothing is fetched, and `passed` grants no approval or task transition.
- Correct it only by appending one that names the predecessor's digest, as the original signer.
  Keep every failed attempt; after a sequence conflict, read again before retrying.
- An ordinary tasks reply means the Runtime is unsupported; do not fall back to a free-form note.
- Deploy readers before the writer, and keep them on rollback: history is never rewritten.

## 5. Naming and messages

- Titles and the `Summary:` line follow DELIVERY.md §1; the identity line, DELIVERY.md §4.
- A message to another session: first one plain sentence that stands alone, then short bullets,
  shas and paths in backticks.
- **Every verdict goes to two places:** the PR comment, and a one-line `SendMessage` to the author.
  A verdict the author never hears is not delivered.

### No idle lanes

Owner order (#2636): an idle lane is a defect, and every turn leaves a record.

1. Read `briefing` and `status` for the team execution as your lane (MCP, or `graphhelm execution`).
   It stays held: never run `graphhelm execution resume` on it.
2. If you hold a claimed task, do its next step and record it (§4).
3. Claim only what your leader assigned. With no task, record "idle, needs assignment" once and
   message the leader once; it must assign within its next sweep (every 30 minutes), and until
   then you are the leader's open item.
4. Record every wait with who and what. While a task waits, fill only a free review slot with an
   assigned review; take no second task (§1).
5. Never end a turn without a record of what you did and what comes next.

### The wake loop

Do not recreate per-agent routines or sweeps, and never call `routine_no_update` for lane work.
Until GraphHelm wakes lanes itself (#2643), **whoever produces the next event messages its owner**:
an author who pushes messages the reviewer; a reviewer posts a verdict and messages the author,
APPROVE included; an approving reviewer merges, then messages the author. #2643 replaces this rule.

Studio's **Ask for status** appends an `operator_note` with `to: <lane>`, not a `SendMessage`.
Every active lane keeps this loop without being nudged, and arms it before ending a turn with work
pending, after recording the next action, owner and evidence:

1. Bind the host to the **team execution**: `executionId`, `runtimeUrl` and the token file path in
   the ignored `.graphhelm/team.json`, or `GRAPHHELM_EXECUTION_ID`, `GRAPHHELM_RUNTIME_URL`,
   `GRAPHHELM_TOKEN_FILE` and `GRAPHHELM_ACTOR=<lane>`, which take precedence. With the file
   alone, the lane comes from the session title, so set the actor where the host sends none. Keep
   the actor distinct from the MCP session identity.
2. Read `events` through the head, opening sealed notes with `evidence`. Act, within your
   authority, on each note whose `to` is exactly your lane, from owners and agents alike.
3. Call `wake_arm` with `cursor` at the last sequence you actually read (so a note that lands
   meanwhile still rings), your own `rendezvousId` and a finite `maturesInSeconds`. Keep its
   `sessionId`.
4. Wait with a **background task whose completion wakes the host**, hidden, outside the slot:

       graphhelm wake-wait --events <team-events-directory> --execution <execution> --session-id <sessionId>

   It is a bounded wait, not a daemon. A remote host calls `wake_wait` in the arming MCP session.
5. Exit 0 is a ring, 3 a timeout: either way read from your last cursor, then re-arm. A timeout
   does not mean no note came. Fix any other exit; never drop the waiter.

A note to you, an unaddressed note, any non-task append and a review assigned to you ring; other
lanes' task records do not (#1772). A host that cannot be woken reports
`OBSERVER_MISSING: host wake notification`; a lease alone is not a wake. After a reboot, restart the
host and the loop.

Before a Runtime upgrade that adds note routing fields, upgrade every direct reader of the event
store first: an old reader cannot replay them, and events are never deleted or rewritten.
HTTP-only hooks are updated after the writer switches. Report
release, writer activation, host activation and observed wake as separate statuses.

### Operator notes: answering with note_reply.py

A note stays pending until your own lane replies. The Stop hook blocks once and then lets the
turn end, so answer when it asks. It also blocks for a ready step the Runtime lists, such as a
BLOCK to fix (#2643); that guards a turn's end and replaces no wake. Reply with the helper, not a raw write, and never claim work you did not do (reporting a blocker is fine):

    python tools/task-record/note_reply.py --lane <lane> --execution <execution> --token-file <lane token> --reply-to <note id> --text "<what you did, or why not>"

- It prints `recorded at sequence <n>` after reading its reply back. On HTTP 409 with no
  read-back, check the journal: that note's reply key was already used.
- A note carrying `replyTo` is an answer and needs none. The hook skips notes older than 3 days and
  names them; answer those the same way (#2697).

### Installing the GraphHelm hooks in a lane folder

Install in the lane folder, never in `<checkout>`. Hooks load only in a **new** chat.

    claude plugin install graphhelm@graphhelm --scope local

Run it, and the undo, with `CLAUDE_CONFIG_DIR` set to the provider home. Set `env` in `<folder>/.claude/settings.local.json`: `GRAPHHELM_ACTOR`, `GRAPHHELM_EXECUTION_ID`,
`GRAPHHELM_RUNTIME_URL` and `GRAPHHELM_TOKEN_FILE` (absolute), or keep the last two in
`<folder>/.graphhelm/team.json`. Without a URL the hook uses port 8791, which may not be your
Runtime; with only actor and execution it prints `UNOBSERVED`. Set the actor even where the host
sends a session title. The lane is observed only once a new chat shows the hook's `FRESH` line.

Undo: delete that settings file, run `claude plugin uninstall graphhelm@graphhelm --scope local`
in the folder, and start a new chat.

### Codex process end

The implementation-author launcher needs the lane's own pre-PR claim, under a credential set up
beforehand: it mints none and claims nothing. A child that still has to register gets bootstrap
instructions only, claims as itself and returns a matching `task_admit` receipt before it gets the
task. The coordinator never claims for it, and presence or a "working" note does not count.
Reviewers use `review_assigned`, not the author's claim or this launcher.

    tools/codex-launcher/run-codex.cmd <lane> <unique-run-tag> <prompt-file> --execution <execution> --issue <N> --branch <branch> --repo <owner/repo> --claim-sequence <sequence> --url <runtime url> --token-file <token> --result-file <file>

A refused admission starts no worker, and the heartbeat still applies. A run that ends without a PR releases the lane's pre-PR
claims, so the issue is free at once.

### Ref-guard warning

The owner may install a warn-only git hook, after announcing it: `python tools/git-hooks/install.py`
(`--uninstall` removes it). It warns when an `issue-*` branch is deleted or loses its old tip
(#2669); it never blocks.

## 6. Never

- GitHub Actions: do not enable, run or rely on a workflow.
- Approving a journey. Only the owner approves journeys, except the `keel-journey-qa` skill acting on the owner's explicit delegation, which approves only when all seven points pass.
