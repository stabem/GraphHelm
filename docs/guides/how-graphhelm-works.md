# How GraphHelm works

The longer version of the [repository README](../../README.md): how a change moves from a request
to evidence, what each Studio view shows, what a journey run can and cannot tell you, and how runs
are compared. GraphHelm is early and unfinished; the README lists
[what works today](../../README.md#what-works-today).

## How a change flows

1. **Request.** You ask for a change in your agent host (for example "let users reset their password"). The work is recorded as one request.
2. **Agents work.** Agents open issues and pull requests for it. Each runs as a lane you can follow; a question an agent asks waits for your answer instead of being guessed.
3. **Journeys define the promise.** The user-visible promise is written as a journey: `.graphhelm/journeys/<id>.journey.yaml`, a small graph of screens (observable states) and edges (the acts between them), with explicit checks on each screen. A journey is a draft until it passes a preview and you, the owner, or someone you delegate to, approve it.
4. **Journeys run.** An approved journey is replayed at the committed head without a model call: in a real browser through the Playwright observer, or as `cli`/`http` acts for backends.
5. **You inspect the evidence.** Each step shows its result, the checks it made, the captured frame (browser journeys) and how it compares with an earlier run.
6. **You review the result.** For a PR, the review screen compares the journey's frames on `main` with the PR head's. The request moves to Proven only when its journeys passed.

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

Who acts at each state (the author never reviews or merges their own work). `plan`, `critic`, `implement`, `review`, `merge`, `journey-qa` and `done` are what `next` answers today. The skills:

| State | Acts | Skill |
|---|---|---|
| `plan` | the author plans the claimed task | `task-plan` |
| `critic` | the design critic grades the design plan | none; waits for the critic |
| `implement` | the author writes and pushes the change | `implement` |
| `review` | one blind reviewer on the pinned head | `blind-review` |
| `merge` | the approving reviewer merges the pinned head | `merge` |
| `journey-qa` | one blind QA subagent checks the draft flow the author handed over (never the author); approval needs two such sessions in turn | `keel-journey-qa` |
| `cleanup` | the merger removes the PR's worktrees and local branch | `merge` |
| `diagnose` | the owner decides why the task is stuck | none; owner decides |
| `done` | the task is finished or was released | none; stop and report |

Declared detours: step-skill transitions the diagram does not draw.

| From skill | To | When |
|---|---|---|
| `task-plan` | `task-plan` | the plan lacks a proof kind |
| `implement` | `implement` | a BLOCK on your head (same branch, then a new review) |
| `implement` | `journey-prove` | the proof kind is journey or both |
| `journey-prove` | `blind-review` | every approved flow replays green |
| `journey-prove` | `implement` | a step fails on replay, or the QA rejected a draft flow |
| `journey-prove` | `keel-journey-qa` | a draft flow the author wrote or edited goes to two blind QA subagents in turn; the author records `journey_qa --qa-verdict requested` before each, and `next` answers `journey-qa` until the QA records `pass` or `reject` (a `reject` sends the author back to `implement` naming the flow) |
| `merge` | `blind-review` | the head moved after approval |

A blocked task names its unblocker (`cause`, `unblocker`, `where`, from the owner heartbeat), whose step comes next: a BLOCK on a PR sends the author back to `implement` on the same branch with the named defect, and a stall that only the owner can clear goes to `diagnose`.

Every step skill ends with its transition table (what its record leads to, who acts next), sends the session back to `graphhelm-work`, and carries the same "If in doubt" index for an unsure session.

The conformance test (`apps/cli/tests/skill_transitions.rs`) fails on a transition to a missing skill, a table row that is neither an arrow nor a declared detour, an arrow with no row, or a Runtime `(step, skill)` answer that the State table lacks or contradicts. The planned proof is not run: a demo task taken end to end by agents that received only `graphhelm-work` (claim, PR, review, BLOCK, fix, APPROVE, merge, cleanup).

## The Studio: Graph, Lanes, Proof

The Studio is a local web page connected to your project's Runtime. It uses only the public Runtime API, so everything it does can also be done from the CLI or MCP. Details: [apps/studio/README.md](../../apps/studio/README.md).

**Graph: what was asked, and where it stands.** Each request you made, with the issues opened for it, their pull requests, and the result, as a graph or as Kanban columns. This is where you see dependencies and what is left. "Merged" is not "done": a card reads Proven only when its journeys passed their last replay. A card in review opens a large review screen with the journey's frames on `main` (Before) and on the PR head (Now).

**Lanes: who is working, and who needs you.** One card per agent with its request, progress, last action and idle time. Questions agents ask appear here with your reply. You can Wake, Reassign or Stop an agent, and a Needs action list collects what is blocked on you. The run's capacity is shown too.

**Proof: does it work, and what changed.** The project's journeys, grouped by feature. Run one and watch the browser being prepared and its log; then read the step cards: each step's status, its checks and its captured frame. A failed step names its cause. Compare a frame with an earlier run (see below), and Approve or Reject a draft journey as the owner.

## Journey-Proven Development (JPD)

JPD is the rule behind Proof: **a promise is done only when an observer has watched it hold.** Full guide: [docs/jpd/README.md](../jpd/README.md); design: [JOURNEY_PROVEN_DEVELOPMENT.md](../harness/JOURNEY_PROVEN_DEVELOPMENT.md).

A journey has:

- **An observable goal**: what the user should be able to do, in their terms.
- **Steps**: screens connected by edges; each edge has 1 to 8 acts (click, type, navigate, an HTTP request, a CLI command).
- **Explicit checks**: every screen lists what must be true there, such as a visible element with a role and name, an HTTP status, a JSON field, a CLI exit code or a line on stdout.
- **Evidence**: per-step results, captured frames for browser journeys, and the run kept in history.

Journeys can be browser flows (accessible roles and names, run by the Playwright observer) or backend flows (`http` and `cli` acts). One flow is either browser or backend, not both.

Results are kept distinct:

| Result | Meaning |
| --- | --- |
| passed | The step ran and every check held. |
| failed / drift | An act could not run (failed), or it ran and a check did not hold (drift). |
| not run / skipped | The step was not reached, so nothing was observed. |
| `OBSERVER_MISSING` | Nothing installed can observe the promise (for example no browser observer). This is never counted as a pass. |

A screenshot on its own proves only that a screen was seen at a revision, not that the promise holds; the checks are what decide a step. A later green run does not erase an earlier failure. To show a journey really observes the code, `graphhelm keel test sabotage` applies a breaking patch and expects the journey to come back `caught`.

## Before/after and history

What Proof and the review screen compare, exactly:

- **Proof:** the selected step's frame in the run on screen is compared with the **newest earlier finished run that kept a frame for that same screen**. Past runs are listed as history (pass or fail, and when they ran), but you cannot pick two arbitrary runs to compare.
- **PR review (Graph):** Before is the journey's frame from the run on `main`; Now is the PR head's frame.
- **Modes:** Frame (one image), Side by side, Overlay, and Changes (changed pixels in red with the share of the screen that changed). Changes refuses frames of different sizes instead of stretching them.

Limits to keep in mind:

- A pixel difference is not automatically a regression, and an unchanged screen is not proof that behavior is right: the step's checks decide.
- Mobile frames come from an emulated mobile viewport in the browser, not from a physical device.
- Frames exist only for browser journeys; backend journeys show results and output, not pictures.
- A capture becomes `stale` when files in its screen's scope changed after it was taken.

## Other things to know

- There is no automatic fallback to a paid model provider: when a subscription runs out, the work pauses.
- An agent can record a blind review of a draft journey, but the journey stays a draft until it is approved.
- `graphhelm update` reinstalls the command line tool from `origin/main`.
- Keel decides *how* code in this repository is written ([KEEL.md](../../KEEL.md)); journeys decide *whether it works*.
