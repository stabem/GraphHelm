//! The records a journey approval needs beside the preview (two challenges and one red sabotage
//! run of the exact flow content), and the gate that reads them: no model or network. To word a
//! missing sabotage it may run one `git cat-file` of the committed launcher (see `gate`).
//!
//! Limit: a challenger's name is whatever the caller says it is, and a process that can write the
//! project's events store can write any record. This keeps honest agents honest; it is not an
//! identity proof.

use std::collections::BTreeSet;
use std::path::Path;

use graphhelm_protocols::{ActorId, EventKind, PersistedActor, PersistedActorType};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::journey_owner::{self, CHECKED_MAX};
use crate::args::{ChallengeOutcome, JourneyChallengeArgs};
use crate::output::Outcome;

/// The signal kind of one session's challenge of a flow's content.
pub(crate) const CHALLENGED_KIND: &str = "journey_flow_challenged";
/// The signal kind of a sabotage run that turned the flow red.
pub(crate) const SABOTAGED_KIND: &str = "journey_flow_sabotaged";
/// The signal kind of the owner's approval without the two records above.
pub(crate) const WAIVED_KIND: &str = "journey_flow_gate_waived";
/// The actor `journey challenge` appends as; the challenger's name is in the description.
pub(crate) const CHALLENGE_RECORDER: &str = "journey-challenge-recorder";
/// The actor `keel test sabotage` appends as.
pub(crate) const SABOTAGE_RUNNER: &str = "keel-sabotage-runner";

/// The different session names whose `held` challenge an approval needs.
const CHALLENGERS_NEEDED: usize = 2;

/// The first 16 hex digits of sha256 over the flow id and its digest.
fn content_key(flow: &str, digest: &str) -> String {
    hex::encode(Sha256::digest(format!("{flow}\n{digest}").as_bytes()))[..16].to_owned()
}

/// `journey-challenged-<content>-<held|broken>-`: the outcome is in the id, so a broken challenge
/// still refuses when its description file is gone.
fn challenge_prefix(flow: &str, digest: &str, outcome: &str) -> String {
    format!(
        "journey-challenged-{}-{outcome}-",
        content_key(flow, digest)
    )
}

fn sabotage_signal_id(flow: &str, digest: &str) -> String {
    format!("journey-sabotaged-{}", content_key(flow, digest))
}

fn unique_suffix() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..16].to_owned()
}

/// A free-text field: trimmed, 1 to `CHECKED_MAX` bytes and not shaped like a secret.
pub(crate) fn bounded_text<'a>(flag: &str, text: &'a str) -> Result<&'a str, String> {
    let text = text.trim();
    if text.is_empty() || text.len() > CHECKED_MAX {
        return Err(format!("{flag} must be 1 to {CHECKED_MAX} bytes"));
    }
    if graphhelm_runtime::context::secret_shaped(text) {
        return Err(format!(
            "{flag} looks like it holds a secret; say it without one"
        ));
    }
    Ok(text)
}

fn append_by_tool(
    project: &Path,
    id: &str,
    kind: &str,
    description: &Value,
    flow: &str,
    tool: &str,
) -> Result<(), String> {
    let actor = PersistedActor::new(
        PersistedActorType::System,
        ActorId::parse(tool).map_err(|_| format!("`{tool}` is not an actor id"))?,
    );
    journey_owner::append_as(project, id, kind, description, flow, actor, tool)
}

fn record_challenge(
    project: &Path,
    flow: &str,
    digest: &str,
    by: &str,
    attacked: &str,
    outcome: ChallengeOutcome,
) -> Result<(), String> {
    let by = by.trim();
    if ActorId::parse(by).is_err() || graphhelm_runtime::context::secret_shaped(by) {
        return Err("--by must be your session id (letters, digits, `-`, `_`, `.`)".into());
    }
    let attacked = bounded_text("--attacked", attacked)?;
    let outcome = match outcome {
        ChallengeOutcome::Held => "held",
        ChallengeOutcome::Broken => "broken",
    };
    let description = json!({
        "protocol": "graphhelm-journey-challenge-v1", "flowId": flow, "digest": digest,
        "by": by, "attacked": attacked, "outcome": outcome,
    });
    let id = format!(
        "{}{}",
        challenge_prefix(flow, digest, outcome),
        unique_suffix()
    );
    append_by_tool(
        project,
        &id,
        CHALLENGED_KIND,
        &description,
        flow,
        CHALLENGE_RECORDER,
    )
}

/// Records that the sabotage patch turned `flow`, at exactly `digest`, red. Only
/// `keel test sabotage` calls this, on the verdict it reached itself. The same pair again adds
/// nothing.
pub(crate) fn record_sabotage(
    project: &Path,
    flow: &str,
    digest: &str,
    patch_sha256: &str,
    commit: &str,
) -> Result<(), String> {
    if journey_owner::store(project).exists() && standing(project, flow, digest)?.sabotaged {
        return Ok(());
    }
    let description = json!({
        "protocol": "graphhelm-journey-sabotage-v1", "flowId": flow, "digest": digest,
        "patchSha256": patch_sha256, "commit": commit, "verdict": "caught",
    });
    append_by_tool(
        project,
        &sabotage_signal_id(flow, digest),
        SABOTAGED_KIND,
        &description,
        flow,
        SABOTAGE_RUNNER,
    )
}

/// Records the owner's approval of `flow` at `digest` although `waived` gates were not met.
pub(crate) fn record_waiver(
    project: &Path,
    flow: &str,
    digest: &str,
    reason: &str,
    waived: &[&str],
) -> Result<(), String> {
    let description = json!({
        "protocol": "graphhelm-journey-gate-waiver-v1", "flowId": flow, "digest": digest,
        "reason": reason, "waived": waived,
    });
    let id = format!(
        "journey-waived-{}-{}",
        content_key(flow, digest),
        unique_suffix()
    );
    journey_owner::append(project, &id, WAIVED_KIND, &description, flow)
}

/// What the store holds about one flow content.
#[derive(Default)]
struct Standing {
    approved: bool,
    held_by: BTreeSet<String>,
    broken: bool,
    sabotaged: bool,
}

/// One read of the owner history. A `held` challenge counts only while its description file
/// still hashes to the recorded envelope: a lost file never adds a challenger.
fn standing(project: &Path, flow: &str, digest: &str) -> Result<Standing, String> {
    let records = project.join(".graphhelm/owner-records");
    let approval = journey_owner::signal_id(flow, digest);
    let sabotage = sabotage_signal_id(flow, digest);
    let held = challenge_prefix(flow, digest, "held");
    let broken = challenge_prefix(flow, digest, "broken");
    let mut standing = Standing::default();
    for event in journey_owner::owner_history(project)? {
        let EventKind::SignalRecorded(signal) = &event.kind else {
            continue;
        };
        let (id, kind) = (signal.signal_id.as_str(), signal.kind.as_str());
        let by_owner = event.actor.actor_type() == PersistedActorType::Owner;
        let by_tool = |tool: &str| {
            event.actor.actor_type() == PersistedActorType::System
                && event.actor.id().as_str() == tool
        };
        if by_owner && kind == journey_owner::APPROVED_KIND && id == approval {
            standing.approved = true;
        } else if by_tool(SABOTAGE_RUNNER) && kind == SABOTAGED_KIND && id == sabotage {
            standing.sabotaged = true;
        } else if by_tool(CHALLENGE_RECORDER) && kind == CHALLENGED_KIND {
            if id.starts_with(&broken) {
                standing.broken = true;
            } else if id.starts_with(&held)
                && let Ok(bytes) = std::fs::read(records.join(format!("{id}.json")))
                && hex::encode(Sha256::digest(&bytes)) == signal.envelope_sha256.as_str()
                && let Ok(envelope) = serde_json::from_slice::<Value>(&bytes)
                && let Some(text) = envelope["description"].as_str()
                && let Ok(description) = serde_json::from_str::<Value>(text)
                && let Some(by) = description["by"].as_str()
            {
                standing.held_by.insert(by.to_ascii_lowercase());
            }
        }
    }
    Ok(standing)
}

/// Why no sabotage of `flow` can run in this project, and the two real ways out. Approve and
/// `keel test sabotage` both say it.
pub(crate) fn no_isolated_launcher(flow: &str) -> String {
    format!(
        "the project has no committed isolated launcher, and a sabotage never breaks an app that is already running. Either declare one in .graphhelm/journey-fixture.json with \"isolated\": true and commit it (docs/guides/journeys.md, \"Sabotage needs an isolated launcher\"), or the owner approves without this run: graphhelm journey approve {flow} --token-file <token> --override-reason \"<why>\""
    )
}

/// What still stands between `flow` at `digest` and its approval: one `(code, pointer, message)`
/// per unmet requirement, each message ending in what to do next. Empty when the records are
/// there, or when the owner already approved exactly this content. An unreadable store holds no
/// records, so it refuses.
///
/// The one child process: when a flow that needs the app has no `caught` sabotage record,
/// `git cat-file blob HEAD:./.graphhelm/journey-fixture.json`, hidden, 5 seconds at most. Its
/// answer picks the message only, never whether the approval is refused.
pub(crate) fn gate(
    project: &Path,
    flow: &str,
    digest: &str,
) -> Vec<(&'static str, &'static str, String)> {
    let standing = standing(project, flow, digest).unwrap_or_default();
    if standing.approved {
        return Vec::new();
    }
    let challenge = format!(
        "graphhelm journey challenge {flow} --by <your session> --attacked \"<what you attacked>\" --outcome held"
    );
    let mut missing = Vec::new();
    if standing.broken {
        missing.push((
            "flow.challenge_broken",
            "",
            format!(
                "a challenge broke this exact flow content; fix the flow, then run: {challenge}"
            ),
        ));
    } else if standing.held_by.len() < CHALLENGERS_NEEDED {
        missing.push((
            "flow.challenge_missing",
            "",
            format!(
                "approval needs held challenges of this exact flow content from {CHALLENGERS_NEEDED} different sessions and it has {}; in another session run: {challenge}",
                standing.held_by.len()
            ),
        ));
    }
    if !standing.sabotaged {
        let needs = "approval needs a sabotage run that turned this exact flow content red";
        // A command that cannot succeed here is never named.
        let (pointer, next) = if super::journey_flow::sabotage_blocked(project, flow) {
            (
                "/launcher/isolated",
                format!("{needs}, and none can run: {}", no_isolated_launcher(flow)),
            )
        } else {
            (
                "",
                format!(
                    "{needs}; commit the flow, then run: graphhelm keel test sabotage --repo . --journey {flow} --patch <a patch that breaks the product>"
                ),
            )
        };
        missing.push(("flow.sabotage_missing", pointer, next));
    }
    missing
}

/// `graphhelm journey challenge <id>`: one session records what it attacked in the flow's current
/// content and whether the flow held.
pub(crate) fn run(args: &JourneyChallengeArgs) -> Outcome {
    const COMMAND: &str = "journey.challenge";
    let project = args.project.clone().unwrap_or_else(|| ".".into());
    let refuse = |message: &str| super::journey_flow::input_error(COMMAND, message);
    let Some(digest) = super::journey_flow::content_digest(&project, &args.id) else {
        return refuse("no readable journey flow with this id");
    };
    if let Err(message) = record_challenge(
        &project,
        &args.id,
        &digest,
        &args.by,
        &args.attacked,
        args.outcome,
    ) {
        return refuse(&message);
    }
    let missing: Vec<Value> = gate(&project, &args.id, &digest)
        .into_iter()
        .map(|(code, _, message)| json!({"code": code, "message": message}))
        .collect();
    Outcome::success(
        COMMAND,
        json!({"id": args.id, "digest": digest, "missing": missing}),
    )
}
