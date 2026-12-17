<p align="center"><img src="docs/assets/graphhelm-logo.png" alt="GraphHelm logo" width="140"></p>

# GraphHelm

**GraphHelm runs on your machine, tracks the work you give to AI coding agents, and checks the result by using your app the way a user would.**

Instead of trusting an agent that says "done", you replay the user flows the change affects, in a real browser or against your API and command line, and see what happened at each step.

> **Experimental and unfinished.** There is no stable release. Setup is for developers, and commands and interfaces still change. See [what works today](#what-works-today).

![GraphHelm Studio: a three-step checkout run whose last step failed, with that page before and after the change side by side](docs/assets/studio-proof.png)

*A real run on a small demo shop. A commit changed "Your 3 books" to "Your 2 books". The page still loads, but step 3 no longer matches what the flow promises. The flow is an unapproved draft, so the Studio labels the run "Preview — not proof".*

[Try it](#quick-start) · [Install in your project](INSTALL.md) · [How it works](docs/guides/how-graphhelm-works.md) · [All documentation](docs/INDEX.md)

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

- The published binaries ([0.1.1 preview](https://github.com/stabem/GraphHelm/releases/tag/v0.1.1), Windows and Ubuntu 24.04 on x86-64) are older than `main`. Build from source to match this page.
- GraphHelm runs locally, but the agents and model providers you connect may receive your project's data.
- The local event history is not encrypted on disk.
- There is no hosted CI; checks run locally and are listed in each pull request.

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
