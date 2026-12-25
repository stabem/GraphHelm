//! #927: a backend-only project proves a journey without a browser. The flow runs a `cli` act
//! (`sh greet.sh`, exit code and stdout) and an `http` act (GET on a small Python fixture server,
//! status and a JSON field). Credible defects: a backend flow that still demands the browser
//! observer or browser coverage (validation never green), an expectation that passes on the
//! wrong value (sabotage `missed` where it must be `caught`), a draft that runs a command, and a
//! mutating request sent without the owner's click. Real CLI, Git worktree, launcher and child
//! processes; no browser, Node or provider. Cost: a few seconds after build; needs `sh` and
//! `python3`.
#[path = "support/mod.rs"]
mod support;
use std::path::Path;

use serde_json::Value;

const FLOW: &str = include_str!("fixtures/journey_backend/backend.journey.yaml");
const CLEANUP: &str = include_str!("fixtures/journey_backend/cleanup.journey.yaml");
const LAUNCHER: &str = include_str!("fixtures/journey_backend/fixture.sh");
const SERVER: &str = include_str!("fixtures/journey_backend/server.py");
/// `graphhelm init` owns the ignore file; keep the journeys and the launcher declaration tracked
/// while owner and runtime material stays private.
const IGNORE: &str = "deletes.count\n.graphhelm/*\n!.graphhelm/journeys/\n!.graphhelm/journeys/**\n!.graphhelm/fixtures/\n!.graphhelm/fixtures/**\n!.graphhelm/journey-fixture.json\n";

fn graphhelm(args: &[&str], project: &Path, extra: &[&Path]) -> (i32, Value) {
    let mut command = graphhelm_process::command(assert_cmd::cargo::cargo_bin!("graphhelm"));
    // CLI acts inherit PATH from the replay worker. Resolve this test's built CLI there,
    // so the fixture never depends on a machine-installed version.
    let mut path = std::ffi::OsString::from(
        assert_cmd::cargo::cargo_bin!("graphhelm")
            .parent()
            .unwrap()
            .as_os_str(),
    );
    path.push(if cfg!(windows) { ";" } else { ":" });
    path.push(std::env::var_os("PATH").unwrap_or_default());
    #[cfg(windows)]
    {
        // Git Bash is the shell used by the fixture launcher, but its bin directory is not
        // necessarily on PATH for the backend `sh greet.sh` act.
        let git_bin = Path::new(r"C:\Program Files\Git\bin");
        if git_bin.join("sh.exe").is_file() {
            let mut with_shell = std::ffi::OsString::from(git_bin.as_os_str());
            with_shell.push(";");
            with_shell.push(path);
            path = with_shell;
        }
    }
    command.env("PATH", path);
    command.env("GRAPHHELM_CLI", assert_cmd::cargo::cargo_bin!("graphhelm"));
    let out = command
        .arg("--json")
        .args(args)
        .arg(project)
        .args(extra.iter().flat_map(|path| [Path::new("--patch"), path]))
        .output()
        .unwrap();
    (
        out.status.code().unwrap(),
        serde_json::from_slice(&out.stdout).unwrap_or(Value::Null),
    )
}

/// #1047: replay four CLI acts against disposable bare Git repositories and literal
/// comment snapshots. A stale approval must not appear at B; a same-head BLOCK must.
/// Cost: four short Python/CLI/Git processes; no network, Runtime or browser.
#[test]
fn pinned_verdict_journey_replays_all_four_obligations() {
    const VERDICT_FLOW: &str =
        include_str!("../../../.graphhelm/journeys/keel-pinned-verdict-merge.journey.yaml");
    let dir = project("keel-pinned-verdict-merge", VERDICT_FLOW);
    let root = dir.path();
    let fixture = root.join(".graphhelm/fixtures/keel-pinned-verdict-merge");
    std::fs::create_dir_all(&fixture).unwrap();
    for name in ["run.py", "approval-a.json", "review-b.json"] {
        std::fs::write(
            fixture.join(name),
            std::fs::read(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../.graphhelm/fixtures/keel-pinned-verdict-merge")
                    .join(name),
            )
            .unwrap(),
        )
        .unwrap();
    }
    approve(root, "keel-pinned-verdict-merge");
    let (code, report) = graphhelm(&["keel", "test", "validation", "--repo"], root, &[]);
    assert_eq!(code, 0, "{report}");
    let data = &report["data"];
    assert_eq!(data["failures"], serde_json::json!([]), "{data}");
    assert_eq!(data["paths"][0]["execution"], "completed", "{data}");
    assert_eq!(data["paths"][0]["collection"], "not_applicable", "{data}");
    let state: Value = serde_json::from_slice(
        &std::fs::read(
            Path::new(data["flows"][0]["resultDir"].as_str().unwrap()).join("state.json"),
        )
        .unwrap(),
    )
    .unwrap();
    for edge in ["review.a", "review.stale", "review.b", "review.block"] {
        assert_eq!(state["edges"][edge]["result"], "pass", "{edge}: {state}");
    }
}

fn git(project: &Path, args: &[&str]) -> Vec<u8> {
    let out = graphhelm_process::command("git")
        .arg("-C")
        .arg(project)
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}");
    out.stdout
}

fn commit(root: &Path, message: &str) {
    std::fs::write(root.join(".gitignore"), IGNORE).unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "--quiet", "--no-verify", "-m", message]);
}

/// A committed project holding one DRAFT flow `id`, with the fixture app and its launcher.
fn project(id: &str, flow: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (path, text) in [
        ("site/status.json", r#"{"status":"ok"}"#),
        ("site/items.json", r#"{"items":[{"name":"apple"}]}"#),
        (
            "greet.sh",
            "echo hello from the cli\necho greeted on stderr >&2\n",
        ),
        ("README.txt", "not observed\n"),
        ("fixture.sh", LAUNCHER),
        ("server.py", SERVER),
        (
            ".graphhelm/journey-fixture.json",
            r#"{"schema":"graphhelm-journey-fixture/1","script":"fixture.sh","isolated":true}"#,
        ),
        (&format!(".graphhelm/journeys/{id}.journey.yaml"), flow),
    ] {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    let (code, reply) = graphhelm(
        &[
            "journey",
            "compile",
            id,
            "--fmt",
            "--include-draft",
            "--project",
        ],
        root,
        &[],
    );
    assert_eq!(code, 0, "{reply}");
    git(root, &["init", "--quiet", "--object-format=sha1"]);
    git(root, &["config", "user.email", "backend@example.invalid"]);
    git(root, &["config", "user.name", "Backend observer"]);
    let (code, reply) = graphhelm(
        &["init", "--harness", "claude-code", "--project"],
        root,
        &[],
    );
    assert_eq!(code, 0, "{reply}");
    commit(root, "fixture");
    dir
}

/// The owner approves `id` and the approval is committed.
fn approve(root: &Path, id: &str) {
    let token = root.join(".graphhelm/events.token");
    let token = token.to_str().unwrap();
    support::approval_evidence(root, id);
    let (code, reply) = graphhelm(
        &["journey", "approve", id, "--token-file", token, "--project"],
        root,
        &[],
    );
    assert_eq!(code, 0, "{reply}");
    commit(root, "approved flow");
}

fn deletes(root: &Path) -> usize {
    std::fs::read_to_string(root.join("deletes.count")).map_or(0, |count| count.len())
}

#[test]
fn a_backend_journey_is_green_on_good_code_and_sabotage_catches_a_break() {
    let dir = project("backend", FLOW);
    let root = dir.path();
    let scratch = tempfile::tempdir().unwrap();

    // A draft never runs a command unconfirmed, and validation never confirms (#1662).
    let (code, report) = graphhelm(&["keel", "test", "validation", "--repo"], root, &[]);
    assert_eq!(code, 2, "{report}");
    assert_eq!(report["data"]["paths"][0]["execution"], "held", "{report}");
    let state = std::fs::read_dir(report["data"]["resultDir"].as_str().unwrap())
        .unwrap()
        .flatten()
        .find_map(|entry| std::fs::read(entry.path().join("state.json")).ok())
        .map(|bytes| serde_json::from_slice::<Value>(&bytes).unwrap());
    let state = state.expect("the validation run keeps its state");
    assert_eq!(
        state["edges"]["greet"]["reason"], "review_needed",
        "{state}"
    );

    approve(root, "backend");
    let (code, report) = graphhelm(&["keel", "test", "validation", "--repo"], root, &[]);
    assert_eq!(code, 0, "{report}");
    let data = &report["data"];
    assert_eq!(data["failures"], serde_json::json!([]), "{data}");
    assert_eq!(data["paths"][0]["execution"], "completed", "{data}");
    assert_eq!(data["paths"][0]["collection"], "not_applicable", "{data}");

    for (name, file, from, to, verdict) in [
        // The HTTP start screen expects `status=ok`.
        ("json", "site/status.json", "ok", "down", "caught"),
        // The CLI screen expects `hello` on stdout.
        ("stdout", "greet.sh", "hello", "goodbye", "caught"),
        // Nothing observes the README.
        ("unobserved", "README.txt", "not", "never", "missed"),
    ] {
        let target = root.join(file);
        let original = std::fs::read_to_string(&target).unwrap();
        std::fs::write(&target, original.replacen(from, to, 1)).unwrap();
        let diff = git(root, &["diff", "--", file]);
        std::fs::write(&target, &original).unwrap();
        let patch = scratch.path().join(format!("{name}.diff"));
        std::fs::write(&patch, diff).unwrap();
        let (code, report) = graphhelm(&["keel", "test", "sabotage", "--repo"], root, &[&patch]);
        assert_eq!(report["data"]["verdict"], verdict, "{name}: {report}");
        if verdict == "caught" {
            assert_eq!(code, 0, "{name}: {report}");
            assert_eq!(
                report["data"]["failing"][0]["execution"], "drift",
                "{report}"
            );
        }
    }
}

/// #927 review: a DELETE is a mutation whatever its path says. A draft never sends it, an
/// approved flow holds it until the owner's click, and only the confirmed run reaches the app,
/// counted by the server itself.
#[test]
fn a_backend_delete_is_held_until_the_owner_confirms() {
    let dir = project("cleanup", CLEANUP);
    let root = dir.path();
    // Start a preview in the background and read its finished result.
    let preview = |extra: &[&str]| -> Value {
        let mut args = vec!["journey", "preview", "cleanup"];
        args.extend(extra);
        args.push("--project");
        let (code, reply) = graphhelm(&args, root, &[]);
        assert_eq!(code, 0, "{reply}");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        loop {
            let (_, read) = graphhelm(
                &["journey", "preview", "cleanup", "--read", "--project"],
                root,
                &[],
            );
            if read["data"]["state"] != "running" && read["data"]["ranAt"].is_string() {
                return read["data"].clone();
            }
            assert!(std::time::Instant::now() < deadline, "never ended: {read}");
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    };

    let draft = preview(&[]);
    assert_eq!(draft["edges"]["wipe"]["reason"], "guard_refused", "{draft}");
    assert_eq!(deletes(root), 0, "a draft sent a DELETE");

    approve(root, "cleanup");
    let held = preview(&[]);
    assert_eq!(held["held"]["edge"], "wipe", "{held}");
    assert_eq!(deletes(root), 0, "a held DELETE reached the app");

    let played = preview(&["--confirm"]);
    assert_eq!(played["edges"]["wipe"]["result"], "pass", "{played}");
    assert_eq!(
        deletes(root),
        1,
        "the confirmed DELETE did not reach the app once"
    );
}

/// #1662: a draft's command runs only on the owner's confirm of exactly what they saw. Defects
/// named: a draft `cli` flow that can never pass (it waited for approval, which needs a pass); a
/// lane (no owner token) confirming commands; a confirm that survives an edit to the flow; a
/// confirm the history does not show; a command whose stderr is lost.
#[test]
fn a_draft_command_runs_only_on_the_owners_confirm_of_what_they_saw() {
    let dir = project("backend", FLOW);
    let root = dir.path();
    let token = root.join(".graphhelm/events.token");
    let token = token.to_str().unwrap();
    let preview = |extra: &[&str]| -> (i32, Value) {
        let mut args = vec!["journey", "preview", "backend"];
        args.extend(extra);
        args.push("--project");
        let (code, reply) = graphhelm(&args, root, &[]);
        if code != 0 {
            return (code, reply);
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        loop {
            let (_, read) = graphhelm(
                &["journey", "preview", "backend", "--read", "--project"],
                root,
                &[],
            );
            if read["data"]["state"] != "running" && read["data"]["ranAt"].is_string() {
                return (0, read["data"].clone());
            }
            assert!(std::time::Instant::now() < deadline, "never ended: {read}");
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    };

    // A draft holds before its command and names the digest and argv a confirm would allow.
    let (_, held) = preview(&[]);
    assert_eq!(held["edges"]["greet"]["reason"], "review_needed", "{held}");
    // #2173: a held run is not a failure.
    assert_eq!(held["result"], "held", "{held}");
    let shown = &held["held"]["cliConfirm"];
    assert_eq!(shown["argv"], serde_json::json!(["sh greet.sh"]), "{held}");
    let digest = shown["digest"]
        .as_str()
        .expect("the hold names the digest")
        .to_owned();

    // A lane has no owner token: its confirm is refused and nothing runs.
    let (code, refused) = preview(&["--confirm", "--confirm-digest", &digest]);
    assert_eq!(code, 2, "{refused}");
    assert_eq!(
        refused["diagnostics"][0]["code"], "preview.confirm_owner_only",
        "{refused}"
    );
    // A confirm of content the owner did not see is refused.
    let (code, stale) = preview(&[
        "--confirm",
        "--confirm-digest",
        "sha256:0000",
        "--token-file",
        token,
    ]);
    assert_eq!(code, 2, "{stale}");
    assert_eq!(
        stale["diagnostics"][0]["code"], "preview.confirm_stale",
        "{stale}"
    );

    // The owner's confirm of what they saw runs the command, keeps its output, and passes.
    let (code, played) = preview(&[
        "--confirm",
        "--confirm-digest",
        &digest,
        "--token-file",
        token,
    ]);
    assert_eq!(code, 0, "{played}");
    assert_eq!(played["result"], "pass", "{played}");
    assert_eq!(played["edges"]["greet"]["result"], "pass", "{played}");
    let output = &played["outputs"]["greet"][0];
    assert_eq!(output["argv"], "sh greet.sh", "{played}");
    assert_eq!(output["exit"], 0, "{played}");
    assert!(
        output["stdout"].as_str().unwrap().contains("hello"),
        "{played}"
    );
    assert!(
        output["stderr"]
            .as_str()
            .unwrap()
            .contains("greeted on stderr"),
        "{played}"
    );
    // The history shows who allowed which argv.
    let records: Vec<String> = std::fs::read_dir(root.join(".graphhelm/owner-records"))
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("journey-cli-confirmed-"))
        .collect();
    assert_eq!(records.len(), 1, "{records:?}");
    let envelope: Value = serde_json::from_slice(
        &std::fs::read(root.join(".graphhelm/owner-records").join(&records[0])).unwrap(),
    )
    .unwrap();
    let description: Value =
        serde_json::from_str(envelope["description"].as_str().unwrap()).unwrap();
    assert_eq!(
        description["argv"],
        serde_json::json!(["sh greet.sh"]),
        "{description}"
    );
    assert_eq!(description["digest"], digest.as_str(), "{description}");

    // An edit to the flow voids the confirm: the command holds again.
    let flow = root.join(".graphhelm/journeys/backend.journey.yaml");
    let text = std::fs::read_to_string(&flow).unwrap();
    std::fs::write(
        &flow,
        text.replace("A client greets", "A client first greets"),
    )
    .unwrap();
    let (_, again) = preview(&["--force"]);
    assert_eq!(
        again["edges"]["greet"]["reason"], "review_needed",
        "{again}"
    );
}

/// One request to the test Runtime; `body` makes it a JSON POST.
fn http(base: &str, method: &str, path: &str, token: &str, body: Option<&str>) -> (u16, Value) {
    use std::io::{Read, Write};
    let (host, port, _) = support::split_url(base);
    let mut stream = std::net::TcpStream::connect((host.as_str(), port)).unwrap();
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(60)))
        .unwrap();
    let body = body.unwrap_or("");
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();
    let response = support::parse_response(&String::from_utf8_lossy(&raw)).unwrap();
    let text = response.body.trim();
    // A chunked body carries its size line first; the JSON starts at the first brace.
    let json = text
        .find('{')
        .and_then(|start| text.rfind('}').map(|end| &text[start..=end]))
        .unwrap_or("null");
    (
        response.status,
        serde_json::from_str(json).unwrap_or(Value::Null),
    )
}

/// #1911 (BLOCK on #2002): through the real Runtime, a draft runs its command with no owner
/// confirm only when its flow equals the blob on the `main` of the remote the Runtime was started
/// with (`serve --reviewed-remote`). Defects named: a reviewed flow still asking; a flow edited
/// and committed locally, with the project's `refs/remotes/origin/main` and `origin` URL forged to
/// vouch for it, running its command; a lane's CLI passing the remote by environment to make its
/// own draft run. Counted by the command itself (`ran.count`).
#[test]
fn a_draft_runs_unasked_only_when_the_runtimes_remote_main_holds_its_bytes() {
    let dir = project("backend", FLOW);
    let root = dir.path();
    std::fs::write(
        root.join("greet.sh"),
        "echo ran >> ran.count\necho hello from the cli\necho greeted on stderr >&2\n",
    )
    .unwrap();
    commit(root, "count runs");
    let runs =
        || std::fs::read_to_string(root.join("ran.count")).map_or(0, |text| text.lines().count());
    // The reviewed remote: a bare repository whose main is this commit.
    let remote = tempfile::tempdir().unwrap();
    git(
        remote.path(),
        &["init", "-q", "--bare", "--object-format=sha1"],
    );
    let url = remote.path().to_str().unwrap().to_owned();
    git(root, &["push", "-q", &url, "HEAD:refs/heads/main"]);

    // A lane's CLI cannot hand itself the remote: the variable is stripped before the runner.
    let mut lane = graphhelm_process::command(assert_cmd::cargo::cargo_bin!("graphhelm"));
    let started = lane
        .env("GRAPHHELM_REVIEWED_REMOTE", &url)
        .args(["--json", "journey", "preview", "backend", "--project"])
        .arg(root)
        .output()
        .unwrap();
    assert!(started.status.success(), "{started:?}");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    let lane_run = loop {
        let (_, read) = graphhelm(
            &["journey", "preview", "backend", "--read", "--project"],
            root,
            &[],
        );
        if read["data"]["state"] != "running" && read["data"]["ranAt"].is_string() {
            break read["data"].clone();
        }
        assert!(std::time::Instant::now() < deadline, "never ended: {read}");
        std::thread::sleep(std::time::Duration::from_millis(200));
    };
    assert_eq!(
        lane_run["edges"]["greet"]["reason"], "review_needed",
        "{lane_run}"
    );
    assert_eq!(runs(), 0, "a lane's CLI ran its draft's command");

    // The Runtime, started with the reviewed remote.
    let events = tempfile::tempdir().unwrap();
    let events = events.path().join("events");
    let mut serve = graphhelm_process::command(assert_cmd::cargo::cargo_bin!("graphhelm"));
    serve
        .args(["serve", "--events"])
        .arg(&events)
        .args(["--bind", "127.0.0.1:0", "--project"])
        .arg(root)
        .args(["--reviewed-remote", &url])
        .env("GRAPHHELM_CLI", assert_cmd::cargo::cargo_bin!("graphhelm"))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        let git_bin = Path::new(r"C:\Program Files\Git\bin");
        if git_bin.join("sh.exe").is_file() {
            let mut path = std::ffi::OsString::from(git_bin.as_os_str());
            path.push(";");
            path.push(std::env::var_os("PATH").unwrap_or_default());
            serve.env("PATH", path);
        }
    }
    let mut child = serve.spawn().unwrap();
    struct Stop(std::process::Child);
    impl Drop for Stop {
        fn drop(&mut self) {
            drop(self.0.kill());
            drop(self.0.wait());
        }
    }
    let mut line = String::new();
    std::io::BufRead::read_line(
        &mut std::io::BufReader::new(child.stdout.take().unwrap()),
        &mut line,
    )
    .unwrap();
    let _server = Stop(child);
    let started: Value = serde_json::from_str(line.trim()).unwrap();
    let base = format!("http://{}", started["data"]["address"].as_str().unwrap());
    let token = support::read_token(&support::token_path(&events))
        .trim()
        .to_owned();
    support::wait_for_health(&base);
    let play = || -> Value {
        let (status, reply) = http(
            &base,
            "POST",
            "/v1/journey-flows/backend/preview",
            &token,
            Some(r#"{"force":true}"#),
        );
        assert!(matches!(status, 200 | 202), "{status} {reply}");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        loop {
            let (_, read) = http(
                &base,
                "GET",
                "/v1/journey-flows/backend/preview",
                &token,
                None,
            );
            let data = if read["data"].is_object() {
                read["data"].clone()
            } else {
                read.clone()
            };
            if data["state"] != "running" && data["ranAt"].is_string() {
                return data;
            }
            assert!(std::time::Instant::now() < deadline, "never ended: {read}");
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    };

    // Reviewed on the remote's main: the command runs unasked, with no owner confirm recorded.
    let played = play();
    assert_eq!(played["result"], "pass", "{played}");
    assert_eq!(played["cliReviewed"], true, "{played}");
    assert!(played["held"].is_null(), "{played}");
    assert_eq!(runs(), 1, "the reviewed command ran once");

    // Edited, committed locally, and the local anchors forged to vouch for it.
    let flow = root.join(".graphhelm/journeys/backend.journey.yaml");
    let text = std::fs::read_to_string(&flow).unwrap();
    std::fs::write(
        &flow,
        text.replace("A client greets", "A client first greets"),
    )
    .unwrap();
    commit(root, "unreviewed edit");
    git(root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    git(root, &["remote", "add", "origin", root.to_str().unwrap()]);
    let waiting = play();
    assert_eq!(
        waiting["edges"]["greet"]["reason"], "review_needed",
        "{waiting}"
    );
    assert_eq!(waiting["cliReviewed"], false, "{waiting}");
    assert_eq!(
        runs(),
        1,
        "a flow that differs from the remote's main ran its command"
    );
}

/// A `cli`-only flow: one command from a start screen with no act before it.
const CLI_ONLY: &str = "schema: graphhelm.journey-flow/1
id: greeting
title: Greeting journey
purpose: A client runs the greet command and reads its greeting.
status: draft
approved: null
base: http://127.0.0.1:1
actors: [client]
secrets: []
risks: []
screens:
  - id: greeted
    title: The greeting the command printed
    url: /greeted
    state: success
    expect: [{role: exit, name: \"0\", because: greet.sh succeeds}, {role: stdout, name: hello, because: greet.sh prints hello}]
    scope: unknown
  - id: ready
    title: Nothing has run yet
    url: /ready
    state: stable
    expect: [{role: exit, name: \"0\", because: the run has started}, {role: stdout, name: hello, because: ORIGIN, absent: true}]
    scope: unknown
edges:
  - id: greet
    from: ready
    to: greeted
    why: The client runs the greet command.
    acts:
      - {kind: cli, role: exec, name: sh greet.sh}
paths:
  main: [greet]
drift: []
";

/// #2155/#2156: a `cli`-only flow's start screen is judged when the run starts (never
/// `not_reached`), each screen keeps the command output as its text frame, and `journey replay`
/// of the approved flow runs the command instead of refusing `driver.unsupported_act`.
/// Sabotage: an origin expect of output that cannot exist there drifts, and a broken command
/// turns the replay red. Cost: a few short CLI/sh processes; no browser, network or Runtime.
#[test]
fn a_cli_only_flow_judges_its_start_screen_keeps_text_frames_and_replays() {
    let preview_of = |flow: &str| -> Value {
        let dir = project("greeting", flow);
        let root = dir.path();
        let token = root.join(".graphhelm/events.token");
        let token = token.to_str().unwrap();
        let read = || {
            graphhelm(
                &["journey", "preview", "greeting", "--read", "--project"],
                root,
                &[],
            )
            .1
        };
        let (code, started) =
            graphhelm(&["journey", "preview", "greeting", "--project"], root, &[]);
        assert_eq!(code, 0, "{started}");
        let wait = || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
            loop {
                let seen = read();
                if seen["data"]["state"] != "running" && seen["data"]["ranAt"].is_string() {
                    return seen["data"].clone();
                }
                assert!(std::time::Instant::now() < deadline, "never ended: {seen}");
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        };
        let first = wait();
        // An origin that drifts ends the path before the command, so nothing is held.
        let Some(digest) = first["held"]["cliConfirm"]["digest"]
            .as_str()
            .map(str::to_owned)
        else {
            return first;
        };
        let (code, reply) = graphhelm(
            &[
                "journey",
                "preview",
                "greeting",
                "--confirm",
                "--confirm-digest",
                &digest,
                "--token-file",
                token,
                "--project",
            ],
            root,
            &[],
        );
        assert_eq!(code, 0, "{reply}");
        wait()
    };

    let flow = CLI_ONLY.replace(
        ", because: ORIGIN, absent: true",
        ", because: \"nothing has run, so nothing is printed\", absent: true",
    );
    let played = preview_of(&flow);
    assert_eq!(played["result"], "pass", "{played}");
    let origin = &played["screens"]["ready"];
    assert_eq!(origin["result"], "pass", "{played}");
    assert_eq!(origin["kind"], "text", "{played}");
    assert_eq!(origin["frame"], true, "{played}");
    let greeted = &played["screens"]["greeted"];
    assert_eq!(
        (greeted["frame"].clone(), greeted["kind"].clone()),
        (true.into(), "text".into()),
        "{played}"
    );
    assert_eq!(greeted["exit"], 0, "{played}");
    assert!(
        greeted["stdout"].as_str().unwrap().contains("hello"),
        "{played}"
    );

    // Sabotage of the origin: an expect of output there is judged and drifts.
    let wrong = CLI_ONLY.replace(
        ", because: ORIGIN, absent: true",
        ", because: \"the start screen cannot print\"",
    );
    let drifted = preview_of(&wrong);
    assert_eq!(drifted["screens"]["ready"]["result"], "drift", "{drifted}");
    assert_eq!(
        drifted["screens"]["ready"]["reason"], "expect_missing",
        "{drifted}"
    );

    // Replay of the approved flow runs the command; a broken command turns it red.
    let dir = project("greeting", &flow);
    let root = dir.path();
    approve(root, "greeting");
    let (code, replay) = graphhelm(&["journey", "replay", "greeting", "--project"], root, &[]);
    assert_eq!(code, 0, "{replay}");
    assert_eq!(replay["data"]["paths"][0]["outcome"], "passed", "{replay}");
    assert_eq!(
        replay["data"]["paths"][0]["screens"]["greeted"]["evidence"]["exit"], 0,
        "{replay}"
    );
    std::fs::write(root.join("greet.sh"), "echo goodbye\n").unwrap();
    let (code, broken) = graphhelm(&["journey", "replay", "greeting", "--project"], root, &[]);
    assert_ne!(code, 0, "{broken}");
    assert_eq!(
        broken["diagnostics"][0]["code"], "driver.expectation_failed",
        "{broken}"
    );
    assert_eq!(broken["data"]["paths"][0]["outcome"], "drift", "{broken}");
}

/// An `http`-only flow: a start screen, one request with credential headers, and one request for
/// a body longer than the kept bound.
const HTTP_ONLY: &str = "schema: graphhelm.journey-flow/1
id: answers
title: Answers journey
purpose: A client reads what the service answers, with credentials in its request.
status: draft
approved: null
base: http://127.0.0.1:8765
actors: [client]
secrets: []
risks: []
screens:
  - id: start
    title: The service status before any request
    url: /status.json
    state: stable
    expect: [{role: status, name: \"200\", because: a running service answers its status route with HTTP 200}]
    scope: unknown
  - id: items
    title: The items the service answered
    url: /items.json
    state: success
    expect: [{role: status, name: \"200\", because: the items route answers a GET with HTTP 200}, {role: text, name: apple, because: the fixture holds one item named apple}]
    scope: unknown
  - id: long
    title: A body longer than the kept bound
    url: /long.txt
    state: success
    expect: [{role: status, name: \"200\", because: the long route answers a GET with HTTP 200}]
    scope: unknown
edges:
  - id: items
    from: start
    to: items
    why: The client asks for the items with credentials in the request.
    acts:
      - {kind: http, role: GET, name: /items.json, headers: {authorization: \"Bearer request-token-canary\", cookie: \"session=request-cookie-canary\"}}
  - id: long
    from: start
    to: long
    why: The client asks for a long text.
    acts:
      - {kind: http, role: GET, name: /long.txt}
paths:
  main: [items]
  long: [long]
drift: []
";

/// #2875: a screen an `http` act reached keeps a text frame, as a `cli` screen does: the status,
/// the content type and the body (masked, and cut to the last 4096 bytes with a mark), plus the
/// sha256 of the raw body. A request's credentials never reach it. Defects named: the frame is
/// absent (`frame: false`, nothing to look at), a long body is dropped or cut without a mark, the
/// request's Authorization or Cookie is kept, and a result kept before the frame still reads.
/// Cost: a few seconds of Python fixture and CLI; no browser.
#[test]
fn an_http_screen_keeps_a_text_frame_with_status_content_type_and_a_bounded_body() {
    let dir = project("answers", HTTP_ONLY);
    let root = dir.path();
    let long = format!("HEAD-MARK{}TAIL-MARK", "x".repeat(6000));
    std::fs::write(root.join("site/long.txt"), &long).unwrap();
    let read = || {
        graphhelm(
            &["journey", "preview", "answers", "--read", "--project"],
            root,
            &[],
        )
        .1
    };
    let (code, started) = graphhelm(&["journey", "preview", "answers", "--project"], root, &[]);
    assert_eq!(code, 0, "{started}");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    let played = loop {
        let seen = read();
        if seen["data"]["state"] != "running" && seen["data"]["ranAt"].is_string() {
            break seen["data"].clone();
        }
        assert!(std::time::Instant::now() < deadline, "never ended: {seen}");
        std::thread::sleep(std::time::Duration::from_millis(200));
    };
    assert_eq!(played["result"], "pass", "{played}");

    let items = &played["screens"]["items"];
    assert_eq!(
        (items["frame"].clone(), items["kind"].clone()),
        (true.into(), "text".into()),
        "{played}"
    );
    assert_eq!(items["status"], 200, "{played}");
    assert!(
        items["contentType"]
            .as_str()
            .unwrap()
            .starts_with("application/json"),
        "{played}"
    );
    assert!(
        items["body"].as_str().unwrap().contains("apple"),
        "{played}"
    );
    assert_eq!(items["bodyTruncated"], false, "{played}");
    assert_eq!(items["bodySha256"].as_str().unwrap().len(), 64, "{played}");

    // The start screen is reached by the run's own GET, and keeps that response.
    let start = &played["screens"]["start"];
    assert_eq!(
        (start["frame"].clone(), start["status"].clone()),
        (true.into(), 200.into()),
        "{played}"
    );

    let kept = played["screens"]["long"].clone();
    let body = kept["body"].as_str().unwrap();
    assert!(body.len() <= 4096, "unbounded body: {}", body.len());
    assert!(
        body.ends_with("TAIL-MARK") && !body.contains("HEAD-MARK"),
        "{kept}"
    );
    assert_eq!(kept["bodyTruncated"], true, "{kept}");

    // Nothing of the request, and no response header but the content type, is kept anywhere.
    let all = played["screens"].to_string();
    for leaked in ["request-token-canary", "request-cookie-canary", "Bearer"] {
        assert!(!all.contains(leaked), "{leaked} was kept: {all}");
    }
    for key in [
        "authorization",
        "cookie",
        "headers",
        "set-cookie",
        "Set-Cookie",
    ] {
        assert!(items.get(key).is_none(), "{key} kept: {items}");
    }

    // A result kept before this change has no frame for these screens and still reads.
    let state = root.join(".graphhelm/journey-previews/answers/state.json");
    let mut old: Value = serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap();
    for screen in ["start", "items", "long"] {
        old["screens"][screen] = serde_json::json!({"frame": false, "result": "pass"});
    }
    std::fs::write(&state, serde_json::to_vec(&old).unwrap()).unwrap();
    let reread = read();
    assert_eq!(reread["data"]["result"], "pass", "{reread}");
    assert_eq!(
        reread["data"]["screens"]["items"]["frame"], false,
        "{reread}"
    );
}
