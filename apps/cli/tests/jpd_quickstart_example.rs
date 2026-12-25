//! #932: the portable JPD guide (`docs/jpd/README.md`) walks a reader through
//! `examples/jpd-quickstart/`. This test runs that walk-through exactly: init, compile, commit,
//! preview, confirm, the shipped sabotage patch `caught` and two challenges, approve, and
//! `keel test validation` green (#3167: this is the real sabotage record approval reads). Credible
//! defect: the example or the CLI drifts (a renamed act, a changed expectation role, an ignore
//! rule that drops the journey from the commit) and the guide's documented commands stop working.
//! Also (#3167): without an isolated launcher, approve and sabotage must say that, not name a
//! command that cannot succeed or answer `internal`; an unknown flow id is named as unknown.
//! Real CLI, Git and child processes; no browser, Node or provider. Cost: a few seconds after
//! build; needs `sh` and `python3`.
#[path = "support/mod.rs"]
mod support;
use std::path::Path;

use serde_json::Value;

fn graphhelm(project: &Path, args: &[&str]) -> (i32, Value) {
    let mut command = graphhelm_process::command(assert_cmd::cargo::cargo_bin!("graphhelm"));
    #[cfg(windows)]
    {
        // The example's CLI act runs `sh`; Git Bash can be installed without `sh` on PATH.
        let git_bin = Path::new(r"C:\Program Files\Git\bin");
        if git_bin.join("sh.exe").is_file() {
            let mut path = std::ffi::OsString::from(git_bin.as_os_str());
            path.push(";");
            path.push(std::env::var_os("PATH").unwrap_or_default());
            command.env("PATH", path);
        }
    }
    let out = command
        .current_dir(project)
        .arg("--json")
        .args(args)
        .output()
        .unwrap();
    (
        out.status.code().unwrap(),
        serde_json::from_slice(&out.stdout).unwrap_or(Value::Null),
    )
}

fn git(project: &Path, args: &[&str]) {
    let status = graphhelm_process::command("git")
        .arg("-C")
        .arg(project)
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn sabotage(project: &Path, flow: &str) -> (i32, Value) {
    graphhelm(
        project,
        &[
            "keel",
            "test",
            "sabotage",
            "--repo",
            ".",
            "--journey",
            flow,
            "--patch",
            "sabotage/break-items.diff",
        ],
    )
}

fn commit(project: &Path, message: &str) {
    git(project, &["add", "-A"]);
    git(
        project,
        &["commit", "--quiet", "--no-verify", "-m", message],
    );
}

fn codes(reply: &Value) -> Vec<&str> {
    reply["data"]["files"][0]["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|finding| finding["code"].as_str())
        .collect()
}

/// Starts a preview and reads it until it ends, as the walk-through tells the reader to.
fn preview(project: &Path, confirm: &[&str]) -> Value {
    let base = ["journey", "preview", "quickstart", "--project", "."];
    let (code, reply) = graphhelm(project, &[&base[..], confirm].concat());
    assert_eq!(code, 0, "{reply}");
    let deadline = std::time::Instant::now()
        + support::time_scale::scaled(std::time::Duration::from_secs(120));
    loop {
        let (_, read) = graphhelm(project, &[&base[..], &["--read"]].concat());
        if read["data"]["state"] != "running" {
            return read["data"].clone();
        }
        assert!(std::time::Instant::now() < deadline, "never ended: {read}");
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

#[test]
fn the_quickstart_example_validates_green_and_its_sabotage_is_caught() {
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/jpd-quickstart");
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    copy(&example, root);

    git(root, &["init", "--quiet", "--object-format=sha1"]);
    git(
        root,
        &["config", "user.email", "quickstart@example.invalid"],
    );
    git(root, &["config", "user.name", "Quickstart"]);
    for args in [
        &["init", "--harness", "claude-code", "--project", "."][..],
        &[
            "journey",
            "compile",
            "quickstart",
            "--fmt",
            "--include-draft",
            "--project",
            ".",
        ],
    ] {
        let (code, reply) = graphhelm(root, args);
        assert_eq!(code, 0, "{args:?}: {reply}");
    }
    commit(root, "app and draft journey");

    // A draft never runs its `cli` act, so validation cannot be green yet.
    let (code, report) = graphhelm(root, &["keel", "test", "validation", "--repo", "."]);
    assert_eq!(code, 2, "{report}");
    // ml-saas trial: the exit 2 must say why (a draft), not only `ok: false`.
    // The concrete cause stays first; the draft is named beside it, never instead of it.
    assert_eq!(
        report["data"]["failures"][0]["reason"], "execution_failed",
        "{report}"
    );
    assert_eq!(
        report["data"]["failures"][0]["reasons"],
        serde_json::json!(["execution_failed", "flow_not_approved"]),
        "{report}"
    );
    assert_eq!(
        report["diagnostics"][0]["code"], "GHCLI039_KEEL_VALIDATION_BLOCKED",
        "{report}"
    );

    let approve = [
        "journey",
        "approve",
        "quickstart",
        "--token-file",
        ".graphhelm/events.token",
        "--project",
        ".",
    ];

    // Shared launcher, then no launcher file: a sabotage never breaks a running app, so both
    // refusals say why and neither names a command that cannot succeed. Nothing is launched.
    let fixture = root.join(".graphhelm/journey-fixture.json");
    let isolated = std::fs::read_to_string(&fixture).unwrap();
    for shared in [Some(isolated.replace("true", "false")), None] {
        match &shared {
            Some(text) => std::fs::write(&fixture, text).unwrap(),
            None => std::fs::remove_file(&fixture).unwrap(),
        }
        commit(root, "no isolated launcher");
        let (_, reply) = graphhelm(root, &approve);
        let finding = reply["data"]["files"][0]["findings"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|finding| finding["code"] == "flow.sabotage_missing")
            .unwrap_or_else(|| panic!("{reply}"));
        assert_eq!(finding["pointer"], "/launcher/isolated", "{reply}");
        let next = finding["message"].as_str().unwrap();
        assert!(next.contains("--override-reason"), "{next}");
        assert!(!next.contains("keel test sabotage"), "{next}");
        let (code, report) = sabotage(root, "quickstart");
        assert_eq!(code, 2, "{report}");
        assert_eq!(
            report["data"]["baselineCause"], "launcher_not_isolated",
            "{report}"
        );
        assert_eq!(
            report["data"]["baselineFailures"][0]["detail"], "preview.launcher_not_isolated",
            "{report}"
        );
        assert_eq!(
            report["diagnostics"][0]["path"], "/launcher/isolated",
            "{report}"
        );
    }
    std::fs::write(&fixture, &isolated).unwrap();
    commit(root, "isolated launcher");

    // An id with no committed flow is named, never an empty `baseline_not_green`.
    let said = |report: &Value| report["diagnostics"][0]["message"].to_string();
    let (_, report) = sabotage(root, "no-such-flow");
    assert!(said(&report).contains("does not exist"), "{report}");
    let later = root.join(".graphhelm/journeys/later.journey.yaml");
    std::fs::copy(
        root.join(".graphhelm/journeys/quickstart.journey.yaml"),
        &later,
    )
    .unwrap();
    let (_, report) = sabotage(root, "later");
    assert!(said(&report).contains("is not committed"), "{report}");
    std::fs::remove_file(&later).unwrap();

    // A real preview, never a seeded record: the reader has only these commands to get a pass.
    let held = preview(root, &[]);
    assert_eq!(held["result"], "held", "{held}");
    assert_eq!(
        held["cliConfirm"]["argv"],
        serde_json::json!(["sh hello.sh"]),
        "{held}"
    );
    let digest = held["cliConfirm"]["digest"].as_str().unwrap();
    let passed = preview(
        root,
        &[
            "--confirm",
            "--confirm-digest",
            digest,
            "--token-file",
            ".graphhelm/events.token",
        ],
    );
    assert_eq!(passed["result"], "pass", "{passed}");

    // #3167: a passing preview alone no longer approves; the refusal names both missing records.
    let (code, reply) = graphhelm(root, &approve);
    assert_ne!(code, 0, "{reply}");
    assert_eq!(
        codes(&reply),
        ["flow.challenge_missing", "flow.sabotage_missing"],
        "{reply}"
    );

    let (code, report) = sabotage(root, "quickstart");
    assert_eq!(code, 0, "{report}");
    assert_eq!(report["data"]["verdict"], "caught", "{report}");
    assert_eq!(
        report["data"]["failing"][0]["execution"], "drift",
        "{report}"
    );
    assert_eq!(
        report["data"]["recorded"],
        serde_json::json!(["quickstart"]),
        "{report}"
    );
    for (by, attacked) in [
        ("first-session", "each expected value against the product"),
        (
            "second-session",
            "what a broken items route would still pass",
        ),
    ] {
        let (code, reply) = graphhelm(
            root,
            &[
                "journey",
                "challenge",
                "quickstart",
                "--project",
                ".",
                "--by",
                by,
                "--attacked",
                attacked,
                "--outcome",
                "held",
            ],
        );
        assert_eq!(code, 0, "{reply}");
    }
    let (code, reply) = graphhelm(root, &approve);
    assert_eq!(code, 0, "{reply}");
    git(root, &["add", "-A"]);
    git(
        root,
        &[
            "commit",
            "--quiet",
            "--no-verify",
            "-m",
            "approve quickstart",
        ],
    );

    let (code, report) = graphhelm(root, &["keel", "test", "validation", "--repo", "."]);
    assert_eq!(code, 0, "{report}");
    assert_eq!(
        report["data"]["paths"][0]["execution"], "completed",
        "{report}"
    );

    // ml-saas trial: a hand-written `*.json` beside the flows is named `unsupported` with its
    // reason and never blocks a sweep whose every declared path completed.
    std::fs::write(root.join(".graphhelm/journeys/legacy.json"), "{}").unwrap();
    let (code, report) = graphhelm(root, &["keel", "test", "validation", "--repo", "."]);
    assert_eq!(code, 0, "{report}");
    let legacy = &report["data"]["standaloneContracts"][0];
    assert_eq!(
        legacy["reason"], "standalone_contract_not_executed",
        "{report}"
    );
    std::fs::remove_file(root.join(".graphhelm/journeys/legacy.json")).unwrap();
}
