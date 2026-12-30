use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use graphhelm_execution::{
    ChangedSince, Freshness, GitHistory, ScopeHistory, UnknownCause, fold_journeys, tasks::Verdict,
    valid_journey_id,
};
use graphhelm_policy::keel::{self as policy_keel, Card, Finding, JourneyScreen, KeelPolicy};
use graphhelm_policy::keel_plan;
use graphhelm_policy::keel_prove::{self, ProveOptions};
use graphhelm_protocols::Diagnostic;
use serde::Deserialize;
use std::io::Read;

use crate::output::{CommandOutput, Outcome};

const COMMAND: &str = "keel";
const VERDICT_COMMAND: &str = "keel.verdict";
const MAX_VERDICT_SNAPSHOT_BYTES: usize = 1024 * 1024;
const MAX_VERDICT_COMMENTS: usize = 500;
const MAX_VERDICT_ID_BYTES: usize = 128;
const MAX_VERDICT_BODY_BYTES: usize = 64 * 1024;

/// The shipped Keel rules, embedded so the verdict names the policy version the binary was built
/// with and never depends on where the package is installed. The same bytes are the
/// `policy/keel` contribution `extension.json` binds by digest.
const KEEL_POLICY: &str = include_str!(
    "../../../../extensions/builtin/graphhelm-development-contracts/policies/keel.yaml"
);
const KEEL_CARD_SCHEMA: &str = include_str!(
    "../../../../extensions/builtin/graphhelm-development-contracts/schemas/keel-card.schema.json"
);

/// #1278 (plan D5): the shipped policy and card schema, parsed once per process. A Runtime or MCP
/// server that checks many cards pays the YAML and JSON parse once; a failure is kept as its text
/// so every caller still reports it the way it did.
static POLICY: LazyLock<Result<KeelPolicy, String>> =
    LazyLock::new(|| serde_yaml_ng::from_str(KEEL_POLICY).map_err(|error| error.to_string()));
static CARD_SCHEMA: LazyLock<Result<serde_json::Value, String>> =
    LazyLock::new(|| serde_json::from_str(KEEL_CARD_SCHEMA).map_err(|error| error.to_string()));

/// What keeps the answer of a `git diff` from depending on the reader's git settings.
const DIFF_PINS: [&str; 5] = [
    "--no-relative",
    "--diff-algorithm=myers",
    "--indent-heuristic",
    "--submodule=short",
    "-l7000",
];
/// A card is a few hundred bytes (`keel.yaml` `card.maxCardBytes`); this only stops an unbounded
/// read. A card between the two is read and reported as `keel.card.too_large`.
const MAX_CARD_READ_BYTES: u64 = 1024 * 1024;
const MAX_ROUTE_BINDING_BYTES: u64 = 1024 * 1024;

const INPUT_INVALID: &str = crate::error_codes::GHCLI031_KEEL_CHECK_INPUT;

pub(super) fn run(operation: keel_contract_index::Operation) -> Outcome {
    match keel_contract_index::execute_public(operation) {
        Ok(value) => Outcome::success(COMMAND, value),
        Err(error) => Outcome::domain(
            COMMAND,
            vec![Diagnostic::error(
                error.code,
                error.message,
                "/keel",
                "keel",
            )],
        ),
    }
}

fn input_error(message: impl Into<String>, path: &str) -> Outcome {
    Outcome::application(
        COMMAND,
        Diagnostic::error(INPUT_INVALID, message, path, "keel"),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VerdictSnapshot {
    comments: Vec<VerdictComment>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VerdictComment {
    id: String,
    body: String,
}

/// Read a bounded offline comment snapshot. A matching result identifies evidence only: it does
/// not answer a BLOCK, authorize a merge, or claim a merge occurred.
pub(super) fn verdict(head: &str, reviewer: &str, comments_path: &Path) -> Outcome {
    if head.len() != 40 || !head.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return verdict_input_error(
            "head must be a full 40-character hexadecimal commit SHA",
            "/head",
        );
    }
    if reviewer.is_empty()
        || reviewer.len() > MAX_VERDICT_ID_BYTES
        || reviewer.trim() != reviewer
        || reviewer.chars().any(char::is_control)
    {
        return verdict_input_error("reviewer must be a non-empty session identity", "/reviewer");
    }

    let file = match std::fs::File::open(comments_path) {
        Ok(file) => file,
        Err(_) => return verdict_input_error("comments snapshot cannot be read", "/comments"),
    };
    let mut bytes = Vec::new();
    if file
        .take((MAX_VERDICT_SNAPSHOT_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return verdict_input_error("comments snapshot cannot be read", "/comments");
    }
    if bytes.len() > MAX_VERDICT_SNAPSHOT_BYTES {
        return verdict_input_error("comments snapshot exceeds 1 MiB", "/comments");
    }
    let snapshot: VerdictSnapshot = match serde_json::from_slice(&bytes) {
        Ok(snapshot) => snapshot,
        Err(_) => {
            return verdict_input_error(
                "comments snapshot must contain only a comments array with id and body fields",
                "/comments",
            );
        }
    };
    if snapshot.comments.len() > MAX_VERDICT_COMMENTS {
        return verdict_input_error(
            "comments snapshot exceeds 500 comments",
            "/comments/comments",
        );
    }
    let mut ids = std::collections::BTreeSet::new();
    if snapshot.comments.iter().any(|comment| {
        comment.id.is_empty()
            || comment.id.len() > MAX_VERDICT_ID_BYTES
            || !comment.id.bytes().all(|byte| byte.is_ascii_graphic())
            || comment.body.len() > MAX_VERDICT_BODY_BYTES
            || !ids.insert(comment.id.as_str())
    }) {
        return verdict_input_error(
            "comment ids must be unique printable values up to 128 bytes and bodies at most 64 KiB",
            "/comments/comments",
        );
    }

    let short_head = head[..8].to_ascii_lowercase();
    let mut verdicts = Vec::new();
    let mut matching_block_ids = Vec::new();
    for comment in snapshot.comments {
        if !verdict_identity_matches(&comment.body, reviewer, &short_head) {
            continue;
        }
        let Some(verdict) = comment_verdict(&comment.body) else {
            continue;
        };
        if verdict == Verdict::Block {
            matching_block_ids.push(comment.id.clone());
        }
        verdicts.push(serde_json::json!({"commentId": comment.id, "verdict": verdict.as_str()}));
    }
    Outcome::success(
        VERDICT_COMMAND,
        serde_json::json!({
            "head": head,
            "reviewer": reviewer,
            "verdicts": verdicts,
            "matchingBlockIds": matching_block_ids,
        }),
    )
}

fn verdict_input_error(message: &str, path: &str) -> Outcome {
    Outcome::application(
        VERDICT_COMMAND,
        Diagnostic::error(INPUT_INVALID, message, path, "keel"),
    )
}

fn verdict_identity_matches(body: &str, reviewer: &str, head: &str) -> bool {
    let identity_lines: Vec<&str> = body
        .lines()
        .filter(|line| line.starts_with("Session:"))
        .collect();
    identity_lines.len() == 1 && identity_lines[0] == format!("Session: {reviewer} · Head: {head}")
}

fn comment_verdict(body: &str) -> Option<Verdict> {
    body.lines().find_map(|line| {
        let line = line.trim();
        let line = line.strip_prefix("**").unwrap_or(line);
        let word_end = line
            .find(|c: char| c.is_whitespace() || matches!(c, ':' | '|' | '*'))
            .unwrap_or(line.len());
        Verdict::from_word(&line[..word_end])
    })
}

/// `--prove-new-tests` and its bounds (#1333).
pub(super) struct ProveArgs {
    pub(super) target_dir: Option<PathBuf>,
    pub(super) timeout_secs: u64,
    pub(super) command: Option<String>,
}

/// `--events`, `--execution`, `--keyring`, `--key-id`: the run whose screen captures a card's
/// `journeys` are checked against (#321).
pub(super) struct JourneyRecords {
    pub(super) events: PathBuf,
    pub(super) execution: String,
    pub(super) keyring: PathBuf,
    pub(super) key_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RouteBinding {
    expected_head: String,
    execution: String,
    task: String,
    node: String,
    implement_draft: graphhelm_protocols::GraphDraft,
    review_draft: graphhelm_protocols::GraphDraft,
}

/// The files `keel check` reads besides the diff: the card, and the saved pull request body when
/// the card is not itself the body.
pub(super) struct CardFiles<'a> {
    pub card: Option<&'a Path>,
    pub body: Option<&'a Path>,
}

/// `graphhelm keel check --diff <base>..<head> [--card <card.json>] [--body <body.md>]
/// [--repo <dir>] [--prove-new-tests]` (#1330, #1333).
///
/// Exit 0 when nothing blocks (signals travel as warnings), 2 when a finding blocks (the report
/// still travels in `data`), 3 when the range, the repository or the card cannot be read, or the
/// proving worktrees cannot be set up.
pub(super) fn check(
    repo: &Path,
    range: &str,
    files: CardFiles<'_>,
    prove: Option<ProveArgs>,
    records: Option<JourneyRecords>,
    route_proposal: Option<&Path>,
    runtime: super::keel_skills::RuntimeBinding,
) -> Outcome {
    if range.starts_with('-') || !range.contains("..") {
        return input_error("--diff takes a git range `<base>..<head>`", "/diff");
    }
    if let Some(command) = prove.as_ref().and_then(|args| args.command.as_deref())
        && !command.contains("{report}")
    {
        return input_error(
            "--prove-command must write a JUnit report to `{report}`; only that report decides",
            "/proveCommand",
        );
    }
    let CardFiles {
        card: card_path,
        body: body_path,
    } = files;
    let card = match card_path.map(read_card).transpose() {
        Ok(card) => card,
        Err(outcome) => return *outcome,
    };
    // Both spellings mean "what the head branch changed": the diff starts at the merge-base, so
    // commits that reached the base after the branch was cut are never charged to it.
    let (base, head) = range
        .split_once("...")
        .or_else(|| range.split_once(".."))
        .unwrap_or((range, "HEAD"));
    // A revision that starts with `-` would be read by git as an option, not a revision.
    if base.starts_with('-') || head.starts_with('-') {
        return input_error(
            "--diff takes a git range `<base>..<head>`; a revision may not start with '-'",
            "/diff",
        );
    }
    let base = if base.is_empty() { "HEAD" } else { base };
    let head = if head.is_empty() { "HEAD" } else { head };
    // Pin both revisions before evaluating any part of the report. The later signal must cite
    // exactly the commit whose diff and journey captures this check evaluated.
    let resolve = |revision: &str| match graphhelm_process::command("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "--verify", "--end-of-options"])
        .arg(format!("{revision}^{{commit}}"))
        .output()
    {
        Ok(output) if output.status.success() => {
            Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
        }
        Ok(_) => Err(input_error(
            "git could not resolve the range revision",
            "/diff",
        )),
        Err(_) => Err(input_error("git did not start", "/repo")),
    };
    let base = match resolve(base) {
        Ok(base) => base,
        Err(outcome) => return outcome,
    };
    let head = match resolve(head) {
        Ok(head) => head,
        Err(outcome) => return outcome,
    };
    let merge_base = match graphhelm_process::command("git")
        .arg("-C")
        .arg(repo)
        .args(["merge-base", &base, &head])
        .output()
    {
        Ok(output) if output.status.success() => {
            String::from_utf8_lossy(&output.stdout).trim().to_owned()
        }
        Ok(output) => {
            return input_error(
                format!(
                    "git merge-base {base} {head} failed: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ),
                "/diff",
            );
        }
        Err(error) => return input_error(format!("git did not start: {error}"), "/repo"),
    };
    let diff_range = format!("{merge_base}..{head}");
    let output = match graphhelm_process::command("git")
        .arg("-C")
        .arg(repo)
        .args([
            "-c",
            "core.quotePath=false",
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--find-renames",
            "--src-prefix=a/",
            "--dst-prefix=b/",
        ])
        .args(DIFF_PINS)
        .args(["--unified=3", &diff_range, "--"])
        .output()
    {
        Ok(output) => output,
        Err(error) => return input_error(format!("git did not start: {error}"), "/repo"),
    };
    if !output.status.success() {
        return input_error(
            format!(
                "git diff {range} failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ),
            "/diff",
        );
    }
    let diff = String::from_utf8_lossy(&output.stdout);
    let policy: &KeelPolicy = match POLICY.as_ref() {
        Ok(policy) => policy,
        Err(error) => {
            return Outcome::internal(COMMAND, format!("shipped keel.yaml unreadable: {error}"));
        }
    };
    let report = policy_keel::check(
        &diff,
        card.as_ref().map(|(card, bytes)| (card, *bytes)),
        policy,
    );
    let mut report = report;
    // The line rules read each changed file at the head to see test items and the line above.
    let head_text = |path: &str| {
        let mut show = graphhelm_process::command("git");
        show.arg("-C")
            .arg(repo)
            .arg("show")
            .arg(format!("{head}:{path}"))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        match graphhelm_process_tree::run_for_answer(show, Duration::from_secs(10)) {
            Ok(Some((true, text, _))) => Some(text),
            _ => None,
        }
    };
    let mut skills_unobserved: Option<&str> = None;
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    // stabem/GraphHelm#2549: an observer GraphHelm ships, byte-equal to that copy, is its own output.
    let shipped = |path: &str, text: &str| {
        super::observers::shipped_observer(path).is_some_and(|bytes| bytes == text.as_bytes())
    };
    report.add_lines(graphhelm_policy::keel_lines::check_lines_except_shipped(
        &diff, &head_text, &today, &shipped,
    ));
    // The body is the `--body` file, else a markdown card (which is the body). A JSON card has no
    // place for the body lines, so without `--body` the body rules go unread and the report says so.
    let body_file = match body_path {
        Some(path) => Some(path),
        None => card_path.filter(|path| {
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
        }),
    };
    if body_file.is_none() && card_path.is_some() {
        report.findings.extend(policy_keel::body_unread());
    }
    if let Some(path) = body_file {
        let bytes = match read_bounded(path, "body") {
            Ok(bytes) => bytes,
            Err(outcome) => return *outcome,
        };
        // A byte-order mark in front of the first line is not part of it.
        let text = String::from_utf8_lossy(&bytes);
        let text = text.trim_start_matches('\u{feff}');
        let source = if body_path.is_some() {
            policy_keel::BodySource::PullRequestBody
        } else {
            policy_keel::BodySource::MarkdownCard
        };
        report
            .findings
            .extend(policy_keel::check_identity_line(text, source));
        report.findings.extend(policy_keel::check_skills_line(text));
        report
            .findings
            .extend(graphhelm_policy::keel_weaker::check_weaker_tests(
                &diff, text,
            ));
        report.findings.extend(super::keel_guard::findings(
            repo,
            &merge_base,
            &report.changed_paths,
            text,
        ));
        let declared = policy_keel::declared_skills(text);
        if !declared.is_empty() {
            match super::keel_skills::loaded_skills(&runtime) {
                super::keel_skills::LoadedSkills::History(history) => {
                    // The task is named by the range head and the issues the body closes; no
                    // commit time bounds it.
                    let issues = policy_keel::closing_issues(text);
                    report.findings.extend(policy_keel::check_skills_loaded(
                        &declared,
                        &history,
                        policy_keel::identity_ref(text).as_deref(),
                        policy_keel::TaskRef {
                            head: Some(head.as_str()),
                            issues: &issues,
                        },
                    ));
                }
                super::keel_skills::LoadedSkills::Unobserved(reason) => {
                    skills_unobserved = Some(reason);
                }
            }
        }
    }
    // A new dependency is named in the card or the body; both were already read without error.
    let text_of = |path| {
        let bytes = read_bounded(path, "card").ok()?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    };
    let card_text = card_path.and_then(text_of).map(super::keel_deps::card_text);
    let texts: Vec<String> = card_text
        .into_iter()
        .chain(body_path.and_then(text_of))
        .collect();
    let added = super::keel_deps::findings(repo, &merge_base, &head, &texts);
    report.findings.extend(added);
    // The body rules can block (`--body` without an identity line, or no body at all for a JSON card).
    report.refused = report.findings.iter().any(|finding| finding.blocking);
    let changed: Vec<String> = report
        .changed_paths
        .iter()
        .map(|entry| entry.path.clone())
        .collect();
    let journey_data = super::journeys::keel_journeys(repo);
    let guidance = card_guidance(&changed, &report.findings, &journey_data, policy);
    let journeys = journey_data;
    if policy.journey_first {
        report.findings.extend(missing_journeys(
            &journeys,
            card.as_ref().map(|(card, _)| card),
            &changed,
        ));
        report
            .findings
            .extend(journey_reader_findings(&journeys, &changed));
    }
    if let Some((card, _)) = card.as_ref().filter(|(card, _)| !card.journeys.is_empty()) {
        match journey_findings(repo, &head, card, &journeys, records.as_ref(), &changed) {
            Ok(findings) => report.findings.extend(findings),
            Err(outcome) => return *outcome,
        }
    }
    let proof = match prove {
        None => None,
        Some(args) => {
            let scratch_root = std::env::temp_dir();
            let target_dir = args
                .target_dir
                .or_else(|| std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from))
                .unwrap_or_else(|| scratch_root.join("graphhelm-keel-prove-target"));
            let options = ProveOptions {
                repo: repo.to_path_buf(),
                base: merge_base.clone(),
                head: head.clone(),
                target_dir,
                scratch_root,
                timeout: Duration::from_secs(args.timeout_secs),
                command: args.command,
            };
            match keel_prove::prove_new_tests(&diff, &options, graphhelm_process_tree::run_bounded)
            {
                Ok(proof) => Some(proof),
                Err(error) => {
                    return input_error(format!("--prove-new-tests: {error}"), "/diff");
                }
            }
        }
    };
    let diagnostics: Vec<Diagnostic> = report
        .findings
        .iter()
        .chain(proof.iter().flat_map(|proof| proof.findings.iter()))
        .map(|finding| {
            let path = finding.path.as_deref().unwrap_or("/");
            let message = format!("{}: {}", finding.rule, finding.detail);
            if finding.blocking {
                Diagnostic::error(finding.rule.clone(), message, path, "keel")
            } else {
                Diagnostic::warning(finding.rule.clone(), message, path, "keel")
            }
        })
        .chain(report.exceptions.iter().map(|allowed| {
            Diagnostic::warning(
                "keel.allow.honoured",
                format!(
                    "keel.allow.honoured: {} excused at {}:{} until {}: {}",
                    allowed.rule, allowed.path, allowed.line, allowed.until, allowed.reason
                ),
                &allowed.path,
                "keel",
            )
        }))
        .collect();
    let refused = report.refused;
    let recommendation = if refused {
        serde_json::json!({
            "step": "implement",
            "head": head,
            "findingIds": report.findings.iter().filter(|finding| finding.blocking).map(|finding| finding.rule.clone()).collect::<std::collections::BTreeSet<_>>(),
            "paths": report.findings.iter().filter(|finding| finding.blocking).filter_map(|finding| finding.path.clone()).collect::<std::collections::BTreeSet<_>>(),
            "applied": false,
        })
    } else {
        serde_json::json!({"step": "review", "head": head, "findingIds": [], "paths": [], "applied": false})
    };
    let mut data = match serde_json::to_value(&report) {
        Ok(data) => data,
        Err(error) => return Outcome::internal(COMMAND, error.to_string()),
    };
    data["recommendation"] = recommendation;
    if let (Some(reason), Some(object)) = (skills_unobserved, data.as_object_mut()) {
        object.insert(
            "skillsObserver".into(),
            serde_json::json!({"state": "unobserved", "reason": reason}),
        );
    }
    if let Some(object) = data.as_object_mut() {
        object.insert("cardGuidance".into(), guidance);
    }
    if let (Some(proof), Some(object)) = (proof, data.as_object_mut()) {
        match serde_json::to_value(proof) {
            Ok(value) => {
                object.insert("testProof".into(), value);
            }
            Err(error) => return Outcome::internal(COMMAND, error.to_string()),
        }
    }
    let mut outcome = Outcome {
        output: CommandOutput {
            ok: !refused,
            command: COMMAND,
            data: Some(data),
            diagnostics,
        },
        exit_code: if refused { 2 } else { 0 },
    };
    if let Some(binding_path) = route_proposal {
        let Some(records) = records.as_ref() else {
            return input_error(
                "--route-proposal requires sealed execution records",
                "/routeProposal",
            );
        };
        match submit_route(binding_path, records, &head, &report.findings, refused) {
            Ok(recorded) => {
                if let Some(data) = outcome.output.data.as_mut() {
                    data["routeProposal"] = recorded;
                }
            }
            Err(error) => {
                outcome.output.ok = false;
                outcome.exit_code = 3;
                outcome.output.diagnostics.push(error);
            }
        }
    }
    outcome
}

fn submit_route(
    path: &Path,
    records: &JourneyRecords,
    head: &str,
    findings: &[Finding],
    refused: bool,
) -> Result<serde_json::Value, Diagnostic> {
    let invalid =
        |message: &str, pointer: &str| Diagnostic::error(INPUT_INVALID, message, pointer, "keel");
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|_| invalid("route binding cannot be read", "/routeProposal"))?
        .take(MAX_ROUTE_BINDING_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid("route binding cannot be read", "/routeProposal"))?;
    if bytes.len() as u64 > MAX_ROUTE_BINDING_BYTES {
        return Err(invalid("route binding exceeds 1 MiB", "/routeProposal"));
    }
    let binding: RouteBinding = serde_json::from_slice(&bytes)
        .map_err(|_| invalid("route binding is invalid", "/routeProposal"))?;
    if binding.expected_head != head || binding.expected_head.len() != 40 {
        return Err(invalid(
            "route binding head differs from checked commit",
            "/routeProposal/expectedHead",
        ));
    }
    if binding.execution != records.execution
        || binding.task.trim().is_empty()
        || binding.node.trim().is_empty()
    {
        return Err(invalid(
            "route binding identity differs from selected execution",
            "/routeProposal",
        ));
    }
    let store = super::event_store(&records.events)
        .map_err(|_| invalid("execution store cannot be read", "/events"))?;
    let (_, _, projection) = super::execution::load_projection(&store, Some(&records.execution))
        .map_err(|_| invalid("selected execution cannot be read", "/execution"))?;
    let known_node = projection.node_states.contains_key(&binding.node)
        || projection
            .declared_form
            .as_ref()
            .is_some_and(|form| form.node_ids.iter().any(|id| id.as_str() == binding.node));
    if !known_node {
        return Err(invalid(
            "route source node is not in the selected execution",
            "/routeProposal/node",
        ));
    }
    let draft = if refused {
        binding.implement_draft
    } else {
        binding.review_draft
    };
    let mut evidence = vec![
        format!("head:{head}"),
        format!("task:{}", binding.task),
        format!("node:{}", binding.node),
    ];
    for finding in findings {
        evidence.push(format!("finding:{}", finding.rule));
        if let Some(path) = &finding.path {
            evidence.push(format!("path:{path}"));
        }
    }
    let signal = serde_json::json!({
        "id": super::execution::idempotency_key("keel-route-signal").as_str(),
        "type": if refused { "keel.blocked" } else { "keel.passed" },
        "source": {"type": "node", "id": binding.node},
        "severity": if refused { "high" } else { "low" },
        "description": format!("Keel check verdict for task {} at {head}", binding.task),
        "evidence": evidence,
        "emittedAt": chrono::Utc::now().to_rfc3339(),
        "proposal": draft,
    });
    let keyring = super::execution::signal::SignalKeyring {
        directory: records.keyring.clone(),
        key_id: records.key_id.clone(),
    };
    super::execution::signal::execute(
        &records.events,
        Some(&records.execution),
        &serde_json::to_vec(&signal).expect("JSON value serializes"),
        None,
        super::execution::owner_actor(),
        super::execution::idempotency_key("keel-route-recorded"),
        Some(&keyring),
        &[],
    )
    .map_err(|failure| Diagnostic::error(failure.code, failure.message, failure.pointer, "keel"))
}

/// Advice about the card shape that fits this diff. It records an obligation, never proof that
/// the obligation has been fulfilled; only an explicitly supplied card can satisfy that fact.
fn card_guidance(
    changed: &[String],
    findings: &[Finding],
    journeys: &super::journeys::KeelJourneys,
    policy: &KeelPolicy,
) -> serde_json::Value {
    let Some(rules) = policy.plan.as_ref() else {
        return serde_json::json!({
            "kind": "unknown",
            "required": [],
            "fulfilled": false,
            "note": "Card guidance is unavailable because the shipped plan policy is missing."
        });
    };
    let mut by_name: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    for contract in &journeys.contracts {
        by_name
            .entry(journeys.name(&contract.contract_id).to_owned())
            .or_default()
            .extend(
                contract
                    .steps
                    .iter()
                    .filter_map(|step| step.screen.as_ref())
                    .flat_map(|screen| screen.scope_paths.iter().cloned()),
            );
    }
    let input = keel_plan::PlanInput {
        task_id: "keel-check".to_owned(),
        revision: String::new(),
        paths: changed.to_vec(),
        promise: String::new(),
        journeys: by_name.into_iter().collect(),
    };
    let planned = keel_plan::plan(&input, policy, rules);
    let invariant = findings
        .iter()
        .any(|finding| finding.rule.starts_with("keel.invariant."));
    let class = if invariant {
        keel_plan::TaskClass::Invariant
    } else if !changed.is_empty() && changed.iter().all(|path| keel_plan::is_prose(path)) {
        keel_plan::TaskClass::Docs
    } else {
        planned
            .classes
            .last()
            .copied()
            .unwrap_or(keel_plan::TaskClass::Docs)
    };
    let (kind, required) = if class >= keel_plan::TaskClass::Invariant {
        ("expanded", vec!["full_card", "defect_naming_proof", "jpd"])
    } else if class == keel_plan::TaskClass::Docs {
        ("summary_only", Vec::new())
    } else {
        let mut required = vec!["promise", "scope", "proof"];
        if class == keel_plan::TaskClass::UserVisible {
            required.push("journeys");
        }
        ("bounded_code", required)
    };
    serde_json::json!({
        "kind": kind,
        "required": required,
        "journeys": planned.journeys,
        "fulfilled": false,
        "note": "Guidance states obligations only; it does not confirm that a card or proof exists."
    })
}

/// A history pinned to the range head: the working tree may be checked out elsewhere.
struct AtHead {
    git: GitHistory,
    head: String,
}

impl ScopeHistory for AtHead {
    fn head(&self) -> Option<String> {
        Some(self.head.clone())
    }

    fn changed_since(&self, revision: &str, head: &str) -> ChangedSince {
        self.git.changed_since(revision, head)
    }
}

/// Spec #382 §3, advisory: every approved journey whose screen a changed path touches must be
/// named in the card's `journeys`; one `keel.journey.card_missing_journey` per journey that is not
/// (or per touched journey when there is no card), naming the touching path and step.
fn missing_journeys(
    journeys: &super::journeys::KeelJourneys,
    card: Option<&Card>,
    changed: &[String],
) -> Vec<Finding> {
    let mut named = std::collections::BTreeSet::new();
    journeys
        .contracts
        .iter()
        .filter_map(|contract| {
            let name = journeys.name(&contract.contract_id);
            if card.is_some_and(|card| {
                card.journeys
                    .iter()
                    .any(|id| id == name || id == &contract.contract_id)
            }) {
                return None;
            }
            contract.steps.iter().find_map(|step| {
                let screen = step.screen.as_ref()?;
                let path = changed.iter().find(|path| {
                    screen
                        .scope_paths
                        .iter()
                        .any(|scope| policy_keel::paths_touch(path, scope))
                })?;
                Some((name, Finding {
                    rule: "keel.journey.card_missing_journey".to_owned(),
                    path: Some(path.clone()),
                    detail: format!(
                        "{name}/{}: this change touches the screen; name `{name}` in the card's \
                         journeys and replay it at the head",
                        step.step_id
                    ),
                    blocking: false,
                }))
            })
        })
        // One finding per flow: its branch contracts share the name a card uses.
        .filter(|(name, _)| named.insert(*name))
        .map(|(_, finding)| finding)
        .collect()
}

/// #426: what the journey reader could not use, said rather than read as "no journey touched":
/// a draft flow whose screen a path touches (`keel.journey.flow_draft`) and a flow that does not
/// validate or project (`keel.journey.flow_invalid`).
fn journey_reader_findings(
    journeys: &super::journeys::KeelJourneys,
    paths: &[String],
) -> Vec<Finding> {
    let mut findings: Vec<Finding> = journeys
        .drafts
        .iter()
        .filter_map(|(flow, scopes)| {
            let path = paths.iter().find(|path| {
                scopes
                    .iter()
                    .any(|scope| policy_keel::paths_touch(path, scope))
            })?;
            Some(Finding {
                rule: "keel.journey.flow_draft".to_owned(),
                path: Some(path.clone()),
                detail: format!(
                    "{flow}: journey exists, not yet approved by the owner; this change touches \
                     its screen, and it proves nothing until `graphhelm journey approve {flow}`"
                ),
                blocking: false,
            })
        })
        .collect();
    findings.extend(journeys.invalid.iter().map(|(file, reason)| Finding {
        rule: "keel.journey.flow_invalid".to_owned(),
        path: Some(format!(".graphhelm/journeys/{file}")),
        detail: format!("{file}: {reason}; its journeys are not read"),
        blocking: false,
    }));
    findings
}

/// The steps of flow `<id>.journey.yaml` that a recorded drift touches: the `from` and `to`
/// screens of every edge a `drift` entry names. Empty when there is no flow or it does not parse.
fn drifted_steps(repo: &Path, id: &str) -> Vec<(String, String)> {
    let file = repo
        .join(".graphhelm")
        .join("journeys")
        .join(format!("{id}.journey.yaml"));
    let Ok(text) = std::fs::read_to_string(file) else {
        return Vec::new();
    };
    let Ok(flow) = serde_yaml_ng::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    let empty = Vec::new();
    let edges = flow["edges"].as_array().unwrap_or(&empty);
    flow["drift"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .filter_map(|drift| {
            let edge_id = drift["edge"].as_str()?;
            let edge = edges.iter().find(|edge| edge["id"] == edge_id)?;
            let code = drift["code"].as_str().unwrap_or("drift");
            Some(
                [edge["from"].as_str(), edge["to"].as_str()]
                    .into_iter()
                    .flatten()
                    .map(move |step| (step.to_owned(), format!("{code} on edge {edge_id}"))),
            )
        })
        .flatten()
        .collect()
}

/// Spec §6.3, advisory: the card's journeys folded at the range head; one warning per touched
/// screen whose newest capture is not fresh there, and one per contract that cannot be read.
/// Since 1.4.0 (#382) also one `keel.journey.replay_not_green` per step a changed path touches
/// that has no capture taken at the head, or that a recorded drift of its flow touches.
fn journey_findings(
    repo: &Path,
    head: &str,
    card: &Card,
    journeys: &super::journeys::KeelJourneys,
    records: Option<&JourneyRecords>,
    changed: &[String],
) -> Result<Vec<Finding>, Box<Outcome>> {
    let object = format!("{head}^{{commit}}");
    let head_sha = match graphhelm_process::command("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "--verify", "--quiet", &object])
        .output()
    {
        Ok(output) if output.status.success() => {
            String::from_utf8_lossy(&output.stdout).trim().to_owned()
        }
        Ok(_) => {
            return Err(Box::new(input_error(
                format!("git rev-parse {head} did not name a commit"),
                "/diff",
            )));
        }
        Err(error) => {
            return Err(Box::new(input_error(
                format!("git did not start: {error}"),
                "/repo",
            )));
        }
    };
    let mut findings = Vec::new();
    let mut contracts = Vec::new();
    for id in &card.journeys {
        // A card names a flow (#425): every contract it projects, branches included.
        let known: Vec<_> = journeys
            .contracts
            .iter()
            .filter(|c| journeys.name(&c.contract_id) == id || &c.contract_id == id)
            .collect();
        let reason = match known.as_slice() {
            _ if !valid_journey_id(id) => "invalid_journey_id",
            [_, ..] => {
                contracts.extend(known.into_iter().cloned());
                continue;
            }
            [] if journeys.drafts.iter().any(|(flow, _)| flow == id) => {
                "a draft flow; approve it before it can prove a change"
            }
            [] => "no approved flow or contract has this id",
        };
        findings.push(Finding {
            rule: "keel.journey.contract_unreadable".to_owned(),
            path: None,
            detail: format!("{id}: {reason}"),
            blocking: false,
        });
    }
    let (captures, transitions) = match records {
        Some(records) => {
            let keyring = super::execution::signal::SignalKeyring {
                directory: records.keyring.clone(),
                key_id: records.key_id.clone(),
            };
            match super::journeys::records(&records.events, &records.execution, &keyring) {
                Ok(read) => (read.captures, read.transitions),
                Err(failure) => return Err(Box::new(failure.into_outcome(COMMAND))),
            }
        }
        None => (Vec::new(), Vec::new()),
    };
    let history = AtHead {
        git: GitHistory::new(repo),
        head: head_sha.clone(),
    };
    let view = fold_journeys(&contracts, &captures, &transitions, &history);
    let mut screens = Vec::new();
    for journey in view.journeys {
        let drifted = drifted_steps(repo, journeys.name(&journey.contract_id));
        for step in journey.steps {
            let Some(screen) = step.screen else {
                continue;
            };
            let touching = changed.iter().find(|path| {
                screen
                    .scope_paths
                    .iter()
                    .any(|scope| policy_keel::paths_touch(path, scope))
            });
            if let Some(path) = touching {
                let at_head = step
                    .capture
                    .as_ref()
                    .is_some_and(|capture| capture.revision == head_sha && !capture.dirty);
                let mut reasons: Vec<String> = drifted
                    .iter()
                    .filter(|(drifted_step, _)| *drifted_step == step.step_id)
                    .map(|(_, reason)| reason.clone())
                    .collect();
                if !at_head {
                    reasons.insert(0, "no clean capture taken at the head".to_owned());
                }
                if !reasons.is_empty() {
                    findings.push(Finding {
                        rule: "keel.journey.replay_not_green".to_owned(),
                        path: Some(path.clone()),
                        detail: format!(
                            "{}/{}: {}; run `graphhelm journey replay` at the head",
                            journey.contract_id,
                            step.step_id,
                            reasons.join("; ")
                        ),
                        blocking: false,
                    });
                }
            }
            let not_fresh = match step.capture {
                None => Some(if records.is_some() {
                    "no capture of this step was read".to_owned()
                } else {
                    "no capture of this step was read (pass --events, --execution, --keyring \
                     and --key-id to read the run's captures)"
                        .to_owned()
                }),
                Some(capture) => match capture.freshness {
                    Freshness::Fresh => None,
                    Freshness::Stale => Some(format!(
                        "code changed after the capture at {}: {}",
                        &capture.revision[..8.min(capture.revision.len())],
                        capture.changed_files.join(", ")
                    )),
                    Freshness::Unknown => Some(format!(
                        "freshness unknown ({})",
                        match capture.unknown_cause {
                            Some(UnknownCause::Dirty) => "taken from uncommitted code",
                            Some(UnknownCause::NoScopePaths) => "screen has no scope paths",
                            Some(UnknownCause::RevisionMissing) => {
                                "revision not in the repository"
                            }
                            Some(UnknownCause::NoGit) | None => "no git history",
                        }
                    )),
                },
            };
            screens.push(JourneyScreen {
                contract_id: journey.contract_id.clone(),
                step_id: step.step_id,
                scope_paths: screen.scope_paths,
                not_fresh,
            });
        }
    }
    findings.extend(policy_keel::check_journeys(&card.scope_paths, &screens));
    Ok(findings)
}

/// Reads a file of at most `MAX_CARD_READ_BYTES`; a failure is an input error naming `what`.
fn read_bounded(path: &Path, what: &str) -> Result<Vec<u8>, Box<Outcome>> {
    let pointer = format!("/{what}");
    let metadata = std::fs::metadata(path)
        .map_err(|error| Box::new(input_error(format!("{what} unreadable: {error}"), &pointer)))?;
    if metadata.len() > MAX_CARD_READ_BYTES {
        return Err(Box::new(input_error(
            format!("{what} is {} bytes; not read", metadata.len()),
            &pointer,
        )));
    }
    std::fs::read(path)
        .map_err(|error| Box::new(input_error(format!("{what} unreadable: {error}"), &pointer)))
}

fn read_card(path: &Path) -> Result<(Card, u64), Box<Outcome>> {
    let bytes = read_bounded(path, "card")?;
    let is_markdown = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"));
    let (value, bytes) = if is_markdown {
        let value = card_from_markdown(&String::from_utf8_lossy(&bytes)).map_err(|message| {
            Box::new(Outcome::application(
                COMMAND,
                Diagnostic::error("keel.card.list_unreadable", message, "/card", "keel"),
            ))
        })?;
        let missing: Vec<&str> = ["promise", "scopePaths", "proof"]
            .into_iter()
            .filter(|key| value.get(key).is_none())
            .collect();
        if !missing.is_empty() {
            return Err(Box::new(input_error(
                format!(
                    "markdown card lacks {}; write `Promise:`, `Scope:` and `Proof:` lines",
                    missing.join(", ")
                ),
                "/card",
            )));
        }
        let json = serde_json::to_vec(&value).unwrap_or_default();
        (value, json)
    } else {
        let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|error| {
            Box::new(input_error(
                format!("card is not valid JSON: {error}"),
                "/card",
            ))
        })?;
        (value, bytes)
    };
    let schema: &serde_json::Value = CARD_SCHEMA.as_ref().map_err(|error| {
        Box::new(Outcome::internal(
            COMMAND,
            format!("shipped keel-card.schema.json unreadable: {error}"),
        ))
    })?;
    let diagnostics = graphhelm_schema::validate_inline_value(schema, &value, "keel-card")
        .map_err(|error| {
            Box::new(input_error(
                format!("card schema validation failed: {error}"),
                "/card",
            ))
        })?;
    if let Some(diagnostic) = diagnostics.into_iter().next() {
        return Err(Box::new(Outcome::application(COMMAND, diagnostic)));
    }
    let card: Card = serde_json::from_value(value).map_err(|error| {
        Box::new(input_error(
            format!("card is not a keel card (keel-card.schema.json): {error}"),
            "/card",
        ))
    })?;
    Ok((card, bytes.len() as u64))
}

/// Reads a card written as prose in a PR body (`.md`): the lines `Promise:`, `Scope:`, `Proof:`
/// and optionally `Exported:`, each possibly a list item or bold. List fields take the items
/// `list_items` reads; `Proof` drops one pair of backticks. A field that is missing stays missing,
/// so the schema names it; a list line that cannot be read comes back as the refusal message.
fn card_from_markdown(text: &str) -> Result<serde_json::Value, String> {
    let mut unreadable: Option<String> = None;
    let mut card = serde_json::Map::new();
    let mut active_list: Option<(&'static str, Vec<String>)> = None;
    for line in text.lines() {
        let line = line
            .trim()
            .trim_start_matches(['-', '*', '+', ' '])
            .replace("**", "");
        let Some((label, rest)) = line.split_once(':') else {
            if let Some((_, items)) = active_list.as_mut() {
                let item = line.trim();
                if let Some(path) = item
                    .strip_prefix('`')
                    .and_then(|value| value.strip_suffix('`'))
                    .filter(|path| !path.is_empty())
                {
                    items.push(path.to_owned());
                }
            }
            continue;
        };
        if let Some((key, items)) = active_list.take() {
            card.entry(key)
                .or_insert_with(|| serde_json::Value::from(items));
        }
        let rest = rest.trim();
        let mut list = || match list_items(rest) {
            Ok(items) => serde_json::Value::from(items),
            Err(reason) => {
                unreadable.get_or_insert(format!(
                    "`{}:` line cannot be read as a list ({reason}); write the items as a comma-separated list of paths, with notes after a `(`",
                    label.trim()
                ));
                serde_json::Value::Null
            }
        };
        let (key, value) = match label.trim().to_ascii_lowercase().as_str() {
            "promise" => ("promise", serde_json::Value::from(rest)),
            "scope" | "scope paths" | "paths" => ("scopePaths", list()),
            "proof" => (
                "proof",
                serde_json::Value::from(
                    rest.strip_prefix('`')
                        .and_then(|r| r.strip_suffix('`'))
                        .unwrap_or(rest),
                ),
            ),
            "exported" | "exported symbols" => ("exportedSymbols", list()),
            "journeys" => ("journeys", list()),
            _ => continue,
        };
        if matches!(key, "scopePaths" | "exportedSymbols" | "journeys") && rest.is_empty() {
            active_list = Some((key, Vec::new()));
            continue;
        }
        card.entry(key).or_insert(value);
    }
    if let Some((key, items)) = active_list {
        card.entry(key)
            .or_insert_with(|| serde_json::Value::from(items));
    }
    match unreadable {
        Some(message) => Err(message),
        None => Ok(serde_json::Value::Object(card)),
    }
}

/// The items a list line declares: comma-separated at the top level, each plain or backticked.
/// Text inside parentheses is a note and declares nothing, even when it holds backticks; one
/// trailing `.` ends the sentence. A plain item with whitespace in it is prose, so the line is
/// refused rather than guessed at.
fn list_items(line: &str) -> Result<Vec<String>, &'static str> {
    let mut items = Vec::new();
    let mut current = String::new();
    let (mut depth, mut glued, mut ticked) = (0usize, 0usize, false);
    for ch in line.chars() {
        match ch {
            '`' => {
                ticked = !ticked;
                if depth == 0 {
                    current.push(ch);
                }
            }
            // A `(` inside a word (`app/(group)/page.tsx`) is part of the path, not a note.
            '(' if !ticked && depth == 0 && !current.is_empty() && !current.ends_with(' ') => {
                glued += 1;
                current.push(ch);
            }
            ')' if !ticked && depth == 0 && glued > 0 => {
                glued -= 1;
                current.push(ch);
            }
            '(' if !ticked => depth += 1,
            ')' if !ticked => depth = depth.checked_sub(1).ok_or("unbalanced `)`")?,
            ',' if !ticked && depth == 0 => items.push(std::mem::take(&mut current)),
            _ if depth == 0 => current.push(ch),
            _ => {}
        }
    }
    if ticked || depth != 0 {
        return Err("unbalanced backtick or parenthesis");
    }
    items.push(current);
    let mut declared = Vec::new();
    for item in items {
        let item = item.trim();
        let item = item.strip_suffix('.').unwrap_or(item).trim_end();
        // A segment made only of backtick spans and whitespace (`a` `b`) declares each span.
        let pieces: Vec<&str> = item.split('`').collect();
        if pieces.len() >= 3
            && pieces.len() % 2 == 1
            && pieces.iter().step_by(2).all(|gap| gap.trim().is_empty())
            && pieces
                .iter()
                .skip(1)
                .step_by(2)
                .all(|span| !span.is_empty())
        {
            declared.extend(
                pieces
                    .iter()
                    .skip(1)
                    .step_by(2)
                    .map(|span| (*span).to_owned()),
            );
            continue;
        }
        if item.is_empty() {
            continue;
        }
        if item.contains(char::is_whitespace) || item.contains('`') {
            return Err("an item holds prose");
        }
        declared.push(item.to_owned());
    }
    Ok(declared)
}

/// The `keel.plan` signal kind and its description protocol (#382 phase B).
pub(crate) const PLAN_KIND: &str = "keel.plan";
const PLAN_COMMAND: &str = "keel.plan";

/// The repository's HEAD commit, or an empty revision outside git.
fn head_of(repo: &Path) -> String {
    graphhelm_process::command("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .unwrap_or_default()
}

/// The plan a task's paths get under the shipped policy, as JSON (`graphhelm-task-plan-v1`), with
/// what the journey reader could not use (#426), which travels as warnings beside the plan.
pub(crate) fn plan_value(
    repo: &Path,
    task: &str,
    paths: &[String],
    promise: &str,
    judge: Option<(&dyn graphhelm_architect::JudgeModel, &str)>,
) -> Result<(serde_json::Value, Vec<Finding>), Outcome> {
    if !valid_journey_id(task) {
        return Err(input_error(
            "--task must match ^[a-z0-9][a-z0-9._-]{0,127}$ without `..`",
            "/task",
        ));
    }
    if let Some(bad) = paths.iter().position(|path| {
        path.is_empty()
            || path.starts_with('/')
            || path.contains('\\')
            || path.split('/').any(|part| part == "..")
    }) {
        return Err(input_error(
            "paths are repository-relative, forward slashes, without `..`",
            &format!("/paths/{bad}"),
        ));
    }
    let policy: &KeelPolicy = POLICY.as_ref().map_err(|error| {
        Outcome::internal(
            PLAN_COMMAND,
            format!("shipped keel.yaml unreadable: {error}"),
        )
    })?;
    let Some(rules) = policy.plan.clone() else {
        return Err(Outcome::internal(
            PLAN_COMMAND,
            "shipped keel.yaml has no plan section",
        ));
    };
    let read = super::journeys::keel_journeys(repo);
    let mut warnings = journey_reader_findings(&read, paths);
    // #426: the plan decides the proof type, so it says when no journey could ever be the proof.
    // `keel check` does not repeat it on every diff of a project that has no journeys.
    if read.is_empty() {
        warnings.push(Finding {
            rule: "keel.journey.none".to_owned(),
            path: None,
            detail: "no journey flow (`.graphhelm/journeys/*.journey.yaml`) and no contract: \
                     no user-visible change here can be proven by a journey"
                .to_owned(),
            blocking: false,
        });
    }
    // #425: one entry per flow (its branch contracts' screens merged), so every `journey replay`
    // step the plan prints names something replay accepts.
    let mut by_name: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    for contract in &read.contracts {
        by_name
            .entry(read.name(&contract.contract_id).to_owned())
            .or_default()
            .extend(
                contract
                    .steps
                    .iter()
                    .filter_map(|step| step.screen.as_ref())
                    .flat_map(|screen| screen.scope_paths.iter().cloned()),
            );
    }
    let journeys = by_name.into_iter().collect();
    let input = keel_plan::PlanInput {
        task_id: task.to_owned(),
        revision: head_of(repo),
        paths: paths.to_vec(),
        promise: promise.to_owned(),
        journeys,
    };
    let mut planned = keel_plan::plan(&input, policy, &rules);
    if let Some((judge, route)) = judge {
        planned = ask_jev(planned, promise, judge, route, &rules);
    }
    serde_json::to_value(planned)
        .map(|value| (value, warnings))
        .map_err(|error| Outcome::internal(PLAN_COMMAND, error.to_string()))
}

/// Spec #382 §6 (B2): only when the rules were ambiguous (`fallback_strict`), ask Jev the closed
/// question `task_class` with the paths, the promise and the class the paths alone give. An answer
/// at or above `jevThresholdPercent` decides (`decidedBy: jev`), never below the paths' own class;
/// a lower answer or a judge failure keeps `fallback_strict`. Either way `jev` records the route,
/// the request digest (the key a recorded fixture is looked up under) and what Jev said.
fn ask_jev(
    planned: keel_plan::TaskPlan,
    promise: &str,
    judge: &dyn graphhelm_architect::JudgeModel,
    route: &str,
    rules: &keel_plan::PlanRules,
) -> keel_plan::TaskPlan {
    use graphhelm_gateway::judgment::{Answer, JEV_LATEST, JudgeRequest, Question, request_sha256};
    use keel_plan::TaskClass;
    if planned.decided_by != "fallback_strict" {
        return planned;
    }
    let floor = keel_plan::rules_class(&planned);
    let criteria = [
        (
            "docs",
            "only documentation or inert configuration; nothing executes it",
        ),
        (
            "code",
            "source code with no screen of a journey and no invariant class",
        ),
        (
            "user_visible",
            "changes what a user sees or does on a screen",
        ),
        (
            "invariant",
            "security or permissions, persistence or journal integrity, concurrency, destructive \
             operations, or wire compatibility",
        ),
    ]
    .into_iter()
    .map(|(class, rubric)| (class.to_owned(), Some(rubric.to_owned())))
    .collect();
    let request = JudgeRequest {
        state: serde_json::json!({
            "paths": planned.paths,
            "promise": promise,
            "rulesClass": floor,
        }),
        model: JEV_LATEST.to_owned(),
        questions: [(
            "task_class".to_owned(),
            Question::Choice {
                instructions: "Which class does this task belong to, judged by what its promise \
                               and paths can break?"
                    .to_owned(),
                criteria,
            },
        )]
        .into_iter()
        .collect(),
    };
    let digest = request_sha256(&request);
    let mut record = serde_json::json!({"route": route, "requestSha256": digest});
    let answer = match judge.judge(&request) {
        Ok(reply) => match reply.answers.get("task_class") {
            Some(Answer::Choice {
                choice, confidence, ..
            }) => Some((choice.clone(), *confidence)),
            _ => None,
        },
        Err(refusal) => {
            record["error"] = refusal.to_string().into();
            None
        }
    };
    let Some((choice, confidence)) = answer else {
        return keel_plan::decide(
            &planned,
            TaskClass::Invariant,
            "fallback_strict",
            Some(record),
            rules,
        );
    };
    record["questions"] =
        serde_json::json!({"task_class": {"answer": choice, "probability": confidence}});
    let class = match choice.as_str() {
        "docs" => Some(TaskClass::Docs),
        "code" => Some(TaskClass::Code),
        "user_visible" => Some(TaskClass::UserVisible),
        "invariant" => Some(TaskClass::Invariant),
        _ => None,
    };
    let threshold = f64::from(rules.jev_threshold_percent) / 100.0;
    match class {
        Some(class) if confidence >= threshold => {
            // Review of #406: Jev chooses among the strict classes, never below the floor the
            // paths set. A path that is not plain prose cannot become docs with proof `none`.
            let floor = if planned.paths.iter().any(|path| !keel_plan::is_prose(path)) {
                floor.max(TaskClass::Code)
            } else {
                floor
            };
            let decided = class.max(floor);
            if decided != class {
                record["clamp"] = serde_json::json!({"from": choice, "to": decided});
            }
            keel_plan::decide(&planned, decided, "jev", Some(record), rules)
        }
        _ => keel_plan::decide(
            &planned,
            TaskClass::Invariant,
            "fallback_strict",
            Some(record),
            rules,
        ),
    }
}

/// `graphhelm keel plan`: print the plan; with records, also record it as one `keel.plan` signal.
pub fn plan(
    repo: &Path,
    task: &str,
    paths: &[String],
    promise: &str,
    records: Option<JourneyRecords>,
    judge: Option<(&dyn graphhelm_architect::JudgeModel, &str)>,
) -> Outcome {
    let (value, findings) = match plan_value(repo, task, paths, promise, judge) {
        Ok(planned) => planned,
        Err(outcome) => return outcome,
    };
    let warnings: Vec<Diagnostic> = findings
        .iter()
        .map(|finding| {
            Diagnostic::warning(
                finding.rule.clone(),
                format!("{}: {}", finding.rule, finding.detail),
                finding.path.as_deref().unwrap_or("/"),
                "keel",
            )
        })
        .collect();
    let Some(records) = records else {
        return Outcome::success(PLAN_COMMAND, serde_json::json!({"plan": value}))
            .with_warnings(warnings);
    };
    let signal = serde_json::json!({
        "id": super::execution::idempotency_key("keel-plan").as_str(),
        "type": PLAN_KIND,
        "source": {"type": "test", "id": "keel-planner"},
        "severity": "low",
        "description": value.to_string(),
        "evidence": [format!("graphhelm keel plan --task {task}")],
        "emittedAt": chrono::Utc::now().to_rfc3339(),
    });
    let keyring = super::execution::signal::SignalKeyring {
        directory: records.keyring.clone(),
        key_id: records.key_id.clone(),
    };
    match super::execution::signal::execute(
        &records.events,
        Some(&records.execution),
        &serde_json::to_vec(&signal).expect("a JSON value serializes"),
        None,
        super::execution::owner_actor(),
        super::execution::idempotency_key("keel-plan-recorded"),
        Some(&keyring),
        &[],
    ) {
        Ok(recorded) => Outcome::success(
            PLAN_COMMAND,
            serde_json::json!({"plan": value, "recorded": recorded}),
        )
        .with_warnings(warnings),
        Err(failure) => failure.into_outcome(PLAN_COMMAND),
    }
}

/// `graphhelm keel plan`, with the recorded Jev `--judge-fixture` names when one is given.
pub fn plan_with_fixture(
    repo: &Path,
    task: &str,
    paths: &[String],
    promise: &str,
    records: Option<JourneyRecords>,
    judge_fixture: Option<&Path>,
) -> Outcome {
    let judge = match judge_fixture.map(graphhelm_architect::RecordedJudgeModel::from_file) {
        None => None,
        Some(Ok(judge)) => Some(judge),
        Some(Err(refusal)) => return input_error(refusal.to_string(), "/judgeFixture"),
    };
    plan(
        repo,
        task,
        paths,
        promise,
        records,
        judge
            .as_ref()
            .map(|judge| (judge as &dyn graphhelm_architect::JudgeModel, "fixture")),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Stdio;
    use std::thread;

    /// #2918: the verdict word opens a comment line, bare or bold, and ends at whitespace of any
    /// kind, `:`, `|` or `*`; the bold marker is stripped once; a longer word is no verdict.
    #[test]
    fn a_comment_verdict_is_the_word_that_opens_a_line() {
        let read = |body: &str| comment_verdict(body).map(Verdict::as_str);
        assert_eq!(read("**BLOCK**"), Some("BLOCK"));
        assert_eq!(read("  APPROVE: fine"), Some("APPROVE"));
        assert_eq!(
            read("APPROVE-WITH-RISK | one risk"),
            Some("APPROVE-WITH-RISK")
        );
        assert_eq!(read("text\nBLOCK"), Some("BLOCK"));
        assert_eq!(read("APPROVE\u{a0}rest"), Some("APPROVE"));
        assert_eq!(read("APPROVE-X"), None);
        assert_eq!(read("BLOCKED"), None);
        assert_eq!(read("approve"), None);
        assert_eq!(read("****BLOCK"), None);
        assert_eq!(read(""), None);
    }

    /// #3023: a list line declares its items and nothing from the prose after them.
    #[test]
    fn a_markdown_scope_line_declares_only_its_items() {
        let scope = |line: &str| {
            card_from_markdown(&format!("Promise: p\n{line}\nProof: `t`")).map(|card| {
                card["scopePaths"]
                    .as_array()
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|i| i.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_else(Vec::<String>::new)
            })
        };
        let three = vec!["src/a.ts", "test/a.test.ts", "cards/issue-1.json"];
        assert_eq!(
            scope("Scope: src/a.ts, test/a.test.ts, cards/issue-1.json (without `other.ts`).")
                .unwrap(),
            three
        );
        assert_eq!(
            scope("Scope: src/a.ts, test/a.test.ts, cards/issue-1.json (does not touch src/other.ts, from #12)").unwrap(),
            three
        );
        assert_eq!(
            scope("Scope: `src/a.ts`, `test/a.test.ts`, `cards/issue-1.json`").unwrap(),
            three
        );
        assert_eq!(
            scope("Scope: src/a.ts, test/a.test.ts, cards/issue-1.json").unwrap(),
            three
        );
        assert_eq!(
            scope("Scope:\n- `src/a.ts`\n- `test/a.test.ts`\n- `cards/issue-1.json`").unwrap(),
            three
        );
        assert_eq!(
            scope("Scope: `src/a.ts` `test/a.test.ts`, app/(group)/page.tsx (a note)").unwrap(),
            vec!["src/a.ts", "test/a.test.ts", "app/(group)/page.tsx"]
        );
        let refused = scope("Scope: src/a.ts, test/a.test.ts. The rest is untouched").unwrap_err();
        assert!(refused.contains("Scope:"), "{refused}");
        assert!(scope("Scope: src/a.ts (unclosed").is_err());
    }

    const KEEL_POLICY_SCHEMA: &str = include_str!(
        "../../../../extensions/builtin/graphhelm-development-contracts/schemas/keel-policy.schema.json"
    );

    /// #1278: the shipped `keel.yaml` is valid against `keel-policy.schema.json`, and the parse the
    /// commands share (`POLICY`) accepts it. A rule edited into the YAML that the schema does not
    /// describe (or a field removed that it requires) fails here, not at a user's first check.
    #[test]
    fn shipped_keel_policy_is_valid_against_its_schema() {
        let schema: serde_json::Value =
            serde_json::from_str(KEEL_POLICY_SCHEMA).expect("keel-policy.schema.json parses");
        let policy: serde_json::Value =
            serde_yaml_ng::from_str(KEEL_POLICY).expect("keel.yaml parses as YAML");
        let diagnostics = graphhelm_schema::validate_inline_value(&schema, &policy, "keel-policy")
            .expect("the validator runs");
        assert!(
            diagnostics.is_empty(),
            "keel.yaml breaks keel-policy.schema.json: {diagnostics:?}"
        );
        assert!(
            POLICY.is_ok(),
            "the shared policy parse refuses keel.yaml: {:?}",
            POLICY.as_ref().err()
        );
        assert!(
            CARD_SCHEMA.is_ok(),
            "the shared card schema parse fails: {:?}",
            CARD_SCHEMA.as_ref().err()
        );
    }

    const HOLDER_TEST: &str =
        "commands::keel::tests::bounded_proof_kills_a_descendant_that_holds_an_output_pipe";

    /// What one run of the pipe-holder arrangement showed.
    #[derive(Debug, PartialEq)]
    enum HolderRun {
        /// The holder was up, `run_bounded` hit its deadline, and the holder's connection closed.
        Killed,
        /// The deadline came before the holder had reported ready. That is the ARRANGEMENT being
        /// slower than the bound, and says nothing about `run_bounded`.
        NotReady,
    }

    /// Runs the wrapper under `run_bounded(bound)`. The wrapper spawns a descendant (the holder)
    /// that keeps the wrapper's output pipe, waits `holder_delay`, connects here, writes one
    /// byte and stays alive. The observer reads that byte while the holder lives, because on
    /// Windows the reset that follows `TerminateProcess` discards bytes not yet read.
    fn run_pipe_holder(bound: Duration, holder_delay: Duration) -> HolderRun {
        use std::io::Read;
        use std::net::TcpListener;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        enum Observed {
            NeverConnected,
            DiedBeforeReady,
            Ready(std::io::Result<usize>),
        }

        // Native wrappers avoid cold PowerShell startup inside the execution bound. The socket
        // retains readiness followed by EOF even when this observer is scheduled after cleanup;
        // sampling a PID file before the kill lost that evidence under competing suite load.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let killed = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&killed);
        let (observed, observation) = std::sync::mpsc::channel();
        thread::spawn(move || {
            let mut connection = loop {
                match listener.accept() {
                    Ok((connection, _)) => break connection,
                    // Checked only after an empty accept: a holder that connected before the
                    // kill is in the queue and is still taken.
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        if stop.load(Ordering::SeqCst) {
                            let _ = observed.send(Observed::NeverConnected);
                            return;
                        }
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(error) => panic!("the holder listener failed: {error}"),
                }
            };
            connection.set_nonblocking(false).unwrap();
            connection
                .set_read_timeout(Some(crate::test_time::scaled(Duration::from_secs(5))))
                .unwrap();
            let mut ready = [0];
            if connection.read_exact(&mut ready).is_err() || ready != [1] {
                let _ = observed.send(Observed::DiedBeforeReady);
                return;
            }
            let closed = connection.read(&mut [0]).or_else(|error| {
                // TerminateProcess closes a Windows socket with a reset rather than EOF.
                if error.kind() == std::io::ErrorKind::ConnectionReset {
                    Ok(0)
                } else {
                    Err(error)
                }
            });
            let _ = observed.send(Observed::Ready(closed));
        });
        let mut command = graphhelm_process::command(std::env::current_exe().unwrap());
        command
            .args(["--exact", HOLDER_TEST, "--nocapture"])
            .env("GRAPHHELM_TEST_HOLDER_ADDRESS", address.to_string())
            .env(
                "GRAPHHELM_TEST_HOLDER_DELAY_MS",
                holder_delay.as_millis().to_string(),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let started = std::time::Instant::now();
        let result = graphhelm_process_tree::run_bounded(command, bound).unwrap();
        assert!(result.is_none(), "inherited pipe bypassed the deadline");
        let elapsed = started.elapsed();
        assert!(
            elapsed >= bound,
            "run_bounded reported its deadline after {elapsed:?}, before the {bound:?} it was given"
        );
        // The tree is dead: a holder that had not connected by now never will.
        killed.store(true, Ordering::SeqCst);
        // A hang catcher on the observer thread itself, past its own read bound.
        match observation
            .recv_timeout(crate::test_time::scaled(Duration::from_secs(10)))
            .expect("the observer thread must report within its own read bound")
        {
            Observed::NeverConnected | Observed::DiedBeforeReady => HolderRun::NotReady,
            Observed::Ready(closed) => {
                assert_eq!(
                    closed
                        .expect("the descendant connection must close after process-tree cleanup"),
                    0,
                    "the real pipe holder must exit during bounded cleanup"
                );
                HolderRun::Killed
            }
        }
    }

    /// The property, with the arrangement's own slowness taken out of the verdict (#549): the
    /// bound under test is also the time a re-executed test binary has to start, spawn a second
    /// one and connect. Measured on this machine: 140 to 160 ms alone, up to 1.2 s inside this
    /// test binary's own parallel run, and past 2 s on a starved one, where the cell reported a
    /// bare `Timeout` for a kill that had worked. A run whose holder was not ready is tried again
    /// with the next, longer bound; only "never ready at any bound" is a failure, and it names
    /// the harness.
    fn pipe_holder_is_killed(bounds: &[Duration], holder_delay: Duration) {
        for bound in bounds {
            match run_pipe_holder(*bound, holder_delay) {
                HolderRun::Killed => return,
                HolderRun::NotReady => {}
            }
        }
        panic!(
            "HARNESS-BROKE: the pipe holder was never ready before the bound, up to {:?} \
             (holder delay {holder_delay:?}). The arrangement or the machine, not `run_bounded`: \
             every run still hit its deadline and returned (#549)",
            bounds.last()
        );
    }

    #[test]
    fn bounded_proof_kills_a_descendant_that_holds_an_output_pipe() {
        use std::io::{Read, Write};
        use std::net::TcpStream;

        if let Ok(address) = std::env::var("GRAPHHELM_TEST_HOLDER_ADDRESS") {
            if std::env::var_os("GRAPHHELM_TEST_PIPE_HOLDER").is_some() {
                let delay = std::env::var("GRAPHHELM_TEST_HOLDER_DELAY_MS")
                    .ok()
                    .and_then(|text| text.parse().ok())
                    .unwrap_or(0);
                thread::sleep(Duration::from_millis(delay));
                let mut connection = TcpStream::connect(address).unwrap();
                connection.write_all(&[1]).unwrap();
                connection
                    .set_read_timeout(Some(Duration::from_secs(30)))
                    .unwrap();
                // Keep this descendant and its inherited stdout alive until tree cleanup.
                let _ = connection.read(&mut [0]);
            } else {
                let mut command = graphhelm_process::command(std::env::current_exe().unwrap());
                command
                    .args(["--exact", HOLDER_TEST, "--nocapture"])
                    .env("GRAPHHELM_TEST_PIPE_HOLDER", "1");
                // The wrapper must exit first; the outer observer owns descendant cleanup.
                #[allow(clippy::zombie_processes)]
                let _descendant = command.spawn().unwrap();
            }
            return;
        }

        let bounds =
            [2, 6, 18].map(|seconds| crate::test_time::scaled(Duration::from_secs(seconds)));
        pipe_holder_is_killed(&bounds, Duration::ZERO);
    }

    /// #549: the arrangement being late must not read as `run_bounded` failing. Staged, not hoped
    /// for: the holder waits one second before it connects, and the first bound is 300 ms. The
    /// control line proves that bound really is too short here (so the cell cannot pass by the
    /// holder happening to be early); the second call must then succeed at the longer bound.
    /// Defect named: a late holder reported as a failed kill. Cost: about four seconds, three
    /// short child processes; longer only on a machine too starved for the three-second bound.
    #[test]
    fn a_pipe_holder_that_is_late_for_one_bound_is_tried_at_the_next() {
        let late = Duration::from_secs(1);
        let short = Duration::from_millis(300);
        assert_eq!(
            run_pipe_holder(short, late),
            HolderRun::NotReady,
            "ARRANGEMENT: a holder that waits {late:?} cannot be ready within {short:?}"
        );
        // The later bounds escalate like the real cell's: this cell must not become the next one
        // that reports a slow machine. On one CPU the holder took more than three seconds.
        let later =
            [3, 9, 27].map(|seconds| crate::test_time::scaled(Duration::from_secs(seconds)));
        pipe_holder_is_killed(&[short, later[0], later[1], later[2]], late);
    }
}
