# Journey-Proven Development: a portable guide

Journey-Proven Development (JPD) starts every change from a promise the user can observe ("the
CLI greets me", "`GET /items.json` lists apple") and writes that promise down as a **journey**: a
small graph of screens (observable states) and edges (the acts that move between them). The
journey is the proof. A change is done when an observer has watched the journey hold at the
committed head, and a deliberately broken product makes the same journey fail. This guide is the
part any project can adopt with the `graphhelm` CLI; the full design is
[JOURNEY_PROVEN_DEVELOPMENT.md](../harness/JOURNEY_PROVEN_DEVELOPMENT.md). A runnable example is
[`examples/jpd-quickstart/`](../../examples/jpd-quickstart/README.md).

## Rules

1. **A promise is done only when an observer proves it.** Agent agreement, a passing build or a
   reviewer's reading is advice, not proof.
2. **No observer, no proof.** When nothing installed can observe the promise at the strength it
   needs, the answer is `OBSERVER_MISSING`, never a weaker check silently counted as proof.
3. **A journey must catch a break.** Green on good code is half the proof; a sabotage patch must
   come back `caught`.
4. **Only the owner approves** (an agent never does, except the `keel-journey-qa` skill acting on the owner's explicit delegation, which approves only when all seven points pass). A draft journey is never proof and never runs a command or a
   mutating request.

   **Two challenges and a red run first (#3167).** Approval is refused until two different sessions
   recorded `held` with `graphhelm journey challenge <id> --by <session> --attacked "<what>" --outcome held`
   and `graphhelm keel test sabotage --repo . --journey <id> --patch <break.diff>` came back `caught`,
   all on the flow's exact content. Only the owner can override, with a recorded reason. Details and
   limits: [journeys](../guides/journeys.md).

   **Scoped grant (#2625).** `graphhelm journey approve-grant <id> --grant <file> --actor <name>` lets a
   named actor approve without the owner token. The grant file lists `grants` entries, each with `id`,
   `actor`, `scope` (must include `journey.approve`) and optional `revoked`. The command refuses unless one
   entry names that actor, has the scope, and is not revoked. A successful approval also writes an audit
   record at `.graphhelm/journey-grant-audit/<flow>.json` (grant id, actor, flow, approved revision and
   digest, time). The plain `journey approve` command is still owner-only. To revoke, set `"revoked": true`
   on the grant entry; there is no separate revoke command yet.

   **The author's hand-off.** An author who wrote or edited a draft flow hands it to two blind
   `keel-journey-qa` subagents in turn, per flow id (`journey-prove`, step b2), and never judges it themself.
   Each records one challenge. A QA ends in `APPROVE` (owner delegation or scoped grant, and only the second can),
   `QA-PASS` (every point passed, nothing approved: after the second one the owner approves in the Studio or
   with `journey approve`) or `REJECT`.
5. **Failures are kept.** A later green run does not erase an earlier failure.

## The journey file

One file per journey: `.graphhelm/journeys/<id>.journey.yaml`, schema `graphhelm.journey-flow/1`
([`schemas/journey-flow.schema.json`](../../schemas/journey-flow.schema.json), version 1.4.0).

```yaml
schema: graphhelm.journey-flow/1
id: quickstart                 # lowercase, matches the file name
title: Client greets and lists items
status: draft                  # draft | approved (approval is written by `journey approve`)
approved: null
base: http://127.0.0.1:8765    # where http acts and browser screens are resolved
actors: [client]
secrets: []                    # ids of secrets an act may use (never the values)
risks: []                      # e.g. irreversible_effect, money, personal_data, security
screens:
  - id: start
    url: /health.json          # path on base; the start screen of an http flow is GET here
    state: stable              # loading|disabled|empty|error|retrying|success|partial_success|recovered|stable
    expect: [{role: status, name: "200"}, {role: json, name: status=ok}]
    scope: unknown             # or a list of project paths this screen depends on
  - {id: greeted, url: /, state: success, scope: unknown,
     expect: [{role: exit, name: "0"}, {role: stdout, name: hello}]}
edges:
  - id: greet
    from: start
    to: greeted
    acts: [{kind: cli, role: exec, name: sh hello.sh}]
paths:
  main: [greet]                # every path is a sequence of edges; `main` is required
drift: []
```

**Acts** (1 to 8 per edge, each `{kind, role, name}` plus optional `text` and `secret`):

- **Browser acts** (`navigate`, `activate`, `enter_text`, `select`, `upload`, `download`,
  `wait_for`, `inspect`, `submit`, `recover`, `approve`) target an element by accessible `role`
  and `name`; screen `expect` entries are `{role, name}` elements that must be visible. They need
  the browser observer (`graphhelm setup --project . --install-observer playwright`).
- **`http`**: `{kind: http, role: GET, name: /items.json}` sends the method in `role` to the path
  on `base`, with optional JSON body `text` and optional `headers`, a map of fixed, non-secret
  request headers (`headers: {x-tenant-id: t1}`; at most 16; `Host`, `Content-Length`,
  `Connection` and `Transfer-Encoding` are refused as `flow.backend_header_reserved`). Do not put
  a token in `headers`: the flow file is committed.
- **`cli`**: `{kind: cli, role: exec, name: sh hello.sh}` runs the argv in `name`, split on
  whitespace with no shell, in the project directory.
- **`tool`** (#2837): `{kind: tool, role: webmcp, name: rename_heading, arguments: {title: Hi}}`
  calls the WebMCP page tool registered under `name` in the page (the browser is launched with the
  WebMCP feature only for a flow that has one). `arguments` is the tool's arguments, an
  object (absent means `{}`; at most 4096 bytes of the flow's canonical text form (the one-line `{"k": v}` form with its separators, not compact JSON) and 8 levels, else `flow.tool_arguments_too_large`);
  `role` must be `webmcp` (`flow.tool_role_invalid`), `arguments` belongs to a tool act only
  (`flow.act_arguments_unexpected`), and `text`, `secret` and `headers` are refused, since a secret
  would land in the page. The tool is the hands and the screen is the proof: the
  screen the edge reaches is judged by what is rendered, and what the tool returned is recorded
  for the reader and never decides. No such tool reads as a missing locator, two with one name as
  an ambiguous one, a tool that throws as a failed act, and a browser without WebMCP as a missing
  observer. A draft that calls a tool is guarded like a destructive-looking act: held unless the
  owner marked the edge safe or the preview started the app itself.

A flow is either a browser flow (a `tool` act is a browser act) or a backend (`http`/`cli`) flow, never both. Backend `expect`
roles are `status` (HTTP status, exact), `json` (`a.b.0=value` compares a field, `a.b` asserts it
exists), `text` (body contains), `exit` (exit code, exact) and `stdout` (stdout contains). Each act
is bounded at 30 seconds. An act that cannot run is `fail`; an unmet expectation is `drift`.

**Proving a refusal (#2627).** A flow has one `base`, and a flow with `http` acts cannot also play
browser acts. To prove that an app refuses a request, write a backend-only flow: its `http` act sends
the request the app should refuse (no session cookie, or a header such as `origin: http://foreign.example`)
and its screen expects the refusal's `status` and the `json` reason the check returns. Never expect only a
failed connection: a refused connection is not the app's refusal. A flow cannot send `Host` (it is
reserved), so a check on the request's host, or a refusal of a non-loopback peer, cannot be proven this
way; name that gap `OBSERVER_MISSING` instead of faking it. Example:
`.graphhelm/journeys/studio2-auth-refusal.journey.yaml` (the Studio's no-cookie, foreign-`Origin`
and cross-site `Sec-Fetch-Site` refusals, played from loopback).

**Launcher.** A flow that sends requests needs the app running on an isolated port. Declare a
launcher in `.graphhelm/journey-fixture.json`:
`{"schema":"graphhelm-journey-fixture/1","script":"launch.sh","isolated":true}`. The script is
called as `up <dir> <runtime port> <app port>` and `down <dir>`. A `cli`-only flow needs none.
Approval needs the isolated launcher too (#3167): a sabotage run never breaks an app that is
already running ([journeys](../guides/journeys.md)).
An optional `ports` object pins the pair instead of taking two free ports:
`{"schema":"graphhelm-journey-fixture/1","script":"launch.sh","ports":{"runtime":8800,"app":5190}}`.
Each port must be 1024 to 65535, not 8793 (the GraphHelm default), and the two must differ; anything
else fails the watch with `watch.launcher_invalid`. A pinned pair that is already taken fails the
launch with `watch.launch_failed`; the launcher log says which port was occupied.
The app port is taken as ready as soon as it accepts a connection, so bind it only once the app
answers. When `up` fails, the tail of its stdout and stderr is kept in the validation report
(`failures[].launchLog`: `{path, tail}`); `<dir>` itself is removed.

**Environment.** `up` gets `GRAPHHELM_JOURNEY_FLOW` (the flow id) and, for a flow that declares
`states` (#1784), `GRAPHHELM_JOURNEY_STATE`: the state to seed. Once seeded, the launcher writes
that id to `<dir>/.graphhelm/state`; a launcher that cannot seed it writes nothing there, and the
state is reported `unobserved` (`watch.state_not_seeded`), never passed. For a flow without
`states`, `GRAPHHELM_JOURNEY_STATE` is unset and no confirmation is read.

**Generated contracts.** `journey compile` writes `<id>.json` (and `<id>.<path>.json`) next to the
YAML. Any other `*.json` in `.graphhelm/journeys/` (a hand-written or legacy contract) is never
executed: validation lists it under `standaloneContracts` as `unsupported` with reason
`standalone_contract_not_executed`, and under `unknown`. It does not block a sweep whose every
declared path completed, and it never counts as evidence. Move such files out of the directory to
keep the report clean.

## Commands

All take `--json` for the machine-readable envelope.

| Command | What it does |
|---|---|
| `graphhelm init --harness claude-code --project .` | Creates `.graphhelm/` and the owner token `.graphhelm/events.token`, and appends `.graphhelm/*`, `!.graphhelm/journeys/` and `!.graphhelm/journey-fixture.json` to `.gitignore`. |
| `graphhelm journey compile <id> --fmt --include-draft --project .` | Checks and formats the flow, writes its generated contract. |
| `graphhelm journey flows --project .` | Lists every flow with status, findings and whether it can be approved. |
| `graphhelm journey preview <id> --project .` | Plays a flow in the background (never proof); read it with `--read`, release a held destructive act with `--confirm`. |
| `graphhelm journey challenge <id> --by <session> --attacked "<what>" --outcome held\|broken` | Records one session's challenge of the flow's current content; approval needs two `held` from different sessions. |
| `graphhelm journey approve <id> --token-file .graphhelm/events.token --project .` | The owner approves the flow at HEAD; commit the result. |
| `graphhelm journey replay <id> --project . [--viewport web\|mobile]` | Replays an approved browser flow with the installed observer. `--viewport` plays one declared viewport and, on a flow that declares several, records nothing (#2903). |
| `graphhelm keel test validation --repo .` | Runs every journey path at committed HEAD in isolation. Exit 0 when every path of an approved flow is `completed`; 2 otherwise, with diagnostic `GHCLI039_KEEL_VALIDATION_BLOCKED` and `data.blockingReasons` naming why (for example `flow <id>: execution_failed, <detail>, flow_not_approved` for a failed draft: the concrete cause first, the draft beside it). |
| `graphhelm keel test sabotage --repo . --patch <break.diff> [--journey <id>]` | Applies a product-breaking patch in a temporary worktree and reruns validation. |

Sabotage verdicts (only `caught` exits 0; every other verdict exits 2):

- `caught`: at least one path ran and failed (`failed` or `drift`) after the patch.
- `missed`: every path stayed green; the journeys do not observe the patched code.
- `no_journey_ran`: nothing observed the break (no report, or paths only `not_run` or `held`).
- `journey_set_changed`: the patch changed which journey paths exist.
- `patch_touches_observer`: the patch edits `.graphhelm/`; sabotage must break the product, not the test.
- `baseline_not_green`: validation was not green before the patch.
- `patch_not_applicable`: `git apply` refused the patch at HEAD.

Validation and sabotage test only committed HEAD; uncommitted edits are invisible to them.

**Dependencies in the sabotage worktree.** Sabotage runs in a fresh worktree, which has no
git-ignored files. It links every `node_modules` it finds in your checkout (the root and each
workspace package's own, up to four levels deep, as pnpm lays them out) into the same place in the
worktree, and lists them in `linkedDependencies`. Other dependencies (a virtualenv, build output)
your launcher must install or link itself. When the baseline is red and the launcher output names
a missing module, the report says `baselineCause: dependencies_missing`; `baselineFailures` and
`baselineBlocking` carry the baseline's own reasons.

## Safety: drafts, approval and destructive acts

- A **draft** runs a `cli` act only after the owner confirms that exact digest and argv list
  (`confirm_needed` until then, #1662), and never sends a mutating request (`guard_refused`). Approval records the flow's digest at a commit, so the owner
  approves the exact argv and requests the flow holds.
- Any `http` method other than `GET`, `HEAD` or `OPTIONS` is a mutation, whatever its path says.
  In an approved flow it is held at `confirm_needed` until the owner runs
  `journey preview <id> --confirm`. A `cli` argv containing `rm`, `push`, `drop` or a deny-list
  word is held the same way.
- **Validation and sabotage never confirm**, so they never perform a held destructive act.
- Approval needs the owner token. Keep `.graphhelm/*` ignored except `.graphhelm/journeys/` and
  `.graphhelm/journey-fixture.json`.

## Adopt it in your project in 5 steps

1. **Install and init.** Install `graphhelm`, then run `graphhelm init --harness claude-code
   --project .` in your git repository. Track the journeys, not the token: `init` appends
   `.graphhelm/*`, `!.graphhelm/journeys/` and `!.graphhelm/journey-fixture.json` to
   `.gitignore`. Do not add a bare `.graphhelm/` line: git cannot re-include a file whose parent
   directory is ignored.
2. **Write one promise as a journey.** Pick the one behavior a user would notice first, write
   `.graphhelm/journeys/<id>.journey.yaml`, add an isolated launcher if it sends requests, and run
   `journey compile <id> --fmt --include-draft`. Commit.
3. **Preview it.** Run `journey preview <id>` and read it with `--read` until it passes;
   approval is refused (`flow.preview_not_passed`) without a passing preview. A draft with a `cli`
   act is first `held`: read the argv it shows, then rerun with `--confirm --confirm-digest <digest>
   --token-file .graphhelm/events.token`.
4. **Prove it catches a break.** Write a small patch that breaks the promise in product code and
   run `keel test sabotage --repo . --journey <id> --patch <break.diff>`; it must say `caught`. A
   `missed` means the journey does not observe what you think it does: fix the journey, not the
   patch.
5. **Challenge it, then approve it as the owner.** Two different sessions each run
   `journey challenge <id> --by <session> --attacked "<what>" --outcome held`. Then run
   `journey approve`, commit, and check that `keel test validation --repo .` exits 0.
