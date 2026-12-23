---
name: graphhelm-guide
description: Use when the user asks what GraphHelm is, how it works or where to start with it; how journeys, Keel and the five task steps fit together; what proves a change is done; who reviews, merges or approves a journey; or why a task waits at its step.
---

# GraphHelm guide

GraphHelm helps AI agents build software that you can check. After its issue, every task goes through five steps: plan, implement, prove, review and merge. Keel is the rule book for writing the change. A user journey is the trip a user takes through the product: the agent replays it and looks at each screen, which proves that what was promised to the user really works, not only that the code passes tests. To begin, ask to set up GraphHelm on your project.

**Answer in the size and form the person asked for.** A general question gets only the paragraph above, in their language. For a specific one, read the bundled [GraphHelm guide](../../README.md) and the sections below and answer only that. Commands, files, hooks and Runtime details come only when asked for.

Distinguish shipped behavior from product plans and host discovery from Runtime activation. When a claim depends on the current repository or a live execution, inspect that source before stating it as current.

## Journeys are the proof

Design: `docs/specs/2026-10-07-journey-first-keel-design.md`. Proof replays the touched journey at the head and sees its screens; a unit test or a status code is not it. Tests are kept for invariants a user cannot see (schemas, digests, concurrency, security). An unavailable observer stays `OBSERVER_MISSING`.

The agent runs the journey; the user never does. Never end work with "try it in the app", "please test" or "vai lá e testa": run the journey observer yourself (Playwright by default; after a deploy, against the deployed site), record the proof, and report what it saw. Only a product decision (approve a design, pick an option) goes to the user. The `handoff_stop_hook.py` Stop hook refuses a reply that hands verification to the user.

Journeys are flows in `.graphhelm/journeys/<id>.journey.yaml` (schema `graphhelm.journey-flow/1`: screens, edges, paths). `graphhelm journey compile` generates the frozen contracts `<contractId>.json`; never edit those by hand. A flow stays `draft` until the owner approves it, in the Studio's Proof view or with `graphhelm journey approve <id> --token-file …`; approval is refused (`flow.preview_not_passed`) until a preview of that exact flow passed (`graphhelm journey preview <id>`, read with `--read`). A blind reviewer lane can record a scoped agent review through the Runtime (`POST /v1/journey-flows/<id>/review` with its own scoped agent credential, after the author lane wrote the draft through `POST /v1/journey-flows/<id>/draft`), but that review never approves: the flow stays a draft until the owner approves it. An agent never approves a flow, except the journey QA agent following the keel plugin's `keel-journey-qa` skill on the owner's explicit delegation, which approves only when all seven of its points pass. The Runtime refuses a reviewer that ever wrote the flow, and a draft no lane wrote through that route. `graphhelm journey replay <id>` walks an approved flow headless with no model call and records sealed captures and walked transitions; `graphhelm journeys` and the Studio's Proof view show each step as fresh, stale or unknown at the head. `graphhelm keel check` warns, without blocking, when a change touches a screen with no fresh capture. Step-by-step with real output: `docs/guides/journeys.md`.

## One task, five steps

In any agent host, each step is a skill that names its record:

1. `task-plan`: paths, promise, proof kind (`journey`, `tests`, `both`, `none`), review count and skills, as one `keel.plan` record.
2. `implement`: the change inside the card under `keel`, with cited context; `test-audit` gates any test.
3. `journey-prove`: replay the touched journeys at the head, keep the first failure of every retry.
4. `blind-review`: one assigned reviewer runs the reached tests and `keel check` on the pinned head and posts the verdict.
5. `merge`: the approving reviewer merges the pinned head, reads back what landed, and releases the workspace.

`graphhelm-kickoff` starts a brand-new project; `journey-map` creates journeys for a project with none; `journey-contract` adds one for a new behavior. `keel plan` is still being built (`task-plan` says how to write the plan by hand); the `task.*` records each step emits are live. Skills advise; only GraphHelm's deterministic controls validate and publish graph changes.

Installing this plugin only exposes guidance: no CLI install, Runtime start, host rewrite, package activation or certification. The `graphhelm-setup` skill covers installing and starting.

## The whole flow, in order

Shipped (#2829): one entry skill, `graphhelm-work`, drives every task. A session handed a task loads it, reads `next` from that task in the `tasks` answer (the MCP `tasks` tool, `GET /v1/executions/{id}/tasks`, `execution status --tasks`), loads the skill `next` names, does that step, records it, and asks again. `next` is computed from the folded task alone: no clock, no network, no model.

`next` is on every task object and has four fields: `step`, `skill` (the skill to load, or null), `actor` (`{id, role}` or null; the role is `author`, `reviewer` or `approver`) and `because` (a fixed phrase plus at most one name; never a path, a URL or free text). `step` is one of `plan`, `critic`, `implement`, `review`, `merge` or `done`. A null skill on any step but `done` is reported as `OBSERVER_MISSING`, never as success: the session stops and names the missing skill.

| Task state | `step` | Actor | `because` |
|---|---|---|---|
| released and not merged | `done` | none | `released by <who>` |
| merged | `done` | none | `merged` |
| claimed, no plan recorded | `plan` | the lane, `author` | `claimed, no plan recorded` |
| design plan, critic has not passed | `critic` | none | `design plan waits for its critic` |
| planned, no PR open on a head | `implement` | the lane, `author` | `planned, no PR open on a head` |
| BLOCK on the head | `implement` | the lane, `author` | `BLOCK on head by <reviewer>` |
| PR open, no verdict | `review` | the reviewer assigned on the head, `reviewer`; none if unassigned or if the assigned reviewer is the author | `PR open on head, no verdict`, `PR open on head, no reviewer assigned` or `reviewer assigned is the author; another reviewer must be assigned` |
| approved on the head | `merge` | the reviewer who approved the current head, `approver`; none if that is the author | `approved on head`, `approved with risk on head` or `approval is the author's own; another reviewer must approve` |

Not shipped: the answers `claim`, `cleanup` and `diagnose` (no task record says when a cleanup finished or that no unblocker resolves a block, so they cannot be derived from records; the diagram below still draws them); the turn-start hook that hands a session its `next` (#2639); and the end-to-end demo.

```mermaid
stateDiagram-v2
    [*] --> plan: task opened
    plan --> implement: plan recorded, no PR yet
    implement --> review: PR opened on head
    review --> implement: BLOCK on head (same branch)
    review --> merge: APPROVE on head
    merge --> cleanup: merged
    cleanup --> done: worktrees removed
    review --> diagnose: blocked, no unblocker resolves it
    diagnose --> implement: owner names the fix
    diagnose --> done: owner closes it
    done --> [*]
```

Each arrow is a transition between two `next` answers, labelled with the record that causes it. State ids match the `step` names above, except `cleanup` and `diagnose`, which `next` does not answer yet.

Who acts at each state (the author never reviews or merges their own work). `plan`, `critic`, `implement`, `review`, `merge`, `journey-qa` and `done` are what `next` answers today. The skills live in the plugin and extension folders:

| State | Acts | Skill |
|---|---|---|
| `plan` | the author plans the claimed task | `task-plan` |
| `critic` | the design critic grades the design plan | none; waits for the critic |
| `implement` | the author writes and pushes the change | `implement` |
| `review` | one blind reviewer on the pinned head | `blind-review` |
| `merge` | the approving reviewer merges the pinned head | `merge` |
| `journey-qa` | one blind QA subagent checks the draft flow the author handed over (never the author) | `keel-journey-qa` |
| `cleanup` | the merger removes the PR's worktrees and local branch | `merge` |
| `diagnose` | the owner decides why the task is stuck | none; owner decides |
| `done` | the task is finished or was released | none; stop and report |

Declared detours: skill-to-skill rows of the step skills' transition tables that the diagram does not draw.

| From skill | To | When |
|---|---|---|
| `task-plan` | `task-plan` | the plan lacks a proof kind |
| `implement` | `implement` | a BLOCK on your head (same branch, then a new review) |
| `implement` | `journey-prove` | the proof kind is journey or both |
| `journey-prove` | `blind-review` | every approved flow replays green |
| `journey-prove` | `implement` | a step fails on replay, or the QA rejected a draft flow |
| `journey-prove` | `keel-journey-qa` | a draft flow the author wrote or edited goes to one blind QA subagent; the author records `journey_qa --qa-verdict requested`, and `next` answers `journey-qa` until the QA records `pass` or `reject` (a `reject` sends the author back to `implement` naming the flow) |
| `merge` | `blind-review` | the head moved after approval |

A blocked task names its unblocker (`cause`, `unblocker`, `where`, from the owner heartbeat), whose step comes next: a BLOCK on a PR sends the author back to `implement` on the same branch with the named defect, and a stall that only the owner can clear goes to `diagnose`.

Every step skill ends with its transition table (what its record leads to, who acts next), sends the session back to `graphhelm-work`, and carries the same "If in doubt" index for an unsure session.

The conformance test (`apps/cli/tests/skill_transitions.rs`) fails on a transition to a missing skill, a table row that is neither an arrow nor a declared detour, an arrow with no row, or a Runtime `(step, skill)` answer that the State table lacks or contradicts. The planned proof is not run: a demo task taken end to end by agents that received only `graphhelm-work` (claim, PR, review, BLOCK, fix, APPROVE, merge, cleanup).

## Prefer the GraphHelm MCP tools

With the `graphhelm` MCP server connected, read live state through its tools, not a shell (they show as `mcp__graphhelm__*` or `mcp__plugin_graphhelm_graphhelm__*`, depending on the host): `briefing`, `status`, `events`, `evidence`, `resume` and `memory_status`. If neither is connected, use the `graphhelm` CLI with `--json`, and say which source you used. `graphhelm init` registers a project-aware MCP command; `graphhelm setup --resolve home/.claude.json=register-mcp` can install one user-scope entry that resolves the active project by identity. Explicit `--url` and `--token-file` remain available for a deliberately pinned Runtime.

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
