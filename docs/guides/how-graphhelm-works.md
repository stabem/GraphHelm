# How GraphHelm works

The longer version of the [repository README](../../README.md): how a change moves from a request
to evidence, what each Studio view shows, what a journey run can and cannot tell you, and how runs
are compared. GraphHelm is experimental; the README lists
[what works today](../../README.md#what-works-today).

## How a change flows

1. **Request.** You ask for a change in your agent host (for example "let users reset their password"). The work is recorded as one request.
2. **Agents work.** Agents open issues and pull requests for it. Each runs as a lane you can follow; a question an agent asks waits for your answer instead of being guessed.
3. **Journeys define the promise.** The user-visible promise is written as a journey: `.graphhelm/journeys/<id>.journey.yaml`, a small graph of screens (observable states) and edges (the acts between them), with explicit checks on each screen. A journey is a draft until it passes a preview and you, the owner, or someone you delegate to, approve it.
4. **Journeys run.** An approved journey is replayed at the committed head without a model call: in a real browser through the Playwright observer, or as `cli`/`http` acts for backends.
5. **You inspect the evidence.** Each step shows its result, the checks it made, the captured frame (browser journeys) and how it compares with an earlier run.
6. **You review the result.** For a PR, the review screen compares the journey's frames on `main` with the PR head's. The request moves to Proven only when its journeys passed.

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
