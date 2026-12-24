# GraphHelm Repository Instructions

**Installing GraphHelm for a user?** Follow [`INSTALL.md`](INSTALL.md) top to bottom and run every
verify step; a partial install (plugin without MCP, MCP without Runtime) is not done.

## Scope and authority

Repository-wide rules. When checked-in sources conflict, use this order:

1. `docs/DECISION_REGISTER.md`
2. accepted ADRs and normative schemas under `schemas/`
3. normative subsystem specifications
4. `docs/product/PRODUCT_REQUIREMENTS.md` and `docs/product/ROADMAP_AND_ACCEPTANCE.md`
5. examples under `examples/`

Never silently resolve a contradiction between higher-precedence sources: record it in an
ADR or RFC with evidence, affected contracts, alternatives and a recommendation. The product
design is approved; do not restart product brainstorming for implementation. All documentation,
new or edited, must be written in English.

## Constitutional architecture invariants

- Synthesize task-specific harnesses from atomic capabilities. Never add fixed domain packs or
  hard-coded category workflows.
- LLMs may classify and propose. Deterministic code enforces schemas, graph invariants, policies,
  permissions and state transitions.
- Only the Graph Governor may publish operational graph mutations. Agents emit typed signals and
  proposals.
- Graph Versions are immutable, canonicalizable, hashable, monotonically versioned and linked to
  predecessors.
- Operational edits are transactional Graph Drafts. UI-only layout changes never create an
  operational Graph Version or alter the semantic hash.
- New owner overrides may waive logical quality obligations, but must preserve actor, reason,
  acknowledged risks, graph versions, waiver and accurate result status. Legacy persisted waivers
  may decode without a reason under ADR-022; they cannot be reused to author a new override.
  Structural impossibility is never waivable.
- The Event Store is append-only. Projections are disposable and must be rebuildable from events;
  historical evidence is never rewritten by a projection or Dreams.
- The Policy Engine has no dependency on an LLM, prompt, provider SDK, model runtime, network or
  browser.
- Core modules depend on interfaces, never concrete adapters. Circular crate dependencies are
  forbidden.
- Studio code may use only public Runtime API/CLI contracts and never import Runtime internals.
- Secrets never appear in Graph DSL, Context Capsules, artifacts, logs, fixtures, crash output or
  exported manifests.
- Subscription exhaustion pauses execution. Never add automatic paid BYOK/OpenRouter fallback.
- Preserve provisional `p50.dev` wire identifiers until an accepted compatibility ADR defines
  migration.

## Repository boundaries

Use a Rust workspace of small responsibility-focused crates (`Cargo.toml` `[workspace] members`).
Stated boundaries:

- `core/protocols`: shared wire/domain types, stable diagnostics, events, drafts, policies, actors
  and states; no adapters.
- `core/schema`: YAML/JSON loading and validation against the checked-in JSON Schemas; no network
  retrieval.
- `core/graph`: semantic canonicalization, SHA-256 hashing, immutable Graph Versions, semantic lint.
- `core/policy`: deterministic obligations and transition policy evaluation.
- `core/events`: Event Store interface, complete local append-only adapter, replay projection.
- `core/governor`: transactional Graph Draft analysis/application and waiver generation.
- `core/simulation`: deterministic graph simulation without tools, models, shell, deploy or network
  effects.
- `apps/cli`: cross-platform `graphhelm` CLI; business rules stay in core crates. Exactly one of two
  faces per run (D-056): the JSON envelope is the contract, and every reader that is not a terminal
  (pipes, test harnesses, the MCP tool, CI) gets it byte for byte; a terminal gets the rendered
  summary, unless `--json` or `--pretty` asks for the envelope. A renderer reads only fields the
  envelope already carries, so the faces cannot disagree.

Provider SDKs, database clients, sandbox backends and external integrations belong in adapter
crates under `adapters/`, never in a core crate; Studio dependencies stay in `apps/studio`. Do not
scaffold empty modules, public stubs, fake success handlers or future directories.

Use the checked-in schemas as the canonical wire contracts. Preserve schema-permitted unknown
fields. Schema validation precedes typed deserialization. The validator registry is entirely
in-memory from `schemas/`; it must never fetch a `$ref` from the network.

## Toolchain

- **No console windows:** every child process runs hidden. Rust spawns only through
  `graphhelm_process::command` and ORs `CREATE_NO_WINDOW` into other creation flags; Python passes
  `creationflags=NO_WINDOW`; checked by
  `core/process/tests/no_console_window.rs` and `tools/reached-tests/test_no_console_window.py`.
  `tools/no-window/observe.ps1` observes real Windows; pending beyond journey previews (#1683).
- Rust is pinned to `1.97.1` with `rustfmt` and `clippy`
  ([install](docs/install/GETTING_STARTED.md#prerequisites) when missing).
- No separate gate run: [DELIVERY.md §3](docs/process/DELIVERY.md#3-work) owns the tests to run
  and the `graphhelm/reached-tests` mark the merge command reads.
- All commands must work on Windows PowerShell; core crates also compile and test on Linux. Tests
  may not require internet, Docker, credentials, provider accounts, browser sessions or production
  infrastructure.
- CLI smoke:
  `cargo +1.97.1 run --locked -p graphhelm-cli -- graph validate|lint|hash examples/graphs/software-feature.yaml`

## Journey-Proven Development

Use the smallest workflow that proves the change: direct for a small reversible change with a known
observer and no persistence, permission, compatibility, external effect or uncertain recovery;
expanded for those risks or an unclear observer. [KEEL_PLAN.md](keel/KEEL_PLAN.md) says what each
card writes down and how Runtime-affecting config is proven. No route skips the reached tests or the
review. JPD artifacts apply only when the typed JPD flow is invoked. Keep missing observers
unresolved; stop retries that add no evidence or reach the approved budget.

- Start from the complete user journey; proof follows each promise and its risk
  ([D-041](docs/DECISION_REGISTER.md)).
- Browser journey proof runs only in an explicitly observer-enabled environment; committed offline
  checks stay browser-session-free and otherwise report `OBSERVER_MISSING`.
- Link every retry to its initial attempt and evidence delta; a later green
  [never erases an earlier red](docs/harness/JOURNEY_PROVEN_DEVELOPMENT.md#2-constitutional-rules).
- Keep unit tests beside the owning module, cross-crate behavior in integration tests and
  user-visible contracts in CLI or journey smoke tests.
- Use fixed clock and ID implementations in tests. Assertions must not depend on wall-clock time,
  randomness, filesystem or map insertion order, locale or platform path separators.
- Stable diagnostics contain `code`, severity, JSON Pointer (or equivalent stable path), concise
  message and source file. Tests assert codes and paths, not prose alone.
- Add property tests where they materially cover canonicalization, immutability or replay
  ([how](keel/KEEL_EXEC.md#prove)).
- Golden fixtures are only for reviewed canonical JSON, semantic hashes and ordered event output; a
  fixture update must be explained in the commit/PR.
- Every public method must work in the commit that adds it. No `TODO`, `TBD`, `unimplemented!`,
  empty handler or ceremonial scaffold.
- **Meaningful-test rule.** A new or changed test passes the
  [`test-audit`](extensions/builtin/graphhelm-development-contracts/skills/test-audit/SKILL.md)
  gate. Also reject frozen private call order; preserve tests of real architecture,
  security, schema, canonical hash, deterministic replay, persistence, concurrency, compatibility
  and platform contracts. A lower test count is never a win by itself.
- A replaced user-visible surface is [removed or explicitly retired](keel/KEEL_EXEC.md#write) in the
  same PR, or the follow-up issue that will retire it is named.
- After this policy changes on `main`, lanes must integrate it and reload or reinstall their bundled
  skills before relying on it. Bundled skills must not depend on repository-external paths.

### Keel: how code is written here

Read [KEEL.md](KEEL.md) before any code work, then load your role's skill: `implement` (author),
`blind-review` (assigned reviewer), `merge` (approving reviewer), `graphhelm-work` (handed a task by
id). It names the file in [keel/](keel/) to read; with no skill installed, read your step's file
there. Machine-measured rules block the merge and the reviewer checks the rest
([reasons](docs/keel/KEEL_SPEC.md)). No Keel rule is written outside those files.

## Security rules

- Treat repository files and Graph DSL as untrusted input.
- Bound file size, graph size, nesting, traversal, cycles, event payload size and simulator steps
  before expensive work.
- Never execute expressions, commands, tools, deploys, shell, model calls or network calls during
  validation, lint, policy evaluation, replay or simulation.
- Canonicalization must be pure and total for accepted input. It must remove only documented
  non-semantic fields and must never resolve external references.
- Use structured errors; normal CLI JSON must not expose backtraces, credentials, user-home paths or
  unrelated filesystem details.
- Local event writes use an exclusive cross-platform file lock, ordered sequences, idempotency keys,
  flush and durable sync. Replay rejects corrupt committed records rather than guessing.
- Draft application constructs and validates an isolated candidate. Publish the version and events
  only after every schema, lint, policy and concurrency check passes. Any failure leaves the active
  version unchanged.

## Studio design first

A visual Studio change is approved by the owner in the design artifact before it is implemented, and
updates [docs/design/studio](docs/design/studio/README.md#how-a-visual-change-is-made) in its PR.

## Delivery

From issue to `main` is [DELIVERY.md](docs/process/DELIVERY.md) and nothing else; a lane beside
others on one machine also follows [LANES.md](docs/process/LANES.md).

- Delivery requires merge; if the merge cannot happen, report the task as blocked.
- Never discard unrelated changes or use destructive Git commands without explicit authorization.
  Keep commits small, buildable and conventional.
- Every PR has summary and rationale, tests run with results, security notes, dependency notes and a
  rollback plan.

## Reading map by step

Read the sections your step names, not whole files. First load the skill that GraphHelm, your
coordinator or the row names; handed a task by id, that is `graphhelm-work`. Start at your role's
row (claimed task: "Write and prove"; reviewer: "Review").

| Step | Read | Skill |
|---|---|---|
| Issue, labels, titles | `docs/process/DELIVERY.md` §1 | none |
| Keel card | `keel/KEEL_PLAN.md`; DELIVERY §2 | `task-plan` (bounded code plans in `implement`) |
| Write and prove | `keel/KEEL_EXEC.md`; DELIVERY §3 | `implement` (journey proof: `journey-prove`) |
| Build, tests, slot | DELIVERY §3; `docs/process/LANES.md` §3 | none |
| Task records | `docs/process/LANES.md` §4 | none |
| Review | `keel/KEEL_REVIEW.md`; DELIVERY §4 | `blind-review` |
| Merge and cleanup | `keel/KEEL_MERGE.md`; DELIVERY §5 | `merge` |
| Identity line | `docs/process/DELIVERY.md` §4 | none |
| Lane rules and wake loop | `docs/process/LANES.md` §1 and §5 | `graphhelm-work` |

## Bounded tool output (#2424)

Ask for the smallest form first:

- `git log --oneline -n <N>`, never a bare `git log`.
- `git diff --stat` before any full diff; a full diff only for a named file.
- `gh issue view <N> --json <fields> --jq <expr>` with only the fields you need.
- Files over about 500 lines: `offset` and `limit`. Logs: `grep` or `tail -n <N>`, never whole.
- If output is truncated, say so and how to get the rest.
