use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

/// The execution every delivery command addresses when `--execution` is absent.
pub(crate) const DEFAULT_EXECUTION: &str = "gh-team";
/// Where `graphhelm serve` listens by default; `DEFAULT_RUNTIME_URL` is the same address as a URL.
pub(crate) const DEFAULT_RUNTIME_BIND: &str = "127.0.0.1:8791";
pub(crate) const DEFAULT_RUNTIME_URL: &str = "http://127.0.0.1:8791";

#[cfg(test)]
mod default_address_tests {
    use super::{DEFAULT_RUNTIME_BIND, DEFAULT_RUNTIME_URL};

    #[test]
    fn default_url_is_the_default_bind_as_http() {
        assert_eq!(
            DEFAULT_RUNTIME_URL,
            format!("http://{DEFAULT_RUNTIME_BIND}")
        );
    }
}

// #1308 (plan D6): the required `--events <EVENTS>` store directory, shared by every command
// that declared it bare. A plain comment, not `///`: a doc here would reach the help text.
#[derive(Debug, Args, Clone)]
pub struct EventsArg {
    #[arg(long = "events", id = "events", value_name = "EVENTS")]
    pub path: PathBuf,
}

// #1308 (plan D6): where a command may record its proof, all four or none (the command checks
// that); shared by the journey commands that declared the group visibly. No `///` here either.
#[derive(Debug, Args, Clone)]
pub struct OptionalRecordArgs {
    #[arg(long)]
    pub events: Option<PathBuf>,
    #[arg(long)]
    pub execution: Option<String>,
    #[arg(long)]
    pub keyring: Option<PathBuf>,
    #[arg(long)]
    pub key_id: Option<String>,
}

#[derive(Debug, Parser)]
#[command(
    name = "graphhelm",
    version,
    long_version = concat!(env!("CARGO_PKG_VERSION"), "\ncommit ", env!("GRAPHHELM_BUILD_COMMIT")),
    about = "GraphHelm Foundation Graph Kernel"
)]
pub struct Cli {
    #[arg(long, global = true)]
    pub pretty: bool,
    /// Print the JSON envelope even at a terminal (#1172). Without it a terminal gets the
    /// rendered summary, and everything that is not a terminal gets the envelope either way.
    #[arg(long, global = true)]
    pub json: bool,
    #[command(subcommand)]
    pub command: TopLevel,
}

#[derive(Debug, Subcommand)]
pub enum TopLevel {
    Graph(GraphArgs),
    Schema(SchemaArgs),
    /// Extension package operations. Validation stays offline; the lifecycle subcommands
    /// (install, switch, rollback, uninstall) act on an install root under an exclusive claim.
    Extension(ExtensionArgs),
    /// Development-contract Runtime services (#223), exposed identically here, over MCP, and
    /// over HTTP. This surface is under construction: the existence-parity guard in
    /// `apps/cli/tests/development_surface_parity.rs` is what keeps the three adapters honest
    /// about which operation families actually exist as it grows.
    Development(DevelopmentArgs),
    Events(EventsArgs),
    /// Record the end of a lane's external agent process.
    Tasks(TasksArgs),
    Execution(ExecutionArgs),
    Gateway(GatewayArgs),
    /// Invokes one brokered tool call against a project (Tier 0 reads in place, Tier 1 in an
    /// ephemeral worktree), producing a digest-only record and operator-side captured streams.
    Tool(ToolArgs),
    Serve(ServeArgs),
    /// Serves the chat surface: a stateless MCP server over stdio whose tools map 1:1 onto
    /// Public Runtime API requests. Speaks newline-delimited JSON-RPC 2.0 until stdin closes.
    Mcp(McpArgs),
    /// The wake doorbell's sidecar: creates the rendezvous for an opaque id, blocks
    /// for free, exits 0 on ring / 3 on timeout / 2 on unusable arguments. Content never
    /// crosses: the woken host learns only THAT it should re-read its log.
    WakeWait(WakeWaitArgs),
    /// Quality-gate operations: the thymus ritual and the certification stamp.
    Quality(QualityArgs),
    /// First run in a project (#1062): provisions `<project>/.graphhelm/` — the events
    /// directory, the bearer token `serve` will read, the sealing key and keyring the Studio's
    /// message box needs — registers the MCP server with the chat harnesses it detects, ignores
    /// the directory in git, and prints the exact next commands. Idempotent: an existing token or
    /// key is kept, never rotated. Neither secret is ever printed.
    Init(InitArgs),
    /// Read-only inventory and preview for adopting GraphHelm methodology into supported hosts.
    Setup(AdoptionSetupArgs),
    /// Creates a local, verified checkpoint of supported host configuration files.
    Backup(AdoptionBackupArgs),
    /// Preview or apply an exact reviewed, offline configuration restore.
    Restore(AdoptionRestoreArgs),
    /// Build, verify, or query the Keel contract index, or check a diff against its card.
    Keel(KeelArgs),
    /// The proven-journey map of the project (#315, #332): each contract step with its newest
    /// screen capture from any run, marked fresh, stale or unknown against the project's git
    /// history, and the walked arrows between steps. Read-only; identical to `GET /v1/journeys`
    /// (and to `GET /v1/executions/{id}/journeys` when `--execution` is given).
    Journeys(JourneysArgs),
    /// Record journey proof into a run (#315): `capture` one screen of a contract step at the
    /// project's current git revision, or `walked` one transition between two captured,
    /// consecutive steps.
    Journey(JourneyArgs),
    /// Agent workspaces (#360): `claim` a worktree with its own cargo target, temp and log
    /// directories under one root, `release` it when the task is done, `list` them, and `sweep`
    /// (the owner's) removes released workspaces that are still clean at the released commit.
    Workspace(WorkspaceArgs),
    /// The Studio: `graphhelm studio start` brings the GraphHelm clone up to date and opens the
    /// Studio for the project in the current directory, starting its Runtime when none answers.
    Studio(StudioArgs),
    /// Update GraphHelm itself: fast-forward the clone this binary comes from to `origin/main`
    /// (only a clean `main`), then reinstall the CLI from it with `cargo install`.
    Update(UpdateArgs),
    /// Install and keep current the bundled GraphHelm skills in a host's own skills directory.
    Skills(SkillsArgs),
}

#[derive(Debug, Args)]
pub struct TasksArgs {
    #[command(subcommand)]
    pub command: TasksCommand,
}

#[derive(Debug, Subcommand)]
pub enum TasksCommand {
    /// Read and verify an exact current lane claim before starting its worker; writes nothing.
    Admit {
        #[arg(long)]
        execution: String,
        #[arg(long)]
        lane: String,
        #[arg(long)]
        issue: u64,
        #[arg(long)]
        branch: String,
        #[arg(long)]
        repo: String,
        #[arg(long)]
        claim_sequence: u64,
        #[arg(long)]
        url: Option<String>,
        #[arg(long)]
        token_file: Option<PathBuf>,
    },
    RunEnded {
        #[arg(long, default_value = DEFAULT_EXECUTION)]
        execution: String,
        #[arg(long)]
        lane: String,
        #[arg(long)]
        exit: Option<i32>,
        #[arg(long)]
        result_file: Option<PathBuf>,
        /// Stable unique identifier for this process run; use the same value on retries.
        #[arg(long)]
        run_id: Option<String>,
        #[arg(long)]
        url: Option<String>,
        #[arg(long)]
        token_file: Option<PathBuf>,
    },
    Reconcile {
        #[arg(long)]
        execution: String,
        #[arg(long, default_value = DEFAULT_RUNTIME_URL)]
        url: String,
        #[arg(long)]
        token_file: PathBuf,
        #[arg(long)]
        lane: Option<String>,
        #[arg(long, default_value = "stabem/GraphHelm")]
        repo: String,
    },
    /// How long each delivery step lasts (#1516): per-step median and p90 over the slices merged
    /// since `--since`, read from the Runtime's `GET /v1/executions/{id}/tasks` `durations`.
    Durations {
        #[arg(long, default_value = DEFAULT_EXECUTION)]
        execution: String,
        /// Only slices merged at or after this RFC 3339 instant, e.g. 2026-10-15T00:00:00Z.
        #[arg(long)]
        since: Option<String>,
        #[arg(long)]
        url: Option<String>,
        /// A Runtime bearer token file; default `GRAPHHELM_TOKEN_FILE`.
        #[arg(long)]
        token_file: Option<PathBuf>,
    },
    /// Write a lane's credential (#1148): `<events>.agent.<lane>.token` beside the owner token,
    /// derived from that token, the execution and the lane. Run by the owner or the orchestrator;
    /// the Runtime verifies it by recomputation, so no restart is needed.
    Credential {
        /// The lane: its `X-GraphHelm-Actor` and the `lane` its task records name.
        #[arg(long)]
        lane: String,
        #[arg(long, default_value = DEFAULT_EXECUTION)]
        execution: String,
        /// The Runtime's OWNER token (`<events>.token`), never the agent session token.
        #[arg(long)]
        token_file: PathBuf,
        /// Where to write; default: `<events>.agent.<lane>.token` beside `--token-file`.
        #[arg(long)]
        out: Option<PathBuf>,
    },
}

#[derive(Debug, Args)]
pub struct SkillsArgs {
    #[command(subcommand)]
    pub command: SkillsCommand,
}

#[derive(Debug, Subcommand)]
pub enum SkillsCommand {
    /// Install or update the bundled skills under `<home>/skills/` (#355). Idempotent; records
    /// what it wrote in `<home>/skills/.graphhelm-skills.json` and never writes a skill directory
    /// it did not install, nor one edited by hand since.
    Sync {
        #[arg(long, value_enum)]
        host: SkillsHost,
        /// The host home. Defaults to `CODEX_HOME`, then `~/.codex`.
        #[arg(long)]
        home: Option<PathBuf>,
        /// Report what would change without writing anything.
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum SkillsHost {
    Codex,
}

#[derive(Debug, Args)]
pub struct JourneysArgs {
    #[command(flatten)]
    pub events: EventsArg,
    /// Optional: a run that must exist. The map is project-wide either way (#332).
    #[arg(long)]
    pub execution: Option<String>,
    /// The project whose `.graphhelm/journeys/` holds the contracts. Defaults to the current
    /// directory.
    #[arg(long)]
    pub project: Option<PathBuf>,
    /// The keyring that opens the run's sealed signal envelopes.
    #[arg(long)]
    pub keyring: PathBuf,
    #[arg(long)]
    pub key_id: String,
}

#[derive(Debug, Args)]
pub struct JourneyArgs {
    #[command(subcommand)]
    pub command: JourneyCommand,
}

#[derive(Debug, Subcommand)]
pub enum JourneyCommand {
    /// Record a `jpd.screen_captured` signal: one image of one contract step, stamped with the
    /// project's HEAD and whether the working tree is dirty.
    Capture(JourneyCaptureArgs),
    /// Record a `jpd.transition_walked` signal citing the newest capture of two consecutive steps.
    Walked(JourneyWalkedArgs),
    /// Check journey contracts before anything records against them (#328): the contract schema,
    /// the journey id rule, step, actor, promise and screen consistency, and that every screen
    /// `scopePaths` entry exists in the project. Exit 0 clean, 2 findings, 3 input error.
    Validate(JourneyValidateArgs),
    /// Generate frozen journey contracts from flow sources, or check/format their projection.
    Compile(JourneyCompileArgs),
    /// Approve a canonical flow at the project's HEAD and write its generated contracts.
    Approve(JourneyApproveArgs),
    /// Approve a flow with a scoped, revocable grant instead of the owner token (#2625).
    ApproveGrant(JourneyApproveGrantArgs),
    /// Record one session's challenge of a flow's current content; `approve` needs two that held,
    /// from different sessions.
    Challenge(JourneyChallengeArgs),
    /// Reject a flow with the owner's reason (#1588). Owner only. The record binds the flow's
    /// current content: editing the flow clears it.
    Reject(JourneyRejectArgs),
    /// Record the owner's signature for approvals made before #534 (lists them with the commit
    /// that introduced each; writes only for each `--id`).
    SignLegacy(JourneySignLegacyArgs),
    /// Mark one edge of a DRAFT flow safe to watch although an act on it looks destructive
    /// (#518). Owner only. The mark binds the edge's acts: editing them voids it.
    MarkSafe(JourneyMarkSafeArgs),
    /// Set a flow's display labels (#1296): its short `--name` and the `--feature` the Studio
    /// groups it under. Labels sit outside the approved digest, so an approved flow stays approved.
    Label(JourneyLabelArgs),
    /// List every flow source for review: status, drift, validate findings, whether Approve
    /// would be accepted, and its screens, edges and paths.
    Flows(JourneyFlowsArgs),
    /// Replay every approved path with the explicitly installed browser observer, without a model.
    Replay(JourneyReplayArgs),
    /// Open an approved flow live at one step (#398): replays the cached acts of the earlier
    /// edges in a visible browser, without a model, reports the step's state, and keeps the
    /// browser open for `journey act` / `journey close` until the replay run budget ends.
    Open(JourneyOpenArgs),
    /// Play a flow, draft or approved, from its entry to its last screen in a visible browser,
    /// paced for a person to follow (about 1.5 s per act), without a model. A look at what the
    /// flow does before approving it: never proof, never a capture, never an approval.
    /// A draft's act that looks destructive (delete, remove, drop, pay, purchase, transfer,
    /// send) is not performed, and the play stops there naming it, unless watch itself started
    /// the project's declared fixture (#515).
    Watch(JourneyWatchArgs),
    /// Send one act to an open live session and report the screen it lands on.
    Act(JourneyActArgs),
    /// Close an open live session and its browser.
    Close(JourneyCloseArgs),
    /// List the project's open live sessions and their current state.
    Sessions(JourneySessionsArgs),
    /// Run a flow, draft or approved, headless along every path and keep, per screen, whether it
    /// passed and a masked frame of it (#519). Answers the kept result when it is for this flow
    /// and commit; otherwise starts a run in the background and answers `running`. Never proof.
    Preview(JourneyPreviewArgs),
    /// Observe a local app through a selected model route and publish an unapproved draft flow.
    Explore(JourneyExploreArgs),
    /// Write one self-contained HTML page of a journey's kept preview (#1448): each step's real
    /// frame, the action into it, what the screen must show with what the run saw, and the
    /// overall result. Reads the kept preview; starts no run.
    Report(JourneyReportArgs),
}

#[derive(Debug, Args)]
pub struct JourneyReportArgs {
    /// The flow id (`<id>.journey.yaml`).
    pub id: String,
    #[arg(long)]
    pub project: Option<PathBuf>,
    /// Where to write the page (replaced atomically).
    #[arg(long)]
    pub html: PathBuf,
}

#[derive(Debug, Args)]
pub struct JourneyPreviewArgs {
    /// The flow id (`<id>.journey.yaml`); a draft is accepted.
    pub id: String,
    #[arg(long)]
    pub project: Option<PathBuf>,
    /// Run anew even when a current result is kept (the Studio's Run again).
    #[arg(long)]
    pub force: bool,
    /// Answer the kept result without starting a run.
    #[arg(long, conflicts_with = "force")]
    pub read: bool,
    /// Internal: this process is the background run.
    #[arg(long, hide = true)]
    pub run: bool,
    /// The owner's click on "Run it?": this run of an approved flow may play its destructive acts
    /// (#519). Without it an approved flow stops before the first one. Implies a new run.
    #[arg(long, conflicts_with = "read")]
    pub confirm: bool,
    /// Internal (#519 slice 3): where an approved flow's run records its proof, as `journey
    /// replay` does. All four or none; a draft never records.
    #[arg(long, hide = true)]
    pub events: Option<PathBuf>,
    #[arg(long, hide = true)]
    pub execution: Option<String>,
    #[arg(long, hide = true)]
    pub keyring: Option<PathBuf>,
    #[arg(long, hide = true)]
    pub key_id: Option<String>,
    /// Internal validation-owned result directory. Ordinary preview cache is never reused.
    #[arg(long, hide = true)]
    pub validation_dir: Option<PathBuf>,
    /// Internal (#1784): the declared state validation plays this run in. Absent: the flow's first
    /// declared state, or none for a flow that declares no `states`.
    #[arg(long, hide = true, requires = "validation_dir")]
    pub state: Option<String>,
    /// #1662: with `--confirm` on a draft, the flow digest the owner saw beside its commands. A
    /// flow edited since then is refused, so a confirm never allows argv the owner did not see.
    #[arg(long, requires = "confirm")]
    pub confirm_digest: Option<String>,
    /// #1662: the owner's token, required to confirm a draft's commands from the CLI.
    #[arg(long)]
    pub token_file: Option<PathBuf>,
    /// #1662: the request came through the Runtime's owner-only route. Never a CLI flag.
    #[arg(skip)]
    pub owner: bool,
}

#[derive(Debug, Args)]
pub struct JourneySessionsArgs {
    #[arg(long)]
    pub project: Option<PathBuf>,
}

#[derive(Debug, Args, Clone)]
pub struct JourneyOpenArgs {
    /// The flow id (`<id>.journey.yaml`).
    pub id: String,
    /// The screen id to open at.
    #[arg(long)]
    pub step: String,
    /// The named path to walk; defaults to the first path that reaches the step (`main` first).
    #[arg(long)]
    pub path: Option<String>,
    #[arg(long)]
    pub project: Option<PathBuf>,
    #[command(flatten)]
    pub record: OptionalRecordArgs,
    /// Exact extra subresource origin; never permits navigation away from the local base.
    #[arg(long)]
    pub allow_origin: Vec<String>,
    /// Internal long-lived session host; `journey open` supplies its start handshake.
    #[arg(long, hide = true)]
    pub live_host: bool,
    /// Internal: the host plays the flow (`journey watch`) instead of opening it at a step.
    #[arg(long, hide = true)]
    pub watch: bool,
    /// Internal: milliseconds a `watch` waits before each act.
    #[arg(long, hide = true, default_value_t = 1500)]
    pub pace_ms: u64,
    /// Internal: a `watch` in a visible window instead of streamed frames.
    #[arg(long, hide = true)]
    pub window: bool,
}

#[derive(Debug, Args, Clone)]
pub struct JourneyWatchArgs {
    /// The flow id (`<id>.journey.yaml`); a draft is accepted.
    pub id: String,
    /// The named path to play; defaults to `main`, else the first path.
    #[arg(long)]
    pub path: Option<String>,
    #[arg(long)]
    pub project: Option<PathBuf>,
    /// Milliseconds to wait before each act (0 to 10000).
    #[arg(long, default_value_t = 1500)]
    pub pace_ms: u64,
    /// Exact extra subresource origin; never permits navigation away from the local base.
    #[arg(long)]
    pub allow_origin: Vec<String>,
    /// Play in a visible browser window on this machine. By default the browser is headless and
    /// the page streams as frames the Studio shows (`GET /v1/journeys/sessions/{id}/frame`).
    #[arg(long)]
    pub window: bool,
}

#[derive(Debug, Args)]
pub struct JourneyActArgs {
    /// The session id `journey open` printed.
    pub session: String,
    /// `activate`, `submit`, `enter_text`, `navigate`, `wait_for`, `inspect` or `tool` (a WebMCP page
    /// tool: role `webmcp`, `--name` the tool, `--arguments` its JSON-object arguments).
    #[arg(long)]
    pub kind: String,
    #[arg(long)]
    pub role: String,
    /// The control's exact accessible name.
    #[arg(long)]
    pub name: String,
    /// Literal text for `enter_text`.
    #[arg(long, conflicts_with = "secret")]
    pub text: Option<String>,
    /// A flow secret name for `enter_text`; its value was supplied to `journey open`.
    #[arg(long)]
    pub secret: Option<String>,
    /// The arguments of a `tool` act: one JSON object, for example `{"title":"Hi"}`.
    #[arg(long, conflicts_with_all = ["text", "secret"])]
    pub arguments: Option<String>,
    #[arg(long)]
    pub project: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct JourneyCloseArgs {
    pub session: String,
    #[arg(long)]
    pub project: Option<PathBuf>,
}

#[derive(Debug, Args, Clone, Default)]
pub struct JourneyModelArgs {
    #[arg(long, conflicts_with_all = ["manifest", "route", "broker", "gateway_keyring", "gateway_key_id"])]
    pub fixture: Option<PathBuf>,
    #[arg(long)]
    pub manifest: Option<PathBuf>,
    #[arg(long)]
    pub route: Option<String>,
    #[arg(long)]
    pub broker: Option<PathBuf>,
    #[arg(long)]
    pub gateway_keyring: Option<PathBuf>,
    #[arg(long)]
    pub gateway_key_id: Option<String>,
}

#[derive(Debug, Args, Clone)]
pub struct JourneyExploreArgs {
    #[arg(long)]
    pub id: String,
    #[arg(long)]
    pub base: String,
    #[arg(long)]
    pub goal: String,
    #[arg(long)]
    pub project: Option<PathBuf>,
    #[command(flatten)]
    pub model: JourneyModelArgs,
    #[arg(long)]
    pub secret: Vec<String>,
    #[arg(long)]
    pub allow_act: Vec<String>,
    #[arg(long)]
    pub allow_origin: Vec<String>,
    #[arg(long, default_value_t = 40)]
    pub max_steps: u16,
    #[command(flatten)]
    pub record: OptionalRecordArgs,
    /// Internal contained worker, entered only after the supervisor's start handshake.
    #[arg(long, hide = true)]
    pub explore_worker: bool,
}

#[derive(Debug, Args, Clone)]
pub struct JourneyReplayArgs {
    pub id: String,
    #[arg(long)]
    pub project: Option<PathBuf>,
    #[command(flatten)]
    pub record: OptionalRecordArgs,
    /// Exact extra subresource origin; never permits navigation away from the local base.
    #[arg(long)]
    pub allow_origin: Vec<String>,
    /// Internal contained worker; the ordinary supervisor supplies its start handshake.
    #[arg(long, hide = true)]
    pub replay_worker: bool,
    /// Replay only this declared viewport (#2903). On a flow that declares several viewports such
    /// a replay never records proof, never publishes the cache and never heals, and says so in
    /// the reply (`recording`); it cannot be combined with `--heal`. An undeclared name is refused.
    /// A flow that declares one viewport replays as without the flag. (A worker receives its
    /// viewport through this same field, #1777.)
    #[arg(long, value_parser = ["web", "mobile"])]
    pub viewport: Option<String>,
    /// Internal, set by the supervisor on a worker of a viewport-limited replay (#2903): it
    /// publishes no cache.
    #[arg(long, hide = true)]
    pub viewport_limited: bool,
    /// On drift, hand only the broken edge to the model door (at most eight acts) and keep the
    /// repair only when the edge's original destination is observed. Needs a model source.
    #[arg(long)]
    pub heal: bool,
    #[command(flatten)]
    pub model: JourneyModelArgs,
    /// Anchored action-name patterns a healing act may use for risky names (as in explore).
    #[arg(long)]
    pub allow_act: Vec<String>,
}

#[derive(Debug, Args)]
pub struct JourneyFlowsArgs {
    #[arg(long)]
    pub project: Option<PathBuf>,
    /// #2556: the Studio's view: an approval counts only with an owner record on this computer.
    #[arg(long)]
    pub studio_view: bool,
}

#[derive(Debug, Args)]
pub struct JourneyValidateArgs {
    /// Files to check: `<contractId>.json` or `<id>.journey.yaml`.
    pub files: Vec<PathBuf>,
    /// Check every JSON contract and journey-flow YAML in the project's journeys directory.
    #[arg(long)]
    pub all: bool,
    /// #2556: the Studio's view: an approval counts only with an owner record on this computer.
    #[arg(long)]
    pub studio_view: bool,
    /// The repository root that `scopePaths` are relative to. Defaults to the current directory.
    #[arg(long)]
    pub project: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct JourneyCompileArgs {
    /// Flow ids. Omit to select every .journey.yaml source under the project.
    pub ids: Vec<String>,
    #[arg(long)]
    pub project: Option<PathBuf>,
    #[arg(long, conflicts_with = "fmt")]
    pub check: bool,
    #[arg(long)]
    pub fmt: bool,
    #[arg(long)]
    pub include_draft: bool,
    /// Replace a differing handwritten contract. Generated contracts are projections.
    #[arg(long, conflicts_with = "check")]
    pub force: bool,
}

#[derive(Debug, Args)]
pub struct JourneySignLegacyArgs {
    /// A flow whose existing approval the owner signs, after reading the commit that introduced
    /// it; repeatable. There is no bulk form (#597 review): a forged approval looks the same.
    #[arg(long = "id")]
    pub ids: Vec<String>,
    #[arg(long)]
    pub project: Option<PathBuf>,
    /// The project's owner token (`.graphhelm/events.token`).
    #[arg(long = "token-file")]
    pub token_file: Option<PathBuf>,
}

#[derive(Debug, clap::Args)]
pub struct JourneyApproveGrantArgs {
    pub id: String,
    #[arg(long)]
    pub grant: PathBuf,
    #[arg(long)]
    pub actor: String,
    #[arg(long)]
    pub project: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct JourneyApproveArgs {
    pub id: String,
    #[arg(long)]
    pub project: Option<PathBuf>,
    /// The project's owner token (`.graphhelm/events.token`): the owner's approval (#534).
    #[arg(long = "token-file")]
    pub token_file: Option<PathBuf>,
    /// The owner approves without the two challenges or the sabotage run, and says why (1 to 4096
    /// bytes). Recorded. A grant cannot do this.
    #[arg(long = "override-reason")]
    pub override_reason: Option<String>,
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum ChallengeOutcome {
    /// The attack did not get through.
    Held,
    /// The flow failed the attack: it cannot be approved until its content changes.
    Broken,
}

#[derive(Debug, Args)]
pub struct JourneyChallengeArgs {
    /// The flow id.
    pub id: String,
    /// Your session id (letters, digits, `-`, `_`, `.`). Self-declared, not proven.
    #[arg(long)]
    pub by: String,
    /// What you attacked in the flow (1 to 4096 bytes).
    #[arg(long)]
    pub attacked: String,
    #[arg(long, value_enum)]
    pub outcome: ChallengeOutcome,
    #[arg(long)]
    pub project: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct JourneyRejectArgs {
    /// The flow id.
    pub id: String,
    /// Why the flow is rejected: what the owner saw (1 to 4096 bytes).
    #[arg(long)]
    pub note: String,
    #[arg(long)]
    pub project: Option<PathBuf>,
    /// The project's owner token (`.graphhelm/events.token`): rejecting is the owner's.
    #[arg(long = "token-file")]
    pub token_file: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct JourneyMarkSafeArgs {
    /// The flow id.
    pub id: String,
    /// The edge whose acts are marked.
    pub edge: String,
    #[arg(long)]
    pub project: Option<PathBuf>,
    /// The project's owner token (`.graphhelm/events.token`): marking is the owner's (#534).
    #[arg(long = "token-file")]
    pub token_file: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct JourneyLabelArgs {
    /// The flow id.
    pub id: String,
    /// Short, verb-first name ("Create a new item").
    #[arg(long)]
    pub name: Option<String>,
    /// The feature or business rule it belongs to ("Items").
    #[arg(long)]
    pub feature: Option<String>,
    #[arg(long)]
    pub project: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct JourneyRecordArgs {
    #[command(flatten)]
    pub events: EventsArg,
    #[arg(long)]
    pub execution: String,
    /// The keyring that seals the signal envelope.
    #[arg(long)]
    pub keyring: PathBuf,
    #[arg(long)]
    pub key_id: String,
    /// The git project whose `.graphhelm/journeys/` holds the contract. Defaults to the current
    /// directory.
    #[arg(long)]
    pub project: Option<PathBuf>,
    #[arg(long)]
    pub contract: String,
}

#[derive(Debug, Args)]
pub struct JourneyCaptureArgs {
    #[command(flatten)]
    pub record: JourneyRecordArgs,
    #[arg(long)]
    pub step: String,
    /// A PNG, JPEG or WebP image of the screen.
    #[arg(long)]
    pub image: PathBuf,
    /// `WIDTHxHEIGHT`; required unless the image is a PNG, whose header carries both.
    #[arg(long)]
    pub viewport: Option<String>,
    #[arg(long)]
    pub pr: Option<u64>,
    /// `before`, `after`, or `live` (a `journey open` session at its step, #398).
    #[arg(long)]
    pub phase: Option<String>,
}

#[derive(Debug, Args)]
pub struct JourneyWalkedArgs {
    #[command(flatten)]
    pub record: JourneyRecordArgs,
    #[arg(long)]
    pub from: String,
    #[arg(long)]
    pub to: String,
    /// Pin the actual observation instead of choosing the newest capture. Requires --to-capture.
    #[arg(long)]
    pub from_capture: Option<String>,
    /// Pin the destination observation. Requires --from-capture.
    #[arg(long)]
    pub to_capture: Option<String>,
}

#[derive(Debug, Args)]
pub struct UpdateArgs {
    /// The GraphHelm clone. Defaults to `GRAPHHELM_SOURCE`, then to GraphHelm's own install clone
    /// `~/.graphhelm/source` (#1134), created from the origin of the clone this binary was built from.
    #[arg(long)]
    pub source: Option<PathBuf>,
    /// Build the clone even when it could not be brought up to origin/main (local changes, another
    /// branch, a diverged main). Without it such an update stops before compiling.
    #[arg(long)]
    pub keep_local: bool,
    /// Build nothing: fetch origin/main and exit non-zero when this binary was not built from it
    /// (#1244), so a check never runs on a CLI older than main.
    #[arg(long, conflicts_with = "keep_local")]
    pub check: bool,
}

#[derive(Debug, Args)]
pub struct StudioArgs {
    #[command(subcommand)]
    pub command: StudioCommand,
}

#[derive(Debug, Subcommand)]
pub enum StudioCommand {
    /// Update the GraphHelm clone the Studio runs from (fast-forward of `main`, only when the
    /// clone is clean and on `main`), then start the Runtime and the Studio for this project.
    Start(StudioStartArgs),
    /// Open the running loopback Studio with a reusable project link, without a login ticket.
    /// Registers the project using its local Runtime credential; credentials never enter the URL.
    /// The Studio establishes the browser session itself. No console window is opened.
    Open(StudioOpenArgs),
}

#[derive(Debug, Args)]
pub struct StudioOpenArgs {
    /// The project directory `graphhelm init` provisioned. Defaults to the current directory.
    #[arg(long)]
    pub project: Option<PathBuf>,
    /// The Studio port on 127.0.0.1.
    #[arg(long, default_value_t = 5183)]
    pub port: u16,
    /// Launch no browser and return the reusable project link as `data.url`, for a caller that opens
    /// it in its own browser; without it the link is returned only when the browser fails to open.
    #[arg(long = "no-browser")]
    pub no_browser: bool,
    /// Land on this journey's Proof view (its contract id), for an owner approval.
    #[arg(long)]
    pub journey: Option<String>,
}

#[derive(Debug, Args)]
pub struct StudioStartArgs {
    /// The project directory `graphhelm init` provisioned. Defaults to the current directory.
    #[arg(long)]
    pub project: Option<PathBuf>,
    /// The GraphHelm clone holding `apps/studio`. Defaults to `GRAPHHELM_SOURCE`, then to the
    /// install clone `~/.graphhelm/source` (#1134).
    #[arg(long)]
    pub source: Option<PathBuf>,
    /// The loopback address of the Runtime.
    #[arg(long, default_value = DEFAULT_RUNTIME_BIND)]
    pub bind: String,
    /// The sealing key's id inside the project's keyring.
    #[arg(long = "key-id", default_value = "studio")]
    pub key_id: String,
    /// Run the clone as it is, without fetching or fast-forwarding it.
    #[arg(long)]
    pub no_update: bool,
    /// Do not open the browser.
    #[arg(long)]
    pub no_browser: bool,
}

#[derive(Debug, Args)]
pub struct KeelArgs {
    #[command(subcommand)]
    pub command: KeelCommand,
}

#[derive(Debug, Subcommand)]
pub enum KeelCommand {
    /// Execute all journey flows in isolated validation mode and report browser coverage.
    Test {
        #[command(subcommand)]
        command: KeelTestCommand,
    },
    /// Scan tracked repository files into an index outside the repository.
    Index {
        #[arg(long)]
        repo: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Refuse stale or changed index data.
    Verify {
        #[arg(long)]
        repo: PathBuf,
        #[arg(long)]
        index: PathBuf,
    },
    /// Read verdict comments from an offline JSON snapshot, pinned to one head and reviewer.
    Verdict {
        /// Full 40-character commit SHA under review.
        #[arg(long)]
        head: String,
        /// Exact session identity from the review comment identity line.
        #[arg(long)]
        reviewer: String,
        /// Offline snapshot object containing a `comments` array of `{id, body}` objects.
        #[arg(long)]
        comments: PathBuf,
    },
    /// Query declarations and paths from a verified index.
    Query {
        #[arg(long)]
        repo: PathBuf,
        #[arg(long)]
        index: PathBuf,
        #[arg(long)]
        term: String,
    },
    /// Compare a git diff with its Keel card: card bounds, scope (`keel.scope.path_outside_card`)
    /// and the surface the diff adds, under the shipped `keel.yaml`.
    Check {
        /// The git range to check, `<base>..<head>`.
        #[arg(long)]
        diff: String,
        /// The card JSON (`keel-card.schema.json`). Without it the scope rule does not run.
        #[arg(long)]
        card: Option<PathBuf>,
        /// The saved pull request body: the identity-line and skills-line rules run on it. A
        /// markdown card is already the body; with a JSON card and no `--body` the check is refused
        /// with `keel.card.body_unread`, and a body without a filled identity line is refused.
        #[arg(long)]
        body: Option<PathBuf>,
        /// The repository the range belongs to.
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Run each new Rust `#[test]` on the base (with the head's test grafted in) and on the
        /// head, in temporary worktrees; a test green on the base is `keel.test.green_on_parent`.
        #[arg(long)]
        prove_new_tests: bool,
        /// Cargo target directory shared by every proving run. Default: `CARGO_TARGET_DIR`, else
        /// `graphhelm-keel-prove-target` under the system temporary directory.
        #[arg(long, requires = "prove_new_tests")]
        prove_target_dir: Option<PathBuf>,
        /// Bound, in seconds, on one `cargo test` run (build included).
        #[arg(long, default_value_t = 900, requires = "prove_new_tests")]
        prove_timeout_secs: u64,
        /// How to run one non-Rust new test and write a JUnit report to `{report}`, e.g.
        /// `npx vitest run {file} -t {name} --reporter=junit --outputFile={report}`. Only the
        /// report's testcase named exactly `{name}` decides. Without it those tests are unproven.
        #[arg(long, requires = "prove_new_tests")]
        prove_command: Option<String>,
        /// With a card that names `journeys`: the run whose screen captures `keel check` reads
        /// (with `--execution`, `--keyring`, `--key-id`). Without them every touched screen is
        /// reported as having no capture read.
        #[arg(long, requires_all = ["execution", "keyring", "key_id"])]
        events: Option<PathBuf>,
        #[arg(long, requires = "events")]
        execution: Option<String>,
        #[arg(long, requires = "events")]
        keyring: Option<PathBuf>,
        #[arg(long, requires = "events")]
        key_id: Option<String>,
        /// Explicit graph-specific drafts to propose after a valid check; requires sealed records.
        #[arg(long, requires_all = ["events", "execution", "keyring", "key_id"])]
        route_proposal: Option<PathBuf>,
        /// With a markdown card: the Runtime whose `skill.loaded` records the card's skills line
        /// is compared with; default `GRAPHHELM_RUNTIME_URL`, else the hooks' local default.
        #[arg(long)]
        runtime_url: Option<String>,
        /// A Runtime bearer token file for that comparison; default `GRAPHHELM_TOKEN_FILE`. A lane
        /// credential also needs `GRAPHHELM_ACTOR=<lane>`.
        #[arg(long)]
        runtime_token_file: Option<PathBuf>,
        /// The execution whose records are compared; default `GRAPHHELM_EXECUTION_ID`. Without an
        /// execution and a token file the check reports `OBSERVER_MISSING` and passes.
        #[arg(long)]
        runtime_execution: Option<String>,
    },
    /// Plan one task (#382 phase B): classify the paths it names under the shipped `keel.yaml`
    /// (invariant class, user-visible screen, code, docs), and print the `graphhelm-task-plan-v1`
    /// record: review count, proof type, skills, delegation and the shortest path to done.
    /// Deterministic. With `--events` (and `--execution`, `--keyring`, `--key-id`) it also records
    /// the plan as one `keel.plan` signal on that run, where the briefing reads it.
    Plan {
        /// The task id the record carries, e.g. `issue-382`.
        #[arg(long)]
        task: String,
        /// The paths the task names (its card scope, or a diff's paths).
        #[arg(long, num_args = 1.., required = true)]
        paths: Vec<String>,
        /// The task's promise in one line; read only to detect an invariant the paths do not touch.
        #[arg(long, default_value = "")]
        promise: String,
        /// The repository whose `.graphhelm/journeys/` and HEAD the plan reads.
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// A recorded Jev (`{"answers": {<request sha256>: <reply>}}`) asked only when the rules
        /// are ambiguous. The Runtime route takes a live `judgeRoute` instead.
        #[arg(long)]
        judge_fixture: Option<PathBuf>,
        #[arg(long, requires_all = ["execution", "keyring", "key_id"])]
        events: Option<PathBuf>,
        #[arg(long, requires = "events")]
        execution: Option<String>,
        #[arg(long, requires = "events")]
        keyring: Option<PathBuf>,
        #[arg(long, requires = "events")]
        key_id: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum KeelTestCommand {
    /// Discover and execute journey validation flows for a repository.
    Validation {
        #[arg(long, default_value = ".")]
        repo: PathBuf,
    },
    /// Prove green journeys turn red under a sabotage patch, in a temporary worktree of HEAD.
    Sabotage {
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// A `git apply` patch that breaks product code.
        #[arg(long)]
        patch: PathBuf,
        /// Run one journey flow only, so another flow's red does not hide this one's.
        #[arg(long)]
        journey: Option<String>,
    },
}

#[derive(Debug, Args)]
pub struct AdoptionSetupArgs {
    #[arg(long)]
    pub project: PathBuf,
    #[arg(long)]
    pub home: PathBuf,
    #[arg(long, conflicts_with_all = ["apply", "recover", "verify"])]
    pub dry_run: bool,
    /// Owner decision for one unresolved item: `<item>=keep`, `<item>=replace:<file>` whose
    /// bytes are the reviewed replacement, or `<item>=graphhelm-block` (the marked GraphHelm +
    /// Keel block, upserted into the item's current bytes). `home/.claude.json=register-mcp` or
    /// `project/.mcp.json=register-mcp` opts in to the `graphhelm` MCP registration. Repeatable. With any `--resolve`, `--out` is required
    /// because the resulting plan carries bytes that never go to stdout.
    #[arg(long = "resolve", conflicts_with_all = ["apply", "recover", "verify", "plan"])]
    pub resolve: Vec<String>,
    /// Write the plan (preview, or the applyable plan built from `--resolve`) to this private,
    /// owner-only file. Its exact digest is what `--accept` takes.
    #[arg(long, conflicts_with_all = ["apply", "recover", "verify", "plan"])]
    pub out: Option<PathBuf>,
    /// Private recovery storage, outside the project and host roots.
    #[arg(long = "state-root")]
    pub state_root: Option<PathBuf>,
    /// Apply this private, reviewed plan after checking its exact digest.
    #[arg(long, requires_all = ["accept", "state_root"], conflicts_with_all = ["recover", "verify", "plan"])]
    pub apply: Option<PathBuf>,
    /// Preview this exact reviewed plan (redacted: digest, scopes, decisions, operation paths,
    /// digests and byte lengths; never the `after` text), or bind it to a verification attempt.
    #[arg(long, conflicts_with = "recover")]
    pub plan: Option<PathBuf>,
    /// Validate an activation receipt against --plan and current installed bytes.
    /// No trusted host observer is shipped; user-authored JSON remains observer_missing.
    #[arg(long, requires_all = ["plan", "state_root"], conflicts_with = "recover")]
    pub verify: Option<PathBuf>,
    #[arg(long, requires = "apply")]
    pub accept: Option<String>,
    /// Explicit local package trees; both must match the reviewed Extension pins.
    #[arg(long = "package", requires = "apply")]
    pub packages: Vec<PathBuf>,
    /// Reconcile an interrupted transaction using its private journal.
    #[arg(long, requires = "state_root", conflicts_with = "apply")]
    pub recover: Option<String>,
    /// Install a browser journey observer in `--project` by running the install commands the
    /// preview lists under `observers` (npm and npx, network). `playwright` is the default
    /// observer; `e2e` is opt-in and needs a model key for agent steps. Repeatable.
    #[arg(long = "install-observer", value_enum, conflicts_with_all = ["apply", "recover", "verify", "plan", "resolve", "out"])]
    pub install_observers: Vec<ObserverKind>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum ObserverKind {
    Playwright,
    E2e,
}

#[derive(Debug, Args)]
pub struct AdoptionBackupArgs {
    #[arg(long)]
    pub project: PathBuf,
    #[arg(long)]
    pub home: PathBuf,
    #[arg(long = "state-root")]
    pub state_root: PathBuf,
}

#[derive(Debug, Args)]
pub struct AdoptionRestoreArgs {
    #[arg(long = "state-root")]
    pub state_root: PathBuf,
    /// Original baseline, a verified manual checkpoint, or a checkpoint linked to an adoption transaction.
    #[arg(long, default_value = "original")]
    pub backup: String,
    #[arg(long, requires = "accept", conflicts_with = "recover")]
    pub apply: Option<PathBuf>,
    #[arg(long, requires = "apply")]
    pub accept: Option<String>,
    #[arg(long, conflicts_with = "apply")]
    pub recover: Option<String>,
}

#[derive(Debug, Args)]
pub struct InitArgs {
    /// The project directory to provision. Defaults to the current directory; must exist.
    #[arg(long)]
    pub project: Option<PathBuf>,
    /// The loopback address the Runtime will bind; written into every harness registration and
    /// every printed command, so one number is used everywhere (`install.sh` uses 8080 on a VPS).
    #[arg(long, default_value = DEFAULT_RUNTIME_BIND)]
    pub bind: String,
    /// The sealing key's id inside the keyring.
    #[arg(long = "key-id", default_value = "studio")]
    pub key_id: String,
    /// Which chat harnesses to register, repeatable. Absent: every harness detected on this
    /// machine (`claude-code` when `.claude/` exists in the project or `~/.claude` exists;
    /// `codex` when `~/.codex` exists).
    #[arg(long, value_enum)]
    pub harness: Vec<Harness>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Harness {
    /// Claude Code: `<project>/.mcp.json`, merged into an existing one.
    ClaudeCode,
    /// Codex: a `[mcp_servers.graphhelm]` snippet at `<project>/.graphhelm/codex.config.toml`
    /// for the operator to append to `~/.codex/config.toml`; the home directory is never written.
    Codex,
}

#[derive(Debug, Args)]
pub struct ExtensionArgs {
    #[command(subcommand)]
    pub command: ExtensionCommand,
}

#[derive(Debug, Subcommand)]
pub enum ExtensionCommand {
    /// Validates extension.json and every declared contribution in a local package directory.
    Validate { package: PathBuf },
    /// #213: mints one per-contribution MCP capability token, allowed_tools frozen from the
    /// named contribution's own declared `surfaces` at this instant. Prints the token as JSON
    /// to stdout (the caller redirects to a file); this command never writes one itself.
    MintMcpToken {
        #[arg(long)]
        package: PathBuf,
        /// The contribution id, exactly as declared in `extension.json`'s `contributions[]`.
        #[arg(long)]
        contribution: String,
        #[arg(long)]
        actor: String,
        #[arg(long = "ttl-seconds")]
        ttl_seconds: u64,
    },
    /// #212: stage, verify and adopt a package under the install root's versions/ tree. Does
    /// not switch; the adopted digest is printed for the switch that follows.
    Install {
        #[arg(long)]
        root: PathBuf,
        #[arg(long)]
        package: PathBuf,
    },
    /// #212: atomically make an adopted version the active one. The target is re-verified at
    /// the moment of use, and any refusal leaves the previous version active.
    Switch {
        #[arg(long)]
        root: PathBuf,
        #[arg(long)]
        digest: String,
    },
    /// #212: atomically return to the previous known-good version.
    Rollback {
        #[arg(long)]
        root: PathBuf,
    },
    /// #212: remove one adopted version that the active pointer no longer names.
    Uninstall {
        #[arg(long)]
        root: PathBuf,
        #[arg(long)]
        digest: String,
    },
    /// #213: flips `revoked` on a presented token file's JSON and prints the result to stdout
    /// -- every other bound field is untouched. The caller decides where the revoked bytes
    /// land (overwrite in place, or a new file); this command never writes one itself.
    RevokeMcpToken {
        #[arg(long = "token-file")]
        token_file: PathBuf,
    },
}

#[derive(Debug, Args)]
pub struct DevelopmentArgs {
    #[command(subcommand)]
    pub command: DevelopmentCommand,
}

#[derive(Debug, Args)]
pub struct CodeIndexArgs {
    #[command(subcommand)]
    pub command: CodeIndexCommand,
}

#[derive(Debug, Subcommand)]
pub enum CodeIndexCommand {
    /// Build one immutable Codebase Memory index bundle in a broker-owned workspace.
    Build(CodeIndexBuildArgs),
    /// Query an existing immutable Codebase Memory bundle in one fresh workspace.
    Query(CodeIndexQueryArgs),
}

#[derive(Debug, Args)]
pub struct CodeIndexBuildArgs {
    /// The source repository to index.
    #[arg(long)]
    pub project: PathBuf,
    /// A staging directory outside the project for the ephemeral Tier 1 workspace.
    #[arg(long)]
    pub staging: PathBuf,
    /// The new bundle directory. It must not already exist.
    #[arg(long)]
    pub bundle: PathBuf,
    /// Absolute path to the pinned Codebase Memory executable.
    #[arg(long)]
    pub executable: PathBuf,
    /// SHA-256 digest of the executable bytes.
    #[arg(long)]
    pub sha256: String,
    /// Stable actor identity recorded in the bundle provenance.
    #[arg(long)]
    pub actor: Option<String>,
    /// Process deadline for the indexing process, in seconds.
    #[arg(long, default_value_t = 120, value_parser = clap::value_parser!(u64).range(1..=300))]
    pub timeout_seconds: u64,
    /// Optional file whose presence cancels the provider call.
    #[arg(long)]
    pub cancel_file: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct CodeIndexQueryArgs {
    /// The source repository whose current bytes must match the bundle manifest.
    #[arg(long)]
    pub project: PathBuf,
    /// A staging directory outside the project for this one query.
    #[arg(long)]
    pub staging: PathBuf,
    /// The immutable bundle produced by `code-index build`.
    #[arg(long)]
    pub bundle: PathBuf,
    /// Absolute path to the pinned Codebase Memory executable.
    #[arg(long)]
    pub executable: PathBuf,
    /// SHA-256 digest of the executable bytes.
    #[arg(long)]
    pub sha256: String,
    /// Stable actor identity for this provider invocation.
    #[arg(long)]
    pub actor: Option<String>,
    /// Process deadline for the query, in seconds.
    #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u64).range(1..=300))]
    pub timeout_seconds: u64,
    /// Optional file whose presence cancels the provider call.
    #[arg(long)]
    pub cancel_file: Option<PathBuf>,
    /// Repository-relative paths sent as one bounded search query.
    #[arg(long = "path", required = true, num_args = 1..)]
    pub paths: Vec<String>,
    /// Maximum number of provider results.
    #[arg(long, default_value_t = 50, value_parser = clap::value_parser!(u32).range(1..=500))]
    pub limit: u32,
}

#[derive(Debug, Subcommand)]
pub enum DevelopmentCommand {
    /// Report the governed memory states, transitions, and the moves policy allows (#220).
    MemoryStatus,
    /// Compile a context capsule (#222/#273's compiler, exposed here).
    CompileContext {
        /// Token budget the compiled capsule must fit within.
        ///
        /// Defaults to zero so the argument-free invocation keeps its existing meaning: with no
        /// required sections the required budget is zero, which fits any budget, so the
        /// degenerate capsule still compiles and the existence-parity guard still passes.
        #[arg(long, default_value_t = 0)]
        budget: usize,
        /// A required context section. Repeatable.
        ///
        /// Required context is never dropped to fit: if it does not fit, the command refuses.
        /// Trimming it would return a capsule, under budget, missing evidence the caller was
        /// required to see.
        #[arg(long = "require")]
        require: Vec<String>,
    },
    /// Propose caller-supplied content for governed memory and report the admission verdict.
    MemoryPropose {
        /// Observation to screen. Omission keeps the legacy admission-only probe; neither
        /// this probe nor explicit CLI content publishes a durable memory record.
        #[arg(long, default_value = "a proposal with no input argument yet")]
        content: String,
        #[arg(long, default_value = "workspace-local")]
        workspace_id: String,
        #[arg(long, default_value = "project-local")]
        project_id: String,
    },
    /// Run one explicit deterministic Dreams shadow and record its advisory result (#72).
    DreamShadow {
        /// Bounded JSON input describing the shadow snapshot.
        #[arg(long)]
        input: PathBuf,
        #[arg(long, default_value = "manual")]
        trigger: String,
        #[arg(long, default_value = "code_finding")]
        category: String,
        #[arg(long, default_value = "dream-run")]
        run_id: String,
        #[arg(long, default_value = "dream-planner")]
        planner_id: String,
        #[arg(long, default_value = "independent-critic")]
        critic_id: String,
        /// Refuse the proposal at the independent critic step.
        #[arg(long)]
        reject: bool,
        /// Optional local event-store directory for the append-only result.
        #[arg(long)]
        events: Option<PathBuf>,
    },
}

#[derive(Debug, Args)]
pub struct McpArgs {
    /// The Public Runtime API's base URL for a direct or legacy port-discovery connection.
    /// Omit with `--discover` to resolve the active project's Runtime automatically.
    /// Loopback-only, fail-closed: userinfo is stripped before host inspection.
    #[arg(long, required_unless_present = "discover")]
    pub url: Option<String>,
    /// File whose first line is the bearer token. Alternative: `GRAPHHELM_API_TOKEN`. The
    /// flag wins; both absent is a refusal naming the two options. The token value itself
    /// NEVER travels via argv.
    #[arg(long = "token-file", conflicts_with = "discover")]
    pub token_file: Option<PathBuf>,
    /// Discover the token and endpoint from a verified Runtime record. With `--url`, keeps the
    /// legacy behavior of following the Runtime on that port. Without `--url`, selects the active
    /// project's Runtime by identity, independent of its port. No live or unique identity match
    /// is a refusal; there is no fallback. `GRAPHHELM_API_TOKEN` is ignored in this mode.
    #[arg(long)]
    pub discover: bool,
    /// Project directory whose Runtime this MCP process is allowed to discover. With
    /// `--discover` and no `--url`, defaults to the process working directory.
    #[arg(long, requires = "discover", conflicts_with = "url")]
    pub project: Option<PathBuf>,
    /// The actor every mutation is attributed to (the serve layer's actor id rules).
    /// OPTIONAL because one `.mcp.json` is shared by every session in a repository, so a
    /// literal here makes every session the same actor (#1058). A non-empty `GRAPHHELM_ACTOR`
    /// wins over this flag (#389), so a lane can sign as itself under the shared registration;
    /// absent from both doors is a refusal, never a default.
    #[arg(long)]
    pub actor: Option<String>,
    /// `agent` (the chat is an agent) or `owner` for an owner-driven chat.
    #[arg(long = "actor-type", default_value = "agent")]
    pub actor_type: String,
    /// The model this session is running, verbatim and opaque (`claude-opus-5`, `gpt-6-astra`).
    /// ABSENT IS ABSENT: no default, and the Runtime never infers one from the route -- a
    /// `claude_subscription` route lets the CLI choose its own model, so a route-derived guess
    /// would be a label the run cannot support (#1054).
    #[arg(long)]
    pub model: Option<String>,
    /// `low`, `medium` or `high`. A CLOSED vocabulary, so a wrong value is refusable here
    /// rather than rendered as a badge nobody can interpret.
    #[arg(long)]
    pub effort: Option<String>,
    /// File holding one per-contribution MCP capability token (#213), JSON, matching
    /// `graphhelm_tool_broker::mcp_capability::McpCapabilityToken`'s wire shape. Opt-in by
    /// PRESENCE, not by `--actor-type`: `--actor-type agent` is the default for ordinary chat
    /// sessions with no contribution to scope, so requiring this flag there would refuse the
    /// common case, not the threat. The party that decides whether an extension contribution's
    /// session gets this flag is whatever harness launches `graphhelm mcp` on the
    /// contribution's behalf -- never the contribution's own declared config, since that would
    /// let a hostile contribution simply omit the flag and keep today's unrestricted access.
    /// When present, requires `--package` (the digest every presented tool call is checked
    /// fresh against); when absent, every tool is reachable exactly as before #213.
    #[arg(long = "capability-token-file")]
    pub capability_token_file: Option<PathBuf>,
    /// The extension package this session's capability token was minted against (required
    /// alongside `--capability-token-file`). Its digest is recomputed fresh on every tool call,
    /// never cached for the session's lifetime -- a package edited mid-session immediately
    /// stales any token minted before the edit (#213 blueprint T2).
    #[arg(long = "package")]
    pub package: Option<PathBuf>,
    /// Append-only JSONL audit trail (required alongside `--capability-token-file`): one
    /// redacted `McpCapabilityAuditRecord` per tool call, allowed or refused. Never call
    /// arguments, never the token's own bytes. Read with `jq` or any line-oriented JSON tool; a
    /// dedicated reader/summarizer command is a named follow-up, not built by #213.
    #[arg(long = "capability-audit-log")]
    pub capability_audit_log: Option<PathBuf>,
    /// #1523, internal: set only by a running `graphhelm mcp` on the child it starts for one
    /// `tools/list` or `tools/call`. The child answers the one request line on its stdin and exits.
    #[arg(long = "one-request", hide = true)]
    pub one_request: bool,
    /// #1523, internal: the router's session nonce, so every child keys its mutations, leases and
    /// `X-GraphHelm-Actor-Session` with the one session identity.
    #[arg(long = "session-nonce", hide = true, requires = "one_request")]
    pub session_nonce: Option<String>,
    /// #1523, internal: the Runtime an earlier child of this session discovered. The child uses it
    /// instead of discovering again.
    #[arg(long = "routed-url", hide = true, requires_all = ["one_request", "routed_token_file"])]
    pub routed_url: Option<String>,
    /// #1523, internal: the discovered agent token's FILE; the token itself never travels in argv.
    #[arg(long = "routed-token-file", hide = true, requires = "routed_url")]
    pub routed_token_file: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct QualityArgs {
    #[command(subcommand)]
    pub command: QualityCommand,
}

#[derive(Debug, Subcommand)]
pub enum QualityCommand {
    /// Runs a registered gate against the pathogen suite; on FULL rejection, stamps
    /// GateCertified onto the stream (what the certified-or-not-at-all precondition reads).
    Certify {
        #[command(flatten)]
        events: EventsArg,
        #[arg(long)]
        execution: Option<String>,
        /// The registered gate id. The registry is closed; an unrecognised id is refused and
        /// the refusal names what IS registered.
        ///
        /// Deliberately does NOT enumerate the gates. clap renders this from a compile-time
        /// literal, so it cannot be derived from the registry and could only be kept in sync by
        /// memory -- in a different file from the check that decides membership, and read by the
        /// operator BEFORE anything runs. The refusal message is the single place that enumerates.
        #[arg(long)]
        gate: String,
    },
}

#[derive(Debug, Args)]
pub struct WakeWaitArgs {
    /// The events directory holding the lease this session armed.
    #[arg(long)]
    pub events: PathBuf,
    /// The execution whose stream carries the lease. Optional when the directory holds one.
    #[arg(long)]
    pub execution: Option<String>,
    /// The session whose OWN lease this waits on. The rendezvous and the deadline both come
    /// from that lease — this surface used to take a rendezvous id and a timeout from the
    /// caller, which made two numbers answer "how long before I give up" with nothing tying
    /// them together.
    #[arg(long = "session-id")]
    pub session_id: String,
}

#[derive(Clone, Debug, Args)]
pub struct ServeArgs {
    /// The events directory the server reads and writes through the shared command layer; the
    /// same directory a co-located `graphhelm execution`/`events` invocation would use. Created
    /// if it does not already exist.
    #[arg(long)]
    pub events: PathBuf,
    /// The address to bind, e.g. `127.0.0.1:8080` or `127.0.0.1:0` for an OS-assigned port.
    /// Refused unless it names a loopback address — the Public Runtime API is never exposed
    /// beyond localhost.
    #[arg(long)]
    pub bind: String,
    /// The MODEL half of the real-executor wiring: `--manifest`, `--broker` and `--route` are
    /// all-or-none (#1066). With them, cognitive nodes (agent, planner, classifier, evaluator)
    /// run on the named route. Without them, cognitive nodes are answered by node fixtures.
    /// Any real half also requires `--keyring`/`--key-id`. Absent entirely, together with the
    /// tool half below, `serve` stays the fixture-only 05a server.
    #[arg(long)]
    pub manifest: Option<PathBuf>,
    /// A route manifest the Studio's Models panel lists and writes (`GET`/`PUT
    /// /v1/gateway/routes`) WITHOUT wiring any executor: cognitive nodes stay on node fixtures
    /// (#585: the journey fixture shows the Add model form this way). `--manifest` names the
    /// manifest itself, so the two are refused together.
    #[arg(long = "gateway-manifest", conflicts_with = "manifest")]
    pub gateway_manifest: Option<PathBuf>,
    /// #1911: the repository URL whose `main` holds the reviewed journey flows. A draft's CLI
    /// steps run without the owner's confirm only when the flow equals its blob on this remote's
    /// `main`, fetched fresh at run start. Absent: every draft's commands wait for review.
    #[arg(long = "reviewed-remote")]
    pub reviewed_remote: Option<String>,
    /// The credential broker directory the model half leases from. See `--manifest`.
    #[arg(long)]
    pub broker: Option<PathBuf>,
    /// The sealed keyring evidence is sealed under; with `--key-id` it is its own all-or-none
    /// pair, usable alone (sealing-only, for `signal`) and REQUIRED with either real half.
    #[arg(long)]
    pub keyring: Option<PathBuf>,
    #[arg(long = "key-id")]
    pub key_id: Option<String>,
    /// Read the sealing key once at start from this owner-only file (64 lowercase hex
    /// characters) instead of `GRAPHHELM_EVENTS_KEY`. Needs `--keyring`; refused together with the
    /// variable. The key stays in this process and is never passed to a child.
    #[arg(long = "events-key-file", requires = "keyring")]
    pub events_key_file: Option<PathBuf>,
    /// The manifest route cognitive nodes run on by default (a request may name another). See
    /// `--manifest`.
    #[arg(long)]
    pub route: Option<String>,
    /// The TOOL half of the real-executor wiring: `--staging` and `--allow-program` are
    /// all-or-none (#1066), and need NO model credential. With them, tool nodes run on the real
    /// tool host: one Tier 1 worktree per execution under this staging directory, kept across
    /// that execution's tool calls and removed when its drive ends; a `commit` node lands
    /// `refs/graphhelm/executions/<execution id>` in the project — a plain ref, never a branch,
    /// never the operator's checkout. Without them, tool nodes are answered by node fixtures.
    #[arg(long)]
    pub staging: Option<PathBuf>,
    /// The deployer's own default workspace root for `start`/`resume`, used whenever a request
    /// omits `"project"` — never required, never part of the real-executor group above. Absent,
    /// an initialised working directory (one holding `.graphhelm/`) is the project (#2360);
    /// otherwise the default is the server's own process working directory. Exists
    /// because neither `start` nor `resume`'s MCP tool schema exposes a `project` field (issue
    /// #82) — an operator confined to the MCP surface has no channel to avoid the default
    /// colliding with `--staging` when the server happens to run from a `--staging` ancestor, so
    /// the deployer must be able to fix the default once, the same way `--staging` itself is
    /// fixed once, rather than every caller needing infrastructure knowledge it was never given.
    /// It also names the project whose identity, documents and journeys the server serves.
    #[arg(long)]
    pub project: Option<PathBuf>,
    /// The agent workspace root (#360) that `GET /v1/workspaces` lists and the owner's
    /// `POST /v1/workspaces/sweep` sweeps. Nothing in a request names a path; without this flag
    /// both routes refuse naming it.
    #[arg(long)]
    pub workspace_root: Option<PathBuf>,
    /// Sweep eligible workspaces every N seconds with --workspace-root (0 disables;
    /// otherwise 60..=86400). Uses the same rules as workspace sweep --apply.
    #[arg(long, default_value_t = 1800)]
    pub workspace_sweep_seconds: u64,
    /// Accelerate the actual sweep loop in integration tests; never in release builds.
    #[cfg(debug_assertions)]
    #[arg(long, hide = true, value_parser = clap::value_parser!(u64).range(1..=1))]
    pub workspace_sweep_test_seconds: Option<u64>,
    /// A build-slot root (#612) whose queue `GET /v1/workspaces/slots` reports; repeatable (for
    /// example `D:/gh` and `D:/gh/b`). Read-only: the Runtime never queues, cancels or reorders.
    #[arg(long = "slot-root")]
    pub slot_roots: Vec<PathBuf>,
    /// The install root `graphhelm update` writes (`<root>/bin/graphhelm` and its
    /// `<root>/.graphhelm-installed-head` stamp; #1523, D-059). When the stamp changes, this
    /// Runtime starts that binary with its own arguments and inherited environment, and hands it
    /// the port and the events lock once it reports ready; a binary that fails to start leaves
    /// this Runtime serving.
    #[arg(long)]
    pub handover_install: Option<PathBuf>,
    /// Stay as a small hidden parent that runs the Runtime as its child with these same
    /// arguments and environment (the keys stay in memory) and starts it again, with backoff,
    /// when it exits unexpectedly. A clean stop does not restart; after a handover the parent
    /// watches the successor. Stopping this parent stops its Runtime (#1962).
    #[arg(long)]
    pub supervise: bool,
    /// #2005: a JSON file that turns on the pipeline autopilot for one run: on a timer and after
    /// every signal it names each open item's broken stage (request unclaimed, author silent,
    /// review unassigned, reviewer silent, BLOCK unanswered, approved not merged) and starts the
    /// agent that fixes it with the file's `launcher` argv (hidden window, bounded, capped, then
    /// escalated to the owner). Off unless given; an invalid file stops `serve` from starting.
    #[arg(long)]
    pub autopilot: Option<PathBuf>,
    /// Run the customs sweep automatically every N seconds, journalling each one as
    /// `SweepCaller::Tick`.
    ///
    /// OFF UNLESS ASKED FOR, and that default is a safety property rather than caution. A tick is
    /// a BACKGROUND WRITER: it appends to the same streams operators are mutating, so with it on
    /// by default every existing caller that compares two head sequences across a request pair
    /// would start seeing a third append it never made. `--sweep-interval` makes the writer a
    /// deployment decision, and makes the tick testable without arming it for everyone.
    #[arg(long = "sweep-interval", value_parser = clap::value_parser!(u64).range(1..))]
    pub sweep_interval: Option<u64>,
    /// Append every request and the exact bytes served to this file, as JSON lines.
    ///
    /// Off unless asked for: the recorded bodies carry the operator's own execution data, so
    /// recording is a deliberate act rather than a default. The file is written OUTSIDE the
    /// event store on purpose - a surface that wrote into the execution stream in order to
    /// observe it would advance `headSequence` without advancing `lastEventAt`, and head
    /// movement would stop implying progress.
    #[arg(long = "read-audit")]
    pub read_audit: Option<PathBuf>,
    /// #1148: refuse a `task.*` record authenticated by the shared agent session token, so only a
    /// lane's own credential (`graphhelm tasks credential`) can sign one. Off by default: the
    /// owner flips it after minting one credential per lane, so no record is lost in between.
    #[arg(long = "require-lane-credential")]
    pub require_lane_credential: bool,
    /// #1328: refuse any host path a request names (`file`, `fixtures`, `manifest`, `evidenceOut`,
    /// `project`, and synthesize's and probe's paths) that resolves outside the allowed roots
    /// (`--project` and every `--path-root`). Off by default: lanes post paths from
    /// worktrees outside the project, so the owner turns it on with their roots after a restart,
    /// the same way `--require-lane-credential` is flipped.
    #[arg(long = "confine-paths")]
    pub confine_paths: bool,
    /// #1328: a directory a request path may also resolve under while `--confine-paths` is on,
    /// beside `--project`; repeatable (for example `D:/gh` and `D:/gh/b`).
    #[arg(long = "path-root")]
    pub path_roots: Vec<PathBuf>,
    /// The bare program name a `tests` tool node runs, resolved on the child's PATH (see
    /// `--path-prepend`). Host configuration, never caller input.
    #[arg(long = "tests-runner", default_value = "cargo")]
    pub tests_runner: String,
    /// Repeatable; the other half of the `--staging` pair (#583, #1066). There is no default: the
    /// set of programs an execution may spawn is declared per run, so the journal records a choice
    /// rather than an inheritance. The tests runner is host configuration (`--tests-runner`) and
    /// is not listed here.
    #[arg(long = "allow-program")]
    pub allow_program: Vec<String>,
    /// Repeatable; directories joined ahead of the child's inherited PATH.
    #[arg(long = "path-prepend")]
    pub path_prepend: Vec<PathBuf>,
}

#[derive(Debug, Args)]
pub struct ExecutionArgs {
    #[command(subcommand)]
    pub command: ExecutionCommand,
}

#[derive(Debug, Subcommand)]
pub enum ExecutionCommand {
    /// Publishes a graph, starts an execution and drives it to quiescence.
    Start {
        #[arg(long)]
        file: PathBuf,
        #[command(flatten)]
        events: EventsArg,
        #[arg(long)]
        fixtures: Option<PathBuf>,
        /// `autopilot`, `supervised`, or `manual` — D-022's three levels of GRAPH-MUTATION
        /// autonomy, and nothing else. `autopilot` lets the Governor accept its own proposed
        /// mutations; `supervised` holds a proposal until the owner approves it — something is
        /// WAITING for you; `manual` rejects every proposal outright — nothing is queued,
        /// nothing waits, the owner changes the graph by other means. It does NOT hold dispatch:
        /// a `Ready` node runs identically in every mode (`core/runtime/src/driver.rs` never
        /// reads this value) — to hold dispatch, use `execution pause`, not a stricter mode.
        /// (#89: this flag previously had no help text at all, and D-022's own "Manual Graph"
        /// wording — the qualifier that carries this scope — is absent from every other
        /// operator-visible surface too.)
        #[arg(long)]
        mode: String,
        #[arg(long)]
        execution: Option<String>,
        /// Publish the graph and record `execution_started` WITHOUT entering the drive loop, so
        /// every node stays `Draft` until an explicit `execution resume` (#90).
        ///
        /// `resume` WORKS on the result, which is the half that makes this sentence a promise
        /// rather than a description: the hold is recorded as `ExecutionPaused`, because
        /// `resume_preconditions` gates on `simulation_status == Paused` and would otherwise
        /// answer `NotPaused` to every held execution.
        ///
        /// WHERE `Draft` LIVES, since the reply does not show it: `node_states` holds only nodes
        /// that have ALREADY changed state, so a node still to be dispatched is ABSENT, and the
        /// driver reads that absence as `Draft` (`.get(node).copied().unwrap_or(NodeState::Draft)`
        /// -- core/execution/src/attention.rs). A held execution therefore reports
        /// `nodeStateCounts.draft` as 0 with both nodes staged. That is the projection's
        /// documented encoding for every execution before its first dispatch, not something this
        /// flag introduces.
        ///
        /// This is the axis `mode` is NOT: `mode` governs graph-MUTATION autonomy and the driver
        /// never reads it, so before this flag the only way to stage work without running it was
        /// to start (which dispatches) and then pause -- a reaction racing the driver rather than
        /// a precondition. Holding dispatch and holding mutation stay orthogonal, which is the
        /// reasoning #79 was closed on.
        #[arg(long)]
        held: bool,
        /// Sealing keyring for a governed genesis snapshot.
        #[arg(long)]
        keyring: Option<PathBuf>,
        #[arg(long = "key-id")]
        key_id: Option<String>,
    },
    /// Lists the execution streams the event store holds: one summary row per stream, ordered
    /// by execution id, sliced by `--after` (exclusive) and `--limit`.
    ///
    /// The same answer `GET /v1/executions` replies with. It exists so a client never has to
    /// scrape the human monitor page to discover which executions are present.
    List {
        #[command(flatten)]
        events: EventsArg,
        /// Exclusive cursor: the last execution id the caller already read.
        #[arg(long)]
        after: Option<String>,
        /// Page size, 1..=100. Defaults to 20. A larger value is refused, never clamped.
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Replays a stream and reports the execution's current state — the operator's triage view.
    Status {
        #[command(flatten)]
        events: EventsArg,
        #[arg(long)]
        execution: Option<String>,
        /// Also writes the monitor page as a frozen, self-contained HTML snapshot (no
        /// refresh tag) to this path — the incident artifact and the live page are the same
        /// renderer. The JSON envelope still prints to stdout.
        #[arg(long)]
        html: Option<PathBuf>,
        /// #134: the execution's ACTIVE graph -- the latest version published on its stream, or
        /// the graph it started from when nothing was published (the CLI's own streams). With it,
        /// the reply carries `dispatch` (`ready` to dispatch, `gated` behind unmet predecessors,
        /// `gatedNodes`) derived from the same predicate the driver uses; without it `dispatch` is
        /// null and `dispatchUnavailable` says why. Any other graph, the start graph included once
        /// a newer one was published, is refused.
        #[arg(long)]
        file: Option<PathBuf>,
        /// #1149: also fold the execution's `task.*` records into `tasks`, the same projection
        /// `GET /v1/executions/{id}/tasks` and the MCP tool `tasks` serve. Needs `--execution`
        /// and the sealing keyring (`--keyring`, `--key-id`) that opens the envelopes.
        #[arg(
            long,
            requires = "execution",
            requires = "keyring",
            requires = "key_id"
        )]
        tasks: bool,
        /// #1449: with `--tasks`, the whole fold (every record, slice and route of the run's
        /// history) instead of the open board `--tasks` answers by default.
        #[arg(long, requires = "tasks")]
        full_tasks: bool,
        #[arg(long)]
        keyring: Option<PathBuf>,
        #[arg(long)]
        key_id: Option<String>,
    },
    /// Replays a stream and reports the resume briefing: what the execution is for, every
    /// decision with its actor in order, the work done, what is pending, and the next step.
    /// Derived from the store alone; the first thing to read when picking up a run another
    /// session or harness drove.
    Briefing {
        #[command(flatten)]
        events: EventsArg,
        #[arg(long)]
        execution: Option<String>,
        /// With `--key-id`: open the newest `keel.plan` record and carry it as `plan` (#382).
        #[arg(long, requires = "key_id")]
        keyring: Option<PathBuf>,
        #[arg(long, requires = "keyring")]
        key_id: Option<String>,
    },
    /// Admits a Graph Signal envelope and reports the governance verdict for the mode in
    /// force.
    ///
    /// Its evidence is written to a file YOU name (`--evidence-out`), not to the encrypted
    /// evidence store: a signal envelope has none of the content slots that pipeline seals.
    /// Encrypted externalization for signals is still unbuilt.
    //
    // NOTE, deliberately a code comment and NOT a doc comment: everything above this line is
    // printed by `--help`, and this paragraph is for whoever edits the file.
    //
    // The previous help text called that gap "Milestone 05 work" while other commands in this
    // same binary announced themselves as 05g and M06 — both shipped. A newcomer probe read
    // the contradiction and stopped trusting the help output entirely, which was the correct
    // response: internal milestone numbers date instantly and say nothing to a reader outside
    // the project.
    //
    // Writing this as `///` is how the first version of this fix leaked the project's own
    // history back into the surface it was cleaning, one paragraph after removing it.
    Signal {
        #[command(flatten)]
        events: EventsArg,
        #[arg(long)]
        execution: Option<String>,
        #[arg(long)]
        signal: PathBuf,
        #[arg(long = "evidence-out")]
        evidence_out: PathBuf,
        /// REQUIRED, with `--key-id`. Sealed keyring directory; the 32-byte key arrives out of
        /// band via `GRAPHHELM_EVENTS_KEY`.
        ///
        /// Have no keyring? Create an empty directory, then run
        /// `gateway keyring init --keyring <dir> --key-id <id>` with `GRAPHHELM_EVENTS_KEY` set —
        /// that command does not create the directory. Then pass both here.
        // ^ THE LINES ABOVE ARE `--help` TEXT. clap turns a doc comment on a field into what the
        // operator reads, so everything a maintainer needs and an operator does not belongs below
        // this line, as an ordinary comment (#1002, Codex P2: the rationale had become the help,
        // and `signal --help` answered an operator with "#135 was filed as …").
        //
        // WHY `Option` FOR A REQUIRED PAIR: so THIS crate produces the refusal instead of clap.
        // clap can say which arguments are missing and cannot say what to do about it, and that
        // sentence is the whole point of #135. The behaviour is unchanged — `sealing()` rejects
        // `(None, None)` exactly as the parser used to.
        //
        // THE COST, stated because it is real: the usage line now shows these inside `[OPTIONS]`
        // rather than as required, so clap's own metadata is looser than the contract. The help
        // text carries the requirement instead. `required = true` would restore the metadata and
        // take the message back to clap's, which is the thing being repaired.
        //
        // #135 was filed as "a keyless store cannot record a signal at all". Measured, that is not
        // a capability gap: `gateway keyring init` mints exactly the keyring this command opens —
        // same provider, same environment variable, same 32 bytes — and the signal then records,
        // sealed, on a store created without one. The operator was blocked by not knowing that
        // command. An earlier version made the pair genuinely optional behind `--unsealed`; it
        // reversed the rule in the real-executor plan
        // ("refusing to run without a keyring rather than silently skipping the seal") to solve a
        // problem that already had a compliant answer, and was withdrawn.
        #[arg(long)]
        keyring: Option<PathBuf>,
        /// REQUIRED, with `--keyring`. The key id inside that keyring.
        #[arg(long = "key-id")]
        key_id: Option<String>,
        /// A PNG, JPEG or WebP image (at most 8 MiB) sealed as Confidential evidence with the
        /// signal. Repeatable, up to 4; the type is read from the file's bytes.
        #[arg(long = "attach")]
        attach: Vec<PathBuf>,
    },
    /// Record what a node delivered and why, with project-relative file and journey references.
    /// Claims are agent-reported; this command does not verify filesystem changes.
    Delivery {
        #[command(flatten)]
        events: EventsArg,
        #[arg(long)]
        execution: String,
        #[arg(long)]
        node: String,
        #[arg(long)]
        delivery: PathBuf,
        /// Main project filesystem directory; execution stream scope remains fixed.
        #[arg(long = "project-directory")]
        project: PathBuf,
        #[arg(long)]
        keyring: PathBuf,
        #[arg(long = "key-id")]
        key_id: String,
        /// Record the calling agent's identity. Omit for an owner-entered report.
        #[arg(long = "actor-id")]
        actor_id: Option<String>,
    },
    /// Read a delivery's referenced text document from the explicitly selected main project.
    DocumentRead {
        #[command(flatten)]
        events: EventsArg,
        #[arg(long)]
        execution: String,
        /// Main project filesystem directory; execution stream scope remains fixed.
        #[arg(long = "project-directory")]
        project: PathBuf,
        #[arg(long = "evidence-id")]
        evidence_id: String,
        #[arg(long)]
        index: usize,
        #[arg(long)]
        keyring: PathBuf,
        #[arg(long = "key-id")]
        key_id: String,
    },
    /// Save an owner edit to the main project and record the change notice.
    DocumentSave {
        #[command(flatten)]
        events: EventsArg,
        #[arg(long)]
        execution: String,
        /// Main project filesystem directory; execution stream scope remains fixed.
        #[arg(long = "project-directory")]
        project: PathBuf,
        #[arg(long)]
        edit: PathBuf,
        #[arg(long)]
        keyring: PathBuf,
        #[arg(long = "key-id")]
        key_id: String,
    },
    /// The owner approves a `Ghost` or `Blocked` node, readying it. Does not auto-drive: nothing
    /// auto-starts out of a manual intervention (D-020); run `resume` to continue.
    Approve {
        #[command(flatten)]
        events: EventsArg,
        #[arg(long)]
        execution: Option<String>,
        #[arg(long)]
        node: String,
        /// Sealed keyring used to recover the exact proposal and authoring snapshot.
        #[arg(long)]
        keyring: Option<PathBuf>,
        /// Key id inside `keyring`.
        #[arg(long = "key-id")]
        key_id: Option<String>,
        /// Agent actor id to assign after the owner approval is committed.
        #[arg(long = "actor-id")]
        actor_id: Option<String>,
        /// Full sha256 digest of the sealed proposal under review.
        #[arg(long = "proposal-digest")]
        proposal_digest: Option<String>,
        /// Exact sealed draft identifier reviewed by the owner.
        #[arg(long = "draft-id")]
        draft_id: Option<String>,
    },
    /// Assigns an approved ghost node to an agent by its authenticated actor id.
    Assign {
        #[command(flatten)]
        events: EventsArg,
        #[arg(long)]
        execution: Option<String>,
        #[arg(long)]
        node: String,
        #[arg(long = "actor-id")]
        actor_id: String,
    },
    /// Declares how long one node may stay silent before it needs you, valid from now
    /// forward. Use it when `execution status` answers `unknown` for a node: the answer names
    /// this command as its remedy.
    ///
    /// Earlier versions of this text explained the finding that produced the command instead
    /// of what the command does. A newcomer probe read it and concluded the project had an
    /// audience of two people, which was fair.
    ///
    /// Answers with the RECOMPUTED verdict, never a bare ok -- a write that says "done" forces
    /// a second read, and between them two surfaces can disagree about whether the operator
    /// may sleep.
    AmendBudget {
        #[command(flatten)]
        events: EventsArg,
        #[arg(long)]
        execution: Option<String>,
        #[arg(long)]
        node: String,
        /// The bound the OPERATOR decides. Nothing suggests a value: a default here would
        /// turn "absent means unknown" into "absent means 300s" through the back door.
        #[arg(long)]
        seconds: u64,
        /// The frontier this was computed against, from the verdict that asked for it. An
        /// amendment the store cannot place is refused, never guessed.
        #[arg(long)]
        at: u64,
    },
    /// Holds every edge-eligible node, refusing unless the aggregate status is unset or
    /// `Running`.
    ///
    /// `--file` supplies the graph this execution started from. With it, the hold is the
    /// driver's edge-eligible set, upstream of capacity planning. Without it, pause falls back
    /// to bare state and reports `heldNodesGated: false` rather than making an edge claim. The
    /// flag is optional because the graph is not stored on the CLI's own execution streams.
    Pause {
        #[arg(long)]
        file: Option<PathBuf>,
        #[command(flatten)]
        events: EventsArg,
        #[arg(long)]
        execution: Option<String>,
    },
    /// Recovers any crashed node, gates on the resume preconditions, then re-dispatches exactly
    /// the nodes the pause held and drives to quiescence again. `--file` names the graph the
    /// execution started with — the driver has no other source of the spec to drive against.
    Resume {
        #[arg(long)]
        file: Option<PathBuf>,
        #[command(flatten)]
        events: EventsArg,
        #[arg(long)]
        fixtures: Option<PathBuf>,
        #[arg(long)]
        execution: Option<String>,
        /// Recover the graph from the authenticated persisted authoring snapshot.
        #[arg(long)]
        keyring: Option<PathBuf>,
        #[arg(long = "key-id")]
        key_id: Option<String>,
    },
    /// Evaluates the stream's customs stages and journals the result: one `sweep_performed`, plus
    /// one `overdue_exception` for every episode found lapsed, appended together.
    ///
    /// A sweep that finds nothing STILL writes its record. Without it, "no exceptions" and "no
    /// sweep ever ran" are the same absence in the log.
    ///
    /// `--as-of` asks about a past instant and defaults to now. THE FUTURE IS REFUSED: a
    /// future-dated answer is indistinguishable from a real one in the journal, while permanently
    /// spending the episodes it touches -- the honest sweep arriving later would find nothing left
    /// to raise.
    Sweep {
        #[command(flatten)]
        events: EventsArg,
        #[arg(long)]
        execution: Option<String>,
        #[arg(long = "as-of")]
        as_of: Option<String>,
    },
    /// Claim that a `waiting_input` node's external work is done, presenting evidence. Testimony
    /// only: nothing is released until `execution clear` countersigns. A claim the pipeline
    /// cannot accept is journaled as `completion_refused` with its registry code.
    Claim {
        /// The graph this execution started from — checked against the recorded hash, and the
        /// source of the node's declared `completion.customs.proofKinds`.
        #[arg(long)]
        file: PathBuf,
        #[command(flatten)]
        events: EventsArg,
        #[arg(long)]
        execution: Option<String>,
        #[arg(long)]
        node: String,
        /// The envelope sequence of the exact open wait this answers. Absent: the node's open wait.
        #[arg(long = "wait-seq")]
        wait_seq: Option<u64>,
        /// A JSON array of `{"kind","contentHash","size"}` — the wire shape of `ClaimEvidence`.
        #[arg(long)]
        evidence: PathBuf,
        /// Who asserts the completion. Absent: the owner actor this command runs as.
        #[arg(long)]
        asserter: Option<String>,
        /// `operator_attested` (default) or `machine_verified`.
        #[arg(long, default_value = "operator_attested")]
        mode: String,
    },
    /// Countersign a claim by machine replay: present the digest of the evidence bundle you hold.
    /// A matching digest clears the node and drives its dependents; a mismatch is journaled as a
    /// rejection and drives nothing.
    Clear {
        #[arg(long)]
        file: PathBuf,
        #[command(flatten)]
        events: EventsArg,
        #[arg(long)]
        fixtures: Option<PathBuf>,
        #[arg(long)]
        execution: Option<String>,
        #[arg(long = "claim-seq")]
        claim_seq: u64,
        /// `sha256:<64 hex>` — the bundle digest computed elsewhere. Exactly one of this and
        /// `--evidence`.
        #[arg(long = "manifest-hash", conflicts_with = "evidence")]
        manifest_hash: Option<String>,
        /// The bundle itself (same JSON shape as `claim --evidence`); its digest is computed here.
        #[arg(long, conflicts_with = "manifest_hash")]
        evidence: Option<PathBuf>,
        /// Only `machine_replay` exists today; `countersign` is refused and names the decision that
        /// will supply it.
        #[arg(long, default_value = "machine_replay")]
        verifier: String,
    },
    /// Cancels every non-terminal node and completes the execution as `Cancelled`. Refuses when
    /// the execution is already terminal.
    Cancel {
        #[command(flatten)]
        events: EventsArg,
        #[arg(long)]
        execution: Option<String>,
    },
}

#[derive(Debug, Args)]
pub struct ToolArgs {
    #[command(subcommand)]
    pub command: ToolCommand,
}

#[derive(Debug, Subcommand)]
pub enum ToolCommand {
    /// Explicit one-shot Codebase Memory index construction and retrieval.
    CodeIndex(CodeIndexArgs),
    /// One authorized tool call, end to end: authorize -> route by tier -> execute -> record.
    Invoke {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        staging: PathBuf,
        /// Repeatable; directories the workspace must never overlap (keyring, broker, events).
        #[arg(long = "protected")]
        protected: Vec<PathBuf>,
        /// The ToolCall as JSON (checked deserialization: unknown fields refused).
        #[arg(long)]
        request: PathBuf,
        #[arg(long)]
        actor: String,
        /// Repeatable; builds the lease: repository.read, repository.write, shell.execute,
        /// tests.execute.
        #[arg(long = "capability")]
        capabilities: Vec<String>,
        /// Repeatable; the lease's shell program allowlist (bare names).
        #[arg(long = "allow-program")]
        allow_programs: Vec<String>,
        #[arg(long = "tests-runner", default_value = "cargo")]
        tests_runner: String,
        /// REQUIRED on every invoke (checked as GHCLI012, not by the parser, so the refusal
        /// speaks the envelope): captured stream bytes are written here as files.
        #[arg(long = "capture-out")]
        capture_out: Option<PathBuf>,
        /// Debug only: skip workspace cleanup and report what was kept.
        #[arg(long = "keep-workspace")]
        keep_workspace: bool,
    },
}

#[derive(Debug, Args)]
pub struct GatewayArgs {
    #[command(subcommand)]
    pub command: GatewayCommand,
}

#[derive(Debug, Subcommand)]
pub enum GatewayCommand {
    /// Validates a route manifest and reports every route it declares.
    Routes {
        #[arg(long)]
        manifest: PathBuf,
    },
    /// Quota-free health probe (§18) for one route: a `direct_api` route proves its credential
    /// leases from the broker; a `native_runtime` route proves its CLI spawns and exits cleanly on
    /// `--version`. Never places a real model call and never prints a credential value.
    Probe {
        #[arg(long)]
        manifest: PathBuf,
        #[arg(long)]
        route: String,
        #[arg(long)]
        broker: Option<PathBuf>,
        #[arg(long)]
        keyring: Option<PathBuf>,
        #[arg(long = "key-id")]
        key_id: Option<String>,
    },
    /// Writes one `direct_api` route into a manifest (#1171): the edit `setup` cannot do, and the
    /// CLI half of `PUT /v1/gateway/routes`. Never touches a credential value, and never rewrites
    /// a `native_runtime` route.
    Route(RouteArgs),
    /// Manages BYOK credentials held in the broker.
    Credential(CredentialArgs),
    /// Manages the sealing keyring itself, independently of any credential.
    Keyring(KeyringArgs),
    /// One command that wires a model provider into a project `init` provisioned (#1139): adds
    /// the provider's `direct_api` route to `<project>/.graphhelm/manifest.json`, reads the API
    /// key ONCE (hidden prompt on a terminal, one line on a pipe; never an argument), stores it in
    /// the Credential Broker under the keyring `init` made, probes the route, and prints the next
    /// commands. The key never appears in output, logs, or any file outside the sealed broker.
    Setup(SetupArgs),
}

/// The providers `gateway setup` knows how to wire; each pins the defaults `--route-id`,
/// `--model` and `--base-url` may override.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum SetupProvider {
    /// TypeSafe's System One judge (`https://api.typesafe.ai`, model `jev-latest`, route `judge`).
    Typesafe,
    /// Anthropic's Messages API (`https://api.anthropic.com`, route `anthropic`; `--model` required).
    Anthropic,
    /// OpenAI's API (`https://api.openai.com`, route `openai`; `--model` required).
    Openai,
}

#[derive(Debug, Args)]
pub struct SetupArgs {
    #[arg(long, value_enum)]
    pub provider: SetupProvider,
    /// The project `init` provisioned. Defaults to the current directory; must exist.
    #[arg(long)]
    pub project: Option<PathBuf>,
    /// The route id written into the manifest; the provider's default when absent.
    #[arg(long = "route-id")]
    pub route_id: Option<String>,
    /// The model the route names. Defaulted for `typesafe` only; the other providers publish no
    /// single model this command could pin, so it must be given.
    #[arg(long)]
    pub model: Option<String>,
    /// The route's `baseUrl` (`https://…`, or `http://` to loopback); the provider's when absent.
    #[arg(long = "base-url")]
    pub base_url: Option<String>,
    /// Replace an existing route with the same id. Without it a second run is refused and the
    /// manifest is left untouched.
    #[arg(long)]
    pub replace: bool,
    /// The sealing key's id inside the keyring, as given to `init`.
    #[arg(long = "key-id", default_value = "studio")]
    pub key_id: String,
}

#[derive(Debug, Args)]
pub struct RouteArgs {
    #[command(subcommand)]
    pub command: RouteCommand,
}

#[derive(Debug, Subcommand)]
pub enum RouteCommand {
    /// Adds or replaces one `direct_api` route in the manifest. The whole document is validated
    /// before anything is written, and the write is a temporary file renamed into place, because
    /// `serve` re-reads the manifest on every request that resolves a route.
    Set {
        #[arg(long)]
        manifest: PathBuf,
        /// The route id callers will name (`--route`, `"route"` in a request body). Unique within
        /// the manifest: an id already present is refused unless `--replace` is given.
        #[arg(long)]
        id: String,
        /// The WIRE FORMAT the adapter selects on, not the vendor: `anthropic`, `openai` or
        /// `typesafe` today. A DeepSeek endpoint is an `openai` route with its own base URL.
        #[arg(long)]
        provider: String,
        /// `https://…`, or `http://` to a loopback address. No trailing slash.
        #[arg(long = "base-url")]
        base_url: String,
        #[arg(long)]
        model: String,
        /// The broker reference holding this route's key. Absent: `secret_<id>`, which cannot
        /// collide the way a provider-keyed name does when two vendors share one wire format.
        #[arg(long = "credential-ref")]
        credential_ref: Option<String>,
        /// Write the route disabled. A disabled route is listed and refused at dispatch, which is
        /// how an operator parks a provider without deleting what it took to configure.
        #[arg(long)]
        disabled: bool,
        /// Replace an existing route with this id. Without it, an existing id is refused and the
        /// manifest is left byte-identical.
        #[arg(long)]
        replace: bool,
        /// A delegation tier the route serves (`small`, `standard`, `large`); repeat for several.
        /// Absent on a replace: the replaced route's tiers are kept (ADR-041).
        #[arg(long = "tier", conflicts_with = "no_tiers")]
        tiers: Vec<String>,
        /// Write the route with no tiers, clearing any a replaced route declared.
        #[arg(long = "no-tiers")]
        no_tiers: bool,
        /// The provider's documented input context window in tokens (ADR-042), which bounds
        /// subagent session reuse on this route. `0` clears it. Absent on a replace: the replaced
        /// route's window is kept.
        #[arg(long = "context-window-tokens")]
        context_window_tokens: Option<u64>,
    },
}

#[derive(Debug, Args)]
pub struct KeyringArgs {
    #[command(subcommand)]
    pub command: KeyringCommand,
}

#[derive(Debug, Subcommand)]
pub enum KeyringCommand {
    /// Creates the sealing key a Runtime needs to seal evidence, and nothing else.
    ///
    /// This key encrypts evidence held on this machine. It is not a model credential, is never
    /// sent anywhere, and grants access to nothing outside this keyring.
    ///
    /// It exists because until now the ONLY way to put a key in a keyring was
    /// `gateway credential set`, which stores a BYOK model credential and reads a secret from
    /// stdin. A Runtime that seals a message needs the key and does not need a credential, so an
    /// operator who wanted only the message path had to invent an API key to get past the setup.
    Init {
        #[arg(long)]
        keyring: PathBuf,
        #[arg(long = "key-id")]
        key_id: String,
    },
}

#[derive(Debug, Args)]
pub struct CredentialArgs {
    #[command(subcommand)]
    pub command: CredentialCommand,
}

#[derive(Debug, Subcommand)]
pub enum CredentialCommand {
    /// Stores a credential. The value is read from stdin — one trimmed line — and is never
    /// accepted as an argument.
    Set {
        #[arg(long)]
        broker: PathBuf,
        #[arg(long)]
        keyring: PathBuf,
        #[arg(long = "key-id")]
        key_id: String,
        #[arg(long = "ref")]
        reference: String,
        #[arg(long)]
        provider: String,
        #[arg(long = "usable-by")]
        usable_by: String,
    },
    /// Revokes a credential. A revoked credential can never be leased again, including after the
    /// broker is reopened.
    Remove {
        #[arg(long)]
        broker: PathBuf,
        #[arg(long)]
        keyring: PathBuf,
        #[arg(long = "key-id")]
        key_id: String,
        #[arg(long = "ref")]
        reference: String,
    },
}

#[derive(Debug, Args)]
pub struct EventsArgs {
    #[command(subcommand)]
    pub command: EventsCommand,
}

#[derive(Debug, Subcommand)]
pub enum EventsCommand {
    /// Verifies a repository's format and, when a range is supplied, its hash chain.
    Verify {
        #[arg(long)]
        repository: Option<PathBuf>,
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(long)]
        workspace: Option<String>,
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        execution: Option<String>,
        #[arg(long)]
        stream: Option<String>,
        #[arg(long)]
        start: Option<u64>,
        #[arg(long = "max-events")]
        max_events: Option<u32>,
    },
    /// Rebuilds a disposable projection generation from retained canonical history.
    Rebuild {
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(long)]
        workspace: Option<String>,
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        execution: Option<String>,
        #[arg(long)]
        stream: Option<String>,
        #[arg(long)]
        generation: Option<u64>,
        #[arg(long = "page-size")]
        page_size: Option<u32>,
    },
    /// Writes a new backup archive. An existing target is never overwritten.
    ///
    /// `--repository` backs up a local filesystem store; `--config` backs up the configured
    /// Postgres database. They are mutually exclusive.
    Backup {
        #[arg(long)]
        repository: Option<PathBuf>,
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(long)]
        output: PathBuf,
    },
    /// Restores an archive into an empty target.
    ///
    /// With `--config`, the destination is the database named by the configuration's `adminUrl`,
    /// which is why no target flag is taken in that mode: the operator refuses to proceed unless
    /// that database is fresh. With `--repository`, the destination IS that path — a local store
    /// has no configuration naming it, so the flag that selects the mode also names the target.
    Restore {
        #[arg(long)]
        repository: Option<PathBuf>,
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(long)]
        archive: PathBuf,
    },
}

#[derive(Debug, Args)]
pub struct SchemaArgs {
    #[command(subcommand)]
    pub command: SchemaCommand,
}

#[derive(Debug, Subcommand)]
pub enum SchemaCommand {
    Catalog {
        #[arg(long)]
        catalog: PathBuf,
    },
    Check {
        #[arg(long)]
        baseline: PathBuf,
        #[arg(long)]
        candidate: PathBuf,
    },
    Migrate {
        #[arg(long)]
        catalog: PathBuf,
        #[arg(long)]
        migration: PathBuf,
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    Conformance {
        #[arg(long)]
        catalog: PathBuf,
        #[arg(long)]
        fixtures: PathBuf,
    },
    Digest {
        #[arg(long)]
        file: PathBuf,
    },
    View {
        #[arg(long)]
        catalog: PathBuf,
        #[arg(long)]
        schema: String,
    },
}

#[derive(Debug, Args)]
pub struct GraphArgs {
    #[command(subcommand)]
    pub command: GraphCommand,
}

#[derive(Debug, Subcommand)]
pub enum GraphCommand {
    Validate {
        file: PathBuf,
    },
    Lint {
        file: PathBuf,
    },
    Hash {
        file: PathBuf,
    },
    /// Reports a graph file's shape - entrypoints, nodes, edges - plus the semantic hash that
    /// says WHICH graph it is.
    ///
    /// The hash is the load-bearing field: an execution's log records the graph's hash and never
    /// its topology, so a caller that wants to draw a run's graph compares this hash against the
    /// `graphHash` in that run's `execution_started` event before believing the edges belong to
    /// it. Nodes carry identity only - no objectives, agents or completion controls.
    Topology {
        file: PathBuf,
    },
    Simulate {
        file: PathBuf,
        #[command(flatten)]
        events: EventsArg,
        #[arg(long)]
        fixtures: Option<PathBuf>,
    },
    Draft(DraftArgs),
    Replay {
        #[command(flatten)]
        events: EventsArg,
        #[arg(long)]
        workspace: Option<String>,
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        execution: Option<String>,
        #[arg(long)]
        stream: Option<String>,
    },
    /// Compiles a goal into a graph document through a model (#107): one draft, a bounded
    /// repair loop, the same validation chain an authored graph takes, and `completion.customs`
    /// stamped on every node that can park. Writes the document to `--out` and never publishes
    /// or starts it: the file enters the system through `execution start --file` like any other.
    ///
    /// The model is either the recorded door (`--fixture`, keyless) or a gateway route
    /// (`--manifest --route`, with `--broker --keyring --key-id` for a `direct_api` route);
    /// exactly one of the two.
    /// Boxed: the flag set is the widest of the family (#1123 added four), and clap implements
    /// `Args` for `Box<T>`, so the enum stays the size of its other variants.
    Synthesize(Box<SynthesizeArgs>),
}

/// The flags of `graph synthesize`; see the variant's doc for the two model doors.
#[derive(Debug, Args)]
pub struct SynthesizeArgs {
    #[arg(long)]
    pub goal: String,
    /// Where the document is written. Must end in `.json` and must not exist yet.
    #[arg(long)]
    pub out: PathBuf,
    /// `autopilot`, `supervised` or `manual`; the profile's default (`supervised`) when
    /// absent.
    #[arg(long)]
    pub mode: Option<String>,
    #[arg(long = "max-nodes")]
    pub max_nodes: Option<usize>,
    /// Repeatable; the programs a synthesized shell call may name. There is no default: a
    /// draft naming any other program is refused, and the architect never widens the list.
    #[arg(long = "allow-program")]
    pub allow_programs: Vec<String>,
    /// A `{"replies": {"<prompt sha256>": "<text>"}}` recording (`core/architect/fixtures`).
    #[arg(long)]
    pub fixture: Option<PathBuf>,
    #[arg(long)]
    pub manifest: Option<PathBuf>,
    #[arg(long)]
    pub route: Option<String>,
    #[arg(long)]
    pub broker: Option<PathBuf>,
    #[arg(long)]
    pub keyring: Option<PathBuf>,
    #[arg(long = "key-id")]
    pub key_id: Option<String>,
    /// The judge door over a gateway route: a `direct_api` route whose provider is
    /// `typesafe`, named in `--manifest` and leased through `--broker --keyring --key-id`
    /// like `--route`. Exclusive with `--judge-fixture`; no judge means today's road.
    #[arg(
        long = "judge-route",
        requires = "manifest",
        conflicts_with = "judge_fixture"
    )]
    pub judge_route: Option<String>,
    /// The recorded judge door: a `{"answers": {"<request sha256>": <reply>}}` recording
    /// (`core/architect/fixtures/judge`).
    #[arg(long = "judge-fixture")]
    pub judge_fixture: Option<PathBuf>,
    /// How many drafts to ask for and rank, 1..=3; more than one needs a judge.
    #[arg(long)]
    pub drafts: Option<u8>,
    /// A directory of graph templates (`<id>.yaml` beside `<id>.template.json`) the judge
    /// may choose to reuse or adapt; read only when a judge is named.
    #[arg(long)]
    pub library: Option<PathBuf>,
    /// `design` puts a design step and a blind critic step in front of the draft, the way the
    /// task plan's `critic` says (#467); `none` or absent is the draft alone.
    #[arg(long)]
    pub critic: Option<String>,
    /// The task's plan, as `graphhelm --json keel plan` prints it (#467). Without `--critic`,
    /// the plan's own `critic` decides whether the design is graded first; `--critic` wins.
    #[arg(long)]
    pub plan: Option<PathBuf>,
    /// The run this graph is built for (#561). Without `--critic` and `--plan`, the run's own
    /// newest trusted `keel.plan` record decides, read from `--events` with `--keyring --key-id`.
    #[arg(long, requires_all = ["events", "keyring", "key_id"])]
    pub execution: Option<String>,
    /// The events directory `--execution` lives in.
    #[arg(long, requires = "execution")]
    pub events: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct DraftArgs {
    #[command(subcommand)]
    pub command: DraftCommand,
}

#[derive(Debug, Subcommand)]
pub enum DraftCommand {
    Apply {
        base_file: PathBuf,
        draft_file: PathBuf,
        #[arg(long)]
        actor: String,
        #[command(flatten)]
        events: EventsArg,
    },
}

#[derive(Debug, Args)]
pub struct WorkspaceArgs {
    #[command(subcommand)]
    pub command: WorkspaceCommand,
}

#[derive(Debug, Subcommand)]
pub enum WorkspaceCommand {
    /// Create `<root>/<lane>/<task>/` with a git worktree (`wt`) and `target`, `tmp` and `logs`
    /// directories, record the claim, and print the environment to use.
    Claim(WorkspaceClaimArgs),
    /// Declare the task done: records the worktree's HEAD. Deletes nothing.
    Release(WorkspaceTaskArgs),
    /// Every recorded workspace with its state, size and live git facts. Read-only.
    List(WorkspaceListArgs),
    /// Remove released workspaces that are clean and still at the released commit, ignored files
    /// included. A dry run unless `--apply`. Never touches a path the ledger did not create,
    /// never follows a link, and keeps any workspace whose worktree contains one.
    Sweep(WorkspaceSweepArgs),
    /// Remove one worktree or directory without ever following a link (#1663). A linked git
    /// worktree is stopped, unlinked, its uncommitted work saved, unregistered and deleted; any
    /// other directory has its links unlinked and is deleted. Use it instead of `rm -rf` or
    /// `git worktree remove --force`, which follow junctions. Exit 3 when it could not finish.
    Remove(WorkspaceRemoveArgs),
    /// Run one command under the root's build slot: one at a time, in arrival order, with
    /// `CARGO_BUILD_JOBS` and the current worktree's own `CARGO_TARGET_DIR=<cwd>/target`. A waiter
    /// that dies loses its place by itself (its ticket's OS lock is released). The command's exit
    /// code is ours.
    Slot(WorkspaceSlotArgs),
}

#[derive(Debug, Args)]
pub struct WorkspaceClaimArgs {
    #[arg(long)]
    pub root: PathBuf,
    #[arg(long)]
    pub lane: String,
    #[arg(long)]
    pub task: String,
    /// The git repository the worktree is added to.
    #[arg(long)]
    pub repo: PathBuf,
    /// The commit-ish the new branch starts from. Defaults to `origin/main`.
    #[arg(long)]
    pub base: Option<String>,
    /// The branch to create. Defaults to `issue-<task>-<lane>`.
    #[arg(long)]
    pub branch: Option<String>,
}

#[derive(Debug, Args)]
pub struct WorkspaceTaskArgs {
    #[arg(long)]
    pub root: PathBuf,
    #[arg(long)]
    pub lane: String,
    #[arg(long)]
    pub task: String,
}

#[derive(Debug, Args)]
pub struct WorkspaceListArgs {
    #[arg(long)]
    pub root: PathBuf,
    /// Include regular-file bytes for workspaces, recorded build targets and lane totals.
    #[arg(long)]
    pub sizes: bool,
}

#[derive(Debug, Args)]
pub struct WorkspaceRootArgs {
    #[arg(long)]
    pub root: PathBuf,
}

#[derive(Debug, Args)]
pub struct WorkspaceRemoveArgs {
    /// The worktree or directory to delete.
    pub path: PathBuf,
    /// A repository whose registered worktrees a plain directory must not contain.
    #[arg(long)]
    pub repo: Option<PathBuf>,
    /// A worktree's uncommitted work is saved under `<leftovers>/<directory name>/` first.
    #[arg(long, default_value = "D:/_merge-leftovers")]
    pub leftovers: PathBuf,
}

#[derive(Debug, Args)]
pub struct WorkspaceSweepArgs {
    /// The claim ledger root swept for released workspaces. Not used with `--merged-branch`.
    #[arg(
        long,
        required_unless_present_any = ["merged_branch", "all"],
        conflicts_with_all = ["merged_branch", "all"]
    )]
    pub root: Option<PathBuf>,
    /// Remove what the dry run lists. Without it nothing is changed.
    #[arg(long)]
    pub apply: bool,
    /// Merge cleanup (#1456): remove every worktree of this merged branch, the review checkouts
    /// detached at `--head`, the `--target` directories and the local branch, in one call.
    #[arg(long, requires = "repo", conflicts_with = "all")]
    pub merged_branch: Option<String>,
    /// Machine cleanup (#1578): every registered worktree of `--repo` and every build cache under
    /// the slot and target roots that is merged/closed (or clean, pushed and idle) and not held
    /// by a live process; then `git worktree prune`. Locked worktrees are skipped and reported.
    #[arg(long)]
    pub all: bool,
    /// A root whose build caches `--all` sweeps (repeatable). Defaults to the machine's slot and
    /// target roots (D:/gh, D:/gh/b, D:/gh/c, D:/gh/sub, D:/ghb, D:/ghc, D:/ghopt, C:/ghc, C:/gh,
    /// C:/w/a, C:/w/b, C:/w/c, C:/w/d).
    #[arg(long = "sweep-root", requires = "all")]
    pub sweep_roots: Vec<PathBuf>,
    /// A JSON file `{"<branch>": "MERGED" | "CLOSED" | "OPEN"}` for `--all`. Without it the
    /// states are read once with `gh pr list --state all`; content already in origin/main counts
    /// as merged either way.
    #[arg(long, requires = "all")]
    pub pr_states: Option<PathBuf>,
    /// `--all`: a pushed, unmerged worktree or a build cache untouched this many hours is idle.
    #[arg(long, default_value_t = 24, requires = "all")]
    pub idle_hours: u64,
    /// The repository whose worktrees are listed (any of its worktrees, or the main checkout).
    /// With `--all` it defaults to the current directory.
    #[arg(long)]
    pub repo: Option<PathBuf>,
    /// The merged PR number; names the leftovers folder. Defaults to the branch name.
    #[arg(long, requires = "merged_branch")]
    pub pr: Option<u64>,
    /// The reviewed head sha: detached review checkouts at it are removed too.
    #[arg(long, requires = "merged_branch")]
    pub head: Option<String>,
    /// A per-PR build directory to delete (repeatable). Links are removed, never followed.
    #[arg(long = "target", requires = "merged_branch")]
    pub targets: Vec<PathBuf>,
    /// A lane's single reused review worktree (repeatable): kept, and its checkout of the PR
    /// is moved off to `--base` instead of being removed. Its shared target is never named here.
    #[arg(long = "keep-worktree", requires = "merged_branch")]
    pub keep_worktrees: Vec<PathBuf>,
    /// Where a kept worktree is detached to.
    #[arg(long, default_value = "origin/main", requires = "merged_branch")]
    pub base: String,
    /// Uncommitted work found in a worktree is saved under `<leftovers>/<PR>/` before removal.
    #[arg(long, default_value = "D:/_merge-leftovers")]
    pub leftovers: PathBuf,
}

#[derive(Debug, Args)]
#[command(args_conflicts_with_subcommands = true, subcommand_negates_reqs = true)]
pub struct WorkspaceSlotArgs {
    /// `status`: who holds the slot and who waits (#540). Without it, run a command.
    #[command(subcommand)]
    pub action: Option<WorkspaceSlotAction>,
    #[arg(long, required = true)]
    pub root: Option<PathBuf>,
    #[arg(long, required = true)]
    pub lane: Option<String>,
    /// What this build is for, shown to the other waiters (e.g. `pr405-review`).
    #[arg(long, default_value = "build")]
    pub label: String,
    #[arg(long, default_value_t = 12)]
    pub jobs: u32,
    /// Before the command, `cargo clean -p` every package of the current cargo workspace out of
    /// the target in use. Third-party crates stay. Refuses if the clean cannot run or fails.
    #[arg(long)]
    pub clean_workspace: bool,
    /// Build in `<root>/target-shared` instead of the worktree's own target. UNSAFE for tests:
    /// cargo treats another worktree's path-dependency artifacts as fresh, so a run can test bytes
    /// it did not build (#361). Opt-in only, for builds whose result does not vouch for a tree.
    #[arg(long)]
    pub shared_target: bool,
    /// Use the PR-scoped target below the workspace root; the existing slot still serializes builds.
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    pub pr: Option<u32>,
    /// Full pinned commit for --pr; it must match HEAD both before waiting and after admission.
    #[arg(long, requires = "pr")]
    pub pr_head: Option<String>,
    /// Give up after this many minutes of waiting (fractions allowed). Without it a waiter waits
    /// as long as it takes (#540). A waiter that gives up keeps its place for 30 minutes: the
    /// same lane and label queueing again within that time are served where they first arrived.
    #[arg(long)]
    pub max_wait: Option<f64>,
    /// Go next after the current holder, ahead of every other waiter; never preempts the holder.
    /// Only for a lane listed in `<root>/.graphhelm-workspaces/slot-priority-lanes` (one lane per
    /// line, written by the owner); any other lane is refused and its command never runs (#540).
    #[arg(long)]
    pub priority: bool,
    /// What this build is for (#1470). A waiting `review` or `merge` job is admitted before every
    /// waiting `implement` job, whatever the arrival order; it never preempts the holder, and an
    /// owner `--priority` waiter still goes first.
    #[arg(long, value_enum, default_value_t = SlotStage::Implement)]
    pub stage: SlotStage,
    /// The command and its arguments, after `--`.
    #[arg(last = true, required = true)]
    pub command: Vec<String>,
}

/// The delivery step a build-slot job serves (#1470): review and merge are served first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, clap::ValueEnum)]
pub enum SlotStage {
    #[default]
    Implement,
    Review,
    Merge,
}

impl SlotStage {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Implement => "implement",
            Self::Review => "review",
            Self::Merge => "merge",
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum WorkspaceSlotAction {
    /// Who holds the build slot (lane, label, for how long) and who waits, in order, with their
    /// wait. Read-only apart from removing a dead waiter's ticket.
    Status(WorkspaceRootArgs),
}
