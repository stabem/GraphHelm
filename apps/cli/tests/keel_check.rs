//! `graphhelm keel check` (#1330): the scope counter reached through the installed binary.
//!
//! Every case builds a real git repository with two commits and runs the binary on the range, so
//! the git invocation, the embedded policy and the envelope are all under test, not only the core
//! function. The oracle for each case is a literal: the rule id, the exit code, the counts.

#[path = "support/mod.rs"]
mod support;
use assert_cmd::Command;
use graphhelm_events::EvidenceOpener;
use serde_json::Value;
use std::fs;
use std::path::Path;
use support::owner_token;
use tempfile::TempDir;

fn git(repo: &Path, args: &[&str]) {
    let status = graphhelm_process::command("git")
        .arg("-C")
        .arg(repo)
        .args([
            "-c",
            "user.name=keel",
            "-c",
            "user.email=keel@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

/// A repository whose `HEAD~1..HEAD` range adds `src/lib.rs` content and whatever `extra` names.
fn repository(extra: &[(&str, &str)]) -> TempDir {
    let repo = tempfile::tempdir().unwrap();
    git(repo.path(), &["init", "-q"]);
    fs::create_dir_all(repo.path().join("src")).unwrap();
    fs::write(repo.path().join("src/lib.rs"), "pub fn old() {}\n").unwrap();
    git(repo.path(), &["add", "."]);
    git(repo.path(), &["commit", "-q", "-m", "base"]);
    fs::write(
        repo.path().join("src/lib.rs"),
        "pub fn old() {}\npub fn added() {}\n",
    )
    .unwrap();
    for (path, body) in extra {
        let full = repo.path().join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, body).unwrap();
    }
    git(repo.path(), &["add", "."]);
    git(repo.path(), &["commit", "-q", "-m", "change"]);
    repo
}

fn card(dir: &Path, scope: &[&str]) -> std::path::PathBuf {
    let path = dir.join("card.json");
    let card = serde_json::json!({
        "promise": "added() exists",
        "scopePaths": scope,
        "proof": "cargo test",
        "exportedSymbols": ["added"],
    });
    fs::write(&path, serde_json::to_vec(&card).unwrap()).unwrap();
    path
}

fn run(repo: &Path, card: Option<&Path>) -> (i32, Value) {
    let mut command = Command::cargo_bin("graphhelm").unwrap();
    command.args([
        "--json",
        "keel",
        "check",
        "--diff",
        "HEAD~1..HEAD",
        "--repo",
        repo.to_str().unwrap(),
    ]);
    if let Some(card) = card {
        command.args(["--card", card.to_str().unwrap()]);
    }
    // A lane shell exports the Runtime binding; a check that reads one is not hermetic.
    command
        .env_remove("GRAPHHELM_EXECUTION_ID")
        .env_remove("GRAPHHELM_TOKEN_FILE")
        .env_remove("GRAPHHELM_RUNTIME_URL");
    let output = command.output().unwrap();
    let reply: Value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("not JSON: {}", String::from_utf8_lossy(&output.stdout)));
    (output.status.code().unwrap(), reply)
}

/// Contract: an explicit binding turns a blocked verdict into a pending, sealed proposal.
/// Regression: the check prints advice but never submits it, or submits the review draft.
/// Existing check tests stop at recommendation; the HTTP admission test supplies its own signal.
/// Cost: short local CLI processes, one temporary git repo and event store; no network.
#[test]
fn routed_blocked_check_records_the_selected_pending_draft() {
    let repo = repository(&[
        ("docs/notes.md", "outside scope\n"),
        ("core/events/src/journal.rs", "pub fn changed() {}\n"),
    ]);
    let scratch = tempfile::tempdir().unwrap();
    let scope_card = card(
        scratch.path(),
        &["src/lib.rs", "core/events/src/journal.rs"],
    );
    let events = scratch.path().join("events");
    let unbound_events = scratch.path().join("unbound-events");
    let keyring = scratch.path().join("keyring");
    fs::create_dir(&keyring).unwrap();
    let key = "0101010101010101010101010101010101010101010101010101010101010101";
    let minted = Command::cargo_bin("graphhelm")
        .unwrap()
        .args(["gateway", "keyring", "init", "--keyring"])
        .arg(&keyring)
        .args(["--key-id", "route-key"])
        .env("GRAPHHELM_EVENTS_KEY", key)
        .output()
        .unwrap();
    assert!(
        minted.status.success(),
        "{}",
        String::from_utf8_lossy(&minted.stdout)
    );
    let graph =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/graphs/software-feature.yaml");
    let fixtures = scratch.path().join("fixtures.json");
    fs::write(&fixtures, br#"{"nodeOutcomes":{}}"#).unwrap();
    let unbound_start = Command::cargo_bin("graphhelm")
        .unwrap()
        .args(["--json", "execution", "start", "--file"])
        .arg(&graph)
        .args(["--events"])
        .arg(&unbound_events)
        .args(["--fixtures"])
        .arg(&fixtures)
        .args([
            "--mode",
            "supervised",
            "--execution",
            "exec_feature",
            "--held",
        ])
        .output()
        .unwrap();
    assert!(
        unbound_start.status.success(),
        "{}",
        String::from_utf8_lossy(&unbound_start.stdout)
    );
    let start = Command::cargo_bin("graphhelm")
        .unwrap()
        .args(["--json", "execution", "start", "--file"])
        .arg(&graph)
        .args(["--events"])
        .arg(&events)
        .args(["--fixtures"])
        .arg(&fixtures)
        .args(["--keyring"])
        .arg(&keyring)
        .args(["--key-id", "route-key"])
        .env("GRAPHHELM_EVENTS_KEY", key)
        .args([
            "--mode",
            "supervised",
            "--execution",
            "exec_feature",
            "--held",
        ])
        .output()
        .unwrap();
    assert!(
        start.status.success(),
        "{}",
        String::from_utf8_lossy(&start.stdout)
    );
    let hashed = Command::cargo_bin("graphhelm")
        .unwrap()
        .args(["--json", "graph", "hash"])
        .arg(&graph)
        .output()
        .unwrap();
    assert!(
        hashed.status.success(),
        "{}",
        String::from_utf8_lossy(&hashed.stdout)
    );
    let hashed: Value = serde_json::from_slice(&hashed.stdout).unwrap();
    let graph_hash = hashed["data"]["hash"].as_str().unwrap();
    let head = graphhelm_process::command("git")
        .arg("-C")
        .arg(repo.path())
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    let head = String::from_utf8(head.stdout).unwrap().trim().to_owned();
    let draft = |id: &str, version: u64, hash: &str, node: &str| {
        serde_json::json!({
            "id": id, "expectedVersion": version, "expectedHash": hash,
            "operations": [{
                "op": "addNode", "path": format!("/spec/nodes/{node}"),
                "value": {
                    "type": "agent", "name": node, "objective": "Correct the blocked scope",
                    "optionality": "required",
                    "agent": {"ephemeral": {
                        "purpose": "Correct the blocked scope",
                        "capabilities": ["repository.read"],
                        "allowedTools": ["repository.read"],
                        "prohibitedActions": ["repository.write"],
                        "inputSchema": "schema://ImplementationResult@1",
                        "outputSchema": "schema://ImplementationResult@1",
                        "instructions": "Correct the blocked scope",
                        "completionContract": {"requires": ["source_locations"]},
                        "isolationMinimum": "tier_0"
                    }},
                    "completion": {"requires": [{"outputSchemaValid": true}]},
                    "timeoutSeconds": 900
                }
            }]
        })
    };
    // #1045 (B1): a draft against a published successor binds that version by its SAFE semantic
    // hash, the one `graph replay` exposes, under `expectedSafeHash`. The content hash stays
    // unpublished.
    let safe_draft = |id: &str, version: u64, hash: &str, node: &str| {
        let mut value = draft(id, version, hash, node);
        let object = value.as_object_mut().unwrap();
        let hash = object.remove("expectedHash").unwrap();
        object.insert("expectedSafeHash".to_owned(), hash);
        value
    };
    let binding = scratch.path().join("binding.json");
    fs::write(
        &binding,
        serde_json::to_vec(&serde_json::json!({
            "expectedHead": head, "execution": "exec_feature", "task": "issue-1045",
            "node": "plan", "implementDraft": draft("draft-implement", 1, graph_hash, "route-correction"),
            "reviewDraft": draft("draft-review", 1, graph_hash, "route-review")
        }))
        .unwrap(),
    )
    .unwrap();
    let pr_body = repo.path().join("pr-body.md");
    fs::write(
        &pr_body,
        "Session: Author [2ba4e9] \u{b7} Head: 0123abcd\nSkills: keel:keel\n",
    )
    .unwrap();
    let check = |binding_path: Option<&Path>, card_path: &Path| {
        let mut command = Command::cargo_bin("graphhelm").unwrap();
        let check_events = if binding_path.is_some() {
            &events
        } else {
            &unbound_events
        };
        command
            .args([
                "--json",
                "keel",
                "check",
                "--diff",
                "HEAD~1..HEAD",
                "--repo",
            ])
            .arg(repo.path())
            .args(["--card"])
            .arg(card_path)
            .arg("--body")
            .arg(&pr_body)
            .args(["--events"])
            .arg(check_events)
            .args(["--execution", "exec_feature", "--keyring"])
            .arg(&keyring)
            .args(["--key-id", "route-key"])
            .env("GRAPHHELM_EVENTS_KEY", key)
            .env_remove("GRAPHHELM_EXECUTION_ID")
            .env_remove("GRAPHHELM_TOKEN_FILE")
            .env_remove("GRAPHHELM_RUNTIME_URL");
        if let Some(path) = binding_path {
            command.arg("--route-proposal").arg(path);
        }
        let output = command.output().unwrap();
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        (output.status.code(), reply)
    };
    let (plain_code, plain) = check(None, &scope_card);
    assert_eq!(plain_code, Some(2), "{plain}");
    assert!(plain["data"]["routeProposal"].is_null());
    let (code, checked) = check(Some(&binding), &scope_card);
    assert_eq!(code, Some(2), "{checked}");
    assert_eq!(checked["data"]["recommendation"]["step"], "implement");
    assert_eq!(checked["data"]["routeProposal"]["kind"], "keel.blocked");
    assert_eq!(checked["data"]["recommendation"]["applied"], false);
    let status = Command::cargo_bin("graphhelm")
        .unwrap()
        .args(["--json", "execution", "status", "--events"])
        .arg(&events)
        .args(["--execution", "exec_feature"])
        .output()
        .unwrap();
    assert!(
        status.status.success(),
        "{}",
        String::from_utf8_lossy(&status.stdout)
    );
    let status: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert!(
        status["data"]["attentionReasons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|reason| reason["kind"] == "pending_draft"
                && reason["draft_id"] == "draft-implement"),
        "{status}"
    );
    assert_eq!(status["data"]["signalsRecorded"], 1);
    let replay = Command::cargo_bin("graphhelm")
        .unwrap()
        .args(["--json", "graph", "replay", "--events"])
        .arg(&events)
        .output()
        .unwrap();
    assert!(
        replay.status.success(),
        "{}",
        String::from_utf8_lossy(&replay.stdout)
    );
    let replay: Value = serde_json::from_slice(&replay.stdout).unwrap();
    assert_eq!(replay["data"]["currentGraph"]["number"], 1, "{replay}");
    let digest = status["data"]["proposalDigests"]["draft-implement"]
        .as_str()
        .expect("status exposes the exact pending proposal digest");
    let approval = Command::cargo_bin("graphhelm")
        .unwrap()
        .args(["execution", "approve", "--events"])
        .arg(&events)
        .args([
            "--execution",
            "exec_feature",
            "--node",
            "route-correction",
            "--keyring",
        ])
        .arg(&keyring)
        .args([
            "--key-id",
            "route-key",
            "--actor-id",
            "route-agent",
            "--proposal-digest",
            digest,
            "--draft-id",
            "draft-implement",
        ])
        .env("GRAPHHELM_EVENTS_KEY", key)
        .output()
        .unwrap();
    assert!(
        approval.status.success(),
        "the selected implementation proposal should apply: {}",
        String::from_utf8_lossy(&approval.stdout)
    );
    let published = Command::cargo_bin("graphhelm")
        .unwrap()
        .args(["--json", "graph", "replay", "--events"])
        .arg(&events)
        .output()
        .unwrap();
    assert!(
        published.status.success(),
        "{}",
        String::from_utf8_lossy(&published.stdout)
    );
    let published: Value = serde_json::from_slice(&published.stdout).unwrap();
    assert_eq!(
        published["data"]["currentGraph"]["number"], 2,
        "{published}"
    );
    let published_hash = published["data"]["currentGraph"]["semanticHash"]
        .as_str()
        .expect("replay exposes the approved graph hash");
    let first_status = Command::cargo_bin("graphhelm")
        .unwrap()
        .args(["--json", "execution", "status", "--events"])
        .arg(&events)
        .args(["--execution", "exec_feature"])
        .output()
        .unwrap();
    assert!(
        first_status.status.success(),
        "{}",
        String::from_utf8_lossy(&first_status.stdout)
    );
    let first_status: Value = serde_json::from_slice(&first_status.stdout).unwrap();
    assert_eq!(
        first_status["data"]["nodeStates"]["route-correction"], "ready",
        "{first_status}"
    );
    assert!(
        first_status["data"]["nodeStates"]["route-review"].is_null(),
        "{first_status}"
    );
    // Read the persisted event and decrypt its sealed envelope. A response alone could claim
    // admission while dropping the checked head or the precise scope finding.
    struct Clock;
    impl graphhelm_protocols::Clock for Clock {
        fn now(&self) -> chrono::DateTime<chrono::Utc> {
            chrono::Utc::now()
        }
    }
    struct Ids;
    impl graphhelm_protocols::IdGenerator for Ids {
        fn next_id(&self, prefix: &'static str) -> String {
            format!("{prefix}-test")
        }
    }
    let store = graphhelm_events::LocalEventRepository::open(
        &events,
        std::sync::Arc::new(Clock),
        std::sync::Arc::new(Ids),
    )
    .unwrap();
    let (stream, history) = store.read_unique_replay_stream().unwrap();
    let recorded = history
        .iter()
        .find(|event| {
            matches!(
                event.kind,
                graphhelm_protocols::EventKind::SignalRecorded(_)
            )
        })
        .unwrap();
    let reference = recorded
        .evidence_refs
        .first()
        .expect("signal has sealed evidence");
    let sealed = match store
        .sealed_evidence(&stream.scope, reference.evidence_id())
        .unwrap()
    {
        graphhelm_events::EvidenceRead::Available(sealed) => sealed,
        other => panic!("signal evidence unavailable: {other:?}"),
    };
    let provider = graphhelm_sealed_key_provider::SealedKeyProvider::open(
        &keyring,
        "route-key",
        graphhelm_events::SecretBytes::new(vec![1; 32]),
    )
    .unwrap();
    let protector = graphhelm_events::EvidenceProtector::new(provider);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let envelope = runtime
        .block_on(protector.open(stream.scope.clone(), &sealed))
        .unwrap();
    let signal: Value = envelope.expose(|bytes| serde_json::from_slice(bytes).unwrap());
    assert_eq!(signal["type"], "keel.blocked");
    assert_eq!(signal["source"]["id"], "plan");
    assert_eq!(signal["proposal"]["id"], "draft-implement");
    let evidence = signal["evidence"].as_array().unwrap();
    for exact in [
        format!("head:{head}"),
        "task:issue-1045".into(),
        "node:plan".into(),
        "finding:keel.scope.path_outside_card".into(),
        "path:docs/notes.md".into(),
    ] {
        assert!(
            evidence.iter().any(|value| value == &exact),
            "missing {exact}: {signal}"
        );
    }
    assert_eq!(
        history
            .iter()
            .filter(|event| matches!(event.kind, graphhelm_protocols::EventKind::DraftProposed(_)))
            .count(),
        1
    );
    let stale = scratch.path().join("stale.json");
    fs::write(
        &stale,
        serde_json::to_vec(&serde_json::json!({
            "expectedHead": "0000000000000000000000000000000000000000",
            "execution": "exec_feature", "task": "issue-1045", "node": "route-correction",
            "implementDraft": draft("draft-stale-implement", 1, graph_hash, "stale-implement"),
            "reviewDraft": draft("draft-stale-review", 1, graph_hash, "stale-review")
        }))
        .unwrap(),
    )
    .unwrap();
    let (stale_code, stale_reply) = check(Some(&stale), &scope_card);
    assert_eq!(stale_code, Some(3), "{stale_reply}");
    assert_eq!(stale_reply["data"]["recommendation"]["step"], "implement");
    assert_eq!(
        stale_reply["diagnostics"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["path"],
        "/routeProposal/expectedHead"
    );
    fs::write(repo.path().join("docs/notes.md"), "corrected scope\n").unwrap();
    fs::write(
        repo.path().join("core/events/src/journal.rs"),
        "pub fn changed() {}\npub fn corrected() {}\n",
    )
    .unwrap();
    git(repo.path(), &["add", "docs/notes.md"]);
    git(repo.path(), &["add", "core/events/src/journal.rs"]);
    git(repo.path(), &["commit", "-q", "-m", "correct scope"]);
    let corrected_head = graphhelm_process::command("git")
        .arg("-C")
        .arg(repo.path())
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    let corrected_head = String::from_utf8(corrected_head.stdout)
        .unwrap()
        .trim()
        .to_owned();
    let passing_card = card(
        scratch.path(),
        &["src/lib.rs", "docs/notes.md", "core/events/src/journal.rs"],
    );
    fs::write(
        &binding,
        serde_json::to_vec(&serde_json::json!({
            "expectedHead": corrected_head,
            "execution": "exec_feature",
            "task": "issue-1045",
            "node": "route-correction",
            "implementDraft": safe_draft("draft-implement-next", 2, published_hash, "route-correction-next"),
            "reviewDraft": safe_draft("draft-review", 2, published_hash, "route-review")
        }))
        .unwrap(),
    )
    .unwrap();
    let (pass_code, passed) = check(Some(&binding), &passing_card);
    assert_eq!(pass_code, Some(0), "{passed}");
    assert_eq!(passed["data"]["routeProposal"]["kind"], "keel.passed");
    let before_review_approval = Command::cargo_bin("graphhelm")
        .unwrap()
        .args(["--json", "graph", "replay", "--events"])
        .arg(&events)
        .output()
        .unwrap();
    assert!(before_review_approval.status.success());
    let before_review_approval: Value =
        serde_json::from_slice(&before_review_approval.stdout).unwrap();
    assert_eq!(
        before_review_approval["data"]["currentGraph"]["number"], 2,
        "{before_review_approval}"
    );
    let status = Command::cargo_bin("graphhelm")
        .unwrap()
        .args(["--json", "execution", "status", "--events"])
        .arg(&events)
        .args(["--execution", "exec_feature"])
        .output()
        .unwrap();
    let status: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(status["data"]["signalsRecorded"], 2, "{status}");
    assert!(status["data"]["attentionReasons"].as_array().unwrap().iter()
        .any(|reason| reason["kind"] == "pending_draft" && reason["draft_id"] == "draft-review"), "{status}");
    // Admission leaves publication unchanged: the review route is pending, not applied.
    assert!(
        status["data"]["nodeStates"]["route-review"].is_null(),
        "{status}"
    );
    // #1045: its exact approval now applies. The draft bound version 2 by the safe hash that
    // `graph replay` exposed, so a lane needs no unpublished content hash to reach version 3.
    let review_digest = status["data"]["proposalDigests"]["draft-review"]
        .as_str()
        .expect("status exposes the exact pending review proposal digest")
        .to_owned();
    let review_approval = Command::cargo_bin("graphhelm")
        .unwrap()
        .args(["execution", "approve", "--events"])
        .arg(&events)
        .args([
            "--execution",
            "exec_feature",
            "--node",
            "route-review",
            "--keyring",
        ])
        .arg(&keyring)
        .args([
            "--key-id",
            "route-key",
            "--actor-id",
            "route-agent",
            "--proposal-digest",
            &review_digest,
            "--draft-id",
            "draft-review",
        ])
        .env("GRAPHHELM_EVENTS_KEY", key)
        .output()
        .unwrap();
    assert!(
        review_approval.status.success(),
        "a draft bound by the published safe hash should apply: {}",
        String::from_utf8_lossy(&review_approval.stdout)
    );
    let after_review = Command::cargo_bin("graphhelm")
        .unwrap()
        .args(["--json", "graph", "replay", "--events"])
        .arg(&events)
        .output()
        .unwrap();
    let after_review: Value = serde_json::from_slice(&after_review.stdout).unwrap();
    assert_eq!(
        after_review["data"]["currentGraph"]["number"], 3,
        "{after_review}"
    );
    let routed = Command::cargo_bin("graphhelm")
        .unwrap()
        .args(["--json", "execution", "status", "--events"])
        .arg(&events)
        .args(["--execution", "exec_feature"])
        .output()
        .unwrap();
    let routed: Value = serde_json::from_slice(&routed.stdout).unwrap();
    assert_eq!(
        routed["data"]["nodeStates"]["route-review"], "ready",
        "{routed}"
    );

    let (_, history) = store.read_unique_replay_stream().unwrap();
    assert_eq!(
        history
            .iter()
            .filter(|event| matches!(
                event.kind,
                graphhelm_protocols::EventKind::SignalRecorded(_)
            ))
            .count(),
        2
    );
    let recorded = history
        .iter()
        .filter(|event| {
            matches!(
                event.kind,
                graphhelm_protocols::EventKind::SignalRecorded(_)
            )
        })
        .nth(1)
        .unwrap();
    let reference = recorded.evidence_refs.first().unwrap();
    let sealed = match store
        .sealed_evidence(&stream.scope, reference.evidence_id())
        .unwrap()
    {
        graphhelm_events::EvidenceRead::Available(sealed) => sealed,
        other => panic!("signal evidence unavailable: {other:?}"),
    };
    let envelope = runtime
        .block_on(protector.open(stream.scope.clone(), &sealed))
        .unwrap();
    let signal: Value = envelope.expose(|bytes| serde_json::from_slice(bytes).unwrap());
    assert_eq!(signal["type"], "keel.passed");
    assert!(
        signal["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|value| { value == "finding:keel.invariant.persistence" }),
        "warning finding ID missing from evidence: {signal}"
    );
    assert!(
        signal["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|value| { value == "path:core/events/src/journal.rs" }),
        "warning finding path missing from evidence: {signal}"
    );
    assert!(
        signal["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|value| value == &format!("head:{corrected_head}")),
        "the review route is bound to the corrected head: {signal}"
    );
    // Both cycles are published: the original blocked finding must still open from this fresh
    // read with its own head and rule, not the corrected ones.
    let original = history
        .iter()
        .find(|event| {
            matches!(
                event.kind,
                graphhelm_protocols::EventKind::SignalRecorded(_)
            )
        })
        .unwrap();
    let sealed = match store
        .sealed_evidence(
            &stream.scope,
            original.evidence_refs.first().unwrap().evidence_id(),
        )
        .unwrap()
    {
        graphhelm_events::EvidenceRead::Available(sealed) => sealed,
        other => panic!("original signal evidence unavailable: {other:?}"),
    };
    let envelope = runtime
        .block_on(protector.open(stream.scope.clone(), &sealed))
        .unwrap();
    let original: Value = envelope.expose(|bytes| serde_json::from_slice(bytes).unwrap());
    assert_eq!(original["type"], "keel.blocked", "{original}");
    let evidence = original["evidence"].as_array().unwrap();
    for exact in [
        format!("head:{head}"),
        "finding:keel.scope.path_outside_card".into(),
    ] {
        assert!(
            evidence.iter().any(|value| value == &exact),
            "original evidence lost {exact} after both cycles: {original}"
        );
    }
    assert!(
        !evidence
            .iter()
            .any(|value| value == &format!("head:{corrected_head}")),
        "{original}"
    );
}

fn run_verdict(comments: &Path, head: &str, reviewer: &str) -> (i32, Value) {
    let output = Command::cargo_bin("graphhelm")
        .unwrap()
        .args([
            "--json",
            "keel",
            "verdict",
            "--head",
            head,
            "--reviewer",
            reviewer,
            "--comments",
        ])
        .arg(comments)
        .output()
        .unwrap();
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap_or_else(|_| {
        panic!(
            "expected a structured verdict result, got: {}",
            String::from_utf8_lossy(&output.stdout)
        )
    });
    (output.status.code().unwrap_or(1), reply)
}

/// The offline reader admits only a matching reviewer and head, and exposes matching BLOCKs.
/// Cost: six short CLI processes and one small local JSON snapshot; no server or network.
#[test]
fn keel_verdict_matches_only_the_requested_head_and_reviewer() {
    let snapshot = tempfile::tempdir().unwrap();
    let comments = snapshot.path().join("comments.json");
    let head_a = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let head_b = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    for (body, requested_head, reviewer, comment_id, expected) in [
        (
            "APPROVE\n\nSession: codex-review · Head: aaaaaaaa",
            head_a,
            "codex-review",
            "approval-a",
            serde_json::json!([{"commentId":"approval-a","verdict":"APPROVE"}]),
        ),
        (
            "APPROVE | looks good\n\nSession: codex-review · Head: bbbbbbbb",
            head_b,
            "codex-review",
            "approval-b",
            serde_json::json!([{"commentId":"approval-b","verdict":"APPROVE"}]),
        ),
        (
            "APPROVE\n\nSession: codex-review · Head: aaaaaaaa",
            head_b,
            "codex-review",
            "approval-a",
            serde_json::json!([]),
        ),
        (
            "APPROVE\n\nSession: another-reviewer · Head: bbbbbbbb",
            head_b,
            "codex-review",
            "approval-b",
            serde_json::json!([]),
        ),
        (
            "APPROVE\n\nSession: codex-review Head: bbbbbbbb",
            head_b,
            "codex-review",
            "approval-b",
            serde_json::json!([]),
        ),
        (
            "BLOCK: stale assumption\n\nSession: codex-review · Head: bbbbbbbb",
            head_b,
            "codex-review",
            "block-b",
            serde_json::json!([{"commentId":"block-b","verdict":"BLOCK"}]),
        ),
        (
            "Session: codex-review · Head: bbbbbbbb\n\n**BLOCK**\n\nFinding",
            head_b,
            "codex-review",
            "identity-first-block",
            serde_json::json!([{"commentId":"identity-first-block","verdict":"BLOCK"}]),
        ),
        (
            "Session: codex-review · Head: bbbbbbbb\n\n**BLOCK** (reason)",
            head_b,
            "codex-review",
            "bold-block-with-reason",
            serde_json::json!([{"commentId":"bold-block-with-reason","verdict":"BLOCK"}]),
        ),
    ] {
        fs::write(
            &comments,
            serde_json::json!({"comments": [{"id": comment_id, "body": body}]}).to_string(),
        )
        .unwrap();
        let (exit, reply) = run_verdict(&comments, requested_head, reviewer);
        assert_eq!(exit, 0, "{reply}");
        assert_eq!(reply["command"], "keel.verdict");
        assert_eq!(reply["data"]["verdicts"], expected);
        assert_eq!(
            reply["data"]["matchingBlockIds"],
            if ["block-b", "identity-first-block", "bold-block-with-reason"].contains(&comment_id) {
                serde_json::json!([comment_id])
            } else {
                serde_json::json!([])
            }
        );
    }
}

/// The offline reader rejects malformed and oversized snapshots before returning evidence.
/// Cost: three short CLI processes and a local fixture up to 1 MiB; no server or network.
#[test]
fn keel_verdict_refuses_malformed_and_oversized_snapshots() {
    let snapshot = tempfile::tempdir().unwrap();
    let comments = snapshot.path().join("comments.json");
    let head = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fs::write(&comments, r#"{"comments":[],"unexpected":true}"#).unwrap();
    let (exit, reply) = run_verdict(&comments, head, "codex-review");
    assert_eq!(exit, 3);
    assert_eq!(reply["command"], "keel.verdict");
    assert_eq!(reply["diagnostics"][0]["code"], "GHCLI031_KEEL_CHECK_INPUT");

    fs::write(&comments, vec![b' '; 1024 * 1024 + 1]).unwrap();
    let (exit, reply) = run_verdict(&comments, head, "codex-review");
    assert_eq!(exit, 3);
    assert_eq!(reply["command"], "keel.verdict");
    assert_eq!(reply["diagnostics"][0]["code"], "GHCLI031_KEEL_CHECK_INPUT");

    fs::write(&comments, r#"{"comments":[]}"#).unwrap();
    let (exit, reply) = run_verdict(&comments, "not-a-full-sha", "codex-review");
    assert_eq!(exit, 3);
    assert_eq!(reply["command"], "keel.verdict");
    assert_eq!(reply["diagnostics"][0]["code"], "GHCLI031_KEEL_CHECK_INPUT");
}

/// Validation must expose an invalid discovered flow as a failure, rather than treating a
/// non-executed journey as clean coverage. This protects the user-visible negative-evidence
/// boundary; existing keel check tests do not invoke the validation supervisor.
#[test]
fn validation_reports_invalid_flow_and_no_dead_code_verdict() {
    let repo = repository(&[]);
    let journeys = repo.path().join(".graphhelm/journeys");
    fs::create_dir_all(&journeys).unwrap();
    fs::write(journeys.join("broken.journey.yaml"), "not: [valid").unwrap();
    let output = Command::cargo_bin("graphhelm")
        .unwrap()
        .args([
            "--json",
            "keel",
            "test",
            "validation",
            "--repo",
            repo.path().to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(envelope["command"], "keel.test.validation");
    assert_eq!(envelope["data"]["deadConfirmed"], serde_json::json!([]));
    assert_eq!(envelope["data"]["failures"][0]["reason"], "flow_invalid");
}

/// Like `run`, with the saved pull request body passed as `--body`.
fn run_with_body(repo: &Path, card: &Path, body: &Path) -> (i32, Value) {
    let output = Command::cargo_bin("graphhelm")
        .unwrap()
        .args([
            "--json",
            "keel",
            "check",
            "--diff",
            "HEAD~1..HEAD",
            "--repo",
        ])
        .arg(repo)
        .arg("--card")
        .arg(card)
        .arg("--body")
        .arg(body)
        .env_remove("GRAPHHELM_EXECUTION_ID")
        .env_remove("GRAPHHELM_TOKEN_FILE")
        .env_remove("GRAPHHELM_RUNTIME_URL")
        .output()
        .unwrap();
    let reply: Value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("not JSON: {}", String::from_utf8_lossy(&output.stdout)));
    (output.status.code().unwrap(), reply)
}

/// `run_with_body` with a pull request body that carries a filled identity line.
fn run_read_body(repo: &Path, card: &Path) -> (i32, Value) {
    let scratch = tempfile::tempdir().unwrap();
    let body = scratch.path().join("pr-body.md");
    fs::write(
        &body,
        "Session: Author [2ba4e9] \u{b7} Head: 0123abcd\nSkills: keel:keel\n",
    )
    .unwrap();
    run_with_body(repo, card, &body)
}

/// A JSON card carries no body: without `--body` the check is refused and says the body rules did
/// not run, in the envelope and in the rendered summary a terminal gets (`--pretty`).
#[test]
fn a_json_card_without_a_body_is_refused_as_body_unread() {
    let repo = repository(&[("src/lib.rs", "planned edit\n")]);
    let scratch = tempfile::tempdir().unwrap();
    let json_card = card(scratch.path(), &["src"]);
    let (code, reply) = run(repo.path(), Some(&json_card));
    assert_eq!(code, 2, "{reply}");
    assert_eq!(reply["ok"], false, "{reply}");
    assert_eq!(reply["data"]["refused"], true, "{reply}");
    assert_eq!(codes(&reply), vec!["keel.card.body_unread"]);
    assert_eq!(reply["diagnostics"][0]["severity"], "error");
    assert_eq!(reply["diagnostics"][0]["path"], "/card");
    let rendered = Command::cargo_bin("graphhelm")
        .unwrap()
        .args([
            "--pretty",
            "keel",
            "check",
            "--diff",
            "HEAD~1..HEAD",
            "--repo",
        ])
        .arg(repo.path())
        .arg("--card")
        .arg(&json_card)
        .env_remove("GRAPHHELM_EXECUTION_ID")
        .env_remove("GRAPHHELM_TOKEN_FILE")
        .env_remove("GRAPHHELM_RUNTIME_URL")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&rendered.stdout);
    assert!(text.contains("keel.card.body_unread"), "{text}");
}

/// With the saved body next to a JSON card, the identity-line and skills-line rules run on that
/// body, a body that cannot be read is refused, and a markdown card (the body itself) gets no
/// unread warning.
#[test]
fn a_json_card_with_a_body_runs_the_body_rules_on_it() {
    let repo = repository(&[("src/lib.rs", "planned edit\n")]);
    let scratch = tempfile::tempdir().unwrap();
    let json_card = card(scratch.path(), &["src"]);
    let body = scratch.path().join("pr-body.md");
    fs::write(&body, "No identity line here.\nSkills: keel:keel\n").unwrap();
    let (code, reply) = run_with_body(repo.path(), &json_card, &body);
    assert_eq!(code, 2, "{reply}");
    assert_eq!(reply["ok"], false, "{reply}");
    assert_eq!(codes(&reply), vec!["keel.card.identity_line_missing"]);
    assert_eq!(reply["diagnostics"][0]["severity"], "error");
    assert_eq!(reply["diagnostics"][0]["path"], "/card");
    fs::write(
        &body,
        "Session: Author [2ba4e9] \u{b7} Head: 0123abcd\nSkills: keel:keel\n",
    )
    .unwrap();
    let (code, reply) = run_with_body(repo.path(), &json_card, &body);
    assert_eq!(code, 0, "{reply}");
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(codes(&reply).is_empty(), "{reply}");
    // A body file that cannot be read is an input error, not a clean result.
    let (code, reply) = run_with_body(repo.path(), &json_card, &scratch.path().join("absent.md"));
    assert_eq!(code, 3, "{reply}");
    // A markdown card is the body: no unread warning.
    let md = scratch.path().join("card.md");
    fs::write(
        &md,
        "Promise: x\nScope: `src/lib.rs`\nProof: `cargo test`\nSkills: keel:keel\nSession: Author [2ba4e9] \u{b7} Head: 0123abcd\n",
    )
    .unwrap();
    let (code, reply) = run(repo.path(), Some(&md));
    assert_eq!(code, 0, "{reply}");
    assert!(codes(&reply).is_empty(), "{reply}");
}

fn codes(reply: &Value) -> Vec<String> {
    reply["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["code"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn a_diff_inside_its_card_passes_and_reports_its_surface() {
    let repo = repository(&[]);
    let scratch = tempfile::tempdir().unwrap();
    let (code, reply) = run_read_body(repo.path(), &card(scratch.path(), &["src"]));
    assert_eq!(code, 0, "{reply}");
    assert_eq!(reply["ok"], true);
    assert_eq!(reply["command"], "keel");
    assert_eq!(reply["data"]["policyVersion"], "1.6.0");
    assert_eq!(reply["data"]["cardDeclared"], true);
    assert_eq!(reply["data"]["surface"]["changedFiles"], 1);
    assert_eq!(reply["data"]["surface"]["newPublicSymbols"], 1);
    assert_eq!(reply["data"]["surface"]["cardExportedSymbols"], 1);
    assert_eq!(
        reply["data"]["surface"]["undeclaredPublicSymbols"],
        serde_json::json!([])
    );
    assert!(codes(&reply).is_empty(), "{reply}");
    assert_eq!(reply["data"]["recommendation"]["step"], "review");
    assert_eq!(
        reply["data"]["recommendation"]["head"]
            .as_str()
            .unwrap()
            .len(),
        40
    );
    assert_eq!(reply["data"]["recommendation"]["applied"], false);
}

#[test]
fn a_path_outside_the_card_blocks_with_exit_2_and_keeps_the_report() {
    let repo = repository(&[("docs/notes.md", "an unplanned edit\n")]);
    let scratch = tempfile::tempdir().unwrap();
    let (code, reply) = run_read_body(repo.path(), &card(scratch.path(), &["src/lib.rs"]));
    assert_eq!(code, 2, "{reply}");
    assert_eq!(reply["ok"], false);
    assert_eq!(codes(&reply), vec!["keel.scope.path_outside_card"]);
    assert_eq!(reply["diagnostics"][0]["severity"], "error");
    assert_eq!(reply["diagnostics"][0]["path"], "docs/notes.md");
    assert_eq!(reply["data"]["refused"], true);
    assert_eq!(reply["data"]["surface"]["changedFiles"], 2);
    assert_eq!(reply["data"]["recommendation"]["step"], "implement");
    assert_eq!(
        reply["data"]["recommendation"]["head"]
            .as_str()
            .unwrap()
            .len(),
        40
    );
    assert_eq!(
        reply["data"]["recommendation"]["findingIds"],
        serde_json::json!(["keel.scope.path_outside_card"])
    );
    assert_eq!(
        reply["data"]["recommendation"]["paths"],
        serde_json::json!(["docs/notes.md"])
    );
    assert_eq!(reply["data"]["recommendation"]["applied"], false);
}

#[test]
fn a_sneaked_in_test_file_is_counted_and_blocked_when_outside_the_card() {
    let repo = repository(&[("tests/extra.rs", "#[test]\nfn sneaked() {}\n")]);
    let scratch = tempfile::tempdir().unwrap();
    let (code, reply) = run_read_body(repo.path(), &card(scratch.path(), &["src"]));
    assert_eq!(code, 2, "{reply}");
    assert_eq!(codes(&reply), vec!["keel.scope.path_outside_card"]);
    assert_eq!(reply["data"]["surface"]["newTestFiles"], 1);
    assert_eq!(reply["data"]["surface"]["newTests"], 1);
}

#[test]
fn without_a_card_nothing_about_scope_blocks() {
    let repo = repository(&[("docs/notes.md", "an unplanned edit\n")]);
    let (code, reply) = run(repo.path(), None);
    assert_eq!(code, 0, "{reply}");
    assert_eq!(reply["data"]["cardDeclared"], false);
    assert!(
        !codes(&reply).contains(&"keel.scope.path_outside_card".to_owned()),
        "{reply}"
    );
}

#[test]
fn check_guidance_keeps_docs_summary_only() {
    let repo = repository(&[("docs/notes.md", "documentation update\n")]);
    fs::write(repo.path().join("src/lib.rs"), "pub fn old() {}\n").unwrap();
    git(repo.path(), &["add", "src/lib.rs"]);
    git(repo.path(), &["commit", "--amend", "-q", "--no-edit"]);
    let (code, reply) = run(repo.path(), None);
    assert_eq!(code, 0, "{reply}");
    assert_eq!(reply["data"]["cardGuidance"]["kind"], "summary_only");
    assert_eq!(reply["data"]["cardGuidance"]["fulfilled"], false);
}

#[test]
fn check_guidance_names_bounded_code_card_obligations() {
    let repo = repository(&[]);
    let (code, reply) = run(repo.path(), None);
    assert_eq!(code, 0, "{reply}");
    assert_eq!(reply["data"]["cardGuidance"]["kind"], "bounded_code");
    assert_eq!(
        reply["data"]["cardGuidance"]["required"],
        serde_json::json!(["promise", "scope", "proof"])
    );
    assert_eq!(reply["data"]["cardGuidance"]["fulfilled"], false);
}

#[test]
fn check_guidance_keeps_one_line_persistence_change_on_expanded_route() {
    let repo = repository(&[(
        "core/events/src/journal.rs",
        "//! Journal.\npub fn x() {}\n",
    )]);
    let (code, reply) = run(repo.path(), None);
    assert_eq!(code, 0, "warnings never refuse: {reply}");
    assert_eq!(reply["data"]["cardGuidance"]["kind"], "expanded");
    assert_eq!(
        reply["data"]["cardGuidance"]["required"],
        serde_json::json!(["full_card", "defect_naming_proof", "jpd"])
    );
    assert_eq!(reply["data"]["cardGuidance"]["fulfilled"], false);
    assert!(
        codes(&reply)
            .iter()
            .any(|code| code == "keel.invariant.persistence")
    );
}

#[test]
fn a_range_that_is_not_a_range_or_a_card_that_is_not_a_card_is_input_error_exit_3() {
    let repo = repository(&[]);
    let output = Command::cargo_bin("graphhelm")
        .unwrap()
        .args(["--json", "keel", "check", "--diff=--output=x", "--repo"])
        .arg(repo.path())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&output.stdout).contains("GHCLI031_KEEL_CHECK_INPUT"));

    let scratch = tempfile::tempdir().unwrap();
    let bad = scratch.path().join("card.json");
    fs::write(&bad, br#"{"scopePaths":["src"],"unknown":1}"#).unwrap();
    let (code, reply) = run(repo.path(), Some(&bad));
    assert_eq!(code, 3, "{reply}");
    assert_eq!(codes(&reply), vec!["GHS002_SCHEMA"]);
    assert!(reply["data"]["recommendation"].is_null());
}

#[test]
fn an_option_shaped_base_or_head_is_input_error_exit_3() {
    let repo = repository(&[]);
    for range in ["HEAD~1..-x", "-x..HEAD", "HEAD~1...-x"] {
        let output = Command::cargo_bin("graphhelm")
            .unwrap()
            .args([
                "--json",
                "keel",
                "check",
                &format!("--diff={range}"),
                "--repo",
            ])
            .arg(repo.path())
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        assert_eq!(output.status.code(), Some(3), "{range}: {stdout}");
        let reply: Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(
            reply["diagnostics"][0]["path"], "/diff",
            "{range}: {stdout}"
        );
        // A range that itself starts with `-` is refused by the earlier check; the others must be
        // refused by ours, before git can read the revision as an option.
        if !range.starts_with('-') {
            assert!(
                reply["diagnostics"][0]["message"]
                    .as_str()
                    .is_some_and(|m| m.contains("may not start with '-'")),
                "{range}: refused by us, not by git: {stdout}"
            );
        }
    }
}

#[test]
fn a_schema_invalid_card_is_rejected_with_the_failing_field_path() {
    let repo = repository(&[]);
    let scratch = tempfile::tempdir().unwrap();
    let bad = scratch.path().join("card.json");
    fs::write(
        &bad,
        br#"{"promise":"","scopePaths":["src"],"proof":"cargo test"}"#,
    )
    .unwrap();

    let (code, reply) = run(repo.path(), Some(&bad));
    assert_eq!(code, 3, "{reply}");
    assert_eq!(reply["ok"], false);
    assert_eq!(codes(&reply), vec!["GHS002_SCHEMA"]);
    assert_eq!(reply["diagnostics"][0]["path"], "/promise");
    assert_eq!(reply["diagnostics"][0]["source"], "keel-card");
}

/// #3031: the PreTool hook tells an agent to waive test-first with `testFirst: false` and a
/// `testFirstReason`. Defect: the card schema refused both fields, so the card failed GHS002_SCHEMA.
#[test]
fn a_card_with_the_test_first_waiver_passes_the_schema() {
    let repo = repository(&[]);
    let scratch = tempfile::tempdir().unwrap();
    let card = scratch.path().join("card.json");
    fs::write(
        &card,
        br#"{"promise":"p","scopePaths":["src"],"proof":"cargo test","testFirst":false,"testFirstReason":"config only"}"#,
    )
    .unwrap();

    let (_, reply) = run(repo.path(), Some(&card));
    assert!(
        !codes(&reply).contains(&"GHS002_SCHEMA".to_owned()),
        "{reply}"
    );
}

/// #1333: `--prove-new-tests` on a fix whose inline `mod tests` adds one test that detects the bug
/// and one that asserts its own arithmetic. Only the second is a signal, the checkout is untouched,
/// and no proving worktree outlives the command.
#[test]
fn prove_new_tests_earns_the_regression_test_and_flags_the_one_green_on_the_parent() {
    let repo = tempfile::tempdir().unwrap();
    let write = |path: &str, text: &str| {
        let full = repo.path().join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, text).unwrap();
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"subject\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    );
    write(".gitignore", "/target\nCargo.lock\n");
    write(
        "src/lib.rs",
        "pub fn double(x: u32) -> u32 {\nx + x + 1\n}\n",
    );
    git(repo.path(), &["init", "-q"]);
    git(repo.path(), &["add", "."]);
    git(repo.path(), &["commit", "-q", "-m", "base"]);
    write(
        "src/lib.rs",
        "pub fn double(x: u32) -> u32 {\nx + x\n}\n\n#[cfg(test)]\nmod tests {\nuse super::*;\n\n#[test]\nfn double_of_two_is_four() {\nassert_eq!(double(2), 4);\n}\n\n#[test]\nfn arithmetic_still_works() {\nassert_eq!(2 + 2, 4);\n}\n}\n",
    );
    git(repo.path(), &["add", "."]);
    git(repo.path(), &["commit", "-q", "-m", "fix"]);
    let target = tempfile::tempdir().unwrap();
    let output = Command::cargo_bin("graphhelm")
        .unwrap()
        .args([
            "--json",
            "keel",
            "check",
            "--diff",
            "HEAD~1..HEAD",
            "--prove-new-tests",
            "--prove-timeout-secs",
            "300",
            "--repo",
        ])
        .arg(repo.path())
        .arg("--prove-target-dir")
        .arg(target.path())
        .output()
        .unwrap();
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(output.status.code(), Some(0), "{reply}");
    let proofs = reply["data"]["testProof"]["proofs"].as_array().unwrap();
    let verdict_of = |name: &str| {
        proofs
            .iter()
            .find(|proof| proof["name"] == name)
            .map(|proof| {
                (
                    proof["parent"]["outcome"].clone(),
                    proof["head"]["outcome"].clone(),
                    proof["verdict"].clone(),
                )
            })
            .unwrap_or_else(|| panic!("{name} not proven: {reply}"))
    };
    assert_eq!(
        verdict_of("double_of_two_is_four"),
        ("failed".into(), "passed".into(), "earned".into()),
        "{reply}"
    );
    assert_eq!(
        verdict_of("arithmetic_still_works"),
        ("passed".into(), "passed".into(), "green_on_parent".into()),
        "{reply}"
    );
    assert_eq!(codes(&reply), vec!["keel.test.green_on_parent"], "{reply}");

    let status = graphhelm_process::command("git")
        .arg("-C")
        .arg(repo.path())
        .args(["status", "--porcelain"])
        .output()
        .unwrap();
    assert!(status.stdout.is_empty(), "the checkout was written");
    let worktrees = graphhelm_process::command("git")
        .arg("-C")
        .arg(repo.path())
        .args(["worktree", "list", "--porcelain"])
        .output()
        .unwrap();
    let listed = String::from_utf8_lossy(&worktrees.stdout);
    assert_eq!(listed.matches("worktree ").count(), 1, "{listed}");
}

#[test]
fn an_incomplete_inline_graft_does_not_claim_the_subject_is_new() {
    let repo = tempfile::tempdir().unwrap();
    let write = |text: &str| {
        fs::create_dir_all(repo.path().join("src")).unwrap();
        fs::write(repo.path().join("src/lib.rs"), text).unwrap();
    };
    fs::write(
        repo.path().join("Cargo.toml"),
        "[package]\nname = \"keel_graft_fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    git(repo.path(), &["init", "-q"]);
    write("pub fn fixed() -> u32 { 1 }\n");
    git(repo.path(), &["add", "."]);
    git(repo.path(), &["commit", "-q", "-m", "base"]);
    write(
        "pub fn fixed() -> u32 { 1 }\n\n#[cfg(test)]\nmod tests {\nuse super::*;\nfn expected_value() -> u32 { 1 }\n#[test]\nfn fixed_is_one() { assert_eq!(fixed(), expected_value()); }\n}\n",
    );
    git(repo.path(), &["add", "."]);
    git(repo.path(), &["commit", "-q", "-m", "test"]);
    let target = tempfile::tempdir().unwrap();
    let output = Command::cargo_bin("graphhelm")
        .unwrap()
        .args(["--json", "keel", "check", "--repo"])
        .arg(repo.path())
        .args([
            "--diff",
            "HEAD~1..HEAD",
            "--prove-new-tests",
            "--prove-timeout-secs",
            "30",
            "--prove-target-dir",
        ])
        .arg(target.path())
        .output()
        .unwrap();
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(output.status.code(), Some(0), "{reply}");
    let proof = &reply["data"]["testProof"]["proofs"][0];
    assert_eq!(proof["parent"]["outcome"], "did_not_compile");
    assert!(
        proof["parent"]["detail"]
            .as_str()
            .unwrap()
            .contains("expected_value")
    );
    assert_eq!(proof["head"]["outcome"], "passed");
    assert_eq!(proof["verdict"], "unproven");
    assert_eq!(
        reply["data"]["testProof"]["findings"][0]["rule"],
        "keel.test.unproven"
    );
}

/// #144: parameterized TypeScript tests are counted by the surface classifier and must remain
/// visible in the proof report when no TypeScript runner is available.
#[test]
fn prove_new_tests_reports_parameterized_typescript_tests_as_unproven() {
    let repo = repository(&[(
        "studio/example.test.ts",
        "it.each([[1]])('parameterized it', () => {});\ntest.each([[2]])(\"parameterized test\", () => {});\n",
    )]);
    let target = tempfile::tempdir().unwrap();
    let output = Command::cargo_bin("graphhelm")
        .unwrap()
        .args([
            "--json",
            "keel",
            "check",
            "--diff",
            "HEAD~1..HEAD",
            "--prove-new-tests",
            "--repo",
        ])
        .arg(repo.path())
        .arg("--prove-target-dir")
        .arg(target.path())
        .output()
        .unwrap();
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(output.status.code(), Some(0), "{reply}");
    assert_eq!(reply["data"]["surface"]["newTests"], 2, "{reply}");
    let proofs = reply["data"]["testProof"]["proofs"].as_array().unwrap();
    assert_eq!(proofs.len(), 2, "{reply}");
    for name in ["parameterized it", "parameterized test"] {
        let proof = proofs
            .iter()
            .find(|proof| proof["name"] == name)
            .unwrap_or_else(|| panic!("{name} not reported: {reply}"));
        assert_eq!(proof["verdict"], "unproven", "{reply}");
        assert_eq!(proof["parent"]["outcome"], "not_run", "{reply}");
        assert_eq!(proof["head"]["outcome"], "not_run", "{reply}");
    }
}

#[test]
fn commits_that_reached_the_base_after_the_branch_was_cut_are_not_charged_to_it() {
    let repo = repository(&[]);
    git(repo.path(), &["branch", "-q", "feature"]);
    git(repo.path(), &["checkout", "-q", "-b", "main", "HEAD~1"]);
    fs::create_dir_all(repo.path().join("tests")).unwrap();
    fs::write(
        repo.path().join("tests/someone_else.rs"),
        "#[test]\nfn theirs() {}\n",
    )
    .unwrap();
    git(repo.path(), &["add", "."]);
    git(repo.path(), &["commit", "-q", "-m", "someone else merged"]);
    let card = card(repo.path(), &["src/lib.rs"]);
    let body = repo.path().join("pr-body.md");
    fs::write(
        &body,
        "Session: Author [2ba4e9] \u{b7} Head: 0123abcd\nSkills: keel:keel\n",
    )
    .unwrap();
    for range in ["main..feature", "main...feature"] {
        let output = Command::cargo_bin("graphhelm")
            .unwrap()
            .args(["--json", "keel", "check", "--diff", range, "--repo"])
            .arg(repo.path())
            .arg("--card")
            .arg(&card)
            .arg("--body")
            .arg(&body)
            .env_remove("GRAPHHELM_EXECUTION_ID")
            .env_remove("GRAPHHELM_TOKEN_FILE")
            .env_remove("GRAPHHELM_RUNTIME_URL")
            .output()
            .unwrap();
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(output.status.code(), Some(0), "{range}: {reply}");
        assert!(codes(&reply).is_empty(), "{range}: {reply}");
    }
}

/// ml-saas trial: a TypeScript regression test is proven from the runner's JUnit report, red on
/// the parent and green on the head. Only the report decides (#269 review): a runner that cannot
/// start, or one that never reports the test, is `not_run`, even for a one-letter test name.
#[cfg(unix)]
#[test]
fn prove_command_proves_a_typescript_test_from_its_junit_report() {
    let repo = tempfile::tempdir().unwrap();
    git(repo.path(), &["init", "-q"]);
    fs::write(repo.path().join("value.txt"), "broken\n").unwrap();
    git(repo.path(), &["add", "."]);
    git(repo.path(), &["commit", "-q", "-m", "base"]);
    fs::write(repo.path().join("value.txt"), "fixed\n").unwrap();
    fs::create_dir_all(repo.path().join("tests")).unwrap();
    fs::write(
        repo.path().join("tests/value.test.ts"),
        "it('t', () => {});\n",
    )
    .unwrap();
    fs::write(repo.path().join("run.sh"), "exit 0\n").unwrap();
    git(repo.path(), &["add", "."]);
    git(repo.path(), &["commit", "-q", "-m", "fix"]);
    let run = |command: &str| {
        let output = Command::cargo_bin("graphhelm")
            .unwrap()
            .args([
                "--json",
                "keel",
                "check",
                "--diff",
                "HEAD~1..HEAD",
                "--prove-new-tests",
                "--prove-command",
                command,
                "--repo",
            ])
            .arg(repo.path())
            .output()
            .unwrap();
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        (output.status.code().unwrap(), reply)
    };
    let proof = |command: &str| {
        let (_, reply) = run(command);
        let proof = reply["data"]["testProof"]["proofs"][0].clone();
        assert_eq!(proof["name"], "t", "{reply}");
        proof
    };
    // A runner that reports `t` failing on the parent and passing on the head.
    let junit = "if grep -q fixed value.txt; then body=''; else body='<failure/>'; fi; \
                 printf '<testsuite><testcase name=\"%s\">%s</testcase></testsuite>' {name} \"$body\" > {report}";
    let earned = proof(junit);
    assert_eq!(earned["parent"]["outcome"], "failed", "{earned}");
    assert_eq!(earned["head"]["outcome"], "passed", "{earned}");
    assert_eq!(earned["verdict"], "earned", "{earned}");
    let green = proof("printf '<testsuite><testcase name=\"%s\"/></testsuite>' {name} > {report}");
    assert_eq!(green["verdict"], "green_on_parent", "{green}");
    // Cannot start: the error text names `t` ("not found", "test") but writes no report.
    let missing = proof("no-such-runner-keel {file} {name} {report}");
    assert_eq!(missing["parent"]["outcome"], "not_run", "{missing}");
    assert_eq!(missing["verdict"], "unproven", "{missing}");
    // Script only on the head: the parent run writes no report; the head reports a pass.
    let absent = proof(
        "sh run.sh && printf '<testsuite><testcase name=\"%s\"/></testsuite>' {name} > {report}",
    );
    assert_eq!(absent["parent"]["outcome"], "not_run", "{absent}");
    assert_eq!(absent["head"]["outcome"], "passed", "{absent}");
    assert_eq!(absent["verdict"], "unproven", "{absent}");
    // A report that fails some other test, whose name contains `t`, does not fail `t`.
    let other = proof(
        "printf '<testsuite><testcase name=\"other test\"><failure/></testcase></testsuite>' > {report}",
    );
    assert_eq!(other["parent"]["outcome"], "not_run", "{other}");
    assert_eq!(other["verdict"], "unproven", "{other}");
    // A command with no report placeholder is refused before anything runs.
    let (code, reply) = run("true {file} {name}");
    assert_eq!(code, 3, "{reply}");
}

/// ml-saas trial: the card lives as prose in the PR body. A `.md` card is read from its
/// `Promise:` / `Scope:` / `Proof:` / `Exported:` lines, so the scope rule runs on it.
#[test]
fn a_card_written_in_a_pr_body_runs_the_scope_rule() {
    let repo = repository(&[("docs/notes.md", "an unplanned edit\n")]);
    let scratch = tempfile::tempdir().unwrap();
    let body = scratch.path().join("pr-body.md");
    fs::write(
        &body,
        "Before: x.\n\nKeel card:\n- **Promise:** added() exists\n- **Scope:** `src/lib.rs`\n- **Proof:** `cargo test`\n- Exported: `added`\n\nSession: Author [2ba4e9] \u{b7} Head: 0123abcd\nSkills: keel:keel\nCloses #1\n",
    )
    .unwrap();
    let (code, reply) = run(repo.path(), Some(&body));
    assert_eq!(code, 2, "{reply}");
    assert_eq!(codes(&reply), vec!["keel.scope.path_outside_card"]);
    assert_eq!(reply["diagnostics"][0]["path"], "docs/notes.md");
    assert_eq!(reply["data"]["surface"]["cardScopePaths"], 1, "{reply}");
    // Without a Scope line the card is refused with the missing field named, not run unscoped.
    fs::write(&body, "- Promise: added() exists\n- Proof: `cargo test`\n").unwrap();
    let (code, reply) = run(repo.path(), Some(&body));
    assert_ne!(code, 0, "{reply}");
    assert!(reply.to_string().contains("scopePaths"), "{reply}");
}

/// The identity line is a warning on a markdown body only: absent or a template warns at
/// `/card`, a filled line is silent, and a JSON card is never asked for one.
#[test]
fn a_pr_body_without_a_filled_identity_line_warns_and_a_plain_card_does_not() {
    let repo = repository(&[("src/lib.rs", "planned edit\n")]);
    let scratch = tempfile::tempdir().unwrap();
    let body = scratch.path().join("pr-body.md");
    let card_text = "Promise: x\nScope: `src/lib.rs`\nProof: `cargo test`\nSkills: keel:keel\n";
    fs::write(&body, card_text).unwrap();
    let (code, reply) = run(repo.path(), Some(&body));
    assert_eq!(code, 0, "{reply}");
    assert_eq!(codes(&reply), vec!["keel.card.identity_line_missing"]);
    assert_eq!(reply["diagnostics"][0]["path"], "/card");
    assert_eq!(reply["diagnostics"][0]["severity"], "warning");
    fs::write(
        &body,
        format!("{card_text}Session: <name> [ref] \u{b7} Head: <sha8>\n"),
    )
    .unwrap();
    assert_eq!(reply["data"]["recommendation"]["step"], "review");
    assert_eq!(
        reply["data"]["recommendation"]["paths"],
        serde_json::json!([])
    );
    let (_, reply) = run(repo.path(), Some(&body));
    assert_eq!(codes(&reply), vec!["keel.card.identity_line_missing"]);
    assert_eq!(reply["diagnostics"][0]["path"], "/card");
    fs::write(
        &body,
        format!("{card_text}Session: Author [2ba4e9] \u{b7} Head: 0123abcd\n"),
    )
    .unwrap();
    let (code, reply) = run(repo.path(), Some(&body));
    assert_eq!(code, 0, "{reply}");
    assert!(codes(&reply).is_empty(), "{reply}");
    // A JSON card is never itself asked for an identity line: the body is what is read.
    let (code, reply) = run_read_body(repo.path(), &card(scratch.path(), &["src"]));
    assert_eq!(code, 0, "{reply}");
    assert!(codes(&reply).is_empty(), "{reply}");
}

/// The skills line is a warning on a markdown body only, and a byte-order mark in front of the
/// first line hides neither the skills line nor the identity line.
#[test]
fn a_pr_body_without_a_skills_line_warns_and_a_bom_does_not_hide_the_lines() {
    let repo = repository(&[("src/lib.rs", "planned edit\n")]);
    let scratch = tempfile::tempdir().unwrap();
    let body = scratch.path().join("pr-body.md");
    let identity = "Session: Author [2ba4e9] \u{b7} Head: 0123abcd\n";
    let card_text = "Promise: x\nScope: `src/lib.rs`\nProof: `cargo test`\n";
    fs::write(&body, format!("{card_text}{identity}")).unwrap();
    let (code, reply) = run(repo.path(), Some(&body));
    assert_eq!(code, 0, "{reply}");
    assert_eq!(codes(&reply), vec!["keel.card.skills_line_missing"]);
    assert_eq!(reply["diagnostics"][0]["path"], "/card");
    assert_eq!(reply["diagnostics"][0]["severity"], "warning");
    for skills in ["Skills: keel:keel\n", "## Skills usadas\n\n- keel:keel\n"] {
        fs::write(&body, format!("{card_text}{identity}{skills}")).unwrap();
        let (code, reply) = run(repo.path(), Some(&body));
        assert_eq!(code, 0, "{reply}");
        assert!(codes(&reply).is_empty(), "{skills}: {reply}");
    }
    fs::write(
        &body,
        format!(
            "\u{feff}Session: Author [2ba4e9] \u{b7} Head: 0123abcd\nSkills: keel:keel\n{card_text}"
        ),
    )
    .unwrap();
    let (code, reply) = run(repo.path(), Some(&body));
    assert_eq!(code, 0, "{reply}");
    assert!(codes(&reply).is_empty(), "{reply}");
}

/// Serves `skill.loaded` records for one execution the way the Runtime's events and evidence
/// routes reply, on a loopback port, and returns the base URL. One thread, closed connections.
fn runtime_with_loaded_skills(names: &[&str]) -> String {
    runtime_with_events(names, 0)
}

/// Like `runtime_with_loaded_skills`, with `other_events` records of another kind after them.
/// The skills are loaded by lane `2ba4e9`, the identity ref of the bodies in these tests.
fn runtime_with_events(names: &[&str], other_events: usize) -> String {
    let mut stream: Vec<StubEvent> = names
        .iter()
        .map(|name| StubEvent::skill("2ba4e9", "s1", name))
        .collect();
    stream.extend((0..other_events).map(|_| StubEvent::other("someone-else", "task.heartbeat")));
    runtime_with_stream(&stream, "")
}

/// One event of the stub Runtime's stream: who wrote it, its kind and, for `skill.loaded`, the
/// skill and the session in its evidence.
struct StubEvent {
    actor: String,
    kind: String,
    skill: Option<(String, String)>,
    /// Recorded long before any test repository's commits.
    old: bool,
    /// For `task.claimed` and `task.pr_opened`: the JSON the task recorder writes as description;
    /// `{head}` stands for the head of the repository under check.
    doc: Option<String>,
}

impl StubEvent {
    fn skill(actor: &str, session: &str, name: &str) -> Self {
        Self {
            actor: actor.into(),
            kind: "skill.loaded".into(),
            skill: Some((session.into(), name.into())),
            old: false,
            doc: None,
        }
    }

    /// The same event, recorded years before the branch's base commit.
    fn old(mut self) -> Self {
        self.old = true;
        self
    }

    fn claimed(actor: &str, issue: u64) -> Self {
        Self {
            actor: actor.into(),
            kind: "task.claimed".into(),
            skill: None,
            old: false,
            doc: Some(format!(
                "{{\"issue\":{issue},\"branch\":\"issue-{issue}-x\"}}"
            )),
        }
    }

    fn pr_opened(actor: &str, head_sha: &str) -> Self {
        Self {
            actor: actor.into(),
            kind: "task.pr_opened".into(),
            skill: None,
            old: false,
            doc: Some(format!("{{\"pr\":1,\"headSha\":\"{head_sha}\"}}")),
        }
    }

    fn other(actor: &str, kind: &str) -> Self {
        Self {
            actor: actor.into(),
            kind: kind.into(),
            skill: None,
            old: false,
            doc: None,
        }
    }
}

/// Serves `stream` the way the Runtime's events route replies (sequences from 1, actor on each
/// event) and the evidence of its `skill.loaded` records, on a loopback port.
fn runtime_with_stream(stream: &[StubEvent], head_sha: &str) -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let events: Vec<Value> = stream
        .iter()
        .enumerate()
        .map(|(index, event)| {
            let mut value = serde_json::json!({
                "sequence": index + 1,
                "actor": {"type": "agent", "id": event.actor},
                "occurredAt": if event.old { "2020-01-01T00:00:00Z" } else { "2100-01-01T00:00:00Z" },
                "kind": {"type": "signal_recorded", "data": {"kind": event.kind}},
                "evidenceRefs": [{"evidenceId": format!("signal-{index}")}],
            });
            // An empty actor stands for an event the Runtime sent without one.
            if event.actor.is_empty() {
                value.as_object_mut().unwrap().remove("actor");
            }
            value
        })
        .collect();
    // Answered in reverse order: a reader must pair results to events by evidence id.
    let results: Vec<Value> = stream
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, event)| {
            event.skill.is_some()
                || matches!(event.kind.as_str(), "task.claimed" | "task.pr_opened")
        })
        .map(|(index, event)| {
            let content = match &event.skill {
                Some((session, name)) => serde_json::json!({
                    "description": format!("Skill loaded: {name}"),
                    "evidence": [format!("skill: {name}"), format!("session: {session}")],
                }),
                None => serde_json::json!({
                    "description": event.doc.clone().unwrap_or_else(|| "{}".into()).replace("{head}", head_sha),
                }),
            };
            serde_json::json!({"status": "available", "evidenceId": format!("signal-{index}"), "content": content.to_string()})
        })
        .collect();
    let events_reply =
        serde_json::json!({"ok": true, "data": {"events": events, "head": stream.len()}});
    let evidence_reply = serde_json::json!({"ok": true, "data": {"results": results}});
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut request = [0_u8; 4096];
            let read = stream.read(&mut request).unwrap_or(0);
            let head = String::from_utf8_lossy(&request[..read]);
            let body = if head.contains("/evidence") {
                &evidence_reply
            } else {
                &events_reply
            };
            let body = body.to_string();
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    url
}

/// Contract: each skill the card's skills line names that the execution has no `skill.loaded`
/// record for warns at `/card/skills/<name>`; with no Runtime binding the check says
/// OBSERVER_MISSING in the envelope and passes. Regression: a copied skills line goes unseen, or
/// the check fails or warns about every skill when no Runtime can be read.
/// Cost: one loopback stub thread and short CLI processes; no real Runtime.
#[test]
fn a_skill_named_on_the_card_but_not_loaded_warns_and_no_binding_passes_unobserved() {
    let repo = repository(&[("src/lib.rs", "planned edit\n")]);
    let scratch = tempfile::tempdir().unwrap();
    let body = scratch.path().join("pr-body.md");
    fs::write(
        &body,
        "Promise: x\nScope: `src/lib.rs`\nProof: `cargo test`\nSession: Author [2ba4e9] \u{b7} Head: 0123abcd\nSkills: keel:keel, keel:keel-exec\n",
    )
    .unwrap();
    let token = scratch.path().join("agent.token");
    fs::write(&token, "a".repeat(64)).unwrap();
    let url = runtime_with_loaded_skills(&["keel:keel"]);
    let run_bound = |url: &str| {
        let output = Command::cargo_bin("graphhelm")
            .unwrap()
            .args([
                "--json",
                "keel",
                "check",
                "--diff",
                "HEAD~1..HEAD",
                "--repo",
            ])
            .arg(repo.path())
            .arg("--card")
            .arg(&body)
            .args(["--runtime-url", url, "--runtime-execution", "ex1"])
            .arg("--runtime-token-file")
            .arg(&token)
            .output()
            .unwrap();
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        (output.status.code().unwrap(), reply)
    };
    let (code, reply) = run_bound(&url);
    assert_eq!(code, 0, "{reply}");
    assert_eq!(codes(&reply), vec!["keel.card.skill_not_loaded"], "{reply}");
    assert_eq!(
        reply["diagnostics"][0]["path"],
        "/card/skills/keel:keel-exec"
    );
    assert!(reply["data"]["skillsObserver"].is_null(), "{reply}");
    // A port nothing listens on: unobserved, never a failure, and no URL in the reply.
    let closed = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}", listener.local_addr().unwrap())
    };
    let (code, reply) = run_bound(&closed);
    assert_eq!(code, 0, "{reply}");
    assert!(codes(&reply).is_empty(), "{reply}");
    assert_eq!(reply["data"]["skillsObserver"]["state"], "unobserved");
    assert!(!reply.to_string().contains(&closed), "{reply}");
    // An execution the Runtime does not know answers `events: [], head: 0`: unobserved, not a
    // warning per declared skill.
    let unknown = runtime_with_loaded_skills(&[]);
    let (code, reply) = run_bound(&unknown);
    assert_eq!(code, 0, "{reply}");
    assert!(codes(&reply).is_empty(), "{reply}");
    assert_eq!(reply["data"]["skillsObserver"]["state"], "unobserved");
    // Events but not one `skill.loaded`: the host has no recorder, so unobserved with the reason
    // naming it, and no warning per declared skill.
    let no_recorder = runtime_with_events(&[], 3);
    let (code, reply) = run_bound(&no_recorder);
    assert_eq!(code, 0, "{reply}");
    assert!(codes(&reply).is_empty(), "{reply}");
    assert_eq!(reply["data"]["skillsObserver"]["state"], "unobserved");
    assert!(
        reply["data"]["skillsObserver"]["reason"]
            .as_str()
            .unwrap()
            .contains("skill_record_hook"),
        "{reply}"
    );
    // No binding at all (`run` clears the binding variables): the same one-line answer.
    let (code, reply) = run(repo.path(), Some(&body));
    assert_eq!(code, 0, "{reply}");
    assert!(codes(&reply).is_empty(), "{reply}");
    assert!(
        reply["data"]["skillsObserver"]["reason"]
            .as_str()
            .unwrap()
            .starts_with("OBSERVER_MISSING"),
        "{reply}"
    );
}

/// Contract: a skills block with a "not used" line under the names warns for none of the six
/// loaded names, and a listed name with no record still warns. Regression: the words of the "not
/// used" line were reported as skills never loaded.
/// Cost: one loopback stub thread and short CLI processes; no real Runtime.
#[test]
fn a_not_used_line_under_the_skills_names_declares_nothing_and_an_unloaded_name_still_warns() {
    let repo = repository(&[("src/lib.rs", "planned edit\n")]);
    let scratch = tempfile::tempdir().unwrap();
    let token = scratch.path().join("agent.token");
    fs::write(&token, "a".repeat(64)).unwrap();
    let run_card = |skills: &str, loaded: &[&str]| {
        let body = scratch.path().join("pr-body.md");
        fs::write(
            &body,
            format!(
                "Promise: x\nScope: `src/lib.rs`\nProof: `cargo test`\nSession: Author [2ba4e9] \u{b7} Head: 0123abcd\n{skills}"
            ),
        )
        .unwrap();
        let url = runtime_with_loaded_skills(loaded);
        let output = Command::cargo_bin("graphhelm")
            .unwrap()
            .args([
                "--json",
                "keel",
                "check",
                "--diff",
                "HEAD~1..HEAD",
                "--repo",
            ])
            .arg(repo.path())
            .arg("--card")
            .arg(&body)
            .args(["--runtime-url", &url, "--runtime-execution", "ex1"])
            .arg("--runtime-token-file")
            .arg(&token)
            .output()
            .unwrap();
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let six = [
        "keel",
        "graphhelm-implement",
        "keel-exec",
        "test-audit",
        "modern-web-guidance",
        "graphhelm-work",
    ];
    let reply = run_card(
        "## Skills usadas\n`keel`, `graphhelm-implement`, `keel-exec`, `test-audit`, `modern-web-guidance`, `graphhelm-work`\nNão usadas nesta tarefa: `journey-prove` (OBSERVER_MISSING: jornada), `task-plan` (plano na issue).\n",
        &six,
    );
    assert!(codes(&reply).is_empty(), "{reply}");
    let reply = run_card("Skills: keel, made-up-skill\n", &["keel"]);
    assert_eq!(codes(&reply), vec!["keel.card.skill_not_loaded"], "{reply}");
    assert_eq!(
        reply["diagnostics"][0]["path"],
        "/card/skills/made-up-skill"
    );
}

/// Contract (#3037): a declared skill passes only when the lane the identity line's ref names
/// loaded it during this task. Regression: a skill any lane loaded on any day passed every body.
/// Cost: one loopback stub thread per case and short CLI processes; no real Runtime.
#[test]
fn a_declared_skill_must_be_loaded_by_the_named_lane_during_this_task() {
    let repo = repository(&[("src/lib.rs", "planned edit\n")]);
    let scratch = tempfile::tempdir().unwrap();
    let token = scratch.path().join("agent.token");
    fs::write(&token, "a".repeat(64)).unwrap();
    let head_sha = {
        let head = graphhelm_process::command("git")
            .arg("-C")
            .arg(repo.path())
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap();
        String::from_utf8(head.stdout).unwrap().trim().to_owned()
    };
    let run_skills = |reference: &str, skills: &str, stream: &[StubEvent]| {
        let body = scratch.path().join("pr-body.md");
        fs::write(
            &body,
            format!(
                "Promise: x\nScope: `src/lib.rs`\nProof: `cargo test`\nCloses #7\nSession: Author [{reference}] \u{b7} Head: 0123abcd\nSkills: {skills}\n"
            ),
        )
        .unwrap();
        let url = runtime_with_stream(stream, &head_sha);
        let output = Command::cargo_bin("graphhelm")
            .unwrap()
            .args([
                "--json",
                "keel",
                "check",
                "--diff",
                "HEAD~1..HEAD",
                "--repo",
            ])
            .arg(repo.path())
            .arg("--card")
            .arg(&body)
            .args(["--runtime-url", &url, "--runtime-execution", "ex1"])
            .arg("--runtime-token-file")
            .arg(&token)
            .output()
            .unwrap();
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let run_stream = |reference: &str, stream: &[StubEvent]| run_skills(reference, "keel", stream);
    // Contract (#3039), shape B measured on a real execution: the lane loaded its skills, claimed,
    // opened the pull request, and later claimed another task in a new session. The branch's base
    // commit is newer than the first claim and the loads, so nothing may be bounded by commit
    // time. Regression: the base time dropped the loads and the claim that belong to the task.
    let reply = run_skills(
        "author",
        "keel, keel-exec",
        &[
            StubEvent::skill("author", "s1", "keel:keel").old(),
            StubEvent::skill("author", "s1", "keel:keel-exec").old(),
            StubEvent::claimed("author", 7).old(),
            StubEvent::pr_opened("author", "{head}").old(),
            StubEvent::skill("author", "s2", "keel:keel"),
            StubEvent::claimed("author", 8),
        ],
    );
    assert!(codes(&reply).is_empty(), "{reply}");
    // Shape C: one skill loaded long before the others, one session, the base commit between them.
    let reply = run_skills(
        "author",
        "keel, keel-exec, graphhelm-work",
        &[
            StubEvent::skill("author", "s1", "keel:keel").old(),
            StubEvent::skill("author", "s1", "keel:keel-exec"),
            StubEvent::skill("author", "s1", "graphhelm:graphhelm-work"),
            StubEvent::claimed("author", 7),
        ],
    );
    assert!(codes(&reply).is_empty(), "{reply}");
    // A lane with no record for the task still gets one finding per skill: it claimed and loaded
    // for another issue only.
    let reply = run_skills(
        "author",
        "keel, keel-exec",
        &[
            StubEvent::skill("author", "s1", "keel:keel"),
            StubEvent::skill("author", "s1", "keel:keel-exec"),
            StubEvent::claimed("author", 9),
        ],
    );
    assert_eq!(codes(&reply).len(), 2, "{reply}");
    // Shape A: an old claim for another issue, loads made later in one session, other pull
    // requests opened between and after them, then the pull request of this head, whose body
    // closes an issue the lane never claimed. The head match must not adopt the old claim.
    let reply = run_skills(
        "author",
        "keel, keel-exec",
        &[
            StubEvent::claimed("author", 9),
            StubEvent::skill("author", "s3", "keel:keel"),
            StubEvent::pr_opened("author", "11111111"),
            StubEvent::skill("author", "s3", "keel:keel-exec"),
            StubEvent::pr_opened("author", "22222222"),
            StubEvent::pr_opened("author", "{head}"),
        ],
    );
    assert_eq!(codes(&reply).len(), 2, "{reply}");
    // Loaded only by another lane of the same execution.
    let reply = run_stream(
        "author",
        &[
            StubEvent::skill("reviewer", "s9", "keel:keel"),
            StubEvent::other("author", "pr_opened"),
        ],
    );
    assert_eq!(codes(&reply), vec!["keel.card.skill_not_loaded"], "{reply}");
    // Loaded by the same lane just before its claim: the task's own load.
    let reply = run_stream(
        "author",
        &[
            StubEvent::skill("author", "s1", "keel:keel"),
            StubEvent::claimed("author", 7),
        ],
    );
    assert!(codes(&reply).is_empty(), "{reply}");
    // Loaded by the same lane after its claim.
    let reply = run_stream(
        "author",
        &[
            StubEvent::claimed("author", 7),
            StubEvent::skill("author", "s2", "keel:keel"),
        ],
    );
    assert!(codes(&reply).is_empty(), "{reply}");
    // Only records of an older task: its claim names another issue and its pull request another head.
    let reply = run_stream(
        "author",
        &[
            StubEvent::skill("author", "s1", "keel:keel"),
            StubEvent::claimed("author", 5),
            StubEvent::pr_opened("author", "00000000"),
        ],
    );
    assert_eq!(codes(&reply), vec!["keel.card.skill_not_loaded"], "{reply}");
    // No claim at all: the lane's newest session is the task.
    let reply = run_stream(
        "author",
        &[
            StubEvent::skill("author", "s1", "keel:keel-exec"),
            StubEvent::skill("author", "s2", "keel:keel"),
        ],
    );
    assert!(codes(&reply).is_empty(), "{reply}");
    // The ref also matches the session id the record carries.
    let reply = run_stream("s2", &[StubEvent::skill("author", "s2", "keel:keel")]);
    assert!(codes(&reply).is_empty(), "{reply}");
    // An event without a writer makes the history incomplete: unobserved, never a verdict.
    let reply = run_stream(
        "author",
        &[
            StubEvent::skill("author", "s1", "keel:keel"),
            StubEvent::other("", "pr_opened"),
        ],
    );
    assert!(codes(&reply).is_empty(), "{reply}");
    assert_eq!(
        reply["data"]["skillsObserver"]["state"], "unobserved",
        "{reply}"
    );
    // A ref no event carries is reported, and no skill is called unloaded.
    let reply = run_stream("ghost", &[StubEvent::skill("author", "s1", "keel:keel")]);
    assert_eq!(
        codes(&reply),
        vec!["keel.card.identity_ref_unknown"],
        "{reply}"
    );
    assert_eq!(reply["diagnostics"][0]["path"], "/card/identity", "{reply}");
}

#[test]
fn a_card_written_with_multiline_scope_lists_all_paths() {
    let repo = repository(&[
        ("src/lib.rs", "planned edit\n"),
        ("docs/notes.md", "planned edit\n"),
    ]);
    let scratch = tempfile::tempdir().unwrap();
    let body = scratch.path().join("pr-body.md");
    fs::write(
        &body,
        "Promise: added() exists\nScope:\n- `src/lib.rs`\n- `docs/notes.md`\nProof: `cargo test`\n",
    )
    .unwrap();
    let (code, reply) = run(repo.path(), Some(&body));
    assert_eq!(code, 0, "{reply}");
    assert_eq!(reply["data"]["surface"]["cardScopePaths"], 2, "{reply}");
}

#[test]
fn a_scope_line_with_a_note_after_its_list_declares_only_the_list() {
    let repo = repository(&[
        ("src/lib.rs", "planned edit\n"),
        ("other.rs", "untouched\n"),
    ]);
    let scratch = tempfile::tempdir().unwrap();
    let body = scratch.path().join("pr-body.md");
    fs::write(
        &body,
        "Promise: added() exists\nScope: src/lib.rs (without `other.rs`).\nProof: `cargo test`\n",
    )
    .unwrap();
    let (code, reply) = run(repo.path(), Some(&body));
    // The note names `other.rs` as untouched; the changed `other.rs` is the one path outside the card.
    assert_eq!(code, 2, "{reply}");
    assert_eq!(reply["data"]["surface"]["cardScopePaths"], 1, "{reply}");
    let outside: Vec<&str> = reply["data"]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["rule"] == "keel.scope.path_outside_card")
        .filter_map(|f| f["path"].as_str())
        .collect();
    assert_eq!(outside, vec!["other.rs"], "{reply}");
    fs::write(
        &body,
        "Promise: added() exists\nScope: src/lib.rs. Nothing else is touched\nProof: `cargo test`\n",
    )
    .unwrap();
    let (code, reply) = run(repo.path(), Some(&body));
    assert_eq!(code, 3, "{reply}");
    assert_eq!(codes(&reply), vec!["keel.card.list_unreadable"], "{reply}");
}

#[test]
fn a_card_naming_journeys_validates_and_a_bad_journey_id_is_refused_at_its_path() {
    let repo = repository(&[]);
    let path = repo.path().join("card.json");
    let mut card = serde_json::json!({
        "promise": "added() exists", "scopePaths": ["src"], "proof": "cargo test",
        "exportedSymbols": ["added"], "journeys": ["checkout"],
    });
    fs::write(&path, serde_json::to_vec(&card).unwrap()).unwrap();
    let (code, reply) = run_read_body(repo.path(), &path);
    assert_eq!(code, 0, "{reply}");
    card["journeys"] = serde_json::json!(["../etc"]);
    fs::write(&path, serde_json::to_vec(&card).unwrap()).unwrap();
    let (code, reply) = run(repo.path(), Some(&path));
    assert_eq!(code, 3, "{reply}");
    assert_eq!(reply["diagnostics"][0]["path"], "/journeys/0", "{reply}");
    card["journeys"] = serde_json::json!(["a..b"]);
    fs::write(&path, serde_json::to_vec(&card).unwrap()).unwrap();
    let (code, reply) = run(repo.path(), Some(&path));
    assert_eq!(code, 3, "{reply}");
    assert_eq!(reply["diagnostics"][0]["path"], "/journeys/0", "{reply}");
}

#[test]
fn a_card_written_in_a_pr_body_reads_its_journeys_line() {
    let repo = repository(&[]);
    let body = repo.path().join("body.md");
    fs::write(
        &body,
        "Promise: added() exists\nScope: `src`\nProof: `cargo test`\nExported: `added`\nJourneys: `checkout`\n",
    )
    .unwrap();
    let (code, reply) = run(repo.path(), Some(&body));
    assert_eq!(code, 0, "{reply}");
    assert!(
        codes(&reply).iter().any(
            |c| c == "keel.journey.no_fresh_capture" || c == "keel.journey.contract_unreadable"
        ),
        "{reply}"
    );
}

/// #382 phase A: a change under an invariant class of `keel.yaml` 1.4.0 is reported by class, so a
/// reviewer sees that a journey cannot be its proof. Credible regression: the class lists or the
/// prefix comparison stop matching and persistence changes ship with journey-only proof. Cost: one
/// temp git repository and one CLI run.
#[test]
fn a_diff_under_an_invariant_path_reports_its_class() {
    let repo = repository(&[(
        "core/events/src/journal.rs",
        "//! Journal.\npub fn x() {}\n",
    )]);
    let scratch = tempfile::tempdir().unwrap();
    let (code, reply) = run_read_body(
        repo.path(),
        &card(scratch.path(), &["src", "core/events/src/journal.rs"]),
    );
    assert_eq!(code, 0, "warnings never refuse: {reply}");
    let found: Vec<&Value> = reply["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["code"] == "keel.invariant.persistence")
        .collect();
    assert_eq!(found.len(), 1, "{reply}");
    assert_eq!(found[0]["path"], "core/events/src/journal.rs");
    assert_eq!(found[0]["severity"], "warning");
    let (_, plain) = run(repo.path(), None);
    assert!(
        !codes(&plain).iter().any(|c| c == "keel.invariant.security"),
        "an untouched class is silent: {plain}"
    );
}

fn plan(repo: &Path, args: &[&str]) -> (i32, Value, Vec<u8>) {
    let output = Command::cargo_bin("graphhelm")
        .unwrap()
        .args(["--json", "keel", "plan", "--repo", repo.to_str().unwrap()])
        .args(args)
        .output()
        .unwrap();
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap_or(Value::Null);
    (output.status.code().unwrap(), reply, output.stdout)
}

/// #382 phase B: the planner is deterministic and takes the highest class of the task's paths.
/// Credible regressions: an order- or clock-dependent record (two runs disagree), a code path
/// downgrading an invariant task, or a promise that names a permission while touching only docs
/// being planned as docs. Cost: one temp git repository, four CLI runs, no network.
#[test]
fn keel_plan_is_deterministic_and_takes_the_highest_class() {
    let repo = repository(&[(
        "core/events/src/journal.rs",
        "//! Journal.\npub fn x() {}\n",
    )]);
    let args = [
        "--task",
        "issue-382",
        "--paths",
        "src/lib.rs",
        "core/events/src/journal.rs",
    ];
    let (code, first, first_bytes) = plan(repo.path(), &args);
    assert_eq!(code, 0, "{first}");
    let (_, _, second_bytes) = plan(repo.path(), &args);
    assert_eq!(first_bytes, second_bytes, "two runs must be byte-identical");
    let record = &first["data"]["plan"];
    assert_eq!(record["schema"], "graphhelm-task-plan-v1");
    assert_eq!(
        record["classes"],
        serde_json::json!(["code", "invariant"]),
        "{record}"
    );
    assert_eq!(
        record["invariantClasses"],
        serde_json::json!(["persistence"])
    );
    assert_eq!(record["proof"], "tests");
    assert_eq!(
        record["reviews"], 1,
        "one review for every class (owner decision)"
    );
    assert_eq!(
        record["delegation"],
        serde_json::json!({"kind": "implementer", "tier": "large", "effort": "high"})
    );
    assert_eq!(record["decidedBy"], "rules");
    assert_eq!(record["revision"].as_str().unwrap().len(), 40, "{record}");

    let (code, docs) = {
        let (code, reply, _) = plan(
            repo.path(),
            &[
                "--task",
                "issue-1",
                "--paths",
                "docs/a.md",
                "--promise",
                "fix the permission check",
            ],
        );
        (code, reply)
    };
    assert_eq!(code, 0, "{docs}");
    assert_eq!(docs["data"]["plan"]["classes"], serde_json::json!(["docs"]));
    assert_eq!(
        docs["data"]["plan"]["decidedBy"], "fallback_strict",
        "{docs}"
    );
    assert_eq!(docs["data"]["plan"]["delegation"]["tier"], "large");
    let (code, bad, _) = plan(repo.path(), &["--task", "issue-1", "--paths", "../etc"]);
    assert_eq!(code, 3, "{bad}");
}

/// #382 B2: on an ambiguous task (a promise naming a permission, docs-only paths) the planner asks
/// Jev `task_class`; an answer at or above the threshold decides, below it the plan stays strict,
/// and a missing answer is recorded, never invented. Credible regressions: Jev consulted when the
/// rules were clear, a low-confidence answer lowering the route, or a judge failure dropped
/// silently. Cost: one temp repository, a recorded judge file, four CLI runs, no network.
#[test]
fn keel_plan_asks_jev_only_when_ambiguous_and_takes_a_confident_answer() {
    let repo = repository(&[]);
    let fixture = repo.path().join("jev.json");
    let ambiguous = [
        "--task",
        "issue-2",
        "--paths",
        "docs/a.md",
        "--promise",
        "fix the permission check",
        "--judge-fixture",
        fixture.to_str().unwrap(),
    ];
    fs::write(&fixture, b"{\"answers\": {}}").unwrap();
    let (code, missing, _) = plan(repo.path(), &ambiguous);
    assert_eq!(code, 0, "{missing}");
    let record = &missing["data"]["plan"];
    assert_eq!(record["decidedBy"], "fallback_strict", "{record}");
    assert!(
        record["jev"]["error"].is_string(),
        "a missing answer is recorded: {record}"
    );
    let digest = record["jev"]["requestSha256"].as_str().unwrap().to_owned();

    let reply = |choice: &str, confidence: f64| {
        serde_json::json!({"answers": {digest.clone(): {
            "model": "jev-latest",
            "answers": {"task_class": {"type": "choice", "choice": choice,
                "probabilities": {choice: confidence}, "confidence": confidence}},
            "usage": {"input_tokens": 1, "output_tokens": 1}
        }}})
    };
    fs::write(&fixture, serde_json::to_vec(&reply("docs", 0.95)).unwrap()).unwrap();
    let (_, confident, _) = plan(repo.path(), &ambiguous);
    let record = &confident["data"]["plan"];
    assert_eq!(record["decidedBy"], "jev", "{record}");
    assert_eq!(record["jev"]["questions"]["task_class"]["answer"], "docs");
    assert_eq!(record["delegation"]["tier"], "small", "{record}");
    assert_eq!(record["proof"], "none");

    fs::write(&fixture, serde_json::to_vec(&reply("docs", 0.5)).unwrap()).unwrap();
    let (_, unsure, _) = plan(repo.path(), &ambiguous);
    assert_eq!(
        unsure["data"]["plan"]["decidedBy"], "fallback_strict",
        "{unsure}"
    );
    assert_eq!(unsure["data"]["plan"]["delegation"]["tier"], "large");

    let (_, clear, _) = plan(
        repo.path(),
        &[
            "--task",
            "issue-3",
            "--paths",
            "src/lib.rs",
            "--judge-fixture",
            fixture.to_str().unwrap(),
        ],
    );
    assert_eq!(clear["data"]["plan"]["decidedBy"], "rules", "{clear}");
    assert!(
        clear["data"]["plan"]["jev"].is_null(),
        "Jev is not asked when the rules are clear"
    );
}

/// Review of #405 (gh-claude-5's BLOCK): a path that is no invariant, no screen and no source file
/// is not plainly docs. A policy (`keel.yaml`) or a schema was planned as docs with proof `none`
/// and no keel; spec §6 calls that ambiguous and takes the stricter answer. Also: a promise word
/// must start with an invariant stem, so `trace` never reads as `race`. Cost: one temp repository,
/// three CLI runs.
#[test]
fn keel_plan_treats_unclassified_non_prose_paths_as_ambiguous() {
    let repo = repository(&[]);
    for path in [
        "extensions/builtin/graphhelm-development-contracts/policies/keel.yaml",
        "extensions/builtin/graphhelm-development-contracts/schemas/task-plan.schema.json",
    ] {
        let (code, reply, _) = plan(repo.path(), &["--task", "issue-405", "--paths", path]);
        assert_eq!(code, 0, "{reply}");
        let record = &reply["data"]["plan"];
        assert_eq!(record["decidedBy"], "fallback_strict", "{path}: {record}");
        assert_eq!(record["delegation"]["tier"], "large", "{path}: {record}");
        assert_ne!(record["proof"], "none", "{path}: {record}");
    }
    let (_, prose, _) = plan(
        repo.path(),
        &["--task", "issue-405", "--paths", "docs/guide.md"],
    );
    assert_eq!(prose["data"]["plan"]["decidedBy"], "rules", "{prose}");
    let (_, traced, _) = plan(
        repo.path(),
        &[
            "--task",
            "issue-405",
            "--paths",
            "src/lib.rs",
            "--promise",
            "add a trace line",
        ],
    );
    assert_eq!(traced["data"]["plan"]["decidedBy"], "rules", "{traced}");
}

/// Review of #406 (coordinator decision): Jev may choose among the strict classes but never below
/// the floor the paths set. A non-prose path (here `keel.yaml`) cannot become docs with proof
/// `none`, whatever Jev answers; the clamp is recorded in `keel.plan`. Credible regression: a
/// confident "docs" reply turning a policy edit into an unreviewed, unproven change. Cost: one
/// temp repository, two CLI runs, no network.
#[test]
fn keel_plan_never_lets_jev_lower_a_non_prose_path_to_docs() {
    let repo = repository(&[]);
    let fixture = repo.path().join("jev.json");
    let args = [
        "--task",
        "issue-406",
        "--paths",
        "extensions/builtin/graphhelm-development-contracts/policies/keel.yaml",
        "--judge-fixture",
        fixture.to_str().unwrap(),
    ];
    fs::write(&fixture, b"{\"answers\": {}}").unwrap();
    let (_, first, _) = plan(repo.path(), &args);
    let digest = first["data"]["plan"]["jev"]["requestSha256"]
        .as_str()
        .unwrap_or_else(|| panic!("{first}"))
        .to_owned();
    let reply = serde_json::json!({"answers": {digest: {
        "model": "jev-latest",
        "answers": {"task_class": {"type": "choice", "choice": "docs",
            "probabilities": {"docs": 0.99}, "confidence": 0.99}},
        "usage": {"input_tokens": 1, "output_tokens": 1}
    }}});
    fs::write(&fixture, serde_json::to_vec(&reply).unwrap()).unwrap();
    let (code, clamped, _) = plan(repo.path(), &args);
    assert_eq!(code, 0, "{clamped}");
    let record = &clamped["data"]["plan"];
    assert_eq!(record["decidedBy"], "jev", "{record}");
    assert_ne!(record["proof"], "none", "{record}");
    assert_ne!(record["delegation"]["tier"], "small", "{record}");
    assert_eq!(
        record["jev"]["clamp"],
        serde_json::json!({"from": "docs", "to": "code"}),
        "the clamp is recorded: {record}"
    );
}

/// #426: the generated `<id>.json` contracts are git-ignored, so a fresh clone holds only the
/// committed `*.journey.yaml` flows. Plan and check must read those flows (projected in memory as
/// `journey compile` would), and say so when a touched flow is a draft; the plan also says when no
/// journey exists at all.
/// Credible regression: the readers go back to the generated JSON and journey-first falls silent in
/// every reviewer's clone. Cost: one temp git repository, one approve, five CLI runs.
#[test]
fn a_fresh_clone_plans_and_checks_from_the_committed_flows() {
    let flow = include_str!("fixtures/journey_flow/checkout.journey.yaml");
    let draft = flow
        .replace("id: checkout", "id: browse")
        .replace("app/cart/page.tsx", "app/browse/page.tsx");
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    git(root, &["init", "-q"]);
    for path in [
        "app/cart/page.tsx",
        "app/checkout/page.tsx",
        "app/api/pay/route.ts",
        "app/browse/page.tsx",
    ] {
        fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        fs::write(root.join(path), "export {}\n").unwrap();
    }
    let journeys = root.join(".graphhelm/journeys");
    fs::create_dir_all(&journeys).unwrap();
    fs::write(journeys.join("checkout.journey.yaml"), flow).unwrap();
    fs::write(journeys.join("browse.journey.yaml"), draft).unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "flows"]);
    support::approval_evidence(root, "checkout");
    let approve = Command::cargo_bin("graphhelm")
        .unwrap()
        .current_dir(root)
        .args([
            "--json",
            "journey",
            "approve",
            "checkout",
            "--token-file",
            &owner_token(root),
        ])
        .output()
        .unwrap();
    assert!(
        approve.status.success(),
        "{}",
        String::from_utf8_lossy(&approve.stdout)
    );
    // What a clone holds: the approved flow is committed, its generated contract is not.
    fs::remove_file(journeys.join("checkout.json")).unwrap();
    git(root, &["add", ".graphhelm/journeys/checkout.journey.yaml"]);
    git(root, &["commit", "-q", "-m", "approve"]);
    fs::write(root.join("app/cart/page.tsx"), "export const x = 1\n").unwrap();
    fs::write(root.join("app/browse/page.tsx"), "export const y = 1\n").unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "change"]);

    let (code, reply, _) = plan(
        root,
        &[
            "--task",
            "t-1",
            "--paths",
            "app/cart/page.tsx",
            "app/browse/page.tsx",
        ],
    );
    assert_eq!(code, 0, "{reply}");
    assert_eq!(
        reply["data"]["plan"]["journeys"],
        serde_json::json!(["checkout"]),
        "{reply}"
    );
    assert_eq!(reply["data"]["plan"]["proof"], "journey", "{reply}");
    assert!(
        codes(&reply).iter().any(|c| c == "keel.journey.flow_draft"),
        "a touched draft flow is named: {reply}"
    );
    let draft = reply["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["code"] == "keel.journey.flow_draft")
        .unwrap();
    assert!(
        draft["message"]
            .as_str()
            .unwrap()
            .contains("browse: journey exists, not yet approved by the owner"),
        "a draft is a journey awaiting approval, never no journey: {draft}"
    );
    assert!(
        !codes(&reply).iter().any(|c| c == "keel.journey.none"),
        "{reply}"
    );

    let (code, reply) = run(root, None);
    assert_eq!(code, 0, "{reply}");
    assert_eq!(reply["data"]["cardGuidance"]["kind"], "bounded_code");
    assert_eq!(
        reply["data"]["cardGuidance"]["journeys"],
        serde_json::json!(["checkout"]),
        "guidance names only the touched approved journey: {reply}"
    );
    let found = codes(&reply);
    assert!(
        found
            .iter()
            .any(|c| c == "keel.journey.card_missing_journey"),
        "{reply}"
    );
    assert!(
        found.iter().any(|c| c == "keel.journey.flow_draft"),
        "{reply}"
    );

    let bare = repository(&[]);
    let (code, reply, _) = plan(bare.path(), &["--task", "t-2", "--paths", "src/lib.rs"]);
    assert_eq!(code, 0, "{reply}");
    assert!(
        codes(&reply).iter().any(|c| c == "keel.journey.none"),
        "no flow and no contract is said, not implied: {reply}"
    );
    // The plan says it; `keel check` does not repeat it on every diff of such a project.
    let (_, reply) = run(bare.path(), None);
    assert!(
        !codes(&reply).iter().any(|c| c == "keel.journey.none"),
        "{reply}"
    );
}

/// #425: a flow with a second path compiles into a branch contract (`checkout.back`), and `journey
/// replay` takes the flow id, not that contract id. The plan names flows, so every replay step it
/// prints can run, and a card naming the flow covers its branch contracts. Credible regression: the
/// plan goes back to contract ids and prints `graphhelm journey replay checkout.back`, which replay
/// refuses with `replay.flow_invalid`. Cost: one temp git repository, one approve, two CLI runs.
#[test]
fn the_plan_names_replayable_flows_and_a_card_naming_the_flow_covers_its_branches() {
    let flow = include_str!("fixtures/journey_flow/checkout.journey.yaml").replace(
        "  main: [cart.checkout, pay.submit]\n",
        "  back: [cart.checkout]\n  main: [cart.checkout, pay.submit]\n",
    );
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    git(root, &["init", "-q"]);
    for path in [
        "app/cart/page.tsx",
        "app/checkout/page.tsx",
        "app/api/pay/route.ts",
    ] {
        fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        fs::write(root.join(path), "export {}\n").unwrap();
    }
    let journeys = root.join(".graphhelm/journeys");
    fs::create_dir_all(&journeys).unwrap();
    fs::write(journeys.join("checkout.journey.yaml"), flow).unwrap();
    let canonical = Command::cargo_bin("graphhelm")
        .unwrap()
        .current_dir(root)
        .args(["--json", "journey", "compile", "--fmt", "checkout"])
        .output()
        .unwrap();
    assert!(
        canonical.status.success(),
        "{}",
        String::from_utf8_lossy(&canonical.stdout)
    );
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "flow"]);
    support::approval_evidence(root, "checkout");
    let approve = Command::cargo_bin("graphhelm")
        .unwrap()
        .current_dir(root)
        .args([
            "--json",
            "journey",
            "approve",
            "checkout",
            "--token-file",
            &owner_token(root),
        ])
        .output()
        .unwrap();
    assert!(
        approve.status.success(),
        "{}",
        String::from_utf8_lossy(&approve.stdout)
    );
    assert!(
        journeys.join("checkout.back.json").is_file(),
        "the branch contract exists"
    );
    // What a clone holds: the flow, never its git-ignored generated contracts.
    fs::remove_file(journeys.join("checkout.json")).unwrap();
    fs::remove_file(journeys.join("checkout.back.json")).unwrap();
    git(
        root,
        &[
            "add",
            ".graphhelm/journeys/checkout.journey.yaml",
            ".gitignore",
        ],
    );
    git(root, &["commit", "-q", "-m", "approve"]);
    fs::write(root.join("app/cart/page.tsx"), "export const x = 1\n").unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "change"]);

    let (code, reply, _) = plan(root, &["--task", "t-1", "--paths", "app/cart/page.tsx"]);
    assert_eq!(code, 0, "{reply}");
    let record = &reply["data"]["plan"];
    assert_eq!(
        record["journeys"],
        serde_json::json!(["checkout"]),
        "{record}"
    );
    let replays: Vec<&str> = record["path"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .filter(|step| step.starts_with("graphhelm journey replay"))
        .collect();
    assert_eq!(
        replays,
        vec!["graphhelm journey replay checkout"],
        "{record}"
    );

    let card = root.join("card.json");
    fs::write(
        &card,
        serde_json::to_vec(&serde_json::json!({
            "promise": "the cart shows x", "scopePaths": ["app"], "proof": "journey replay",
            "journeys": ["checkout"],
        }))
        .unwrap(),
    )
    .unwrap();
    let (code, reply) = run_read_body(root, &card);
    assert_eq!(code, 0, "{reply}");
    assert!(
        !codes(&reply)
            .iter()
            .any(|c| c == "keel.journey.card_missing_journey"
                || c == "keel.journey.contract_unreadable"),
        "naming the flow covers checkout.back: {reply}"
    );
}

/// #467: the planner decides whether a task's design is graded by a critic, from `keel.yaml`
/// `plan.critic` by class. An invariant path (`core/events/src/journal.rs`, persistence) gets
/// `critic: design` with the policy's bounds and a design + critic step in its route; a plain
/// code path gets `none` and no such step. Credible regressions: the critic missing from the
/// record, or a code-only task routed through a critic it does not need. Cost: one temp
/// repository, two CLI runs.
#[test]
fn keel_plan_decides_the_design_critic_by_class() {
    let repo = repository(&[(
        "core/events/src/journal.rs",
        "//! Journal.\npub fn x() {}\n",
    )]);
    let (code, invariant, _) = plan(
        repo.path(),
        &[
            "--task",
            "issue-467",
            "--paths",
            "core/events/src/journal.rs",
        ],
    );
    assert_eq!(code, 0, "{invariant}");
    let record = &invariant["data"]["plan"];
    assert_eq!(
        record["critic"],
        serde_json::json!({"mode": "design", "passScore": 8, "maxRounds": 3}),
        "{record}"
    );
    let route: Vec<&str> = record["path"]
        .as_array()
        .unwrap()
        .iter()
        .map(|step| step.as_str().unwrap())
        .collect();
    assert_eq!(route[..2], ["card", "design"], "{record}");
    assert!(
        route[2].starts_with("critic: blind, pass at 8/10 within 3 rounds"),
        "{record}"
    );
    let (_, plain, _) = plan(
        repo.path(),
        &["--task", "issue-467", "--paths", "src/lib.rs"],
    );
    let record = &plain["data"]["plan"];
    assert_eq!(record["critic"]["mode"], "none", "{record}");
    assert!(
        !record["path"]
            .as_array()
            .unwrap()
            .iter()
            .any(|step| step == "design"),
        "{record}"
    );
}

/// A repository whose `HEAD~1..HEAD` range turns `path` from `before` into `after`.
fn change(path: &str, before: &str, after: &str) -> TempDir {
    let repo = tempfile::tempdir().unwrap();
    git(repo.path(), &["init", "-q"]);
    let full = repo.path().join(path);
    fs::create_dir_all(full.parent().unwrap()).unwrap();
    fs::write(&full, before).unwrap();
    git(repo.path(), &["add", "."]);
    git(repo.path(), &["commit", "-q", "-m", "base"]);
    fs::write(&full, after).unwrap();
    git(repo.path(), &["add", "."]);
    git(repo.path(), &["commit", "-q", "-m", "change"]);
    repo
}

/// Contract (#3176): a range that only renames files or changes their mode is judged by the card,
/// old and new names both, and the other rules still see it.
#[test]
fn a_rename_only_or_mode_only_range_is_judged_by_its_card() {
    let repo = change("src/run.sh", "echo run\n", "echo run\n# more\n");
    let test = repo.path().join("tests");
    fs::create_dir_all(&test).unwrap();
    fs::write(test.join("a.rs"), "fn check() {}\n").unwrap();
    git(repo.path(), &["add", "."]);
    git(repo.path(), &["commit", "-q", "-m", "test"]);

    git(repo.path(), &["update-index", "--chmod=+x", "src/run.sh"]);
    git(repo.path(), &["commit", "-q", "-m", "mode only"]);
    let scratch = tempfile::tempdir().unwrap();
    let path = card(scratch.path(), &["src/run.sh"]);
    let (code, reply) = run_read_body(repo.path(), &path);
    assert_eq!((code, codes(&reply)), (0, Vec::new()), "{reply}");
    let path = card(scratch.path(), &["src/other.sh"]);
    let (code, reply) = run_read_body(repo.path(), &path);
    assert_eq!(code, 2, "{reply}");
    assert_eq!(codes(&reply), ["keel.scope.path_outside_card"]);

    git(repo.path(), &["mv", "tests/a.rs", "src/a.txt"]);
    git(repo.path(), &["commit", "-q", "-m", "rename only"]);
    let path = card(scratch.path(), &["tests/a.rs", "src/a.txt"]);
    let (code, reply) = run_read_body(repo.path(), &path);
    assert_eq!(code, 2, "{reply}");
    assert_eq!(codes(&reply), ["keel.test.weakened"]);
    for (named, outside) in [("tests/a.rs", "src/a.txt"), ("src/a.txt", "tests/a.rs")] {
        let path = card(scratch.path(), &[named]);
        let (_, reply) = run(repo.path(), Some(&path));
        let found: Vec<&Value> = reply["data"]["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|finding| finding["rule"] == "keel.scope.path_outside_card")
            .map(|finding| &finding["path"])
            .collect();
        assert_eq!(found, [outside], "{reply}");
        assert!(!codes(&reply).contains(&"keel.diff.unparseable".to_owned()));
    }
}

/// The line-rule ids among a reply's blocking findings.
fn line_rules(reply: &Value) -> Vec<String> {
    reply["data"]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| finding["blocking"] == true)
        .map(|finding| finding["rule"].as_str().unwrap().to_owned())
        .filter(|rule| {
            rule.starts_with("keel.rel.")
                || rule.starts_with("keel.names")
                || rule == "keel.comments"
        })
        .collect()
}

/// Contract (#1404): each line rule blocks an added production line in each language, through the
/// real binary and git, and the fixed line passes. Regression: a rule that never fires, or fires on
/// the fix, or reads the wrong side of the diff. No other cell runs these rules end to end.
/// Cost: 34 short `graphhelm keel check` runs on scratch repositories; offline.
#[test]
fn each_line_rule_blocks_its_break_and_passes_its_fix_in_each_language() {
    // (rule, path, violating line, fixed line)
    let cases: [(&str, &str, &str, &str); 17] = [
        (
            "keel.rel.no_panic",
            "src/lib.rs",
            "pub fn f(x: Option<u8>) -> u8 { x.unwrap() }",
            "pub fn f(x: Option<u8>) -> Option<u8> { x }",
        ),
        (
            "keel.rel.no_panic",
            "src/app.ts",
            "throw \"bad state\";",
            "throw new Error(\"bad state\");",
        ),
        (
            "keel.rel.no_panic",
            "src/app.py",
            "assert ready",
            "if not ready: raise ValueError(\"not ready\")",
        ),
        (
            "keel.rel.no_swallow",
            "src/lib.rs",
            "let _ = std::fs::remove_file(path);",
            "std::fs::remove_file(path)?;",
        ),
        (
            "keel.rel.no_swallow",
            "src/app.ts",
            "try { save(); } catch {}",
            "try { save(); } catch (error) { report(error); }",
        ),
        (
            "keel.rel.no_swallow",
            "src/app.ts",
            "try { save(); } catch { return null; }",
            "try { save(); } catch (error) { report(error); return null; }",
        ),
        (
            "keel.comments",
            "src/app.ts",
            "// const total = sum(items)",
            "// return early when there are no items",
        ),
        (
            "keel.rel.no_swallow",
            "src/app.py",
            "except OSError: pass",
            "except OSError as error: raise RuntimeError(\"save failed\") from error",
        ),
        (
            "keel.rel.deadline",
            "src/lib.rs",
            concat!(
                "let out = std::process::Command",
                "::new(\"git\").output();"
            ),
            concat!(
                "let out = run_bounded(std::process::Command",
                "::new(\"git\"), LIMIT);"
            ),
        ),
        (
            "keel.rel.deadline",
            "src/app.ts",
            "const reply = await fetch(url);",
            "const reply = await fetch(url, { signal: AbortSignal.timeout(5000) });",
        ),
        (
            "keel.rel.deadline",
            "src/app.py",
            "subprocess.run([\"git\", \"status\"])",
            "subprocess.run([\"git\", \"status\"], timeout=10)",
        ),
        (
            "keel.names",
            "src/lib.rs",
            "pub struct StringUtils;",
            "pub struct Slug;",
        ),
        (
            "keel.names",
            "src/app.ts",
            "export class UserService {}",
            "export class Users {}",
        ),
        (
            "keel.names",
            "src/app.py",
            "def run_helper():",
            "def run_step():",
        ),
        (
            "keel.names.no_bare_flag",
            "src/lib.rs",
            "open(path, true);",
            "open(path, Mode::Create);",
        ),
        (
            "keel.names.no_bare_flag",
            "src/app.ts",
            "save(doc, false);",
            "save(doc, { overwrite: false });",
        ),
        (
            "keel.names.no_bare_flag",
            "src/app.py",
            "save(doc, None)",
            "save(doc, owner=None)",
        ),
    ];
    for (rule, path, broken, fixed) in cases {
        let repo = change(path, "// base\n", &format!("// base\n{broken}\n"));
        let (code, reply) = run(repo.path(), None);
        assert_eq!(code, 2, "{rule} {path} should block: {reply}");
        assert_eq!(line_rules(&reply), [rule], "{rule} {path}: {reply}");
        let detail = reply["data"]["findings"][0]["detail"].as_str().unwrap();
        assert!(
            detail.starts_with(&format!("{path}:2: ")) && detail.contains("fix: "),
            "{detail}"
        );

        let repo = change(path, "// base\n", &format!("// base\n{fixed}\n"));
        let (code, reply) = run(repo.path(), None);
        assert_eq!(
            line_rules(&reply),
            Vec::<String>::new(),
            "{rule} {path} fix: {reply}"
        );
        assert_eq!(code, 0, "{rule} {path} fix: {reply}");
    }
}

/// Contract (#2222): a `fetch(` whose options object spans many lines passes when `signal:` sits
/// anywhere inside that call, and still blocks when the signal belongs to a different call below.
/// Regression: a rule that reads a fixed number of lines flags the first and misses the second.
/// Cost: three short `graphhelm keel check` runs on scratch repositories; offline.
#[test]
fn deadline_reads_the_whole_multiline_fetch_call() {
    let guarded = concat!(
        "const response = await fetch(config.url, {
",
        "  method: 'POST',
",
        "  headers: { a: 'b' },
",
        "  body: JSON.stringify(body),
",
        "  signal: AbortSignal.timeout(DEADLINE_MS),
",
        "});
",
    );
    let repo = change(
        "src/app.ts",
        "// base
",
        &format!(
            "// base
{guarded}"
        ),
    );
    let (code, reply) = run(repo.path(), None);
    assert_eq!(line_rules(&reply), Vec::<String>::new(), "{reply}");
    assert_eq!(code, 0, "{reply}");

    let unguarded = concat!(
        "const response = await fetch(config.url, {
",
        "  method: 'POST',
",
        "  headers: { a: 'b' },
",
        "  body: JSON.stringify(body),
",
        "});
",
        "const other = { signal: controller.signal };
",
    );
    let repo = change(
        "src/app.ts",
        "// base
",
        &format!(
            "// base
{unguarded}"
        ),
    );
    let (code, reply) = run(repo.path(), None);
    assert_eq!(code, 2, "{reply}");
    assert_eq!(line_rules(&reply), ["keel.rel.deadline"], "{reply}");
}

/// Contract (#1404): an excuse is honoured only in its exact form and is printed; an expired one,
/// test code and a line that already existed never change the verdict. Regression: an excuse that
/// silences any rule, a check that hides what it excused, or a rule that judges test or old code.
/// Cost: six short CLI runs on scratch repositories; offline.
#[test]
fn line_rules_honour_and_print_excuses_and_skip_test_and_existing_code() {
    // Honoured on the line above, and printed in data and as a diagnostic.
    let repo = change(
        "src/lib.rs",
        "// base\n",
        "// base\n// keel-allow: keel.rel.no_panic a Vec writer cannot fail until #1404\nlet bytes = to_vec(&value).expect(\"vec\");\n",
    );
    let (code, reply) = run(repo.path(), None);
    assert_eq!(code, 0, "{reply}");
    assert_eq!(
        reply["data"]["exceptions"][0]["rule"], "keel.rel.no_panic",
        "{reply}"
    );
    assert_eq!(reply["data"]["exceptions"][0]["line"], 3);
    assert_eq!(reply["data"]["exceptions"][0]["until"], "#1404");
    assert!(
        codes(&reply).contains(&"keel.allow.honoured".to_owned()),
        "{reply}"
    );

    // An excuse for another rule, or one that expired, does not excuse.
    for comment in [
        "// keel-allow: keel.rel.no_swallow wrong rule until #1404",
        "// keel-allow: keel.rel.no_panic an old excuse until 2020-01-01",
        "// keel-allow: keel.rel.no_panic no expiry given",
    ] {
        let repo = change(
            "src/lib.rs",
            "// base\n",
            &format!("// base\n{comment}\nlet v = x.unwrap();\n"),
        );
        let (code, reply) = run(repo.path(), None);
        assert_eq!(code, 2, "{comment}: {reply}");
        assert_eq!(
            line_rules(&reply),
            ["keel.rel.no_panic"],
            "{comment}: {reply}"
        );
    }

    // A `#[cfg(test)]` module and a test path are not judged.
    let repo = change(
        "src/lib.rs",
        "pub fn f() {}\n",
        "pub fn f() {}\n#[cfg(test)]\nmod tests {\n#[test]\nfn t() { Some(1).unwrap(); }\n}\n",
    );
    let (_, reply) = run(repo.path(), None);
    assert_eq!(line_rules(&reply), Vec::<String>::new(), "{reply}");
    let repo = change("tests/flow.py", "# base\n", "# base\nassert True\n");
    let (_, reply) = run(repo.path(), None);
    assert_eq!(line_rules(&reply), Vec::<String>::new(), "{reply}");

    // stabem/GraphHelm#2549: an observer GraphHelm ships, at its exact path and byte-equal to the
    // shipped copy, is the binary's own output and is not judged (the real file holds a
    // `filter(None, …)` that no_bare_flag reads as a bare flag). A changed copy, a new file in the
    // same directory, or the same bytes at another path are the project's code and still judged.
    let shipped = include_str!("../../../tools/playwright-observer/playwright_observe.py");
    let observer = ".graphhelm/observers/playwright_observe.py";
    let judged = |path: &str, after: &str| {
        let repo = change(path, "# base\n", after);
        let (_, reply) = run(repo.path(), None);
        line_rules(&reply)
    };
    assert_eq!(judged(observer, shipped), Vec::<String>::new());
    let edited = format!("{shipped}save(doc, None)\n");
    assert!(judged(observer, &edited).contains(&"keel.names.no_bare_flag".to_owned()));
    assert_eq!(
        judged(".graphhelm/observers/extra.py", "# base\nsave(doc, None)\n"),
        ["keel.names.no_bare_flag"]
    );
    assert!(
        judged(".graphhelm/other/playwright_observe.py", shipped)
            .contains(&"keel.names.no_bare_flag".to_owned())
    );

    // A break that already existed does not block a change that only adds a clean line.
    let repo = change(
        "src/lib.rs",
        "let v = x.unwrap();\n",
        "let v = x.unwrap();\npub fn added() {}\n",
    );
    let (code, reply) = run(repo.path(), None);
    assert_eq!(
        (code, line_rules(&reply)),
        (0, Vec::<String>::new()),
        "{reply}"
    );
}

/// The diff rules answer the same whatever the reader's git settings say. Regression: a `git diff`
/// that follows `diff.relative` hides every file outside the folder the check runs in.
#[test]
fn keel_check_reads_the_same_diff_under_any_git_settings() {
    let repo = change("src/lib.rs", "// base\n", "// base\nlet v = x.unwrap();\n");
    let inner = repo.path().join("other");
    fs::create_dir_all(&inner).unwrap();
    for (key, value) in [
        ("color.ui", "always"),
        ("diff.relative", "true"),
        ("diff.context", "0"),
    ] {
        git(repo.path(), &["config", key, value]);
    }
    let (code, reply) = run(&inner, None);
    assert_eq!(code, 2, "{reply}");
    assert_eq!(line_rules(&reply), ["keel.rel.no_panic"], "{reply}");
}

/// A repository that already has `serde` in one manifest, then adds `head` over the base.
fn manifests(base: &[(&str, &str)], head: &[(&str, &str)]) -> TempDir {
    let repo = tempfile::tempdir().unwrap();
    git(repo.path(), &["init", "-q"]);
    for (side, files) in [("base", base), ("head", head)] {
        for (path, body) in files {
            let full = repo.path().join(path);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(full, body).unwrap();
        }
        git(repo.path(), &["add", "."]);
        git(repo.path(), &["commit", "-q", "--allow-empty", "-m", side]);
    }
    repo
}

/// The `keel.deps.fewer` findings as `(path, detail)`.
fn refused_dependencies(repo: &Path, card: Option<&Path>) -> Vec<(String, String)> {
    let (_, reply) = run(repo, card);
    reply["data"]["findings"]
        .as_array()
        .unwrap_or_else(|| panic!("{reply}"))
        .iter()
        .filter(|finding| finding["rule"] == "keel.deps.fewer")
        .map(|finding| {
            let text = |key: &str| finding[key].as_str().unwrap_or_default().to_owned();
            (text("path"), text("detail"))
        })
        .collect()
}

#[test]
fn a_dependency_the_card_does_not_name_is_refused_from_the_whole_manifests() {
    let base = [
        ("a/Cargo.toml", "[dependencies]\nserde = \"1\"\n"),
        ("web/package.json", "{\"name\": \"web\"}"),
        // Unchanged, so never reported although it does not parse.
        ("fixtures/package.json", "{"),
    ];
    let head = [
        // Not a file the rule reads.
        ("requirements.txt", "httpx\n"),
        // A moved name and an own package are not new.
        (
            "b/Cargo.toml",
            "[package]\nname = \"b\"\n[dev-dependencies]\nserde = \"2\"\n",
        ),
        (
            "a/Cargo.toml",
            "[dependencies]\nb = { path = \"../b\" }\nleftpad = \"1\"\n",
        ),
    ];
    let repo = manifests(&base, &head);
    let found = refused_dependencies(repo.path(), None);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "a/Cargo.toml");
    assert!(found[0].1.contains("`leftpad`"), "{found:?}");

    let scratch = tempfile::tempdir().unwrap();
    let named = scratch.path().join("card.json");
    let card = serde_json::json!({
        "promise": "leftpad pads", "scopePaths": ["a", "b"], "proof": "cargo test",
    });
    fs::write(&named, serde_json::to_vec(&card).unwrap()).unwrap();
    assert_eq!(
        refused_dependencies(repo.path(), Some(&named)),
        Vec::<(String, String)>::new()
    );
}

#[test]
fn a_manifest_that_does_not_parse_is_refused_at_the_head_and_empty_at_the_base() {
    let good = "{\"dependencies\": {\"a\": \"1\"}}";
    let broken = manifests(&[("package.json", good)], &[("package.json", "{")]);
    let found = refused_dependencies(broken.path(), None);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].1.starts_with("dependencies not read"), "{found:?}");

    let repaired = manifests(&[("package.json", "{")], &[("package.json", good)]);
    let found = refused_dependencies(repaired.path(), None);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].1.contains("new dependency `a`"), "{found:?}");
}

#[test]
fn a_moved_manifest_and_a_name_moved_between_tables_add_nothing() {
    let base = [
        ("old/Cargo.toml", "[dependencies]\ntokio = \"1\"\n"),
        ("a/Cargo.toml", "[dependencies]\nserde = \"1\"\n"),
    ];
    let repo = manifests(&base, &[]);
    git(repo.path(), &["mv", "old", "new"]);
    fs::write(
        repo.path().join("a/Cargo.toml"),
        "[dev-dependencies]\nserde = \"1\"\n",
    )
    .unwrap();
    git(repo.path(), &["commit", "-q", "-am", "move"]);
    assert_eq!(
        refused_dependencies(repo.path(), None),
        Vec::<(String, String)>::new()
    );
}

#[test]
fn a_dependency_named_in_the_body_file_passes() {
    let repo = manifests(
        &[("package.json", "{}")],
        &[("package.json", "{\"dependencies\": {\"leftpad\": \"1\"}}")],
    );
    let scratch = tempfile::tempdir().unwrap();
    let body = scratch.path().join("body.md");
    fs::write(&body, "Adds leftpad, which pads.\n").unwrap();
    let output = Command::cargo_bin("graphhelm")
        .unwrap()
        .args([
            "--json",
            "keel",
            "check",
            "--diff",
            "HEAD~1..HEAD",
            "--repo",
        ])
        .arg(repo.path())
        .arg("--body")
        .arg(&body)
        .env_remove("GRAPHHELM_EXECUTION_ID")
        .env_remove("GRAPHHELM_TOKEN_FILE")
        .env_remove("GRAPHHELM_RUNTIME_URL")
        .output()
        .unwrap();
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    let findings = reply["data"]["findings"].as_array().unwrap();
    assert!(
        findings
            .iter()
            .all(|finding| finding["rule"] != "keel.deps.fewer"),
        "{reply}"
    );
}

#[test]
fn a_git_attribute_cannot_hide_a_manifest() {
    let repo = manifests(
        &[(".gitattributes", "package.json -diff\n")],
        &[("package.json", "{\"dependencies\": {\"a\": \"1\"}}")],
    );
    let found = refused_dependencies(repo.path(), None);
    assert_eq!(found.len(), 1, "{found:?}");
}

/// The git processes `keel check` starts on a repository with `count` manifests, all changed.
fn git_processes(count: usize) -> usize {
    let files = |version: &str| -> Vec<(String, String)> {
        (0..count)
            .map(|n| {
                let text = format!("{{\"name\": \"p{n}\", \"version\": \"{version}\"}}");
                (format!("p{n}/package.json"), text)
            })
            .collect()
    };
    let (base, head) = (files("1"), files("2"));
    let base: Vec<(&str, &str)> = base.iter().map(|(p, t)| (p.as_str(), t.as_str())).collect();
    let head: Vec<(&str, &str)> = head.iter().map(|(p, t)| (p.as_str(), t.as_str())).collect();
    let repo = manifests(&base, &head);
    let scratch = tempfile::tempdir().unwrap();
    let trace = scratch.path().join("trace.log");
    let output = Command::cargo_bin("graphhelm")
        .unwrap()
        .args([
            "--json",
            "keel",
            "check",
            "--diff",
            "HEAD~1..HEAD",
            "--repo",
        ])
        .arg(repo.path())
        .env("GIT_TRACE", &trace)
        .env_remove("GRAPHHELM_EXECUTION_ID")
        .env_remove("GRAPHHELM_TOKEN_FILE")
        .env_remove("GRAPHHELM_RUNTIME_URL")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let trace = fs::read_to_string(&trace).unwrap();
    assert!(trace.contains("git cat-file"), "{trace}");
    trace.matches("trace: built-in:").count()
}

#[test]
fn the_git_processes_do_not_grow_with_the_manifests() {
    assert_eq!(git_processes(3), git_processes(60));
}

#[test]
fn a_manifest_that_is_not_utf8_is_refused_and_hides_no_other_one() {
    let repo = manifests(&[("z/pyproject.toml", "")], &[]);
    let mut bad = b"{\"dependencies\": {\"a\": \"".to_vec();
    bad.extend([0xff, 0xfe]);
    bad.extend(b"\"}}");
    // Text that looks like the header git puts before each manifest it is asked for.
    let lookalike = "[project]\ndescription = \"\"\"\n\
                     0000000000000000000000000000000000000000 blob 0\n\n\
                     0000000000000000000000000000000000000000 missing\n\"\"\"\n\
                     dependencies = [\"leftpad\"]\n";
    for (path, bytes) in [
        ("a/package.json", bad.as_slice()),
        ("m/pyproject.toml", lookalike.as_bytes()),
        (
            "z/pyproject.toml",
            b"[project]\ndependencies = [\"rightpad\"]\n".as_slice(),
        ),
    ] {
        let full = repo.path().join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, bytes).unwrap();
    }
    git(repo.path(), &["add", "."]);
    git(repo.path(), &["commit", "-q", "-m", "bytes"]);
    let found = refused_dependencies(repo.path(), None);
    let paths: Vec<&str> = found.iter().map(|(path, _)| path.as_str()).collect();
    assert_eq!(
        paths,
        ["a/package.json", "m/pyproject.toml", "z/pyproject.toml"],
        "{found:?}"
    );
    assert!(found[0].1.contains("dependencies not read"), "{found:?}");
    assert!(found[1].1.contains("`leftpad`"), "{found:?}");
    assert!(found[2].1.contains("`rightpad`"), "{found:?}");
}

#[test]
fn a_name_after_an_escape_in_a_json_card_counts_as_named() {
    let repo = manifests(
        &[("package.json", "{}")],
        &[(
            "package.json",
            "{\"dependencies\": {\"leftpad\": \"1\", \"rightpad\": \"1\"}}",
        )],
    );
    let scratch = tempfile::tempdir().unwrap();
    let card = scratch.path().join("card.json");
    // Written by hand: the escapes are what the check must read through.
    fs::write(
        &card,
        r#"{"promise": "New dependency:\nleftpad pads.\u2014rightpad too", "scopePaths": ["package.json"], "proof": "cargo test"}"#,
    )
    .unwrap();
    assert_eq!(
        refused_dependencies(repo.path(), Some(&card)),
        Vec::<(String, String)>::new()
    );
}

const GUARD: &str = ".graphhelm/keel-guard.json";
const GUARD_LIST: &str = r#"{"protectedPaths": [".graphhelm/keel-guard.json", "gate/"]}"#;

/// The exit code and the findings of `keel.scope` on `HEAD~1..HEAD`, as `(rule, path, blocking)`,
/// for a pull request body that says `text`.
fn scope_findings(repo: &Path, text: &str) -> (i32, Vec<(String, String, bool)>) {
    let scratch = tempfile::tempdir().unwrap();
    let card = scratch.path().join("card.json");
    fs::write(
        &card,
        format!(r#"{{"promise": "p", "scopePaths": ["gate", "{GUARD}"], "proof": "cargo test"}}"#),
    )
    .unwrap();
    let body = scratch.path().join("pr-body.md");
    fs::write(
        &body,
        format!("Session: Author [2ba4e9] \u{b7} Head: 0123abcd\nSkills: keel:keel\n{text}\n"),
    )
    .unwrap();
    let (code, reply) = run_with_body(repo, &card, &body);
    let findings = reply["data"]["findings"]
        .as_array()
        .unwrap_or_else(|| panic!("{reply}"))
        .iter()
        .filter_map(|finding| {
            let rule = finding["rule"].as_str()?;
            let path = finding["path"].as_str().unwrap_or_default();
            rule.starts_with("keel.scope.").then(|| {
                let blocking = finding["blocking"] == true;
                (rule.to_owned(), path.to_owned(), blocking)
            })
        })
        .collect();
    (code, findings)
}

fn unnamed(path: &str) -> (String, String, bool) {
    let rule = "keel.scope.protected_path_unnamed".to_owned();
    (rule, path.to_owned(), true)
}

#[test]
fn a_protected_file_is_refused_until_the_body_names_it() {
    let repo = manifests(
        &[(GUARD, GUARD_LIST), ("gate/check.py", "strict\n")],
        &[("gate/check.py", "lax\n")],
    );
    assert_eq!(
        scope_findings(repo.path(), "Loosens gate/check.py.bak."),
        (2, vec![unnamed("gate/check.py")])
    );
    assert_eq!(
        scope_findings(repo.path(), "Changes `gate/check.py`: less strict."),
        (0, Vec::new())
    );
}

#[test]
fn a_list_emptied_at_the_head_is_still_in_force() {
    let repo = manifests(
        &[(GUARD, GUARD_LIST), ("gate/check.py", "strict\n")],
        &[
            (GUARD, r#"{"protectedPaths": []}"#),
            ("gate/check.py", "lax\n"),
        ],
    );
    assert_eq!(
        scope_findings(repo.path(), "Tidies."),
        (2, vec![unnamed(GUARD), unnamed("gate/check.py")])
    );
}

/// A project whose list does not name the guard file is protected the same way: otherwise one pull
/// request empties the list in silence and the next one is free.
#[test]
fn a_list_that_does_not_name_itself_still_protects_itself() {
    let repo = manifests(
        &[(GUARD, r#"{"protectedPaths": ["ci/"]}"#)],
        &[(GUARD, r#"{"protectedPaths": []}"#)],
    );
    assert_eq!(
        scope_findings(repo.path(), "Tidies."),
        (2, vec![unnamed(GUARD)])
    );
    assert_eq!(
        scope_findings(repo.path(), &format!("Empties `{GUARD}`.")),
        (0, Vec::new())
    );
    // An empty list is no list: it does not protect its own file.
    let empty = manifests(&[(GUARD, r#"{"protectedPaths": []}"#)], &[(GUARD, "{}")]);
    assert_eq!(scope_findings(empty.path(), "Tidies."), (0, Vec::new()));
}

#[test]
fn a_base_without_the_list_has_no_protected_file() {
    let repo = manifests(
        &[("gate/check.py", "strict\n")],
        &[("gate/check.py", "lax\n")],
    );
    assert_eq!(scope_findings(repo.path(), "Tidies."), (0, Vec::new()));
}

#[test]
fn a_list_that_cannot_be_read_only_warns() {
    let repo = manifests(
        &[(GUARD, "{"), ("gate/check.py", "strict\n")],
        &[("gate/check.py", "lax\n")],
    );
    let warning = "keel.scope.protected_list_unreadable".to_owned();
    assert_eq!(
        scope_findings(repo.path(), "Tidies."),
        (0, vec![(warning, GUARD.to_owned(), false)])
    );
}

/// The Stop gate runs the check with a JSON card and no body: an author who has no pull request
/// body yet hears only that the body was not read.
#[test]
fn without_a_body_no_protected_file_is_reported() {
    let repo = manifests(
        &[(GUARD, GUARD_LIST), ("gate/check.py", "strict\n")],
        &[("gate/check.py", "lax\n")],
    );
    let scratch = tempfile::tempdir().unwrap();
    let card = card(scratch.path(), &["gate"]);
    let (_, reply) = run(repo.path(), Some(&card));
    assert_eq!(codes(&reply), vec!["keel.card.body_unread"], "{reply}");
}

/// A new source of the Keel check that nobody adds to this repository's own list is unprotected.
#[test]
fn every_keel_check_source_is_on_the_protected_list() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let guard = fs::read_to_string(root.join(GUARD)).unwrap();
    let guard: Value = serde_json::from_str(&guard).unwrap();
    let listed = guard["protectedPaths"].as_array().unwrap();
    for folder in ["core/policy/src", "apps/cli/src/commands"] {
        for entry in fs::read_dir(root.join(folder)).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            if name.starts_with("keel") && name.ends_with(".rs") {
                let path = format!("{folder}/{name}");
                assert!(listed.contains(&Value::from(path.clone())), "{path}");
            }
        }
    }
}

const CHECKS: &str = "#[test]\nfn holds() {\nassert_eq!(2 + 2, 4);\n}\n";
const SKIPPED: &str = "#[test]\n#[ignore]\nfn holds() {\nassert_eq!(2 + 2, 4);\n}\n";
const BARE: &str = "#[test]\nfn holds() {}\n";

/// The exit code and each `keel.test.weakened` finding as `(path, detail)` on `HEAD~1..HEAD`, for a
/// pull request body that says `text`.
fn weakened(repo: &Path, text: &str) -> (i32, Vec<(String, String)>) {
    let scratch = tempfile::tempdir().unwrap();
    let card = card(scratch.path(), &["tests", "src"]);
    let body = scratch.path().join("pr-body.md");
    fs::write(
        &body,
        format!("Session: Author [2ba4e9] \u{b7} Head: 0123abcd\nSkills: keel:keel\n{text}\n"),
    )
    .unwrap();
    let (code, reply) = run_with_body(repo, &card, &body);
    let findings = reply["data"]["findings"]
        .as_array()
        .unwrap_or_else(|| panic!("{reply}"))
        .iter()
        .filter(|finding| finding["rule"] == "keel.test.weakened")
        .map(|finding| {
            assert_eq!(finding["blocking"], true, "{finding}");
            let text = |key: &str| finding[key].as_str().unwrap_or_default().to_owned();
            (text("path"), text("detail"))
        })
        .collect();
    (code, findings)
}

#[test]
fn a_weaker_test_is_refused_until_the_body_says_why() {
    let repo = manifests(
        &[("tests/a.rs", CHECKS), ("tests/b.rs", CHECKS)],
        &[("tests/a.rs", SKIPPED), ("tests/b.rs", BARE)],
    );
    let (code, found) = weakened(repo.path(), "Tidies tests/a.rs and tests/b.rs.");
    assert_eq!(code, 2);
    let paths: Vec<&str> = found.iter().map(|(path, _)| path.as_str()).collect();
    assert_eq!(paths, ["tests/a.rs", "tests/b.rs"]);
    assert!(
        found[0].1.contains("Weaker test: tests/a.rs:"),
        "{}",
        found[0].1
    );
    let said = "Weaker test: tests/a.rs: flaky, see the issue\nWeaker test: `tests/b.rs`: moved";
    assert_eq!(weakened(repo.path(), said), (0, Vec::new()));
    let scratch = tempfile::tempdir().unwrap();
    let (_, reply) = run(repo.path(), Some(&card(scratch.path(), &["tests", "src"])));
    assert_eq!(codes(&reply), vec!["keel.card.body_unread"], "{reply}");
}

/// The diff the check reads has the old side of a deleted or renamed file.
#[test]
fn a_deleted_and_a_renamed_test_file_are_judged_from_a_real_diff() {
    let other = "fn other() {\nassert!(true);\n}\n";
    let repo = manifests(&[("tests/gone.rs", other), ("tests/old.rs", CHECKS)], &[]);
    git(repo.path(), &["rm", "-q", "tests/gone.rs"]);
    git(repo.path(), &["mv", "tests/old.rs", "tests/new.rs"]);
    fs::write(repo.path().join("tests/new.rs"), SKIPPED).unwrap();
    git(repo.path(), &["add", "."]);
    git(repo.path(), &["commit", "-q", "-m", "weaker"]);
    let (_, found) = weakened(repo.path(), "Tidies.");
    let paths: Vec<&str> = found.iter().map(|(path, _)| path.as_str()).collect();
    assert_eq!(paths, ["tests/gone.rs", "tests/new.rs"]);
}

const SUITE: &str = "import app\n\n\ndef test_a():\n app.start()\n app.load()\n app.run()\n assert app.one() == 1\n assert app.two() == 2\n app.stop()\n";
const HOLLOW: &str =
    "import app\n\n\ndef test_a():\n app.start()\n app.load()\n app.run()\n app.stop()\n";

fn paths_of(found: &[(String, String)]) -> Vec<&str> {
    let mut paths: Vec<&str> = found.iter().map(|(path, _)| path.as_str()).collect();
    paths.sort_unstable();
    paths
}

#[test]
fn a_test_renamed_to_a_name_nothing_runs_is_refused_from_a_real_diff() {
    let other = SUITE.replace("test_a", "test_b").replace("app", "other");
    let ts = "it('holds', () => {\n  expect(one()).toBe(1);\n});\n";
    let helper = "def helper():\n return 1\n\n\ndef other_helper():\n return 2\n";
    let repo = manifests(
        &[
            ("tests/test_a.py", SUITE),
            ("tests/test_b.py", other.as_str()),
            ("tests/test_c.py", "def test_c():\n assert three()\n"),
            ("src/keep.test.ts", ts),
            ("src/helper.py", helper),
            ("src/notes.txt", "one\n"),
        ],
        &[],
    );
    let root = repo.path();
    for (from, to) in [
        ("tests/test_a.py", "tests/test_a.py.off"),
        ("tests/test_b.py", "tests/test_b.py.off"),
        ("src/keep.test.ts", "src/still.test.ts"),
        ("src/helper.py", "tests/test_helper.py"),
    ] {
        git(root, &["mv", from, to]);
    }
    git(root, &["rm", "-q", "tests/test_c.py"]);
    for (path, body) in [
        ("tests/test_a.py.off", HOLLOW.to_owned()),
        ("tests/test_c.py.off", "nothing alike\n".to_owned()),
        (
            "tests/test_helper.py",
            format!("{helper}\n\n@skip\ndef test_new():\n pass\n"),
        ),
        ("src/notes.txt", "two\n".to_owned()),
    ] {
        fs::write(root.join(path), body).unwrap();
    }
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "switched off"]);
    let (code, found) = weakened(root, "Tidies.");
    assert_eq!(code, 2);
    assert_eq!(
        paths_of(&found),
        [
            "tests/test_a.py.off",
            "tests/test_b.py.off",
            "tests/test_c.py"
        ]
    );
    let said: String = paths_of(&found)
        .iter()
        .map(|path| format!("Weaker test: {path}: retired\n"))
        .collect();
    assert_eq!(weakened(root, &said), (0, Vec::new()));
}

#[test]
fn a_line_that_looks_like_a_header_hides_nothing_in_a_real_diff() {
    let plus = "NOTES = \"\"\"\nstart\n\"\"\"\n\n\ndef test_a():\n assert one() == 1\n";
    let minus = "NOTES = \"\"\"\n-- tests/notes\n-- /dev/null\n\"\"\"\n\n\ndef test_b():\n assert one() == 1\n";
    let added = plus
        .replace("start\n", "start\n++ tests/notes\n")
        .replace("assert one() == 1", "pass");
    let removed = minus
        .replace("-- tests/notes\n-- /dev/null\n", "")
        .replace("assert one() == 1", "pass");
    let repo = manifests(
        &[("tests/test_a.py", plus), ("tests/test_b.py", minus)],
        &[
            ("tests/test_a.py", added.as_str()),
            ("tests/test_b.py", removed.as_str()),
        ],
    );
    let (code, found) = weakened(repo.path(), "Tidies.");
    assert_eq!(code, 2);
    assert_eq!(paths_of(&found), ["tests/test_a.py", "tests/test_b.py"]);
}

/// `-diff` in `.gitattributes` makes git print no hunk.
#[test]
fn a_test_whose_diff_git_shows_as_binary_is_refused() {
    let repo = manifests(
        &[
            (".gitattributes", "tests/** -diff\n"),
            ("tests/a.rs", CHECKS),
            ("src/notes.txt", "one\n"),
        ],
        // A diff of the binary file alone has no file header, which `keel.diff` refuses already.
        &[("tests/a.rs", SKIPPED), ("src/notes.txt", "two\n")],
    );
    let (code, found) = weakened(repo.path(), "Tidies.");
    assert_eq!((code, paths_of(&found)), (2, vec!["tests/a.rs"]));
    assert!(found[0].1.contains("binary"), "{}", found[0].1);
    let said = "Weaker test: tests/a.rs: flaky";
    assert_eq!(weakened(repo.path(), said), (0, Vec::new()));
}
