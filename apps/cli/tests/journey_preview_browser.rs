//! #519 (coordinator's decision on #548): opening an APPROVED journey plays it through
//! `play_path` up to its first destructive act, holds there, and plays that act only on the run
//! the owner confirmed. Real CLI, real driver and Chromium, and an independent static app whose
//! server counts the destructive POST: the count, not the CLI's own report, says whether the act
//! reached the app. Catches the guard dropped or widened, a held run that still sends the act,
//! and a confirm that does not play it.
//! Cost: ~30s plus build, Node/Playwright/Chromium explicitly installed, local ports/Git; no
//! provider/account or network installation. Ordinary offline runs ignore this target.
#[path = "support/mod.rs"]
mod support;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

#[path = "support/time_scale.rs"]
mod time_scale;
use time_scale::scaled;

use serde_json::{Value, json};
use sha2::Digest;

const FIXTURE: &str = include_str!("../../../tools/journey-driver/fixture-server.mjs");
const DRIVER: &[u8] = include_bytes!("../../../tools/journey-driver/driver.mjs");

struct OwnedNodeModulesLink(PathBuf);

impl Drop for OwnedNodeModulesLink {
    fn drop(&mut self) {
        #[cfg(windows)]
        let _ = std::fs::remove_dir(&self.0);
        #[cfg(not(windows))]
        let _ = std::fs::remove_file(&self.0);
    }
}

/// #677: oversized snapshots and navigation outside the base are unlisted, fatal refusals.
/// The public preview read must retain their code and pointer on the stopped screen or edge.
/// Existing preview cells only observed closed-list failures or successful browser runs.
/// Cost: two Chromium sessions and local static servers; no signals, approval, or new seams.
#[test]
#[ignore = "requires an explicitly observer-enabled validation project"]
fn an_unlisted_preview_refusal_keeps_its_code_and_stopped_step() {
    let toolchain = PathBuf::from(
        std::env::var_os("GRAPHHELM_JOURNEY_TOOLCHAIN_PROJECT")
            .expect("OBSERVER_MISSING: GRAPHHELM_JOURNEY_TOOLCHAIN_PROJECT"),
    );
    for (oversized, code_expected, pointer, kind, step) in [
        (
            true,
            "driver.snapshot_too_large",
            "/screens/account",
            "screens",
            "account",
        ),
        (
            false,
            "driver.host_refused",
            "/edges/account.next",
            "edges",
            "account.next",
        ),
    ] {
        // Keep every fixture under the test temp root; only link the declared toolchain.
        let project = tempfile::tempdir().unwrap();
        let node_modules_link = project.path().join("node_modules");
        let linked = graphhelm_process::command("node")
            .args(["-e", "require('node:fs').symlinkSync(process.argv[1],process.argv[2],process.platform==='win32'?'junction':'dir')"])
            .arg(toolchain.join("node_modules"))
            .arg(&node_modules_link)
            .status()
            .unwrap();
        assert!(linked.success(), "OBSERVER_MISSING: toolchain link");
        let _owned_node_modules_link = OwnedNodeModulesLink(node_modules_link);
        let mut command = graphhelm_process::command("node");
        command.env("PREVIEW_OVERSIZED", if oversized { "1" } else { "0" });
        command.args(["--input-type=module", "-e", r#"
        import http from 'node:http';
        const app = http.createServer((_, res) => {
            res.writeHead(200, {'content-type':'text/html'});
            res.end('<h1>Account</h1><a href="http://localhost:65534/next">Next</a>' +
                (process.env.PREVIEW_OVERSIZED === '1' ? '<p>' + 'preview_private_page_canary '.repeat(1600) + '</p>' : ''));
        });
        app.listen(0, '127.0.0.1', () => console.log(JSON.stringify({base:'http://127.0.0.1:'+app.address().port})));
    "#]);
        let app = Server::start(command);
        let flow = json!({"schema":"graphhelm.journey-flow/1","id":"account",
        "title":"Owner views account","status":"draft","approved":null,
        "base":app.started["base"],"actors":["owner"],"secrets":[],"risks":[],
        "screens":[
            {"id":"account","url":"/","state":"stable","expect":[{"role":"heading","name":"Account"}],"scope":"unknown"},
            {"id":"next","url":"/next","state":"success","expect":[{"role":"heading","name":"Next"}],"scope":"unknown"}],
        "edges":[{"id":"account.next","from":"account","to":"next","acts":[{"kind":"activate","role":"link","name":"Next"}]}],
        "paths":{"main":["account.next"]},"drift":[]});
        std::fs::create_dir_all(project.path().join(".graphhelm/journeys")).unwrap();
        std::fs::create_dir_all(project.path().join(".graphhelm/observers")).unwrap();
        std::fs::write(project.path().join("package.json"), "{\"private\":true}").unwrap();
        std::fs::write(
            project
                .path()
                .join(".graphhelm/journeys/account.journey.yaml"),
            serde_yaml_ng::to_string(&flow).unwrap(),
        )
        .unwrap();
        std::fs::write(
            project
                .path()
                .join(".graphhelm/observers/journey_driver.mjs"),
            DRIVER,
        )
        .unwrap();
        std::fs::write(
            project.path().join(".graphhelm/observers/judge.mjs"),
            include_bytes!("../../../tools/journey-driver/judge.mjs"),
        )
        .unwrap();
        std::fs::write(
            project.path().join(".graphhelm/hidden-node-children.mjs"),
            include_bytes!("../../../tools/hidden-node-children.mjs"),
        )
        .unwrap();
        let (code, compiled) = cli(
            project.path(),
            &["journey", "compile", "account", "--fmt", "--include-draft"],
        );
        assert_eq!(code, 0, "{compiled}");
        let (code, started) = cli(project.path(), &["journey", "preview", "account"]);
        assert_eq!(code, 0, "{started}");
        let result = settled(project.path());
        assert_eq!(result["state"], "failed", "{result}");
        assert_eq!(result["reason"], "preview.step_failed", "{result}");
        let detail = json!({"code":code_expected,"pointer":pointer});
        assert_eq!(result["detail"], detail, "{result}");
        assert_eq!(result[kind][step]["detail"], detail, "{result}");
        assert_eq!(result[kind][step]["result"], "fail");
        assert_eq!(result["screens"]["next"]["reason"], "not_reached");
        assert!(!result.to_string().contains("preview_private_page_canary"));
    }
}

/// #2467: the persisted preview identifies the page error that caused a wrong-screen result.
/// Cost: one synthetic local server and real desktop/mobile browser runs; no Runtime writes.
#[test]
#[ignore = "requires an explicitly observer-enabled validation project"]
fn page_error_records_bounded_event_source_and_event_time_url() {
    let toolchain = PathBuf::from(
        std::env::var_os("GRAPHHELM_JOURNEY_TOOLCHAIN_PROJECT")
            .expect("OBSERVER_MISSING: GRAPHHELM_JOURNEY_TOOLCHAIN_PROJECT"),
    );
    assert!(
        toolchain
            .join("node_modules/@playwright/test/package.json")
            .is_file()
    );
    let project = tempfile::tempdir().unwrap();
    std::fs::write(project.path().join("package.json"), "{\"private\":true}").unwrap();
    let node_modules_link = project.path().join("node_modules");
    let linked = graphhelm_process::command("node")
        .args(["-e", "require('node:fs').symlinkSync(process.argv[1],process.argv[2],process.platform==='win32'?'junction':'dir')"])
        .arg(toolchain.join("node_modules"))
        .arg(&node_modules_link)
        .status()
        .unwrap();
    assert!(linked.success(), "OBSERVER_MISSING: toolchain link");
    let _owned_node_modules_link = OwnedNodeModulesLink(node_modules_link);
    let mut command = graphhelm_process::command("node");
    command.args(["--input-type=module", "-e", r##"
        import http from 'node:http';
        const app=http.createServer((request,response)=>{
            const path=new URL(request.url,'http://fixture.invalid').pathname;
            response.writeHead(200,{'content-type':'text/html; charset=utf-8'});
            if(path==='/start') return response.end('<h1>Start</h1><a href="/expected">Continue</a><script>console.error("entry console event")</script>');
            if(path==='/expected') return response.end('<script>location.replace("/wrong?filter=recent&access_token=page_error_query_canary&padding="+"x".repeat(800)+"#private")</script>');
            response.end('<h1>Wrong page</h1><script>if(navigator.userAgent.includes("Mobile")) throw new Error("fixture page error mobile " + "😀".repeat(80)); console.error("fixture console error web " + "😀".repeat(80))</script>');
        });
        app.listen(0,'127.0.0.1',()=>console.log(JSON.stringify({base:'http://127.0.0.1:'+app.address().port})));
    "##]);
    let app = Server::start(command);
    let base = app.started["base"].as_str().unwrap().to_owned();
    std::fs::create_dir_all(project.path().join(".graphhelm/journeys")).unwrap();
    std::fs::create_dir_all(project.path().join(".graphhelm/observers")).unwrap();
    std::fs::write(
        project
            .path()
            .join(".graphhelm/observers/journey_driver.mjs"),
        DRIVER,
    )
    .unwrap();
    std::fs::write(
        project.path().join(".graphhelm/observers/judge.mjs"),
        include_bytes!("../../../tools/journey-driver/judge.mjs"),
    )
    .unwrap();
    std::fs::write(
        project.path().join(".graphhelm/hidden-node-children.mjs"),
        include_bytes!("../../../tools/hidden-node-children.mjs"),
    )
    .unwrap();
    let flow = json!({
        "schema":"graphhelm.journey-flow/1","id":"account","title":"Page error context",
        "status":"draft","approved":null,"base":base,"actors":["owner"],"secrets":[],"risks":[],
        "screens":[
            {"id":"start","url":"/start","state":"stable","expect":[{"role":"heading","name":"Start"}],"scope":"unknown"},
            {"id":"expected","url":"/expected","state":"stable","expect":[{"role":"heading","name":"Expected"}],"scope":"unknown"}
        ],
        "edges":[{"id":"continue","from":"start","to":"expected","acts":[{"kind":"activate","role":"link","name":"Continue"}]}],
        "paths":{"main":["continue"]},"drift":[]
    });
    std::fs::write(
        project
            .path()
            .join(".graphhelm/journeys/account.journey.yaml"),
        serde_yaml_ng::to_string(&flow).unwrap(),
    )
    .unwrap();
    let (code, compiled) = cli(
        project.path(),
        &["journey", "compile", "account", "--fmt", "--include-draft"],
    );
    assert_eq!(code, 0, "{compiled}");
    let (code, started) = cli(project.path(), &["journey", "preview", "account"]);
    assert_eq!(code, 0, "{started}");
    let result = settled(project.path());
    let detail = &result["screens"]["expected"]["pageError"];
    assert_eq!(
        result["screens"]["expected"]["reason"], "page_error",
        "{result}"
    );
    assert_eq!(detail["source"], "console", "{result}");
    assert!(
        detail["message"]
            .as_str()
            .unwrap()
            .contains("fixture console error web"),
        "{result}"
    );
    assert!(detail["message"].as_str().unwrap().len() <= 160, "{result}");
    let event_url = detail["url"].as_str().unwrap();
    assert!(event_url.contains("/wrong?"), "{result}");
    assert!(event_url.contains("filter=recent"), "{result}");
    assert!(
        event_url.contains("access_token=%5Bredacted%5D"),
        "{result}"
    );
    assert!(!event_url.contains('#'), "{result}");
    assert!(event_url.len() <= 512, "{result}");
    assert!(
        !result.to_string().contains("page_error_query_canary"),
        "{result}"
    );
    for viewport in ["web", "mobile"] {
        assert_eq!(
            result["viewports"][viewport]["screens"]["expected"]["reason"], "page_error",
            "{viewport}: {result}"
        );
        let (expected_source, expected_word) = if viewport == "web" {
            ("console", "fixture console error web")
        } else {
            ("pageerror", "fixture page error mobile")
        };
        assert_eq!(
            result["viewports"][viewport]["screens"]["expected"]["pageError"]["source"],
            expected_source,
            "{viewport}: {result}"
        );
        let viewport_error = &result["viewports"][viewport]["screens"]["expected"]["pageError"];
        assert!(
            viewport_error["message"].as_str().unwrap().len() <= 160,
            "{viewport}: {result}"
        );
        assert!(
            viewport_error["url"].as_str().unwrap().len() <= 512,
            "{viewport}: {result}"
        );
        assert!(
            viewport_error["url"]
                .as_str()
                .unwrap()
                .contains("access_token=%5Bredacted%5D"),
            "{viewport}: {result}"
        );
        assert!(
            viewport_error["message"]
                .as_str()
                .unwrap()
                .contains(expected_word),
            "{viewport}: {result}"
        );
    }
    assert!(
        !result.to_string().contains("entry console event"),
        "a successful screen consumes its event"
    );
}

struct Server {
    child: Child,
    group: graphhelm_process_tree::ProcessGroup,
    input: ChildStdin,
    replies: Receiver<Value>,
    started: Value,
}

impl Server {
    fn start(mut command: Command) -> Self {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        graphhelm_process_tree::configure(&mut command);
        let mut child = command
            .spawn()
            .expect("OBSERVER_MISSING: fixture/server executable");
        let group = match graphhelm_process_tree::create(&child) {
            Ok(group) => group,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("server containment: {error:?}")
            }
        };
        let input = child.stdin.take().unwrap();
        let output = child.stdout.take().unwrap();
        let (tx, replies) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines() {
                let Ok(line) = line else { break };
                let Ok(value) = serde_json::from_str(&line) else {
                    break;
                };
                if tx.send(value).is_err() {
                    break;
                }
            }
        });
        let started = replies
            .recv_timeout(Duration::from_secs(30))
            .expect("OBSERVER_MISSING: fixture/server startup");
        Self {
            child,
            group,
            input,
            replies,
            started,
        }
    }

    /// How many times the app received the destructive POST.
    fn deletes(&mut self) -> u64 {
        writeln!(self.input, "counts").unwrap();
        self.input.flush().unwrap();
        self.replies.recv_timeout(Duration::from_secs(5)).unwrap()["deletes"]
            .as_u64()
            .unwrap()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = graphhelm_process_tree::terminate(self.child.id(), self.group);
        graphhelm_process_tree::close(&mut self.group);
        let _ = self.child.wait();
    }
}

fn cli(project: &Path, args: &[&str]) -> (i32, Value) {
    let out = graphhelm_process::command(assert_cmd::cargo::cargo_bin!("graphhelm"))
        .arg("--json")
        .args(args)
        .arg("--project")
        .arg(project)
        .output()
        .unwrap();
    let value = serde_json::from_slice(&out.stdout).expect("CLI must return its JSON envelope");
    (out.status.code().unwrap(), value)
}

fn git(project: &Path, args: &[&str]) {
    let ok = graphhelm_process::command("git")
        .arg("-C")
        .arg(project)
        .args([
            "-c",
            "user.name=Preview observer",
            "-c",
            "user.email=preview@example.invalid",
            "-c",
            "core.autocrlf=false",
        ])
        .args(args)
        .status()
        .unwrap()
        .success();
    assert!(ok, "Git fixture operation failed");
}

/// Reads the kept result until the background run leaves `running`, within a bound.
fn settled(project: &Path) -> Value {
    let deadline = Instant::now() + scaled(Duration::from_secs(180));
    loop {
        let (code, value) = cli(project, &["journey", "preview", "account", "--read"]);
        assert_eq!(code, 0, "{value}");
        // Observe the runner's terminal write, not a read before it has published its pid.
        if value["data"]["state"] != "running" && value["data"]["ranAt"].is_string() {
            return value["data"].clone();
        }
        assert!(
            Instant::now() < deadline,
            "the preview never ended: {value}"
        );
        std::thread::sleep(Duration::from_millis(500));
    }
}

#[test]
#[ignore = "requires an explicitly observer-enabled validation project"]
fn an_approved_journey_holds_before_its_destructive_act_and_plays_it_only_when_confirmed() {
    let toolchain = PathBuf::from(
        std::env::var_os("GRAPHHELM_JOURNEY_TOOLCHAIN_PROJECT")
            .expect("OBSERVER_MISSING: GRAPHHELM_JOURNEY_TOOLCHAIN_PROJECT"),
    );
    assert!(
        toolchain
            .join("node_modules/@playwright/test/package.json")
            .is_file(),
        "OBSERVER_MISSING: project Playwright package"
    );
    let scratch = tempfile::tempdir().unwrap();
    let project = scratch.path().join("project");
    let node_modules_link = project.join("node_modules");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(
        project.join("package.json"),
        "{\"name\":\"preview-fixture\",\"private\":true,\"type\":\"module\"}",
    )
    .unwrap();
    std::fs::write(project.join("fixture-server.mjs"), FIXTURE).unwrap();
    // Only this test-owned project links the explicitly declared installed toolchain.
    let linked = graphhelm_process::command("node")
        .args(["-e", "require('node:fs').symlinkSync(process.argv[1],process.argv[2],process.platform==='win32'?'junction':'dir')"])
        .arg(toolchain.join("node_modules"))
        .arg(&node_modules_link)
        .status()
        .unwrap();
    assert!(linked.success(), "OBSERVER_MISSING: toolchain link");
    let _owned_node_modules_link = OwnedNodeModulesLink(node_modules_link);
    let mut command = graphhelm_process::command("node");
    command.arg(project.join("fixture-server.mjs"));
    let mut app = Server::start(command);
    let base = app.started["base"].as_str().unwrap().to_owned();
    assert_eq!(app.deletes(), 0);

    // One edge, one destructive act: "Delete account" POSTs /account/delete, which the app counts.
    let flow = json!({
        "schema": "graphhelm.journey-flow/1",
        "id": "account",
        "title": "Owner deletes the account",
        "purpose": "Proves the owner's account is deleted only after the destructive act is confirmed",
        "status": "draft",
        "approved": null,
        "base": base,
        // One fixed viewport: the default plays a desktop and a mobile run, and the owner's one
        // confirmation would then reach the app once per viewport.
        "viewport": {"width": 1280, "height": 800},
        "actors": ["owner"],
        "secrets": [],
        "risks": ["irreversible_effect"],
        "screens": [
            {"id":"account","title":"Account page","url":"/account","state":"stable",
             "expect":[{"role":"heading","name":"Account"}],"scope":["fixture-server.mjs"]},
            {"id":"deleted","title":"Account deleted page","url":"/account/delete","state":"success",
             "expect":[{"role":"heading","name":"Account deleted"}],"scope":["fixture-server.mjs"]}
        ],
        "edges": [
            {"id":"account.delete","from":"account","to":"deleted",
             "intent":"Submits the delete form as-is: it has no fields, only the confirmation",
             "why":"Confirming the delete is what removes the account for the owner",
             "acts":[{"kind":"submit","role":"button","name":"Delete account"}]}
        ],
        "paths": {"main": ["account.delete"]},
        "drift": []
    });
    let source = project.join(".graphhelm/journeys");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(
        source.join("account.journey.yaml"),
        serde_yaml_ng::to_string(&flow).unwrap(),
    )
    .unwrap();
    std::fs::write(
        project.join(".gitignore"),
        "node_modules/\n.graphhelm/*\n!.graphhelm/journeys/\n!.graphhelm/journeys/**\n",
    )
    .unwrap();
    let observer = project.join(".graphhelm/observers");
    std::fs::create_dir(&observer).unwrap();
    std::fs::write(observer.join("journey_driver.mjs"), DRIVER).unwrap();
    std::fs::write(
        observer.join("judge.mjs"),
        include_bytes!("../../../tools/journey-driver/judge.mjs"),
    )
    .unwrap();
    std::fs::write(
        observer.join("../hidden-node-children.mjs"),
        include_bytes!("../../../tools/hidden-node-children.mjs"),
    )
    .unwrap();
    let (code, value) = cli(
        &project,
        &["journey", "compile", "account", "--fmt", "--include-draft"],
    );
    assert_eq!(code, 0, "{value}");
    git(&project, &["init", "--quiet", "--object-format=sha1"]);
    let (code, value) = cli(&project, &["init", "--harness", "claude-code"]);
    assert_eq!(code, 0, "{value}");
    // `graphhelm init` owns the ignore file; restore the fixture's reviewed boundary before
    // committing so the journey remains tracked while owner/runtime material stays private.
    std::fs::write(
        project.join(".gitignore"),
        "node_modules/\n.graphhelm/*\n!.graphhelm/journeys/\n!.graphhelm/journeys/**\n",
    )
    .unwrap();
    git(&project, &["add", "."]);
    git(
        &project,
        &["commit", "--quiet", "--no-verify", "-m", "fixture"],
    );
    let token = project
        .join(".graphhelm/events.token")
        .to_string_lossy()
        .into_owned();
    support::approval_evidence(&project, "account");
    let (code, value) = cli(
        &project,
        &["journey", "approve", "account", "--token-file", &token],
    );
    assert_eq!(code, 0, "{value}");
    git(&project, &["add", "."]);
    git(
        &project,
        &["commit", "--quiet", "--no-verify", "-m", "approved flow"],
    );

    // Opening the approved journey plays it and holds before the destructive act.
    let (code, value) = cli(&project, &["journey", "preview", "account"]);
    assert_eq!(code, 0, "{value}");
    let held = settled(&project);
    assert_eq!(held["kind"], "replay", "{held}");
    assert_eq!(held["state"], "ready", "{held}");
    assert_eq!(held["screens"]["account"]["result"], "pass", "{held}");
    assert_eq!(
        held["edges"]["account.delete"]["result"], "skipped",
        "{held}"
    );
    assert_eq!(
        held["edges"]["account.delete"]["reason"], "confirm_needed",
        "{held}"
    );
    assert_eq!(held["held"]["edge"], "account.delete", "{held}");
    assert_eq!(held["held"]["act"], "Delete account", "{held}");
    assert_eq!(held["held"]["base"], base.as_str(), "{held}");
    assert_eq!(
        held["screens"]["deleted"]["reason"], "not_reached",
        "{held}"
    );
    assert_eq!(app.deletes(), 0, "a held act reached the app");

    // A later open without the click answers the kept result and sends nothing.
    let (code, value) = cli(&project, &["journey", "preview", "account"]);
    assert_eq!(code, 0, "{value}");
    assert_eq!(value["data"]["held"]["edge"], "account.delete", "{value}");
    assert_eq!(app.deletes(), 0, "reopening sent the held act");

    // The owner's click: this run plays the act, once.
    let (code, value) = cli(&project, &["journey", "preview", "account", "--confirm"]);
    assert_eq!(code, 0, "{value}");
    let played = settled(&project);
    assert_eq!(played["state"], "ready", "{played}");
    assert!(played.get("held").is_none_or(Value::is_null), "{played}");
    assert_eq!(
        played["edges"]["account.delete"]["result"], "pass",
        "{played}"
    );
    assert_eq!(played["screens"]["deleted"]["result"], "pass", "{played}");
    assert_eq!(
        app.deletes(),
        1,
        "the confirmed act did not reach the app once"
    );
}

/// The validation command must observe a real browser script and preserve the distinction
/// between a function called by the page and one loaded but untouched.  A plausible regression
/// is treating a zero count in generated coverage as proof that the original source is dead, or
/// losing the source hash association when the launcher uses a fresh app port.  Existing preview
/// coverage has no report consumer and therefore cannot catch either classification.  Cost: one
/// isolated Node launcher, one Chromium page, and one CLI child; ignored unless the observer
/// toolchain is explicitly enabled.
#[test]
#[ignore = "requires an explicitly observer-enabled validation project"]
fn keel_validation_reports_called_and_untouched_fixture_functions_with_current_source_hash() {
    let (_scratch, project, _owned_node_modules_link, preview_sentinel) = coverage_fixture();

    let output = graphhelm_process::command(assert_cmd::cargo::cargo_bin!("graphhelm"))
        .args(["--json", "keel", "test", "validation", "--repo"])
        .arg(&project)
        .output()
        .unwrap();
    let envelope: Value =
        serde_json::from_slice(&output.stdout).expect("validation must return its JSON envelope");
    let launch_log = std::fs::read_to_string(project.join("fixture-launch.log"))
        .unwrap_or_else(|error| format!("<fixture-launch.log unavailable: {error}>"));
    assert_eq!(
        output.status.code(),
        Some(0),
        "{envelope}; fixture launch log:\n{launch_log}"
    );
    let data = &envelope["data"];
    assert_eq!(data["failures"], json!([]), "{data}");
    assert!(
        data["unknown"].as_array().unwrap().iter().any(|item| {
            item["source"] == "fixture-server.mjs"
                || item["path"] == "fixture-server.mjs"
                || item["reason"] == "backend_or_native_unobserved"
        }),
        "tracked backend launcher must remain unknown: {}",
        data["unknown"]
    );
    assert_eq!(data["deadConfirmed"], json!([]), "{data}");
    let used = data["used"].as_array().unwrap();
    let untouched = data["notObserved"].as_array().unwrap();
    let called = used
        .iter()
        .find(|item| item["name"] == "calledFunction")
        .expect("called generated function must be used");
    assert_eq!(called["source"], "app.js", "{called}");
    assert_eq!(
        called["sourceSha256"],
        hex::encode(sha2::Sha256::digest(
            std::fs::read(project.join("app.js")).unwrap(),
        )),
        "source association must use the current file hash"
    );
    assert!(
        untouched
            .iter()
            .any(|item| item["name"] == "untouchedFunction" && item["source"] == "app.js"),
        "an untouched generated function must be a review candidate: {untouched:?}"
    );

    assert_eq!(
        std::fs::read(&preview_sentinel).unwrap(),
        br#"{"sentinel":"ordinary-preview"}"#,
        "validation must not rewrite the ordinary preview cache"
    );

    // A non-isolated launcher is refused before browser execution and cannot consume the
    // ordinary preview cache. This is a separate bounded refusal check on the same fixture.
    std::fs::write(
        project.join(".graphhelm/journey-fixture.json"),
        r#"{"schema":"graphhelm-journey-fixture/1","script":"fixture.sh","isolated":false}"#,
    )
    .unwrap();
    let refused = graphhelm_process::command(assert_cmd::cargo::cargo_bin!("graphhelm"))
        .args(["--json", "keel", "test", "validation", "--repo"])
        .arg(&project)
        .output()
        .unwrap();
    let refused_envelope: Value = serde_json::from_slice(&refused.stdout)
        .expect("refused validation must return its JSON envelope");
    assert_ne!(
        refused.status.code(),
        Some(0),
        "non-isolated launcher must not pass: {refused_envelope}"
    );
    assert!(
        refused_envelope["data"]["failures"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| {
                item["reason"] == "execution_failed"
                    || item["reason"] == "launcher_not_isolated"
                    || item["code"] == "preview.launcher_not_isolated"
            }),
        "non-isolated launcher refusal must be reported: {}",
        refused_envelope["data"]
    );
    assert_eq!(
        std::fs::read(&preview_sentinel).unwrap(),
        br#"{"sentinel":"ordinary-preview"}"#,
        "refused validation must preserve the ordinary preview cache"
    );
}

/// The isolated coverage fixture: a committed Git project whose one journey path clicks the
/// `Run` button served by `fixture-server.mjs` and loads `app.js`. Shared by validation and sabotage.
fn coverage_fixture() -> (tempfile::TempDir, PathBuf, OwnedNodeModulesLink, PathBuf) {
    let toolchain = PathBuf::from(
        std::env::var_os("GRAPHHELM_JOURNEY_TOOLCHAIN_PROJECT")
            .expect("OBSERVER_MISSING: GRAPHHELM_JOURNEY_TOOLCHAIN_PROJECT"),
    );
    assert!(
        toolchain
            .join("node_modules/@playwright/test/package.json")
            .is_file(),
        "OBSERVER_MISSING: project Playwright package"
    );
    let scratch = tempfile::tempdir().unwrap();
    let project = scratch.path().join("project");
    std::fs::create_dir_all(project.join(".graphhelm/journeys")).unwrap();
    std::fs::create_dir_all(project.join(".graphhelm/observers")).unwrap();
    std::fs::write(
        project.join("package.json"),
        "{\"name\":\"keel-validation-fixture\",\"private\":true,\"type\":\"module\"}",
    )
    .unwrap();
    let node_modules_link = project.join("node_modules");
    let linked = graphhelm_process::command("node")
        .args(["-e", "require('node:fs').symlinkSync(process.argv[1],process.argv[2],process.platform==='win32'?'junction':'dir')"])
        .arg(toolchain.join("node_modules"))
        .arg(&node_modules_link)
        .status()
        .unwrap();
    assert!(linked.success(), "OBSERVER_MISSING: toolchain link");
    let owned_node_modules_link = OwnedNodeModulesLink(node_modules_link);
    std::fs::write(
        project.join(".graphhelm/observers/journey_driver.mjs"),
        DRIVER,
    )
    .unwrap();
    std::fs::write(
        project.join(".graphhelm/observers/judge.mjs"),
        include_bytes!("../../../tools/journey-driver/judge.mjs"),
    )
    .unwrap();
    std::fs::write(
        project.join(".graphhelm/hidden-node-children.mjs"),
        include_bytes!("../../../tools/hidden-node-children.mjs"),
    )
    .unwrap();

    // The source is served byte-for-byte by the isolated launcher. Coverage can therefore match
    // its generated script to this current tracked file by SHA-256.
    std::fs::write(
        project.join("app.js"),
        "function calledFunction() { document.body.dataset.called = 'yes'; }\nfunction untouchedFunction() { return 'never'; }\ncalledFunction();\ndocument.querySelector('button').addEventListener('click', calledFunction);\n",
    )
    .unwrap();
    std::fs::write(
        project.join("fixture-server.mjs"),
        r#"import {createServer} from 'node:http';
import {readFileSync, writeFileSync, mkdirSync} from 'node:fs';
const [mode, dir, _runtimePort, appPort] = process.argv.slice(2);
if (mode === 'up') {
  mkdirSync(dir, {recursive:true});
  const server = createServer((req, res) => {
    if (req.url === '/app.js') { res.setHeader('content-type','application/javascript'); res.end(readFileSync('app.js')); return; }
    res.setHeader('content-type','text/html; charset=utf-8');
    res.end('<!doctype html><main><h1>Coverage fixture</h1><button>Run</button><script src="/app.js"></script></main>');
  });
  server.listen(Number(appPort), '127.0.0.1');
  writeFileSync(`${dir}/pid`, String(process.pid));
  process.on('SIGTERM', () => server.close(() => process.exit(0)));
} else if (mode === 'down') {
  try { process.kill(Number(readFileSync(`${dir}/pid`, 'utf8')), 'SIGTERM'); } catch {}
}
"#,
    )
    .unwrap();
    std::fs::write(
        project.join("fixture.sh"),
        "#!/bin/sh\nexec 2>>fixture-launch.log\nset -x\nif [ \"$1\" = up ]; then\n  node fixture-server.mjs \"$@\" >>fixture-launch.log 2>&1 &\n  exit 0\nfi\nexec node fixture-server.mjs \"$@\"\n",
    )
    .unwrap();
    std::fs::write(
        project.join(".graphhelm/journey-fixture.json"),
        r#"{"schema":"graphhelm-journey-fixture/1","script":"fixture.sh","isolated":true}"#,
    )
    .unwrap();
    let preview_sentinel = project.join(".graphhelm/journey-previews/coverage/state.json");
    std::fs::create_dir_all(preview_sentinel.parent().unwrap()).unwrap();
    std::fs::write(&preview_sentinel, br#"{"sentinel":"ordinary-preview"}"#).unwrap();
    std::fs::write(
        project.join(".gitignore"),
        "node_modules/\n.graphhelm/journey-previews/\n.graphhelm/observers/\n",
    )
    .unwrap();

    let flow = json!({
        "schema": "graphhelm.journey-flow/1",
        "id": "coverage",
        "title": "Coverage fixture",
        "status": "draft",
        "approved": null,
        "base": "http://127.0.0.1:3000",
        "actors": ["owner"],
        "secrets": [],
        "risks": [],
        "screens": [
            {"id":"start","url":"/","state":"stable",
             "expect":[{"role":"heading","name":"Coverage fixture"}],"scope":["app.js"]},
            {"id":"after","url":"/","state":"stable",
             "expect":[{"role":"heading","name":"Coverage fixture"}],"scope":["app.js"]}
        ],
        "edges": [
            {"id":"run","from":"start","to":"after",
             "acts":[{"kind":"activate","role":"button","name":"Run"}]}
        ],
        "paths": {"main": ["run"]},
        "drift": []
    });
    std::fs::write(
        project.join(".graphhelm/journeys/coverage.journey.yaml"),
        serde_yaml_ng::to_string(&flow).unwrap(),
    )
    .unwrap();
    let (compile_code, compiled) = cli(
        &project,
        &["journey", "compile", "coverage", "--fmt", "--include-draft"],
    );
    assert_eq!(
        compile_code, 0,
        "fixture must be a canonical valid flow: {compiled}"
    );
    git(&project, &["init", "--quiet", "--object-format=sha1"]);
    git(&project, &["add", "."]);
    git(
        &project,
        &["commit", "--quiet", "--no-verify", "-m", "coverage fixture"],
    );
    (scratch, project, owned_node_modules_link, preview_sentinel)
}
/// #914: a green journey must go red when the code it observes is broken. Sabotage applies a patch
/// in a temporary worktree of HEAD; the plausible regression is a verdict computed from the
/// unpatched tree, or a patched path that still reads as green. Breaking the served heading the
/// journey expects must be `caught`; changing a function the journey never calls must be `missed`.
/// Cost: two isolated launcher runs per patch (baseline and sabotaged), one Chromium each.
#[test]
#[ignore = "requires an explicitly observer-enabled validation project"]
fn keel_sabotage_catches_a_patch_the_journey_observes_and_misses_one_it_does_not() {
    let (scratch, project, _owned_node_modules_link, _) = coverage_fixture();
    let head_before = std::fs::read(project.join("app.js")).unwrap();
    // Each patch is the Git diff of one in-place edit, reverted before sabotage runs.
    for (name, file, from, to, verdict, code) in [
        // The journey expects this heading: breaking it must be caught.
        (
            "covered",
            "fixture-server.mjs",
            "<h1>Coverage fixture</h1>",
            "<h1>Broken fixture</h1>",
            "caught",
            0,
        ),
        // The journey never calls this function: changing it must be missed.
        (
            "uncovered",
            "app.js",
            "return 'never';",
            "return 'sabotaged';",
            "missed",
            2,
        ),
        // Editing the journey itself is not a product break.
        (
            "observer",
            ".graphhelm/journeys/coverage.journey.yaml",
            "Coverage fixture",
            "Other",
            "patch_touches_observer",
            2,
        ),
    ] {
        let target = project.join(file);
        let original = std::fs::read_to_string(&target).unwrap();
        assert!(original.contains(from), "{name}: fixture text moved");
        std::fs::write(&target, original.replacen(from, to, 1)).unwrap();
        let diff = graphhelm_process::command("git")
            .arg("-C")
            .arg(&project)
            .args(["diff", "--", file])
            .output()
            .unwrap();
        std::fs::write(&target, &original).unwrap();
        let patch_path = scratch.path().join(format!("{name}.diff"));
        std::fs::write(&patch_path, &diff.stdout).unwrap();
        let output = graphhelm_process::command(assert_cmd::cargo::cargo_bin!("graphhelm"))
            .args(["--json", "keel", "test", "sabotage", "--repo"])
            .arg(&project)
            .arg("--patch")
            .arg(&patch_path)
            .output()
            .unwrap();
        let envelope: Value =
            serde_json::from_slice(&output.stdout).expect("sabotage must return its JSON envelope");
        assert_eq!(envelope["data"]["verdict"], verdict, "{name}: {envelope}");
        assert_eq!(output.status.code(), Some(code), "{name}: {envelope}");
        println!("{name}: {envelope}");
        if verdict == "caught" {
            assert!(
                !envelope["data"]["failing"].as_array().unwrap().is_empty(),
                "{envelope}"
            );
        }
    }
    assert_eq!(
        std::fs::read(project.join("app.js")).unwrap(),
        head_before,
        "sabotage must not touch the user's tree"
    );
}

/// #1896: a preview that plays web and mobile starts the isolated fixture once per viewport and
/// stops each before the next starts, so a flow that changes state finds a fresh app at mobile.
/// Defects named: both viewports sharing one fixture (one `up`), or a viewport's fixture left
/// running after the preview ends (fewer `down`s than `up`s). Cost: two isolated Node launchers,
/// one Chromium per viewport; ignored unless the observer toolchain is explicitly enabled.
#[test]
#[ignore = "requires an explicitly observer-enabled validation project"]
fn a_two_viewport_preview_starts_a_fresh_fixture_for_each_viewport() {
    let (_scratch, project, _owned_node_modules_link, _) = coverage_fixture();
    std::fs::write(
        project.join("fixture.sh"),
        "#!/bin/sh\necho \"$1\" >>launches.log\nif [ \"$1\" = up ]; then\n  node fixture-server.mjs \"$@\" >/dev/null 2>&1 &\n  exit 0\nfi\nexec node fixture-server.mjs \"$@\"\n",
    )
    .unwrap();
    std::fs::write(
        project.join(".gitignore"),
        "node_modules/\n.graphhelm/journey-previews/\n.graphhelm/observers/\nlaunches.log\n",
    )
    .unwrap();
    git(&project, &["add", "."]);
    git(
        &project,
        &["commit", "--quiet", "--no-verify", "-m", "count launches"],
    );

    let (code, started) = cli(&project, &["journey", "preview", "coverage", "--force"]);
    assert_eq!(code, 0, "{started}");
    let deadline = Instant::now() + scaled(Duration::from_secs(300));
    let result = loop {
        let (code, value) = cli(&project, &["journey", "preview", "coverage", "--read"]);
        assert_eq!(code, 0, "{value}");
        if value["data"]["state"] != "running" && value["data"]["ranAt"].is_string() {
            break value["data"].clone();
        }
        assert!(
            Instant::now() < deadline,
            "the preview never ended: {value}"
        );
        std::thread::sleep(Duration::from_millis(500));
    };
    for view in ["web", "mobile"] {
        assert_eq!(
            result["viewports"][view]["edges"]["run"]["result"], "pass",
            "{view}: {result}"
        );
    }
    // The last fixture is stopped once the result is stored, so its `down` may trail the read.
    let deadline = Instant::now() + scaled(Duration::from_secs(60));
    loop {
        let launches = std::fs::read_to_string(project.join("launches.log")).unwrap();
        let calls: Vec<&str> = launches.lines().collect();
        if calls.len() >= 4 || Instant::now() >= deadline {
            assert_eq!(calls, ["up", "down", "up", "down"], "{launches}");
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}
