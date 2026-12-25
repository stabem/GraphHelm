//! `journey open` / `journey act` / `journey close` (#398, journey-first spec §5): an approved
//! flow opened live at one step. The walk replays the replay cache's resolved locators of every
//! edge before the step in a visible browser, with no model, through the same supervisor pieces
//! and driver as `journey replay` (`journey_replay.rs`). The browser then stays open, addressed
//! by a session id, until `journey close` or the replay run budget ends.
//!
//! Shape: `journey open` spawns this binary as a long-lived session host (`--live-host`, with a
//! start handshake like the replay worker). The host walks, records the step's `phase: live`
//! capture when recording is requested, prints ONE envelope line, then serves loopback requests
//! authenticated by a per-session secret file. `act`/`close` are short clients of that host.
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use graphhelm_protocols::Diagnostic;
use serde_json::{Value, json};

use super::journey_replay::{
    Driver, Failure, OP_BUDGET, RUN_BUDGET, Result, SURVIVABLE, TemporaryOutput, failure,
    ignored_query, load_cache, observe, observer_ready, preflight, record, safe_directory,
    safe_environment, safe_node, url_matches,
};
use crate::args::{
    JourneyActArgs, JourneyCloseArgs, JourneyOpenArgs, JourneyReplayArgs, JourneySessionsArgs,
    JourneyWatchArgs,
};
use crate::output::{CommandOutput, Outcome};

const OPEN: &str = "journey.open";
const ACT: &str = "journey.act";
const CLOSE: &str = "journey.close";
const WATCH: &str = "journey.watch";
/// The slowest pace a watch accepts; slower would not finish inside the run budget.
const MAX_PACE_MS: u64 = 10_000;
const HANDSHAKE: &[u8] = b"{\"protocol\":\"graphhelm-live-host/1\",\"start\":true}\n";
const SESSIONS: &str = ".graphhelm/journey-sessions";
const FRAME: usize = 64 * 1024;
/// How long the approval gate waits for git to print the committed launcher.
const GATE_GIT_DEADLINE: Duration = Duration::from_secs(5);
/// Accessible names an act on a live session may not target unless the approved flow contains
/// that act on an edge leaving the current screen (journey-explore design §11).
const DESTRUCTIVE: [&str; 6] = ["delete", "remove", "pay", "purchase", "transfer", "send"];
/// The deny-list word a watch will not act on for a DRAFT's act (#515), if any. A draft is written
/// by agents and approved by nobody, so watching it must not delete, pay or send. Kinds that
/// commit nothing (typing into a field, waiting, inspecting) are never guarded: `wait_for "Order
/// sent"` only looks. `drop` is matched as a whole word, because as a substring it is every
/// "Dropdown".
pub(crate) fn would_destroy(act: &Value) -> Option<&'static str> {
    if matches!(
        act["kind"].as_str(),
        Some("enter_text" | "wait_for" | "inspect")
    ) {
        return None;
    }
    // #2837: a page tool is the page's own code with the page's privileges: nothing here can say it
    // only reads, so it is guarded like any act that may commit something. The owner's `safe` mark
    // or an app the run started itself lets it play, as for a click on "Delete".
    if act["kind"] == "tool" {
        return Some("call");
    }
    // #927: a request that is not a read mutates, whatever its path says; an unknown method too.
    if act["kind"] == "http"
        && !matches!(
            act["role"]
                .as_str()
                .unwrap_or_default()
                .to_ascii_uppercase()
                .as_str(),
            "GET" | "HEAD" | "OPTIONS"
        )
    {
        return Some("http_mutation");
    }
    let lower = act["name"].as_str().unwrap_or_default().to_lowercase();
    if act["kind"] == "cli"
        && let Some(word) = lower
            .split(|c: char| !c.is_alphanumeric())
            .find_map(|word| ["rm", "push", "drop"].into_iter().find(|w| *w == word))
    {
        return Some(word);
    }
    DESTRUCTIVE
        .iter()
        .copied()
        .find(|word| lower.contains(word))
        .or_else(|| {
            lower
                .split(|c: char| !c.is_alphanumeric())
                .any(|word| word == "drop")
                .then_some("drop")
        })
}

const ACT_KINDS: [&str; 7] = [
    "activate",
    "submit",
    "enter_text",
    "navigate",
    "wait_for",
    "inspect",
    "tool",
];

fn report(command: &'static str, data: Value, failed: Option<Failure>) -> Outcome {
    let Some((code, path, exit_code)) = failed else {
        return Outcome::success(command, data);
    };
    let message = match code {
        "replay.observer_missing" | "driver.observer_missing" => {
            "OBSERVER_MISSING: run setup --install-observer playwright in this project, then retry with a runnable Node/Playwright/Chromium observer"
        }
        "replay.observer_stale" => {
            "OBSERVER_STALE: this project's observer copy differs from the one this graphhelm ships; run setup --install-observer playwright in this project to refresh it, then retry"
        }
        "replay.cache_missing" => {
            "open needs the replay cache of this approved flow; run `graphhelm journey replay <id>` first"
        }
        "live.host_exited" => {
            "the session host exited before reporting; data.hostExitCode is its exit status"
        }
        "live.step_unreachable" => "no path of this flow (or the named path) reaches the step",
        "live.session_gone" => {
            "no live session answers; it closed or its run budget ended. Open it again"
        }
        "live.act_refused_destructive" => {
            "a destructive-looking act is refused on a live session unless the approved flow has it on an edge leaving the current screen"
        }
        "watch.app_down" => {
            "the app under test does not answer on the flow's base, and the project declares no launcher (.graphhelm/journey-fixture.json); start it, then watch again"
        }
        "watch.launcher_invalid" => {
            "the project's launcher (.graphhelm/journey-fixture.json) is not a graphhelm-journey-fixture/1 file naming a script inside the project"
        }
        "watch.launch_failed" => {
            "the project's launcher did not bring the app under test up on the flow's base in time"
        }
        "watch.port_busy" => {
            "the launcher found a port it needs already in use (its name is in the launch log); free that port or choose another, then watch again"
        }
        "watch.state_not_seeded" => {
            "the project's launcher did not confirm the flow's state (GRAPHHELM_JOURNEY_STATE) in <dir>/.graphhelm/state, so that state is not observed"
        }
        "watch.pace_invalid" => "paceMs must be between 0 and 10000",
        "watch.pace_too_slow" => {
            "this path's acts at this pace would wait longer than half the run budget; choose a shorter paceMs"
        }
        "watch.budget_exceeded" => {
            "the play reached the run budget before its last act; the app it launched has been stopped"
        }
        "watch.path_unknown" => "the flow has no path with that name",
        "watch.act_skipped_destructive" => {
            "this draft's next act looks destructive, so the watch did not perform it and stopped there (data.skipped); it is played only on the app the project's launcher starts, or once the flow is approved"
        }
        "live.recording_incomplete" => {
            "supply all of --events, --execution, --keyring and --key-id, or none"
        }
        c if c.starts_with("drift.") => {
            "the walk stopped at the broken edge; the browser stays open there"
        }
        "driver.expectation_failed" => {
            "the step was reached but its expectations do not hold; the browser stays open"
        }
        _ => "the live session refused or could not observe this request",
    };
    Outcome {
        output: CommandOutput {
            ok: false,
            command,
            data: Some(data),
            diagnostics: vec![Diagnostic::error(code, message, path, "graphhelm")],
        },
        exit_code,
    }
}

fn valid_session(id: &str) -> bool {
    id.len() <= 64
        && id.starts_with("live-")
        && id[5..]
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && id.len() > 5
}

fn equal(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn project_of(project: Option<&Path>) -> Result<PathBuf> {
    project
        .unwrap_or(Path::new("."))
        .canonicalize()
        .map_err(|_| failure("replay.project_invalid", "/project", 3))
}

fn replay_args(args: &JourneyOpenArgs, project: &Path) -> JourneyReplayArgs {
    JourneyReplayArgs {
        id: args.id.clone(),
        project: Some(project.to_path_buf()),
        record: crate::args::OptionalRecordArgs {
            events: args.record.events.clone(),
            execution: args.record.execution.clone(),
            keyring: args.record.keyring.clone(),
            key_id: args.record.key_id.clone(),
        },
        allow_origin: args.allow_origin.clone(),
        replay_worker: false,
        viewport: None,
        viewport_limited: false,
        heal: false,
        model: Default::default(),
        allow_act: Vec::new(),
    }
}

/// The open arguments a `journey watch` plays with: no step (the path's last screen), no
/// recording, paced.
pub(crate) fn watch_args(args: &JourneyWatchArgs) -> JourneyOpenArgs {
    JourneyOpenArgs {
        id: args.id.clone(),
        step: String::new(),
        path: args.path.clone(),
        project: args.project.clone(),
        record: crate::args::OptionalRecordArgs {
            events: None,
            execution: None,
            keyring: None,
            key_id: None,
        },
        allow_origin: args.allow_origin.clone(),
        live_host: false,
        watch: true,
        pace_ms: args.pace_ms,
        window: args.window,
    }
}

/// `journey watch` from the CLI: play the flow in a visible browser (see `JourneyCommand::Watch`).
pub(super) fn watch(args: &JourneyWatchArgs) -> Outcome {
    open_with(&watch_args(args))
}

/// `journey open` from the CLI. The Runtime's route calls [`open_in_runtime`] instead.
pub(super) fn open(args: &JourneyOpenArgs) -> Outcome {
    open_with(args)
}

/// The Runtime's `POST /v1/journeys/{contractId}/open` (#416 review): runs exactly the CLI
/// `journey open` as a child with its own explicit pipes, so the session host is spawned by a
/// process whose std handles are those pipes, never by the Runtime itself. A host spawned
/// straight from a Runtime started under MSYS `nohup` inherited that Runtime's std handles and
/// died before its first line; the CLI path never did. The Runtime's own handles are untouched.
pub(super) fn open_in_runtime(args: &JourneyOpenArgs) -> Outcome {
    let data = json!({"flowId":args.id,"step":args.step,"sessionId":null});
    let Ok(executable) = std::env::current_exe() else {
        return report(OPEN, data, Some(failure("live.host_invalid", "/host", 3)));
    };
    let mut command = graphhelm_process::command(executable);
    if args.watch {
        command
            .args(["--json", "journey", "watch", &args.id])
            .args(["--pace-ms", &args.pace_ms.to_string()]);
    } else {
        command.args(["--json", "journey", "open", &args.id, "--step", &args.step]);
    }
    command
        .arg("--project")
        .arg(args.project.as_deref().unwrap_or(Path::new(".")))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(path) = &args.path {
        command.args(["--path", path]);
    }
    for origin in &args.allow_origin {
        command.args(["--allow-origin", origin]);
    }
    if let (Some(events), Some(execution), Some(keyring), Some(key_id)) = (
        &args.record.events,
        &args.record.execution,
        &args.record.keyring,
        &args.record.key_id,
    ) {
        command
            .arg("--events")
            .arg(events)
            .args(["--execution", execution])
            .arg("--keyring")
            .arg(keyring)
            .args(["--key-id", key_id]);
    }
    safe_environment(&mut command, args.record.events.is_some());
    for (key, value) in std::env::vars_os()
        .filter(|(key, _)| key.to_string_lossy().starts_with("GRAPHHELM_SECRET_"))
    {
        command.env(key, value);
    }
    let Ok(child) = command.spawn() else {
        return report(OPEN, data, Some(failure("live.host_invalid", "/host", 3)));
    };
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    let Ok(Ok(output)) = rx.recv_timeout(caller_wait(args) + Duration::from_secs(5)) else {
        return report(OPEN, data, Some(failure("live.timeout", "/host", 1)));
    };
    let Ok(envelope) = serde_json::from_slice::<Value>(&output.stdout) else {
        return report(OPEN, data, Some(failure("live.host_invalid", "/host", 1)));
    };
    let diagnostics: Vec<Diagnostic> =
        serde_json::from_value(envelope["diagnostics"].clone()).unwrap_or_default();
    Outcome {
        output: CommandOutput {
            ok: envelope["ok"] == true,
            command: if args.watch { WATCH } else { OPEN },
            data: Some(envelope["data"].clone()),
            diagnostics,
        },
        exit_code: output.status.code().unwrap_or(1),
    }
}

fn open_with(args: &JourneyOpenArgs) -> Outcome {
    let command = if args.watch { WATCH } else { OPEN };
    let mut data = json!({"flowId":args.id,"step":args.step,"path":null,"sessionId":null,"state":"unobserved","at":null,"headed":true,"modelCalls":0,"liveCaptureSignalId":null});
    if args.watch {
        data["mode"] = "watch".into();
        data["proof"] = false.into();
        data["step"] = Value::Null;
    }
    if !graphhelm_execution::valid_journey_id(&args.id) {
        return report(command, data, Some(failure("replay.id_invalid", "/id", 3)));
    }
    if args.watch && args.pace_ms > MAX_PACE_MS {
        return report(
            command,
            data,
            Some(failure("watch.pace_invalid", "/paceMs", 3)),
        );
    }
    if !(args.watch && args.step.is_empty()) && !graphhelm_execution::valid_journey_id(&args.step)
        || args
            .path
            .as_deref()
            .is_some_and(|p| !graphhelm_execution::valid_journey_id(p))
    {
        return report(
            command,
            data,
            Some(failure("replay.id_invalid", "/step", 3)),
        );
    }
    let bundle = [
        args.record.events.is_some(),
        args.record.execution.is_some(),
        args.record.keyring.is_some(),
        args.record.key_id.is_some(),
    ];
    if bundle.iter().any(|v| *v) && !bundle.iter().all(|v| *v) {
        return report(
            OPEN,
            data,
            Some(failure("live.recording_incomplete", "/recording", 3)),
        );
    }
    if args.live_host {
        host(args, data);
    }
    spawn_host(args, data)
}

/// The caller half: start the host, hand it the start frame, return its first envelope line.
/// A CLI caller exits right after the host's first line, while the host lives on. On Windows a
/// child inherits every inheritable handle, so the host would hold the CALLER's stdout open and
/// whoever waits for its EOF would wait for the whole session. Mark this process's own std
/// handles non-inheritable first; the host's stdio is set explicitly below.
fn detach_std_handles() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{
            HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation,
        };
        use windows_sys::Win32::System::Console::{
            GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
        };
        for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            // SAFETY: GetStdHandle has no preconditions; SetHandleInformation only clears the
            // inherit flag of this process's own std handle, checked non-null and valid.
            unsafe {
                let handle = GetStdHandle(which);
                if !handle.is_null() && handle != INVALID_HANDLE_VALUE {
                    SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0);
                }
            }
        }
    }
}

fn spawn_host(args: &JourneyOpenArgs, data: Value) -> Outcome {
    detach_std_handles();
    let Ok(executable) = std::env::current_exe() else {
        return report(OPEN, data, Some(failure("live.host_invalid", "/host", 3)));
    };
    let mut command = graphhelm_process::command(executable);
    command
        .args([
            "--json",
            "journey",
            "open",
            &args.id,
            "--step",
            &args.step,
            "--live-host",
        ])
        .args(if args.watch {
            vec![
                "--watch".to_owned(),
                "--pace-ms".to_owned(),
                args.pace_ms.to_string(),
            ]
        } else {
            Vec::new()
        })
        .args(if args.window {
            vec!["--window"]
        } else {
            Vec::new()
        })
        .arg("--project")
        .arg(args.project.as_deref().unwrap_or(Path::new(".")))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(path) = &args.path {
        command.args(["--path", path]);
    }
    for origin in &args.allow_origin {
        command.args(["--allow-origin", origin]);
    }
    if let (Some(events), Some(execution), Some(keyring), Some(key_id)) = (
        &args.record.events,
        &args.record.execution,
        &args.record.keyring,
        &args.record.key_id,
    ) {
        command
            .arg("--events")
            .arg(events)
            .args(["--execution", execution])
            .arg("--keyring")
            .arg(keyring)
            .args(["--key-id", key_id]);
    }
    safe_environment(&mut command, args.record.events.is_some());
    command.env("GRAPHHELM_LIVE_HOST", "1");
    for (key, value) in std::env::vars_os()
        .filter(|(key, _)| key.to_string_lossy().starts_with("GRAPHHELM_SECRET_"))
    {
        command.env(key, value);
    }
    let Ok(mut child) = command.spawn() else {
        return report(OPEN, data, Some(failure("live.host_invalid", "/host", 3)));
    };
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    if stdin
        .write_all(HANDSHAKE)
        .and_then(|()| stdin.flush())
        .is_err()
    {
        let _ = child.kill();
        return report(OPEN, data, Some(failure("live.host_invalid", "/host", 1)));
    }
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut line = Vec::new();
        let read = BufReader::new(stdout)
            .take(4 * FRAME as u64)
            .read_until(b'\n', &mut line);
        let _ = tx.send(read.map(|_| line));
    });
    let line = match rx.recv_timeout(caller_wait(args)) {
        Ok(Ok(line)) if !line.is_empty() => line,
        // An empty first line is the host's stdout closing: it exited before its envelope.
        // Name its exit status, so nobody has to bisect a bare timeout (#416 review).
        Ok(_) => {
            let status = (0..50)
                .find_map(|_| match child.try_wait() {
                    Ok(Some(status)) => Some(status.code()),
                    _ => {
                        std::thread::sleep(Duration::from_millis(20));
                        None
                    }
                })
                .flatten();
            let _ = child.kill();
            let _ = child.wait();
            let mut data = data;
            data["hostExitCode"] = status.map_or(Value::Null, Value::from);
            return report(OPEN, data, Some(failure("live.host_exited", "/host", 1)));
        }
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            return report(OPEN, data, Some(failure("live.timeout", "/host", 1)));
        }
    };
    // The host keeps running with the browser open; its handles are released, not killed.
    drop(stdin);
    std::mem::forget(child);
    let Ok(output) = serde_json::from_slice::<Value>(&line) else {
        return report(OPEN, data, Some(failure("live.host_invalid", "/host", 1)));
    };
    let diagnostics: Vec<Diagnostic> =
        serde_json::from_value(output["diagnostics"].clone()).unwrap_or_default();
    let ok = output["ok"] == true;
    let exit_code = output["exitCode"]
        .as_i64()
        .unwrap_or(if ok { 0 } else { 1 }) as i32;
    Outcome {
        output: CommandOutput {
            ok,
            command: if args.watch { WATCH } else { OPEN },
            data: Some(output["data"].clone()),
            diagnostics,
        },
        exit_code,
    }
}

struct Session {
    record: Value,
    id: String,
    project: PathBuf,
    flow: Value,
    base: String,
    contract: String,
    visited: Vec<String>,
    current: Option<String>,
    driver: Driver,
    _output: TemporaryOutput,
    recording: Option<JourneyReplayArgs>,
    token: Vec<u8>,
    listener: TcpListener,
    deadline: Instant,
    /// The app under test this watch started (and stops when the host ends), if it had to.
    launched: Option<Launched>,
}

/// The host half. Never returns: it prints its one envelope line, serves, and exits.
fn host(args: &JourneyOpenArgs, mut data: Value) -> ! {
    let emit = |outcome: Outcome| -> ! {
        let mut line = serde_json::to_value(&outcome.output).unwrap_or(Value::Null);
        line["exitCode"] = outcome.exit_code.into();
        let mut stdout = std::io::stdout().lock();
        let _ = stdout.write_all(line.to_string().as_bytes());
        let _ = stdout.write_all(b"\n");
        let _ = stdout.flush();
        std::process::exit(outcome.exit_code);
    };
    let mut start = Vec::new();
    if std::env::var_os("GRAPHHELM_LIVE_HOST").is_none()
        || std::io::stdin()
            .lock()
            .take(HANDSHAKE.len() as u64 + 1)
            .read_until(b'\n', &mut start)
            .is_err()
        || start != HANDSHAKE
    {
        emit(report(
            OPEN,
            data,
            Some(failure("live.host_invalid", "/host", 3)),
        ));
    }
    let command = if args.watch { WATCH } else { OPEN };
    let (mut session, outcome) = match walk(args, &mut data) {
        Ok(walked) => walked,
        Err(failed) => {
            // A watch that failed before the host could serve leaves no record behind.
            let dir = project_of(args.project.as_deref())
                .map(|p| p.join(SESSIONS))
                .ok();
            if args.watch
                && let (Some(dir), Some(id)) = (dir, data["sessionId"].as_str())
            {
                let _ = std::fs::remove_file(dir.join(format!("{id}.json")));
            }
            emit(report(command, data, Some(failed)))
        }
    };
    // One envelope line, then the host serves. Nothing else is ever written to stdout.
    {
        let mut line =
            serde_json::to_value(&report(command, data, outcome).output).unwrap_or(Value::Null);
        let exit = if line["ok"] == true { 0 } else { 1 };
        line["exitCode"] = exit.into();
        let mut stdout = std::io::stdout().lock();
        let _ = stdout.write_all(line.to_string().as_bytes());
        let _ = stdout.write_all(b"\n");
        let _ = stdout.flush();
    }
    serve(&mut session);
    let dir = session.project.join(SESSIONS);
    let _ = std::fs::remove_file(dir.join(format!("{}.json", session.id)));
    let _ = std::fs::remove_file(dir.join(format!("{}.token", session.id)));
    let _ = session.driver.close();
    if let Some(launched) = session.launched.take() {
        launched.stop();
    }
    std::process::exit(0);
}

fn drift_code(code: &str) -> &'static str {
    match code {
        "driver.locator_missing" => "drift.locator_missing",
        "driver.locator_ambiguous" => "drift.locator_ambiguous",
        "driver.expectation_failed" => "drift.expectation_failed",
        "driver.action_failed" => "drift.action_failed",
        "driver.timeout" => "drift.timeout",
        _ => "drift.wrong_screen",
    }
}

fn survivable(code: &str) -> bool {
    SURVIVABLE.contains(&code) || code == "replay.wrong_screen"
}

/// Walks to the step. `Ok` means a session exists (the browser is open); its second element is
/// the step's failure, if any: the step's expectations, or the drift that stopped the walk.
/// With recording, the step is captured `phase: live` on `pass` AND on `fail` (a live look at
/// the step even when its expectations do not hold); a drift stopped before the step, so it
/// records nothing.
fn walk(args: &JourneyOpenArgs, data: &mut Value) -> Result<(Session, Option<Failure>)> {
    let project = project_of(args.project.as_deref())?;
    safe_directory(&project.join(".graphhelm"), false)?;
    safe_directory(&project.join(".graphhelm/journeys"), false)?;
    let file = project
        .join(".graphhelm/journeys")
        .join(format!("{}.journey.yaml", args.id));
    if !safe_node(&file) {
        return Err(failure("replay.flow_invalid", "/flow", 2));
    }
    let read = if args.watch {
        super::journey_flow::read_for_watch(&file, &project)
    } else {
        super::journey_flow::read_for_replay(&file, &project)
    };
    let flow = read.map_err(|findings| {
        let finding = findings.into_iter().find(|f| !f.is_warning()).unwrap();
        failure(finding.code, finding.pointer, 2)
    })?;
    let edges: BTreeMap<String, Value> = flow["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|edge| (edge["id"].as_str().unwrap().to_owned(), edge.clone()))
        .collect();
    let screens: BTreeMap<String, Value> = flow["screens"]
        .as_array()
        .unwrap()
        .iter()
        .map(|screen| (screen["id"].as_str().unwrap().to_owned(), screen.clone()))
        .collect();
    let mut paths: Vec<_> = flow["paths"].as_object().unwrap().iter().collect();
    paths.sort_by(|(a, _), (b, _)| (a.as_str() != "main", a).cmp(&(b.as_str() != "main", b)));
    let visited_of = |path_edges: &Value| -> Vec<String> {
        let ids = path_edges.as_array().unwrap();
        let first = edges[ids[0].as_str().unwrap()]["from"].as_str().unwrap();
        std::iter::once(first.to_owned())
            .chain(ids.iter().map(|id| {
                edges[id.as_str().unwrap()]["to"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            }))
            .collect()
    };
    let (name, path_edges) = paths
        .into_iter()
        .filter(|(name, _)| args.path.as_deref().is_none_or(|p| p == name.as_str()))
        .find(|(_, path_edges)| args.watch || visited_of(path_edges).contains(&args.step))
        .ok_or_else(|| {
            if args.watch {
                failure("watch.path_unknown", "/path", 2)
            } else {
                failure("live.step_unreachable", "/step", 2)
            }
        })?;
    let visited = visited_of(path_edges);
    // A watch plays the whole path; an open stops at its step.
    let step = if args.watch {
        visited.last().unwrap().clone()
    } else {
        args.step.clone()
    };
    let target = visited.iter().position(|s| *s == step).unwrap();
    data["step"] = step.clone().into();
    if args.watch {
        let acts: u64 = path_edges
            .as_array()
            .unwrap()
            .iter()
            .map(|id| {
                edges[id.as_str().unwrap()]["acts"]
                    .as_array()
                    .unwrap()
                    .len() as u64
            })
            .sum();
        // Half the run budget for waiting leaves the other half for the browser's own work.
        if acts.saturating_mul(args.pace_ms) > RUN_BUDGET.as_millis() as u64 / 2 {
            return Err(failure("watch.pace_too_slow", "/paceMs", 3));
        }
    }
    // #515: the acts of a DRAFT this watch will not perform, named before any browser starts. An
    // approved flow carries its owner's approval of every act (a stale approval never reaches
    // here: `read_for_watch` refuses it), so it is played whole.
    let mut guarded: Vec<Value> = Vec::new();
    if args.watch {
        if !super::journey_flow::flow_is_approved(&flow) {
            for id in path_edges.as_array().unwrap() {
                let id = id.as_str().unwrap();
                // #518: the owner marked this edge safe, and it is still the edge that was
                // marked (same app, screens, URL and acts), so its acts are played. A mark the
                // edge outgrew is void and the guard applies as if it were not there.
                if super::journey_flow::edge_marked_safe_by_owner(&flow, &edges[id], &project) {
                    continue;
                }
                for (act_index, act) in edges[id]["acts"].as_array().unwrap().iter().enumerate() {
                    if let Some(word) = would_destroy(act) {
                        guarded.push(json!({"edge":id,"actIndex":act_index,"kind":act["kind"],
                            "role":act["role"],"name":act["name"],"would":word}));
                    }
                }
            }
        }
        data["guarded"] = guarded.clone().into();
    }
    data["path"] = name.as_str().into();
    let contract = if name == "main" {
        args.id.clone()
    } else {
        format!("{}.{}", args.id, name)
    };

    // An open is deterministic only through a current cache: absent or void, refuse. A watch
    // plays the flow's own role/name acts, so a draft that was never replayed can be watched.
    let cache = if args.watch {
        // #585: a flow that declares its viewport is watched at that size.
        json!({"viewport":super::journey_replay::declared_browser(&flow, json!({"width":WATCH_WIDTH,"height":WATCH_HEIGHT})).0,"edges":{}})
    } else {
        let cache_file = project
            .join(".graphhelm/journey-cache")
            .join(format!("{}.json", args.id));
        let cache = load_cache(&cache_file, &flow)?
            .ok_or_else(|| failure("replay.cache_missing", "/cache", 2))?;
        if cache["flowDigest"] != super::journey_flow::approval_digest(&flow) {
            return Err(failure("replay.cache_missing", "/cache/flowDigest", 2));
        }
        cache
    };
    observer_ready(&project)?;
    let output = TemporaryOutput::create()?;
    let mut base = super::journey_preview::run_base(&flow);
    // The owner only clicks Watch: when the app under test is down, the project's declared
    // launcher brings it up (and the host stops it when the watch ends). An isolated launcher
    // always brings up its own, on free ports (#585).
    let launched = if args.watch && (launcher_isolated(&project) || !base_reachable(&base)) {
        // #1784: a watch is seen in one state; a flow that declares states watches its first.
        let state = super::journey_flow::declared_states(&flow)
            .into_iter()
            .next();
        let launched = launch(&project, &base, &args.id, state.as_deref(), |_| Ok(()))?;
        data["launched"] = true.into();
        if let Some(own) = &launched.base {
            base = own.clone();
        }
        Some(launched)
    } else {
        None
    };
    let secrets = preflight(
        &flow,
        &launched
            .as_ref()
            .map(|app| app.secrets.clone())
            .unwrap_or_default(),
    )?;
    // The app this watch started from the project's declared launcher is the disposable fixture,
    // so every act is played there. An app that was already answering cannot be told from a real
    // one by its address, and keeps the guard.
    if launched.is_some() {
        guarded.clear();
        data["guarded"] = json!([]);
    }
    let mut driver = Driver::start(&project, output.path(), &secrets)?;
    let entry = format!(
        "{}{}",
        base.trim_end_matches('/'),
        screens[&visited[0]]["url"].as_str().unwrap()
    );
    let streamed = args.watch && !args.window;
    // #519: the reply says how this play is seen: frames for the Studio, or a window here.
    data["headed"] = (!streamed).into();
    data["frame"] = streamed.into();
    let mut open = super::journey_replay::with_declared(
        json!({"base":entry,"viewport":cache["viewport"],"allowOrigins":args.allow_origin,"headed":!streamed}),
        super::journey_replay::declared_browser(&flow, Value::Null)
            .1
            .as_ref(),
    );
    if args.watch {
        // #491: the caption and outline are drawn in the page. #519: by default the page streams
        // as frames the Studio shows; `--window` keeps the maximized window instead.
        open["show"] = true.into();
        open["screencast"] = streamed.into();
    }
    match driver.call("open", open.clone(), "/entry") {
        Ok(_) => {}
        // A just-launched app (a dev server) builds its first page on the first request, which
        // can outlast one request budget. The browser ended with that request; one fresh browser
        // tries the now-built entry again. Only after a launch, and only once.
        Err((code, _, _))
            if launched.is_some() && matches!(code, "replay.timeout" | "driver.timeout") =>
        {
            data["entryRetried"] = true.into();
            driver = Driver::start(&project, output.path(), &secrets)?;
            driver.call("open", open, "/entry")?;
        }
        Err(failed) => return Err(failed),
    }
    let recording = args
        .record
        .events
        .is_some()
        .then(|| replay_args(args, &project));
    // A watch is visible to the Studio from its first act: the session record exists while it
    // plays (`state: playing`) and names the screen and the act it is at.
    let session_id = format!("live-{}", &uuid::Uuid::new_v4().simple().to_string()[..16]);
    let progress = Progress {
        dir: project.join(SESSIONS),
        id: session_id.clone(),
        base: json!({"sessionId":session_id,"contractId":contract,"flowId":args.id,"path":name,
            "stepId":step,"mode":"watch","proof":false,"state":"playing","code":null,"at":null,
            "since":chrono::Utc::now().to_rfc3339(),"stepCount":visited.len(),
            "frame":streamed,"frameDir":frame_dir(&output, streamed),
            "expiresAt":(chrono::Utc::now() + chrono::Duration::seconds(RUN_BUDGET.as_secs() as i64)).to_rfc3339()}),
    };
    if args.watch {
        safe_directory(&progress.dir, true)?;
        progress.show(&visited[0], 0, None, None, None);
        data["sessionId"] = session_id.clone().into();
    }
    let pace = Duration::from_millis(args.pace_ms);
    let play_deadline = Instant::now() + RUN_BUDGET;
    let mut current = Some(visited[0].clone());
    let mut step_failure = None;
    for (index, screen_id) in visited.iter().enumerate().take(target + 1) {
        if index > 0 {
            let edge_id = path_edges[index - 1].as_str().unwrap();
            let edge = &edges[edge_id];
            for (act_index, act) in edge["acts"].as_array().unwrap().iter().enumerate() {
                let at = format!("{edge_id}/{act_index}");
                if let Some(skip) = guarded
                    .iter()
                    .find(|g| g["edge"] == edge_id && g["actIndex"] == act_index)
                {
                    // Not performed: the play stops here, on the screen before the act, and
                    // says what it would have done. The browser stays open for the owner.
                    let caption = caption_bounded(format!(
                        "Skipped: would {} \"{}\"",
                        skip["would"].as_str().unwrap_or_default(),
                        act["name"].as_str().unwrap_or_default()
                    ));
                    progress.show(
                        &visited[index - 1],
                        index - 1,
                        Some(edge_id),
                        Some(act_index),
                        Some(&caption),
                    );
                    let _ = driver.call(
                        "show",
                        json!({"caption":caption,"role":act["role"],"name":act["name"]}),
                        &format!("/edges/{at}/show"),
                    );
                    data["state"] = "skipped".into();
                    data["at"] = at.clone().into();
                    data["skipped"] = skip.clone();
                    step_failure = Some(failure(
                        "watch.act_skipped_destructive",
                        format!("/edges/{at}"),
                        1,
                    ));
                    break;
                }
                if args.watch {
                    if Instant::now() + pace >= play_deadline {
                        return Err(failure("watch.budget_exceeded", format!("/edges/{at}"), 1));
                    }
                    // #491: caption the step and outline its control, then wait the pace. #519: the
                    // frames reach the owner in the Studio, so the caption says what the act does
                    // without the edge id (#520 review).
                    let caption = caption_bounded(act_caption(act));
                    progress.show(
                        &visited[index - 1],
                        index - 1,
                        Some(edge_id),
                        Some(act_index),
                        Some(&caption),
                    );
                    let _ = driver.call(
                        "show",
                        json!({"caption":caption,"role":act["role"],"name":act["name"]}),
                        &format!("/edges/{at}/show"),
                    );
                    std::thread::sleep(pace);
                }
                let mut request = json!({"kind":act["kind"],"role":act["role"],"name":act["name"]});
                if !args.watch {
                    request["locator"] = cache["edges"][edge_id][act_index].clone();
                }
                if let Some(text) = act.get("text") {
                    request["text"] = text.clone();
                }
                if let Some(arguments) = act.get("arguments") {
                    request["arguments"] = arguments.clone();
                }
                if let Some(secret) = act["secret"].as_str() {
                    request["secretEnv"] = format!("GRAPHHELM_SECRET_{secret}").into();
                }
                match driver.call("act", request, &format!("/edges/{at}")) {
                    Ok(_) => {}
                    Err((code, _, _)) if survivable(code) => {
                        data["state"] = "drift".into();
                        data["at"] = at.clone().into();
                        step_failure = Some(failure(drift_code(code), format!("/edges/{at}"), 1));
                        break;
                    }
                    Err(failed) => return Err(failed),
                }
            }
            if step_failure.is_some() {
                break;
            }
            current = None;
        }
        let pointer = format!("/screens/{screen_id}");
        match observe(&mut driver, &screens[screen_id], &base, &pointer) {
            Ok(_) => {
                current = Some(screen_id.clone());
                if args.watch {
                    progress.show(screen_id, index, None, None, None);
                }
            }
            Err((code, _, _)) if survivable(code) => {
                if index == target {
                    data["state"] = "fail".into();
                    data["at"] = screen_id.clone().into();
                    let code = if code == "replay.wrong_screen" {
                        "drift.wrong_screen"
                    } else {
                        code
                    };
                    step_failure = Some(failure(code, pointer, 1));
                } else if index == 0 {
                    // The entry screen itself does not match: there is no edge to blame yet.
                    data["state"] = "drift".into();
                    data["at"] = screen_id.clone().into();
                    step_failure = Some(failure(drift_code(code), pointer, 1));
                } else {
                    let edge_id = path_edges[index - 1].as_str().unwrap();
                    data["state"] = "drift".into();
                    data["at"] = edge_id.into();
                    step_failure = Some(failure(drift_code(code), format!("/edges/{edge_id}"), 1));
                }
                break;
            }
            Err(failed) => return Err(failed),
        }
        if index == target {
            data["state"] = "pass".into();
            data["at"] = screen_id.clone().into();
        }
    }
    if data["state"] != "drift"
        && let Some(recording) = &recording
    {
        let image = format!("live-{step}.png");
        driver.call(
            "capture",
            json!({"path":image,"maskSecrets":true}),
            "/capture",
        )?;
        let signal = record(
            recording,
            &contract,
            &step,
            &output.path().join(&image),
            Some("live"),
        )?;
        data["liveCaptureSignalId"] = signal.into();
    }
    data["code"] = step_failure
        .as_ref()
        .map_or(Value::Null, |(code, _, _)| Value::from(*code));
    let session = start_session(
        &project, args, flow, base, contract, visited, current, driver, output, recording, data,
        session_id,
    )?;
    let mut session = session;
    session.launched = launched;
    Ok((session, step_failure))
}

/// Removes the records and tokens of sessions whose run budget ended without a close (a killed
/// host never removes its own). Only `live-<hex>` names, only regular files, only expired ones.
fn sweep_expired(dir: &Path) {
    let now = chrono::Utc::now();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Some(id) = entry
            .file_name()
            .to_str()
            .and_then(|n| n.strip_suffix(".json"))
            .filter(|id| valid_session(id))
            .map(str::to_owned)
        else {
            continue;
        };
        let expired = safe_node(&entry.path())
            && std::fs::read(entry.path())
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .and_then(|record| {
                    chrono::DateTime::parse_from_rfc3339(record["expiresAt"].as_str()?).ok()
                })
                .is_some_and(|expires| expires < now);
        if expired {
            let _ = std::fs::remove_file(dir.join(format!("{id}.json")));
            let token = dir.join(format!("{id}.token"));
            if safe_node(&token) {
                let _ = std::fs::remove_file(token);
            }
        }
    }
}

/// The project's declaration of how to start the app its journey flows are written against
/// (`.graphhelm/journey-fixture.json`, schema `graphhelm-journey-fixture/1`): a POSIX shell
/// script run from the project root with `up <dir>` and `down <dir>`, `<dir>` a fresh directory
/// outside the checkout. Read only by `journey watch`, which is owner-only; it is the project's
/// own code, run as `npm test` would be.
const FIXTURE_FILE: &str = ".graphhelm/journey-fixture.json";
const FIXTURE_SCHEMA: &str = "graphhelm-journey-fixture/1";
/// How long a launched app may take to answer on the flow's base.
const LAUNCH_READY: Duration = Duration::from_secs(120);

/// How long a caller waits for the host's first line (#462 review). An open answers within the
/// run budget. A watch may first launch the app (`LAUNCH_READY`), retry a cold entry once (two
/// request budgets), then play inside the run budget, which the host enforces itself before every
/// act, so the host always ends (and stops what it launched) before any caller gives up on it.
fn caller_wait(args: &JourneyOpenArgs) -> Duration {
    if args.watch {
        LAUNCH_READY + OP_BUDGET * 2 + RUN_BUDGET + Duration::from_secs(10)
    } else {
        RUN_BUDGET
    }
}

pub(super) struct Launched {
    project: PathBuf,
    script: String,
    dir: PathBuf,
    /// The base the launched app answers on, when it is not the flow's own: an isolated
    /// launcher runs on free ports (#585), so two lanes can play the same flows at once.
    pub(super) base: Option<String>,
    /// Private hand-off to preflight and then the driver, never a session/preview record.
    pub(super) secrets: BTreeMap<String, String>,
}

/// Whether the project's declared launcher asks for an isolated app: its own fresh fixture on
/// free ports for every watch or preview, never whatever already answers on the flow's base
/// (#585: one lane's fixture state leaked into another's preview).
pub(super) fn launcher_isolated(project: &Path) -> bool {
    let declared = project.join(FIXTURE_FILE);
    safe_node(&declared) && std::fs::read(&declared).is_ok_and(|bytes| asks_isolation(&bytes))
}

/// [`launcher_isolated`] as the committed `HEAD` has it, which is what a sabotage runs. No
/// repository, no commit or no committed launcher is not isolated, and neither is a read that
/// fails or passes its deadline. The child is hidden and fetches no missing object.
pub(super) fn committed_launcher_isolated(project: &Path) -> bool {
    let blob = format!("HEAD:./{FIXTURE_FILE}");
    let mut git = graphhelm_process::command("git");
    git.arg("-C")
        .arg(project)
        .args(["cat-file", "blob", &blob])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // The bounded runner decodes lossily; a replaced byte means the file is not the JSON it shows.
    matches!(
        graphhelm_process_tree::run_bounded(git, GATE_GIT_DEADLINE),
        Ok(Some((true, text, _)))
            if !text.contains(char::REPLACEMENT_CHARACTER) && asks_isolation(text.as_bytes())
    )
}

fn asks_isolation(launcher: &[u8]) -> bool {
    launcher.len() <= FRAME
        && serde_json::from_slice::<Value>(launcher)
            .is_ok_and(|fixture| fixture["isolated"] == true)
}

/// #2603: the ports the project's launcher asks for, `"ports": {"runtime": N, "app": M}` in
/// `.graphhelm/journey-fixture.json`, or none. A port is 1024 to 65535, never the GraphHelm default
/// Runtime port 8793, and the two differ. Anything else is an invalid launcher, not a silent default.
pub(super) fn configured_ports(fixture: &Value) -> std::result::Result<Option<(u16, u16)>, ()> {
    let Some(ports) = fixture.get("ports") else {
        return Ok(None);
    };
    let port = |key: &str| {
        ports
            .get(key)
            .and_then(Value::as_u64)
            .and_then(|value| u16::try_from(value).ok())
            .filter(|value| (1024..=65535).contains(value) && *value != 8793)
    };
    match (port("runtime"), port("app")) {
        (Some(runtime), Some(app)) if runtime != app => Ok(Some((runtime, app))),
        _ => Err(()),
    }
}

/// `base` with its port replaced by `port`: the address an isolated launch answers on.
pub(super) fn base_on_port(base: &str, port: u16) -> Option<String> {
    let (scheme, rest) = base.split_once("://")?;
    if !matches!(scheme, "http" | "https") {
        return None;
    }
    let (authority, path) = rest.split_once('/').map_or((rest, ""), |(a, p)| (a, p));
    if authority.is_empty() || authority.contains('@') || authority.starts_with('[') {
        return None;
    }
    let host = authority
        .split_once(':')
        .map_or(authority, |(host, _)| host);
    let path = path.trim_end_matches('/');
    Some(if path.is_empty() {
        format!("{scheme}://{host}:{port}")
    } else {
        format!("{scheme}://{host}:{port}/{path}")
    })
}

/// A port nothing listens on right now (the OS picks it; the listener is closed at once).
fn free_port() -> Option<u16> {
    TcpListener::bind("127.0.0.1:0")
        .ok()?
        .local_addr()
        .ok()
        .map(|address| address.port())
}

/// What it takes to stop a launched app, apart from the `Launched` that owns it: the preview's
/// budget watchdog (#560 review) stops the app from its own thread before ending the runner.
#[derive(Clone)]
pub(super) struct LaunchedStop {
    project: PathBuf,
    script: String,
    dir: PathBuf,
}

impl LaunchedStop {
    /// What a reader needs to stop this app after its runner is gone (#593 review): the launcher
    /// script and the fixture directory. The project is the reader's own.
    pub(super) fn record(&self) -> Value {
        json!({"script": self.script, "dir": self.dir.to_string_lossy()})
    }

    /// The stop handle a record names, only when it still names this project's declared launcher
    /// and a `graphhelm-watch-*` directory directly in this machine's temp directory: an edited
    /// state file cannot make a reader run another script or remove another directory.
    pub(super) fn from_record(project: &Path, record: &Value) -> Option<Self> {
        let script = record["script"].as_str()?;
        let declared: Value = std::fs::read(project.join(FIXTURE_FILE))
            .ok()
            .filter(|bytes| bytes.len() <= FRAME)
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())?;
        if declared["script"].as_str() != Some(script) {
            return None;
        }
        let dir = PathBuf::from(record["dir"].as_str()?);
        let temp = std::env::temp_dir();
        let in_temp = dir.parent().is_some_and(|parent| {
            parent == temp
                || parent.canonicalize().ok().as_deref() == temp.canonicalize().ok().as_deref()
        });
        let named = dir
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("graphhelm-watch-"));
        (in_temp && named).then(|| LaunchedStop {
            project: project.to_path_buf(),
            script: script.to_owned(),
            dir,
        })
    }

    /// Runs the launcher's `down`, bounded, then removes the fixture directory.
    pub(super) fn stop(&self) {
        let mut command = posix_shell();
        command
            .arg(&self.script)
            .arg("down")
            .arg(&self.dir)
            .env("COMPOSE_PROJECT_NAME", compose_project_name(&self.dir))
            .current_dir(&self.project)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let _ = run_within(command, LAUNCH_DOWN);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// #2508: the Compose project name of one launch, derived from its directory alone, so `up`,
/// `down` and a stop from a recorded directory all agree on it.
pub(super) fn compose_project_name(dir: &Path) -> String {
    let run = dir
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix("graphhelm-watch-"))
        .unwrap_or("unknown");
    format!("graphhelm-{run}")
}

/// How long a launcher's `down` may take.
const LAUNCH_DOWN: Duration = Duration::from_secs(30);

/// The bounded outcome of starting and waiting for one launcher command.
enum CommandOutcome {
    Exited(bool),
    SpawnFailed(std::io::ErrorKind),
    WaitFailed(std::io::ErrorKind),
    TimedOut,
}

/// Runs `command` to its end, or kills it at `limit` (#560 review: an `up` that hung, a missing
/// dependency in the fixture, kept the preview runner waiting for ever). Spawn and wait failures
/// stay distinct from a command that actually exceeds its bound.
fn run_within(mut command: Command, limit: Duration) -> CommandOutcome {
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => return CommandOutcome::SpawnFailed(error.kind()),
    };
    let deadline = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return CommandOutcome::Exited(status.success()),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(100)),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return CommandOutcome::WaitFailed(error.kind());
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return CommandOutcome::TimedOut;
            }
        }
    }
}

impl Launched {
    fn stop(self) {
        drop(self);
    }

    /// A handle another thread can stop this app with.
    pub(super) fn stopper(&self) -> LaunchedStop {
        LaunchedStop {
            project: self.project.clone(),
            script: self.script.clone(),
            dir: self.dir.clone(),
        }
    }
}

impl Drop for Launched {
    /// A launched app is stopped however the watch ends: the host's own end calls `stop`, and
    /// any failure between the launch and the session drops it here (#462: a cold first page
    /// that timed out left the app running).
    fn drop(&mut self) {
        self.stopper().stop();
    }
}

/// `host:port` of an `http://` base, the port defaulting to 80.
pub(super) fn base_address(base: &str) -> Option<String> {
    let rest = base.strip_prefix("http://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() {
        return None;
    }
    Some(if authority.contains(':') {
        authority.to_owned()
    } else {
        format!("{authority}:80")
    })
}

pub(super) fn base_reachable(base: &str) -> bool {
    use std::net::ToSocketAddrs;
    base_address(base)
        .and_then(|address| address.to_socket_addrs().ok())
        .into_iter()
        .flatten()
        .any(|address| TcpStream::connect_timeout(&address, Duration::from_millis(500)).is_ok())
}

/// A POSIX shell (see [`graphhelm_process::posix_shell`]).
fn posix_shell() -> Command {
    graphhelm_process::posix_shell()
}

/// The most of a failed launcher's output the report keeps.
const LAUNCH_LOG_TAIL: usize = 4096;
/// #2538: failed launches' output, keyed by flow id. Parallel runs in one process each keep their
/// own entry; one shared slot let another run take or overwrite this run's cause.
static LAST_LAUNCH_LOG: std::sync::Mutex<Option<std::collections::HashMap<String, Value>>> =
    std::sync::Mutex::new(None);

/// Keeps the tail of a failed launch's output (`{path, tail}`) for [`take_launch_log`].
fn record_launch_log(flow: &str, path: &Path) {
    let bytes = std::fs::read(path).unwrap_or_default();
    let tail =
        String::from_utf8_lossy(&bytes[bytes.len().saturating_sub(LAUNCH_LOG_TAIL)..]).into_owned();
    if let Ok(mut slot) = LAST_LAUNCH_LOG.lock() {
        slot.get_or_insert_with(Default::default).insert(
            flow.to_owned(),
            serde_json::json!({"path": path, "tail": tail}),
        );
    }
}

/// The output of the last failed launch of `flow` in this process, once.
pub(super) fn take_launch_log(flow: &str) -> Option<Value> {
    LAST_LAUNCH_LOG.lock().ok()?.as_mut()?.remove(flow)
}

/// #2604: the launcher's own cap on how long `up` may take, `"readySeconds"` in the launcher file, from
/// 10 to 120. Lowering it is safe because the caller's wait is sized from `LAUNCH_READY`; raising it
/// would need that wait sized from the file too, so a larger value is refused, not silently capped.
/// Absent means `LAUNCH_READY`.
pub(super) fn configured_ready(project: &Path) -> std::result::Result<Duration, ()> {
    let declared = project.join(FIXTURE_FILE);
    let fixture: Value = match std::fs::read(&declared)
        .ok()
        .filter(|bytes| bytes.len() <= FRAME)
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
    {
        Some(value) => value,
        None => return Ok(LAUNCH_READY),
    };
    match fixture.get("readySeconds") {
        None => Ok(LAUNCH_READY),
        Some(value) => value
            .as_u64()
            .filter(|seconds| (10..=120).contains(seconds))
            .map(Duration::from_secs)
            .ok_or(()),
    }
}

/// Starts the declared app under test and waits until the flow's base answers.
pub(super) fn launch(
    project: &Path,
    base: &str,
    flow: &str,
    state: Option<&str>,
    before_up: impl FnOnce(&LaunchedStop) -> Result<()>,
) -> Result<Launched> {
    let ready = configured_ready(project)
        .map_err(|()| failure("watch.launcher_invalid", "/launcher/readySeconds", 2))?;
    launch_within(project, base, flow, state, ready, before_up)
}

/// #1784: the state the launcher wrote to `<dir>/.graphhelm/state` once it seeded it, or `None`
/// (not written, a link, unreadable, too long). Only an exact match counts as seeded.
fn seeded_state(dir: &Path) -> Option<String> {
    let marker = dir.join(".graphhelm").join("state");
    if !safe_node(dir) || !safe_node(&dir.join(".graphhelm")) || !safe_node(&marker) {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(&marker)
        .and_then(|file| file.take(257).read_to_end(&mut bytes))
        .ok()?;
    (bytes.len() <= 256)
        .then(|| String::from_utf8(bytes).ok())
        .flatten()
        .map(|text| text.trim().to_owned())
}

/// [`launch`] with its readiness bound as a parameter, so the bound itself is testable: the
/// launcher's `up` and the wait for the base together end within `ready`.
pub(super) fn launch_within(
    project: &Path,
    base: &str,
    flow: &str,
    state: Option<&str>,
    ready: Duration,
    before_up: impl FnOnce(&LaunchedStop) -> Result<()>,
) -> Result<Launched> {
    let declared = project.join(FIXTURE_FILE);
    if !safe_node(&declared) {
        return Err(failure("watch.app_down", "/base", 2));
    }
    let fixture: Value = std::fs::read(&declared)
        .ok()
        .filter(|bytes| bytes.len() <= FRAME)
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .ok_or_else(|| failure("watch.launcher_invalid", "/launcher", 2))?;
    let script = fixture["script"]
        .as_str()
        .filter(|script| {
            fixture["schema"] == FIXTURE_SCHEMA
                && !script.is_empty()
                && !Path::new(script).is_absolute()
                && !script.split(['/', '\\']).any(|part| part == "..")
                && safe_node(&project.join(script))
        })
        .ok_or_else(|| failure("watch.launcher_invalid", "/launcher", 2))?
        .to_owned();
    // #2508: every launch gets its own run id; the directory and the Compose project name share it,
    // so two parallel launches of one fixture never share a network or a volume name.
    let run_id = uuid::Uuid::new_v4().simple().to_string();
    let run_id = &run_id[..12];
    let dir = std::env::temp_dir().join(format!("graphhelm-watch-{run_id}"));
    let mut command = posix_shell();
    command
        .arg(&script)
        .arg("up")
        .arg(&dir)
        .env("COMPOSE_PROJECT_NAME", compose_project_name(&dir))
        .current_dir(project)
        .stdin(Stdio::null());
    // The ml-saas trial: a failed `up` said only `launch_failed`. Its output goes to a log
    // outside `<dir>` (which `stop` removes); on failure the tail is kept for the report.
    let log_path = std::env::temp_dir().join(format!(
        "graphhelm-launch-{}.log",
        &uuid::Uuid::new_v4().simple().to_string()[..12]
    ));
    let log = std::fs::File::create(&log_path).ok();
    match log
        .as_ref()
        .and_then(|file| Some((file.try_clone().ok()?, file.try_clone().ok()?)))
    {
        Some((out, err)) => command.stdout(out).stderr(err),
        None => command.stdout(Stdio::null()).stderr(Stdio::null()),
    };
    drop(log);
    // An isolated launcher gets two free ports (`up <dir> <runtime port> <app port>`), and the
    // flow is played on the app port instead of its own base.
    // #2603: a configured port pair is used as given; otherwise an isolated launcher gets free ports.
    let configured = configured_ports(&fixture)
        .map_err(|()| failure("watch.launcher_invalid", "/launcher/ports", 2))?;
    let isolated_base = if fixture["isolated"] == true || configured.is_some() {
        let (runtime_port, app_port) = match configured {
            Some(ports) => ports,
            None => match (free_port(), free_port()) {
                (Some(runtime), Some(app)) => (runtime, app),
                _ => return Err(failure("watch.launch_failed", "/launcher/ports", 1)),
            },
        };
        command
            .arg(runtime_port.to_string())
            .arg(app_port.to_string());
        Some(
            base_on_port(base, app_port)
                .ok_or_else(|| failure("watch.launcher_invalid", "/base", 2))?,
        )
    } else {
        None
    };
    if let Ok(executable) = std::env::current_exe() {
        command.env("GRAPHHELM_BIN", executable);
    }
    command.env("GRAPHHELM_JOURNEY_FLOW", flow);
    // #1784: the state to seed, only for a flow that declares states; otherwise never inherited.
    command.env_remove("GRAPHHELM_JOURNEY_STATE");
    if let Some(state) = state {
        command.env("GRAPHHELM_JOURNEY_STATE", state);
    }
    let answers_on = isolated_base.clone().unwrap_or_else(|| base.to_owned());
    let mut launched = Launched {
        project: project.to_path_buf(),
        script,
        dir,
        base: isolated_base,
        secrets: BTreeMap::new(),
    };
    // Persist ownership before spawning: recovery must also cover a runner killed inside up.
    before_up(&launched.stopper())?;
    let deadline = Instant::now() + ready;
    // The `up` script is bounded too: one that hangs is killed at `ready` and reads as a failed
    // launch, never as a run that waits for ever.
    let up = run_within(command, ready);
    let started = matches!(up, CommandOutcome::Exited(true));
    while started && !base_reachable(&answers_on) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(250));
    }
    if !started || !base_reachable(&answers_on) {
        launched.stop();
        // #1298: the launcher's own output may name no error (it seeded, then `stop` tore it
        // down). Say which half failed: `up` itself, or the app never answering on its base.
        let why = match up {
            CommandOutcome::SpawnFailed(kind) => format!(
                "graphhelm: the launcher could not start ({})",
                safe_error_kind(kind)
            ),
            CommandOutcome::WaitFailed(kind) => format!(
                "graphhelm: waiting for the launcher failed ({})",
                safe_error_kind(kind)
            ),
            CommandOutcome::TimedOut => format!(
                "graphhelm: the launcher's `up` did not finish within {}s",
                ready.as_secs()
            ),
            CommandOutcome::Exited(false) => {
                "graphhelm: the launcher's `up` exited with an error".to_owned()
            }
            CommandOutcome::Exited(true) => format!(
                "graphhelm: `up` finished, but nothing answered on {answers_on} within {}s",
                ready.as_secs()
            ),
        };
        if let Ok(mut file) = std::fs::OpenOptions::new().append(true).open(&log_path) {
            use std::io::Write;
            let _ = writeln!(file, "{why}");
        }
        record_launch_log(flow, &log_path);
        // #2527: the fixture names a busy port before it does any setup; say so by name.
        let busy = std::fs::read(&log_path)
            .map(|bytes| String::from_utf8_lossy(&bytes).contains("already occupied"))
            .unwrap_or(false);
        if busy {
            return Err(failure("watch.port_busy", "/launcher", 1));
        }
        return Err(failure("watch.launch_failed", "/launcher", 1));
    }
    let _ = std::fs::remove_file(&log_path);
    // #1784: a launcher that cannot seed the asked state says so by not confirming it; the run
    // stops here, so the state is reported unobserved, never played in some other state.
    if let Some(state) = state
        && seeded_state(&launched.dir).as_deref() != Some(state)
    {
        launched.stop();
        return Err(failure("watch.state_not_seeded", "/states", 2));
    }
    // The launcher may mint secrets during `up`. Read data, never source shell code or
    // mutate the process environment. Bound the file and reject links before opening it.
    let secret_dir = launched.dir.join(".graphhelm");
    let secret_file = secret_dir.join("secrets.env");
    match std::fs::symlink_metadata(&secret_file) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        metadata => {
            let invalid = || failure("watch.launcher_invalid", "/launcher/secrets", 2);
            let metadata = metadata.map_err(|_| invalid())?;
            if !metadata.is_file()
                || !safe_node(&launched.dir)
                || !safe_node(&secret_dir)
                || !safe_node(&secret_file)
            {
                return Err(invalid());
            }
            let mut bytes = Vec::new();
            std::fs::File::open(&secret_file)
                .and_then(|file| file.take(65_537).read_to_end(&mut bytes))
                .map_err(|_| invalid())?;
            if bytes.len() > 65_536 {
                return Err(invalid());
            }
            let contents = std::str::from_utf8(&bytes).map_err(|_| invalid())?;
            for line in contents.lines() {
                let Some((name, value)) = line.split_once('=') else {
                    continue;
                };
                let Some(suffix) = name.strip_prefix("GRAPHHELM_SECRET_") else {
                    continue;
                };
                if suffix.is_empty()
                    || !suffix
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
                    || value.is_empty()
                    || value.len() > 4096
                    || value.contains('\0')
                    || launched.secrets.contains_key(name)
                {
                    return Err(invalid());
                }
                launched.secrets.insert(name.to_owned(), value.to_owned());
            }
        }
    }
    Ok(launched)
}

/// A safe category for a process error; raw OS messages may contain local paths or arguments.
fn safe_error_kind(kind: std::io::ErrorKind) -> &'static str {
    match kind {
        std::io::ErrorKind::NotFound => "not found",
        std::io::ErrorKind::PermissionDenied => "permission denied",
        std::io::ErrorKind::InvalidInput => "invalid executable",
        _ => "operating system error",
    }
}

/// The words a watch shows for an act (#491), the way the Studio's journey cards say it.
fn act_caption(act: &Value) -> String {
    let name = act["name"].as_str().unwrap_or_default();
    let verb = match act["kind"].as_str().unwrap_or_default() {
        "activate" => "Clicks",
        "submit" => "Submits",
        "enter_text" => "Types into",
        "navigate" => "Opens",
        "wait_for" => "Waits for",
        "tool" => "Calls",
        _ => "Checks",
    };
    format!("{verb} \"{name}\"")
}

/// The driver refuses a caption over 200 bytes (`show`, a protocol error that ends the session),
/// and a schema-valid control name reaches 256 bytes: cut on a character boundary, with an
/// ellipsis, never above the bound (#497 review).
const CAPTION_LIMIT: usize = 200;

fn caption_bounded(caption: String) -> String {
    if caption.len() <= CAPTION_LIMIT {
        return caption;
    }
    let mut end = CAPTION_LIMIT - '…'.len_utf8();
    while !caption.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &caption[..end])
}

/// The page size a watch plays at (#519): the frames the Studio shows are this size.
const WATCH_WIDTH: u32 = 1280;
const WATCH_HEIGHT: u32 = 800;
/// The largest frame `read_frame` serves; a JPEG of the watch page is far below it.
const FRAME_LIMIT: u64 = 8 * 1024 * 1024;

/// Where a streamed watch's driver writes its latest frame (#519), kept in the session record
/// for the Runtime's frame route and never listed (`journey sessions` drops it).
fn frame_dir(output: &TemporaryOutput, streamed: bool) -> Value {
    if streamed {
        Value::from(
            output
                .path()
                .join("screencast")
                .to_string_lossy()
                .into_owned(),
        )
    } else {
        Value::Null
    }
}

/// What `GET /v1/journeys/sessions/{id}/frame` answers (#519).
#[derive(Debug, PartialEq)]
pub(crate) enum FrameRead {
    /// No such session, or it ended (`live.session_gone`).
    Gone,
    /// The session exists but has no frame yet (or is a window watch, which never has one).
    Pending,
    Frame {
        seq: u64,
        width: u64,
        height: u64,
        jpeg: Vec<u8>,
    },
}

/// The latest frame of a streamed watch. Only a `screencast` directory directly inside one of
/// this machine's `graphhelm-replay-*` outputs is read, whatever the record says, so a record
/// edited on disk cannot turn the route into a file reader. Never journaled, never proof: the
/// frame goes when the host removes its output on close.
pub(crate) fn read_frame(project: &Path, id: &str) -> FrameRead {
    if !valid_session(id) {
        return FrameRead::Gone;
    }
    let file = project.join(SESSIONS).join(format!("{id}.json"));
    if !safe_node(&file) {
        return FrameRead::Gone;
    }
    let Some(record) = std::fs::read(&file)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    else {
        return FrameRead::Gone;
    };
    let live = record["expiresAt"]
        .as_str()
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .is_some_and(|at| at >= chrono::Utc::now());
    if !live {
        return FrameRead::Gone;
    }
    let Some(dir) = record["frameDir"].as_str().map(PathBuf::from) else {
        return FrameRead::Pending;
    };
    let inside_an_output = std::env::temp_dir()
        .canonicalize()
        .ok()
        .is_some_and(|temp| {
            dir.file_name().is_some_and(|name| name == "screencast")
                && dir.parent().is_some_and(|output| {
                    output.parent() == Some(temp.as_path())
                        && output
                            .file_name()
                            .and_then(|name| name.to_str())
                            .is_some_and(|name| name.starts_with("graphhelm-replay-"))
                })
        });
    // A junction or symlink named like an output (or its `screencast`) resolves elsewhere, so its
    // canonical path differs from the one recorded; only a real directory is read (#559 review).
    let real = |path: &Path| path.canonicalize().ok().as_deref() == Some(path);
    if !inside_an_output || !real(&dir) || !dir.parent().is_some_and(real) {
        return FrameRead::Pending;
    }
    let read = |name: &str, limit: u64| -> Option<Vec<u8>> {
        let path = dir.join(name);
        if !safe_node(&path) || std::fs::metadata(&path).ok()?.len() > limit {
            return None;
        }
        std::fs::read(path).ok()
    };
    // The meta is written after its JPEG, so it never names a frame that is not on disk yet.
    let Some(meta) =
        read("frame.json", 1024).and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    else {
        return FrameRead::Pending;
    };
    let (Some(seq), Some(width), Some(height)) = (
        meta["seq"].as_u64(),
        meta["width"].as_u64(),
        meta["height"].as_u64(),
    ) else {
        return FrameRead::Pending;
    };
    match read("frame.jpg", FRAME_LIMIT) {
        Some(jpeg) if !jpeg.is_empty() => FrameRead::Frame {
            seq,
            width,
            height,
            jpeg,
        },
        _ => FrameRead::Pending,
    }
}

/// The session record a `journey watch` keeps current while it plays (the Studio's "current
/// step" signal, read through `journey sessions`). It has no port until the play ends and the
/// host starts serving, so `act` and `close` answer `live.session_gone` during the play.
struct Progress {
    dir: PathBuf,
    id: String,
    base: Value,
}

impl Progress {
    fn show(
        &self,
        screen: &str,
        index: usize,
        edge: Option<&str>,
        act: Option<usize>,
        caption: Option<&str>,
    ) {
        let mut record = self.base.clone();
        // #505: the words the watch browser shows for this act, for the Studio's readout.
        record["caption"] = caption.map_or(Value::Null, Value::from);
        record["screen"] = screen.into();
        record["stepIndex"] = index.into();
        record["edge"] = edge.map_or(Value::Null, Value::from);
        record["actIndex"] = act.map_or(Value::Null, Value::from);
        let _ = save_record(&self.dir.join(format!("{}.json", self.id)), &record);
    }
}

fn save_record(path: &Path, record: &Value) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(record).unwrap();
    bytes.push(b'\n');
    super::atomic::atomic_write(path, &bytes)
        .map_err(|_| failure("live.session_unwritable", "/session", 1))
}

#[allow(clippy::too_many_arguments)]
fn start_session(
    project: &Path,
    args: &JourneyOpenArgs,
    flow: Value,
    base: String,
    contract: String,
    visited: Vec<String>,
    current: Option<String>,
    driver: Driver,
    output: TemporaryOutput,
    recording: Option<JourneyReplayArgs>,
    data: &mut Value,
    id: String,
) -> Result<Session> {
    let dir = project.join(SESSIONS);
    safe_directory(&dir, true)?;
    sweep_expired(&dir);
    let streamed = args.watch && !args.window;
    let (_, token) = crate::commands::secret_file::ensure(
        &dir.join(format!("{id}.token")),
        "live session token",
    )
    .map_err(|_| failure("live.session_unwritable", "/session", 1))?;
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|_| failure("live.session_unwritable", "/session/port", 1))?;
    let port = listener
        .local_addr()
        .map_err(|_| failure("live.session_unwritable", "/session/port", 1))?
        .port();
    let expires = RUN_BUDGET.as_secs();
    let expires_at = chrono::Utc::now() + chrono::Duration::seconds(expires as i64);
    // The session's readable state (the Studio chip, #409, reads it through `journey
    // sessions`): updated after every act, removed on close. Port and pid address the host.
    let record = json!({"sessionId":id,"contractId":contract,"flowId":args.id,"path":data["path"],
        "stepId":data["step"],"mode":if args.watch {"watch"} else {"open"},"proof":false,
        "stepIndex":visited.iter().position(|s| Some(s) == current.as_ref()),"stepCount":visited.len(),
        "edge":null,"actIndex":null,"skipped":data["skipped"],
        "state":data["state"],"code":data["code"],"at":data["at"],
        "screen":current,"since":chrono::Utc::now().to_rfc3339(),"lastActAt":null,"lastActState":null,"lastActCode":null,
        "frame":streamed,"frameDir":frame_dir(&output, streamed),
        "expiresAt":expires_at.to_rfc3339(),"port":port,"pid":std::process::id()});
    save_record(&dir.join(format!("{id}.json")), &record)?;
    data["sessionId"] = id.clone().into();
    data["contractId"] = contract.clone().into();
    data["expiresInSeconds"] = expires.into();
    Ok(Session {
        record,
        id,
        project: project.to_path_buf(),
        flow,
        base,
        contract,
        visited,
        current,
        driver,
        _output: output,
        recording,
        token: token.into_bytes(),
        listener,
        deadline: Instant::now() + RUN_BUDGET,
        launched: None,
    })
}

fn serve(session: &mut Session) {
    if session.listener.set_nonblocking(true).is_err() {
        return;
    }
    while Instant::now() < session.deadline {
        let stream = match session.listener.accept() {
            Ok((stream, _)) => stream,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
            Err(_) => return,
        };
        let (reply, keep) = answer(session, stream_request(&stream));
        let mut stream = stream;
        let _ = stream.write_all(format!("{reply}\n").as_bytes());
        let _ = stream.flush();
        if !keep {
            return;
        }
    }
}

fn stream_request(stream: &TcpStream) -> Option<Value> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(OP_BUDGET)).ok()?;
    let mut line = Vec::new();
    BufReader::new(stream)
        .take(FRAME as u64 + 1)
        .read_until(b'\n', &mut line)
        .ok()?;
    if line.len() > FRAME {
        return None;
    }
    serde_json::from_slice(&line).ok()
}

/// One request: the reply line and whether the session keeps serving.
fn answer(session: &mut Session, request: Option<Value>) -> (Value, bool) {
    let refuse = |code: &str| json!({"ok":false,"code":code});
    let Some(request) = request else {
        return (refuse("live.request_invalid"), true);
    };
    let token = request["token"].as_str().unwrap_or("");
    if !equal(token.as_bytes(), &session.token) {
        return (refuse("live.unauthorized"), true);
    }
    match request["op"].as_str() {
        Some("close") => (json!({"ok":true,"closed":true}), false),
        Some("act") => act_on(session, &request),
        _ => (refuse("live.request_invalid"), true),
    }
}

/// Whether a live act of kind `tool` may run. Pure: no I/O; the owner's record of a safe mark is the
/// caller's `edge_safe`.
///
/// The requested act must be an act the flow declares on an edge leaving `current`, with the same
/// `kind`, `role`, `name` and `arguments` (JSON values: key order does not matter, absent equals
/// `{}`, a number is not a string). On a draft that edge must also carry the owner's safe mark,
/// unless `host_started_app` (the app this host launched itself, which is what a preview or a replay
/// waives the mark for too). An approved flow needs no mark: its digest binds every act, arguments
/// included (`journey_flow::approval_digest` writes them through `ACT_FIELDS`).
pub(crate) fn live_tool_act_allowed(
    flow: &Value,
    current: Option<&str>,
    requested: &Value,
    host_started_app: bool,
    edge_safe: &dyn Fn(&Value) -> bool,
) -> std::result::Result<(), &'static str> {
    fn arguments_of<'v>(act: &'v Value, empty: &'v Value) -> &'v Value {
        act.get("arguments")
            .filter(|value| !value.is_null())
            .unwrap_or(empty)
    }
    let empty = json!({});
    let mut declared = flow["edges"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|edge| {
            current.is_some_and(|current| edge["from"] == current)
                && edge["acts"].as_array().into_iter().flatten().any(|act| {
                    act["kind"] == requested["kind"]
                        && act["role"] == requested["role"]
                        && act["name"] == requested["name"]
                        && arguments_of(act, &empty) == arguments_of(requested, &empty)
                })
        })
        .peekable();
    if declared.peek().is_none() {
        return Err("live.act_refused_destructive");
    }
    if super::journey_flow::flow_is_approved(flow) || host_started_app || declared.any(edge_safe) {
        Ok(())
    } else {
        Err("live.act_refused_destructive")
    }
}

fn act_on(session: &mut Session, request: &Value) -> (Value, bool) {
    let refuse = |code: &str| json!({"ok":false,"code":code});
    let (Some(kind), Some(role), Some(name)) = (
        request["kind"].as_str(),
        request["role"].as_str(),
        request["name"].as_str(),
    ) else {
        return (refuse("live.request_invalid"), true);
    };
    if !ACT_KINDS.contains(&kind) || role.is_empty() || name.is_empty() || name.len() > 256 {
        return (refuse("driver.unsupported_act"), true);
    }
    // #2837: a tool act is addressed by `webmcp` and a tool name, takes its arguments as a bounded
    // JSON object in `arguments`, and never a secret or `text` (a secret would land in the page);
    // `arguments` belongs to no other kind.
    let arguments = request.get("arguments").filter(|value| !value.is_null());
    let malformed = if kind == "tool" {
        role != "webmcp"
            || !request["secret"].is_null()
            || !request["text"].is_null()
            || arguments
                .is_some_and(|value| !super::journey_flow::tool_arguments_within_bounds(value))
    } else {
        arguments.is_some()
    };
    let still_serving = true;
    if malformed {
        return (refuse("live.request_invalid"), still_serving);
    }
    // A page tool is the page's own code: see `live_tool_act_allowed` for what it takes to run one.
    if kind == "tool" {
        let requested = json!({"kind":kind,"role":role,"name":name,
            "arguments":arguments.cloned().unwrap_or_else(|| json!({}))});
        let flow = &session.flow;
        let project = &session.project;
        if let Err(code) = live_tool_act_allowed(
            flow,
            session.current.as_deref(),
            &requested,
            session.launched.is_some(),
            &|edge| super::journey_flow::edge_marked_safe_by_owner(flow, edge, project),
        ) {
            return (refuse(code), still_serving);
        }
    }
    let lower = name.to_lowercase();
    if DESTRUCTIVE.iter().any(|word| lower.contains(word)) {
        let approved = session.current.as_deref().is_some_and(|current| {
            session.flow["edges"]
                .as_array()
                .unwrap()
                .iter()
                .any(|edge| {
                    edge["from"] == current
                        && edge["acts"].as_array().unwrap().iter().any(|act| {
                            act["kind"] == kind && act["role"] == role && act["name"] == name
                        })
                })
        });
        if !approved {
            return (refuse("live.act_refused_destructive"), true);
        }
    }
    let mut driver_request = json!({"kind":kind,"role":role,"name":name});
    if let Some(text) = request["text"].as_str() {
        driver_request["text"] = text.into();
    }
    if let Some(arguments) = arguments {
        driver_request["arguments"] = arguments.clone();
    }
    if let Some(secret) = request["secret"].as_str() {
        let known = session.flow["secrets"]
            .as_array()
            .is_some_and(|names| names.iter().any(|n| n == secret));
        if !known {
            return (refuse("live.secret_unknown"), true);
        }
        driver_request["secretEnv"] = format!("GRAPHHELM_SECRET_{secret}").into();
    }
    if kind == "enter_text" && driver_request.get("text").is_none() && request["secret"].is_null() {
        return (refuse("replay.act_value_missing"), true);
    }
    match session.driver.call("act", driver_request, "/act") {
        Ok(_) => {}
        Err((code, _, _)) if survivable(code) => return (refuse(code), true),
        Err((code, _, _)) => return (refuse(code), false),
    }
    let observed = match session
        .driver
        .call("snapshot", json!({"expect":[]}), "/act/snapshot")
    {
        Ok(snapshot) => snapshot,
        Err((code, _, _)) => return (refuse(code), survivable(code)),
    };
    let url = observed["url"].as_str().unwrap_or("").to_owned();
    let matches: Vec<String> = session.flow["screens"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|screen| {
            url_matches(
                &session.base,
                screen["url"].as_str().unwrap(),
                &url,
                &ignored_query(screen),
            )
        })
        .map(|screen| screen["id"].as_str().unwrap().to_owned())
        .collect();
    let mut reply = json!({"ok":true,"url":url,"screen":null,"state":"unknown","code":null,"liveCaptureSignalId":null});
    session.current = None;
    if let [screen_id] = matches.as_slice() {
        let screen = session.flow["screens"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == screen_id.as_str())
            .unwrap()
            .clone();
        reply["screen"] = screen_id.as_str().into();
        match observe(
            &mut session.driver,
            &screen,
            &session.base,
            &format!("/screens/{screen_id}"),
        ) {
            Ok(_) => {
                reply["state"] = "pass".into();
                session.current = Some(screen_id.clone());
            }
            Err((code, _, _)) if survivable(code) => {
                reply["state"] = "fail".into();
                reply["code"] = code.into();
            }
            Err((code, _, _)) => return (refuse(code), false),
        }
        if reply["state"] == "pass"
            && session.visited.contains(screen_id)
            && let Some(recording) = session.recording.clone()
        {
            let image = format!("live-{screen_id}-{}.png", uuid::Uuid::new_v4().simple());
            if session
                .driver
                .call(
                    "capture",
                    json!({"path":image,"maskSecrets":true}),
                    "/act/capture",
                )
                .is_ok()
                && let Ok(signal) = record(
                    &recording,
                    &session.contract,
                    screen_id,
                    &session._output.path().join(&image),
                    Some("live"),
                )
            {
                reply["liveCaptureSignalId"] = signal.into();
            }
        }
    }
    // `state`, `code` and `at` stay the OPEN result (a drift keeps naming its edge); an act
    // only moves the screen and the `lastAct*` fields.
    session.record["screen"] = reply["screen"].clone();
    session.record["lastActState"] = reply["state"].clone();
    session.record["lastActCode"] = reply["code"].clone();
    session.record["lastActAt"] = chrono::Utc::now().to_rfc3339().into();
    let path = session
        .project
        .join(SESSIONS)
        .join(format!("{}.json", session.id));
    let _ = save_record(&path, &session.record);
    (reply, true)
}

/// `journey sessions` (#398; the Studio's live chip, #409, reads it): every live session record
/// of the project whose run budget has not ended, newest first. Read-only; no host is contacted.
pub(super) fn sessions(args: &JourneySessionsArgs) -> Outcome {
    const SESSIONS_COMMAND: &str = "journey.sessions";
    let project = match project_of(args.project.as_deref()) {
        Ok(project) => project,
        Err(failed) => return report(SESSIONS_COMMAND, json!({"sessions": []}), Some(failed)),
    };
    let now = chrono::Utc::now();
    let mut sessions: Vec<Value> = std::fs::read_dir(project.join(SESSIONS))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_suffix(".json"))
                .is_some_and(valid_session)
                && safe_node(&entry.path())
        })
        .filter_map(|entry| {
            let bytes = std::fs::read(entry.path()).ok()?;
            let mut record: Value = serde_json::from_slice(&bytes).ok()?;
            let expires =
                chrono::DateTime::parse_from_rfc3339(record["expiresAt"].as_str()?).ok()?;
            if expires < now {
                return None;
            }
            let object = record.as_object_mut()?;
            object.remove("port");
            object.remove("pid");
            object.remove("frameDir");
            Some(record)
        })
        .collect();
    sessions.sort_by(|a, b| b["since"].as_str().cmp(&a["since"].as_str()));
    Outcome::success(SESSIONS_COMMAND, json!({"sessions": sessions}))
}

/// The client half of `act` and `close`: one request to the session host, one reply.
fn request(command: &'static str, session: &str, project: Option<&Path>, body: Value) -> Outcome {
    let data = json!({"sessionId":session});
    if !valid_session(session) {
        return report(
            command,
            data,
            Some(failure("live.request_invalid", "/session", 3)),
        );
    }
    let project = match project_of(project) {
        Ok(project) => project,
        Err(failed) => return report(command, data, Some(failed)),
    };
    let dir = project.join(SESSIONS);
    let record: Option<Value> = std::fs::read(dir.join(format!("{session}.json")))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let token = crate::commands::secret_file::read_existing(
        &dir.join(format!("{session}.token")),
        "live session token",
    );
    let (Some(record), Ok(token)) = (record, token) else {
        return report(
            command,
            data,
            Some(failure("live.session_gone", "/session", 2)),
        );
    };
    let Some(port) = record["port"].as_u64().and_then(|p| u16::try_from(p).ok()) else {
        return report(
            command,
            data,
            Some(failure("live.session_gone", "/session", 2)),
        );
    };
    let mut body = body;
    body["token"] = token.into();
    let reply = (|| -> Option<Value> {
        let mut stream = TcpStream::connect_timeout(
            &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
            Duration::from_secs(2),
        )
        .ok()?;
        stream.set_read_timeout(Some(OP_BUDGET * 2)).ok()?;
        stream
            .write_all(format!("{body}\n").as_bytes())
            .and_then(|()| stream.flush())
            .ok()?;
        let mut line = Vec::new();
        BufReader::new(&stream)
            .take(FRAME as u64 + 1)
            .read_until(b'\n', &mut line)
            .ok()?;
        serde_json::from_slice(&line).ok()
    })();
    let Some(mut reply) = reply else {
        return report(
            command,
            data,
            Some(failure("live.session_gone", "/session", 2)),
        );
    };
    reply["sessionId"] = session.into();
    if reply["ok"] == true {
        if let Some(object) = reply.as_object_mut() {
            object.remove("ok");
        }
        return Outcome::success(command, reply);
    }
    let code: &'static str = match reply["code"].as_str().unwrap_or("") {
        "live.unauthorized" => "live.unauthorized",
        "live.request_invalid" => "live.request_invalid",
        "live.act_refused_destructive" => "live.act_refused_destructive",
        "live.secret_unknown" => "live.secret_unknown",
        "replay.act_value_missing" => "replay.act_value_missing",
        "driver.unsupported_act" => "driver.unsupported_act",
        "driver.locator_missing" => "driver.locator_missing",
        "driver.locator_ambiguous" => "driver.locator_ambiguous",
        "driver.expectation_failed" => "driver.expectation_failed",
        "driver.action_failed" => "driver.action_failed",
        "driver.timeout" => "driver.timeout",
        "driver.secret_literal" => "driver.secret_literal",
        "driver.secret_missing" => "driver.secret_missing",
        _ => "live.request_failed",
    };
    report(command, reply, Some(failure(code, "/act", 1)))
}

pub(super) fn act(args: &JourneyActArgs) -> Outcome {
    let mut body = json!({"op":"act","kind":args.kind,"role":args.role,"name":args.name});
    if let Some(text) = &args.text {
        body["text"] = text.as_str().into();
    }
    if let Some(secret) = &args.secret {
        body["secret"] = secret.as_str().into();
    }
    // #2837: a tool act's arguments are one JSON object; anything else is refused before a session
    // is contacted, and the host bounds them again.
    if let Some(arguments) = &args.arguments {
        match serde_json::from_str::<Value>(arguments) {
            Ok(value) if super::journey_flow::tool_arguments_within_bounds(&value) => {
                body["arguments"] = value;
            }
            _ => {
                return report(
                    ACT,
                    json!({}),
                    Some(failure("live.request_invalid", "/arguments", 1)),
                );
            }
        }
    }
    request(ACT, &args.session, args.project.as_deref(), body)
}

pub(super) fn close(args: &JourneyCloseArgs) -> Outcome {
    request(
        CLOSE,
        &args.session,
        args.project.as_deref(),
        json!({"op":"close"}),
    )
}

#[cfg(test)]
mod watch_guard_tests {
    use serde_json::json;

    /// #515: which acts of a draft a watch refuses to perform. Defects named: a guard that also
    /// stops acts that commit nothing (typing a password, waiting for "Order sent"), one that
    /// reads "Dropdown" as `drop`, and one that misses a deny word inside a longer name or in
    /// another case. Cost: microseconds.
    #[test]
    fn only_committing_acts_with_a_deny_word_are_guarded() {
        let would = |kind: &str, name: &str| {
            super::would_destroy(&json!({"kind":kind,"role":"button","name":name}))
        };
        assert_eq!(would("submit", "Pay now"), Some("pay"));
        assert_eq!(would("activate", "DELETE account"), Some("delete"));
        assert_eq!(would("activate", "Resend invoice"), Some("send"));
        assert_eq!(would("activate", "Drop table"), Some("drop"));
        assert_eq!(would("activate", "Open dropdown"), None);
        // #2837: a page tool is the page's own code, guarded whatever its name says.
        assert_eq!(would("tool", "rename_heading"), Some("call"));
        assert_eq!(would("activate", "Checkout"), None);
        assert_eq!(would("enter_text", "Send to"), None);
        assert_eq!(would("wait_for", "Order sent"), None);
        assert_eq!(would("inspect", "Remove"), None);
    }

    /// A flow on screen `a` whose edge `a -> b` declares the tool act `rename_heading` with `args`
    /// (and carries a safe mark when `marked`), plus an edge `b -> a` declaring `elsewhere`, which
    /// does not leave `a`.
    fn flow(status: &str, args: Option<serde_json::Value>, marked: bool) -> serde_json::Value {
        let mut act = json!({"kind":"tool","role":"webmcp","name":"rename_heading"});
        if let Some(args) = args {
            act["arguments"] = args;
        }
        let mut edge = json!({"id":"e1","from":"a","to":"b","acts":[act]});
        if marked {
            edge["safe"] = json!({"digest":"sha256:x"});
        }
        json!({"status":status,"edges":[edge,
            {"id":"e2","from":"b","to":"a","acts":[
                {"kind":"tool","role":"webmcp","name":"elsewhere"}]}]})
    }

    fn live(
        flow: &serde_json::Value,
        name: &str,
        arguments: serde_json::Value,
        host_started_app: bool,
    ) -> std::result::Result<(), &'static str> {
        let requested = json!({"kind":"tool","role":"webmcp","name":name,"arguments":arguments});
        super::live_tool_act_allowed(flow, Some("a"), &requested, host_started_app, &|edge| {
            !edge["safe"].is_null()
        })
    }

    const REFUSED: std::result::Result<(), &str> = Err("live.act_refused_destructive");

    /// A live tool act on a draft runs only as the exact act the owner marked safe: the same
    /// arguments as JSON values, on an edge leaving the current screen. Defect named: the guard
    /// compared kind, role and name only, so one marked call opened that tool to any arguments.
    #[test]
    fn a_live_tool_act_on_a_draft_must_be_the_exact_marked_act() {
        let marked = flow("draft", Some(json!({"title":"Hi","n":1})), true);
        assert_eq!(
            live(
                &marked,
                "rename_heading",
                json!({"n":1,"title":"Hi"}),
                false
            ),
            Ok(())
        );
        assert_eq!(
            live(
                &marked,
                "rename_heading",
                json!({"title":"Bye","n":1}),
                false
            ),
            REFUSED
        );
        assert_eq!(
            live(
                &marked,
                "rename_heading",
                json!({"title":"Hi","n":1,"x":1}),
                false
            ),
            REFUSED
        );
        assert_eq!(
            live(
                &marked,
                "rename_heading",
                json!({"title":"Hi","n":"1"}),
                false
            ),
            REFUSED
        );
        assert_eq!(live(&marked, "rename_heading", json!({}), false), REFUSED);
        assert_eq!(
            live(&marked, "other_tool", json!({"title":"Hi","n":1}), false),
            REFUSED
        );
        // Declared, but on an edge that does not leave screen `a`.
        assert_eq!(live(&marked, "elsewhere", json!({}), false), REFUSED);
        let bare = flow("draft", None, true);
        assert_eq!(live(&bare, "rename_heading", json!({}), false), Ok(()));
        assert_eq!(
            live(&bare, "rename_heading", json!({"title":"Hi"}), false),
            REFUSED
        );
        let empty = flow("draft", Some(json!({})), true);
        assert_eq!(live(&empty, "rename_heading", json!({}), false), Ok(()));
        let unmarked = flow("draft", Some(json!({"title":"Hi"})), false);
        assert_eq!(
            live(&unmarked, "rename_heading", json!({"title":"Hi"}), false),
            REFUSED
        );
    }

    /// An app this host started itself waives the mark, never the declaration: the act is still the
    /// flow's own. On an approved flow the exact act is enough; another argument or an undeclared
    /// tool is refused, because the approval digest covers the arguments and nothing else.
    #[test]
    fn a_started_app_waives_the_mark_and_an_approval_covers_only_the_flows_own_acts() {
        let unmarked = flow("draft", Some(json!({"title":"Hi"})), false);
        assert_eq!(
            live(&unmarked, "rename_heading", json!({"title":"Hi"}), true),
            Ok(())
        );
        assert_eq!(
            live(&unmarked, "rename_heading", json!({"title":"Bye"}), true),
            REFUSED
        );
        assert_eq!(live(&unmarked, "other_tool", json!({}), true), REFUSED);
        let approved = flow("approved", Some(json!({"title":"Hi"})), false);
        assert_eq!(
            live(&approved, "rename_heading", json!({"title":"Hi"}), false),
            Ok(())
        );
        assert_eq!(
            live(&approved, "rename_heading", json!({"title":"Bye"}), false),
            REFUSED
        );
        assert_eq!(live(&approved, "other_tool", json!({}), false), REFUSED);
        assert_eq!(live(&approved, "elsewhere", json!({}), false), REFUSED);
    }
}

#[cfg(test)]
mod caption_tests {
    /// #497 review: a long control name must not end a watch at the act that names it. The
    /// caption stays within the driver's bound, on a character boundary, for ASCII and for
    /// multi-byte names. Cost: microseconds.
    #[test]
    fn a_long_caption_is_cut_within_the_driver_bound_on_a_char_boundary() {
        for name in ["x".repeat(256), "ç".repeat(128), "日本".repeat(43)] {
            let caption = super::caption_bounded(format!("cart.checkout: Clicks \"{name}\""));
            assert!(
                caption.len() <= super::CAPTION_LIMIT,
                "{} bytes",
                caption.len()
            );
            assert!(caption.ends_with('…'));
        }
        assert_eq!(super::caption_bounded("short".into()), "short");
    }

    /// #505: the watch row carries the caption of the act about to run, and null between acts,
    /// so the Studio can show the same words as the watch browser. Cost: one temp file.
    #[test]
    fn the_watch_row_carries_the_caption_of_the_act_about_to_run() {
        let dir = tempfile::tempdir().unwrap();
        let progress = super::Progress {
            dir: dir.path().to_path_buf(),
            id: "live-0123456789abcdef".into(),
            base: serde_json::json!({"sessionId": "live-0123456789abcdef", "mode": "watch"}),
        };
        let row = || -> serde_json::Value {
            serde_json::from_slice(
                &std::fs::read(dir.path().join("live-0123456789abcdef.json")).unwrap(),
            )
            .unwrap()
        };
        progress.show(
            "run",
            0,
            Some("run.details"),
            Some(0),
            Some("run.details: Clicks \"Details\""),
        );
        assert_eq!(row()["caption"], "run.details: Clicks \"Details\"");
        progress.show("bot", 1, None, None, None);
        assert_eq!(row()["caption"], serde_json::Value::Null);
    }
}

#[cfg(test)]
mod launch_tests {
    /// #3176: with no repository or no commit there is no committed launcher, so nothing is
    /// isolated, whatever the working copy says. Approve refuses earlier in such a project, so
    /// only this reaches the case. Cost: two git processes.
    #[test]
    fn a_launcher_outside_a_commit_is_not_committed() {
        let project = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(project.path().join(".graphhelm")).unwrap();
        std::fs::write(
            project.path().join(super::FIXTURE_FILE),
            r#"{"isolated":true}"#,
        )
        .unwrap();
        assert!(super::launcher_isolated(project.path()));
        assert!(!super::committed_launcher_isolated(project.path()));
        let init = graphhelm_process::command("git")
            .args(["init", "-q"])
            .current_dir(project.path())
            .status()
            .unwrap();
        assert!(init.success());
        assert!(!super::committed_launcher_isolated(project.path()));
    }

    /// #585: an isolated launch plays the flow on the port it was given, keeping the flow's
    /// scheme, host and path; a base the code cannot rewrite safely is refused, never guessed.
    /// Cost: microseconds.
    #[test]
    fn a_configured_ready_cap_only_lowers_the_wait() {
        use super::{LAUNCH_READY, configured_ready};
        let dir = std::env::temp_dir().join(format!("gh-ready-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".graphhelm")).unwrap();
        let file = dir.join(".graphhelm/journey-fixture.json");
        let cases: [(&str, Result<std::time::Duration, ()>); 6] = [
            ("{}", Ok(LAUNCH_READY)),
            (
                "{\"readySeconds\": 30}",
                Ok(std::time::Duration::from_secs(30)),
            ),
            ("{\"readySeconds\": 120}", Ok(LAUNCH_READY)),
            ("{\"readySeconds\": 121}", Err(())),
            ("{\"readySeconds\": 5}", Err(())),
            ("{\"readySeconds\": \"30\"}", Err(())),
        ];
        for (text, want) in cases {
            std::fs::write(&file, text).unwrap();
            assert_eq!(configured_ready(&dir), want, "{text}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_configured_port_pair_is_read_and_an_invalid_one_is_refused() {
        use super::configured_ports;
        let ok = serde_json::json!({"ports": {"runtime": 8800, "app": 5190}});
        assert_eq!(configured_ports(&ok), Ok(Some((8800, 5190))));
        assert_eq!(
            configured_ports(&serde_json::json!({"isolated": true})),
            Ok(None)
        );
        for bad in [
            serde_json::json!({"ports": {"runtime": 8793, "app": 5190}}),
            serde_json::json!({"ports": {"runtime": 8800, "app": 8800}}),
            serde_json::json!({"ports": {"runtime": 80, "app": 5190}}),
            serde_json::json!({"ports": {"runtime": 70000, "app": 5190}}),
            serde_json::json!({"ports": {"runtime": 8800}}),
        ] {
            assert_eq!(configured_ports(&bad), Err(()), "{bad}");
        }
    }

    #[test]
    fn an_isolated_launch_rewrites_only_the_port_of_the_base() {
        use super::base_on_port;
        assert_eq!(
            base_on_port("http://127.0.0.1:5184", 6001).as_deref(),
            Some("http://127.0.0.1:6001")
        );
        assert_eq!(
            base_on_port("http://localhost/", 6001).as_deref(),
            Some("http://localhost:6001")
        );
        assert_eq!(
            base_on_port("https://app.test:8443/studio/", 6001).as_deref(),
            Some("https://app.test:6001/studio")
        );
        for refused in [
            "ftp://x:1",
            "127.0.0.1:5184",
            "http://user@host:1",
            "http://[::1]:1",
            "http://",
        ] {
            assert_eq!(base_on_port(refused, 6001), None, "{refused}");
        }
    }

    /// #560 review (gh-claude-3's real run): a launcher whose `up` never returns is killed at the
    /// readiness bound and reads as `watch.launch_failed`, instead of holding its caller for ever.
    /// Cost: about two seconds; a POSIX shell (Git Bash on Windows), temp files only.
    #[test]
    fn a_launcher_that_hangs_is_killed_at_its_bound() {
        use std::time::{Duration, Instant};
        let project = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(project.path().join(".graphhelm")).unwrap();
        std::fs::write(
            project.path().join(".graphhelm/journey-fixture.json"),
            r#"{"schema":"graphhelm-journey-fixture/1","script":"hang.sh"}"#,
        )
        .unwrap();
        std::fs::write(
            project.path().join("hang.sh"),
            "#!/usr/bin/env bash\nif [ \"$1\" = up ]; then sleep 120; fi\n",
        )
        .unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let started = Instant::now();
        let outcome = super::launch_within(
            project.path(),
            &format!("http://127.0.0.1:{port}"),
            "checkout",
            None,
            Duration::from_secs(2),
            |_| Ok(()),
        );
        let took = started.elapsed();
        let code = outcome.err().map(|(code, _, _)| code);
        assert_eq!(code, Some("watch.launch_failed"));
        assert!(
            took < Duration::from_secs(40),
            "the launcher held its caller for {took:?}"
        );
    }

    /// #2538: two failed launches in one process (parallel journeys) each keep their own launcher
    /// output. The old single slot let the second launch overwrite the first one's cause, so the
    /// first run's failure named no cause. Fails if the two entries are shared again.
    #[test]
    fn parallel_failed_launches_keep_their_own_output() {
        let fail = |word: &str| {
            let project = tempfile::tempdir().unwrap();
            std::fs::create_dir_all(project.path().join(".graphhelm")).unwrap();
            std::fs::write(
                project.path().join(".graphhelm/journey-fixture.json"),
                r#"{"schema":"graphhelm-journey-fixture/1","script":"fail.sh"}"#,
            )
            .unwrap();
            std::fs::write(
                project.path().join("fail.sh"),
                format!(
                    "if [ \"$1\" = up ]; then echo {word} >&2; exit 1; fi
"
                ),
            )
            .unwrap();
            let port = std::net::TcpListener::bind("127.0.0.1:0")
                .unwrap()
                .local_addr()
                .unwrap()
                .port();
            (project, format!("http://127.0.0.1:{port}"))
        };
        let (alpha_dir, alpha_base) = fail("ERR_ALPHA_CONTAINER_IN_USE");
        let (beta_dir, beta_base) = fail("ERR_BETA_PORT_IN_USE");
        let short = std::time::Duration::from_secs(2);
        assert!(
            super::launch_within(alpha_dir.path(), &alpha_base, "alpha", None, short, |_| Ok(
                ()
            ))
            .is_err()
        );
        assert!(
            super::launch_within(beta_dir.path(), &beta_base, "beta", None, short, |_| Ok(()))
                .is_err()
        );
        let alpha = super::take_launch_log("alpha").expect("alpha launch log kept");
        let beta = super::take_launch_log("beta").expect("beta launch log kept");
        assert!(
            alpha["tail"]
                .as_str()
                .unwrap()
                .contains("ERR_ALPHA_CONTAINER_IN_USE"),
            "{alpha}"
        );
        assert!(
            beta["tail"]
                .as_str()
                .unwrap()
                .contains("ERR_BETA_PORT_IN_USE"),
            "{beta}"
        );
    }

    /// The ml-saas trial: a launcher that failed (`ERR_MODULE_NOT_FOUND`) left only
    /// `watch.launch_failed`; its output went to /dev/null. Fails if the tail is dropped again.
    /// Cost: one short shell run; a POSIX shell, temp files only.
    #[test]
    fn a_failed_launch_keeps_the_launcher_output_tail() {
        let project = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(project.path().join(".graphhelm")).unwrap();
        std::fs::write(
            project.path().join(".graphhelm/journey-fixture.json"),
            r#"{"schema":"graphhelm-journey-fixture/1","script":"fail.sh"}"#,
        )
        .unwrap();
        std::fs::write(
            project.path().join("fail.sh"),
            "if [ \"$1\" = up ]; then echo boot; echo ERR_MODULE_NOT_FOUND >&2; exit 1; fi\n",
        )
        .unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let outcome = super::launch_within(
            project.path(),
            &format!("http://127.0.0.1:{port}"),
            "checkout",
            None,
            std::time::Duration::from_secs(2),
            |_| Ok(()),
        );
        assert_eq!(
            outcome.err().map(|(code, _, _)| code),
            Some("watch.launch_failed")
        );
        let log = super::take_launch_log("checkout").expect("launch log kept");
        assert!(
            log["tail"]
                .as_str()
                .unwrap()
                .contains("ERR_MODULE_NOT_FOUND"),
            "{log}"
        );
        // #1298: the tail also says which half failed.
        assert!(
            log["tail"]
                .as_str()
                .unwrap()
                .contains("`up` exited with an error"),
            "{log}"
        );
    }

    /// A refused process start is distinct from a command that exceeds its readiness bound.
    /// Cost: one CLI preview and temp project; offline, no browser or production seam.
    #[test]
    fn a_missing_launcher_shell_is_not_reported_as_a_timeout() {
        let command = graphhelm_process::command(
            std::env::temp_dir().join(format!("graphhelm-missing-shell-{}", uuid::Uuid::new_v4())),
        );
        assert!(matches!(
            super::run_within(command, std::time::Duration::from_secs(2)),
            super::CommandOutcome::SpawnFailed(std::io::ErrorKind::NotFound)
        ));
    }
}

#[cfg(test)]
mod frame_tests {
    use super::{FrameRead, SESSIONS, TemporaryOutput, read_frame};
    use serde_json::json;

    const ID: &str = "live-0123456789abcdef";

    fn session(project: &std::path::Path, frame_dir: serde_json::Value, minutes: i64) {
        let dir = project.join(SESSIONS);
        std::fs::create_dir_all(&dir).unwrap();
        let expires = chrono::Utc::now() + chrono::Duration::minutes(minutes);
        let record = json!({"sessionId":ID,"frame":!frame_dir.is_null(),"frameDir":frame_dir,
            "expiresAt":expires.to_rfc3339()});
        std::fs::write(dir.join(format!("{ID}.json")), record.to_string()).unwrap();
    }

    fn frame(dir: &std::path::Path, seq: u64) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("frame.jpg"), [0xFF, 0xD8, 0xFF, 0xD9]).unwrap();
        std::fs::write(
            dir.join("frame.json"),
            json!({"seq":seq,"width":1280,"height":800}).to_string(),
        )
        .unwrap();
    }

    /// #519: the frame route serves the latest frame of a live streamed watch, nothing before
    /// it exists, and nothing once the session is gone. Cost: milliseconds, temp files only.
    #[test]
    fn a_streamed_watch_serves_its_latest_frame_and_nothing_once_gone() {
        let project = tempfile::tempdir().unwrap();
        assert_eq!(read_frame(project.path(), ID), FrameRead::Gone);
        assert_eq!(read_frame(project.path(), "../escape"), FrameRead::Gone);

        let output = TemporaryOutput::create().unwrap();
        let screencast = output.path().join("screencast");
        session(project.path(), json!(screencast.to_string_lossy()), 5);
        assert_eq!(read_frame(project.path(), ID), FrameRead::Pending);

        frame(&screencast, 7);
        assert_eq!(
            read_frame(project.path(), ID),
            FrameRead::Frame {
                seq: 7,
                width: 1280,
                height: 800,
                jpeg: vec![0xFF, 0xD8, 0xFF, 0xD9]
            }
        );

        session(project.path(), json!(screencast.to_string_lossy()), -1);
        assert_eq!(read_frame(project.path(), ID), FrameRead::Gone);

        session(project.path(), serde_json::Value::Null, 5);
        assert_eq!(read_frame(project.path(), ID), FrameRead::Pending);
    }

    /// #559 review: a junction in the temp directory named like a replay output, pointing at a
    /// directory that holds a frame, is not read: its canonical path is not the recorded one.
    /// Cost: milliseconds, temp files only. Windows only (junctions).
    #[cfg(windows)]
    #[test]
    fn a_junction_named_like_a_replay_output_reads_nothing() {
        let project = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        frame(&target.path().join("screencast"), 1);
        let temp = std::env::temp_dir().canonicalize().unwrap();
        let link = temp.join(format!(
            "graphhelm-replay-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let made = graphhelm_process::command("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link.to_string_lossy().trim_start_matches(r"\\?\"))
            .arg(target.path())
            .output()
            .unwrap();
        assert!(
            made.status.success(),
            "ARRANGEMENT: junction made: {made:?}"
        );
        session(
            project.path(),
            json!(link.join("screencast").to_string_lossy()),
            5,
        );
        let read = read_frame(project.path(), ID);
        let _ = std::fs::remove_dir(&link);
        assert_eq!(read, FrameRead::Pending);
    }

    /// #519: the record names the frame directory, but only a `screencast` directly inside one of
    /// this machine's replay outputs is read; a record edited to point anywhere else gets no
    /// bytes. Cost: milliseconds, temp files only.
    #[test]
    fn a_record_pointing_outside_a_replay_output_reads_nothing() {
        let project = tempfile::tempdir().unwrap();
        let elsewhere = project.path().join("screencast");
        frame(&elsewhere, 1);
        session(project.path(), json!(elsewhere.to_string_lossy()), 5);
        assert_eq!(read_frame(project.path(), ID), FrameRead::Pending);

        let output = TemporaryOutput::create().unwrap();
        let wrong_name = output.path().join("other");
        frame(&wrong_name, 1);
        session(project.path(), json!(wrong_name.to_string_lossy()), 5);
        assert_eq!(read_frame(project.path(), ID), FrameRead::Pending);
    }
}

#[cfg(test)]
mod compose_isolation_tests {
    use super::launch_within;
    use std::time::Duration;

    /// #2508: parallel launches of one fixture each get their own Compose project name, so their
    /// networks and volumes do not collide. Fails when a launch sees no per-run name, or the same
    /// name twice. Cost: two short shell launches in temp dirs; no Docker.
    #[test]
    fn parallel_launches_each_get_their_own_compose_project_name() {
        let project = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(project.path().join(".graphhelm")).unwrap();
        std::fs::write(
            project.path().join(".graphhelm/journey-fixture.json"),
            r#"{"schema":"graphhelm-journey-fixture/1","script":"name.sh"}"#,
        )
        .unwrap();
        std::fs::write(
            project.path().join("name.sh"),
            "#!/usr/bin/env bash\nif [ \"$1\" = up ]; then mkdir -p \"$2\" && printf '%s' \"$COMPOSE_PROJECT_NAME\" > \"$2/compose-name\"; fi\n",
        )
        .unwrap();
        // The launch waits for its base to answer; a local responder stands in for the app.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            for mut stream in listener.incoming().map_while(Result::ok) {
                let mut buffer = [0u8; 1024];
                let _ = stream.read(&mut buffer);
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK
Content-Length: 0
Connection: close

",
                );
            }
        });
        let names: Vec<String> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..2)
                .map(|_| {
                    scope.spawn(|| {
                        let launched = launch_within(
                            project.path(),
                            &base,
                            "checkout",
                            None,
                            Duration::from_secs(20),
                            |_| Ok(()),
                        )
                        .expect("the launch succeeds");
                        std::fs::read_to_string(launched.dir.join("compose-name"))
                            .unwrap_or_default()
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert!(
            names.iter().all(|name| !name.is_empty()),
            "a launch saw no Compose project name: {names:?}"
        );
        assert_ne!(
            names[0], names[1],
            "two parallel launches share one Compose project name: {names:?}"
        );
    }

    /// #2508 review (Neji on #2616): teardown must use the same Compose project name as `up`, or a
    /// fixture that names its project only in `up` leaves containers running after `stop`.
    /// Fails when `stop` runs `down` under a different name (or none). Cost: two shell launches.
    #[test]
    fn stop_tears_down_under_the_same_compose_project_name_as_up() {
        let project = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(project.path().join(".graphhelm")).unwrap();
        std::fs::write(
            project.path().join(".graphhelm/journey-fixture.json"),
            r#"{"schema":"graphhelm-journey-fixture/1","script":"name.sh"}"#,
        )
        .unwrap();
        std::fs::write(
            project.path().join("name.sh"),
            "#!/usr/bin/env bash
if [ \"$1\" = up ]; then mkdir -p \"$2\" && printf '%s' \"$COMPOSE_PROJECT_NAME\" > \"$2/up-name\"; fi
if [ \"$1\" = down ]; then printf '%s' \"$COMPOSE_PROJECT_NAME\" > \"down-name\" 2>/dev/null; fi
",
        )
        .unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            for mut stream in listener.incoming().map_while(Result::ok) {
                let mut buffer = [0u8; 1024];
                let _ = stream.read(&mut buffer);
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK
Content-Length: 0
Connection: close

",
                );
            }
        });
        let launched = launch_within(
            project.path(),
            &base,
            "checkout",
            None,
            Duration::from_secs(20),
            |_| Ok(()),
        )
        .expect("the launch succeeds");
        let dir = launched.dir.clone();
        // `stop` removes the directory, so the name `up` used is read before teardown.
        let up = std::fs::read_to_string(dir.join("up-name")).unwrap_or_default();
        launched.stopper().stop();
        let down = std::fs::read_to_string(project.path().join("down-name")).unwrap_or_default();
        assert!(!up.is_empty(), "up saw no Compose project name");
        assert_eq!(
            down, up,
            "teardown ran under a different Compose project name than up"
        );
    }
}

#[cfg(test)]
mod object_ports_tests {
    use super::launch_within;
    use std::time::Duration;

    /// #2607 (Yamato's live launch): the documented object form `{"runtime":N,"app":M}` of the
    /// declared pair reaches the launcher script too. Fails when the reader accepts only the array
    /// form, because the script then receives no ports. Cost: one shell launch; no Docker.
    #[test]
    fn the_object_form_of_the_declared_pair_reaches_the_launcher_script() {
        let free = || {
            std::net::TcpListener::bind("127.0.0.1:0")
                .unwrap()
                .local_addr()
                .unwrap()
                .port()
        };
        let runtime = free();
        let app = free();
        let project = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(project.path().join(".graphhelm")).unwrap();
        std::fs::write(
            project.path().join(".graphhelm/journey-fixture.json"),
            format!(
                r#"{{"schema":"graphhelm-journey-fixture/1","script":"ports.sh","ports":{{"runtime":{runtime},"app":{app}}}}}"#
            ),
        )
        .unwrap();
        std::fs::write(
            project.path().join("ports.sh"),
            "#!/usr/bin/env bash
if [ \"$1\" = up ]; then mkdir -p \"$2\" && printf '%s %s' \"$3\" \"$4\" > \"$2/ports\"; fi
",
        )
        .unwrap();
        let listener = std::net::TcpListener::bind(("127.0.0.1", app)).unwrap();
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            for mut stream in listener.incoming().map_while(Result::ok) {
                let mut buffer = [0u8; 1024];
                let _ = stream.read(&mut buffer);
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK
Content-Length: 0
Connection: close

",
                );
            }
        });
        let launched = launch_within(
            project.path(),
            &format!("http://127.0.0.1:{app}"),
            "checkout",
            None,
            Duration::from_secs(20),
            |_| Ok(()),
        )
        .expect("the launch succeeds");
        let got = std::fs::read_to_string(launched.dir.join("ports")).unwrap_or_default();
        assert_eq!(
            got,
            format!("{runtime} {app}"),
            "the launcher did not receive the object-form pair"
        );
    }
}
