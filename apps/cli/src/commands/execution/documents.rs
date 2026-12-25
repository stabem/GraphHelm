//! Registered project documents. Free-form edit reasons stay in sealed signal evidence.
use std::collections::BTreeSet;
use std::io::Read;
use std::path::Path;

use graphhelm_events::{EvidenceOpener, EvidenceRead};
use graphhelm_execution::tasks::{Verdict, valid_repo};
use graphhelm_protocols::{EventKind, EvidenceId, OpaqueId, PersistedActor};
use graphhelm_tool_host::documents::{DocumentError, ProjectDocuments};
use serde::{Deserialize, Serialize};

use super::{Failure, argument, delivery, execution_state, repository_failure, signal};
use crate::commands::event_store;

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct DocumentReference {
    pub(crate) evidence_id: String,
    pub(crate) index: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SaveDocument {
    pub(crate) document: DocumentReference,
    pub(crate) content: String,
    pub(crate) expected_sha256: String,
    pub(crate) reason: String,
    pub(crate) idempotency_key: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OwnerDocumentEdit {
    actor: PersistedActor,
    project_id: String,
    path: String,
    before_sha256: String,
    after_sha256: String,
    reason: String,
    document: DocumentReference,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OwnerDocumentIntent {
    edit: OwnerDocumentEdit,
    runs: Vec<String>,
}

pub(crate) fn run_read(
    events: &Path,
    execution: &str,
    project: &Path,
    evidence: &str,
    index: usize,
    keyring: &Path,
    key_id: &str,
) -> crate::output::Outcome {
    super::finish(
        "execution.document_read",
        read(
            events,
            execution,
            project,
            &DocumentReference {
                evidence_id: evidence.to_owned(),
                index,
            },
            &signal::SignalKeyring {
                directory: keyring.to_owned(),
                key_id: key_id.to_owned(),
            },
        ),
        |v| v,
    )
}

pub(crate) fn run_save(
    events: &Path,
    execution: &str,
    project: &Path,
    edit: &Path,
    keyring: &Path,
    key_id: &str,
) -> crate::output::Outcome {
    let result = (|| {
        let mut bytes = Vec::new();
        std::fs::File::open(edit)
            .and_then(|file| file.take(800_001).read_to_end(&mut bytes))
            .map_err(|_| argument("the edit request could not be read", "/edit"))?;
        if bytes.len() > 800_000 {
            return Err(argument("the edit request is too large", "/edit"));
        }
        let request = serde_json::from_slice(&bytes)
            .map_err(|_| argument("invalid edit request", "/edit"))?;
        save(
            events,
            execution,
            project,
            &request,
            super::owner_actor(),
            &signal::SignalKeyring {
                directory: keyring.to_owned(),
                key_id: key_id.to_owned(),
            },
        )
    })();
    super::finish("execution.document_save", result, |v| v)
}

fn document_failure(error: DocumentError) -> Failure {
    execution_state(
        &error.to_string(),
        if error == DocumentError::Conflict {
            "/expectedSha256"
        } else {
            "/document"
        },
    )
}

/// A correction is validated over exactly the history whose next sequence is pinned at append.
pub(crate) fn admit_benchmark_proof(
    value: &serde_json::Value,
    actor: &PersistedActor,
    execution: &str,
    history: &[graphhelm_protocols::EventEnvelope],
    store: &graphhelm_events::LocalEventRepository,
    scope: &graphhelm_protocols::RepositoryScope,
    keyring: &signal::SignalKeyring,
) -> Result<Option<super::tasks::ProofRecord>, Failure> {
    let refused = |message: &str| super::signal_invalid(message, "/signal/description");
    if value
        .pointer("/source/id")
        .and_then(serde_json::Value::as_str)
        != Some(actor.id().as_str())
    {
        return Err(refused("proof source must match its authenticated signer"));
    }
    let proof = graphhelm_execution::tasks::BenchmarkProof::parse(
        value["description"]
            .as_str()
            .ok_or_else(|| refused("proof document is missing"))?,
    )
    .map_err(|message| refused(&message))?;
    let digest = super::tasks::proof_digest(&proof)?;
    if value["id"].as_str() != Some(format!("proof-{}", &digest[..58]).as_str()) {
        return Err(refused(
            "proof signal identity must match its canonical declaration",
        ));
    }
    let catalog = super::tasks::proof_catalog(
        store,
        scope,
        history,
        execution,
        keyring,
        &crate::commands::tasks_read_budget(),
    )?;
    if catalog.rejected > 0 || catalog.unsupported > 0 {
        return Err(refused("proof history is incomplete or unsupported"));
    }
    let repo = catalog
        .repository(proof.task_id.as_str())?
        .ok_or_else(|| refused("proof requires an authenticated task claim with a repository"))?;
    proof
        .validate_bindings(&graphhelm_execution::tasks::BenchmarkProofBindings {
            execution_id: execution.to_owned(),
            project_id: scope.project_id().as_str().to_owned(),
            repo: repo.clone(),
            task_id: proof.task_id.as_str().to_owned(),
            lane: actor.id().as_str().to_owned(),
            run_id: proof.run_id.clone(),
            harness_commit: proof.harness_commit.clone(),
        })
        .map_err(|message| refused(&message))?;
    validate_not_retired(actor.id().as_str(), history, Some((store, scope, keyring)))?;
    if let Some(existing) = catalog.record(&digest)? {
        return Ok(Some(existing.as_ref().clone()));
    }
    if let Some(predecessor) = &proof.predecessor {
        let previous = catalog
            .record(predecessor)?
            .ok_or_else(|| refused("predecessor is not a verified proof in this execution"))?;
        let old = &previous.proof;
        if old.lane != proof.lane
            || old.task_id != proof.task_id
            || old.repo != proof.repo
            || old.project_id != proof.project_id
            || old.execution_id != proof.execution_id
            || old.run_id != proof.run_id
            || old.harness_commit != proof.harness_commit
        {
            return Err(refused(
                "correction must preserve predecessor subject and original signer",
            ));
        }
        if catalog.has_successor(predecessor)? {
            return Err(refused("predecessor already has a correction"));
        }
    }
    Ok(None)
}

/// #386 (journey-first spec §7): a `task.*` signal carries one `graphhelm-task-event-v1` document
/// in its description (`task-event.schema.json` in the development-contracts package), and it is
/// recorded by the lane it names. The identity check runs for `task.*` only: today every lane signs
/// as `agent-chat` and names itself in `source.id`, so refusing every mismatch would cut off all
/// live lanes before each sets its own `GRAPHHELM_ACTOR`.
pub(crate) fn validate_task_event(
    value: &serde_json::Value,
    actor: &PersistedActor,
    history: &[graphhelm_protocols::EventEnvelope],
    evidence: Option<(
        &graphhelm_events::LocalEventRepository,
        &graphhelm_protocols::RepositoryScope,
        &signal::SignalKeyring,
    )>,
) -> Result<(), Failure> {
    let Some(kind) = value["type"]
        .as_str()
        .filter(|kind| kind.starts_with("task."))
    else {
        return Ok(());
    };
    let invalid = || {
        super::signal_invalid(
            "a task.* signal carries one graphhelm-task-event-v1 document for its kind",
            "/signal/description",
        )
    };
    if kind == "task.proof_recorded" {
        return Err(super::signal_invalid(
            "benchmark proofs require atomic signal admission",
            "/signal/type",
        ));
    }
    let actor_id = actor.id().as_str();
    if value
        .pointer("/source/id")
        .and_then(serde_json::Value::as_str)
        != Some(actor_id)
    {
        return Err(Failure {
            code: crate::error_codes::GHCLI038_ACTOR_MISMATCH,
            message: "a task.* signal's source.id must be the actor that records it".to_owned(),
            pointer: "/signal/source/id".to_owned(),
        });
    }
    let text = value["description"].as_str().ok_or_else(invalid)?;
    if text.len() > 8192 {
        return Err(invalid());
    }
    let document: serde_json::Value = serde_json::from_str(text).map_err(|_| invalid())?;
    // #419: the lane, reviewer or merger a record names is an identity, refused as one (DELIVERY.md
    // "Task records"), before the shape check, so a wrong name is never reported as a wrong shape.
    // #1193: a release signed by `graphhelm` (the Stop reconciler) names the lane whose claim
    // lapsed, so its identity is the signer, not the named lane; `releasedBy` says so and is
    // refused for every other signer below, in the shape check.
    let graphhelm_release =
        kind == "task.released" && document["releasedBy"].as_str() == Some("graphhelm");
    // An owner release names the slice by its key; the owner signs and names itself in
    // `releasedBy`, and `lane` is the slice's lane.
    let key_release = kind == "task.released" && document.get("sliceKey").is_some();
    let owner = actor.actor_type() == graphhelm_protocols::PersistedActorType::Owner;
    let identity = match kind {
        "task.released" if graphhelm_release || key_release => Some("releasedBy"),
        "task.claimed"
        | "task.planned"
        | "task.released"
        | "task.heartbeat"
        | "task.pr_opened"
        | "task.journey_frames"
        | "task.critic_verdict" => Some("lane"),
        "task.journey_qa" => Some("by"),
        "task.review_verdict" | "task.review_activity" => Some("reviewer"),
        "task.merged" => Some("merger"),
        "task.request_recorded" => Some("recordedBy"),
        "task.request_linked" => Some("linkedBy"),
        _ => None,
    };
    if let Some(field) = identity
        && let Some(named) = document[field].as_str()
        && named != actor_id
    {
        return Err(Failure {
            code: crate::error_codes::GHCLI038_ACTOR_MISMATCH,
            message: format!("a {kind} record's {field} must be the actor that records it"),
            pointer: format!("/signal/description/{field}"),
        });
    }
    let count = |key: &str| document[key].as_u64().filter(|n| *n > 0).is_some();
    let sha = |key: &str| {
        document[key].as_str().is_some_and(|s| {
            (7..=64).contains(&s.len()) && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
    };
    let short = |key: &str, max: usize| {
        document[key]
            .as_str()
            .is_some_and(|s| !s.is_empty() && s.len() <= max && !s.chars().any(char::is_control))
    };
    let is_actor = |key: &str| document[key].as_str() == Some(actor_id);
    // #420: optional `owner/name`, the same rule as `task-event.schema.json` `$defs.repo`.
    let repo = || {
        document
            .get("repo")
            .is_none_or(|repo| repo.as_str().is_some_and(valid_repo))
    };
    // #477: optional `title` / `summary` on claimed and pr_opened, the schema's `$defs` limits.
    // CHARACTERS, as JSON Schema's `maxLength` and the recipe count them, not UTF-8 bytes: an
    // accented title within the limit would otherwise be refused and the record lost (#486 review).
    let words = || {
        let within = |key: &str, max: usize| {
            document.get(key).is_none_or(|value| {
                value.as_str().is_some_and(|s| {
                    !s.is_empty() && s.chars().count() <= max && !s.chars().any(char::is_control)
                })
            })
        };
        within("title", 200) && within("summary", 300)
    };
    let numbers = |key: &str| {
        document[key]
            .as_array()
            .is_some_and(|items| items.iter().all(|n| n.as_u64().is_some_and(|n| n > 0)))
    };
    let ids = |key: &str| {
        document[key].as_array().is_some_and(|items| {
            items
                .iter()
                .all(|id| id.as_str().is_some_and(|id| OpaqueId::parse(id).is_ok()))
        })
    };
    let common = document["schema"] == "graphhelm-task-event-v1"
        && document["taskId"]
            .as_str()
            .is_some_and(|id| OpaqueId::parse(id).is_ok())
        && count("revision")
        && short("at", 64);
    // #480: the keel plan's decided classes (1-4, distinct), its review count and proof, and the
    // critic it gets (#467), the same bounds as `task-event.schema.json`.
    let classes = || {
        document["classes"].as_array().is_some_and(|items| {
            !items.is_empty()
                && items.len() <= 4
                && items.iter().enumerate().all(|(at, class)| {
                    matches!(
                        class.as_str(),
                        Some("docs" | "code" | "user_visible" | "invariant")
                    ) && !items[..at].contains(class)
                })
        })
    };
    let critic = || {
        let critic = &document["critic"];
        critic.as_object().is_some_and(|object| {
            object
                .keys()
                .all(|key| matches!(key.as_str(), "mode" | "passScore" | "maxRounds"))
        }) && matches!(critic["mode"].as_str(), Some("none" | "design"))
            && critic["passScore"]
                .as_u64()
                .is_some_and(|n| (1..=10).contains(&n))
            && critic["maxRounds"]
                .as_u64()
                .is_some_and(|n| (1..=5).contains(&n))
    };
    // The same shapes as the schema's six `oneOf` branches, unknown keys refused alike.
    let (fields, keys): (bool, &[&str]) = match kind {
        "task.claimed" => (
            count("issue")
                && is_actor("lane")
                && short("branch", 256)
                && (document.get("plan").is_none() || document["plan"].is_object())
                && repo()
                && words()
                // #86: an optional claimant report, not a verified delegation.
                && document.get("assignedBy").is_none_or(|value| {
                    value.as_str().is_some_and(|assigner| {
                        !assigner.is_empty()
                            && assigner.chars().count() <= 128
                            && !assigner.chars().any(char::is_control)
                            && assigner != actor_id
                    })
                })
                // #514: the issue whose work turned this task up; optional, a positive number.
                && (document.get("parent").is_none() || count("parent"))
                // #577: the journeys the issue serves; optional, the same ids as pr_opened.
                && (document.get("journeys").is_none() || ids("journeys"))
                // #1193: the lease, 60 s to a day; absent means the fold's default (1800 s).
                && document.get("leaseSeconds").is_none_or(|value| {
                    value.as_u64().is_some_and(|n| (300..=86400).contains(&n))
                })
                // #1851: the lane's own kind and model, the fold's rule.
                && document.get("agentKind").is_none_or(|value| {
                    value
                        .as_str()
                        .is_some_and(graphhelm_execution::tasks::is_agent_kind)
                })
                && document.get("agentModel").is_none_or(|value| {
                    value
                        .as_str()
                        .is_some_and(graphhelm_execution::tasks::is_agent_model)
                })
                // #2298: opt-in parallel slice; only `true` means anything.
                && document
                    .get("parallel")
                    .is_none_or(|value| value == &serde_json::Value::Bool(true)),
            &[
                "issue",
                "lane",
                "branch",
                "plan",
                "repo",
                "title",
                "summary",
                "parent",
                "journeys",
                "assignedBy",
                "leaseSeconds",
                "agentKind",
                "agentModel",
                "parallel",
            ],
        ),
        "task.released" if key_release => (
            owner
                && !graphhelm_release
                && short("sliceKey", 256)
                && short("lane", 128)
                && document
                    .get("reassignedTo")
                    .is_none_or(|_| short("reassignedTo", 128))
                && document.get("claimSequence").is_none()
                && is_actor("releasedBy")
                && document["reason"].as_str().is_some_and(|reason| {
                    !reason.is_empty()
                        && reason.chars().count() <= 500
                        && !reason.chars().any(char::is_control)
                }),
            &["lane", "sliceKey", "reason", "releasedBy", "reassignedTo"],
        ),
        "task.lane_retired" => (
            owner
                && document["lanes"].as_array().is_some_and(|lanes| {
                    (1..=64).contains(&lanes.len())
                        // An owner retiring its own id could never sign the restore.
                        && lanes.iter().all(|lane| lane.as_str() != Some(actor_id))
                        && lanes.iter().all(|lane| {
                            lane.as_str().is_some_and(|lane| {
                                !lane.is_empty()
                                    && lane.chars().count() <= 128
                                    && !lane.chars().any(char::is_control)
                            })
                        })
                })
                && document["retired"].is_boolean()
                && document["reason"].as_str().is_some_and(|reason| {
                    !reason.is_empty()
                        && reason.chars().count() <= 500
                        && !reason.chars().any(char::is_control)
                }),
            &["lanes", "retired", "reason"],
        ),
        "task.released" => (
            count("claimSequence")
                // #1193: the lane releases its own claim, or `graphhelm` releases a lapsed claim
                // of the lane it names; `releasedBy` with any other signer or value is refused.
                && (if graphhelm_release {
                    actor_id == "graphhelm" && document["lane"].as_str().is_some_and(|lane| lane != "graphhelm")
                } else {
                    document.get("releasedBy").is_none() && is_actor("lane")
                })
                && document["reason"].as_str().is_some_and(|reason| {
                    !reason.is_empty()
                        && reason.chars().count() <= 500
                        && !reason.chars().any(char::is_control)
                }),
            &["lane", "claimSequence", "reason", "releasedBy"],
        ),
        // #1556: an optional reason says what the waiting lane is waiting on (same bounds as a
        // release reason); absent, the heartbeat is exactly as before.
        "task.heartbeat" => (
            is_actor("lane")
                && (document.get("reason").is_none()
                    || document["reason"].as_str().is_some_and(|reason| {
                        !reason.is_empty()
                            && reason.chars().count() <= 500
                            && !reason.chars().any(char::is_control)
                    })),
            &["lane", "reason"],
        ),
        "task.planned" => (
            is_actor("lane")
                && classes()
                && document["reviews"]
                    .as_u64()
                    .is_some_and(|n| (1..=5).contains(&n))
                && matches!(
                    document["proof"].as_str(),
                    Some("none" | "tests" | "journey" | "both")
                )
                && critic()
                && document.get("summary").is_some()
                && words()
                // #1797: optional card paths, the schema's `$defs.paths`.
                && document
                    .get("paths")
                    .is_none_or(|paths| graphhelm_execution::tasks::planned_paths(paths).is_some()),
            &[
                "lane", "classes", "reviews", "proof", "critic", "summary", "paths",
            ],
        ),
        "task.pr_opened" => (
            count("pr")
                && sha("headSha")
                && ids("journeys")
                && is_actor("lane")
                && repo()
                && words(),
            &[
                "pr", "headSha", "journeys", "lane", "repo", "title", "summary",
            ],
        ),
        "task.review_assigned" => (
            count("pr")
                && sha("headSha")
                && short("reviewer", 128)
                && matches!(document["ordinal"].as_u64(), Some(1 | 2)),
            &["pr", "headSha", "reviewer", "ordinal"],
        ),
        "task.review_activity" => (
            count("pr")
                && repo()
                && document.get("repo").is_some()
                && sha("headSha")
                && document["headSha"]
                    .as_str()
                    .is_some_and(|head| head.len() == 40)
                && is_actor("reviewer")
                && count("reviewContextSequence")
                && match document["activity"].as_str() {
                    Some("waiting") => document["reason"].as_str().is_some_and(|reason| {
                        !reason.trim().is_empty()
                            && reason.chars().count() <= 500
                            && !reason.chars().any(char::is_control)
                    }),
                    Some("started" | "resumed") => document.get("reason").is_none(),
                    _ => false,
                },
            &[
                "repo",
                "pr",
                "headSha",
                "reviewer",
                "reviewContextSequence",
                "activity",
                "reason",
            ],
        ),
        "task.review_verdict" => (
            count("pr")
                && sha("headSha")
                && is_actor("reviewer")
                && document["verdict"]
                    .as_str()
                    .and_then(Verdict::from_word)
                    .is_some()
                && short("commentUrl", 512),
            &["pr", "headSha", "reviewer", "verdict", "commentUrl"],
        ),
        "task.merged" => (
            count("pr") && sha("mergeSha") && numbers("closes") && is_actor("merger"),
            &["pr", "mergeSha", "closes", "merger"],
        ),
        "task.closed" => (
            count("pr")
                && matches!(
                    document["reason"].as_str(),
                    Some("superseded" | "abandoned")
                )
                && count("by")
                // #1544: the Stop reconciler records a close it observed, not one it made.
                && document.get("observed").is_none_or(|value| value == &serde_json::Value::Bool(true)),
            &["pr", "reason", "by", "observed"],
        ),
        // #467: one round of the blind design critic. Running out of rounds is never a pass: the
        // verdict must agree with the score and the round, so `pass` needs the pass score,
        // `revise` needs a round left, and the last round below the pass score is `exhausted`.
        "task.critic_verdict" => {
            let bounded = |key: &str, low: u64, high: u64| {
                document[key].as_u64().filter(|n| (low..=high).contains(n))
            };
            let consistent = match (
                bounded("round", 1, 5),
                bounded("score", 0, 10),
                bounded("passScore", 1, 10),
                bounded("maxRounds", 1, 5),
                document["verdict"].as_str(),
            ) {
                (Some(round), Some(score), Some(pass), Some(max), Some(verdict)) => {
                    round <= max
                        && match verdict {
                            "pass" => score >= pass,
                            "revise" => score < pass && round < max,
                            "exhausted" => score < pass && round == max,
                            _ => false,
                        }
                }
                _ => false,
            };
            // CHARACTERS, as the schema's `maxLength` counts them, not UTF-8 bytes (the #486
            // rule): an accented reason within the limit must not lose the round.
            let prose = |value: &serde_json::Value, max: usize| {
                value.as_str().is_some_and(|text| {
                    !text.is_empty()
                        && text.chars().count() <= max
                        && !text.chars().any(char::is_control)
                })
            };
            let reasons = document["reasons"].as_array().is_some_and(|items| {
                (1..=8).contains(&items.len()) && items.iter().all(|item| prose(item, 500))
            });
            (
                consistent && prose(&document["designRef"], 256) && is_actor("lane") && reasons,
                &[
                    "round",
                    "score",
                    "passScore",
                    "maxRounds",
                    "verdict",
                    "designRef",
                    "lane",
                    "reasons",
                ],
            )
        }
        // #1469: the open wave issues the recorder read, at most 25 (8 KiB), each a number, a
        // title (the schema's `$defs.title`) and when it was opened.
        "task.queued" => (
            repo()
                && document["issues"].as_array().is_some_and(|items| {
                    items.len() <= 25
                        && items.iter().all(|item| {
                            item.as_object().is_some_and(|object| {
                                object.keys().all(|key| {
                                    matches!(key.as_str(), "issue" | "title" | "openedAt")
                                })
                            }) && item["issue"].as_u64().is_some_and(|n| n > 0)
                                && item["title"].as_str().is_some_and(|s| {
                                    !s.is_empty()
                                        && s.chars().count() <= 200
                                        && !s.chars().any(char::is_control)
                                })
                                && item["openedAt"].as_str().is_some_and(|s| {
                                    !s.is_empty()
                                        && s.len() <= 64
                                        && !s.chars().any(char::is_control)
                                })
                        })
                }),
            &["repo", "issues"],
        ),
        // #1792: an owner request and the issues opened for it; neither opens a slice.
        "task.request_recorded" => (
            document["requestId"]
                .as_str()
                .is_some_and(|id| OpaqueId::parse(id).is_ok())
                && document["ask"]
                    .as_str()
                    .is_some_and(|ask| !ask.trim().is_empty() && ask.chars().count() <= 2000)
                && words()
                && is_actor("recordedBy"),
            &["requestId", "ask", "title", "recordedBy"],
        ),
        // #2232: `requestExecutionId` names another run of this project that recorded the request.
        "task.request_linked" => (
            document["requestId"]
                .as_str()
                .is_some_and(|id| OpaqueId::parse(id).is_ok())
                && document.get("requestExecutionId").is_none_or(|run| {
                    run.as_str()
                        .is_some_and(|run| OpaqueId::parse(run).is_ok() && run.len() <= 128)
                })
                && count("issue")
                && is_actor("linkedBy"),
            &["requestId", "requestExecutionId", "issue", "linkedBy"],
        ),
        // #1839: one PNG per screen rides on the signal; signal.rs pairs them with `screens`.
        "task.journey_frames" => (
            count("pr")
                && sha("headSha")
                && document["journey"]
                    .as_str()
                    .is_some_and(|id| OpaqueId::parse(id).is_ok())
                && matches!(document["result"].as_str(), Some("pass" | "fail"))
                && document.get("ranAt").is_none_or(|_| short("ranAt", 64))
                && journey_screens(&document["screens"]).is_some()
                && is_actor("lane"),
            &[
                "pr", "headSha", "journey", "result", "ranAt", "screens", "lane",
            ],
        ),
        // #2940: a flow handed to journey QA, or the QA's answer; `by` is the recorder. Who may
        // record which verdict is judged against the slice in `validate_journey_qa`.
        "task.journey_qa" => (
            document["flow"]
                .as_str()
                .is_some_and(|id| OpaqueId::parse(id).is_ok())
                && graphhelm_execution::tasks::JourneyQaVerdict::parse(
                    document["verdict"].as_str().unwrap_or_default(),
                )
                .is_some()
                && document
                    .get("digest")
                    .is_none_or(|digest| graphhelm_execution::tasks::qa_digest(digest).is_some())
                && is_actor("by"),
            &["flow", "verdict", "digest", "by"],
        ),
        _ => (false, &[]),
    };
    let known = document.as_object().is_some_and(|object| {
        object.keys().all(|key| {
            matches!(key.as_str(), "schema" | "taskId" | "revision" | "at")
                || keys.contains(&key.as_str())
        })
    });
    if common && fields && known {
        // Review activity reuses its one verified view for retirement and historical/new-write
        // admission in signal.rs, before any acknowledgement or evidence write.
        if kind != "task.review_activity" {
            validate_not_retired(actor_id, history, evidence)?;
        }
        if key_release {
            return validate_key_release(&document, history, evidence);
        }
        if kind == "task.claimed" {
            validate_claim_holder(&document, actor_id, history, evidence)?;
        }
        if kind == "task.heartbeat" {
            validate_heartbeat(&document, actor_id, history, evidence, chrono::Utc::now())?;
        }
        if kind == "task.request_linked" {
            validate_request_known(&document, history, evidence)?;
        }
        if kind == "task.journey_frames" {
            validate_journey_frames(&document, actor_id, history, evidence)?;
        }
        if kind == "task.journey_qa" {
            validate_journey_qa(&document, actor_id, history, evidence)?;
        }
        if kind == "task.request_recorded" {
            validate_request_supersede(&document, actor_id, history, evidence)?;
        }
        if kind == "task.released" {
            let claim_sequence = document["claimSequence"].as_u64().expect("shape checked");
            let lane = document["lane"].as_str().expect("shape checked");
            let claim = history.iter().find(|event| event.sequence == claim_sequence && event.actor.id().as_str() == lane
                && matches!(&event.kind, EventKind::SignalRecorded(recorded) if recorded.kind == "task.claimed"));
            let Some(claim) = claim else {
                return Err(super::signal_invalid(
                    "a release must name this lane's existing claim sequence",
                    "/signal/description/claimSequence",
                ));
            };
            let Some(reference) = claim.evidence_refs.first() else {
                return Err(super::signal_invalid(
                    "the named claim has no task record",
                    "/signal/description/claimSequence",
                ));
            };
            let Some((store, scope, keyring)) = evidence else {
                return Err(super::signal_invalid(
                    "release admission requires the sealed claim record",
                    "/signal/description/claimSequence",
                ));
            };
            let EvidenceRead::Available(sealed) = store
                .sealed_evidence(scope, reference.evidence_id())
                .map_err(|error| super::repository_failure(&error))?
            else {
                return Err(super::signal_invalid(
                    "the named claim record is unavailable",
                    "/signal/description/claimSequence",
                ));
            };
            let opener = signal::open_sealer(keyring)?;
            let generation = signal::sealer_generation(keyring)?;
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|_| {
                    super::signal_invalid(
                        "the claim record could not be opened",
                        "/signal/description/claimSequence",
                    )
                })?;
            let plaintext = runtime
                .block_on(opener.open(scope.clone(), &sealed))
                .map_err(|_| {
                    super::signal_invalid(
                        "the claim record could not be opened",
                        "/signal/description/claimSequence",
                    )
                })?;
            let claim_doc: serde_json::Value = plaintext
                .expose(|bytes| serde_json::from_slice(bytes))
                .map_err(|_| {
                    super::signal_invalid(
                        "the claim record is invalid",
                        "/signal/description/claimSequence",
                    )
                })?;
            if claim_doc["type"] != "task.claimed"
                || claim_doc["source"]["id"] != lane
                || claim_doc["description"]
                    .as_str()
                    .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok())
                    .is_none_or(|doc| doc["taskId"] != document["taskId"] || doc["lane"] != lane)
            {
                return Err(super::signal_invalid(
                    "the release does not match its lane's task.claimed record",
                    "/signal/description/claimSequence",
                ));
            }
            let task_id = document["taskId"].as_str().expect("common shape checked");
            // A PR belongs to the oldest still-open claim of this lane and issue. A later
            // claim remains releasable even when an earlier claim's PR was recorded after it.
            let mut open_claims = Vec::new();
            let mut opened_prs = Vec::new();
            // #1193: a release signed by `graphhelm` ends the lane's claim too; it is kept here
            // only when its document names this lane (checked once the record is open).
            for event in history
                .iter()
                .filter(|event| event.actor.id().as_str() == lane || graphhelm_released(event))
            {
                let EventKind::SignalRecorded(recorded) = &event.kind else {
                    continue;
                };
                if !matches!(
                    recorded.kind.as_str(),
                    "task.claimed" | "task.pr_opened" | "task.released"
                ) {
                    continue;
                }
                let event_doc = (|| {
                    let reference = event.evidence_refs.first()?;
                    // #1560: opened once per process, not once per release.
                    let envelope = super::tasks::opened_envelope(
                        store,
                        scope,
                        &generation,
                        reference.evidence_id(),
                        recorded.envelope_sha256.as_str(),
                        |sealed| {
                            let plaintext =
                                runtime.block_on(opener.open(scope.clone(), sealed)).ok()?;
                            plaintext.expose(|bytes| serde_json::from_slice(bytes).ok())
                        },
                    )?;
                    envelope["description"]
                        .as_str()
                        .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok())
                })()
                .ok_or_else(|| {
                    super::signal_invalid(
                        "task history cannot be read; release refused",
                        "/signal/description/claimSequence",
                    )
                })?;
                if event_doc["taskId"] != task_id
                    || (event.actor.id().as_str() != lane && event_doc["lane"] != lane)
                {
                    continue;
                }
                match recorded.kind.as_str() {
                    "task.claimed" => open_claims.push(event.sequence),
                    "task.pr_opened" => {
                        if let Some(pr) = event_doc["pr"]
                            .as_u64()
                            .filter(|pr| !opened_prs.contains(pr))
                        {
                            opened_prs.push(pr);
                        } else {
                            continue;
                        }
                        if !open_claims.is_empty() {
                            open_claims.remove(0);
                        }
                    }
                    "task.released" => {
                        if let Some(released_at) = event_doc["claimSequence"].as_u64()
                            && open_claims.contains(&released_at)
                        {
                            open_claims.retain(|sequence| *sequence != released_at);
                        }
                    }
                    _ => unreachable!(),
                }
            }
            // #1556: a lane releases only its latest open claim; `graphhelm` (the reconciler, on
            // an issue GitHub reports closed) ends exactly the still-open claim it names, any of
            // them, so a lane's older claim cannot outlive its closed issue. The reason is
            // mandatory (shape check above) and recorded with the release.
            let releasable = if graphhelm_release {
                open_claims.contains(&claim_sequence)
            } else {
                open_claims.last().copied() == Some(claim_sequence)
            };
            if !releasable
                || claim_doc["description"]
                    .as_str()
                    .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok())
                    .is_none_or(|doc| doc["taskId"] != task_id)
            {
                return Err(super::signal_invalid(
                    "only the latest still-open pre-PR claim can be released; use closed for PRs",
                    "/signal/description/claimSequence",
                ));
            }
        }
        Ok(())
    } else {
        Err(invalid())
    }
}

/// #1193: a `task.released` recorded by the `graphhelm` actor (the Stop reconciler releasing a
/// lapsed claim). Both claim folds admit it beside the lane's own records and keep it only when
/// its document names the lane being folded.
/// #1220: a lane cannot claim a task another lane holds as an open pre-PR claim, unless the claim
/// names that holder in `assignedBy` (the holder hands it over), or (#2298) the claim says
/// `parallel: true` and names a branch no open claim of another lane is on. "Holds" is the projection's: the
/// fold the tasks route serves and the board draws (`graphhelm_execution::tasks`), read through the
/// process's shared record cache, so admission never disagrees with the board about who has an
/// issue. A run with no task records has nothing to hold; one with records needs the keyring to
/// read them, and a read that fails refuses the claim (fail closed, like release and heartbeat).
fn validate_claim_holder(
    document: &serde_json::Value,
    lane: &str,
    history: &[graphhelm_protocols::EventEnvelope],
    evidence: Option<(
        &graphhelm_events::LocalEventRepository,
        &graphhelm_protocols::RepositoryScope,
        &signal::SignalKeyring,
    )>,
) -> Result<(), Failure> {
    let pointer = "/signal/description/taskId";
    let any_task_record = history.iter().any(|event| {
        matches!(&event.kind, EventKind::SignalRecorded(recorded) if recorded.kind.starts_with("task."))
    });
    if !any_task_record {
        return Ok(());
    }
    let view = task_view(history, evidence, "claim", pointer)?;
    let task_id = document["taskId"].as_str().unwrap_or_default();
    // #2298: a claim with `parallel: true` is a second slice on its own branch, held back only by
    // an open claim of the same branch. Without it every open claim of another lane holds (#1220).
    let parallel_branch = (document["parallel"] == serde_json::Value::Bool(true))
        .then(|| document["branch"].as_str())
        .flatten();
    if let Some(slice) =
        super::tasks::holder(&view.tasks, &view.leases, task_id, lane, parallel_branch)
    {
        let holder = slice.lane.as_deref().unwrap_or_default();
        if document["assignedBy"].as_str() != Some(holder) {
            let claim = slice
                .claim_sequence
                .map_or_else(String::new, |sequence| format!(" (claim {sequence})"));
            return Err(super::signal_invalid(
                &format!(
                    "{task_id} is held by lane {holder}{claim}; a second lane's claim needs assignedBy: {holder}, the holder handing it over"
                ),
                pointer,
            ));
        }
    }
    Ok(())
}

/// #1839: the screens of a `task.journey_frames` record: 1 to 4 distinct ids, each a frame file
/// name the preview store would use (`[A-Za-z0-9._-]`, 1 to 128, no leading dot).
pub(crate) fn journey_screens(value: &serde_json::Value) -> Option<Vec<&str>> {
    let screens = value
        .as_array()
        .filter(|items| {
            (1..=graphhelm_execution::tasks::MAX_JOURNEY_FRAMES).contains(&items.len())
        })?
        .iter()
        .map(|item| {
            item.as_str().filter(|id| {
                !id.is_empty()
                    && id.len() <= 128
                    && !id.starts_with('.')
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let distinct: std::collections::BTreeSet<_> = screens.iter().collect();
    (distinct.len() == screens.len()).then_some(screens)
}

/// #1839: frames are recorded by the lane that opened the PR, for a journey that PR names, at the
/// PR's current head, while the slice is open. Anything else would show as Now what no PR head ran.
fn validate_journey_frames(
    document: &serde_json::Value,
    actor_id: &str,
    history: &[graphhelm_protocols::EventEnvelope],
    evidence: Option<(
        &graphhelm_events::LocalEventRepository,
        &graphhelm_protocols::RepositoryScope,
        &signal::SignalKeyring,
    )>,
) -> Result<(), Failure> {
    let view = task_view(
        history,
        evidence,
        "journey frames",
        "/signal/description/pr",
    )?;
    let pr = document["pr"].as_u64();
    let Some(slice) = view.tasks.iter().find(|slice| {
        slice.task_id == document["taskId"]
            && slice.pr == pr
            && slice.lane.as_deref() == Some(actor_id)
            && slice.is_open()
    }) else {
        return Err(super::signal_invalid(
            "journey frames need an open PR of this task that this lane opened",
            "/signal/description/pr",
        ));
    };
    if slice.head_sha.as_deref() != document["headSha"].as_str() {
        return Err(super::signal_invalid(
            "journey frames must be captured at the PR's current head",
            "/signal/description/headSha",
        ));
    }
    let journey = document["journey"].as_str().unwrap_or_default();
    if !slice.journeys.iter().any(|named| named == journey) {
        return Err(super::signal_invalid(
            &format!("PR {} names no journey {journey}", pr.unwrap_or_default()),
            "/signal/description/journey",
        ));
    }
    Ok(())
}

/// #2940: `requested` is the slice author's hand-off; `pass` and `reject` are another session's
/// answer, never the author's own (the author never judges its own flow). The slice is the one the
/// fold will put the record on (`journey_qa_slice`), so what is judged here is what is folded.
fn validate_journey_qa(
    document: &serde_json::Value,
    actor_id: &str,
    history: &[graphhelm_protocols::EventEnvelope],
    evidence: Option<(
        &graphhelm_events::LocalEventRepository,
        &graphhelm_protocols::RepositoryScope,
        &signal::SignalKeyring,
    )>,
) -> Result<(), Failure> {
    let view = task_view(
        history,
        evidence,
        "journey QA",
        "/signal/description/taskId",
    )?;
    let task_id = document["taskId"].as_str().unwrap_or_default();
    let Some(at) =
        graphhelm_execution::tasks::journey_qa_slice(view.tasks.iter().enumerate(), task_id)
    else {
        return Err(super::signal_invalid(
            "journey QA needs an open slice of this task",
            "/signal/description/taskId",
        ));
    };
    let is_author = view.tasks[at].lane.as_deref() == Some(actor_id);
    match document["verdict"].as_str() {
        Some("requested") if !is_author => Err(super::signal_invalid(
            "only the slice's author records that a flow was handed to journey QA",
            "/signal/description/verdict",
        )),
        Some("pass" | "reject") if is_author => Err(super::signal_invalid(
            "the slice's author never judges its own flow; the journey QA records pass or reject",
            "/signal/description/verdict",
        )),
        _ => Ok(()),
    }
}

/// #1792: a link names a request some earlier `task.request_recorded` recorded, read from the
/// same shared fold the tasks route serves, so admission and the requests route agree.
fn validate_request_known(
    document: &serde_json::Value,
    history: &[graphhelm_protocols::EventEnvelope],
    evidence: Option<(
        &graphhelm_events::LocalEventRepository,
        &graphhelm_protocols::RepositoryScope,
        &signal::SignalKeyring,
    )>,
) -> Result<(), Failure> {
    let pointer = "/signal/description/requestId";
    let request_id = document["requestId"].as_str().unwrap_or_default();
    if let Some(run) = document["requestExecutionId"].as_str() {
        return validate_request_known_elsewhere(run, request_id, history, evidence);
    }
    let view = task_view(history, evidence, "request link", pointer)?;
    if view.records.iter().any(|record| {
        record.kind == graphhelm_execution::tasks::TaskEventKind::RequestRecorded
            && record.request_id.as_deref() == Some(request_id)
    }) {
        return Ok(());
    }
    Err(super::signal_invalid(
        &format!(
            "request {request_id} was never recorded; record it with task.request_recorded first"
        ),
        pointer,
    ))
}

/// #2232: a link to a request another run recorded names a run of this project (the store this
/// Runtime serves, at this run's project scope) other than its own, whose own sealed task records
/// hold a `task.request_recorded` for that id. The named run is only read; the link is appended to
/// this run's journal, so both stay append-only and each run's projection is its own events.
fn validate_request_known_elsewhere(
    run: &str,
    request_id: &str,
    history: &[graphhelm_protocols::EventEnvelope],
    evidence: Option<(
        &graphhelm_events::LocalEventRepository,
        &graphhelm_protocols::RepositoryScope,
        &signal::SignalKeyring,
    )>,
) -> Result<(), Failure> {
    let pointer = "/signal/description/requestExecutionId";
    let Some((store, scope, keyring)) = evidence else {
        return Err(super::signal_invalid(
            "request link admission requires the sealed task records",
            pointer,
        ));
    };
    if history
        .first()
        .is_some_and(|event| event.stream_id.as_str() == run)
    {
        return Err(super::signal_invalid(
            "requestExecutionId names this run; omit it to link a request this run recorded",
            pointer,
        ));
    }
    let unknown = || {
        super::signal_invalid(
            &format!("run {run} of this project recorded no request {request_id}"),
            pointer,
        )
    };
    let (other_scope, _) = super::stream_of(run).map_err(|_| unknown())?;
    if other_scope.project_id() != scope.project_id() {
        return Err(unknown());
    }
    let other = store
        .read_replay_stream(&other_scope, run)
        .map_err(|_| unknown())?;
    if other.is_empty()
        || other
            .iter()
            .any(|event| event.scope.project_id() != scope.project_id())
    {
        return Err(unknown());
    }
    let view = task_view(
        &other,
        Some((store, &other_scope, keyring)),
        "request link",
        pointer,
    )?;
    if view.records.iter().any(|record| {
        record.kind == graphhelm_execution::tasks::TaskEventKind::RequestRecorded
            && record.request_id.as_deref() == Some(request_id)
    }) {
        return Ok(());
    }
    Err(unknown())
}

/// #1792 review: a request is superseded only by its first recorder with a higher revision; a
/// record from anyone else, or one that does not raise the revision, is refused so the ask the
/// owner gave cannot be rewritten while `recordedBy` still names them.
fn validate_request_supersede(
    document: &serde_json::Value,
    actor_id: &str,
    history: &[graphhelm_protocols::EventEnvelope],
    evidence: Option<(
        &graphhelm_events::LocalEventRepository,
        &graphhelm_protocols::RepositoryScope,
        &signal::SignalKeyring,
    )>,
) -> Result<(), Failure> {
    let request_id = document["requestId"].as_str().unwrap_or_default();
    let any_task_record = history.iter().any(|event| {
        matches!(&event.kind, EventKind::SignalRecorded(recorded) if recorded.kind == "task.request_recorded")
    });
    if !any_task_record {
        return Ok(());
    }
    let view = task_view(
        history,
        evidence,
        "request record",
        "/signal/description/requestId",
    )?;
    let current = graphhelm_execution::requests::requests(&view.records, &view.tasks)
        .into_iter()
        .find(|request| request.request_id == request_id);
    let Some(current) = current else {
        return Ok(());
    };
    if current.recorded_by != actor_id {
        return Err(super::signal_invalid(
            &format!(
                "request {request_id} was recorded by {}; only its recorder may supersede it",
                current.recorded_by
            ),
            "/signal/description/recordedBy",
        ));
    }
    if document["revision"].as_u64().unwrap_or(0) <= current.revision {
        return Err(super::signal_invalid(
            &format!(
                "request {request_id} is at revision {}; a superseding record needs a higher revision",
                current.revision
            ),
            "/signal/description/revision",
        ));
    }
    Ok(())
}

/// The tasks route's fold over `history`, read through the process's shared record cache, so
/// admission and the board agree. Fails closed: no keyring, or a read that fails, refuses `what`.
pub(super) fn task_view(
    history: &[graphhelm_protocols::EventEnvelope],
    evidence: Option<(
        &graphhelm_events::LocalEventRepository,
        &graphhelm_protocols::RepositoryScope,
        &signal::SignalKeyring,
    )>,
    what: &str,
    pointer: &str,
) -> Result<super::tasks::TasksView, Failure> {
    let Some((store, scope, keyring)) = evidence else {
        return Err(super::signal_invalid(
            &format!("{what} admission requires the sealed task records"),
            pointer,
        ));
    };
    let execution = history
        .first()
        .map(|event| event.stream_id.as_str().to_owned())
        .unwrap_or_default();
    let budget = crate::commands::tasks_read_budget();
    let key = super::tasks::cache_key(store.root(), &execution);
    super::tasks::with_shared_cache(&key, |cache| {
        super::tasks::read_history(store, scope, history, &execution, keyring, &budget, cache)
    })
    .map_err(|_| {
        super::signal_invalid(
            &format!("task history cannot be read; {what} refused"),
            pointer,
        )
    })
}

/// A lane the owner retired records nothing until a later `task.lane_retired` restores it. Read
/// only when the log holds a retirement, so a run without one pays nothing.
fn validate_not_retired(
    actor_id: &str,
    history: &[graphhelm_protocols::EventEnvelope],
    evidence: Option<(
        &graphhelm_events::LocalEventRepository,
        &graphhelm_protocols::RepositoryScope,
        &signal::SignalKeyring,
    )>,
) -> Result<(), Failure> {
    let any_retirement = history.iter().any(|event| {
        matches!(&event.kind, EventKind::SignalRecorded(recorded) if recorded.kind == "task.lane_retired")
    });
    if !any_retirement {
        return Ok(());
    }
    let pointer = "/signal/source/id";
    let view = task_view(history, evidence, "task record", pointer)?;
    if view.retired_lanes.iter().any(|lane| lane == actor_id) {
        return Err(super::signal_invalid(
            &format!(
                "lane {actor_id} is retired; the owner restores it with task.lane_retired retired: false"
            ),
            pointer,
        ));
    }
    Ok(())
}

/// An owner release by slice key names a slice the tasks route serves as open: that key, task
/// and lane, not released and not merged.
fn validate_key_release(
    document: &serde_json::Value,
    history: &[graphhelm_protocols::EventEnvelope],
    evidence: Option<(
        &graphhelm_events::LocalEventRepository,
        &graphhelm_protocols::RepositoryScope,
        &signal::SignalKeyring,
    )>,
) -> Result<(), Failure> {
    let pointer = "/signal/description/sliceKey";
    let view = task_view(history, evidence, "release", pointer)?;
    let open = view.tasks.iter().any(|slice| {
        slice.key == document["sliceKey"]
            && slice.task_id == document["taskId"]
            && slice.lane.as_deref() == document["lane"].as_str()
            && slice.is_open()
    });
    if !open {
        return Err(super::signal_invalid(
            "no open slice of this task and lane has that key; read the keys from the tasks route",
            pointer,
        ));
    }
    Ok(())
}

fn graphhelm_released(event: &graphhelm_protocols::EventEnvelope) -> bool {
    event.actor.id().as_str() == "graphhelm"
        && matches!(&event.kind, EventKind::SignalRecorded(recorded) if recorded.kind == "task.released")
}

fn validate_heartbeat(
    document: &serde_json::Value,
    lane: &str,
    history: &[graphhelm_protocols::EventEnvelope],
    evidence: Option<(
        &graphhelm_events::LocalEventRepository,
        &graphhelm_protocols::RepositoryScope,
        &signal::SignalKeyring,
    )>,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<(), Failure> {
    let pointer = "/signal/description";
    let invalid_history =
        || super::signal_invalid("task history cannot be read; heartbeat refused", pointer);
    let Some((store, scope, keyring)) = evidence else {
        return Err(invalid_history());
    };
    let opener = signal::open_sealer(keyring)?;
    let generation = signal::sealer_generation(keyring)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| invalid_history())?;
    let mut open_claims = Vec::new();
    let mut opened_prs = Vec::new();
    let mut last_heartbeat = None;
    // #1193: a release signed by `graphhelm` ends the lane's claim too (kept only when its
    // document names this lane, checked below).
    for event in history
        .iter()
        .filter(|event| event.actor.id().as_str() == lane || graphhelm_released(event))
    {
        let EventKind::SignalRecorded(recorded) = &event.kind else {
            continue;
        };
        if !matches!(
            recorded.kind.as_str(),
            "task.claimed" | "task.pr_opened" | "task.released" | "task.heartbeat"
        ) {
            continue;
        }
        let reference = event.evidence_refs.first().ok_or_else(invalid_history)?;
        // #1560: opened once per process, not once per heartbeat.
        let envelope = super::tasks::opened_envelope(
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
        .ok_or_else(invalid_history)?;
        if envelope["type"] != recorded.kind
            || envelope["source"]["id"] != event.actor.id().as_str()
        {
            return Err(invalid_history());
        }
        let record: serde_json::Value = envelope["description"]
            .as_str()
            .and_then(|text| serde_json::from_str(text).ok())
            .ok_or_else(invalid_history)?;
        if record["taskId"] != document["taskId"]
            || (event.actor.id().as_str() != lane && record["lane"] != lane)
        {
            continue;
        }
        match recorded.kind.as_str() {
            "task.claimed" => open_claims.push(event.sequence),
            "task.pr_opened" => {
                if let Some(pr) = record["pr"].as_u64().filter(|pr| !opened_prs.contains(pr)) {
                    opened_prs.push(pr);
                    if !open_claims.is_empty() {
                        open_claims.remove(0);
                    }
                }
            }
            "task.released" => {
                if let Some(sequence) = record["claimSequence"].as_u64() {
                    open_claims.retain(|claim| *claim != sequence);
                }
            }
            "task.heartbeat" => last_heartbeat = Some(*event.occurred_at.as_datetime()),
            _ => unreachable!(),
        }
    }
    // #1556: a task at the PR step is still this lane's work while its PR is open, so the PR's
    // author may heartbeat it too. Ended PRs are named by `task.merged` / `task.closed`, signed by
    // whoever merged or closed (another lane), so they are opened only in this case, only for this
    // task, and only to learn which of this lane's opened PRs have ended.
    let open_prs = if open_claims.is_empty() && !opened_prs.is_empty() {
        let mut open = opened_prs.clone();
        for event in history {
            let EventKind::SignalRecorded(recorded) = &event.kind else {
                continue;
            };
            if !matches!(recorded.kind.as_str(), "task.merged" | "task.closed") {
                continue;
            }
            let reference = event.evidence_refs.first().ok_or_else(invalid_history)?;
            let envelope = super::tasks::opened_envelope(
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
            .ok_or_else(invalid_history)?;
            let record: serde_json::Value = envelope["description"]
                .as_str()
                .and_then(|text| serde_json::from_str(text).ok())
                .ok_or_else(invalid_history)?;
            if record["taskId"] == document["taskId"]
                && let Some(pr) = record["pr"].as_u64()
            {
                open.retain(|opened| *opened != pr);
            }
        }
        open
    } else {
        Vec::new()
    };
    if open_claims.is_empty() && open_prs.is_empty() {
        return Err(super::signal_invalid(
            "heartbeat requires an open pre-PR claim or an open PR this lane opened",
            pointer,
        ));
    }
    if last_heartbeat.is_some_and(|previous| !heartbeat_cooldown_elapsed(previous, now)) {
        return Err(super::signal_invalid(
            "heartbeat is limited to one per 300 seconds",
            pointer,
        ));
    }
    Ok(())
}

fn heartbeat_cooldown_elapsed(
    previous: chrono::DateTime<chrono::Utc>,
    now: chrono::DateTime<chrono::Utc>,
) -> bool {
    now.signed_duration_since(previous) >= chrono::Duration::seconds(300)
}

/// #534 (#569 review): the reserved owner execution and the approval id space are the owner's.
/// Before any kind-specific check: nobody but the owner records into `graphhelm-owner`, and no
/// signal of another kind may take a `journey-approved-` id, so an agent cannot squat the id an
/// owner's later approval needs and block it. An approval outside the reserved execution is refused
/// too, so every approval lives where readers look.
pub(crate) fn validate_owner_execution(
    execution: Option<&str>,
    value: &serde_json::Value,
    actor: &PersistedActor,
) -> Result<(), Failure> {
    use crate::commands::journey_challenge::{
        CHALLENGE_RECORDER, CHALLENGED_KIND, SABOTAGE_RUNNER, SABOTAGED_KIND, WAIVED_KIND,
    };
    use crate::commands::journey_owner::{
        AGENT_APPROVED_KIND, APPROVED_KIND, MARK_KIND, OWNER_EXECUTION,
    };
    let reserved = execution == Some(OWNER_EXECUTION);
    let kind = value["type"].as_str().unwrap_or("");
    let id = value["id"].as_str().unwrap_or("");
    // Each owner record kind owns its id prefix (#534: approvals; slice 2: safe marks).
    let squats = |prefix: &str, owner_kind: &str| id.starts_with(prefix) && kind != owner_kind;
    let owner_kind = kind == APPROVED_KIND
        || kind == MARK_KIND
        || kind == AGENT_APPROVED_KIND
        || kind == crate::commands::journey_owner::DRAFTED_KIND
        || kind == crate::commands::journey_owner::PREVIEWED_KIND
        || kind == CHALLENGED_KIND
        || kind == SABOTAGED_KIND
        || kind == WAIVED_KIND;
    // #3167: `journey challenge` and `keel test sabotage` record as their own System actor.
    let by_tool = |tool_kind: &str, tool: &str| {
        kind == tool_kind
            && actor.actor_type() == graphhelm_protocols::PersistedActorType::System
            && actor.id().as_str() == tool
    };
    let journey_tool =
        by_tool(CHALLENGED_KIND, CHALLENGE_RECORDER) || by_tool(SABOTAGED_KIND, SABOTAGE_RUNNER);
    // #1309 card 1c: the preview runner records a passing preview as itself (System).
    let runner_preview = kind == crate::commands::journey_owner::PREVIEWED_KIND
        && actor.actor_type() == graphhelm_protocols::PersistedActorType::System
        && actor.id().as_str() == crate::commands::journey_owner::PREVIEW_RUNNER;
    // #1130: the one record an agent may add here is a reviewer's journey approval, whose own
    // validator binds it to its reviewer and refuses the flow's author.
    let agent_review = (kind == AGENT_APPROVED_KIND
        || kind == crate::commands::journey_owner::DRAFTED_KIND)
        && actor.actor_type() == graphhelm_protocols::PersistedActorType::Agent;
    if (reserved
        && actor.actor_type() != graphhelm_protocols::PersistedActorType::Owner
        && !agent_review
        && !runner_preview
        && !journey_tool)
        || squats("journey-approved-", APPROVED_KIND)
        || squats("journey-challenged-", CHALLENGED_KIND)
        || squats("journey-sabotaged-", SABOTAGED_KIND)
        || squats("journey-waived-", WAIVED_KIND)
        || squats("journey-agent-approved-", AGENT_APPROVED_KIND)
        || squats(
            "journey-drafted-",
            crate::commands::journey_owner::DRAFTED_KIND,
        )
        || squats("journey-safe-", MARK_KIND)
        || squats(
            "journey-previewed-",
            crate::commands::journey_owner::PREVIEWED_KIND,
        )
        || (kind == crate::commands::journey_owner::PREVIEWED_KIND && !runner_preview)
        || (owner_kind && !reserved)
    {
        return Err(super::signal_invalid(
            "the owner record execution and journey approval ids are the owner's",
            "/signal",
        ));
    }
    Ok(())
}

/// #534 slice 2: an owner's safe mark on a draft's edge (#518), with the same rules as an
/// approval: owner only, and an id that names exactly the flow, edge and digest it describes.
fn validate_journey_mark(value: &serde_json::Value, actor: &PersistedActor) -> Result<(), Failure> {
    use crate::commands::journey_owner::{MARK_PROTOCOL, mark_signal_id};
    let invalid = || {
        super::signal_invalid(
            "a safe mark is an owner-only record naming one flow, one edge and its digest",
            "/signal",
        )
    };
    if actor.actor_type() != graphhelm_protocols::PersistedActorType::Owner
        || value
            .pointer("/source/type")
            .and_then(serde_json::Value::as_str)
            != Some("user")
    {
        return Err(invalid());
    }
    let description: serde_json::Value = value["description"]
        .as_str()
        .and_then(|text| serde_json::from_str(text).ok())
        .ok_or_else(invalid)?;
    let flow = description["flowId"].as_str().unwrap_or("");
    let edge = description["edgeId"].as_str().unwrap_or("");
    let digest = description["digest"].as_str().unwrap_or("");
    let known = description.as_object().is_some_and(|object| {
        object
            .keys()
            .all(|key| matches!(key.as_str(), "protocol" | "flowId" | "edgeId" | "digest"))
    });
    if description["protocol"] != MARK_PROTOCOL
        || !known
        || OpaqueId::parse(flow).is_err()
        || edge.is_empty()
        || edge.len() > 128
        || edge.chars().any(char::is_control)
        || !digest.strip_prefix("sha256:").is_some_and(|h| {
            h.len() == 64 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
        || value["id"].as_str() != Some(mark_signal_id(flow, edge, digest).as_str())
    {
        return Err(invalid());
    }
    Ok(())
}

/// #1309 card 1c: a passing preview record names one flow, its digest and its scope commit, and
/// its id must be the one those three give, so a reader trusts the id without the envelope. The
/// actor is checked by `validate_owner_execution`.
fn validate_journey_preview(value: &serde_json::Value) -> Result<(), Failure> {
    use crate::commands::journey_owner::{PREVIEWED_PROTOCOL, previewed_signal_id};
    let invalid = || {
        super::signal_invalid(
            "a preview record names one flow, its digest and its scope commit",
            "/signal",
        )
    };
    let description: serde_json::Value = value["description"]
        .as_str()
        .and_then(|text| serde_json::from_str(text).ok())
        .ok_or_else(invalid)?;
    let hex = |text: &str, len: usize| {
        text.len() == len && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    };
    let flow = description["flowId"].as_str().unwrap_or("");
    let digest = description["digest"].as_str().unwrap_or("");
    let commit = description["scopeCommit"].as_str().unwrap_or("");
    let known = description.as_object().is_some_and(|object| {
        object.keys().all(|key| {
            matches!(
                key.as_str(),
                "protocol"
                    | "flowId"
                    | "digest"
                    | "scopeCommit"
                    | "result"
                    | "evidenceSha256"
                    | "runnerSha256"
                    | "version"
            )
        })
    });
    if description["protocol"] != PREVIEWED_PROTOCOL
        || !known
        || description["result"] != "pass"
        || OpaqueId::parse(flow).is_err()
        || !digest.strip_prefix("sha256:").is_some_and(|h| hex(h, 64))
        || !hex(commit, 40)
        || !description["evidenceSha256"]
            .as_str()
            .is_some_and(|h| hex(h, 64))
        || !description["runnerSha256"]
            .as_str()
            .is_some_and(|h| hex(h, 64))
        || !description["version"]
            .as_str()
            .is_some_and(|v| !v.is_empty() && v.len() <= 64)
        || value["id"].as_str() != Some(previewed_signal_id(flow, digest, commit).as_str())
    {
        return Err(invalid());
    }
    Ok(())
}

/// #534: an owner's journey approval. Only the owner records it, on any route (the agent session
/// token's `/signal` included), and its id must name exactly the flow and digest it describes,
/// so a reader can trust the id without opening the envelope.
fn validate_journey_approval(
    value: &serde_json::Value,
    actor: &PersistedActor,
) -> Result<(), Failure> {
    use crate::commands::journey_owner::{APPROVED_PROTOCOL, signal_id};
    let invalid = || {
        super::signal_invalid(
            "a journey approval is an owner-only record naming one flow and its digest",
            "/signal",
        )
    };
    if actor.actor_type() != graphhelm_protocols::PersistedActorType::Owner
        || value
            .pointer("/source/type")
            .and_then(serde_json::Value::as_str)
            != Some("user")
    {
        return Err(invalid());
    }
    let description: serde_json::Value = value["description"]
        .as_str()
        .and_then(|text| serde_json::from_str(text).ok())
        .ok_or_else(invalid)?;
    let flow = description["flowId"].as_str().unwrap_or("");
    let digest = description["digest"].as_str().unwrap_or("");
    let revision = description["revision"].as_str().unwrap_or("");
    let hex = |s: &str, n: usize| {
        s.len() == n && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    };
    let known = description.as_object().is_some_and(|object| {
        object
            .keys()
            .all(|key| matches!(key.as_str(), "protocol" | "flowId" | "digest" | "revision"))
    });
    if description["protocol"] != APPROVED_PROTOCOL
        || !known
        || OpaqueId::parse(flow).is_err()
        || !digest.strip_prefix("sha256:").is_some_and(|h| hex(h, 64))
        // A SHA-1 (40) or SHA-256 (64) repository's revision (#569 review).
        || !(hex(revision, 40) || hex(revision, 64))
        || value["id"].as_str() != Some(signal_id(flow, digest).as_str())
    {
        return Err(invalid());
    }
    Ok(())
}

/// #1130: a reviewer agent's journey approval. Recorded by an agent actor that is the named
/// reviewer, never the flow's author, with a bounded note of what it checked.
fn validate_journey_agent_approval(
    value: &serde_json::Value,
    actor: &PersistedActor,
) -> Result<(), Failure> {
    use crate::commands::journey_owner::{AGENT_APPROVED_PROTOCOL, CHECKED_MAX, agent_signal_id};
    let invalid = || {
        super::signal_invalid(
            "an agent journey approval names one flow, its digest, a reviewer that recorded it and an author that is someone else",
            "/signal",
        )
    };
    if actor.actor_type() != graphhelm_protocols::PersistedActorType::Agent
        || value
            .pointer("/source/type")
            .and_then(serde_json::Value::as_str)
            != Some("node")
    {
        return Err(invalid());
    }
    let description: serde_json::Value = value["description"]
        .as_str()
        .and_then(|text| serde_json::from_str(text).ok())
        .ok_or_else(invalid)?;
    let field = |name: &str| description[name].as_str().unwrap_or("");
    let (flow, digest, revision) = (field("flowId"), field("digest"), field("revision"));
    let (reviewer, author, checked) = (field("reviewer"), field("author"), field("checked"));
    let hex = |s: &str, n: usize| {
        s.len() == n && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    };
    let known = description.as_object().is_some_and(|object| {
        object.keys().all(|key| {
            matches!(
                key.as_str(),
                "protocol" | "flowId" | "digest" | "revision" | "reviewer" | "author" | "checked"
            )
        })
    });
    if description["protocol"] != AGENT_APPROVED_PROTOCOL
        || !known
        || OpaqueId::parse(flow).is_err()
        || !digest.strip_prefix("sha256:").is_some_and(|h| hex(h, 64))
        || !(hex(revision, 40) || hex(revision, 64))
        || reviewer != actor.id().as_str()
        || author.is_empty()
        || reviewer.eq_ignore_ascii_case(author)
        || checked.trim().is_empty()
        || checked.len() > CHECKED_MAX
        || value["id"].as_str() != Some(agent_signal_id(flow, digest).as_str())
    {
        return Err(invalid());
    }
    Ok(())
}

/// Reserved notice contracts cannot accept arbitrary prose through the generic signal command.
pub(crate) fn validate_owner_signal(
    value: &serde_json::Value,
    actor: &PersistedActor,
    sealed: bool,
) -> Result<(), Failure> {
    let kind = value["type"].as_str().unwrap_or("");
    if kind == crate::commands::journey_owner::APPROVED_KIND {
        return validate_journey_approval(value, actor);
    }
    if kind == crate::commands::journey_owner::MARK_KIND {
        return validate_journey_mark(value, actor);
    }
    if kind == crate::commands::journey_owner::AGENT_APPROVED_KIND {
        return validate_journey_agent_approval(value, actor);
    }
    if kind == crate::commands::journey_owner::PREVIEWED_KIND {
        return validate_journey_preview(value);
    }
    if !matches!(
        kind,
        "owner_document_changed" | "owner_document_edit_intent" | "owner_document_edit_saved"
    ) {
        return Ok(());
    }
    let invalid = || {
        super::signal_invalid(
            "owner document notices require a sealed, bounded owner edit record",
            "/signal",
        )
    };
    if !sealed
        || actor.actor_type() != graphhelm_protocols::PersistedActorType::Owner
        || value
            .pointer("/source/type")
            .and_then(serde_json::Value::as_str)
            != Some("user")
    {
        return Err(invalid());
    }
    if kind == "owner_document_changed" && owner_notice_order(value).is_none() {
        return Err(invalid());
    }
    let text = value["description"].as_str().ok_or_else(invalid)?;
    if text.len()
        > if kind == "owner_document_edit_intent" {
            65_536
        } else {
            8192
        }
    {
        return Err(invalid());
    }
    let edit = if kind == "owner_document_edit_intent" {
        let description: OwnerDocumentIntent = serde_json::from_str(text).map_err(|_| invalid())?;
        let runs = &description.runs;
        if runs.len() > 256
            || runs.iter().any(|run| {
                OpaqueId::parse(run).is_err() || graphhelm_runtime::context::secret_shaped(run)
            })
        {
            return Err(invalid());
        }
        description.edit
    } else {
        serde_json::from_str::<OwnerDocumentEdit>(text).map_err(|_| invalid())?
    };
    for hash in [&edit.project_id, &edit.before_sha256, &edit.after_sha256] {
        if hash.len() != 64
            || !hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(invalid());
        }
    }
    if edit.actor != *actor
        || graphhelm_runtime::context::secret_shaped(edit.actor.id().as_str())
        || !delivery::validate_path(&edit.path)
        || graphhelm_runtime::context::secret_shaped(&edit.path)
        || edit.reason.trim().is_empty()
        || edit.reason.len() > 2048
        || graphhelm_runtime::context::secret_shaped(&edit.reason)
        || edit.document.evidence_id.is_empty()
        || graphhelm_runtime::context::secret_shaped(&edit.document.evidence_id)
    {
        return Err(invalid());
    }
    Ok(())
}

/// The stream reference is checked BEFORE decrypting; another run cannot lend its authority.
fn envelope(
    events: &Path,
    execution: &str,
    evidence: &str,
    keyring: &signal::SignalKeyring,
    expected_kind: &str,
) -> Result<serde_json::Value, Failure> {
    let id = EvidenceId::parse(evidence)
        .map_err(|_| argument("invalid evidence reference", "/document/evidenceId"))?;
    let (scope, sealed) = {
        let store = event_store(events).map_err(|e| repository_failure(&e))?;
        let (scope, _, history) = super::resolve_stream(&store, Some(execution))?;
        let belongs = history.iter().any(|event| {
            matches!(&event.kind, EventKind::SignalRecorded(record) if record.kind == expected_kind)
                && event.evidence_refs.iter().any(|r| r.evidence_id() == &id)
        });
        if !belongs {
            return Err(argument(
                "this run does not reference that delivery",
                "/document/evidenceId",
            ));
        }
        let EvidenceRead::Available(sealed) = store
            .sealed_evidence(&scope, &id)
            .map_err(|e| repository_failure(&e))?
        else {
            return Err(execution_state(
                "the delivery evidence is unavailable",
                "/document",
            ));
        };
        (scope, sealed)
    };
    let opener = signal::open_sealer(keyring)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .map_err(|_| execution_state("the evidence reader could not start", "/document"))?;
    let plaintext = runtime
        .block_on(opener.open(scope, &sealed))
        .map_err(|_| execution_state("the delivery evidence could not be opened", "/document"))?;
    plaintext
        .expose(|bytes| serde_json::from_slice(bytes))
        .map_err(|_| argument("the delivery evidence is not valid JSON", "/document"))
}

fn binding(
    events: &Path,
    execution: &str,
    project: &Path,
    document: &DocumentReference,
    keyring: &signal::SignalKeyring,
) -> Result<(delivery::DeliveryRecord, String), Failure> {
    let value = envelope(
        events,
        execution,
        &document.evidence_id,
        keyring,
        "node_delivery",
    )?;
    let description = value
        .get("description")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| argument("the delivery has no structured description", "/document"))?;
    let record = delivery::parse_record(description.as_bytes())?;
    if record.project_id != delivery::project_id(project)? {
        return Err(execution_state(
            "the delivery belongs to a different configured project",
            "/project",
        ));
    }
    let path = record
        .documents
        .get(document.index)
        .ok_or_else(|| {
            argument(
                "the delivery does not reference that document",
                "/document/index",
            )
        })?
        .path
        .clone();
    Ok((record, path))
}

fn check_protected_path(
    project: &Path,
    path: &str,
    protected: &[std::path::PathBuf],
) -> Result<(), Failure> {
    let target = project
        .join(path)
        .canonicalize()
        .map_err(|_| execution_state("the project document is unavailable", "/document"))?;
    for directory in protected {
        let canonical = directory.canonicalize().map_err(|_| {
            execution_state("a protected directory could not be verified", "/project")
        })?;
        if target.starts_with(canonical) {
            return Err(execution_state(
                "the document is inside a protected directory",
                "/document",
            ));
        }
    }
    Ok(())
}

/// Caller-specific protected directories only extend these mandatory Runtime storage roots.
fn protected_directories(
    events: &Path,
    keyring: &signal::SignalKeyring,
    additional: &[std::path::PathBuf],
) -> Vec<std::path::PathBuf> {
    let mut directories = vec![events.to_path_buf(), keyring.directory.clone()];
    directories.extend_from_slice(additional);
    directories
}

pub(crate) fn check_protected_reference(
    events: &Path,
    execution: &str,
    project: &Path,
    document: &DocumentReference,
    keyring: &signal::SignalKeyring,
    protected: &[std::path::PathBuf],
) -> Result<(), Failure> {
    let (_, path) = binding(events, execution, project, document, keyring)?;
    check_protected_path(
        project,
        &path,
        &protected_directories(events, keyring, protected),
    )
}

pub(crate) fn read(
    events: &Path,
    execution: &str,
    project: &Path,
    document: &DocumentReference,
    keyring: &signal::SignalKeyring,
) -> Result<serde_json::Value, Failure> {
    let (_, path) = binding(events, execution, project, document, keyring)?;
    check_protected_path(project, &path, &protected_directories(events, keyring, &[]))?;
    let snapshot = ProjectDocuments::open(project)
        .and_then(|p| p.read(&path))
        .map_err(document_failure)?;
    Ok(
        serde_json::json!({"content":snapshot.content,"contentSha256":snapshot.content_sha256,"target":"main_project"}),
    )
}

/// Bound the association census before making a filesystem change. Refuse an oversized census
/// rather than saving and silently omitting some runs. Only a matching sealed delivery binds a run.
fn associated_runs(
    events: &Path,
    project_id: &str,
    keyring: &signal::SignalKeyring,
) -> Result<Vec<String>, Failure> {
    let candidates = {
        let store = event_store(events).map_err(|e| repository_failure(&e))?;
        let streams = store.list_streams().map_err(|e| repository_failure(&e))?;
        if streams.len() > 256 {
            return Err(execution_state(
                "the project association census exceeds 256 runs; no file was changed",
                "/project",
            ));
        }
        let mut candidates = Vec::new();
        for stream in streams {
            if !super::addressable_scope(&stream.stream_id).is_ok_and(|scope| scope == stream.scope)
            {
                continue;
            }
            let history = store
                .read_replay_stream(&stream.scope, &stream.stream_id)
                .map_err(|e| repository_failure(&e))?;
            let refs: Vec<String> = history
                .iter()
                .filter(|event| {
                    matches!(&event.kind,
                EventKind::SignalRecorded(record) if record.kind == "node_delivery")
                })
                .flat_map(|event| {
                    event
                        .evidence_refs
                        .iter()
                        .map(|r| r.evidence_id().as_str().to_owned())
                })
                .collect();
            if refs.len() > 128 {
                return Err(execution_state(
                    "the project association census exceeds 128 deliveries per run; no file was changed",
                    "/project",
                ));
            }
            candidates.push((stream.stream_id.as_str().to_owned(), refs));
        }
        candidates
    };
    let mut result = BTreeSet::new();
    for (run, refs) in candidates {
        for reference in refs {
            let value = envelope(events, &run, &reference, keyring, "node_delivery")?;
            let description = value
                .get("description")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| argument("a delivery has no structured description", "/document"))?;
            if delivery::parse_record(description.as_bytes())?.project_id == project_id {
                result.insert(run.clone());
                break;
            }
        }
    }
    Ok(result.into_iter().collect())
}

fn recorded_envelope(
    events: &Path,
    execution: &str,
    id: &str,
    kind: &str,
    keyring: &signal::SignalKeyring,
) -> Result<Option<serde_json::Value>, Failure> {
    let evidence = {
        let store = event_store(events).map_err(|e| repository_failure(&e))?;
        let (_, _, history) = super::resolve_stream(&store, Some(execution))?;
        history
            .iter()
            .find(|event| {
                matches!(&event.kind, EventKind::SignalRecorded(record)
            if record.signal_id.as_str() == id && record.kind == kind)
            })
            .and_then(|event| event.evidence_refs.first())
            .map(|r| r.evidence_id().as_str().to_owned())
    };
    evidence
        .map(|id| envelope(events, execution, &id, keyring, kind))
        .transpose()
}

/// Included in the next ordinary cognitive node's actual task input, never in a blind judge's
/// diet. Bounded recent notices include their identities; an older-count makes truncation explicit.
pub(crate) fn notice_context(
    events: &Path,
    execution: &str,
    keyring: &signal::SignalKeyring,
) -> Result<String, Failure> {
    let store = event_store(events).map_err(|e| repository_failure(&e))?;
    let (scope, _, history) = super::resolve_stream(&store, Some(execution))?;
    let notices: Vec<_> = history
        .iter()
        .filter(|event| {
            matches!(&event.kind,
        EventKind::SignalRecorded(record) if record.kind == "owner_document_changed")
        })
        .collect();
    let count = notices.len();
    if count == 0 {
        return Ok(String::new());
    }
    let mut candidates = Vec::new();
    for event in notices {
        let EventKind::SignalRecorded(record) = &event.kind else {
            return Err(argument("invalid owner change notice", "/notice"));
        };
        let reference = event
            .evidence_refs
            .first()
            .filter(|_| event.evidence_refs.len() == 1)
            .ok_or_else(|| argument("invalid owner change notice", "/notice"))?;
        let Some(order) = owner_notice_order_from_parts(record.signal_id.as_str(), None) else {
            // Pre-release notices did not carry a sortable identity. Keep them explicit in
            // olderNoticeCount, but never let one ancient record force unbounded evidence reads
            // or displace a newer notice whose order can be proved before decryption.
            continue;
        };
        candidates.push((
            order,
            record.signal_id.as_str().to_owned(),
            reference.evidence_id().clone(),
        ));
    }
    candidates.sort();
    let candidates = candidates.into_iter().rev().take(16);
    let opener = signal::open_sealer(keyring)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .map_err(|_| execution_state("the evidence reader could not start", "/notice"))?;
    let mut ordered = Vec::new();
    for (order, recorded_id, reference) in candidates {
        let EvidenceRead::Available(sealed) = store
            .sealed_evidence(&scope, &reference)
            .map_err(|error| repository_failure(&error))?
        else {
            return Err(execution_state(
                "the owner change evidence is unavailable",
                "/notice",
            ));
        };
        let plaintext = runtime
            .block_on(opener.open(scope.clone(), &sealed))
            .map_err(|_| {
                execution_state("the owner change evidence could not be opened", "/notice")
            })?;
        let value: serde_json::Value = plaintext
            .expose(|bytes| serde_json::from_slice(bytes))
            .map_err(|_| argument("invalid owner change notice", "/notice"))?;
        let description = value["description"]
            .as_str()
            .ok_or_else(|| argument("invalid owner change notice", "/notice"))?;
        if description.len() > 8192 {
            return Err(argument(
                "owner change notice exceeds its input bound",
                "/notice",
            ));
        }
        let emitted_at = value["emittedAt"]
            .as_str()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| argument("invalid owner change notice", "/notice"))?;
        let emitted_at = chrono::DateTime::parse_from_rfc3339(emitted_at)
            .map_err(|_| argument("invalid owner change notice", "/notice"))?
            .with_timezone(&chrono::Utc);
        let signal_id = value["id"]
            .as_str()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| argument("invalid owner change notice", "/notice"))?;
        if signal_id != recorded_id || emitted_at.timestamp_nanos_opt() != Some(order) {
            return Err(argument("invalid owner change notice", "/notice"));
        }
        let change = serde_json::from_str::<serde_json::Value>(description)
            .map_err(|_| argument("invalid owner change notice", "/notice"))?;
        ordered.push((
            order,
            signal_id.to_owned(),
            reference.as_str().to_owned(),
            serde_json::json!({"signalId":signal_id,"change":change}),
        ));
    }
    ordered = newest_notice_records(ordered);
    let newest_first = ordered
        .into_iter()
        .map(|(_, _, _, notice)| notice)
        .collect();
    Ok(pack_notices(newest_first, count))
}

fn newest_notice_records(
    mut ordered: Vec<(i64, String, String, serde_json::Value)>,
) -> Vec<(i64, String, String, serde_json::Value)> {
    ordered.sort_by(|left, right| {
        left.0
            .cmp(&right.0)
            .then_with(|| left.1.cmp(&right.1))
            .then_with(|| left.2.cmp(&right.2))
    });
    ordered.into_iter().rev().take(16).collect()
}

fn owner_notice_order(value: &serde_json::Value) -> Option<i64> {
    owner_notice_order_from_parts(value["id"].as_str()?, value["emittedAt"].as_str())
}

fn owner_notice_order_from_parts(signal_id: &str, emitted_at: Option<&str>) -> Option<i64> {
    if graphhelm_runtime::context::secret_shaped(signal_id) {
        return None;
    }
    let suffix = signal_id.strip_prefix("owner-change-")?;
    let (stamp, identity) = suffix.split_once('-')?;
    if stamp.len() != 20 || identity.is_empty() || !stamp.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let stamp = stamp.parse().ok()?;
    if let Some(emitted_at) = emitted_at {
        let emitted = chrono::DateTime::parse_from_rfc3339(emitted_at)
            .ok()?
            .timestamp_nanos_opt()?;
        if emitted != stamp {
            return None;
        }
    }
    Some(stamp)
}

fn owner_notice_id(change_id: &str, run_digest: &str, emitted_at: &str) -> Result<String, Failure> {
    let stamp = chrono::DateTime::parse_from_rfc3339(emitted_at)
        .map_err(|_| execution_state("the edit intent has an invalid timestamp", "/document"))?
        .timestamp_nanos_opt()
        .ok_or_else(|| execution_state("the edit intent has an invalid timestamp", "/document"))?;
    let identity = change_id.strip_prefix("owner-edit-").unwrap_or(change_id);
    Ok(format!(
        "owner-change-{stamp:020}-{identity}-{}",
        &run_digest[..16]
    ))
}

fn pack_notices(mut newest_first: Vec<serde_json::Value>, total: usize) -> String {
    loop {
        let chronological: Vec<_> = newest_first.iter().rev().collect();
        let text = serde_json::json!({"scope":"main_project","olderNoticeCount":total.saturating_sub(newest_first.len()),"notices":chronological}).to_string();
        if text.len() <= 65_536 {
            return text;
        }
        newest_first.pop();
    }
}

fn append_notice(
    events: &Path,
    execution: &str,
    value: &serde_json::Value,
    actor: PersistedActor,
    keyring: &signal::SignalKeyring,
) -> Result<(), Failure> {
    let id = value["id"]
        .as_str()
        .ok_or_else(|| argument("missing change identity", "/document"))?;
    let kind = value["type"]
        .as_str()
        .ok_or_else(|| argument("missing change type", "/document"))?;
    if let Some(previous) = recorded_envelope(events, execution, id, kind, keyring)? {
        if previous == *value {
            return Ok(());
        }
        return Err(execution_state(
            "the change identity was already used differently",
            "/idempotencyKey",
        ));
    }
    let bytes =
        serde_json::to_vec(value).map_err(|_| argument("invalid change notice", "/document"))?;
    let key = OpaqueId::parse(format!("{id}-record"))
        .map_err(|_| argument("invalid change identity", "/idempotencyKey"))?;
    signal::execute(
        events,
        Some(execution),
        &bytes,
        None,
        actor,
        key,
        Some(keyring),
        &[],
    )?;
    Ok(())
}

fn append_notice_compatible(
    events: &Path,
    execution: &str,
    value: &serde_json::Value,
    legacy_id: &str,
    actor: PersistedActor,
    keyring: &signal::SignalKeyring,
) -> Result<(), Failure> {
    let id = value["id"]
        .as_str()
        .ok_or_else(|| argument("missing change identity", "/document"))?;
    let kind = value["type"]
        .as_str()
        .ok_or_else(|| argument("missing change type", "/document"))?;
    if recorded_envelope(events, execution, id, kind, keyring)?.is_some() {
        return append_notice(events, execution, value, actor, keyring);
    }
    if let Some(previous) = recorded_envelope(events, execution, legacy_id, kind, keyring)? {
        let mut expected = value.clone();
        expected["id"] = legacy_id.into();
        if previous == expected {
            return Ok(());
        }
        return Err(execution_state(
            "the change identity was already used differently",
            "/idempotencyKey",
        ));
    }
    append_notice(events, execution, value, actor, keyring)
}

pub(crate) fn save(
    events: &Path,
    execution: &str,
    project: &Path,
    request: &SaveDocument,
    actor: PersistedActor,
    keyring: &signal::SignalKeyring,
) -> Result<serde_json::Value, Failure> {
    save_with_protected(
        events,
        execution,
        project,
        request,
        actor,
        keyring,
        std::slice::from_ref(&keyring.directory),
    )
}

pub(crate) fn save_with_protected(
    events: &Path,
    execution: &str,
    project: &Path,
    request: &SaveDocument,
    actor: PersistedActor,
    keyring: &signal::SignalKeyring,
    protected: &[std::path::PathBuf],
) -> Result<serde_json::Value, Failure> {
    if request.reason.trim().is_empty()
        || request.reason.len() > 2048
        || request.idempotency_key.is_empty()
        || request.idempotency_key.len() > 100
        || request.content.len() > graphhelm_tool_host::documents::MAX_DOCUMENT_BYTES
        || graphhelm_runtime::context::secret_shaped(&request.reason)
    {
        return Err(argument(
            "a bounded edit and change reason are required",
            "/document",
        ));
    }
    graphhelm_tool_host::documents::validate_content(&request.content).map_err(document_failure)?;
    let documents = ProjectDocuments::open(project).map_err(document_failure)?;
    let project_lock = documents.lock().map_err(document_failure)?;
    let (record, path) = binding(events, execution, project, &request.document, keyring)?;
    let after = graphhelm_graph::raw_content_sha256(request.content.as_bytes())
        .map_err(|_| argument("the document digest could not be derived", "/document"))?
        .as_str()
        .to_owned();
    let identity_bytes =
        serde_json::to_vec(&(execution, &record.project_id, &request.idempotency_key))
            .map_err(|_| argument("invalid edit identity", "/idempotencyKey"))?;
    let identity = graphhelm_graph::raw_content_sha256(&identity_bytes)
        .map_err(|_| argument("invalid edit identity", "/idempotencyKey"))?;
    let change_id = format!("owner-edit-{}", &identity.as_str()[..32]);
    let data = serde_json::json!({"actor":actor,"projectId":record.project_id,"path":path,"beforeSha256":request.expected_sha256,
        "afterSha256":after,"reason":request.reason,"document":request.document});
    if data.to_string().len() > 8192 {
        return Err(argument(
            "the encoded change notice exceeds its size limit",
            "/reason",
        ));
    }
    let receipt_id = format!("{change_id}-saved");
    let saved_receipt = recorded_envelope(
        events,
        execution,
        &receipt_id,
        "owner_document_edit_saved",
        keyring,
    )?;
    // Historical notification retries require the immutable receipt, not today's file contents.
    let current = if saved_receipt.is_none() {
        check_protected_path(
            project,
            &path,
            &protected_directories(events, keyring, protected),
        )?;
        Some(documents.read(&path).map_err(document_failure)?)
    } else {
        None
    };
    let intent = match recorded_envelope(
        events,
        execution,
        &change_id,
        "owner_document_edit_intent",
        keyring,
    )? {
        Some(previous) => {
            let payload: serde_json::Value = serde_json::from_str(
                previous["description"].as_str().unwrap_or(""),
            )
            .map_err(|_| execution_state("the saved edit intent is unreadable", "/document"))?;
            if payload["edit"] != data {
                return Err(execution_state(
                    "the edit identity was already used differently",
                    "/idempotencyKey",
                ));
            }
            previous
        }
        None => {
            if current
                .as_ref()
                .is_none_or(|snapshot| snapshot.content_sha256 != request.expected_sha256)
            {
                return Err(document_failure(DocumentError::Conflict));
            }
            let runs = associated_runs(events, &record.project_id, keyring)?;
            let value = serde_json::json!({"id":change_id,"source":{"type":"user","id":"owner"},
                "type":"owner_document_edit_intent","severity":"low",
                "description":serde_json::json!({"edit":data,"runs":runs}).to_string(),
                "evidence":[format!("project-document:{path}")],"emittedAt":chrono::Utc::now().to_rfc3339()});
            append_notice(events, execution, &value, actor.clone(), keyring)?;
            value
        }
    };
    // Without a saved receipt, matching visible bytes do not prove durable publication (a
    // previous directory sync may have failed). Re-publish the same bytes to confirm durability.
    // Once a receipt exists, historical retries skip the filesystem entirely.
    if let Some(current) = current {
        let expected = if current.content_sha256 == after {
            &after
        } else {
            &request.expected_sha256
        };
        documents
            .save_locked(&project_lock, &path, expected, &request.content)
            .map_err(document_failure)?;
    }
    let payload: serde_json::Value =
        serde_json::from_str(intent["description"].as_str().unwrap_or(""))
            .map_err(|_| execution_state("the edit intent is unreadable", "/document"))?;
    let runs = payload["runs"]
        .as_array()
        .ok_or_else(|| execution_state("the edit intent has no run census", "/document"))?;
    let receipt = serde_json::json!({"id":receipt_id,"source":{"type":"user","id":"owner"},
        "type":"owner_document_edit_saved","severity":"low","description":data.to_string(),
        "evidence":[format!("project-document:{path}")],"emittedAt":intent["emittedAt"]});
    // Record that the file was published before fanout. Later retries can notify about this
    // historical edit even after another edit moved the file again, without replaying old bytes.
    if append_notice(events, execution, &receipt, actor.clone(), keyring).is_err() {
        return Ok(
            serde_json::json!({"contentSha256":after,"changeId":change_id,"target":"main_project",
            "notification":{"status":"pending","notifiedRuns":[],"pendingRuns":runs}}),
        );
    }
    let mut notified = Vec::new();
    let mut pending = Vec::new();
    for run in runs.iter().filter_map(serde_json::Value::as_str) {
        let run_digest = graphhelm_graph::raw_content_sha256(run.as_bytes())
            .map_err(|_| argument("invalid run identity", "/document"))?;
        let emitted_at = intent["emittedAt"]
            .as_str()
            .ok_or_else(|| execution_state("the edit intent has no timestamp", "/document"))?;
        let notice_id = owner_notice_id(&change_id, run_digest.as_str(), emitted_at)?;
        let legacy_id = format!("{change_id}-{}", &run_digest.as_str()[..16]);
        let notice = serde_json::json!({"id":notice_id,"source":{"type":"user","id":"owner"},
            "type":"owner_document_changed","severity":"medium","description":data.to_string(),
            "evidence":[format!("project-document:{path}")],"emittedAt":intent["emittedAt"]});
        if append_notice_compatible(events, run, &notice, &legacy_id, actor.clone(), keyring)
            .is_ok()
        {
            notified.push(run);
        } else {
            pending.push(run);
        }
    }
    Ok(
        serde_json::json!({"contentSha256":after,"changeId":change_id,"target":"main_project",
        "notification":{"status":if pending.is_empty(){"recorded"}else{"pending"},"notifiedRuns":notified,"pendingRuns":pending}}),
    )
}

#[cfg(test)]
mod repo_tests {
    /// #2745: the CLI kept its own copy of the `owner/name` rule, which accepted a single-dot name
    /// of 100 characters that `task-event.schema.json` and the core rule refuse.
    #[test]
    fn a_single_dot_name_follows_the_schema_length() {
        assert!(super::valid_repo(&format!("o/.{}", "a".repeat(98))));
        assert!(!super::valid_repo(&format!("o/.{}", "a".repeat(99))));
    }
}

#[cfg(test)]
mod heartbeat_tests {
    #[test]
    fn trusted_cooldown_opens_at_300_seconds() {
        let start = chrono::DateTime::parse_from_rfc3339("2026-10-13T00:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        assert!(!super::heartbeat_cooldown_elapsed(
            start,
            start + chrono::Duration::seconds(299)
        ));
        assert!(super::heartbeat_cooldown_elapsed(
            start,
            start + chrono::Duration::seconds(300)
        ));
        assert!(!super::heartbeat_cooldown_elapsed(
            start,
            start - chrono::Duration::seconds(1)
        ));
    }
}

#[cfg(test)]
mod notice_tests {
    #[test]
    fn save_entrypoint_uses_the_project_transaction_lock() {
        let scratch = tempfile::tempdir().unwrap();
        let project = scratch.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let documents = super::ProjectDocuments::open(&project).unwrap();
        let lock = documents.lock().unwrap();
        let request = super::SaveDocument {
            document: super::DocumentReference {
                evidence_id: "missing".into(),
                index: 0,
            },
            content: "content".into(),
            expected_sha256: "0".repeat(64),
            reason: "Valid contention probe".into(),
            idempotency_key: "save".into(),
        };
        let actor: super::PersistedActor =
            serde_json::from_value(serde_json::json!({"type":"owner","id":"owner"})).unwrap();
        let keyring = super::signal::SignalKeyring {
            directory: project.join("vaultdata"),
            key_id: "test".into(),
        };
        let busy = super::save_with_protected(
            &project.join("events"),
            "run",
            &project,
            &request,
            actor.clone(),
            &keyring,
            &[],
        )
        .unwrap_err();
        assert_eq!(busy.code, crate::error_codes::GHCLI005_EXECUTION_STATE);
        assert_eq!(busy.message, super::DocumentError::Busy.to_string());
        drop(lock);
        let validation = super::save_with_protected(
            &project.join("events"),
            "run",
            &project,
            &request,
            actor,
            &keyring,
            &[],
        )
        .unwrap_err();
        assert_eq!(
            validation.code,
            crate::error_codes::GHCLI001_ARGUMENT_INVALID
        );
    }

    #[test]
    fn input_budget_keeps_newest_notices_and_reports_omissions() {
        let entries: Vec<_> = (0..16)
            .map(|id| serde_json::json!({"signalId":id,"reason":"\\".repeat(2048)}))
            .collect();
        let packed = super::pack_notices(entries, 20);
        assert!(packed.len() <= 65_536);
        let value: serde_json::Value = serde_json::from_str(&packed).unwrap();
        let notices = value["notices"].as_array().unwrap();
        assert!(notices.len() < 16);
        assert_eq!(notices.last().unwrap()["signalId"], 0);
        assert_eq!(value["olderNoticeCount"], 20 - notices.len());
    }

    #[test]
    fn historical_retry_stays_before_newer_owner_notice() {
        let timestamp = |value: &str| {
            chrono::DateTime::parse_from_rfc3339(value)
                .unwrap()
                .timestamp_nanos_opt()
                .unwrap()
        };
        let newest_first = super::newest_notice_records(vec![
            (
                timestamp("2026-09-14T12:00:00Z"),
                "new".into(),
                "new-ref".into(),
                serde_json::json!({"signalId":"new"}),
            ),
            (
                timestamp("2026-09-14T11:30:00Z"),
                "old".into(),
                "old-ref".into(),
                serde_json::json!({"signalId":"old"}),
            ),
            (
                timestamp("2026-09-14T13:00:00+02:00"),
                "retry".into(),
                "retry-ref".into(),
                serde_json::json!({"signalId":"retry"}),
            ),
        ]);
        assert_eq!(
            newest_first
                .iter()
                .map(|notice| notice.3["signalId"].as_str().unwrap())
                .collect::<Vec<_>>(),
            vec!["new", "old", "retry"]
        );
        let id = super::owner_notice_id(
            "owner-edit-0123456789abcdef0123456789abcdef",
            "fedcba98765432100123456789abcdef0123456789abcdef0123456789abcdef",
            "2026-09-14T13:00:00+02:00",
        )
        .ok()
        .unwrap();
        assert_eq!(
            super::owner_notice_order_from_parts(&id, None).unwrap(),
            timestamp("2026-09-14T11:00:00Z")
        );
        assert!(
            super::owner_notice_order_from_parts(
                "owner-edit-0123456789abcdef0123456789abcdef-fedcba9876543210",
                None,
            )
            .is_none()
        );
    }
}

/// #534: a journey approval is recorded only by the owner, and only when its id names exactly the
/// flow and digest it describes. An agent (the agent session token's `/signal`, any actor that is
/// not the owner) is refused, so the record means "the owner approved this digest".
#[cfg(test)]
mod journey_approval_tests {
    use graphhelm_protocols::{ActorId, PersistedActor, PersistedActorType};

    use crate::commands::journey_owner::{APPROVED_KIND, APPROVED_PROTOCOL, signal_id};

    fn approval(id: &str, flow: &str, digest: &str) -> serde_json::Value {
        serde_json::json!({
            "id": id, "type": APPROVED_KIND, "severity": "low", "source": {"type": "user", "id": "owner"},
            "description": serde_json::json!({"protocol": APPROVED_PROTOCOL, "flowId": flow, "digest": digest,
                "revision": "a".repeat(40)}).to_string(),
        })
    }
    fn actor(kind: PersistedActorType, id: &str) -> PersistedActor {
        PersistedActor::new(kind, ActorId::parse(id).unwrap())
    }

    /// #1130: a reviewer agent's approval is admitted only from that reviewer, never when it names
    /// itself as the author, and only with a note of what it checked.
    #[test]
    fn a_reviewer_agent_approval_binds_its_reviewer_and_refuses_the_author() {
        use crate::commands::journey_owner::{
            AGENT_APPROVED_KIND, AGENT_APPROVED_PROTOCOL, agent_signal_id,
        };
        let digest = format!("sha256:{}", "b".repeat(64));
        let review = |reviewer: &str, author: &str, checked: &str| {
            serde_json::json!({
                "id": agent_signal_id("checkout", &digest), "type": AGENT_APPROVED_KIND,
                "severity": "low", "source": {"type": "node", "id": reviewer},
                "description": serde_json::json!({"protocol": AGENT_APPROVED_PROTOCOL,
                    "flowId": "checkout", "digest": digest, "revision": "a".repeat(40),
                    "reviewer": reviewer, "author": author, "checked": checked}).to_string(),
            })
        };
        let reviewer = actor(PersistedActorType::Agent, "rev-1");
        let good = review("rev-1", "auth-1", "docs/PROJECT.md Journeys");
        assert!(super::validate_owner_signal(&good, &reviewer, false).is_ok());
        let reserved = Some(crate::commands::journey_owner::OWNER_EXECUTION);
        assert!(super::validate_owner_execution(reserved, &good, &reviewer).is_ok());
        for (value, by) in [
            (review("rev-1", "rev-1", "doc"), &reviewer),
            (review("rev-1", "auth-1", "  "), &reviewer),
            (good.clone(), &actor(PersistedActorType::Agent, "auth-1")),
            (good.clone(), &actor(PersistedActorType::Owner, "owner-cli")),
        ] {
            assert!(
                super::validate_owner_signal(&value, by, false).is_err(),
                "{value} by {by:?}"
            );
        }
    }

    /// #1309 card 1c: in the reserved owner execution, a preview record is admitted only from the
    /// preview runner (System, its own actor id), and only with the id its flow, digest and scope
    /// commit give; no other kind may take its id prefix. Cost: in memory.
    #[test]
    fn only_the_preview_runner_records_a_preview_and_its_id_names_what_it_vouches_for() {
        use crate::commands::journey_owner::{
            OWNER_EXECUTION, PREVIEW_RUNNER, PREVIEWED_KIND, PREVIEWED_PROTOCOL,
            previewed_signal_id,
        };
        let digest = format!("sha256:{}", "b".repeat(64));
        let commit = "c".repeat(40);
        let record = |id: String, commit: &str| {
            serde_json::json!({
                "id": id, "type": PREVIEWED_KIND, "severity": "low",
                "source": {"type": "node", "id": PREVIEW_RUNNER},
                "description": serde_json::json!({"protocol": PREVIEWED_PROTOCOL,
                    "flowId": "checkout", "digest": digest, "scopeCommit": commit,
                    "result": "pass", "evidenceSha256": "d".repeat(64),
                    "runnerSha256": "e".repeat(64), "version": "0.1.1"}).to_string(),
            })
        };
        let good = record(previewed_signal_id("checkout", &digest, &commit), &commit);
        let runner = actor(PersistedActorType::System, PREVIEW_RUNNER);
        let reserved = Some(OWNER_EXECUTION);
        assert!(super::validate_owner_execution(reserved, &good, &runner).is_ok());
        assert!(super::validate_owner_signal(&good, &runner, false).is_ok());
        for by in [
            actor(PersistedActorType::Owner, "owner-cli"),
            actor(PersistedActorType::Agent, "gh-claude-2"),
            actor(PersistedActorType::System, "system-cli"),
        ] {
            assert!(
                super::validate_owner_execution(reserved, &good, &by).is_err(),
                "{by:?}"
            );
        }
        assert!(super::validate_owner_execution(None, &good, &runner).is_err());
        // An id that names another scope commit than the description is refused.
        let other = record(
            previewed_signal_id("checkout", &digest, &"f".repeat(40)),
            &commit,
        );
        assert!(super::validate_owner_signal(&other, &runner, false).is_err());
        // #1633: a v1 id, the salt the false-pass runs recorded under, no longer names a record.
        let v1 = {
            use sha2::{Digest, Sha256};
            let hash = Sha256::digest(
                format!(
                    "previewed
{}
{}
{}",
                    "checkout", digest, commit
                )
                .as_bytes(),
            );
            format!("journey-previewed-{}", &hex::encode(hash)[..32])
        };
        assert!(super::validate_owner_signal(&record(v1, &commit), &runner, false).is_err());
        // Another kind may not take the prefix.
        let mut squat = good.clone();
        squat["type"] = "note".into();
        assert!(super::validate_owner_execution(None, &squat, &runner).is_err());
    }

    #[test]
    fn only_the_owner_records_a_journey_approval_and_its_id_must_name_what_it_vouches_for() {
        let digest = format!("sha256:{}", "b".repeat(64));
        let good = approval(&signal_id("checkout", &digest), "checkout", &digest);
        let owner = actor(PersistedActorType::Owner, "owner-cli");
        assert!(super::validate_owner_signal(&good, &owner, false).is_ok());
        for refused in [
            actor(PersistedActorType::Agent, "gh-claude-2"),
            actor(PersistedActorType::System, "system-cli"),
        ] {
            assert!(
                super::validate_owner_signal(&good, &refused, false).is_err(),
                "{refused:?}"
            );
        }
        // An id that names another flow or digest than the description is refused.
        let other = approval(
            &signal_id("checkout", &format!("sha256:{}", "c".repeat(64))),
            "checkout",
            &digest,
        );
        assert!(super::validate_owner_signal(&other, &owner, false).is_err());
        // Extra or malformed fields are refused.
        let mut extra = good.clone();
        extra["description"] = serde_json::json!({"protocol": APPROVED_PROTOCOL, "flowId": "checkout", "digest": digest,
            "revision": "a".repeat(40), "safe": true}).to_string().into();
        assert!(super::validate_owner_signal(&extra, &owner, false).is_err());
        // A SHA-256 repository's 64-hex revision is a revision too (#569 review).
        let mut sha256 = good.clone();
        sha256["description"] =
            serde_json::json!({"protocol": APPROVED_PROTOCOL, "flowId": "checkout",
            "digest": digest, "revision": "d".repeat(64)})
            .to_string()
            .into();
        assert!(super::validate_owner_signal(&sha256, &owner, false).is_ok());
    }

    /// #569 review: nobody but the owner records into the reserved owner execution, and no other
    /// kind may take an approval id, so an agent cannot squat the id an approval needs.
    #[test]
    fn the_owner_execution_and_the_approval_ids_are_the_owners() {
        use crate::commands::journey_owner::OWNER_EXECUTION;
        let digest = format!("sha256:{}", "b".repeat(64));
        let id = signal_id("checkout", &digest);
        let approval = approval(&id, "checkout", &digest);
        let note = |id: &str| serde_json::json!({"id": id, "type": "operator_note", "description": "squat"});
        let owner = actor(PersistedActorType::Owner, "owner-cli");
        let agent = actor(PersistedActorType::Agent, "agent-chat");
        let check = super::validate_owner_execution;
        assert!(check(Some(OWNER_EXECUTION), &approval, &owner).is_ok());
        // Any kind from a non-owner into the reserved execution.
        assert!(check(Some(OWNER_EXECUTION), &note("agent-note"), &agent).is_err());
        // Another kind under an approval id, anywhere, even from the owner.
        assert!(check(Some(OWNER_EXECUTION), &note(&id), &agent).is_err());
        assert!(check(Some("gh-team"), &note(&id), &agent).is_err());
        assert!(check(Some(OWNER_EXECUTION), &note(&id), &owner).is_err());
        // An approval outside the reserved execution.
        assert!(check(Some("gh-team"), &approval, &owner).is_err());
        // Ordinary signals elsewhere are untouched.
        assert!(check(Some("gh-team"), &note("lane-note"), &agent).is_ok());
    }

    /// #534 slice 2: a safe mark is an owner record like an approval: owner only, its id names
    /// exactly the flow, edge and digest, and no other kind may take a `journey-safe-` id.
    #[test]
    fn only_the_owner_records_a_safe_mark_and_its_id_space_is_the_owners() {
        use crate::commands::journey_owner::{
            MARK_KIND, MARK_PROTOCOL, OWNER_EXECUTION, mark_signal_id,
        };
        let digest = format!("sha256:{}", "e".repeat(64));
        let id = mark_signal_id("checkout", "pay.submit", &digest);
        let mark = serde_json::json!({
            "id": id, "type": MARK_KIND, "severity": "low", "source": {"type": "user", "id": "owner"},
            "description": serde_json::json!({"protocol": MARK_PROTOCOL, "flowId": "checkout",
                "edgeId": "pay.submit", "digest": digest}).to_string(),
        });
        let owner = actor(PersistedActorType::Owner, "owner-cli");
        let agent = actor(PersistedActorType::Agent, "agent-chat");
        assert!(super::validate_owner_signal(&mark, &owner, false).is_ok());
        assert!(super::validate_owner_signal(&mark, &agent, false).is_err());
        let mut other_edge = mark.clone();
        other_edge["id"] = mark_signal_id("checkout", "cart.checkout", &digest).into();
        assert!(super::validate_owner_signal(&other_edge, &owner, false).is_err());
        let check = super::validate_owner_execution;
        assert!(check(Some(OWNER_EXECUTION), &mark, &owner).is_ok());
        assert!(check(Some("gh-team"), &mark, &owner).is_err());
        let squat = serde_json::json!({"id": id, "type": "operator_note", "description": "squat"});
        assert!(check(Some("gh-team"), &squat, &agent).is_err());
    }
}
