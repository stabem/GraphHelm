<p align="center"><img src="docs/assets/graphhelm-logo.png" alt="GraphHelm logo" width="140"></p>

# GraphHelm

**GraphHelm runs on your machine, tracks the work you give to AI coding agents, and checks the result by using your app the way a user would.**

Instead of trusting an agent that says "done", you replay the user flows the change affects, in a real browser or against your API and command line, and see what happened at each step.

> **Early and unfinished.** The first stable release is [1.0.0](https://github.com/stabem/GraphHelm/releases/tag/v1.0.0). Setup is for developers, and parts of it still change. See [what works today](#what-works-today).

![GraphHelm Studio: a three-step checkout run whose last step failed, with that page before and after the change side by side](docs/assets/studio-proof.png)

*A real run on a small demo shop. A commit changed "Your 3 books" to "Your 2 books". The page still loads, but step 3 no longer matches what the flow promises. The flow is an unapproved draft, so the Studio labels the run "Preview — not proof".*

[Try it](#quick-start) · [Install in your project](INSTALL.md) · [How it works](docs/guides/how-graphhelm-works.md) · [Compared with PDD Kit](#graphhelm-and-pdd-kit) · [All documentation](docs/INDEX.md)

## Why

Coding agents can open several pull requests while you do something else. Afterwards it is hard to answer simple questions:

- Which changes belong to what I asked for, and what is blocked or waiting for me?
- Does the flow my users go through still work at this commit?
- If it broke, at which step, and what did it look like before?

A merge, a green build or an agent's own report does not answer these. GraphHelm answers them from recorded events and replayed flows.

## How it works

1. **You ask for a change** in Claude Code or Codex. The request is recorded and linked to the issues and pull requests agents open for it.
2. **The promise is written as a journey**: a small YAML file with the steps a user takes and what must be true on each screen. It counts only after you, or someone you delegate to, approve it.
3. **The journey is replayed** at the committed code, without calling a model.
4. **You look at the evidence** in the Studio, a local web page: each step's checks, its screenshot, and an earlier run next to it.

If nothing installed can observe a flow, the result is `OBSERVER_MISSING`, never a pass. [How GraphHelm works](docs/guides/how-graphhelm-works.md) has the details and the limits.

## Quick start

### See a run in the terminal

<a id="try-it-locally"></a><a id="try-a-local-run"></a>This needs Git and [Rust](https://rustup.rs) (the repository pins 1.97.1), and no account or model key. The steps have preset results, and one is set to fail so you can see GraphHelm ask for help. On Windows, use Git Bash.

```bash
git clone https://github.com/stabem/GraphHelm.git && cd GraphHelm
DEMO_DIR="$(mktemp -d)"
echo '{"nodeOutcomes":{"implementation":"failure"}}' > "$DEMO_DIR/fixtures.json"

cargo run --locked -p graphhelm-cli -- execution start \
  --file examples/graphs/manual-override-deploy.yaml \
  --events "$DEMO_DIR/events" --fixtures "$DEMO_DIR/fixtures.json" \
  --mode supervised --execution demo --pretty
```

The first run compiles the project. In the JSON it prints, look for `attention` with the value `needs_you` and, under `attentionReasons`, a `blocked_node` named `implementation`: the run stopped and is waiting for a person.

The other `attention` values are `can_sleep`, `unknown` and `calmed_by_amendment`. The [offline quickstart](QUICKSTART.md) explains them and how to read the run again later.

### Use it in your project

Follow [INSTALL.md](INSTALL.md), or hand it to your agent. It installs the command line tool, the local server and the agent plugin, with a check after each step. The Studio also needs Node 22 or newer. Then, from your project:

```bash
graphhelm studio start   # start the local server and the Studio
graphhelm studio open    # open it in your browser
```

To write and run your first journey, follow the [journeys guide](docs/guides/journeys.md).<a id="status-and-limitations"></a>

## What works today

| Status | What |
| --- | --- |
| **Usable, still changing** | Command line tool, local server, MCP server, plugins for Claude Code and Codex, the Studio, browser journeys (Playwright), API and command line journeys, owner approval, and a check that breaks your app on purpose to see whether a journey notices |
| **Early experiments** | Drafting a journey by exploring an app, repairing a journey after the app changed, and agent-driven browser checks (these use a model) |
| **Not built yet** | Visual graph editor, chat inside the Studio, and other [roadmap](docs/product/ROADMAP_AND_ACCEPTANCE.md) targets |

Good to know:

- [One command](INSTALL.md#2-build-and-install-the-cli-to-a-stable-path) installs the published [1.0.0](https://github.com/stabem/GraphHelm/releases/tag/v1.0.0) command line tool on Windows and Ubuntu 24.04, x86-64. The agent plugin and the Studio are separate steps. On macOS, or to match a newer `main`, build from source.
- GraphHelm runs locally, but the agents and model providers you connect may receive your project's data.
- The local event history is not encrypted on disk.
- There is no hosted CI; checks run locally and are listed in each pull request.

## GraphHelm and PDD Kit

**PDD Kit proves that code follows a rule. GraphHelm replays what the user sees, and keeps the evidence, the review and the merge around it.**

[PDD Kit](https://github.com/githubnext/pdd-kit) is a separate project for formal verification. GraphHelm covers more of the delivery process; PDD Kit goes deeper on code correctness.

- **Use PDD Kit when** a rule must hold for every input, such as a shipping fee.
- **Use GraphHelm when** you need to see that your user flows still work, or to follow several agents.
- **Use both:** prove the rule, then replay the flow. This is our reading; we have not tested them together.

The table comes from both projects' documentation (PDD Kit [0.0.18][p-release], read 2026-12-24). We did not test its rows, except GraphHelm's installer.

| Topic | PDD Kit | GraphHelm | Goes further |
| --- | --- | --- | --- |
| What "proven" means | [A verifier passed for every input the spec covers][p-proven], under stated assumptions | [An approved journey was replayed and each step checked][g-flow]; with nothing able to observe it, `OBSERVER_MISSING` | Different goals |
| Formal proof of code | [Lean, Rust, TypeScript, C, C#, Go][p-lang] | [None][g-solver] | PDD Kit |
| Challenging the rule before use | [You approve the rules][p-approve]; [two reviewer agents check the spec][p-review] | You [approve the journey][g-flow]; [a deliberate break can test that it notices][g-jpd] | PDD Kit |
| User journeys | [Browser tests][p-proven] and [tools][p-trusted]; no replay of approved journeys found in its README or skills | [Browser, API and CLI journeys][g-jpd], checked per step, with browser screenshots | GraphHelm |
| Several agents at once | [The progress record is for one person on one machine][p-progress]; no way to wake or reassign agents found in its README, docs or skills | [Lanes you can wake, reassign or stop][g-studio] | GraphHelm |
| History and resume | [Specs, proofs and reports in the repository][p-report]; [local progress file][p-progress] | [Append-only event history][g-events]; [an earlier run shown next to the new one][g-history] | GraphHelm |
| Review and merge | [Adversary agents attack the proof][p-adversaries]; [a proof check in CI can block a change][p-ci] | [One independent review][g-review] per pull request; [merge pinned to the reviewed commit][g-merge]; [no hosted CI](#what-works-today) | GraphHelm on process, PDD Kit on CI |
| Agent hosts | [Ten][p-hosts] | [Claude Code and Codex](#what-works-today) | PDD Kit |
| Setup | [One-line installer][p-install] for macOS, Linux and Windows; also sets up your agents | [One-line installer][g-observed] for the command line tool, run on Windows and in an Ubuntu container; [plugin and Studio are separate steps][g-install]; macOS builds from source | PDD Kit |
| Maturity | [Research prototype][p-status] | [First stable release, unfinished](#what-works-today) | Neither: both are early |

**What we measured.** [JPD](docs/jpd/README.md) is GraphHelm's journey method. We ran two small rounds of Rust tasks with the rules fixed in advance: one run per task, one model, nobody answering questions. No difference shown.

- **[Round 1](https://github.com/stabem/GraphHelm/issues/3154#issuecomment-8051663861), two tasks:** every JPD and PDD Kit run passed the hidden tests. Both PDD Kit runs also proved properties of their code; one of the two JPD runs wrote a journey contract.
- **[Round 2](https://github.com/stabem/GraphHelm/issues/3154#issuecomment-8053405800), three tasks, half the cost cap (0.60 USD):** plain Claude Code, JPD and PDD Kit scored 44, 45 and 44 of 45 hidden checks. The PDD Kit runs skipped the proof step, and our setup may have caused that; one of the three JPD runs wrote a journey contract.

[p-release]: https://github.com/githubnext/pdd-kit/releases/tag/0.0.18
[p-proven]: https://github.com/githubnext/pdd-kit/blob/0.0.18/README.md?plain=1#L111-L116
[p-lang]: https://github.com/githubnext/pdd-kit/blob/0.0.18/README.md?plain=1#L227-L240
[p-approve]: https://github.com/githubnext/pdd-kit/blob/0.0.18/README.md?plain=1#L256
[p-review]: https://github.com/githubnext/pdd-kit/blob/0.0.18/apps/claude-code-plugin/.plugin-root/skills/pdd-plan/SKILL.md?plain=1#L216-L236
[p-trusted]: https://github.com/githubnext/pdd-kit/blob/0.0.18/apps/claude-code-plugin/.plugin-root/skills/verus/references/trusted-testing.md?plain=1#L76-L96
[p-progress]: https://github.com/githubnext/pdd-kit/blob/0.0.18/docs/agent-guides/core.md?plain=1#L66-L72
[p-report]: https://github.com/githubnext/pdd-kit/blob/0.0.18/README.md?plain=1#L100-L107
[p-adversaries]: https://github.com/githubnext/pdd-kit/blob/0.0.18/apps/claude-code-plugin/.plugin-root/skills/pdd-prove/SKILL.md?plain=1#L95-L127
[p-ci]: https://github.com/githubnext/pdd-kit/blob/0.0.18/apps/claude-code-plugin/.plugin-root/skills/pdd-ship/SKILL.md?plain=1#L64-L77
[p-hosts]: https://github.com/githubnext/pdd-kit/blob/0.0.18/README.md?plain=1#L242-L250
[p-install]: https://github.com/githubnext/pdd-kit/blob/0.0.18/README.md?plain=1#L143-L157
[p-status]: https://github.com/githubnext/pdd-kit/blob/0.0.18/README.md?plain=1#L125-L127
[g-flow]: docs/guides/how-graphhelm-works.md#how-a-change-flows
[g-solver]: keel/KEEL_EXEC.md#prove
[g-jpd]: docs/guides/how-graphhelm-works.md#journey-proven-development-jpd
[g-studio]: docs/guides/how-graphhelm-works.md#the-studio-graph-lanes-proof
[g-events]: AGENTS.md#constitutional-architecture-invariants
[g-history]: docs/guides/how-graphhelm-works.md#beforeafter-and-history
[g-review]: keel/KEEL_REVIEW.md
[g-merge]: keel/KEEL_MERGE.md
[g-install]: INSTALL.md
[g-observed]: https://github.com/stabem/GraphHelm/issues/2301#issuecomment-8096744103

## How the code is organised

<a id="repository-map"></a><a id="architecture"></a>The core is a Rust workspace and the Studio is a React app. Permissions, state changes and validation are enforced by ordinary code: a model can propose a change, but it cannot apply one by itself.

| Folder | What is in it |
| --- | --- |
| [`core/`](core) | The rules: work graphs, policy, the append-only event history and the execution logic |
| [`adapters/`](adapters) | Connections to the outside: model gateway, Postgres event store, process and tool hosts |
| [`apps/cli`](apps/cli) | The `graphhelm` command, which also starts the local server and the MCP server |
| [`apps/studio`](apps/studio/README.md) | The Studio web page; it uses only the public API |
| [`plugins/`](plugins) | Plugins for Claude Code and Codex |
| [`schemas/`](schemas) | JSON Schemas for the file and message formats |
| [`docs/`](docs/INDEX.md) | Guides, design documents and [decisions](docs/DECISION_REGISTER.md) |

Changes to this repository follow [Keel](KEEL.md), a set of rules for how agents plan, write and review code here.

## Contributing

<a id="contributing-and-trust"></a><a id="development-method"></a>The most useful help is to try the quick start and [report where it breaks](https://github.com/stabem/GraphHelm/issues). To change code, start with the [contribution guide](CONTRIBUTING.md): an issue first, then a pull request with its test results and one independent review.

[Support](.github/SUPPORT.md) · [Code of conduct](.github/CODE_OF_CONDUCT.md) · [Report a vulnerability privately](SECURITY.md)

GraphHelm is [MIT licensed](LICENSE). Bundled Studio fonts keep their [OFL notices](apps/studio/src/fonts/README.md).
