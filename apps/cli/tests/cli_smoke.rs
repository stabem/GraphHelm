use std::path::{Path, PathBuf};

use assert_cmd::Command;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn command() -> Command {
    Command::from_std(graphhelm_process::command(assert_cmd::cargo::cargo_bin!(
        "graphhelm"
    )))
}

/// Reads until the request is whole: the headers, plus the body `Content-Length` promises. A
/// stand-in that closes with bytes unread resets the connection under the client. A read that hits
/// the stream's timeout gives up, unless `keep_waiting` says the sender is still at work.
fn read_whole_request(stream: &mut std::net::TcpStream, keep_waiting: impl Fn() -> bool) -> String {
    use std::io::Read;

    let mut raw = Vec::new();
    let mut chunk = [0; 4096];
    loop {
        let size = match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(size) => size,
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) && keep_waiting() =>
            {
                continue;
            }
            Err(_) => break,
        };
        raw.extend_from_slice(&chunk[..size]);
        let text = String::from_utf8_lossy(&raw);
        if text.starts_with("GET ") && text.contains("\r\n\r\n") {
            break;
        }
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let length = head
                .lines()
                .find_map(|line| {
                    line.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                })
                .unwrap_or(0);
            if body.len() >= length {
                break;
            }
        }
    }
    String::from_utf8_lossy(&raw).into_owned()
}

/// A one-request stand-in Studio. It waits for the command for as long as the command runs, so a
/// slow computer changes nothing: [`StandIn::finish`] is what ends the wait, and so does a drop.
struct StandIn {
    command_ended: std::sync::Arc<std::sync::atomic::AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl StandIn {
    /// Ends the wait and fails the test if the stand-in refused the request.
    fn finish(mut self) {
        self.stop().unwrap();
    }

    fn stop(&mut self) -> std::thread::Result<()> {
        self.command_ended
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.thread
            .take()
            .map_or(Ok(()), std::thread::JoinHandle::join)
    }
}

impl Drop for StandIn {
    /// A test that panics before [`StandIn::finish`] still leaves no thread and no port behind.
    fn drop(&mut self) {
        // A second panic while unwinding would abort the whole test binary, so only report it.
        if self.stop().is_err() {
            eprintln!("the stand-in Studio thread also panicked");
        }
    }
}

fn studio_identity_server(status: u16, body: String) -> (u16, StandIn) {
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let command_ended = Arc::new(AtomicBool::new(false));
    let ended = Arc::clone(&command_ended);
    let thread = std::thread::spawn(move || {
        while !ended.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    // On Windows an accepted socket inherits the listener's non-blocking mode, so a
                    // request that arrives a moment later would read as WouldBlock under load.
                    stream.set_nonblocking(false).unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_millis(100)))
                        .unwrap();
                    stream
                        .set_write_timeout(Some(Duration::from_secs(2)))
                        .unwrap();
                    let request = read_whole_request(&mut stream, || !ended.load(Ordering::SeqCst));
                    assert!(request.starts_with("POST /__studio/register HTTP/1.1\r\n"));
                    assert!(
                        request
                            .to_ascii_lowercase()
                            .contains("authorization: bearer fixture-token")
                    );
                    write!(stream, "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                    return;
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("identity fixture accept failed: {error}"),
            }
        }
    });
    (
        port,
        StandIn {
            command_ended,
            thread: Some(thread),
        },
    )
}

fn studio_project() -> (tempfile::TempDir, String) {
    use sha2::{Digest, Sha256};
    let project = tempfile::tempdir().unwrap();
    std::fs::create_dir(project.path().join(".graphhelm")).unwrap();
    std::fs::write(
        project.path().join(".graphhelm/events.token"),
        "fixture-token",
    )
    .unwrap();
    let canonical = project.path().canonicalize().unwrap();
    let identity = canonical.to_str().unwrap();
    #[cfg(windows)]
    let identity = identity.replace('\\', "/");
    let id = hex::encode(Sha256::digest(identity.as_bytes()));
    (project, id)
}

#[test]
fn studio_stand_in_answers_a_request_whose_body_arrives_after_its_head() {
    use std::io::{Read, Write};
    use std::time::Duration;

    let (port, server) = studio_identity_server(200, "{}".to_owned());
    let address = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream =
        std::net::TcpStream::connect_timeout(&address, Duration::from_secs(10)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    stream
        .write_all(b"POST /__studio/register HTTP/1.1\r\nAuthorization: Bearer fixture-token\r\nContent-Length: 2\r\n\r\n")
        .unwrap();
    // Longer than one read of the stand-in: a gap is not the end of a request.
    std::thread::sleep(Duration::from_millis(300));
    stream.write_all(b"{}").unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    server.finish();
    assert!(reply.starts_with("HTTP/1.1 200"), "{reply:?}");
}

#[test]
fn studio_stand_in_stops_its_thread_when_a_test_panics() {
    let (_port, server) = studio_identity_server(200, "{}".to_owned());
    // The thread holds the other handle on this flag for as long as it runs.
    let flag = std::sync::Arc::clone(&server.command_ended);
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let _server = server;
        panic!("a test that fails before finish()");
    }));
    assert!(panicked.is_err());
    assert_eq!(
        std::sync::Arc::strong_count(&flag),
        1,
        "the stand-in thread is still running"
    );
}

#[test]
fn studio_open_matching_projects_have_reusable_ticket_free_journey_links() {
    let projects = [studio_project(), studio_project()];
    for (project, id) in &projects {
        let (port, server) =
            studio_identity_server(200, serde_json::json!({"projectId": id}).to_string());
        let output = command()
            .args(["studio", "open", "--project"])
            .arg(project.path())
            .args([
                "--port",
                &port.to_string(),
                "--no-browser",
                "--journey",
                "studio-connect",
            ])
            .output()
            .unwrap();
        server.finish();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
        let reply = json(&output.stdout);
        assert_eq!(reply["ok"], true);
        assert!(
            !project
                .path()
                .join(".graphhelm/events.studio-ticket")
                .exists()
        );
        assert_eq!(
            reply["data"]["url"],
            format!("http://127.0.0.1:{port}/?project={id}&journey=studio-connect")
        );
    }
}

#[test]
fn studio_open_refuses_wrong_or_unknown_ports_without_replacing_a_ticket() {
    let (project, expected) = studio_project();
    let (other, other_id) = studio_project();
    let ticket = project.path().join(".graphhelm/events.studio-ticket");
    std::fs::write(&ticket, "keep-requested-ticket").unwrap();
    let other_ticket = other.path().join(".graphhelm/events.studio-ticket");
    std::fs::write(&other_ticket, "keep-other-ticket").unwrap();
    for (status, body) in [
        (200, serde_json::json!({"projectId": other_id}).to_string()),
        (200, "{\"projectId\":null}".to_owned()),
        (200, "not JSON".to_owned()),
        (
            200,
            serde_json::json!({"projectId": expected, "extra": "x".repeat(16 * 1024)}).to_string(),
        ),
        (404, serde_json::json!({"projectId": expected}).to_string()),
        (302, serde_json::json!({"projectId": expected}).to_string()),
    ] {
        let (port, server) = studio_identity_server(status, body);
        let output = command()
            .args(["studio", "open", "--project"])
            .arg(project.path())
            .args(["--port", &port.to_string(), "--no-browser"])
            .output()
            .unwrap();
        server.finish();
        assert!(!output.status.success());
        let reply = json(&output.stdout);
        assert_eq!(reply["ok"], false);
        assert_eq!(reply["diagnostics"][0]["code"], "GHCLI032_STUDIO_REFUSED");
        assert_eq!(reply["diagnostics"][0]["path"], "/port");
        let message = reply["diagnostics"][0]["message"].as_str().unwrap();
        assert!(message.contains(&port.to_string()));
        assert_eq!(
            std::fs::read_to_string(&ticket).unwrap(),
            "keep-requested-ticket"
        );
        assert_eq!(
            std::fs::read_to_string(&other_ticket).unwrap(),
            "keep-other-ticket"
        );
        assert!(reply["data"]["url"].is_null());
    }
}

/// #1767: a Studio serving another project. Answers the identity read, then one registration with
/// `register` (status, body), and hands back both raw requests.
fn shared_studio_server(
    _first: String,
    register: (u16, String),
) -> (u16, std::thread::JoinHandle<Vec<String>>) {
    use std::io::Write;
    use std::net::TcpListener;
    use std::time::{Duration, Instant};

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let server = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut seen = Vec::new();
        while Instant::now() < deadline && seen.is_empty() {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream.set_nonblocking(false).unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_millis(500)))
                        .unwrap();
                    let request = read_whole_request(&mut stream, || false);
                    let (status, body) = register.clone();
                    write!(stream, "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                    seen.push(request);
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("shared Studio fixture accept failed: {error}"),
            }
        }
        seen
    });
    (port, server)
}

#[test]
fn studio_open_registers_with_its_own_credential_and_keeps_it_out_of_the_url() {
    let (project, expected) = studio_project();
    let (_other, other_id) = studio_project();
    let (port, server) = shared_studio_server(
        other_id,
        (
            200,
            serde_json::json!({"ok": true, "projectId": expected}).to_string(),
        ),
    );
    let output = command()
        .args(["studio", "open", "--project"])
        .arg(project.path())
        .args(["--port", &port.to_string(), "--no-browser"])
        .output()
        .unwrap();
    let requests = server.join().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(
        !project
            .path()
            .join(".graphhelm/events.studio-ticket")
            .exists()
    );
    let register = &requests[0];
    assert!(register.starts_with("POST /__studio/register HTTP/1.1\r\n"));
    let body: serde_json::Value =
        serde_json::from_str(register.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(
        std::path::Path::new(body["path"].as_str().unwrap()),
        project.path().canonicalize().unwrap()
    );
    assert!(
        register
            .to_ascii_lowercase()
            .contains("authorization: bearer fixture-token")
    );
    // The link logs the page in once, on this project, with the same ticket.
    assert_eq!(
        json(&output.stdout)["data"]["url"],
        format!("http://127.0.0.1:{port}/?project={expected}")
    );
}

#[test]
fn studio_open_names_a_stopped_runtime_and_drops_the_ticket_when_the_studio_refuses_to_join() {
    let (project, _expected) = studio_project();
    let (_other, other_id) = studio_project();
    for (status, says) in [
        (409, "Runtime is not running"),
        (404, "refused to register"),
    ] {
        let (port, server) = shared_studio_server(
            other_id.clone(),
            (status, serde_json::json!({"ok": false}).to_string()),
        );
        let output = command()
            .args(["studio", "open", "--project"])
            .arg(project.path())
            .args(["--port", &port.to_string(), "--no-browser"])
            .output()
            .unwrap();
        server.join().unwrap();
        assert!(!output.status.success());
        let reply = json(&output.stdout);
        assert_eq!(reply["diagnostics"][0]["path"], "/port");
        assert!(
            reply["diagnostics"][0]["message"]
                .as_str()
                .unwrap()
                .contains(says)
        );
        assert!(
            !project
                .path()
                .join(".graphhelm/events.studio-ticket")
                .exists()
        );
        assert!(reply["data"]["url"].is_null());
    }
}

#[test]
fn studio_open_refuses_an_unavailable_listener_without_creating_a_ticket() {
    let (project, _) = studio_project();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    // Keep the port reserved, but never answer: the identity request must time out.
    let output = command()
        .args(["studio", "open", "--project"])
        .arg(project.path())
        .args(["--port", &port.to_string(), "--no-browser"])
        .timeout(std::time::Duration::from_secs(10))
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert_eq!(json(&output.stdout)["diagnostics"][0]["path"], "/port");
    assert!(
        !project
            .path()
            .join(".graphhelm/events.studio-ticket")
            .exists()
    );
    drop(listener);
}

#[test]
fn legacy_graph_parse_errors_help_and_version_keep_clap_behavior() {
    let invalid = command().args(["graph", "validate"]).output().unwrap();
    assert_eq!(invalid.status.code(), Some(2));
    assert!(invalid.stdout.is_empty());
    assert!(!invalid.stderr.is_empty());

    for arguments in [vec!["--help"], vec!["--version"]] {
        let output = command().args(arguments).output().unwrap();
        assert!(output.status.success());
        assert!(!output.stdout.is_empty());
        assert!(output.stderr.is_empty());
    }
}

#[test]
fn version_names_the_commit_this_binary_was_built_from() {
    let output = command().arg("--version").output().unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    let mut lines = text.lines();
    assert_eq!(
        lines.next(),
        Some(concat!("graphhelm ", env!("CARGO_PKG_VERSION")))
    );
    let reported = lines.next().and_then(|line| line.strip_prefix("commit "));
    // The build records the head of this checkout; a source archive has none and says `unknown`.
    let head = graphhelm_process::command("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(root())
        .output()
        .unwrap();
    if head.status.success() {
        assert_eq!(
            reported,
            Some(String::from_utf8(head.stdout).unwrap().trim())
        );
    } else {
        assert_eq!(reported, Some("unknown"));
    }
    assert_eq!(lines.next(), None);
    let short = command().arg("-V").output().unwrap();
    assert_eq!(
        String::from_utf8(short.stdout).unwrap(),
        concat!("graphhelm ", env!("CARGO_PKG_VERSION"), "\n")
    );
}

fn json(output: &[u8]) -> serde_json::Value {
    serde_json::from_slice(output).unwrap()
}

#[test]
fn validate_returns_one_json_document_and_zero_for_canonical_yaml() {
    let output = command()
        .args([
            "graph",
            "validate",
            root()
                .join("examples/graphs/software-feature.yaml")
                .to_str()
                .unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value = json(&output.stdout);
    assert_eq!(value["ok"], true);
    assert_eq!(value["command"], "graph.validate");
}

#[test]
fn lint_failure_is_json_and_exit_two() {
    let output = command()
        .args([
            "graph",
            "lint",
            root()
                .join("tests/fixtures/invalid/entrypoint.yaml")
                .to_str()
                .unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let value = json(&output.stdout);
    assert_eq!(value["diagnostics"][0]["code"], "GHG001_ENTRYPOINT_UNKNOWN");
    let source = value["diagnostics"][0]["source"].as_str().unwrap();
    assert!(
        !source.contains(root().to_string_lossy().as_ref()),
        "#592: error-path diagnostic must not carry the local repo prefix: {source}"
    );
}

#[test]
fn json_graph_hash_matches_yaml_hash() {
    let directory = tempfile::tempdir().unwrap();
    let yaml_path = root().join("examples/graphs/software-feature.yaml");
    let yaml: serde_json::Value =
        serde_yaml_ng::from_str(&std::fs::read_to_string(&yaml_path).unwrap()).unwrap();
    let json_path = directory.path().join("graph.json");
    std::fs::write(&json_path, serde_json::to_vec_pretty(&yaml).unwrap()).unwrap();
    let yaml_output = command()
        .args(["graph", "hash", yaml_path.to_str().unwrap()])
        .output()
        .unwrap();
    let json_output = command()
        .args(["graph", "hash", json_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(yaml_output.status.success());
    assert!(json_output.status.success());
    assert_eq!(
        json(&yaml_output.stdout)["data"]["hash"],
        json(&json_output.stdout)["data"]["hash"]
    );
}

#[test]
fn secret_values_are_never_echoed_or_persisted_by_cli_preflight() {
    let directory = tempfile::tempdir().unwrap();
    let mut graph =
        graphhelm_schema::load_graph(&root().join("examples/graphs/software-feature.yaml"))
            .unwrap()
            .graph;
    graph
        .spec
        .nodes
        .get_mut("implement")
        .unwrap()
        .properties
        .insert("apiKey".into(), serde_json::json!("TOP-SECRET-DO-NOT-ECHO"));
    let graph_path = directory.path().join("secret.json");
    std::fs::write(&graph_path, serde_json::to_vec(&graph).unwrap()).unwrap();

    for subcommand in ["validate", "hash"] {
        let output = command()
            .args(["graph", subcommand, graph_path.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(output.status.success());
        assert!(!String::from_utf8_lossy(&output.stdout).contains("TOP-SECRET"));
    }

    let events = directory.path().join("events.jsonl");
    let output = command()
        .args([
            "graph",
            "simulate",
            graph_path.to_str().unwrap(),
            "--events",
            events.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        json(&output.stdout)["diagnostics"][0]["code"],
        "GHG008_INLINE_SECRET"
    );
    assert!(!events.exists());
}

#[test]
fn invalid_schema_payload_is_redacted_from_stdout_and_stderr() {
    let directory = tempfile::tempdir().unwrap();
    let graph = graphhelm_schema::load_graph(&root().join("examples/graphs/software-feature.yaml"))
        .unwrap()
        .graph;
    let mut document = serde_json::to_value(graph).unwrap();
    document["metadata"]["version"] = serde_json::json!("TOP-SECRET-DO-NOT-ECHO");
    let graph_path = directory.path().join("invalid-secret.json");
    std::fs::write(&graph_path, serde_json::to_vec(&document).unwrap()).unwrap();

    let output = command()
        .args(["graph", "validate", graph_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stderr.is_empty());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(!stdout.contains("TOP-SECRET"));
    assert_eq!(
        json(&output.stdout)["diagnostics"][0]["code"],
        "GHS002_SCHEMA"
    );
}

#[test]
fn simulate_then_fresh_process_replay_reconstructs_terminal_state() {
    let directory = tempfile::tempdir().unwrap();
    let events = directory.path().join("events.jsonl");
    let graph = root().join("examples/graphs/software-feature.yaml");
    let simulated = command()
        .args([
            "graph",
            "simulate",
            graph.to_str().unwrap(),
            "--events",
            events.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        simulated.status.success(),
        "{}",
        String::from_utf8_lossy(&simulated.stderr)
    );
    assert_eq!(json(&simulated.stdout)["data"]["status"], "completed");

    let replayed = command()
        .args(["graph", "replay", "--events", events.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        replayed.status.success(),
        "{}",
        String::from_utf8_lossy(&replayed.stderr)
    );
    let projection = json(&replayed.stdout);
    assert_eq!(projection["data"]["simulationStatus"], "completed");
    assert!(projection["data"]["currentGraph"].is_null());
}

/// #192: a warning-only lint pass (no errors) was computed and then silently dropped on the
/// success path — `diagnostics.extend(report.warnings)` lived only inside the `!errors.is_empty()`
/// branch, so a graph that lints clean except for warnings reached `ok: true` with an empty
/// `diagnostics` array, even though the lint pass had genuinely found something.
///
/// `manual-override-deploy.yaml` is the fixture, not one invented for this test: `deploy` and
/// `implementation` both lack `timeoutSeconds` (GHG101) and declare no customs budget while able
/// to park (GHG102) — `graph lint` against it reports zero errors and four warnings, confirmed by
/// running it directly before writing this assertion.
#[test]
fn a_warning_only_lint_pass_reaches_the_caller_on_a_successful_simulate() {
    let directory = tempfile::tempdir().unwrap();
    let events = directory.path().join("events.jsonl");
    let graph = root().join("examples/graphs/manual-override-deploy.yaml");
    let simulated = command()
        .args([
            "graph",
            "simulate",
            graph.to_str().unwrap(),
            "--events",
            events.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        simulated.status.success(),
        "{}",
        String::from_utf8_lossy(&simulated.stderr)
    );
    let reply = json(&simulated.stdout);
    assert_eq!(reply["data"]["status"], "completed");
    let diagnostics = reply["diagnostics"].as_array().expect("diagnostics array");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic["code"] == "GHG101_DEFAULT_TIMEOUT"),
        "a clean-but-warned lint pass must still reach the caller on success: {reply}"
    );
    assert!(
        diagnostics
            .iter()
            .all(|diagnostic| diagnostic["severity"] == "warning"),
        "no error exists in this fixture's lint pass, so nothing here should be one: {reply}"
    );
    let root_prefix = root().to_string_lossy().into_owned();
    assert!(
        diagnostics.iter().all(|diagnostic| {
            !diagnostic["source"]
                .as_str()
                .unwrap()
                .contains(&root_prefix)
        }),
        "#592: a warning that now reaches the caller (per #575) must not carry the local repo prefix: {reply}"
    );
}

#[test]
fn replay_requires_explicit_scope_and_stream_when_repository_has_multiple_streams() {
    let directory = tempfile::tempdir().unwrap();
    let repository = directory.path().join("repository-v1");
    for graph in ["software-feature.yaml", "research-to-publish.yaml"] {
        let output = command()
            .args([
                "graph",
                "simulate",
                root().join("examples/graphs").join(graph).to_str().unwrap(),
                "--events",
                repository.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{graph}: {}",
            String::from_utf8_lossy(&output.stdout)
        );
    }

    let ambiguous = command()
        .args(["graph", "replay", "--events", repository.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(ambiguous.status.code(), Some(3));
    assert_eq!(
        json(&ambiguous.stdout)["diagnostics"][0]["code"],
        "GHE010_STREAM_SELECTION_REQUIRED"
    );

    let selected = command()
        .args([
            "graph",
            "replay",
            "--events",
            repository.to_str().unwrap(),
            "--workspace",
            "workspace-local",
            "--project",
            "project-local",
            "--execution",
            "exec_feature",
            "--stream",
            "exec_feature",
        ])
        .output()
        .unwrap();
    assert!(
        selected.status.success(),
        "{}",
        String::from_utf8_lossy(&selected.stdout)
    );
    assert_eq!(json(&selected.stdout)["data"]["streamId"], "exec_feature");
}

#[test]
fn draft_apply_fails_closed_without_external_key_provider_and_does_not_mutate() {
    let directory = tempfile::tempdir().unwrap();
    let base = root().join("examples/graphs/software-feature.yaml");
    let loaded = graphhelm_schema::load_graph(&base).unwrap();
    let draft = graphhelm_protocols::GraphDraft {
        id: "draft-1".into(),
        expected_version: loaded.graph.metadata.version,
        expected_hash: Some(graphhelm_graph::semantic_hash(&loaded.graph).unwrap()),
        expected_safe_hash: None,
        operations: vec![graphhelm_protocols::DraftOperation::RemoveNode { id: "docs".into() }],
        manual_override: None,
    };
    let draft_path = directory.path().join("draft.json");
    std::fs::write(&draft_path, serde_json::to_vec(&draft).unwrap()).unwrap();
    let repository = directory.path().join("repository-v1");

    let output = command()
        .args([
            "graph",
            "draft",
            "apply",
            base.to_str().unwrap(),
            draft_path.to_str().unwrap(),
            "--actor",
            "owner-local",
            "--events",
            repository.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(3));
    let diagnostics = json(&output.stdout)["diagnostics"]
        .as_array()
        .expect("diagnostics array")
        .clone();
    assert_eq!(diagnostics[0]["code"], "GHK001_KEY_UNAVAILABLE");
    // #192: software-feature.yaml lints clean (zero errors) but with warnings (GHG101/GHG102 on
    // several nodes) — this command is fail-closed by design and never reaches a real success,
    // but those warnings were genuinely computed and must still reach the caller, appended after
    // the key-unavailable diagnostic rather than lost because the eventual failure is unrelated.
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic["code"] == "GHG101_DEFAULT_TIMEOUT"),
        "the lint warnings this fixture produces must still reach the caller: {diagnostics:?}"
    );
    assert!(!repository.exists());
}

#[test]
fn draft_apply_rejects_legacy_event_file_before_key_provider_diagnostic() {
    let directory = tempfile::tempdir().unwrap();
    let base = root().join("examples/graphs/software-feature.yaml");
    let loaded = graphhelm_schema::load_graph(&base).unwrap();
    let draft = graphhelm_protocols::GraphDraft {
        id: "draft-1".into(),
        expected_version: loaded.graph.metadata.version,
        expected_hash: Some(graphhelm_graph::semantic_hash(&loaded.graph).unwrap()),
        expected_safe_hash: None,
        operations: vec![graphhelm_protocols::DraftOperation::RemoveNode { id: "docs".into() }],
        manual_override: None,
    };
    let draft_path = directory.path().join("draft.json");
    std::fs::write(&draft_path, serde_json::to_vec(&draft).unwrap()).unwrap();
    let legacy = directory.path().join("events.jsonl");
    std::fs::write(&legacy, b"{\"legacy\":true}\n").unwrap();

    let output = command()
        .args([
            "graph",
            "draft",
            "apply",
            base.to_str().unwrap(),
            draft_path.to_str().unwrap(),
            "--actor",
            "owner-local",
            "--events",
            legacy.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(3));
    assert_eq!(
        json(&output.stdout)["diagnostics"][0]["code"],
        "GHE007_UNSUPPORTED_FORMAT"
    );
    assert_eq!(std::fs::read(&legacy).unwrap(), b"{\"legacy\":true}\n");
}

/// #1049: a node is the TASK, so more than one agent may work it. The crew has to survive the
/// whole authored journey and not merely the schema: `graph validate` -> `graph lint` ->
/// `graph hash` -> `graph simulate`. The example is derived from the canonical one rather than
/// checked in beside it, so the crew is proven on a real graph without moving any committed
/// semantic hash.
#[test]
fn a_node_worked_by_a_crew_crosses_the_authored_journey() {
    let directory = tempfile::tempdir().unwrap();
    let graph = graphhelm_schema::load_graph(&root().join("examples/graphs/software-feature.yaml"))
        .unwrap()
        .graph;
    let mut document = serde_json::to_value(graph).unwrap();
    document["spec"]["nodes"]["map_repository"]["agents"] = serde_json::json!([
        {"ref": "project/security-reviewer@3"},
        {"ref": "project/scribe@2"}
    ]);
    let graph_path = directory.path().join("crew.json");
    std::fs::write(&graph_path, serde_json::to_vec(&document).unwrap()).unwrap();
    let path = graph_path.to_str().unwrap();

    for subcommand in ["validate", "lint", "hash"] {
        let output = command()
            .args(["graph", subcommand, path])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "graph {subcommand}: {}",
            String::from_utf8_lossy(&output.stdout)
        );
        assert_eq!(json(&output.stdout)["ok"], true);
    }

    let events = directory.path().join("events.jsonl");
    let simulated = command()
        .args([
            "graph",
            "simulate",
            path,
            "--events",
            events.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        simulated.status.success(),
        "{}",
        String::from_utf8_lossy(&simulated.stdout)
    );
    assert_eq!(json(&simulated.stdout)["data"]["status"], "completed");
}
