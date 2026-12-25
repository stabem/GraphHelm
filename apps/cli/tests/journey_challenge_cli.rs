//! #3167: `journey approve` needs, for the flow's exact content, the passing preview, two held
//! `journey challenge` records from different sessions and one red sabotage run. Credible
//! defects: one session counted twice, a record that survives an edit, a broken challenge
//! outvoted or erased with its file, a grant or an agent overriding the gate, an override that
//! also waives the preview, and an approved flow asking again. Real CLI, Git and owner store;
//! the preview and sabotage records are seeded (`jpd_quickstart_example` proves the real
//! sabotage record).

use std::path::Path;

use serde_json::Value;

#[path = "support/mod.rs"]
mod support;
use support::{owner_token, passing_preview, seed_sabotage};

const FLOW: &str = ".graphhelm/journeys/checkout.journey.yaml";
const MISSING_BOTH: [&str; 2] = ["flow.challenge_missing", "flow.sabotage_missing"];
const LAUNCHER: &str = ".graphhelm/journey-fixture.json";
const ISOLATED: &str =
    r#"{"schema":"graphhelm-journey-fixture/1","script":"launch.sh","isolated":true}"#;

/// The checkout flow with its scope files, committed, and the project's owner token.
fn project() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in [
        ("app/cart/page.tsx", "export {}"),
        ("app/checkout/page.tsx", "export {}"),
        ("app/api/pay/route.ts", "export {}"),
        (LAUNCHER, ISOLATED),
        (
            FLOW,
            include_str!("fixtures/journey_flow/checkout.journey.yaml"),
        ),
    ] {
        let file = dir.path().join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    let token = owner_token(dir.path());
    git(dir.path(), &["init", "-q"]);
    commit(dir.path());
    (dir, token)
}

fn commit(project: &Path) {
    for args in [
        &["add", "-A"][..],
        &[
            "-c",
            "user.email=owner@example.invalid",
            "-c",
            "user.name=owner",
            "commit",
            "-qm",
            "project",
        ],
    ] {
        git(project, args);
    }
}

fn git(project: &Path, args: &[&str]) {
    let status = graphhelm_process::command("git")
        .args(args)
        .current_dir(project)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

fn journey(project: &Path, args: &[&str]) -> (bool, Value) {
    let out = graphhelm_process::command(assert_cmd::cargo::cargo_bin!("graphhelm"))
        .args(["--json", "journey"])
        .args(args)
        .arg("--project")
        .arg(project)
        .output()
        .unwrap();
    (
        out.status.success(),
        serde_json::from_slice(&out.stdout).unwrap_or(Value::Null),
    )
}

fn approve(project: &Path, token: &str, extra: &[&str]) -> (bool, Value) {
    let base = ["approve", "checkout", "--token-file", token];
    journey(project, &[&base[..], extra].concat())
}

fn challenge(project: &Path, by: &str, outcome: &str) -> (bool, Value) {
    journey(
        project,
        &[
            "challenge",
            "checkout",
            "--by",
            by,
            "--attacked",
            "a paid order with an empty cart",
            "--outcome",
            outcome,
        ],
    )
}

/// The codes of a refused approve's findings.
fn codes(reply: &Value) -> Vec<&str> {
    reply["data"]["files"][0]["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|finding| finding["code"].as_str())
        .collect()
}

fn message<'a>(reply: &'a Value, code: &str) -> &'a str {
    reply["data"]["files"][0]["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|finding| finding["code"] == code)
        .and_then(|finding| finding["message"].as_str())
        .unwrap_or_default()
}

fn digest(reply: &Value) -> &str {
    reply["data"]["digest"].as_str().unwrap()
}

fn records(project: &Path, prefix: &str) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(project.join(".graphhelm/owner-records"))
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with(prefix))
        })
        .collect()
}

fn approvable(project: &Path) -> bool {
    let (_, reply) = journey(project, &["flows"]);
    reply["data"]["flows"][0]["approvable"] == true
}

fn edit_flow(project: &Path) {
    let path = project.join(FLOW);
    let text = std::fs::read_to_string(&path).unwrap();
    let edited = text.replace("sees the order confirmed.", "sees the order number.");
    assert_ne!(edited, text, "the fixture flow says what the shopper sees");
    std::fs::write(path, edited).unwrap();
}

#[test]
fn approval_needs_two_sessions_and_a_red_sabotage_run_of_this_content() {
    let (dir, token) = project();
    let root = dir.path();
    let flow_before = std::fs::read(root.join(FLOW)).unwrap();
    passing_preview(root, "checkout");

    let (ok, reply) = approve(root, &token, &[]);
    assert!(!ok, "{reply}");
    assert_eq!(codes(&reply), MISSING_BOTH, "{reply}");
    let next = message(&reply, "flow.challenge_missing");
    assert!(
        next.contains("graphhelm journey challenge checkout --by"),
        "{next}"
    );
    let next = message(&reply, "flow.sabotage_missing");
    assert!(
        next.contains("graphhelm keel test sabotage --repo . --journey checkout --patch"),
        "{next}"
    );
    // A screen flow with no isolated launcher cannot be sabotaged: the command is not named.
    std::fs::remove_file(root.join(LAUNCHER)).unwrap();
    commit(root);
    let (_, reply) = approve(root, &token, &[]);
    let next = message(&reply, "flow.sabotage_missing");
    assert!(
        next.contains("isolated launcher") && !next.contains("keel test sabotage"),
        "{next}"
    );
    std::fs::write(root.join(LAUNCHER), ISOLATED).unwrap();
    commit(root);
    assert_eq!(std::fs::read(root.join(FLOW)).unwrap(), flow_before);

    let (ok, first) = challenge(root, "qa-one", "held");
    assert!(ok, "{first}");
    let (_, reply) = approve(root, &token, &[]);
    assert_eq!(codes(&reply), MISSING_BOTH, "one challenge: {reply}");

    // The same session again, in other letter case, is still one session.
    let (ok, again) = challenge(root, "QA-One", "held");
    assert!(ok, "{again}");
    let (_, reply) = approve(root, &token, &[]);
    assert_eq!(codes(&reply), MISSING_BOTH, "one name twice: {reply}");
    assert!(
        message(&reply, "flow.challenge_missing").contains("and it has 1;"),
        "{reply}"
    );

    let (ok, second) = challenge(root, "qa-two", "held");
    assert!(ok, "{second}");
    assert_eq!(
        second["data"]["missing"][0]["code"],
        "flow.sabotage_missing"
    );
    let (_, reply) = approve(root, &token, &[]);
    assert_eq!(codes(&reply), ["flow.sabotage_missing"], "{reply}");
    assert!(!approvable(root), "offered for approval without sabotage");

    seed_sabotage(root, "checkout", digest(&second));
    assert!(approvable(root), "every record is there");

    // A held record counts only while its description file is the one recorded.
    let held_file = records(root, "journey-challenged-")
        .into_iter()
        .find(|file| std::fs::read_to_string(file).unwrap().contains("qa-two"))
        .expect("qa-two's challenge file");
    let recorded = std::fs::read_to_string(&held_file).unwrap();
    std::fs::write(&held_file, recorded.replace("qa-two", "qa-six")).unwrap();
    let (_, reply) = approve(root, &token, &[]);
    assert_eq!(
        codes(&reply),
        ["flow.challenge_missing"],
        "altered: {reply}"
    );
    std::fs::remove_file(&held_file).unwrap();
    let (_, reply) = approve(root, &token, &[]);
    assert_eq!(
        codes(&reply),
        ["flow.challenge_missing"],
        "removed: {reply}"
    );
    std::fs::write(&held_file, recorded).unwrap();

    let (ok, reply) = approve(root, &token, &[]);
    assert!(ok, "{reply}");
    assert_eq!(reply["data"]["override"], Value::Null, "{reply}");

    // A new content has none of the records, however many the old one had.
    edit_flow(root);
    passing_preview(root, "checkout");
    let (ok, reply) = approve(root, &token, &[]);
    assert!(!ok, "{reply}");
    assert_eq!(codes(&reply), MISSING_BOTH, "after an edit: {reply}");
}

/// #3176: a sabotage runs the committed `HEAD`, so approve names it, or says why it cannot run,
/// from the committed launcher. An uncommitted edit changes neither the reason nor the refusal.
#[test]
fn the_refusal_reads_the_launcher_a_sabotage_would_run() {
    let shared = r#"{"schema":"graphhelm-journey-fixture/1","script":"launch.sh"}"#;
    let (dir, token) = project();
    let root = dir.path();
    passing_preview(root, "checkout");
    let refusal = |runs: bool| {
        let (ok, reply) = approve(root, &token, &[]);
        assert!(!ok, "{reply}");
        assert_eq!(codes(&reply), MISSING_BOTH, "{reply}");
        let next = message(&reply, "flow.sabotage_missing");
        assert_eq!(next.contains("keel test sabotage"), runs, "{next}");
        assert_eq!(
            next.contains("no committed isolated launcher"),
            !runs,
            "{next}"
        );
    };

    // Committed isolated; the working copy drops the flag, then loses the file.
    std::fs::write(root.join(LAUNCHER), shared).unwrap();
    refusal(true);
    std::fs::remove_file(root.join(LAUNCHER)).unwrap();
    refusal(true);

    // Committed shared; the working copy alone claims isolation.
    std::fs::write(root.join(LAUNCHER), shared).unwrap();
    commit(root);
    std::fs::write(root.join(LAUNCHER), ISOLATED).unwrap();
    refusal(false);

    // A committed launcher that is not JSON or UTF-8, or larger than is read, is not isolated.
    let oversize = format!("{ISOLATED}{}", " ".repeat(64 * 1024));
    let mut not_utf8 = ISOLATED.as_bytes().to_vec();
    not_utf8.splice(1..1, *b"\"note\":\"\xff\",");
    for committed in [b"{".to_vec(), oversize.into_bytes(), not_utf8] {
        std::fs::write(root.join(LAUNCHER), committed).unwrap();
        commit(root);
        std::fs::write(root.join(LAUNCHER), ISOLATED).unwrap();
        refusal(false);
    }
}

#[test]
fn a_broken_challenge_refuses_until_the_content_changes() {
    let (dir, token) = project();
    let root = dir.path();
    passing_preview(root, "checkout");
    let (_, held) = challenge(root, "qa-one", "held");
    challenge(root, "qa-two", "held");
    seed_sabotage(root, "checkout", digest(&held));
    let (ok, broken) = challenge(root, "qa-three", "broken");
    assert!(ok, "{broken}");

    let (ok, reply) = approve(root, &token, &[]);
    assert!(!ok, "{reply}");
    assert_eq!(codes(&reply), ["flow.challenge_broken"], "{reply}");

    // Removing the description files does not remove the refusal.
    for file in records(root, "journey-challenged-") {
        std::fs::remove_file(file).unwrap();
    }
    let (_, reply) = approve(root, &token, &[]);
    assert_eq!(codes(&reply), ["flow.challenge_broken"], "{reply}");

    // The changed content starts clean: nothing is broken, everything is still to do.
    edit_flow(root);
    passing_preview(root, "checkout");
    let (_, reply) = approve(root, &token, &[]);
    assert_eq!(codes(&reply), MISSING_BOTH, "{reply}");
}

#[test]
fn only_the_owner_overrides_with_a_reason_and_the_approval_then_stays() {
    let (dir, token) = project();
    let root = dir.path();
    let reason = ["--override-reason", "the second reviewer is unavailable"];

    // The override waives the two records, never the preview.
    let (ok, reply) = approve(root, &token, &reason);
    assert!(!ok, "approved with no passing preview: {reply}");
    assert!(
        !codes(&reply).contains(&"flow.challenge_missing"),
        "{reply}"
    );
    passing_preview(root, "checkout");

    // No owner token, no override.
    let (ok, reply) = journey(root, &[&["approve", "checkout"][..], &reason].concat());
    assert!(!ok, "{reply}");
    // An empty reason is not a reason.
    let (ok, reply) = approve(root, &token, &["--override-reason", "  "]);
    assert!(!ok, "{reply}");

    // A grant cannot override: no flag for it, and its plain approve meets the gate.
    let grant = root.join("grant.json");
    std::fs::write(
        &grant,
        r#"{"grants":[{"id":"g-qa","actor":"keel-journey-qa","scope":["journey.approve"],"revoked":false}]}"#,
    )
    .unwrap();
    let grant = grant.to_str().unwrap();
    let by_grant = [
        "approve-grant",
        "checkout",
        "--grant",
        grant,
        "--actor",
        "keel-journey-qa",
    ];
    let (ok, reply) = journey(root, &[&by_grant[..], &reason].concat());
    assert!(!ok, "a grant took an override: {reply}");
    let (ok, reply) = journey(root, &by_grant);
    assert!(!ok, "{reply}");
    assert_eq!(codes(&reply), MISSING_BOTH, "{reply}");
    assert!(records(root, "journey-waived-").is_empty());

    let (ok, reply) = approve(root, &token, &reason);
    assert!(ok, "{reply}");
    assert_eq!(reply["data"]["override"]["reason"], reason[1], "{reply}");
    assert_eq!(
        reply["data"]["override"]["waived"],
        serde_json::json!(MISSING_BOTH),
        "{reply}"
    );
    let waived = records(root, "journey-waived-");
    assert_eq!(waived.len(), 1, "{waived:?}");
    let record = std::fs::read_to_string(&waived[0]).unwrap();
    assert!(record.contains(reason[1]), "{record}");

    // Approved at this content: the same approve asks for nothing again.
    let (ok, reply) = approve(root, &token, &[]);
    assert!(ok, "{reply}");
}

#[test]
fn a_challenge_takes_bounded_text_from_a_session_shaped_name() {
    let (dir, _) = project();
    let root = dir.path();
    let long = "a".repeat(4097);
    let base = ["challenge", "checkout", "--outcome", "held"];
    for (by, attacked) in [
        ("two words", "the cart"),
        ("", "the cart"),
        ("qa-one", ""),
        ("qa-one", long.as_str()),
        ("qa-one", "token ghp_0123456789abcdefghijklmnopqrstuvwxyz"),
    ] {
        let args = [&base[..], &["--by", by, "--attacked", attacked]].concat();
        let (ok, reply) = journey(root, &args);
        assert!(!ok, "{by:?} was accepted: {reply}");
    }
    let (ok, reply) = journey(
        root,
        &[
            "challenge",
            "absent",
            "--by",
            "qa-one",
            "--attacked",
            "the cart",
            "--outcome",
            "held",
        ],
    );
    assert!(!ok, "{reply}");
    let owner_records = root.join(".graphhelm/owner-records");
    assert!(
        !owner_records.exists() || records(root, "journey-challenged-").is_empty(),
        "a refused challenge was recorded"
    );
}
