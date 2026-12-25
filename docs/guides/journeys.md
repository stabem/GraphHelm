# User journeys: getting started

For an AI agent first, a human second. Every command below was run against a throwaway git
project; the output shown is real, trimmed with `…`. Paths are relative to the project root.

**Binary.** `journey compile`, `journey approve` and `journey replay` exist on `main` from
`ffc5a288` (#342) and `05e2ace3` (#348). The CLI installed by `graphhelm update` before those
commits has only `capture`, `walked` and `validate`. Check yours:

```sh
graphhelm journey --help    # must list: capture walked validate compile approve replay (and explore, for section 10)
```

If `compile` is missing, run `graphhelm update` (it reinstalls from `origin/main`). The output
in this guide comes from a debug build of the #348 branch, which matches `main` at `05e2ace3` for
these commands.

## 0. The model in one table

| Thing | File or record | Written by |
|---|---|---|
| Flow (the source you edit) | `.graphhelm/journeys/<id>.journey.yaml`, schema `schemas/journey-flow.schema.json` | you |
| Contract (generated projection) | `.graphhelm/journeys/<id>.json`, schema `journey-contract.schema.json` (JPD package) | `journey compile` / `journey approve` |
| Screen capture | signal `jpd.screen_captured` in a run | `journey capture` or `journey replay` |
| Walked transition | signal `jpd.transition_walked` in a run | `journey walked` or `journey replay` |
| Journey map (read model) | `graphhelm journeys`, `GET /v1/journeys`, Studio Proof view | read only |

A capture is proof that a screen was **seen** at a git revision. It is not proof that a promise
holds. With no observer, the honest result is `OBSERVER_MISSING`.

## 1. Set up a project

```sh
graphhelm init --project .
```

Creates `.graphhelm/{events,keyring,serve.key,events.token}`, a `.gitignore` entry and `.mcp.json`
(it never writes to your home directory). The recording commands below read the sealing key from
the environment, never from a flag:

```sh
export GRAPHHELM_EVENTS_KEY="$(cat .graphhelm/serve.key)"      # bash
$env:GRAPHHELM_EVENTS_KEY = (Get-Content -Raw .graphhelm/serve.key).Trim()   # PowerShell
```

Without it, `keel check` with records refuses with
`GHCLI001_ARGUMENT_INVALID: GRAPHHELM_EVENTS_KEY must supply 64 lowercase hexadecimal characters`.

## 2. Author a flow

`.graphhelm/journeys/checkout.journey.yaml` (the file name must equal `id`):

```yaml
schema: graphhelm.journey-flow/1
id: checkout
title: Shopper pays for the cart
purpose: A shopper with items in the cart reaches the payment step and is asked for their password.
status: draft
approved: null
base: http://localhost:3000
actors: [shopper]
secrets: [shopper_password]
risks: [money]
screens:
  - id: cart
    title: The cart with its items and the checkout button
    url: /cart
    state: stable
    expect: [{role: heading, name: Cart}, {role: button, name: Checkout}]
    scope: [app/cart/page.tsx]
  - id: pay
    title: The payment step that asks for the password
    url: /checkout
    state: stable
    expect: [{role: textbox, name: Password}]
    scope: [app/checkout/page.tsx]
edges:
  - id: cart.checkout
    from: cart
    to: pay
    acts:
      - {kind: activate, role: button, name: Checkout}
paths:
  main: [cart.checkout]
drift: []
```

The file must be canonical: `validate` checks the raw bytes, so **YAML comments are not
allowed** (`flow.not_canonical`); `journey compile --fmt` rewrites a flow canonically.

| Field | Meaning |
|---|---|
| `status`, `approved` | `draft` and `null` while you author; only `journey approve` sets `approved` and fills `{digest, revision}` |
| `secrets` | names only; replay reads each value from `GRAPHHELM_SECRET_<name>`. A kept frame paints a field filled from a secret (and password fields, credential `autocomplete` fields, frames) in magenta; every other field is only outlined, so its typed text is readable in the frame. Type anything sensitive as a secret, never as `text` |
| `scope` | repo-relative files or directories that render the screen, or `unknown` |
| `purpose` | what the journey proves for the user, in one sentence |
| screen `title` | what the screen is for |
| edge `intent` | optional: what the user does on the edge and why, including what is left as-is |
| edge `why` | what this step proves for the user, in a sentence a person who did not write the flow can check |
| expect `because` | why this expected value is the right one; required when it is not obvious |

A journey must say what it proves (#1287). The draft writer and `journey approve` refuse a flow
with no `purpose` (`flow.purpose_missing`), a screen with no `title`
(`flow.screen_title_missing`), a `submit` with no `enter_text`, `select` or `upload` before it
and no edge `intent` (`flow.submit_without_input`), or a path whose last screen expects nothing
its previous screen did not already show (`flow.outcome_unchecked`): click, click, submit and
"success" is not a test. `validate` reports the same gaps on an existing flow as
`flow.weak_journey` warnings, and the Studio test view shows the purpose, each step's inputs and
every check. For a save, end the path on the same page after a reload and expect the saved value.

An outcome is also checked where it shows next (#1785). When a path opens one item's page (a URL
with a `:param`) by activating a link, list item, row, cell, option, tree item or article that the
screen before it expects, that screen shows the item too. A `submit` on that item's page must then
be followed, on some path that plays it, by a visit to a screen at that other screen's URL that
expects something: "Arrived" turning into "Delivered" on the item page does not prove the item
left the agenda. The draft writer and `journey approve` refuse the gap as
`flow.outcome_elsewhere_unchecked`, naming the act and the screen; `validate` and the other
readers report it as a `flow.weak_journey` warning, and replay, keel and an approved flow's
status do not change. Close it with a second path that starts at the act and goes back, for
example `volta: [item.arrived, delivered.agenda]` ending on the agenda with the item `absent`.
A button is a command, not an item, so a page opened by a button carries no such duty.

A screen reached by a backend act has no picture, so a preview keeps a text frame for it (`frame: true`,
`kind: text`). A `cli` screen keeps the command's exit code and masked stdout and stderr; an `http` screen
keeps the response status, its content type and its body, plus `bodySha256`. Output and body are
masked like the driver's stderr (every `GRAPHHELM_SECRET_*` value, the home path, and the value of any request
header whose name contains `auth`, `cookie`, `token`, `secret`, `key`, `session`, `password`, `passwd`,
`credential`, `signature`, `apikey` or `api-key`, in any case) and cut to their last 4096 bytes; an `http`
frame says `bodyTruncated: true` when the body was longer. `bodySha256`, and a `cli` frame's `stdoutSha256` and
`stderrSha256`, are the sha256 of the whole text as decoded (invalid UTF-8 replaced) and masked, taken before
the cut: they tell two different outputs apart and reveal nothing the masked text does not, so they cannot
confirm a guess of a masked secret. A result kept before #2879 holds the digest of the unmasked text and is not
rewritten. An `http` frame never holds
request headers, cookies, `Set-Cookie`, `Authorization` or any response header other than the content type.
A result kept before this carries `frame: false` for those screens and still reads. A frame is evidence: it
is not part of the flow, so keeping it changes no digest or approval.

A journey also explains itself to whoever approves it (#1955). Every edge carries `why`, and every
non-obvious expectation carries `because`: one on a screen an `http` or `cli` act leads to, one with
a backend role (`exit`, `stdout`, `json`), or one that checks `text` or `absent`. The draft writer,
`journey approve` and `validate` on a draft refuse an edge with no `why` (`flow.step_why_missing`)
and such an expectation with no `because` (`flow.expect_because_missing`); an approved flow keeps
working and carries them as `flow.unexplained` warnings. Proof shows each step's WHY THIS STEP and
each assertion's reason. Both are part of the approval digest, so rewording one makes the approval
stale. Good:

```yaml
  - id: review.block
    from: approved-b
    to: blocked-b
    why: A BLOCK recorded on head B is reported even after B was approved, so an approval never hides an open objection.
    acts:
      - {kind: cli, role: exec, name: python run.py block}
```

with `{role: stdout, name: "\"matchingBlockIds\":[\"block-b\"]", because: block-b is the only BLOCK recorded at head B}`.
Bad: `why: runs the block command` and `because: expected output`: they restate the act and the
value, and tell the approver nothing.

Rules: ids match `^[a-z0-9][a-z0-9._-]{0,127}$`; acts and expectations name an ARIA role and
accessible name, never a CSS selector; secrets are names, never values. Bounds: 32 KiB file,
64 screens, 128 edges, 16 paths, 8 acts per edge. Full example with a secret and a submit act:
`apps/cli/tests/fixtures/journey_flow/checkout.journey.yaml`.

For watch and preview, a declared app launcher may mint secrets during `up`. It returns them
through `<fixture dir>/.graphhelm/secrets.env`, written with mode `600`: one raw
`GRAPHHELM_SECRET_<name>=<value>` entry per line, with no shell quoting or expansion. Only keys
with a nonempty ASCII letter/digit/underscore suffix are accepted; other environment keys are
ignored. The optional file is bounded to 64 KiB, each value to 4096 bytes; empty values, duplicate
keys and links are refused. Errors name only `/launcher/secrets`, never the contents.

Preflight runs after launch. Launcher values take precedence over inherited values for that run;
an uppercase launcher key such as `GRAPHHELM_SECRET_STUDIO_TOKEN` also supplies the lowercase
flow id `studio_token`. Only secrets referenced by the selected paths reach the browser driver's
environment. They are never exported into the runner's global environment or written to its
session/preview records. A launcher without this file keeps the inherited-secret behavior.

## 3. Validate, compile, approve

```sh
graphhelm journey validate --all --json
```
```json
{"ok":true,"command":"journey.validate","data":{"checked":1,"files":[{"file":".\\.graphhelm\\journeys\\checkout.journey.yaml","findings":[],"ok":true}],"findings":0,"project":"."},"diagnostics":[]}
```

`validate` takes `<id>.journey.yaml` and `<contractId>.json` files, or `--all`. Exit `0` clean,
`2` findings, `3` input error. A broken flow (wrong file name, missing scope path, edited after
approval):

```json
{"ok":false,"command":"journey.validate","data":{"checked":1,"files":[{"file":"bad.journey.yaml","findings":[
 {"code":"flow.id_mismatch","message":"flow filename must match its id","pointer":"/id"},
 {"code":"flow.scope_path_missing","message":"scope does not exist","pointer":"/screens/1/scope/0"},
 {"code":"flow.approval_stale","message":"approval does not bind this flow projection","pointer":"/approved/digest"}],"ok":false}],"findings":3,…},
 "diagnostics":[{"code":"GHCLI034_JOURNEY_FLOW_INVALID",…}]}
```
exit `2`. Contract files report `schema_invalid`, `invalid_id`, `contract_id_mismatch`,
`duplicate_step`, `unknown_actor`, `unknown_step`, `screen_inconsistent`, `scope_path_missing`.

Compile turns flows into contracts. Drafts are skipped unless asked:

```sh
graphhelm journey compile --check --json        # verify generated contracts match; writes nothing
```
```json
{"ok":true,"command":"journey.compile","data":{"files":[…],"skipped":[{"id":"checkout","reason":"draft"}],"written":0},"diagnostics":[]}
```
```sh
graphhelm journey compile --include-draft --json
```
```json
{"ok":true,"command":"journey.compile","data":{"files":[…],"skipped":[],"written":1},"diagnostics":[]}
```

Other flags: `--fmt` rewrites the YAML canonically; `--force` replaces a differing handwritten
contract; positional ids limit the selection.

Approve binds the flow to the project's committed `HEAD` (commit first; SHA-256 git repositories
are refused). It also needs two challenges and a red sabotage run, described below:

```sh
git add -A && git commit -m "journey: checkout flow"
graphhelm journey approve checkout --token-file .graphhelm/events.token --json
```
```json
{"ok":true,"command":"journey.approve","data":{"approved":{"digest":"sha256:c1be00bf…","revision":"26ac5f4c…"},"id":"checkout","status":"approved","written":2},"diagnostics":[]}
```

It writes `status: approved` plus `approved: {digest, revision}` into the YAML and regenerates
`checkout.json`. Commit both files.

**A reviewer agent's approval (#1130).** A blind reviewer lane approves without the owner
token, through the Runtime, and both identities come from the store, never from an argument:

1. The author lane writes the draft through the Runtime: `POST /v1/journey-flows/checkout/draft`
   with body `{"yaml": "<the whole flow>"}`, authenticated with its own scoped agent credential
   (`GRAPHHELM_AGENT_CREDENTIALS`, one per lane). The Runtime writes the file and records the lane
   as a writer of the resulting digest (`journey_flow_drafted`, id
   `journey-drafted-<16 hex of the flow>-<16 hex of digest and writer>`). The bytes must change the
   file, so re-posting someone else's draft claims nothing.
2. The reviewer lane approves: `POST /v1/journey-flows/checkout/review` with body
   `{"checked": "docs/PROJECT.md Journeys: checkout screens, buttons and end match"}`, under its
   own scoped credential.

The Runtime takes the reviewer from the credential and the author from the lane that wrote the
current digest through the draft route. It refuses, writing nothing, when no lane wrote the
current digest that way (a file edited outside the route has no author), when the reviewer wrote
any version of the flow, when `checked` is empty, and for the owner token or the shared agent
session token. The approval record is `journey_flow_agent_approved` (id
`journey-agent-approved-<32 hex>`) in `graphhelm-owner`, appended as the reviewer, carrying
`reviewer`, `author` and `checked`. The generic signal route refuses both reserved kinds.
Since #1309 ruling A a reviewer record is a review, not an approval: the flow stays `draft`, and
`validate` and `replay` accept only the owner's record.

**The preview record (#1309).** The owner approves only a flow whose preview passed. When a preview
run ends with every step passing, the runner that played it appends `journey_flow_previewed` (id
`journey-previewed-<first 32 hex of sha256(flow id, digest, scope commit)>`) to `graphhelm-owner`,
as the System actor `journey-preview-runner`. The record carries the flow id, the draft digest, the
scope commit, `result: pass`, a sha256 over the step results and frame bytes the runner captured,
and the runner binary's sha256 and version. The scope commit is the latest commit that touched the
flow file or any path its screens scope, so an unrelated commit keeps a preview valid and a change
to a scope path voids it. A run with any screen not reached or any edge skipped is not a pass
(`result: fail`, `reason: preview.incomplete`) and records nothing (#1633). `journey approve` refuses with `flow.preview_not_passed` until such a
record exists for the current digest and scope commit. A flow file or scope path that was never
committed has no scope commit, so its preview records nothing and approve stays refused until those
files are committed and the preview runs again (#1635). The kept
`.graphhelm/journey-previews/<id>/state.json` is a cache for the Studio and proves nothing. No HTTP,
CLI or MCP route records a preview: the generic signal route refuses the kind. A preview kept before
this change was keyed on HEAD and reads as not run until it runs once more. Limit: as with the
owner's record, a process running as the same OS user that writes `.graphhelm/events` directly can
still forge the record; it needs a deliberate binary-level act, not a written file.

**A flow that admits it is not fully observed (#1633).** When a flow's `title` or `purpose`, or a
screen's or edge's `title` or `notes`, contains `OBSERVER_MISSING`, the flow says part of its
purpose has no observer yet. `journey validate` reports the blocking finding
`flow.observer_missing` at that field, `journey flows` lists the flow as not approvable, and
`journey approve` refuses it, even with a passing preview. Remove the mark only once that part is
observed.

**Approving several drafts at once (#1309).** On the Studio's Journeys rail, **Approve N** counts the
drafts the single Approve button would accept: `approvable`, with a passing preview on the current
version. It first opens a confirm step that names every flow; **Approve all** then approves them one
after another, each through the owner-only approve route, so each gets its own owner record and
the Runtime's preview gate decides each one. A flow the Runtime refuses is listed with its reason
and the rest continue. The button is disabled while the batch runs.

**What a scope commit does not see.** A preview stays valid until a commit touches the flow file or
one of its scope paths. A change to shared code outside those paths (a common component, a
library, configuration) does not void it, even when the journey depends on it. Name in a screen's
`scope` every path the journey really depends on; the narrower the scope, the longer a preview
outlives changes it should have seen.

**Two challenges and one red sabotage run (#3167).** Beside the preview, `journey approve`
refuses until the owner store holds, for the flow's exact content:

1. a `held` challenge from each of two different session names:

   ```sh
   graphhelm journey challenge checkout --by <session> --attacked "<what you attacked>" --outcome held --json
   ```

   `--outcome broken` refuses the flow until its content changes, however many other sessions said
   `held`. `--by` is a session id (letters, digits, `-`, `_`, `.`; case is ignored when counting);
   `--attacked` is 1 to 4096 bytes and may not hold a secret.
2. a sabotage run that turned this flow red:

   ```sh
   graphhelm keel test sabotage --repo . --journey checkout --patch <break.patch> --json
   ```

   Only a `caught` verdict records, and only the tool writes the record.

| Finding | Meaning |
|---|---|
| `flow.challenge_missing` | fewer than two different sessions recorded `held` on this content |
| `flow.challenge_broken` | a session recorded `broken` on this content |
| `flow.sabotage_missing` | no `caught` sabotage run is recorded for this content |

Each message ends in what to do next. Any change to what the digest covers starts the
three records over. A flow the owner already approved at its current content is not asked again,
and replay is unchanged. The gate reads records: no model or network runs in it. It starts one
process, only for a flow that needs the app and has no `caught` sabotage record:
`git cat-file blob HEAD:./.graphhelm/journey-fixture.json`, to word that refusal. This happens in
`approve`, in the `challenge` reply and when a list works out whether a flow can be approved. The
process is hidden, runs no project code, is told not to fetch (`GIT_NO_LAZY_FETCH`) and is stopped
after 5 seconds; a failed or stopped read counts as no isolated launcher.

**Sabotage needs an isolated launcher.** A sabotage never breaks an app that is already
running. A flow that needs the app (every screen flow, and a backend flow with an `http` act)
can be sabotaged, and so approved, only when the project declares an isolated launcher in
`.graphhelm/journey-fixture.json` and commits it:

```json
{"schema":"graphhelm-journey-fixture/1","script":"launch.sh","isolated":true}
```

A sabotage runs the committed `HEAD`, so `approve` reads this file from there too: an uncommitted
edit changes neither what it asks for nor the reason it gives. Watch and preview read the working
copy.

The script is called as `up <dir> <runtime port> <app port>` and `down <dir>` and starts its
own app on those ports ([the launcher](../jpd/README.md)). Without it the preview can still
pass against the running app, but approve answers `flow.sabotage_missing` at
`/launcher/isolated`, and `keel test sabotage` answers `baseline_not_green` with
`baselineCause: launcher_not_isolated`. The two ways out are the launcher, or the owner
approving with `--override-reason`. A `cli`-only flow needs no app and no launcher.

The owner, and only the owner, can approve without these records:
`journey approve <id> --token-file <token> --override-reason "<why>"`. The reason and the waived
findings are recorded (`journey_flow_gate_waived`) and returned in the reply. It never waives the
preview. A grant, the Studio's Approve button, the Runtime route and MCP cannot override.

**This is not an identity proof.** A challenger's name is self-declared and any process that can
write `.graphhelm/events` can write any of these records. It keeps honest agents honest. The
sabotage record binds the flow's content, not the product's commit, so a later product change
does not void it. `journey sign-legacy` signs an approval a flow already carries and asks for
none of these.

**The owner's record (#534).** Approving needs the owner's token: `--token-file` with the
project's `.graphhelm/events.token` (made by `graphhelm init`). Without it, or with another
store's token, `journey approve` refuses and writes nothing. The Studio's Approve button uses the
owner credential the same way. Before the YAML is written, approve appends an owner-only record
(signal kind `journey_flow_approved`, id `journey-approved-<first 32 hex of sha256(flow id, digest)>`) to the reserved
execution `graphhelm-owner` in the project's `.graphhelm/events`. The Runtime refuses that kind
from anyone but the owner, including the agent session token. `journey validate`, replay and
`keel plan` trust a YAML approval only when that record exists for the exact digest:

| Finding | Meaning |
|---|---|
| `flow.approval_unsigned` | the YAML says approved, but no owner record approves this digest (written by hand, copied from elsewhere, or approved before #534); the flow counts as a draft |
| `flow.approval_unverifiable` (warning) | the project has no owner store to check (a fresh clone, CI), so the approval stands and the run says it could not check it |

The owner's store is local (`.graphhelm/` is not committed), so only the owner's machine can tell
a forged approval from a real one. A clone or CI reports the warning instead of refusing.
`journey watch` plays drafts anyway, so neither stops a watch.

**Approvals made before #534.** They carry no owner record, so on the owner's machine they read
as `flow.approval_unsigned`. Any lane can also write an `approved` block into a YAML, and the two
look the same, so they are signed one at a time, after reading who introduced each:

```sh
graphhelm journey sign-legacy --token-file .graphhelm/events.token              # lists; writes nothing
graphhelm journey sign-legacy --token-file .graphhelm/events.token --id checkout
```

The list gives each unsigned approval's `introducedBy` (commit, author, date and subject of the
commit that added its digest). There is no bulk form. Not signable, and listed under
`notSignable`: an approval that no commit introduced (`flow.approval_uncommitted`, only in the
working tree) and a flow edited after its approval (`flow.approval_stale`); both need a fresh
`journey approve`. The YAML is not changed: the record names the digest and revision already there.

**What this does and does not stop.** It stops an agent that holds only the agent session token
and can write the YAML: it cannot produce the owner's record. On one machine, as one OS user, a
process that can read `.graphhelm/events.token` or write `.graphhelm/events` directly can still
record as the owner. Real separation needs the agent to run as another OS user, or the owner key
held where the agent cannot read it.

**Approval belongs to the owner** (a person, in the Studio or with `journey approve`), never to an
agent approving its own flow. An agent never approves a flow, except the journey QA agent
following the keel plugin's `keel-journey-qa` skill on the owner's explicit delegation: it approves
a flow it did not write, with `journey approve` and the owner's token, only when all seven of that
skill's points pass, and rejects it otherwise. An author who leaves a flow as a draft does not judge it
themself and does not ask the owner to approve it unchecked: `journey-prove` has them hand each draft flow to two
blind QA subagents, one after the other, each under its own challenge name. Each records its `journey challenge`,
and the sabotage run of the skill's point 6 records the red run. The first ends in `QA-PASS`, because approval
still needs the second session. The second ends in `APPROVE` with the owner's delegation or a scoped grant
(`journey approve-grant`); with neither it ends in `QA-PASS` (every point passed, nothing approved) and the owner
approves in the Studio or with `journey approve`. To change an approved flow: set `status: draft` and `approved: null`
(keep `drift`), edit, `journey validate`, `journey compile --include-draft`, then ask the owner to
re-approve. While `status: approved`, an edited flow reports `flow.approval_stale`, and
`compile --include-draft` does not regenerate it.

**Marking a draft's act safe to watch (#518).** `journey watch` does not perform an act of a
draft that looks destructive (#515). When such an act is safe on the app being watched, the owner
marks its edge:

```sh
graphhelm journey mark-safe checkout pay.submit --json
```
```json
{"ok":true,"command":"journey.mark_safe","data":{"acts":[{"kind":"enter_text",…},{"kind":"submit","name":"Pay now","role":"button"}],"edge":"pay.submit","id":"checkout","safe":{"digest":"sha256:…"},"written":1},"diagnostics":[]}
```

It writes `safe: {digest: <digest>}` on that edge of a canonical draft and lists every act the
mark covers. The digest binds where the acts are played and what they are: the flow's `base`,
the screen the edge leaves and its URL, the screen it reaches, and the acts. Editing, adding or
removing an act, moving the edge, changing that screen's URL or the flow's `base` voids the mark (`flow.safe_stale`, a warning) and
the guard applies again. Only a draft carries marks: `approve`
drops them, and a mark on an approved flow is `flow.safe_not_draft`. Like approval, the mark is
the owner's: the Runtime route (`POST /v1/journey-flows/{id}/edges/{edge}/safe`) takes the owner
credential only, and the agent's own flow writer refuses a flow that carries one
(`flow.safe_owner_only`). The digest proves the acts are unchanged since the mark; it does not by
itself prove who wrote it, so an agent never writes `safe` by hand.

A mark also frees a mutating `http` act (any method but GET, HEAD or OPTIONS) in a draft's
`journey preview`, which otherwise refuses it (`guard_refused`). It plays only when the preview
launched the app itself and the owner's store holds the mark at the edge's current digest; a
digest written without the owner's record, a stale digest, an app the preview did not launch, a
`cli` act and an approved flow behave as before.

Compatibility: `safe` is optional (flow schema document version 1.1.0). A flow without it is
byte-identical to before, and no existing approval digest changes.

## 4. Replay (deterministic, no model)

```sh
graphhelm setup --project . --home <home> --install-observer playwright   # once: @playwright/test, Chromium, .graphhelm/observers/journey_driver.mjs
graphhelm journey replay checkout --json \
  [--events .graphhelm/events --execution <run> --keyring .graphhelm/keyring --key-id studio] \
  [--allow-origin https://cdn.example.com]
```

Replay walks every path of an **approved** flow in a real browser, without a model call, checks
each screen's `expect`, and with the four recording flags (all or none, else
`replay.recording_incomplete`) records the same captures and walked transitions as section 5.
Secrets come from `GRAPHHELM_SECRET_<name>` environment variables. Navigation away from `base`
is refused; `--allow-origin` only permits extra subresource origins.

A flow that declares several `viewports` plays each one in its own browser, mobile first and web
last, against the one app you started. `--viewport <name>` plays only that declared viewport
(`replay.viewport_undeclared` if the flow does not declare it); it exists so a caller can start a
fresh app per viewport for a flow that changes state (`tools/studio-journey-fixture/replay-all.sh`
does). On a flow that declares several viewports such a replay never records, never publishes the
cache and never heals: the recording flags are ignored, `--heal` with it is refused
(`replay.viewport_limit_heal`), and the reply says `recording: "withheld_viewport_limited"` and
`viewportLimitedTo`. A flow that declares one viewport replays, and records, as without the flag.

Without the observer installed (real output):

```json
{"ok":false,"command":"journey.replay","data":{"cachePublished":false,"flowId":"checkout","modelCalls":0,"partialEffects":"retained","paths":[],"recording":"not_requested"},
 "diagnostics":[{"code":"replay.observer_missing","severity":"error","message":"OBSERVER_MISSING: run setup --install-observer playwright in this project, then retry with a runnable Node/Playwright/Chromium observer","path":"/observer","source":"graphhelm"}]}
```
exit `3`. Other stable codes: `replay.timeout`, `replay.cleanup_uncertain`,
`replay.worker_invalid`, `replay.cache_write_refused`, `driver.host_refused`,
`driver.capture_refused`, `driver.secret_missing`. A draft or stale-approved flow is refused
before any browser action. This guide's run had no Playwright install, so a successful replay is
**not** shown here: `OBSERVER_MISSING`.

## 5. Record proof by hand: capture and walked

A run must exist first (any execution id works; this one is offline with a fixture):

```sh
echo '{"nodeOutcomes":{"implementation":"failure"}}' > .graphhelm/fixtures.json
graphhelm execution start --file <graphhelm-clone>/examples/graphs/manual-override-deploy.yaml \
  --events .graphhelm/events --fixtures .graphhelm/fixtures.json --mode supervised --execution demo
```

Then, with `R="--events .graphhelm/events --execution demo --keyring .graphhelm/keyring --key-id studio --contract checkout"`:

```sh
graphhelm journey capture $R --step cart --image cart.png --json
```
```json
{"ok":true,"command":"journey.capture","data":{"attachments":[{"bytes":75,"evidenceId":"signal-journey-211d935c-…-image-1","mediaType":"image/png"}],"decision":"rejected","executionId":"demo","kind":"jpd.screen_captured","mayProposeMutation":false,"outcome":"recorded","rejectionReason":"signal_not_actionable","signalId":"journey-211d935c-…"},"diagnostics":[]}
```

`"outcome":"recorded"` is what matters. `decision: rejected / signal_not_actionable` only means
the signal proposes no graph mutation; it is stored. The image is PNG, JPEG or WebP; a non-PNG
needs `--viewport WIDTHxHEIGHT`. The capture is stamped with `HEAD` and whether the tree is dirty.

```sh
graphhelm journey capture $R --step pay --image pay.png --pr 7 --phase after --json
graphhelm journey walked  $R --from cart --to pay --json
```
```json
{"ok":true,"command":"journey.walked","data":{…,"kind":"jpd.transition_walked","outcome":"recorded","signalId":"journey-af72a3bb-…"},"diagnostics":[]}
```

`walked` cites the newest capture of each of two **consecutive** steps; pin specific ones with
`--from-capture <id> --to-capture <id>` (both or neither).

## 6. Read the map: freshness

```sh
graphhelm journeys --events .graphhelm/events --keyring .graphhelm/keyring --key-id studio --json
```
```json
{"ok":true,"command":"journeys.read","data":{"head":"26ac5f4c…","ignoredRecords":0,"journeys":[{
 "arrows":[{"fromStepId":"cart","state":"walked","toStepId":"pay",…}],
 "contractId":"checkout","steps":[
  {"capture":{"changedFiles":[],"dirty":false,"executionId":"demo","freshness":"fresh",…},"stepId":"cart",…},
  {"capture":{"changedFiles":[],"freshness":"fresh","phase":"after","pr":7,…},"stepId":"pay",…}],…}],
 "refusedContracts":[],"scope":"project"},"diagnostics":[]}
```

The map folds captures from **every run** of the project (`--execution` only asserts a run
exists). Now commit a change to `app/checkout/page.tsx` and read again:

```json
{… "head":"e48aae97…", "arrows":[{"fromStepId":"cart","state":"stale","toStepId":"pay",…}],
 "steps":[{"capture":{"freshness":"fresh",…},"stepId":"cart"},
          {"capture":{"changedFiles":["app/checkout/page.tsx"],"freshness":"stale",…},"stepId":"pay"}]}
```

| `freshness` | Meaning |
|---|---|
| `fresh` | no file in the screen's `scopePaths` changed between the capture's revision and `HEAD` |
| `stale` | some did; `changedFiles` names them |
| `unknown` | the capture was taken on a dirty tree, a scope path is missing, or history cannot answer |

Arrow `state`: `walked`, `never_walked`, or `stale` (an endpoint capture went stale).

## 7. Studio Proof view

`graphhelm studio start` (from the project directory) starts the Runtime and the Studio, and
`graphhelm studio open` opens it logged in (`--journey <id>` opens Proof on that journey). The
**Proof** view lists the project's journeys; for one journey it runs it, shows a card per step
with its result, checks and captured frame, compares the selected step's frame with the newest
earlier run that kept a frame for that screen (Frame, Side by side, Overlay, Changes), and lets
the owner Approve or Reject a draft. PR before/after (section 9) is shown in the Graph view's
review screen. Not exercised in this guide's run (it needs Node and the Studio app).

## 8. Keel cards that name journeys (advisory)

A Keel card can name journeys (`"journeys": [...]` in JSON, a `Journeys:` line in a markdown
card). `keel check` then warns when the diff touches a screen whose newest capture is not fresh:

```sh
cat card.json
# {"promise":"the pay screen keeps its password field","scopePaths":["app/checkout/page.tsx"],
#  "proof":"graphhelm journey replay checkout","journeys":["checkout"]}
graphhelm keel check --diff HEAD~1..HEAD --card card.json --body pr-body.md \
  --events .graphhelm/events --execution demo --keyring .graphhelm/keyring --key-id studio --json
```
```json
"diagnostics":[{"code":"keel.journey.no_fresh_capture","severity":"warning",
 "message":"keel.journey.no_fresh_capture: checkout/pay: code changed after the capture at 26ac5f4c: app/checkout/page.tsx",
 "path":"app/checkout/page.tsx","source":"keel"}]
```
exit `0`: journey findings are warnings, never blocks. Without the four record flags every
touched screen is reported as having no capture read. A named journey with no readable contract is
`keel.journey.contract_unreadable`. Rules: [`docs/keel/KEEL_CHECK.md`](../keel/KEEL_CHECK.md).

## 9. PR before/after

Capture the same step with `--pr <N> --phase before` on the base and `--phase after` on the
branch; the read model pairs, per `(contractId, stepId, pr)`, the newest `before` with the newest
`after`, and a step with only one phase has no pair. In the Studio, a Graph card in review opens
the review screen, which compares the journey's frame from the run on `main` (Before) with the PR
head's frame (Now).

## 10. Explore, drift and heal (phase 3)

These commands use a **model**. Ordinary `journey replay` (section 4) never does. Each one works
on a draft or reports a refusal; none of them approves anything. Only `journey approve` (the owner, or
the `keel-journey-qa` agent on the owner's delegation when all seven of its points pass) turns a
draft into a trusted flow.

### Explore: draft a new flow from the running app

```sh
graphhelm journey explore --id checkout --base http://localhost:3000/cart   --goal "Reach the order screen" --project .   --manifest <routes.json> --route <route-id>   [--secret shopper_password] [--allow-act "Pay"] [--allow-origin https://cdn.example.com]   [--max-steps 40] [--events ... --execution ... --keyring ... --key-id ...]
```

- **Model source:** exactly one of `--fixture <recorded replies>` or `--manifest` + `--route`
  (plus `--broker` / `--gateway-keyring` / `--gateway-key-id` when the route leases a key).
  Anything else is refused with `GHCLI009_GATEWAY_INVALID` before any browser starts.
- **What the model sees:** the goal, the screens visited so far, the last three acts and the
  current page's accessibility snapshot. The driver already shows a typed secret field as
  `«secret:<name>»`; before dispatch every remaining occurrence of a declared secret value or of
  the gateway/events keys is replaced by `«private»`. A prompt over 16 KiB, or one that would still
  contain such a value, is refused (`driver.redaction_failed`).
- **What it may answer:** one closed JSON object: `act` (kind, role, name, and `text` or a
  *declared* `secret` name), `newScreen` (id, title), `done: true`, or `giveUp`. Anything else is
  `explore.proposal_invalid`. A second invalid reply in a row ends the run. Every proposal counts as
  one of `--max-steps` turns.
- **Risky actions:** an act whose name contains `delete`, `remove`, `pay`, `purchase`, `transfer`
  or `send` is refused (`explore.action_denied`) unless an `--allow-act` pattern matches the
  **whole** name. Patterns are anchored, so `Pay` permits "Pay" and not "Pay and delete all".
- **Secrets:** `--secret <name>` reads the value from `GRAPHHELM_SECRET_<name>`. The draft stores
  only the name.
- **Output:**
  - The flow is written to `.graphhelm/journeys/<id>.journey.yaml` with `status: draft`,
    `approved: null`, `drift: []` and every screen's `scope: unknown`. The replay cache is written
    to `.graphhelm/journey-cache/<id>.json`.
  - An existing id is refused before any effect (`explore.id_conflict`), and a second writer gets
    `explore.writer_busy`. A flow, cache or contract file that appears at the id while the run is
    exploring stops publication (`explore.source_changed`); nothing is overwritten.
  - `data.outcome` is `draft_completed`, or `partial_draft` when the run stopped early and only a
    valid prefix was published. `data.goalCertification` is always `unresolved`: `done` means the
    model stopped, not that the goal is proven.
  - With the four recording flags, each visited screen is captured and each pair recorded as
    walked. The captures carry `scope: unknown`, so they are never "fresh".

### Drift: what ordinary replay records when the app changed

When `journey replay` on an approved flow meets a change at an edge, it stops that path and
writes the fact into the flow. No model is called.

| Code | Seen when |
|---|---|
| `drift.locator_missing` | the act's control is gone (e.g. a renamed button) |
| `drift.locator_ambiguous` | the act's control matches more than one element |
| `drift.wrong_screen` | after the edge, the URL is not the destination's pattern |
| `drift.screen_changed` | the URL matches, but the controls differ from the cached screen (similarity under 0.8) |
| `drift.expect_failed` | the destination's `expect` is not all visible |

The entry is `{edge, act, code, seen, at}` (`at` = the project's HEAD). The flow becomes
`status: draft`, `approved: null` under the journey-flow writer lock, after re-reading the source:
a concurrent edit is refused (`replay.source_changed`), never merged. The command exits `1` with
the drift code. Replay refuses the flow from then on until the owner approves again;
`journey approve` alone clears `drift`.

### Heal: repair one broken edge with the model

```sh
graphhelm journey replay checkout --heal --manifest <routes.json> --route <route-id> [--allow-act ...]
```

- Runs on an **approved** flow. The browser stays at the broken edge, and the acts already done
  there are kept and not repeated.
- The model sees only that edge (from, to, the destination's URL and expectations, its old acts,
  the drift code, the kept prefix) and the current redacted page. It never sees other edges,
  screens or secret values. The same proposal and `--allow-act` rules as explore apply.
- At most **eight** acts per edge, prefix included. `giveUp`, `newScreen`, or `done` before the
  destination is reached ends the heal.
- **A repair counts only when the edge's original destination URL pattern and every original
  expectation are observed.** An act that lands anywhere else is not a repair. The model cannot
  rename or weaken the destination.
- **On success:** only that edge's acts are replaced. The drift is kept with `healed: true`, and the
  flow is a draft (`approved: null`). The path then continues deterministically. The cache is not
  republished for the draft.
- **On failure:** the old acts stay, the unhealed drift is written as above, `data.healFailure`
  names why (`heal.gave_up`, `heal.destination_unobserved`, `heal.edge_budget`, or a proposal or
  permission code), and the exit code is `1`.
- A healed draft is not trusted by replaying it. The owner reviews it, then runs `journey approve`.

### Bounds

- Explore and replay each run in a contained worker under **one 180 s budget**. On expiry the
  worker's whole process tree (browser, driver, model subprocess) is terminated; a cleanup not
  observed to finish is reported as `replay.cleanup_uncertain`, never as success.
- Each model call is also bounded by its route's `timeoutSeconds` (default 300 s), with the
  subprocess tree killed on expiry. Replies are capped at 16 MiB.
- Not observed on a Linux host: that a worker timeout also kills a native model subprocess there.

### Observer versions these were proved with

Driver protocol `graphhelm-journey-driver/1` (`.graphhelm/observers/journey_driver.mjs` must be
byte-identical to the binary's copy, else `replay.observer_missing`), Node 22.22, `@playwright/test`
1.63.0 with its Chromium, on Windows 11. The browser tests are opt-in:
`GRAPHHELM_JOURNEY_TOOLCHAIN_PROJECT=<dir with node_modules/@playwright/test> cargo test -p graphhelm-cli --test cli -- --ignored journey_replay_browser:: journey_explore_browser:: journey_live_browser::`.

### Still open

- Calibrating the 0.8 screen-identity threshold on two real apps (false merges and splits).
- Rebinding the cache after an approved heal; a browser case for an edge broken mid-way through
  several acts.
- None of this is a generic JPD certification: a screenshot or a model's `done` is evidence of
  what was observed, not proof of a business goal.

Design: [`docs/specs/2026-10-06-journey-explore-design.md`](../specs/2026-10-06-journey-explore-design.md).
Plan: `docs/superpowers/plans/2026-10-07-journey-explore-phase-3.md` (removed in #1248; `git show 02df519c:docs/superpowers/plans/2026-10-07-journey-explore-phase-3.md`).

## See also

- Mapping an existing app from zero: skill `journey-map`
  (`extensions/builtin/graphhelm-jpd/skills/journey-map/SKILL.md`).
- One new behavior: skill `journey-contract`.
- Signal records: [`docs/keel/RECORDS.md`](../keel/RECORDS.md).
- Why observers: [`docs/harness/JOURNEY_PROVEN_DEVELOPMENT.md`](../harness/JOURNEY_PROVEN_DEVELOPMENT.md).
