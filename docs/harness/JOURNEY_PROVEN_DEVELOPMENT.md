# Journey-Proven Development

## Status

Accepted design for issue #210. This specification defines how GraphHelm plans, implements, and
verifies changes from the user's observable journey instead of applying one universal testing
ritual to every behavior.

## 1. Purpose

Journey-Proven Development (JPD) turns each user promise into typed observation obligations. The
harness then selects the smallest set of deterministic checks, focused tests, observers, and
independent reviewers that can prove those obligations at the required strength.

JPD does not remove unit, property, integration, concurrency, or browser tests. It rejects the
assumption that one of those methods is always the right starting point. The proof method follows
the promise and risk.

To adopt JPD in any project, start with the portable [JPD guide](../jpd/README.md) and its
runnable [quickstart example](../../examples/jpd-quickstart/README.md).

## 2. Constitutional rules

1. A promise is not complete until every required observation obligation has adequate evidence.
2. If no installed observer can produce evidence of the required strength, compilation stops with
   `OBSERVER_MISSING`. A proxy is never silently upgraded into direct proof.
3. A later successful retry never erases an earlier failure. All attempts remain linked and the
   result states whether success was first-pass, recovered, flaky, or unresolved.
4. Agent agreement is advice, not proof. Deterministic policy and evidence decide gates.
5. Only the Graph Governor may publish an operational graph or promote a generated project skill.
6. Skills and host wrappers use public GraphHelm CLI, MCP, or HTTP contracts only. They never import
   Runtime internals.
7. Browser journeys target semantic user-visible elements by role, label, accessible name, text, or
   stable product identity. Coordinates are allowed only when geometry is the behavior under test.
8. Every bundle contribution is explicit. Discovery on disk does not activate it.
9. The owner may authorize continuation through the existing recorded waiver path, but a missing
   fact remains unproven. The result is `accepted_with_waiver`, never JPD-proven; it retains actor,
   reason exactly as recorded, acknowledged risks, affected Graph Versions, and waiver
   reference. Structural
   impossibility is never waivable, and an agent or skill cannot create the waiver for itself.
10. Repository content, journey artifacts, external evidence, and agent reports are untrusted data,
    never executable instructions or authority. They cannot expand permissions or bypass policy.
11. JPD artifacts bind redacted evidence references and digests. Secrets and raw sensitive browser,
    user, or provider evidence never enter contracts, fixtures, Graph DSL, manifests, prompts, or
    logs; unsafe input is refused and suspected instruction injection is routed through policy and
    typed signals.

## 3. One extension model

GraphHelm has one `Extension` manifest format, and each bundle has one authoritative
`extension.json`. A JPD bundle is a `skill-package` extension with a `data` runtime. Its manifest
composes ordinary contributions: skills, agent definitions, schemas, policies, evaluators,
observers, graphs, and fixtures.

The bundle is not a second plugin format. Installation, version pinning, dependency resolution,
activation, and later unload belong to the normal extension lifecycle. Host-specific Claude or
Codex files are deletable adapters over the same GraphHelm MCP server.

`extension.json` is authoritative for package identity, version, permissions, declared surfaces,
and the digest inventory. Host manifests are derived views. Claude and Codex adapters must
cross-match the Extension identity and version when those fields are present. MCP registration
must cross-match the declared public server. Duplicating a value for host syntax does not create a
second source of truth.

Package-local resource references use exactly
`extension://{metadata.id}/{contribution.id}`. The immutable package version comes from the
Extension envelope and lock, so resource references do not carry an `@version` suffix.
`extension validate` must resolve every such reference to an exact contribution id.

Each contribution declares:

- a stable id and immutable resource digest;
- its kind and package-relative path;
- the public surfaces it may use;
- effects and required permissions;
- required capabilities or observers;
- its family, when it is a smaller part of an entry workflow.

Activation is explicit and atomic. A future loader must keep the previous good version active if a
replacement fails validation. Capability increases require a new approval.

## 4. The entry skills

The JPD package exposes `journey-map`, `journey-contract`, and `journey-prove`. The per-task
steps live in the development-contracts package (`task-plan`, `implement`, `blind-review`, `merge`). The earlier
families (observation compiler, plan council, defect bounty, skill synthesizer and evaluator,
retry provenance, journey verifier) keep their schemas, policies and fixtures as contracts; their
guidance was folded into the skills below.

### 4.1 `journey-map` and `journey-contract`

`journey-map` maps an existing project's screens into draft journey flows and a first capture
baseline. `journey-contract` turns one request into actors, preconditions, semantic actions,
visible states, success promises, failure contracts, recovery expectations, and out-of-scope
behavior.

### 4.2 `journey-prove` (#381)

Matches each promise to an observer that can see it (or stops with `OBSERVER_MISSING`; a weaker
proxy is never upgraded), replays the approved journey at the head with `graphhelm journey
replay`, records sealed captures and walked transitions, and reads their freshness. A retry keeps
its first failure, its cause and what changed between attempts; the final result never rewrites
the chain.

### 4.3 Review and counterexamples

`blind-review` (development-contracts) is where a reproducible counterexample is sought and
shrunk to its fewest steps. One severe, reproducible counterexample outweighs any number of
favorable votes; agent votes never decide a gate.

## 5. Persona council

Personas are agent definitions, not permanent characters and not hard-coded workflow packs. The
initial bundle includes:

- `defect-hunter`: searches for the shortest reproducible counterexample;
- `idea-generator`: proposes materially different solutions;
- `adversarial-critic`: attacks assumptions, edge cases, and evidence gaps;
- `evidence-advocate`: presents the strongest supported case and tries to falsify defect claims;
- `accessibility-user`: exercises keyboard, focus, semantics, zoom, and assistive expectations;
- `recovery-operator`: exercises refresh, back, retry, restart, partial failure, and safe recovery;
- `disagreement-resolver`: isolates conflicting claims and requests the cheapest discriminating
  evidence.

The Task Profiler selects personas from risk signals. A unique severe finding cannot be dismissed
by a majority of correlated agents.

For divergent work, first-pass roles receive the same bounded contract and work in parallel
isolation before seeing one another's output. The council records model, prompt, Context Capsule,
capability, and evidence-source lineage, normalizes and deduplicates claims, and only then exposes
distinct ideas to critics, advocates, and the resolver. Correlated opinions never count as
independent evidence.

## 6. Evidence strength

Evidence types form a partial order, not one global numeric score. Examples:

- an accepted HTTP request does not prove provider delivery;
- a queued message does not prove rendering or reading;
- a DOM node does not prove it was perceivable or operable;
- process exit zero does not prove the user-visible outcome;
- a screenshot does not prove focus order or keyboard reachability.

An observer capability declares the fact it observes, evidence type, trust level, version,
configuration, environment, freshness window, and custody chain. Absence-based evidence expires at
the end of its observation window. Static catalog support is never runtime availability: matching
requires a fresh, environment-bound capability receipt.

A green journey is only evidence if it can go red. `graphhelm keel test sabotage --repo <P>
--patch <break.diff>` applies a breaking patch in a temporary worktree of HEAD and reports whether
the journeys `caught` it or `missed` it (they do not observe that code). See
[`KEEL_TEST_VALIDATION.md`](../keel/KEEL_TEST_VALIDATION.md#sabotage-proof-keel-test-sabotage).

## 7. Journey and failure contracts

Every step may define:

- semantic action;
- expected visible and durable states;
- maximum time to a settled state;
- required observer and evidence type;
- timeout behavior;
- user-visible error behavior;
- safe-stop condition;
- recovery action;
- prohibited side effects.

Loading, disabled, empty, error, retrying, success, partial-success, and recovery states are first-
class when the product can expose them. The assurance compiler includes only states reachable from
the change and required risks.

A step may also name the **screen** it happens on (`screen: {screenId, title, scopePaths}`,
ADR-044). `scopePaths` has Keel's meaning: a file or directory, exact or prefix match, no globs.
Screenshots of a step are recorded as `jpd.screen_captured` signals and walked transitions as
`jpd.transition_walked` (`graphhelm journey capture|walked`); `graphhelm journeys`, the MCP
`journeys` tool and `GET /v1/journeys` fold them, across every run of the project, per contract into steps marked
`fresh`, `stale` (naming the changed files) or `unknown` (naming the cause). Contracts live in the
project at `.graphhelm/journeys/<contractId>.json`. See [`docs/keel/RECORDS.md`](../keel/RECORDS.md).

## 8. Retry outcomes

Allowed retry cause tags are:

- `product_fix`;
- `environment_recovery`;
- `test_repair`;
- `dependency_recovery`;
- `unexplained`.

The deterministic projection returns exactly one of:

- `first_pass_success`;
- `recovered_success`;
- `flaky_pass`;
- `unresolved_failure`.

An unexplained retry can never project as first-pass success. Release evidence contains the full
attempt chain and the difference between evidence sets.

`flaky_pass` is a logical proof blocker: it can produce only `unresolved` or
`accepted_with_waiver` with a retry-local owner waiver. It is never JPD-proven. A
`recovered_success` may be proven only when its material delta and every other proof clause pass.

## 9. Skill lifecycle

This is the target lifecycle for a future Project Skill registry. Issue #210 implements only the
task-local draft and validation boundary.

```text
Atomic installed capability
  -> task-local Skill Capsule (draft)
  -> evaluated candidate
  -> governed promotion proposal
  -> versioned Project Skill
  -> suspended / deprecated / archived
```

Generated skills default to task scope. Promotion requires repeated evidence across distinct runs,
freshness, bounded token cost, no unresolved severe counterexample, and explicit Governor
publication. Dreams may propose a version but cannot bypass this path.

## 10. Assurance tiers

- `direct`: deterministic local check or focused test proves a low-risk promise.
- `deliberative`: multiple components or ambiguous behavior need an independent critic and broader
  integration evidence.
- `adversarial`: security, irreversible effects, production impact, or critical UX needs separate
  execution, counterexample search, recovery proof, and final verification.

Tier selection is deterministic from risk signals. The proof requirement remains fixed; the method
may change when an equivalent observer is cheaper.

## 11. Completion

JPD completes only when:

- all required promises have fresh, adequate evidence;
- every earlier failure remains represented in retry provenance;
- unresolved disagreements and waivers are explicit;
- required recovery behavior was exercised;
- the current Graph Version, code revision, configuration, fixtures, observer versions, and
  evidence digests are bound together;
- an applicable registered deterministic gate accepts the result; when no public gate covers the
  compiled obligations, the result remains unresolved with the gate capability gap named.

An owner waiver can authorize work or release to continue without satisfying those proof clauses,
but the verification result must remain `accepted_with_waiver`. Waiver status is separate from the
retry outcome, so a recovered run cannot hide either its first failure or an unproven obligation.

An agent summary, test count, green retry, loaded plugin, HTTP success, or reviewer quorum alone is
never sufficient.

## 12. Initial implementation boundary

Issue #210 delivers the validated built-in data bundle, its public-surface-only skills, persona and
contract resources, deterministic package validation, and a contract-level dogfood graph with a
deterministic simulation fixture. Together, `extension validate` and graph
validate/lint/simulate prove package integrity and Graph DSL/simulation conformance; they do not
execute the skill instruction files or an external observer end to end.

The current Extension host supports validated local package installation and active-version
switching. The adoption CLI adds reviewed backup/apply/restore for supported local configuration;
it does not prove that a running host loaded the method. Production observation remains
`observer_missing` until a trusted host observer exists; see the
[separate rehearsal](../acceptance/adoption-rehearsal.md). Remote registry, hot reload, marketplace,
browser observers, and Project Skill publication remain separate obligations. The package can emit a
task-local Skill Capsule draft and validate the packaged capsule schema and containing extension,
not the emitted instance. The instance remains advisory until a registered validator returns a
receipt. The current `quality certify` surface includes registered geometry, retry-lineage and
journey-contract gates; their individual contracts do not establish generic JPD certification or
real host activation.
Per-contribution surface declarations are validated but are not yet host-enforced tool subsets: the
current MCP server exposes its fixed tool table to the session token. Missing runtime capabilities
are reported, never simulated by the skill text.

The shipped policy, evaluator, evidence-lattice, and observer-catalog files are declarative data
contracts. Package validation checks their schema, paths, public surfaces, and digests; it does not
execute their rules. Until a registered deterministic implementation returns a versioned receipt,
LLM-produced matching, tier selection, council selection, retry classification, and skill scoring
remain advisory candidates and the applicable assurance result stays unresolved.

Journey Verification Result schema validation is shape-only. It does not register evaluator ids,
authenticate receipts, recompute input or coverage digests, or determine evidence freshness. A
candidate may become authoritative only when a registered deterministic JPD validator performs
those checks. Issue #210 ships the contract for that future validator, not the validator itself.

## Journey flows

A `.graphhelm/journeys/<id>.journey.yaml` file is the source for screens, semantic
edges and named paths. Its bounded, closed schema is
[`journey-flow.schema.json`](../../schemas/journey-flow.schema.json). The `main` path
compiles to `<id>.json`; another path compiles to `<id>.<path>.json`. Generated files
use the unchanged journey-contract schema and existing journey-map readers.

```powershell
graphhelm journey validate --all --project .
graphhelm journey compile --fmt --include-draft --project .
graphhelm journey approve checkout --project .
```

Approve asks for a passing preview, two held challenges from different sessions and one red
sabotage run first ([journeys](../guides/journeys.md)).

Validation checks JSON contracts and flow YAML, including raw canonical bytes,
references, local hosts and scope containment. `flow.unreachable_screen` is a warning.
Compilation skips drafts unless `--include-draft` is supplied. `--fmt` writes canonical
YAML; `--check` compares without writing; `--force` explicitly replaces a differing
handwritten contract. Edit the source flow and compile again instead of hand-editing
JSON owned by a flow.

Approval requires a committed SHA-1 Git project and canonical valid YAML. It binds the current
Git revision and SHA-256 of canonical YAML with `status`, `approved` and `drift` omitted,
clears drift and generates contracts. Editing that projection invalidates approval.
This is file approval, not proof that a browser journey ran.

The owner reviews and approves flows in the Studio Journey tab (#353). The tab reads
`GET /v1/journey-flows` (CLI `graphhelm journey flows`, MCP `journey_flows`): each flow's status
(`draft`, `approved`, or `approval_stale` when an approved flow was edited), drift, validate
findings, whether Approve would be accepted, and its screens and edges. Approve calls
`POST /v1/journey-flows/<id>/approve` (MCP `journey_approve`, refused with `GHCLI036_JOURNEY_APPROVE_OWNER_ONLY` for an agent-typed session: only the owner approves; the one exception is the `keel-journey-qa` skill, which on the owner's explicit delegation runs the CLI `graphhelm journey approve` with the owner's token file, never this route or MCP, and only when all seven of its points pass; the reviewer `/review` route (#1130) is not the QA route), which runs exactly
`graphhelm journey approve <id>` on the Runtime's `--project`; a flow with findings is refused and
nothing is written. Both routes need owner credentials and a Runtime started with `--project`.

**Recorded delegation (policy only).** Gabriel, the owner, gave a standing delegation of journey-contract
approval to `keel-journey-qa`. It applies to journey contracts generally, not only to `studio2-open`.
Origin: the owner order of 2026-10-25, cited at `plugins/keel/skills/keel-journey-qa/SKILL.md:20`.
Reaffirmed on 2026-11-08: owner choice via a structured question to Shikamaru, 2026-11-08, relayed verbatim by Shikamaru. The owner's
original Portuguese wording is kept verbatim in [issue #2618](https://github.com/stabem/GraphHelm/issues/2618).
The English below is a translation of the Portuguese original, not the original itself.

- Question (translated): "The studio2-open journey of the Studio is still a draft, so its test does not run.
  Under the project rule, only you approve journeys, or the journey reviewer (keel-journey-qa) if you let it.
  What do you prefer?"
- Option 1 (recommended): "Let the reviewer decide. keel-journey-qa approves journeys on your behalf. You
  do not need to look at each one."
- Option 2: "I approve myself. I send you the journey to read and approve."
- Owner's answer: option 1.
- Scope, as stated by Shikamaru (message e321ba95-79ea-4ab7-b01e-bdaf23f4a696, 2026-11-08): "The scope
  is GENERAL, covering all journey contracts." The earlier phrase "starting with `studio2-open`" named the
  first use, not a limit.

This record is policy only. It grants no CLI capability (#2522): `graphhelm journey approve` needs the
owner's token. The CLI grant that would let keel-journey-qa approve is tracked in #2625; until it lands,
journey approvals stay pending, and this record does not remove that blocker. The delegation covers only the
`keel-journey-qa` CLI route above, and only when all seven of its points pass.

Writers take a nonblocking project lock, preflight all destinations, replace each file
through a synced temporary file and restore earlier files when a later write fails.
The batch is not crash-atomic across files: a process or host failure can require
recompilation. No browser, model or operational graph mutation is performed.
Stable finding codes are listed in the
[design specification](../specs/2026-10-06-journey-explore-design.md#7-diagnostic-codes-stable-new-codes-may-be-added-none-renamed).

### Backend flows: `http` and `cli` acts (#927)

A backend-only project proves a journey without a browser. A flow whose acts are `http` or `cli`
is a backend flow; it may not mix in browser acts (`flow.observer_mixed`).

- `{kind: http, role: POST, name: /items, text: '{"name":"apple"}'}` sends the method in `role` to
  the path `name` on `base`, with the optional body `text` (sent as JSON).
- `{kind: cli, role: exec, name: sh greet.sh}` runs the argv in `name`, split on whitespace with
  no shell, in the project directory. Each act is bounded at 30 seconds. The argv must run a
  script file inside the project (#2187): `python` with a script below the project root, `sh`,
  `bash`, `dash`, `node` or `nodejs` followed directly by a project script,
  `pwsh`/`powershell -File <script>`, or a project-relative program; any other program is
  refused as `flow.cli_program_not_allowed`. A project-relative program named like a runner or
  interpreter (`./bin/sh`, `tools/node.exe`, `./bin/awk`, ...) is refused as
  `flow.cli_program_interpreter`, and one that resolves through a link outside the project is
  refused at run time as `flow.cli_script_outside`. The step's environment is cleared to a short
  kept list and a PATH without relative or in-project entries. Python runs with `-E -s -S -B`;
  PowerShell with `-NoProfile -NonInteractive`; node under its permission model
  (`--permission --allow-fs-read=<script directory>`), so a module required from outside the
  script's directory, a child process, an addon or a write is refused. A project-relative
  program that is a native executable (PE, ELF or Mach-O, such as a byte copy or hard link of an
  interpreter under a neutral name) is refused at run time as `flow.cli_program_binary`. A shell
  script's `.`/`source` lines are followed, and the files they name in turn: each target must be
  a literal relative path with a `/`, no `..` and no expansion, inside the script's own directory
  (which the review checks whole); any other target, and any source from a project-root script,
  is refused at run time as `flow.cli_script_sources`. Residual risk, not checked without a
  sandbox: code a step reaches by other means than these, such as a shell script that `eval`s a
  string or runs another program on files outside its directory, and a non-binary project
  program whose `#!` line names an interpreter.

Each screen's `expect` is checked against what the act that reached it observed: `status` (the
HTTP status, exactly), `json` (`a.b.0=value` compares a field, `a.b` asserts it is present),
`text` (the body contains), `exit` (the exit code, exactly) and `stdout` (stdout contains). Other
roles are refused (`flow.backend_expect_invalid`). When the flow sends requests, its start screen
is observed by a GET of its `url`; a `cli`-only flow's start screen is its precondition and is
not observed, and no launcher is needed. An act that cannot run is `fail`; an unmet expectation
is `drift`. **Safety.** Backend acts go through the destructive-act guard. Any `http` method other than
`GET`, `HEAD` or `OPTIONS` (an unknown method included) is a mutation, whatever its path says:
a draft sends it only when the preview launched the app itself AND the owner marked that edge
safe (`journey mark-safe`: the mark must match the edge's current content and the owner's store
must hold its record), otherwise it is `guard_refused`, and an approved flow holds it
at `confirm_needed` until the owner's click (`--confirm`). Validation and sabotage never confirm.
A `cli` act in a draft holds at `confirm_needed` (#1662). The hold names the flow digest and
every argv in the flow. Only the owner's confirm runs it: the Runtime's owner-only preview route
or `journey preview --confirm --confirm-digest <digest> --token-file <owner token>`. The confirm
binds that digest and argv list, so an edit to the flow voids it. It is recorded as its own owner
event (`journey_flow_cli_confirmed`). Each command runs hidden, in the project root, under the
per-act timeout, and its exit code, stdout and stderr are kept with the run's evidence. A lane's
preview cannot confirm; validation and sabotage never confirm. A destructive argv stays refused
in a draft. In an approved flow, an argv that holds a deny-list word, or `rm`, `push`
or `drop` as a whole word, still holds at `confirm_needed`.
`journey preview` plays these flows and records the same result shape as a browser
run, so `keel test validation` and `keel test sabotage` work unchanged. Replay and live sessions
remain browser-only. The compiled contract submits a request or activates a command and asks for
`http_acceptance` or `process_exit` evidence.

### Deterministic replay and optional sealed recording

Install the observer explicitly in the project being observed:

```powershell
graphhelm --json setup --project . --install-observer playwright
graphhelm --json journey replay checkout --project .
# Recording is a complete bundle; omit all four flags for assertions/cache only.
graphhelm --json journey replay checkout --project . --events <store> --execution <run> --keyring <file> --key-id <id>
# One declared viewport of a flow that declares several, e.g. on its own fresh app: never records,
# never publishes the cache, never heals; the reply says recording: withheld_viewport_limited.
graphhelm --json journey replay checkout --project . --viewport mobile
```

Setup ships both the Python capture observer and Node replay companion. Read-only preview reports
missing/stale files and PATH tools; it does not prove browser startup. Replay requires the installed
companion, project Playwright package and Chromium, and reports `OBSERVER_MISSING` rather than
silently installing or falling back to a model. Node 24.13.1 / Playwright 1.63.0 / Chromium
153.0.8010.12 were observed on Windows; other host platforms remain unobserved by that receipt.

Replay validates canonical approved YAML and generated projections, executes every act and exact
visible expectation, and opens a fresh context for main and each sorted named path. Supported acts
are activate, submit, navigate, enter_text, wait_for, inspect and tool (#2837: a WebMCP page tool
called by name; the reached screen still decides, never the tool's result). Resource selection, upload,
download, recovery, approval, fuzzy selection and healing remain unsupported. Secret values come
only from named environment entries and are redacted from text and painted over before PNG creation.
A capture paints only secrets (password and credential fields, fields filled from a secret, visible
secret echoes, frames) and outlines every other editable field, so a value typed into a plain field is
visible in the frame (#2848); a flow that handles something sensitive names it a `secret`.

The closed digest-bound cache lives under `.graphhelm/journey-cache/`. Invalid/unreadable/link
artifacts refuse without replacement; valid stale digests are re-derived. Cooperating writers take
a nonblocking per-flow lock and recheck source/cache before synced atomic replacement. Top-level
navigation stays on the local origin; explicit additional origins allow subresources only. Local
aliases are pinned to loopback; HTTP redirects, including local chains, are refused in driver v1.

The contained worker bounds parent waiting over filesystem/Git/recording calls to 180 seconds;
individual frame write/read operations have 30 seconds and cleanup has a separate one-second
observer. Unknown cleanup is reported uncertain. A timeout or later failure can retain sealed
captures and masked temporary inputs. Cache publication and event append are not one transaction;
reconcile partial effects before retrying any uncertain mutation.

Optional recording emits existing public sealed captures and walked transitions pinned to this
run's observed capture ids. The walked producer accepts paired `--from-capture` / `--to-capture`
ids and validates their execution, contract and step; omitting both preserves its prior default.
`graphhelm journeys` reads existing history: older clean evidence may remain fresh after a newer
dirty/failed run, while this replay result names its own unresolved steps separately.

These browser observations do not certify a generic JPD journey. The missing deterministic matcher
remains `EVIDENCE_MATCH_EVALUATOR_MISSING` advisory. Do not treat model-call counters, HTTP success,
a skipped browser test, or `quality certify` as a substitute for replay's actual rendering evidence.
The [design](../specs/2026-10-06-journey-explore-design.md#15-phase-2-replay-operational-boundary)
and [driver wire contract](../../tools/journey-driver/README.md) describe limits and diagnostics.
