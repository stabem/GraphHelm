use std::path::{Path, PathBuf};

use graphhelm_events::{
    EvidenceInput, EvidenceOpener, EvidenceProtector, EvidenceSealer, LocalEventRepository,
    SealedEvidence, SecretBytes,
};
use graphhelm_graph::raw_content_sha256;
use graphhelm_sealed_key_provider::SealedKeyProvider;

use graphhelm_governor::{
    GovernanceError, MutationDecision, RejectionReason, admit_signal, decide_mutation,
};
use graphhelm_protocols::{
    DraftProposed, EventKind, NewEvent, OpaqueId, PersistedActor, RepositoryScope, Sensitivity,
    SignalRecorded,
};

use super::attachments::{ImageAttachment, MAX_ATTACHMENTS};
use super::{
    Failure, argument, execution_state, finish, idempotency_key, load_projection, owner_actor,
    repository_failure, signal_invalid, signal_unrecordable,
};
use crate::commands::event_store;
use crate::output::Outcome;

const COMMAND: &str = "execution.signal";

/// Admits one signal envelope, externalizes its evidence, and reports the governance verdict for
/// the mode in force.
///
/// Evidence externalizes to `--evidence-out`, a plain operator file — not the encrypted Evidence
/// store. The sealed-provider externalization pipeline expects the Governor's own content slots
/// (`core/governor/src/externalize.rs`), and a signal envelope has none of those; inventing one
/// would fabricate a content position 04d never defined. `envelope_sha256` on the recorded event
/// still binds the record to these exact bytes. Operator-grade encrypted externalization of
/// signal envelopes is Milestone 05 work.
///
/// Reads `--signal` itself (the one CLI-only step in this command — Milestone 05a Task 3 moved it
/// out of `execute` so the Public Runtime API's `POST .../signal` can drive the same shared logic
/// from a JSON body's inline envelope instead of a file), then calls `execute` with the owner actor
/// and a fresh per-invocation idempotency key, exactly as before this task — byte-identical CLI
/// behaviour.
/// The keyring coordinates (Milestone 05d Task 6). The API seam passes `None` — HTTP-side
/// sealing lands with the serve keyring wiring.
///
/// #135: the pair stays required. What changed is that the refusal now names the command that
/// mints a keyring, because the operator who filed that issue was blocked by not knowing it rather
/// than by the requirement. See `sealing`.
pub(crate) struct SignalKeyring {
    pub(crate) directory: PathBuf,
    pub(crate) key_id: String,
}

pub fn run(
    events: &Path,
    execution: Option<&str>,
    signal: &Path,
    evidence_out: &Path,
    keyring: Option<&Path>,
    key_id: Option<&str>,
    attach: &[PathBuf],
) -> Outcome {
    finish(
        COMMAND,
        sealing(keyring, key_id).and_then(|sealing| {
            run_from_file(events, execution, signal, evidence_out, &sealing, attach)
        }),
        |value| value,
    )
}

/// THE REFUSAL CARRIES ITS REMEDY (#135).
///
/// The pair is still required. It is `Option` here only so this function produces the refusal
/// rather than clap, because clap can say which arguments are missing and cannot say what to do
/// about it — and that sentence is the whole fix.
///
/// #135 reported that a keyless store could not record a signal at all. Measured, that is not a
/// capability gap: `gateway keyring init` mints exactly the keyring this command opens, and the
/// signal then records, sealed, on a store created without one. Two commands. The operator was
/// blocked by not knowing the first, which is a discoverability defect and is repaired by writing
/// the reason where the refusal is — the second remedy the issue itself offered.
///
/// The first attempt at this fix made the pair optional behind `--unsealed`. It was withdrawn: it
/// reversed the rule recorded in the real-executor plan
/// ("refusing to run without a keyring rather than silently skipping the seal") to solve a problem
/// that already had a compliant answer, and — because this command reads invocation flags and never
/// the store — it also let an operator on a SEALED store skip the seal by forgetting two flags.
///
/// Half a pair stays refused for the older reason: `--keyring` with no `--key-id` asks for a seal
/// without naming a key, and the only things that could do are seal under a guessed identity or
/// skip the seal.
fn sealing(keyring: Option<&Path>, key_id: Option<&str>) -> Result<SignalKeyring, Failure> {
    match (keyring, key_id) {
        (Some(directory), Some(key_id)) => Ok(SignalKeyring {
            directory: directory.to_path_buf(),
            key_id: key_id.to_owned(),
        }),
        (None, None) => Err(argument(
            "this signal would be recorded with no seal. If this store has no keyring, make one: \
             create an empty directory, then run `gateway keyring init --keyring <dir> --key-id \
             <id>` with GRAPHHELM_EVENTS_KEY set to 64 lowercase hex characters, then pass the \
             same \"keyring\" and \"key-id\" here. That command does not create the directory",
            "/keyring",
        )),
        (Some(_), None) => Err(argument(
            "\"keyring\" was given without \"key-id\", so the envelope could only be sealed under a \
             key nobody named; give \"key-id\" as well",
            "/keyId",
        )),
        (None, Some(_)) => Err(argument(
            "\"key-id\" was given without \"keyring\", so there is no keyring to find that key in; \
             give \"keyring\" as well",
            "/keyring",
        )),
    }
}

fn run_from_file(
    events: &Path,
    execution: Option<&str>,
    signal: &Path,
    evidence_out: &Path,
    keyring: &SignalKeyring,
    attach: &[PathBuf],
) -> Result<serde_json::Value, Failure> {
    let raw = std::fs::read(signal)
        .map_err(|_| argument("--signal does not name a readable file", "/signal"))?;
    let attachments = super::attachments::from_files(attach)?;
    execute(
        events,
        execution,
        &raw,
        Some(evidence_out),
        owner_actor(),
        idempotency_key("signal-recorded"),
        Some(keyring),
        &attachments,
    )
}

/// #1523: the key `serve --events-key-file` read at start, held only in this process's memory.
/// It is never put in the environment, so no child process inherits it.
static KEY_FROM_FILE: std::sync::OnceLock<zeroize::Zeroizing<String>> = std::sync::OnceLock::new();

/// Installs the key `serve` read from `--events-key-file`; used by every later seal in place of
/// `GRAPHHELM_EVENTS_KEY`. Only the first call in a process takes effect.
pub(crate) fn use_key_from_file(hex: String) {
    let _ = KEY_FROM_FILE.set(zeroize::Zeroizing::new(hex));
}

/// The one source of the events key for this process: the `--events-key-file` key when `serve`
/// read one, else `GRAPHHELM_EVENTS_KEY`. Every seal and every evidence open reads it here
/// (#1523 review: the evidence opener had kept its own read of the variable).
pub(crate) fn events_key_hex() -> Option<zeroize::Zeroizing<String>> {
    match KEY_FROM_FILE.get() {
        Some(hex) => Some(zeroize::Zeroizing::new(hex.as_str().to_owned())),
        None => std::env::var("GRAPHHELM_EVENTS_KEY")
            .ok()
            .map(zeroize::Zeroizing::new),
    }
}

/// Mirrors `commands::events::config`'s provider construction: the 32-byte key never rides a
/// flag — it arrives out of band via `GRAPHHELM_EVENTS_KEY` as 64 lowercase hex characters, or
/// (#1523) from the owner-only file `serve --events-key-file` named.
///
/// `pub(crate)` so `serve` can pre-flight the same open at startup when `--keyring` is given
/// (PR #1070 review): before that, a missing variable or a wrong `--key-id` produced a healthy
/// `serve.started` and surfaced only on the first message send.
pub(crate) fn open_sealer(
    keyring: &SignalKeyring,
) -> Result<EvidenceProtector<SealedKeyProvider>, Failure> {
    Ok(EvidenceProtector::new(open_provider(keyring)?))
}

/// #1560: the keyring generation an opened envelope belongs to: the key id and the provider's
/// current revocation epoch. A rotated key (another id) or a revocation (a later epoch) is
/// another generation, so a plaintext opened before it is never served from memory after it.
pub(crate) fn sealer_generation(keyring: &SignalKeyring) -> Result<String, Failure> {
    generation_of(&open_provider(keyring)?, &keyring.key_id)
}

pub(crate) fn generation_of(provider: &SealedKeyProvider, key_id: &str) -> Result<String, Failure> {
    let epoch = provider
        .epoch()
        .map_err(|_| argument("the sealed keyring could not be opened", "/keyring"))?;
    Ok(format!("{key_id}#{epoch}"))
}

fn open_provider(keyring: &SignalKeyring) -> Result<SealedKeyProvider, Failure> {
    let invalid = || {
        argument(
            "GRAPHHELM_EVENTS_KEY must supply 64 lowercase hexadecimal characters",
            "/keyring",
        )
    };
    let encoded = events_key_hex().ok_or_else(invalid)?;
    if encoded.len() != 64
        || !encoded
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    {
        return Err(invalid());
    }
    let mut material = Vec::with_capacity(32);
    let bytes = encoded.as_bytes();
    for pair in bytes.chunks(2) {
        let value = u8::from_str_radix(std::str::from_utf8(pair).map_err(|_| invalid())?, 16)
            .map_err(|_| invalid())?;
        material.push(value);
    }
    let provider = SealedKeyProvider::open(
        &keyring.directory,
        keyring.key_id.clone(),
        SecretBytes::new(material),
    )
    .map_err(|_| argument("the sealed keyring could not be opened", "/keyring"))?;
    Ok(provider)
}

/// The shared core: admits `signal` (already-read bytes — a file's contents from the CLI, or an
/// inline JSON body re-serialized from the API, see `commands::serve::routes::signal`), externalizes
/// its evidence, appends the recorded signal attributed to `actor` under `key`, and reports the
/// governance verdict for the mode in force.
///
/// Widened from private to `pub(crate)` (Milestone 05a Task 3), gaining `actor` and `key` as
/// explicit parameters — the mechanical widening the plan's file table names, plus the one
/// additional parameter the idempotent-retry semantics require: a caller-supplied key rather than
/// this function minting its own fresh one, so the API path can derive it deterministically from
/// `Idempotency-Key` while the CLI (`run_from_file`, above) keeps minting a fresh one exactly as
/// before. No other logic changed.
/// `evidence_out` is OPTIONAL, and the condition on it is the whole point.
///
/// The envelope's raw bytes must be durable BEFORE the append - an event whose evidence was not
/// preserved is a record with no backing, and that rule is fail-closed in both directions below.
/// A path satisfies it. So does the Evidence store, when a keyring is configured: the seal happens
/// before the append under the same rule, and `envelope_sha256` digests exactly those bytes.
///
/// So `None` is admissible only WITH sealing, and the check is the first thing this does - before
/// the store is opened, before anything is read, because a caller who can preserve nothing must
/// learn that before the work rather than after it. A browser is exactly that caller: it has no
/// path on the Runtime's host, and until this it could not record a signal at all.
#[allow(clippy::too_many_arguments)]
pub(crate) fn execute(
    events: &Path,
    execution: Option<&str>,
    signal: &[u8],
    evidence_out: Option<&Path>,
    actor: PersistedActor,
    key: OpaqueId,
    sealing: Option<&SignalKeyring>,
    attachments: &[ImageAttachment],
) -> Result<serde_json::Value, Failure> {
    execute_authenticated(
        events,
        execution,
        signal,
        evidence_out,
        actor,
        key,
        sealing,
        false,
        attachments,
    )
}

/// The transport supplies the scoped authentication result; the signal body cannot assert it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_authenticated(
    events: &Path,
    execution: Option<&str>,
    signal: &[u8],
    evidence_out: Option<&Path>,
    actor: PersistedActor,
    key: OpaqueId,
    sealing: Option<&SignalKeyring>,
    scoped_agent_authenticated: bool,
    attachments: &[ImageAttachment],
) -> Result<serde_json::Value, Failure> {
    execute_authenticated_inner(
        events,
        execution,
        signal,
        evidence_out,
        actor,
        key,
        sealing,
        scoped_agent_authenticated,
        false,
        attachments,
    )
}

/// #1130: the journey-review doors' path. Their actor is the one the Runtime authenticated (a
/// scoped agent credential) or the owner, so reserved kinds the public transport refuses pass.
#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_reserved(
    events: &Path,
    execution: &str,
    signal: &[u8],
    evidence_out: Option<&Path>,
    actor: PersistedActor,
    key: OpaqueId,
) -> Result<serde_json::Value, Failure> {
    execute_authenticated_inner(
        events,
        Some(execution),
        signal,
        evidence_out,
        actor,
        key,
        None,
        false,
        true,
        &[],
    )
}

/// Runtime-only observer path for native chat receipts. It uses the same sealing and append
/// implementation as generic signals while keeping the reserved kinds out of the public signal
/// transport.
#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_native_observer(
    events: &Path,
    execution: &str,
    signal: &[u8],
    actor: PersistedActor,
    key: OpaqueId,
    sealing: &SignalKeyring,
) -> Result<serde_json::Value, Failure> {
    execute_authenticated_inner(
        events,
        Some(execution),
        signal,
        None,
        actor,
        key,
        Some(sealing),
        false,
        true,
        &[],
    )
}

/// [`execute_authenticated`] on a store handle the caller already opened (#478): the HTTP route
/// keeps one handle for its whole request, so the body does not pay a second open (the reconcile
/// listing and a journal fsync). The refusals that need no store still run first.
#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_authenticated_on(
    store: &LocalEventRepository,
    execution: Option<&str>,
    signal: &[u8],
    evidence_out: Option<&Path>,
    actor: PersistedActor,
    key: OpaqueId,
    sealing: Option<&SignalKeyring>,
    scoped_agent_authenticated: bool,
    attachments: &[ImageAttachment],
) -> Result<serde_json::Value, Failure> {
    refuse_unpreservable(evidence_out, sealing, attachments)?;
    record_on(
        store,
        execution,
        signal,
        evidence_out,
        actor,
        key,
        sealing,
        scoped_agent_authenticated,
        false,
        attachments,
    )
}

#[allow(clippy::too_many_arguments)]
fn execute_authenticated_inner(
    events: &Path,
    execution: Option<&str>,
    signal: &[u8],
    evidence_out: Option<&Path>,
    actor: PersistedActor,
    key: OpaqueId,
    sealing: Option<&SignalKeyring>,
    scoped_agent_authenticated: bool,
    allow_native: bool,
    attachments: &[ImageAttachment],
) -> Result<serde_json::Value, Failure> {
    refuse_unpreservable(evidence_out, sealing, attachments)?;
    let store = event_store(events).map_err(|error| repository_failure(&error))?;
    record_on(
        &store,
        execution,
        signal,
        evidence_out,
        actor,
        key,
        sealing,
        scoped_agent_authenticated,
        allow_native,
        attachments,
    )
}

/// #1839: the tasks reader keeps a task record only when its evidence is the envelope alone, or,
/// for `task.journey_frames`, the envelope then one PNG per screen in order. Anything else would
/// be appended and then silently dropped from the board, so it is refused here instead.
fn validate_task_attachments(
    envelope: &serde_json::Value,
    attachments: &[ImageAttachment],
) -> Result<(), Failure> {
    let Some(kind) = envelope["type"]
        .as_str()
        .filter(|kind| kind.starts_with("task."))
    else {
        return Ok(());
    };
    if kind != "task.journey_frames" {
        return if attachments.is_empty() {
            Ok(())
        } else {
            Err(signal_invalid(
                "only task.journey_frames carries attachments",
                "/attachments",
            ))
        };
    }
    let screens = envelope["description"]
        .as_str()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .and_then(|document| {
            super::documents::journey_screens(&document["screens"]).map(|screens| screens.len())
        })
        .unwrap_or_default();
    if attachments.len() != screens
        || attachments
            .iter()
            .any(|image| image.media_type != "image/png")
    {
        return Err(signal_invalid(
            "task.journey_frames carries one image/png attachment per screen, in screens order",
            "/attachments",
        ));
    }
    Ok(())
}

/// The refusals decided before the store is opened: a caller who can preserve nothing must learn
/// that before the work rather than after it.
fn refuse_unpreservable(
    evidence_out: Option<&Path>,
    sealing: Option<&SignalKeyring>,
    attachments: &[ImageAttachment],
) -> Result<(), Failure> {
    if evidence_out.is_none() && sealing.is_none() {
        return Err(argument(
            "this Runtime has no keyring, so the signal envelope can only be preserved as a file; \
             give \"evidenceOut\", or start the Runtime with --keyring and --key-id",
            "/evidenceOut",
        ));
    }
    // Images are only ever kept sealed Confidential; an operator file cannot hold them (#313).
    if !attachments.is_empty() && sealing.is_none() {
        return Err(signal_invalid(
            "attachments require a sealed keyring; start the Runtime with --keyring and --key-id",
            "/attachments",
        ));
    }
    if attachments.len() > MAX_ATTACHMENTS {
        return Err(signal_invalid(
            "a signal carries at most 4 attachments",
            "/attachments",
        ));
    }
    Ok(())
}

/// Transport provenance is internal: CLI keys remain opaque; only the HTTP route constructs
/// this context after authenticating and validating its entire request and side-effect inputs.
pub(crate) struct ReviewActivityHttpContext {
    pub command: &'static str,
    pub execution: String,
    pub prefix: String,
    pub key: OpaqueId,
    pub request_body: serde_json::Value,
    pub if_match: Option<u64>,
}

pub(crate) enum ReviewActivityHttpOutcome {
    HistoricalAck {
        reply: serde_json::Value,
        original_decision_sequence: u64,
    },
    Appended {
        reply: serde_json::Value,
    },
}

impl ReviewActivityHttpOutcome {
    fn into_reply(self) -> serde_json::Value {
        match self {
            Self::HistoricalAck { reply, .. } | Self::Appended { reply } => reply,
        }
    }
}

/// Only these two client timestamps are non-identity. All other signed envelope fields remain.
pub(crate) fn review_activity_canonical_signal(
    value: &serde_json::Value,
) -> Option<serde_json::Value> {
    let mut value = value.clone();
    value.as_object_mut()?.remove("emittedAt");
    let mut document: serde_json::Value =
        serde_json::from_str(value["description"].as_str()?).ok()?;
    document.as_object_mut()?.remove("at");
    value["description"] = document;
    Some(value)
}

/// The existing length-framed HTTP digest, over the COMPLETE body, specialized only for this
/// new event family. Its truncated derived key remains divergence detection, never authority.
pub(crate) fn review_activity_http_digest(
    command: &str,
    execution: &str,
    body: &serde_json::Value,
) -> Option<String> {
    if command != "execution.signal" || body["signal"]["type"] != "task.review_activity" {
        return None;
    }
    let mut body = body.clone();
    body["signal"] = review_activity_canonical_signal(&body["signal"])?;
    let canonical = serde_json::to_vec(&body).ok()?;
    let mut bytes = Vec::new();
    for part in [
        command.as_bytes(),
        execution.as_bytes(),
        canonical.as_slice(),
    ] {
        bytes.extend_from_slice(&u32::try_from(part.len()).ok()?.to_be_bytes());
        bytes.extend_from_slice(part);
    }
    raw_content_sha256(&bytes)
        .ok()
        .map(|digest| digest.as_str().to_owned())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_review_activity_http_on(
    store: &LocalEventRepository,
    signal: &[u8],
    evidence_out: Option<&Path>,
    actor: PersistedActor,
    sealing: Option<&SignalKeyring>,
    scoped_agent_authenticated: bool,
    attachments: &[ImageAttachment],
    context: &ReviewActivityHttpContext,
) -> Result<ReviewActivityHttpOutcome, Failure> {
    refuse_unpreservable(evidence_out, sealing, attachments)?;
    record_once(
        store,
        Some(&context.execution),
        signal,
        evidence_out,
        actor,
        context.key.clone(),
        sealing,
        scoped_agent_authenticated,
        false,
        attachments,
        Some(context),
    )
}

/// #1220: how many times a claim is validated and appended before a sequence conflict is
/// reported. A claim appends at the head it was validated on, so any unrelated append (a
/// heartbeat, a signal, a wake) that lands in between costs it one conflict; it is then
/// revalidated against the new head, where a real competing claim is refused by the holder rule
/// and an unrelated event changes nothing (orchestration session on PR #1221).
const CLAIM_ATTEMPTS: u32 = 3;

/// Runs `attempt` until it succeeds, fails for another reason, or `CLAIM_ATTEMPTS` sequence
/// conflicts have happened. Only a claim retries; every other record reports its first conflict.
fn retry_claim_on_conflict(
    is_claim: bool,
    mut attempt: impl FnMut() -> Result<serde_json::Value, Failure>,
) -> Result<serde_json::Value, Failure> {
    let mut tries = 1;
    loop {
        let result = attempt();
        match &result {
            Err(failure)
                if is_claim
                    && failure.code == "GHE001_SEQUENCE_CONFLICT"
                    && tries < CLAIM_ATTEMPTS =>
            {
                tries += 1;
            }
            _ => return result,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn record_on(
    store: &LocalEventRepository,
    execution: Option<&str>,
    signal: &[u8],
    evidence_out: Option<&Path>,
    actor: PersistedActor,
    key: OpaqueId,
    sealing: Option<&SignalKeyring>,
    scoped_agent_authenticated: bool,
    allow_native: bool,
    attachments: &[ImageAttachment],
) -> Result<serde_json::Value, Failure> {
    let is_claim = serde_json::from_slice::<serde_json::Value>(signal)
        .ok()
        .is_some_and(|envelope| {
            envelope.get("type").and_then(serde_json::Value::as_str) == Some("task.claimed")
        });
    retry_claim_on_conflict(is_claim, || {
        record_once(
            store,
            execution,
            signal,
            evidence_out,
            actor.clone(),
            key.clone(),
            sealing,
            scoped_agent_authenticated,
            allow_native,
            attachments,
            None,
        )
        .map(ReviewActivityHttpOutcome::into_reply)
    })
}

#[allow(clippy::too_many_arguments)]
fn record_once(
    store: &LocalEventRepository,
    execution: Option<&str>,
    signal: &[u8],
    evidence_out: Option<&Path>,
    actor: PersistedActor,
    key: OpaqueId,
    sealing: Option<&SignalKeyring>,
    scoped_agent_authenticated: bool,
    allow_native: bool,
    attachments: &[ImageAttachment],
    http: Option<&ReviewActivityHttpContext>,
) -> Result<ReviewActivityHttpOutcome, Failure> {
    let (scope, stream, projection) =
        super::timing::phase("projection.load", || load_projection(store, execution))?;

    let raw = signal;
    let envelope: serde_json::Value = serde_json::from_slice(raw)
        .map_err(|_| signal_invalid("the signal envelope is not valid JSON", "/signal"))?;
    if !allow_native
        && envelope
            .get("type")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|kind| kind.starts_with("native_chat_"))
    {
        return Err(signal_invalid(
            "native chat receipts are reserved for the Runtime bridge",
            "/signal/type",
        ));
    }
    if !allow_native
        && envelope
            .get("type")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|kind| {
                kind == crate::commands::journey_owner::AGENT_APPROVED_KIND
                    || kind == crate::commands::journey_owner::DRAFTED_KIND
                    // #1309 card 1c: a passing preview is recorded only by the runner that played it.
                    || kind == crate::commands::journey_owner::PREVIEWED_KIND
                    // #3167: the records the approval gate reads are written by their own commands.
                    || kind == crate::commands::journey_challenge::CHALLENGED_KIND
                    || kind == crate::commands::journey_challenge::SABOTAGED_KIND
                    || kind == crate::commands::journey_challenge::WAIVED_KIND
            })
    {
        return Err(signal_invalid(
            "journey review records are written only by the Runtime's journey-review routes",
            "/signal/type",
        ));
    }
    if http.is_some() && envelope["type"] != "task.review_activity" {
        return Err(signal_invalid(
            "review activity HTTP context cannot authorize another signal kind",
            "/signal/type",
        ));
    }
    super::documents::validate_owner_execution(execution, &envelope, &actor)?;
    super::documents::validate_owner_signal(&envelope, &actor, sealing.is_some())?;
    let task_history = if envelope
        .get("type")
        .and_then(serde_json::Value::as_str)
        // Every task record: a retired lane's record of any kind is refused against this history.
        .is_some_and(|kind| kind.starts_with("task."))
    {
        Some(super::timing::phase("stream.read", || super::resolve_stream(store, execution))?.2)
    } else {
        None
    };
    // A heartbeat's claim and cooldown, and a claim's holder (#1220), are checked against this
    // exact journal head. Carry its next sequence to append_atomic so another writer cannot change
    // eligibility in between: two lanes' claims validated on the same head cannot both land
    // (gh-claude-opt-2 on PR #1221).
    let heartbeat_sequence = if matches!(
        envelope.get("type").and_then(serde_json::Value::as_str),
        Some("task.heartbeat" | "task.claimed" | "task.review_activity" | "task.proof_recorded")
    ) {
        task_history
            .as_ref()
            .and_then(|history| history.last())
            .and_then(|event| event.sequence.checked_add(1))
    } else {
        None
    };
    let benchmark_proof = envelope["type"] == "task.proof_recorded";
    if benchmark_proof {
        if !scoped_agent_authenticated
            || actor.actor_type() != graphhelm_protocols::PersistedActorType::Agent
        {
            return Err(signal_invalid(
                "benchmark proofs require the signer's scoped lane credential",
                "/signal/source",
            ));
        }
        if !attachments.is_empty() || evidence_out.is_some() {
            return Err(signal_invalid(
                "benchmark proofs cannot carry attachments or choose an evidence path",
                "/signal",
            ));
        }
        let keyring = sealing
            .ok_or_else(|| signal_invalid("benchmark proofs require sealed history", "/keyring"))?;
        let execution_id = projection
            .execution_id
            .as_deref()
            .ok_or_else(|| signal_invalid("proof execution is missing", "/execution"))?;
        if let Some(existing) = super::documents::admit_benchmark_proof(
            &envelope,
            &actor,
            execution_id,
            task_history.as_deref().unwrap_or_default(),
            store,
            &scope,
            keyring,
        )? {
            return Ok(ReviewActivityHttpOutcome::HistoricalAck {
                original_decision_sequence: existing.sequence,
                reply: serde_json::json!({"executionId":execution_id,"signalId":envelope["id"],"kind":"task.proof_recorded",
                    "recordId":existing.record_id,"sequence":existing.sequence,"alreadyRecorded":true,
                    "decision":"rejected","rejectionReason":"signal_not_actionable","mayProposeMutation":false}),
            });
        }
    } else {
        super::timing::phase("task.admission", || {
            super::documents::validate_task_event(
                &envelope,
                &actor,
                task_history.as_deref().unwrap_or_default(),
                sealing.map(|keyring| (store, &scope, keyring)),
            )
        })?;
    }
    validate_task_attachments(&envelope, attachments)?;
    // #2384: a second reviewer on the same head is admitted, but the reply names the first.
    let warnings = second_reviewer_warning(
        &envelope,
        task_history.as_deref().unwrap_or_default(),
        sealing.map(|keyring| (store, &scope, keyring)),
    );
    if envelope["type"] == "task.review_activity"
        && let Some((reply, original_decision_sequence)) = admit_review_activity(
            store,
            &scope,
            &stream,
            &envelope,
            &actor,
            &key,
            task_history.as_deref().unwrap_or_default(),
            sealing,
            http,
        )?
    {
        return Ok(ReviewActivityHttpOutcome::HistoricalAck {
            reply,
            original_decision_sequence,
        });
    }
    if matches!(
        envelope.get("type").and_then(serde_json::Value::as_str),
        Some("actor_alias" | "owner_refusal")
    ) {
        let (_, _, history) = super::resolve_stream(store, execution)?;
        super::owner_records::validate_owner_record(
            &envelope,
            &actor,
            sealing.is_some(),
            &history,
        )?;
    }

    // This reserved signal is a typed, sealed ledger record, not arbitrary prose. Validate before
    // any evidence file write or append so the generic signal command cannot bypass its contract.
    if envelope.get("type").and_then(serde_json::Value::as_str) == Some("node_delivery") {
        if sealing.is_none() {
            return Err(signal_invalid(
                "node deliveries require a sealed keyring",
                "/keyring",
            ));
        }
        let source = &envelope["source"];
        let node = source["id"].as_str().ok_or_else(|| {
            signal_invalid("a delivery must name its source node", "/signal/source")
        })?;
        // A held run has a declared graph but no lifecycle outcomes yet. Both the declared
        // shape and later event-derived nodes establish membership; arbitrary IDs do not.
        let belongs = projection.node_states.contains_key(node)
            || projection.declared_form.as_ref().is_some_and(|form| {
                form.node_ids
                    .iter()
                    .any(|declared| declared.as_str() == node)
            });
        if source["type"].as_str() != Some("node") || !belongs {
            return Err(signal_invalid(
                "the delivery source must be a node in this execution",
                "/signal/source",
            ));
        }
        let description = envelope["description"].as_str().ok_or_else(|| {
            signal_invalid(
                "a delivery must carry its structured record",
                "/signal/description",
            )
        })?;
        let delivery = super::delivery::parse_record(description.as_bytes())?;
        super::delivery::validate_graph_binding(&delivery, &projection)?;
    }

    let admitted = match admit_signal(&projection, &envelope) {
        Ok(admitted) => admitted,
        Err(GovernanceError::InvalidSignal) => {
            return Err(signal_invalid(
                "the signal envelope failed schema validation",
                "/signal",
            ));
        }
        Err(GovernanceError::UnrecordableIdentity) => {
            // The record cannot go on the wire, but the envelope itself is still evidence: write
            // the original bytes before refusing, so nothing the operator submitted is lost.
            //
            // THIS BRANCH IS BEFORE THE SEAL, and it is reached because `admit_signal` refused -
            // so there is no `externalize` to seal and a path is the only place these bytes can
            // go. A caller without one is told exactly that, rather than being told the identity
            // was the problem while their envelope evaporated.
            let Some(evidence_out) = evidence_out else {
                return Err(signal_unrecordable(
                    "the signal's id or source id cannot be represented on the wire, and with no \
                     \"evidenceOut\" there is nowhere to preserve the envelope; nothing was kept",
                    "/signal",
                ));
            };
            std::fs::write(evidence_out, raw).map_err(|_| {
                execution_state(
                    "the signal's identity cannot be recorded, and the evidence file could not \
                     be written either; nothing was preserved",
                    "/evidenceOut",
                )
            })?;
            return Err(signal_unrecordable(
                "the signal's id or source id cannot be represented on the wire; the evidence \
                 was preserved at --evidence-out",
                "/signal",
            ));
        }
        Err(GovernanceError::SignalBudgetExhausted) => {
            return Err(execution_state(
                "the execution has recorded its full signal budget and must be blocked for an \
                 owner decision",
                "/signal",
            ));
        }
        Err(GovernanceError::NotStarted) => {
            return Err(execution_state(
                "no execution has started on this stream",
                "/execution",
            ));
        }
        // `admit_signal` never returns these two: they belong to `override_with_waiver`'s
        // contract, a different function in the same crate. Handled defensively rather than with
        // `unreachable!()`, because this command is driven by an operator-supplied file and a
        // future change to `admit_signal` should degrade gracefully, not panic.
        Err(GovernanceError::UnacknowledgedRisk | GovernanceError::InvalidWaiver) => {
            return Err(execution_state(
                "admit_signal produced an unexpected governance error",
                "/signal",
            ));
        }
    };

    // Fail closed: the evidence write happens before the append, and if it fails nothing is
    // appended — an event whose evidence was not preserved would be a record with no backing.
    //
    // Skipped only when no path was given, which the guard at the top of this function has already
    // established means a keyring is configured - so the seal below carries the same guarantee.
    // The rule never relaxes; only which copy satisfies it.
    if let Some(evidence_out) = evidence_out {
        std::fs::write(evidence_out, &admitted.externalize).map_err(|_| {
            execution_state(
                "the evidence could not be written; nothing was recorded",
                "/evidenceOut",
            )
        })?;
    }

    // Milestone 05d Task 6: the envelope ALSO seals into the Evidence store, before the
    // append — the same fail-closed rule. `envelope_sha256` digests exactly these bytes, so
    // the sealed reference's content digest and the record agree by construction.
    let sealed = match sealing {
        Some(keyring) => {
            let protector = open_sealer(keyring)?;
            let input = EvidenceInput::new(
                format!("signal-{}", signal_id(&admitted.record)),
                "application/json",
                Sensitivity::Confidential,
                "standard",
                SecretBytes::new(admitted.externalize.clone()),
            )
            .map_err(|_| execution_state("the signal envelope cannot be sealed", "/signal"))?;
            let runtime = tokio::runtime::Builder::new_current_thread()
                .build()
                .map_err(|_| execution_state("the sealing runtime could not start", "/keyring"))?;
            let sealed = runtime
                .block_on(protector.seal(scope.clone(), input))
                .map_err(|_| {
                    execution_state(
                        "the envelope could not be sealed; nothing was recorded",
                        "/keyring",
                    )
                })?;
            let mut images = Vec::with_capacity(attachments.len());
            for (index, image) in attachments.iter().enumerate() {
                let input = EvidenceInput::new(
                    image_evidence_id(&admitted.record, index),
                    image.media_type,
                    Sensitivity::Confidential,
                    "standard",
                    SecretBytes::new(image.bytes.clone()),
                )
                .map_err(|_| execution_state("an attachment cannot be sealed", "/attachments"))?;
                images.push(
                    runtime
                        .block_on(protector.seal(scope.clone(), input))
                        .map_err(|_| {
                            execution_state(
                                "an attachment could not be sealed; nothing was recorded",
                                "/attachments",
                            )
                        })?,
                );
            }
            Some((sealed, images))
        }
        None => None,
    };

    let stream_id = OpaqueId::parse(&stream)
        .map_err(|_| execution_state("the stream identifier is not wire-safe", "/execution"))?;
    if admitted.proposal.is_some() && sealed.is_none() {
        return Err(execution_state(
            "a graph proposal requires sealed evidence; start the Runtime with --keyring and --key-id",
            "/signal/proposal",
        ));
    }
    // Envelope first, then images in request order (#313).
    let evidence_refs: Vec<_> = sealed
        .iter()
        .flat_map(|(item, images)| std::iter::once(item).chain(images))
        .map(|item| item.reference().clone())
        .collect();
    let attachment_reply: Vec<_> = sealed
        .iter()
        .flat_map(|(_, images)| images)
        .zip(attachments)
        .map(|(item, image)| {
            serde_json::json!({
                "evidenceId": item.reference().evidence_id().as_str(),
                "mediaType": image.media_type,
                "bytes": image.bytes.len(),
            })
        })
        .collect();
    let mut recorded = admitted.record.clone();
    recorded.scoped_agent_authenticated = (scoped_agent_authenticated
        && actor.actor_type() == graphhelm_protocols::PersistedActorType::Agent)
        .then_some(true);
    let event = NewEvent::new(
        key,
        actor.clone(),
        Sensitivity::Internal,
        EventKind::SignalRecorded(recorded),
        evidence_refs.clone(),
        vec![],
    );
    let mut pending = vec![event];
    let mut proposal_sealed: Option<SealedEvidence> = None;
    if let Some(draft) = admitted.proposal.as_ref() {
        if !admitted.may_propose_mutation {
            return Err(signal_invalid(
                "an unrecognized signal cannot carry a graph proposal",
                "/signal/proposal",
            ));
        }
        let proposal_bytes = serde_json::to_vec(draft).map_err(|_| {
            signal_invalid("the graph proposal is not serializable", "/signal/proposal")
        })?;
        let proposal_sha256 = raw_content_sha256(&proposal_bytes).map_err(|_| {
            execution_state(
                "the graph proposal digest could not be computed",
                "/signal/proposal",
            )
        })?;
        let protector = open_sealer(sealing.ok_or_else(|| {
            execution_state(
                "a graph proposal requires sealed evidence; start the Runtime with --keyring and --key-id",
                "/signal/proposal",
            )
        })?)?;
        let input = EvidenceInput::new(
            format!("proposal-{}", proposal_sha256.as_str()),
            "application/json",
            Sensitivity::Confidential,
            "standard",
            SecretBytes::new(proposal_bytes),
        )
        .map_err(|_| execution_state("the graph proposal cannot be sealed", "/signal/proposal"))?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .map_err(|_| execution_state("the sealing runtime could not start", "/keyring"))?;
        proposal_sealed = Some(
            runtime
                .block_on(protector.seal(scope.clone(), input))
                .map_err(|_| {
                    execution_state("the graph proposal could not be sealed", "/signal/proposal")
                })?,
        );
        let proposal_refs = vec![
            proposal_sealed
                .as_ref()
                .expect("proposal evidence was assigned above")
                .reference()
                .clone(),
        ];
        let proposal_key = OpaqueId::parse(format!("proposal-{}", proposal_sha256.as_str()))
            .map_err(|_| {
                execution_state(
                    "the graph proposal key is not wire-safe",
                    "/signal/proposal",
                )
            })?;
        pending.push(NewEvent::new(
            proposal_key,
            actor.clone(),
            Sensitivity::Internal,
            EventKind::DraftProposed(DraftProposed {
                draft_id: OpaqueId::parse(&draft.id).map_err(|_| {
                    signal_invalid(
                        "the graph proposal id is not wire-safe",
                        "/signal/proposal/id",
                    )
                })?,
                expected_version: draft.expected_version,
                expected_hash: draft
                    .expected_hash
                    .as_ref()
                    .map(|hash| graphhelm_protocols::WireHash::parse(hash.as_str()))
                    .transpose()
                    .map_err(|_| {
                        signal_invalid(
                            "the graph proposal hash is invalid",
                            "/signal/proposal/expectedHash",
                        )
                    })?,
                expected_safe_hash: draft
                    .expected_safe_hash
                    .as_ref()
                    .map(|hash| graphhelm_protocols::WireHash::parse(hash.as_str()))
                    .transpose()
                    .map_err(|_| {
                        signal_invalid(
                            "the graph proposal safe hash is invalid",
                            "/signal/proposal/expectedSafeHash",
                        )
                    })?,
                operation_count: u16::try_from(draft.operations.len()).map_err(|_| {
                    signal_invalid(
                        "the graph proposal has too many operations",
                        "/signal/proposal/operations",
                    )
                })?,
                proposal_sha256: Some(proposal_sha256.clone()),
            }),
            proposal_refs,
            vec![],
        ));
        // Ghost nodes are published only by the Governor after owner approval. Recording them at
        // proposal submission would make an agent signal mutate the operational graph directly.
    }
    match sealed {
        Some((item, images)) => {
            let next_sequence = match heartbeat_sequence {
                Some(sequence) => sequence,
                None => store
                    .next_sequence(&scope, stream_id.as_str())
                    .map_err(|error| repository_failure(&error))?,
            };
            let request = graphhelm_events::PreparedAppend::new(
                scope.clone(),
                stream_id.clone(),
                next_sequence,
                pending,
                std::iter::once(item)
                    .chain(images)
                    .chain(proposal_sealed)
                    .collect(),
                vec![],
            )
            .map_err(|error| repository_failure(&error))?;
            super::timing::phase("store.append", || store.append_atomic(&request))
                .map_err(|error| repository_failure(&error))?;
        }
        None => {
            for event in pending {
                super::append_record_at_head(store, &scope, &stream_id, event)?;
            }
        }
    }

    // "Right now" per `decide_mutation`'s own contract means the projection folded to the append
    // point; nothing between the read above and this append could have changed `mode` or
    // `accepted_mutations` (the `signal_recorded` fold touches neither), so the projection already
    // in hand is that point.
    let decision = decide_mutation(&projection, &admitted);
    let mut reply = serde_json::json!({
        "executionId": projection.execution_id,
        "signalId": signal_id(&admitted.record),
        "kind": admitted.record.kind,
        "mayProposeMutation": admitted.may_propose_mutation,
        "decision": decision_label(decision),
        "rejectionReason": rejection_label(decision),
    });
    if benchmark_proof {
        let proof = graphhelm_execution::tasks::BenchmarkProof::parse(
            envelope["description"].as_str().unwrap_or_default(),
        )
        .map_err(|message| signal_invalid(&message, "/signal/description"))?;
        reply["recordId"] = super::tasks::proof_digest(&proof)?.into();
    }
    // Absent when empty, so replies without attachments stay byte-identical.
    if !attachment_reply.is_empty() {
        reply["attachments"] = serde_json::Value::Array(attachment_reply);
    }
    if !warnings.is_empty() {
        reply["warnings"] = serde_json::json!(warnings);
    }
    Ok(ReviewActivityHttpOutcome::Appended { reply })
}

/// #2384: for a `task.review_assigned`, one warning when the slice already has a different
/// current reviewer on the same PR head. Advisory only: without the sealed task view, or on any
/// read failure, it says nothing and the admission is unchanged.
fn second_reviewer_warning(
    envelope: &serde_json::Value,
    history: &[graphhelm_protocols::EventEnvelope],
    evidence: Option<(
        &graphhelm_events::LocalEventRepository,
        &graphhelm_protocols::RepositoryScope,
        &SignalKeyring,
    )>,
) -> Vec<String> {
    if envelope["type"] != "task.review_assigned" || evidence.is_none() {
        return Vec::new();
    }
    let Some(document) = envelope["description"]
        .as_str()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok())
    else {
        return Vec::new();
    };
    let (Some(pr), Some(head), Some(reviewer)) = (
        document["pr"].as_u64(),
        document["headSha"].as_str(),
        document["reviewer"].as_str(),
    ) else {
        return Vec::new();
    };
    let Ok(view) = super::documents::task_view(
        history,
        evidence,
        "review assignment",
        "/signal/description/reviewer",
    ) else {
        return Vec::new();
    };
    graphhelm_execution::tasks::other_reviewer_on_head(&view.tasks, pr, head, reviewer)
        .map(|current| {
            vec![format!(
                "PR #{pr} head {head} already has reviewer {current}; {reviewer} is now assigned too"
            )]
        })
        .unwrap_or_default()
}

/// Shape and current actor access were checked first. Historical acknowledgement is not a new admission.
#[allow(clippy::too_many_arguments)]
fn admit_review_activity(
    store: &LocalEventRepository,
    scope: &RepositoryScope,
    stream: &str,
    envelope: &serde_json::Value,
    actor: &PersistedActor,
    key: &OpaqueId,
    history: &[graphhelm_protocols::EventEnvelope],
    sealing: Option<&SignalKeyring>,
    http: Option<&ReviewActivityHttpContext>,
) -> Result<Option<(serde_json::Value, u64)>, Failure> {
    let pointer = "/signal/description";
    let refused = || {
        signal_invalid(
            "review activity requires an exact current reviewer/head/context and a newer explicit revision",
            pointer,
        )
    };
    let keyring = sealing.ok_or_else(|| {
        signal_invalid(
            "review activity requires sealed signed task records",
            pointer,
        )
    })?;
    let view = super::documents::task_view(
        history,
        Some((store, scope, keyring)),
        "review activity",
        pointer,
    )?;
    if view.rejected != 0
        || view
            .retired_lanes
            .iter()
            .any(|lane| lane == actor.id().as_str())
    {
        return Err(refused());
    }
    if let Some(context) = http {
        let digest =
            review_activity_http_digest(context.command, &context.execution, &context.request_body)
                .ok_or_else(refused)?;
        if context.command != "execution.signal"
            || context.execution != stream
            || context.key != *key
            || format!("{}-{}", context.prefix, &digest[..16]) != key.as_str()
        {
            return Err(refused());
        }
    }
    // Delimiter-aware comparison is enabled only by the actual HTTP context. CLI keys are opaque.
    let same_http_prefix = |existing: &str| {
        http.is_some_and(|context| {
            existing.rsplit_once('-').is_some_and(|(prefix, digest)| {
                prefix == context.prefix
                    && digest.len() == 16
                    && digest
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            })
        })
    };
    if let Some(event) = history.iter().find(|event| {
        &event.idempotency_key == key || same_http_prefix(event.idempotency_key.as_str())
    }) {
        if event.idempotency_key != *key {
            return Err(Failure {
                code: "GHE003_IDEMPOTENCY_CONFLICT",
                message:
                    "review activity HTTP header was already used for different request content"
                        .into(),
                pointer: "/idempotencyKey".into(),
            });
        }
        let EventKind::SignalRecorded(recorded) = &event.kind else {
            return Err(refused());
        };
        if event.actor != *actor
            || event.scope != *scope
            || event.stream_id.as_str() != stream
            || recorded.execution_id.as_str() != stream
            || recorded.kind != "task.review_activity"
        {
            return Err(refused());
        }
        let reference = event.evidence_refs.first().ok_or_else(refused)?;
        let opener = open_sealer(keyring)?;
        let generation = sealer_generation(keyring)?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| refused())?;
        let original = super::tasks::opened_envelope(
            store,
            scope,
            &generation,
            reference.evidence_id(),
            recorded.envelope_sha256.as_str(),
            |sealed| {
                let plaintext = runtime.block_on(opener.open(scope.clone(), sealed)).ok()?;
                plaintext.expose(|bytes| serde_json::from_slice(bytes)).ok()
            },
        )
        .ok_or_else(refused)?;
        if review_activity_canonical_signal(&original).is_none()
            || review_activity_canonical_signal(&original)
                != review_activity_canonical_signal(envelope)
        {
            return Err(refused());
        }
        return Ok(Some((
            serde_json::json!({"executionId":recorded.execution_id, "signalId":recorded.signal_id,
            "kind":recorded.kind, "mayProposeMutation":false, "decision":"rejected", "rejectionReason":"signal_not_actionable"}),
            event.sequence,
        )));
    }
    // Only a genuinely new request is subject to its original expected head. This is the SAME
    // history used for reviewer admission and the captured PreparedAppend sequence.
    if let Some(expected) = http.and_then(|context| context.if_match)
        && history.last().map_or(0, |event| event.sequence) != expected
    {
        return Err(Failure {
            code: "GHE001_SEQUENCE_CONFLICT",
            message: "review activity If-Match differs from its validated history head".into(),
            pointer: "/ifMatch".into(),
        });
    }
    let document: serde_json::Value =
        serde_json::from_str(envelope["description"].as_str().ok_or_else(refused)?)
            .map_err(|_| refused())?;
    let mut matching = view.tasks.iter().filter(|task| {
        task.task_id == document["taskId"]
            && task.pr == document["pr"].as_u64()
            && task.repo_url.as_deref()
                == document["repo"]
                    .as_str()
                    .map(|repo| format!("https://github.com/{repo}"))
                    .as_deref()
            && task.head_sha.as_deref() == document["headSha"].as_str()
            && task.current_reviewer.as_deref() == Some(actor.id().as_str())
            && task.review_context_sequence == document["reviewContextSequence"].as_u64()
            && document["revision"]
                .as_u64()
                .is_some_and(|revision| revision > task.review_activity_revision.unwrap_or(0))
            && task.released_by.is_none()
            && !task.orphaned
            && task.blocked_by.is_none()
            && matches!(
                task.step,
                graphhelm_execution::tasks::TaskStep::Review
                    | graphhelm_execution::tasks::TaskStep::Merge
            )
    });
    if matching.next().is_none() || matching.next().is_some() {
        return Err(refused());
    }
    Ok(None)
}

fn signal_id(record: &SignalRecorded) -> &str {
    record.signal_id.as_str()
}

/// `signal-<signalId>-image-<n>`, n from 1: deterministic so the envelope can cite it beforehand.
fn image_evidence_id(record: &SignalRecorded, index: usize) -> String {
    format!("signal-{}-image-{}", signal_id(record), index + 1)
}

/// `MutationDecision` carries no `Serialize` impl (`core/governor` exposes it as a plain enum,
/// per the plan: "serialize the enum in snake_case by hand ... no new public API"); this is that
/// hand-written mapping.
fn decision_label(decision: MutationDecision) -> &'static str {
    match decision {
        MutationDecision::Accept => "accept",
        MutationDecision::RequiresApproval => "requires_approval",
        MutationDecision::Rejected(_) => "rejected",
        MutationDecision::Blocked => "blocked",
    }
}

/// The rejection reason, present only when `decision` is `Rejected`.
fn rejection_label(decision: MutationDecision) -> Option<&'static str> {
    match decision {
        MutationDecision::Rejected(RejectionReason::ManualMode) => Some("manual_mode"),
        MutationDecision::Rejected(RejectionReason::SignalNotActionable) => {
            Some("signal_not_actionable")
        }
        MutationDecision::Accept
        | MutationDecision::RequiresApproval
        | MutationDecision::Blocked => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #1220 (orchestration session on PR #1221): an unrelated append between a claim's validation
    /// and its append costs one `GHE001_SEQUENCE_CONFLICT`; the claim is revalidated and admitted
    /// on the second attempt instead of reaching the lane as a false refusal. Bounded: the third
    /// conflict is reported. Any other refusal, and any non-claim record, is reported at once.
    /// Cost: closures only.
    #[test]
    fn a_claim_retries_a_sequence_conflict_and_nothing_else_does() {
        let conflict = || Failure {
            code: "GHE001_SEQUENCE_CONFLICT",
            message: "sequence conflict".to_owned(),
            pointer: "/repository".to_owned(),
        };
        let mut calls = 0;
        let admitted = retry_claim_on_conflict(true, || {
            calls += 1;
            if calls == 1 {
                Err(conflict())
            } else {
                Ok(serde_json::json!({"ok": true}))
            }
        });
        assert!(
            admitted.is_ok(),
            "an unrelated append in between: admitted on the second attempt"
        );
        assert_eq!(calls, 2);
        let mut calls = 0;
        let bounded = retry_claim_on_conflict(true, || {
            calls += 1;
            Err(conflict())
        });
        assert_eq!(bounded.unwrap_err().code, "GHE001_SEQUENCE_CONFLICT");
        assert_eq!(
            calls, CLAIM_ATTEMPTS,
            "bounded at {CLAIM_ATTEMPTS} attempts"
        );
        let mut calls = 0;
        let refused = retry_claim_on_conflict(true, || {
            calls += 1;
            Err(super::signal_invalid("held", "/signal/description/taskId"))
        });
        assert!(refused.is_err());
        assert_eq!(calls, 1, "a holder refusal is not retried");
        let mut calls = 0;
        let heartbeat = retry_claim_on_conflict(false, || {
            calls += 1;
            Err(conflict())
        });
        assert!(heartbeat.is_err());
        assert_eq!(calls, 1, "only a claim retries");
    }

    /// #1309 card 1c: a passing preview is recorded only by the runner that played it. The public
    /// signal transport refuses the kind whatever actor it carries, the runner's own included, so
    /// no HTTP, CLI or MCP caller can ask for a preview record. Cost: one temp directory.
    #[test]
    fn the_public_signal_transport_refuses_a_preview_record() {
        use crate::commands::journey_owner::{
            OWNER_EXECUTION, PREVIEW_RUNNER, PREVIEWED_KIND, PREVIEWED_PROTOCOL,
            previewed_signal_id,
        };
        let dir = tempfile::tempdir().unwrap();
        let digest = format!("sha256:{}", "b".repeat(64));
        let commit = "c".repeat(40);
        let record = serde_json::json!({
            "id": previewed_signal_id("checkout", &digest, &commit), "type": PREVIEWED_KIND,
            "severity": "low", "source": {"type": "node", "id": PREVIEW_RUNNER},
            "description": serde_json::json!({"protocol": PREVIEWED_PROTOCOL, "flowId": "checkout",
                "digest": digest, "scopeCommit": commit, "result": "pass",
                "evidenceSha256": "d".repeat(64), "runnerSha256": "e".repeat(64),
                "version": "0.1.1"}).to_string(),
            "evidence": ["journey-flow:checkout"], "emittedAt": "2026-10-18T00:00:00Z",
        });
        for actor in [
            PersistedActor::new(
                graphhelm_protocols::PersistedActorType::System,
                graphhelm_protocols::ActorId::parse(PREVIEW_RUNNER).unwrap(),
            ),
            super::super::owner_actor(),
        ] {
            let refused = execute(
                dir.path(),
                Some(OWNER_EXECUTION),
                record.to_string().as_bytes(),
                Some(&dir.path().join("evidence.json")),
                actor,
                OpaqueId::parse("preview-record-key").unwrap(),
                None,
                &[],
            )
            .unwrap_err();
            assert_eq!(refused.pointer, "/signal/type", "{}", refused.message);
        }
    }

    /// #3167: the approval gate reads these records, so no HTTP, CLI or MCP caller can send one,
    /// whatever actor it carries. Credible defect: a kind left off the transport's reserved list
    /// lets a session file the sabotage record it never ran.
    #[test]
    fn the_public_signal_transport_refuses_the_journey_gate_records() {
        use crate::commands::journey_challenge::{
            CHALLENGE_RECORDER, CHALLENGED_KIND, SABOTAGE_RUNNER, SABOTAGED_KIND, WAIVED_KIND,
        };
        use crate::commands::journey_owner::OWNER_EXECUTION;
        let dir = tempfile::tempdir().unwrap();
        for (kind, tool) in [
            (CHALLENGED_KIND, Some(CHALLENGE_RECORDER)),
            (SABOTAGED_KIND, Some(SABOTAGE_RUNNER)),
            (WAIVED_KIND, None),
        ] {
            let record = serde_json::json!({
                "id": "gate-record", "type": kind, "severity": "low",
                "source": {"type": "node", "id": "journey"}, "description": "{}",
                "evidence": ["journey-flow:checkout"], "emittedAt": "2026-10-18T00:00:00Z",
            });
            let actor = tool.map_or_else(super::super::owner_actor, |tool| {
                PersistedActor::new(
                    graphhelm_protocols::PersistedActorType::System,
                    graphhelm_protocols::ActorId::parse(tool).unwrap(),
                )
            });
            let refused = execute(
                dir.path(),
                Some(OWNER_EXECUTION),
                record.to_string().as_bytes(),
                Some(&dir.path().join("evidence.json")),
                actor,
                OpaqueId::parse("gate-record-key").unwrap(),
                None,
                &[],
            )
            .unwrap_err();
            assert_eq!(
                refused.pointer, "/signal/type",
                "{kind}: {}",
                refused.message
            );
        }
    }

    #[test]
    fn attachments_without_a_keyring_are_refused_before_the_store_opens() {
        let dir = tempfile::tempdir().unwrap();
        let image = ImageAttachment {
            media_type: "image/png",
            bytes: vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
        };
        let refused = execute(
            &dir.path().join("absent"),
            None,
            b"{}",
            Some(&dir.path().join("evidence.json")),
            owner_actor(),
            OpaqueId::parse("key").ok().unwrap(),
            None,
            &[image],
        )
        .err()
        .unwrap();
        assert_eq!(refused.pointer, "/attachments");
        assert_eq!(refused.code, super::super::SIGNAL_INVALID_CODE);
        assert!(!dir.path().join("absent").exists());
    }
}
