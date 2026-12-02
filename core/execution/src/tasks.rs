//! The task projection (#1149, optimization plan A1): one fold over an execution's `task.*`
//! records that says, for every task slice, which delivery step is lit, who holds it, its PR and
//! head, its claim and its last heartbeat.
//!
//! Until this module existed the only place that fold ran was the browser
//! (`apps/studio/src/runtime/team-tasks.ts`), so the CLI, the MCP `status` tool and the hooks could
//! not answer "what step is issue N in". The fold here is that algorithm, record for record, so a
//! log the Studio drew yesterday folds to the same slices today: the golden corpus in
//! `tests/tasks.rs` is the Studio's own cell list.
//!
//! The fold is pure. It takes records already opened and verified by the caller (the Runtime
//! opens the sealed envelope, checks its digest against the recorded event and that its signer is
//! the actor that recorded it) and never reads a store, a clock or the network.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use graphhelm_protocols::{OpaqueId, PersistedTimestamp};
use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};

/// The schema every `task.*` description must name.
pub const TASK_EVENT_SCHEMA: &str = "graphhelm-task-event-v1";
/// Longest description the fold reads; the Runtime admits at most 8 KiB, an old log may hold more.
pub const MAX_ENVELOPE_BYTES: usize = 1024 * 1024;
/// #591: a gap at least this long between two records of one lane is a stall, not active work.
pub const ACTIVE_GAP_MS: i64 = 30 * 60_000;

/// The versioned, immutable payload used to describe one external benchmark run.
pub const BENCHMARK_PROOF_SCHEMA: &str = "graphhelm.benchmark-proof/1";
pub const MAX_BENCHMARK_PROOF_BYTES: usize = 8192;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BenchmarkProofArm {
    pub name: String,
    pub commit: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BenchmarkProofArtifact {
    pub reference: String,
    pub sha256: String,
}

/// Expected immutable subject identifiers supplied by the caller, never inferred from JSON.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BenchmarkProofBindings {
    pub execution_id: String,
    pub project_id: String,
    pub repo: String,
    pub task_id: String,
    pub run_id: String,
    pub harness_commit: String,
    pub lane: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchmarkProof {
    pub schema: String,
    pub execution_id: OpaqueId,
    pub project_id: OpaqueId,
    pub repo: String,
    pub task_id: OpaqueId,
    pub lane: OpaqueId,
    pub at: PersistedTimestamp,
    pub run_id: String,
    pub harness_commit: String,
    pub arms: Vec<BenchmarkProofArm>,
    pub frozen_digest: String,
    pub artifacts: Vec<BenchmarkProofArtifact>,
    pub verdict: String,
    pub limitations: Vec<String>,
    pub deviations: Vec<String>,
    pub predecessor: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchmarkProofSummary {
    pub schema: String,
    pub status: String,
    pub head_sequence: u64,
    pub records: Vec<BenchmarkProof>,
    pub next_cursor: Option<String>,
    pub incomplete: bool,
    pub unsupported: usize,
    #[serde(default)]
    pub views: Vec<String>,
}

impl BenchmarkProof {
    pub fn parse(raw: &str) -> Result<Self, String> {
        if raw.len() > MAX_BENCHMARK_PROOF_BYTES {
            return Err("benchmark proof exceeds 8192 bytes".into());
        }
        let mut deserializer = serde_json::Deserializer::from_str(raw);
        let value = deserializer
            .deserialize_any(StrictJson)
            .map_err(|error| format!("invalid benchmark proof JSON: {error}"))?;
        deserializer
            .end()
            .map_err(|error| format!("trailing benchmark proof data: {error}"))?;
        Self::from_value(value)
    }

    fn from_value(value: serde_json::Value) -> Result<Self, String> {
        let object = value
            .as_object()
            .ok_or("benchmark proof must be an object")?;
        require_keys(
            object,
            &[
                "schema",
                "executionId",
                "projectId",
                "repo",
                "taskId",
                "lane",
                "at",
                "runId",
                "harnessCommit",
                "arms",
                "frozenDigest",
                "artifacts",
                "verdict",
                "limitations",
                "deviations",
                "predecessor",
            ],
        )?;
        if object.get("schema").and_then(serde_json::Value::as_str) != Some(BENCHMARK_PROOF_SCHEMA)
        {
            return Err("invalid benchmark proof schema".into());
        }
        let opaque = |key: &str| {
            object[key]
                .as_str()
                .ok_or_else(|| format!("{key} must be an opaque identifier"))
                .and_then(|value| OpaqueId::parse(value).map_err(|_| format!("invalid {key}")))
        };
        let execution_id = opaque("executionId")?;
        let project_id = opaque("projectId")?;
        let task_id = opaque("taskId")?;
        let lane = opaque("lane")?;
        let repo = object["repo"].as_str().ok_or("repo must be a string")?;
        if !valid_repo(repo) {
            return Err("invalid repo".into());
        }
        let at_value = object["at"].as_str().ok_or("at must be a string")?;
        if at_value.len() != 20 || !at_value.ends_with('Z') {
            return Err("invalid at".into());
        }
        let at = object["at"]
            .as_str()
            .ok_or("at must be a string")
            .and_then(|v| PersistedTimestamp::parse(v).map_err(|_| "invalid at"))?;
        let run_id = identifier(
            object["runId"].as_str().ok_or("runId must be a string")?,
            "runId",
        )?;
        let harness_commit = commit(
            object["harnessCommit"]
                .as_str()
                .ok_or("harnessCommit must be a string")?,
            "harnessCommit",
        )?;
        let arms = parse_arms(&object["arms"])?;
        let frozen_digest = digest(
            object["frozenDigest"]
                .as_str()
                .ok_or("frozenDigest must be a string")?,
            "frozenDigest",
        )?;
        let artifacts = parse_artifacts(&object["artifacts"])?;
        let verdict = bounded_note(
            object["verdict"]
                .as_str()
                .ok_or("verdict must be a string")?,
            128,
            "verdict",
        )?;
        if !matches!(
            verdict.as_str(),
            "passed" | "failed" | "inconclusive" | "unobserved"
        ) {
            return Err("invalid verdict".into());
        }
        let limitations = parse_notes(&object["limitations"], "limitations")?;
        let deviations = parse_notes(&object["deviations"], "deviations")?;
        let predecessor = match &object["predecessor"] {
            serde_json::Value::Null => None,
            serde_json::Value::String(value) if value.len() == 64 && lower_hex(value) => {
                Some(value.clone())
            }
            _ => return Err("predecessor must be null or a lowercase 64-character digest".into()),
        };
        Ok(Self {
            schema: BENCHMARK_PROOF_SCHEMA.to_owned(),
            execution_id,
            project_id,
            repo: repo.to_owned(),
            task_id,
            lane,
            at,
            run_id,
            harness_commit,
            arms,
            frozen_digest,
            artifacts,
            verdict,
            limitations,
            deviations,
            predecessor,
        })
    }

    pub fn validate_bindings(&self, expected: &BenchmarkProofBindings) -> Result<(), String> {
        let actual = [
            (
                "executionId",
                self.execution_id.as_str(),
                expected.execution_id.as_str(),
            ),
            (
                "projectId",
                self.project_id.as_str(),
                expected.project_id.as_str(),
            ),
            ("repo", self.repo.as_str(), expected.repo.as_str()),
            ("taskId", self.task_id.as_str(), expected.task_id.as_str()),
            ("runId", self.run_id.as_str(), expected.run_id.as_str()),
            (
                "harnessCommit",
                self.harness_commit.as_str(),
                expected.harness_commit.as_str(),
            ),
            ("lane", self.lane.as_str(), expected.lane.as_str()),
        ];
        actual
            .into_iter()
            .find(|(_, got, want)| got != want)
            .map_or(Ok(()), |(field, _, _)| {
                Err(format!("benchmark proof binding mismatch: {field}"))
            })
    }

    /// Compact sorted literal-Unicode JSON used for identity; at is omitted.
    pub fn canonical_material(&self) -> String {
        let mut value = serde_json::Map::new();
        let arms = self
            .arms
            .iter()
            .map(|arm| {
                let mut item = serde_json::Map::new();
                item.insert("commit".into(), serde_json::json!(arm.commit));
                item.insert("name".into(), serde_json::json!(arm.name));
                serde_json::Value::Object(item)
            })
            .collect();
        let artifacts = self
            .artifacts
            .iter()
            .map(|artifact| {
                let mut item = serde_json::Map::new();
                item.insert("reference".into(), serde_json::json!(artifact.reference));
                item.insert("sha256".into(), serde_json::json!(artifact.sha256));
                serde_json::Value::Object(item)
            })
            .collect();
        value.insert("arms".into(), serde_json::Value::Array(arms));
        value.insert("artifacts".into(), serde_json::Value::Array(artifacts));
        value.insert(
            "deviations".into(),
            serde_json::Value::Array(
                self.deviations
                    .iter()
                    .cloned()
                    .map(serde_json::Value::String)
                    .collect(),
            ),
        );
        value.insert(
            "executionId".into(),
            serde_json::json!(self.execution_id.as_str()),
        );
        value.insert("frozenDigest".into(), serde_json::json!(self.frozen_digest));
        value.insert(
            "harnessCommit".into(),
            serde_json::json!(self.harness_commit),
        );
        value.insert(
            "limitations".into(),
            serde_json::Value::Array(
                self.limitations
                    .iter()
                    .cloned()
                    .map(serde_json::Value::String)
                    .collect(),
            ),
        );
        value.insert("lane".into(), serde_json::json!(self.lane.as_str()));
        value.insert("predecessor".into(), serde_json::json!(self.predecessor));
        value.insert(
            "projectId".into(),
            serde_json::json!(self.project_id.as_str()),
        );
        value.insert("repo".into(), serde_json::json!(self.repo));
        value.insert("runId".into(), serde_json::json!(self.run_id));
        value.insert("schema".into(), serde_json::json!(self.schema));
        value.insert("taskId".into(), serde_json::json!(self.task_id.as_str()));
        value.insert("verdict".into(), serde_json::json!(self.verdict));
        serde_json::Value::Object(value).to_string()
    }
}

impl<'de> Deserialize<'de> for BenchmarkProof {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        let raw = serde_json::to_string(&value).map_err(serde::de::Error::custom)?;
        Self::parse(&raw).map_err(serde::de::Error::custom)
    }
}

fn require_keys(
    object: &serde_json::Map<String, serde_json::Value>,
    allowed: &[&str],
) -> Result<(), String> {
    if object.keys().all(|key| allowed.contains(&key.as_str())) && object.len() == allowed.len() {
        Ok(())
    } else {
        Err("unknown or missing benchmark proof key".into())
    }
}
fn lower_hex(value: &str) -> bool {
    value
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}
fn digest(value: &str, field: &str) -> Result<String, String> {
    (value.len() == 64 && lower_hex(value))
        .then(|| value.to_owned())
        .ok_or_else(|| format!("invalid {field}"))
}
fn commit(value: &str, field: &str) -> Result<String, String> {
    (matches!(value.len(), 40 | 64) && lower_hex(value))
        .then(|| value.to_owned())
        .ok_or_else(|| format!("invalid {field}"))
}
fn identifier(value: &str, field: &str) -> Result<String, String> {
    (!value.is_empty()
        && value.len() <= 128
        && value.bytes().enumerate().all(|(index, byte)| {
            (index == 0 && byte.is_ascii_alphanumeric())
                || (index > 0
                    && (byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-')))
        }))
    .then(|| value.to_owned())
    .ok_or_else(|| format!("invalid {field}"))
}
fn bounded_note(value: &str, max: usize, field: &str) -> Result<String, String> {
    (!value.is_empty() && value.chars().count() <= max && !value.chars().any(char::is_control))
        .then(|| value.to_owned())
        .ok_or_else(|| format!("invalid {field}"))
}
fn parse_arms(value: &serde_json::Value) -> Result<Vec<BenchmarkProofArm>, String> {
    let values = value.as_array().ok_or("arms must be an array")?;
    if values.is_empty() || values.len() > 8 {
        return Err("arms must contain 1 to 8 entries".into());
    }
    let mut names = HashSet::new();
    values
        .iter()
        .map(|item| {
            let object = item.as_object().ok_or("arm must be an object")?;
            require_keys(object, &["name", "commit"])?;
            let name = identifier(
                object["name"].as_str().ok_or("arm name must be a string")?,
                "arm name",
            )?;
            if !names.insert(name.clone()) {
                return Err("arm names must be unique".into());
            }
            Ok(BenchmarkProofArm {
                name,
                commit: commit(
                    object["commit"]
                        .as_str()
                        .ok_or("arm commit must be a string")?,
                    "arm commit",
                )?,
            })
        })
        .collect()
}
fn parse_artifacts(value: &serde_json::Value) -> Result<Vec<BenchmarkProofArtifact>, String> {
    let values = value.as_array().ok_or("artifacts must be an array")?;
    if values.is_empty() || values.len() > 8 {
        return Err("artifacts must contain 1 to 8 entries".into());
    }
    values
        .iter()
        .map(|item| {
            let object = item.as_object().ok_or("artifact must be an object")?;
            require_keys(object, &["reference", "sha256"])?;
            let reference = object["reference"]
                .as_str()
                .ok_or("artifact reference must be a string")?;
            if reference.is_empty()
                || reference.chars().count() > 1024
                || reference.chars().any(char::is_control)
            {
                return Err("invalid artifact reference".into());
            }
            Ok(BenchmarkProofArtifact {
                reference: reference.to_owned(),
                sha256: digest(
                    object["sha256"]
                        .as_str()
                        .ok_or("artifact sha256 must be a string")?,
                    "artifact sha256",
                )?,
            })
        })
        .collect()
}
fn parse_notes(value: &serde_json::Value, field: &str) -> Result<Vec<String>, String> {
    let values = value
        .as_array()
        .ok_or_else(|| format!("{field} must be an array"))?;
    if values.len() > 16 {
        return Err(format!("{field} must contain at most 16 entries"));
    }
    values
        .iter()
        .map(|value| {
            bounded_note(
                value
                    .as_str()
                    .ok_or_else(|| format!("{field} entry must be a string"))?,
                512,
                field,
            )
        })
        .collect()
}

struct StrictJson;
impl<'de> Visitor<'de> for StrictJson {
    type Value = serde_json::Value;
    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("strict JSON")
    }
    fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(serde_json::Value::Bool(value))
    }
    fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(serde_json::json!(value))
    }
    fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(serde_json::json!(value))
    }
    fn visit_f64<E>(self, _value: f64) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Err(E::custom("floating-point numbers are forbidden"))
    }
    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(serde_json::Value::String(value.to_owned()))
    }
    fn visit_string<E>(self, value: String) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(serde_json::Value::String(value))
    }
    fn visit_none<E>(self) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(serde_json::Value::Null)
    }
    fn visit_unit<E>(self) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(serde_json::Value::Null)
    }
    fn visit_seq<A>(self, mut access: A) -> Result<Self::Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        let mut values = Vec::new();
        while let Some(value) = access.next_element_seed(StrictSeed)? {
            values.push(value);
        }
        Ok(serde_json::Value::Array(values))
    }
    fn visit_map<A>(self, mut access: A) -> Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        let mut values = serde_json::Map::new();
        while let Some(key) = access.next_key::<String>()? {
            if values.contains_key(&key) {
                return Err(de::Error::custom("duplicate JSON key"));
            }
            values.insert(key, access.next_value_seed(StrictSeed)?);
        }
        Ok(serde_json::Value::Object(values))
    }
}
#[cfg(test)]
mod benchmark_proof_tests {
    use super::*;

    fn valid_json() -> String {
        serde_json::json!({
            "schema": BENCHMARK_PROOF_SCHEMA,
            "executionId": "exec-1",
            "projectId": "project-1",
            "repo": "stabem/GraphHelm",
            "taskId": "issue-2429",
            "lane": "openbot-itachi",
            "at": "2026-11-02T12:00:00Z",
            "runId": "run-1",
            "harnessCommit": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "arms": [{"name": "base", "commit": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}],
            "frozenDigest": "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
            "artifacts": [{"reference": "fixture", "sha256": "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd"}],
            "verdict": "inconclusive",
            "limitations": [],
            "deviations": [],
            "predecessor": null
        })
        .to_string()
    }

    #[test]
    fn canonical_material_is_sorted_and_omits_emission_time() -> Result<(), String> {
        let wire = r###"{"schema":"graphhelm.benchmark-proof/1","executionId":"exec-1","projectId":"project-1","repo":"stabem/GraphHelm","taskId":"issue-2429","lane":"openbot-itachi","at":"2026-11-02T12:00:00Z","runId":"run-1","harnessCommit":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","arms":[{"name":"base","commit":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}],"frozenDigest":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc","artifacts":[{"reference":"fixture/café-雪.json","sha256":"dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd"}],"verdict":"inconclusive","limitations":["quote \" slash \\ newline\\n tab\\t café 雪 😀"],"deviations":[],"predecessor":null}"###;
        let proof = BenchmarkProof::parse(wire).map_err(|error| error.to_string())?;
        assert_eq!(
            proof.canonical_material(),
            r###"{"arms":[{"commit":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","name":"base"}],"artifacts":[{"reference":"fixture/café-雪.json","sha256":"dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd"}],"deviations":[],"executionId":"exec-1","frozenDigest":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc","harnessCommit":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","lane":"openbot-itachi","limitations":["quote \" slash \\ newline\\n tab\\t café 雪 😀"],"predecessor":null,"projectId":"project-1","repo":"stabem/GraphHelm","runId":"run-1","schema":"graphhelm.benchmark-proof/1","taskId":"issue-2429","verdict":"inconclusive"}"###
        );
        let mut later: serde_json::Value =
            serde_json::from_str(wire).map_err(|error| error.to_string())?;
        later["at"] = serde_json::json!("2026-11-03T12:00:00Z");
        assert_eq!(
            BenchmarkProof::parse(&later.to_string())
                .map_err(|error| error.to_string())?
                .canonical_material(),
            proof.canonical_material()
        );
        Ok(())
    }

    #[test]
    fn strict_parser_rejects_duplicate_nested_keys_and_missing_predecessor() -> Result<(), String> {
        let duplicate = valid_json().replace(r#""name":"base""#, r#""name":"base","name":"other""#);
        assert!(BenchmarkProof::parse(&duplicate).is_err());
        let missing = valid_json().replace(r#","predecessor":null"#, "");
        assert!(BenchmarkProof::parse(&missing).is_err());
        Ok(())
    }

    #[test]
    fn binding_validation_rejects_a_different_immutable_subject() -> Result<(), String> {
        let proof = BenchmarkProof::parse(&valid_json()).map_err(|error| error.to_string())?;
        let expected = BenchmarkProofBindings {
            execution_id: "exec-1".into(),
            project_id: "project-1".into(),
            repo: "stabem/GraphHelm".into(),
            task_id: "issue-2429".into(),
            run_id: "run-2".into(),
            harness_commit: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
            lane: "openbot-itachi".into(),
        };
        assert!(proof.validate_bindings(&expected).is_err());
        Ok(())
    }

    #[test]
    fn parser_rejects_arbitrary_verdict_and_invalid_timestamp() -> Result<(), String> {
        assert!(BenchmarkProof::parse(&valid_json().replace("inconclusive", "maybe")).is_err());
        assert!(BenchmarkProof::parse(&valid_json().replace("12:00:00Z", "12:00:00.1Z")).is_err());
        Ok(())
    }

    #[test]
    fn serialized_proof_round_trips_through_strict_decoder() -> Result<(), String> {
        let proof = BenchmarkProof::parse(&valid_json()).map_err(|error| error.to_string())?;
        let wire = serde_json::to_string(&proof).map_err(|error| error.to_string())?;
        assert_eq!(
            BenchmarkProof::parse(&wire).map_err(|error| error.to_string())?,
            proof
        );
        Ok(())
    }
}

struct StrictSeed;
impl<'de> de::DeserializeSeed<'de> for StrictSeed {
    type Value = serde_json::Value;
    fn deserialize<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: de::Deserializer<'de>,
    {
        deserializer.deserialize_any(StrictJson)
    }
}

/// The record kinds a lane (or, for `task.queued`, whoever reads the issue list) writes
/// (DELIVERY.md, "Task records"), and the owner's lane retirement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TaskEventKind {
    #[serde(rename = "task.claimed")]
    Claimed,
    #[serde(rename = "task.planned")]
    Planned,
    #[serde(rename = "task.released")]
    Released,
    #[serde(rename = "task.heartbeat")]
    Heartbeat,
    #[serde(rename = "task.pr_opened")]
    PrOpened,
    #[serde(rename = "task.review_assigned")]
    ReviewAssigned,
    #[serde(rename = "task.review_verdict")]
    ReviewVerdict,
    #[serde(rename = "task.review_activity")]
    ReviewActivity,
    #[serde(rename = "task.merged")]
    Merged,
    #[serde(rename = "task.closed")]
    Closed,
    #[serde(rename = "task.critic_verdict")]
    CriticVerdict,
    /// #1469: the open wave issues its recorder read; the newest record replaces the earlier ones.
    /// It opens no slice; the tasks route serves the ones no live slice holds as the backlog.
    #[serde(rename = "task.queued")]
    Queued,
    /// The owner (or the orchestrator, holding the owner token) retires or restores lanes.
    #[serde(rename = "task.lane_retired")]
    LaneRetired,
    /// #1792: an owner request, the ask in the owner's words. It opens no slice; `requests` reads it.
    #[serde(rename = "task.request_recorded")]
    RequestRecorded,
    /// #1792: an issue opened for a recorded request. It opens no slice; `requests` reads it.
    #[serde(rename = "task.request_linked")]
    RequestLinked,
    /// #1839: the frames a lane captured running one journey at its PR's head. It moves no step;
    /// the issue's journeys view reads it as Now.
    #[serde(rename = "task.journey_frames")]
    JourneyFrames,
    /// #2940: a draft flow handed to journey QA, or the QA's answer. It moves no step; it answers
    /// the task's `next` (`journeyQa` on the slice).
    #[serde(rename = "task.journey_qa")]
    JourneyQa,
}

impl TaskEventKind {
    /// The kind a signal `type` names, or `None` for anything that is not a task record.
    #[must_use]
    pub fn parse(kind: &str) -> Option<Self> {
        Some(match kind {
            "task.claimed" => Self::Claimed,
            "task.planned" => Self::Planned,
            "task.released" => Self::Released,
            "task.heartbeat" => Self::Heartbeat,
            "task.pr_opened" => Self::PrOpened,
            "task.review_assigned" => Self::ReviewAssigned,
            "task.review_verdict" => Self::ReviewVerdict,
            "task.review_activity" => Self::ReviewActivity,
            "task.merged" => Self::Merged,
            "task.closed" => Self::Closed,
            "task.critic_verdict" => Self::CriticVerdict,
            "task.queued" => Self::Queued,
            "task.lane_retired" => Self::LaneRetired,
            "task.request_recorded" => Self::RequestRecorded,
            "task.request_linked" => Self::RequestLinked,
            "task.journey_frames" => Self::JourneyFrames,
            "task.journey_qa" => Self::JourneyQa,
            _ => return None,
        })
    }

    /// The signal `type` spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Claimed => "task.claimed",
            Self::Planned => "task.planned",
            Self::Released => "task.released",
            Self::Heartbeat => "task.heartbeat",
            Self::PrOpened => "task.pr_opened",
            Self::ReviewAssigned => "task.review_assigned",
            Self::ReviewVerdict => "task.review_verdict",
            Self::ReviewActivity => "task.review_activity",
            Self::Merged => "task.merged",
            Self::Closed => "task.closed",
            Self::CriticVerdict => "task.critic_verdict",
            Self::Queued => "task.queued",
            Self::LaneRetired => "task.lane_retired",
            Self::RequestRecorded => "task.request_recorded",
            Self::RequestLinked => "task.request_linked",
            Self::JourneyFrames => "task.journey_frames",
            Self::JourneyQa => "task.journey_qa",
        }
    }
}

/// A review verdict word, as the comment text spells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Verdict {
    #[serde(rename = "APPROVE")]
    Approve,
    #[serde(rename = "APPROVE-WITH-RISK")]
    ApproveWithRisk,
    #[serde(rename = "BLOCK")]
    Block,
}

impl Verdict {
    fn parse(value: &serde_json::Value) -> Option<Self> {
        Self::from_word(value.as_str()?)
    }

    /// The verdict a comment-text word spells, exactly as `as_str` writes it; any other word,
    /// in any other case or with any padding, is no verdict.
    #[must_use]
    pub fn from_word(word: &str) -> Option<Self> {
        match word {
            "APPROVE" => Some(Self::Approve),
            "APPROVE-WITH-RISK" => Some(Self::ApproveWithRisk),
            "BLOCK" => Some(Self::Block),
            _ => None,
        }
    }

    /// The comment-text spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Approve => "APPROVE",
            Self::ApproveWithRisk => "APPROVE-WITH-RISK",
            Self::Block => "BLOCK",
        }
    }
}

/// #467: what one round of the blind design critic decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CriticOutcome {
    Pass,
    Revise,
    Exhausted,
}

/// #467: one round of the design critic, as its `task.critic_verdict` record states it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CriticRound {
    pub round: u64,
    pub score: u64,
    pub pass_score: u64,
    pub max_rounds: u64,
    pub verdict: CriticOutcome,
}

/// #480: the critic a plan's class gets.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CriticConfig {
    pub mode: String,
    pub pass_score: u64,
    pub max_rounds: u64,
}

/// #480: what `task.planned` carries: the keel plan's decided classes, review count, proof, the
/// critic it gets and the plan in one line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskPlan {
    pub classes: Vec<String>,
    pub reviews: u64,
    pub proof: String,
    pub critic: CriticConfig,
    pub summary: String,
}

/// Why a PR slice was closed without a merge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CloseReason {
    Superseded,
    Abandoned,
}

/// One verified `task.*` record: the fields its kind carries, the actor that recorded it, its
/// sequence and the Runtime's own append time (`occurred_at`, which a lane cannot write).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskEventRecord {
    pub kind: TaskEventKind,
    pub actor_id: String,
    pub sequence: u64,
    pub task_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lane: Option<String>,
    /// The claimant's report of who assigned the work, never independently verified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assigned_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub journeys: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_context_sequence: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<Verdict>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment_url: Option<String>,
    /// `owner/name` of the GitHub repository, from the record that opens the task (#420).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closes: Option<Vec<u64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close_reason: Option<CloseReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<u64>,
    /// #477: the issue's (claimed) or the PR's (pr_opened) title and one-line summary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// #514: the issue whose work turned this task up (on `task.claimed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<u64>,
    /// #729: the exact prior claim sequence released by its lane, and its stated reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_sequence: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// #1193: how long a claim stays live without a heartbeat, in seconds; a claim without the
    /// field carries the schema's default, 1800.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_seconds: Option<u64>,
    /// #1193: `graphhelm` on a release the Stop reconciler signed for the lane the record names;
    /// absent on a lane's own release.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub released_by: Option<String>,
    /// An owner release names the slice by the key the tasks route serves instead of a claim
    /// sequence, so a slice with no claim (a plan or a PR recorded first) can be released.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slice_key: Option<String>,
    /// An owner release by slice key may name the lane the work goes to (`reassignedTo`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reassigned_to: Option<String>,
    /// `task.lane_retired`: the lanes it names, and whether it retires (`true`) or restores them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lanes: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired: Option<bool>,
    /// #502: when the Runtime appended the record (its own clock, not the lane's `at`).
    #[serde(default)]
    pub occurred_at: Option<PersistedTimestamp>,
    /// #467: the round a `task.critic_verdict` states.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub critic: Option<CriticRound>,
    /// #480: the lane's keel plan, from `task.planned`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<TaskPlan>,
    /// #1469: the issues a `task.queued` lists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queued: Option<Vec<QueuedIssue>>,
    /// #1797: the repository paths a `task.planned` names as its card's scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paths: Option<Vec<String>>,
    /// #1792: the request a `task.request_recorded` or `task.request_linked` names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    /// #2232: the run that recorded the request a `task.request_linked` names, when it is another
    /// run of the same project; absent means this record's own run (every link before #2232).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_execution_id: Option<String>,
    /// #1792: the owner's ask, from `task.request_recorded`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask: Option<String>,
    /// #1851: what kind of agent the claiming lane is (`claude`, `codex`), as it reported it on
    /// `task.claimed`; absent means unknown. Never guessed from the lane's name. Never
    /// serialized: every door that serves records (the full tasks view, a lane's activity,
    /// requests, status) would otherwise hand it to agent credentials. The one projection that
    /// serves it is the tasks route's liveness rows, which strip it for agents.
    #[serde(default, skip_serializing)]
    pub agent_kind: Option<String>,
    /// #1851: the model the claiming lane runs on (`opus`, `sonnet`, `fast`), as reported; never
    /// serialized, as `agent_kind`.
    #[serde(default, skip_serializing)]
    pub agent_model: Option<String>,
    /// #1839: the run a `task.journey_frames` states, with its sealed frames.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub journey_frames: Option<JourneyFrames>,
    /// #2940: what a `task.journey_qa` states.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub journey_qa: Option<JourneyQaRecord>,
}

/// #1851: `^[a-z][a-z0-9-]{0,31}$`, the `agentKind` a lane reports on `task.claimed`.
#[must_use]
pub fn is_agent_kind(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.first().is_some_and(u8::is_ascii_lowercase)
        && bytes.len() <= 32
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

/// #1851: `^[a-z0-9][a-z0-9._-]{0,63}$`, the `agentModel` a lane reports on `task.claimed`.
#[must_use]
pub fn is_agent_model(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes
        .first()
        .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && bytes.len() <= 64
        && bytes.iter().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        })
}

/// #1851: each lane's newest reported `agentKind` and `agentModel`, each field from the newest
/// `task.claimed` that carries it (records in sequence order). A lane that never reported one
/// has no entry for it.
#[must_use]
pub fn lane_identities(
    records: &[TaskEventRecord],
) -> std::collections::BTreeMap<String, (Option<String>, Option<String>)> {
    let mut out: std::collections::BTreeMap<String, (Option<String>, Option<String>)> =
        std::collections::BTreeMap::new();
    let mut ordered: Vec<&TaskEventRecord> = records
        .iter()
        .filter(|r| r.kind == TaskEventKind::Claimed)
        .collect();
    ordered.sort_by_key(|r| r.sequence);
    for record in ordered {
        let Some(lane) = &record.lane else { continue };
        if record.agent_kind.is_none() && record.agent_model.is_none() {
            continue;
        }
        let entry = out.entry(lane.clone()).or_default();
        if record.agent_kind.is_some() {
            entry.0.clone_from(&record.agent_kind);
        }
        if record.agent_model.is_some() {
            entry.1.clone_from(&record.agent_model);
        }
    }
    out
}

/// #1839: one journey run at a PR head, as a `task.journey_frames` record states it. `evidence`
/// is not in the document: the tasks reader fills it with the sealed attachment ids, one per
/// screen in `screens` order, and leaves the record out when they do not pair up.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JourneyFrames {
    pub journey: String,
    pub result: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ran_at: Option<String>,
    pub screens: Vec<String>,
    #[serde(default)]
    pub evidence: Vec<String>,
}

/// #2940: where a draft flow stands with journey QA.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JourneyQaVerdict {
    /// The author handed the flow to a QA session; no answer yet.
    Requested,
    /// The QA approved the flow.
    Pass,
    /// The QA rejected the flow; the author fixes it.
    Reject,
}

impl JourneyQaVerdict {
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "requested" => Some(Self::Requested),
            "pass" => Some(Self::Pass),
            "reject" => Some(Self::Reject),
            _ => None,
        }
    }
}

/// #2940: one `task.journey_qa` as the document states it. `digest` is the flow digest the record
/// speaks about; it is stored and served, never checked here (the Runtime reads no flow files).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JourneyQaRecord {
    pub flow: String,
    pub verdict: JourneyQaVerdict,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

/// #2940: the newest record about one flow of a slice, as `TaskState.journeyQa` serves it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JourneyQa {
    pub flow: String,
    pub verdict: JourneyQaVerdict,
    /// The actor that recorded it.
    pub by: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

/// #2940: the slice a `task.journey_qa` of `task_id` belongs to: the newest open one (greatest
/// `last_sequence`, the later candidate on a tie). The fold and the Runtime's admission both ask
/// this, so a record is judged against the slice that will hold it. `candidates` pairs each slice
/// with any index the caller wants back.
pub fn journey_qa_slice<'a, I>(candidates: I, task_id: &str) -> Option<usize>
where
    I: IntoIterator<Item = (usize, &'a TaskState)>,
{
    candidates
        .into_iter()
        .filter(|(_, state)| state.task_id == task_id && state.is_open())
        .max_by_key(|(_, state)| state.last_sequence)
        .map(|(index, _)| index)
}

/// The most attachments one signal carries (#313); a run with more screens records several.
pub const MAX_JOURNEY_FRAMES: usize = 4;

/// #2940: a flow digest, `^[A-Za-z0-9][A-Za-z0-9:._-]{0,127}$`; the Runtime only bounds it.
pub fn qa_digest(value: &serde_json::Value) -> Option<String> {
    let s = value.as_str()?;
    let bytes = s.as_bytes();
    (!bytes.is_empty()
        && bytes.len() <= 128
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-')))
    .then(|| s.to_owned())
}

/// A screen id as the preview store names its frame file: `[A-Za-z0-9._-]`, 1 to 128, no leading dot.
fn screen_id(value: &serde_json::Value) -> Option<String> {
    let id = value.as_str()?;
    (!id.is_empty()
        && id.len() <= 128
        && !id.starts_with('.')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')))
    .then(|| id.to_owned())
}

/// #1469: one open wave issue as a `task.queued` record lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueuedIssue {
    pub issue: u64,
    pub title: String,
    pub opened_at: String,
}

/// #1469: the most issues one `task.queued` lists (the schema's `maxItems`), so a record stays
/// under the Runtime's 8 KiB description limit.
pub const MAX_QUEUED_ISSUES: usize = 25;

/// #1469: the newest `task.queued` record's issues that no live slice holds as its
/// issue, oldest first. An issue missing from the newest list is not shown.
#[must_use]
pub fn backlog(records: &[TaskEventRecord], tasks: &[TaskState]) -> Vec<QueuedIssue> {
    let Some(newest) = records
        .iter()
        .filter(|r| r.kind == TaskEventKind::Queued)
        .max_by_key(|r| r.sequence)
    else {
        return Vec::new();
    };
    // A slice holds its issue while it is live: not released by its lane (a released claim stays
    // in the fold with `released_by` set) and not merged.
    let held = |n: u64| tasks.iter().any(|t| t.issue == Some(n) && t.is_open());
    let mut out: Vec<QueuedIssue> = newest
        .queued
        .iter()
        .flatten()
        .filter(|q| !held(q.issue))
        .cloned()
        .collect();
    out.sort_by(|a, b| a.opened_at.cmp(&b.opened_at).then(a.issue.cmp(&b.issue)));
    out
}

impl TaskEventRecord {
    fn new(kind: TaskEventKind, actor_id: &str, task_id: &str) -> Self {
        Self {
            kind,
            actor_id: actor_id.to_owned(),
            sequence: 0,
            task_id: task_id.to_owned(),
            issue: None,
            pr: None,
            lane: None,
            assigned_by: None,
            branch: None,
            head_sha: None,
            journeys: None,
            reviewer: None,
            activity: None,
            review_context_sequence: None,
            revision: None,
            verdict: None,
            comment_url: None,
            repo: None,
            merge_sha: None,
            closes: None,
            close_reason: None,
            superseded_by: None,
            title: None,
            summary: None,
            parent: None,
            claim_sequence: None,
            reason: None,
            lease_seconds: None,
            released_by: None,
            slice_key: None,
            reassigned_to: None,
            lanes: None,
            retired: None,
            occurred_at: None,
            critic: None,
            plan: None,
            queued: None,
            agent_kind: None,
            agent_model: None,
            paths: None,
            request_id: None,
            request_execution_id: None,
            ask: None,
            journey_frames: None,
            journey_qa: None,
        }
    }
}

// ---- field readers: the same bounds as `task-event.schema.json` and the Runtime's admission ----

fn has_control(value: &str) -> bool {
    value.chars().any(char::is_control)
}

/// A nonempty string of at most `maximum` UTF-16 units without C0/DEL characters (the Studio
/// counted `.length`, which is UTF-16 units; kept so an old log folds the same).
fn text(value: &serde_json::Value, maximum: usize) -> Option<String> {
    let s = value.as_str()?;
    let units = s.encode_utf16().count();
    (units > 0
        && units <= maximum
        && !s
            .chars()
            .any(|c| matches!(c, '\u{0000}'..='\u{001f}' | '\u{007f}')))
    .then(|| s.to_owned())
}

/// A nonempty string of at most `maximum` code points without control characters.
fn words_text(value: &serde_json::Value, maximum: usize) -> Option<String> {
    let s = value.as_str()?;
    (!s.is_empty() && s.chars().count() <= maximum && !has_control(s)).then(|| s.to_owned())
}

/// A positive integer.
fn count(value: &serde_json::Value) -> Option<u64> {
    value.as_u64().filter(|n| *n > 0)
}

fn bounded(value: &serde_json::Value, min: u64, max: u64) -> Option<u64> {
    value.as_u64().filter(|n| (min..=max).contains(n))
}

/// `^[A-Za-z0-9][A-Za-z0-9._:-]{0,127}$`.
fn task_identity(value: &serde_json::Value) -> Option<String> {
    let s = value.as_str()?;
    let bytes = s.as_bytes();
    let first = *bytes.first()?;
    (bytes.len() <= 128
        && first.is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-')))
    .then(|| s.to_owned())
}

/// #1797: the most paths one `task.planned` names (the schema's `maxItems`), and the longest path.
pub const MAX_PLANNED_PATHS: usize = 64;
pub const MAX_PLANNED_PATH_CHARS: usize = 256;

/// #1797: one repository-relative path as `task-event.schema.json` `$defs.path` admits it:
/// `/`-separated segments of `[A-Za-z0-9._@+-]`, none empty, `.` or `..`, so no absolute path,
/// drive, backslash or traversal reaches the read model.
#[must_use]
pub fn planned_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= MAX_PLANNED_PATH_CHARS
        && path.split('/').all(|segment| {
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._@+-".contains(&b))
        })
}

/// #1797: a `paths` list: 1 to [`MAX_PLANNED_PATHS`] distinct [`planned_path`]s, else `None`.
#[must_use]
pub fn planned_paths(value: &serde_json::Value) -> Option<Vec<String>> {
    let items = value.as_array()?;
    if items.is_empty() || items.len() > MAX_PLANNED_PATHS {
        return None;
    }
    let mut paths: Vec<String> = Vec::with_capacity(items.len());
    for item in items {
        let path = item.as_str().filter(|path| planned_path(path))?;
        if paths.iter().any(|seen| seen == path) {
            return None;
        }
        paths.push(path.to_owned());
    }
    Some(paths)
}

fn journey_ids(value: &serde_json::Value) -> Option<Vec<String>> {
    value.as_array()?.iter().map(task_identity).collect()
}

/// `^[0-9a-f]{7,64}$`.
/// #1262: two spellings of one commit. Heads are parsed by `sha` (7..=64 lowercase hex), and a
/// lane may record the same commit short in `pr_opened` and full in `review_verdict`; comparing
/// them exactly made a BLOCK invisible and the stall rule name the reviewer as owing a verdict
/// already given. Equal when one is a prefix of the other; exact equality is the special case.
fn same_head(a: &str, b: &str) -> bool {
    a.len() >= 7 && b.len() >= 7 && (a.starts_with(b) || b.starts_with(a))
}

/// `same_head` over optional heads; two absent heads are equal, as `==` said before.
fn same_opt_head(a: Option<&String>, b: Option<&String>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => same_head(a, b),
        (None, None) => true,
        _ => false,
    }
}

fn sha(value: &serde_json::Value) -> Option<String> {
    let s = value.as_str()?;
    ((7..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
    .then(|| s.to_owned())
}

/// `owner/name` (#420), the rule of `task-event.schema.json` `$defs.repo`:
/// `^[A-Za-z0-9][A-Za-z0-9-]{0,38}/(\.\.?[A-Za-z0-9_-][A-Za-z0-9_.-]{0,97}|[A-Za-z0-9_-][A-Za-z0-9_.-]{0,99})$`
/// and at most 140 characters.
#[must_use]
pub fn valid_repo(value: &str) -> bool {
    if value.len() > 140 {
        return false;
    }
    let Some((owner, name)) = value.split_once('/') else {
        return false;
    };
    let owner = owner.as_bytes();
    let owner_ok = !owner.is_empty()
        && owner.len() <= 39
        && owner[0].is_ascii_alphanumeric()
        && owner[1..]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'-');
    if !owner_ok {
        return false;
    }
    let name = name.as_bytes();
    let rest_ok = |rest: &[u8], max: usize| {
        !rest.is_empty()
            && rest.len() <= max
            && (rest[0].is_ascii_alphanumeric() || matches!(rest[0], b'_' | b'-'))
            && rest[1..]
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    };
    if let Some(dotted) = name.strip_prefix(b"..") {
        rest_ok(dotted, 98)
    } else if let Some(dotted) = name.strip_prefix(b".") {
        rest_ok(dotted, 98)
    } else {
        rest_ok(name, 100)
    }
}

/// Optional `repo`: absent is `Ok(None)`, malformed is `Err(())` (the record is refused).
fn repository(document: &serde_json::Map<String, serde_json::Value>) -> Result<Option<String>, ()> {
    match document.get("repo") {
        None => Ok(None),
        Some(value) => match value.as_str() {
            Some(repo) if valid_repo(repo) => Ok(Some(repo.to_owned())),
            _ => Err(()),
        },
    }
}

/// #477: optional `title` / `summary`; present but malformed refuses the record.
fn words(
    document: &serde_json::Map<String, serde_json::Value>,
) -> Result<(Option<String>, Option<String>), ()> {
    let title = match document.get("title") {
        None => None,
        Some(value) => Some(words_text(value, 200).ok_or(())?),
    };
    let summary = match document.get("summary") {
        None => None,
        Some(value) => Some(words_text(value, 300).ok_or(())?),
    };
    Ok((title, summary))
}

const TASK_CLASSES: [&str; 4] = ["docs", "code", "user_visible", "invariant"];
const PROOFS: [&str; 4] = ["none", "tests", "journey", "both"];

/// The same bounds as `task-event.schema.json`'s `task.planned` and the Runtime's admission.
fn task_plan(document: &serde_json::Map<String, serde_json::Value>) -> Option<TaskPlan> {
    let classes = document.get("classes")?.as_array()?;
    if classes.is_empty() || classes.len() > 4 {
        return None;
    }
    let mut seen: Vec<&str> = Vec::new();
    for class in classes {
        let class = class.as_str()?;
        if !TASK_CLASSES.contains(&class) || seen.contains(&class) {
            return None;
        }
        seen.push(class);
    }
    let reviews = bounded(document.get("reviews")?, 1, 5)?;
    let proof = document.get("proof")?.as_str()?;
    if !PROOFS.contains(&proof) {
        return None;
    }
    let critic = document.get("critic")?.as_object()?;
    if !critic
        .keys()
        .all(|key| matches!(key.as_str(), "mode" | "passScore" | "maxRounds"))
    {
        return None;
    }
    let mode = critic.get("mode")?.as_str()?;
    if !matches!(mode, "none" | "design") {
        return None;
    }
    let pass_score = bounded(critic.get("passScore")?, 1, 10)?;
    let max_rounds = bounded(critic.get("maxRounds")?, 1, 5)?;
    let summary_value = document.get("summary")?;
    let summary = summary_value.as_str()?;
    if summary.chars().count() > 300 {
        return None;
    }
    let summary = text(summary_value, summary.encode_utf16().count())?;
    Some(TaskPlan {
        classes: seen.into_iter().map(str::to_owned).collect(),
        reviews,
        proof: proof.to_owned(),
        critic: CriticConfig {
            mode: mode.to_owned(),
            pass_score,
            max_rounds,
        },
        summary,
    })
}

/// One record, or `None` when the description is not a well-formed `task.*` document for `kind`
/// or names another actor than the one that recorded it (the Runtime refuses those too; this
/// keeps an old log honest). `sequence` and `occurred_at` are the recorded event's.
#[must_use]
pub fn parse_task_event(
    kind: &str,
    actor_id: &str,
    description: &str,
    sequence: u64,
    occurred_at: Option<PersistedTimestamp>,
) -> Option<TaskEventRecord> {
    if description.len() > MAX_ENVELOPE_BYTES {
        return None;
    }
    let kind = TaskEventKind::parse(kind)?;
    let document: serde_json::Value = serde_json::from_str(description).ok()?;
    let document = document.as_object()?;
    let field = |key: &str| document.get(key).unwrap_or(&serde_json::Value::Null);
    let task_id = task_identity(field("taskId"))?;
    if field("schema") != TASK_EVENT_SCHEMA || count(field("revision")).is_none() {
        return None;
    }
    let is_actor = |key: &str| field(key).as_str() == Some(actor_id);
    let mut record = TaskEventRecord::new(kind, actor_id, &task_id);
    record.sequence = sequence;
    record.occurred_at = occurred_at;
    match kind {
        TaskEventKind::Claimed => {
            let repo = repository(document).ok()?;
            let issue = count(field("issue"))?;
            let lane = text(field("lane"), 128);
            let assigned_by = match document.get("assignedBy") {
                None => None,
                Some(value) => {
                    let s = value.as_str()?;
                    if s.chars().count() > 128 || has_control(s) {
                        return None;
                    }
                    let assigner = text(value, s.encode_utf16().count())?;
                    if Some(&assigner) == lane.as_ref() {
                        return None;
                    }
                    Some(assigner)
                }
            };
            let branch = text(field("branch"), 256)?;
            let (title, summary) = words(document).ok()?;
            let parent = match document.get("parent") {
                None => None,
                Some(value) => Some(count(value)?),
            };
            // #577: a claim may name its journeys; a malformed list drops the field, never the claim.
            let journeys = document.get("journeys").and_then(journey_ids);
            if lane.as_deref() != Some(actor_id) {
                return None;
            }
            // #1851: the lane's own kind and model; a malformed one refuses the claim, as the
            // Runtime's admission does.
            let reported = |key: &str, valid: fn(&str) -> bool| match document.get(key) {
                None => Some(None),
                Some(value) => value
                    .as_str()
                    .filter(|s| valid(s))
                    .map(|s| Some(s.to_owned())),
            };
            record.agent_kind = reported("agentKind", is_agent_kind)?;
            record.agent_model = reported("agentModel", is_agent_model)?;
            record.issue = Some(issue);
            record.lane = lane;
            record.branch = Some(branch);
            record.title = title;
            record.summary = summary;
            record.assigned_by = assigned_by;
            record.repo = repo;
            record.parent = parent;
            record.journeys = journeys;
            // #1193: the lease, 60 s to a day; absent means the schema's default.
            record.lease_seconds = Some(match document.get("leaseSeconds") {
                None => 1800,
                Some(value) => bounded(value, 60, 86400)?,
            });
        }
        TaskEventKind::Planned => {
            let plan = task_plan(document)?;
            if !is_actor("lane") {
                return None;
            }
            record.lane = Some(actor_id.to_owned());
            record.plan = Some(plan);
            // #1797: the card's paths; the Runtime refuses a malformed list, an old log drops it.
            record.paths = document.get("paths").and_then(planned_paths);
        }
        TaskEventKind::Released if document.contains_key("sliceKey") => {
            // An owner release by slice key: the signer is the releaser and names itself in
            // `releasedBy`; the lane is the slice's. Admission takes it from an owner only, and
            // the tasks route drops one recorded under any other actor type.
            let slice_key = text(field("sliceKey"), 256)?;
            let reason = field("reason").as_str()?;
            if document.contains_key("claimSequence")
                || reason.chars().count() > 500
                || has_control(reason)
                || !is_actor("releasedBy")
            {
                return None;
            }
            record.lane = Some(text(field("lane"), 128)?);
            record.reason = Some(text(field("reason"), 1000)?);
            record.slice_key = Some(slice_key);
            record.reassigned_to = match document.get("reassignedTo") {
                None => None,
                Some(_) => Some(text(field("reassignedTo"), 128)?),
            };
            record.released_by = Some(actor_id.to_owned());
        }
        TaskEventKind::RequestRecorded => {
            if !document.keys().all(|key| {
                matches!(
                    key.as_str(),
                    "schema"
                        | "taskId"
                        | "revision"
                        | "at"
                        | "requestId"
                        | "ask"
                        | "title"
                        | "recordedBy"
                )
            }) || !is_actor("recordedBy")
            {
                return None;
            }
            let ask = field("ask").as_str()?;
            if ask.trim().is_empty() || ask.chars().count() > 2000 {
                return None;
            }
            let (title, _) = words(document).ok()?;
            record.request_id = Some(task_identity(field("requestId"))?);
            record.ask = Some(ask.to_owned());
            record.title = title;
            // #1792: a later record supersedes ask and title only from the same recorder with a
            // higher revision; the fold and the Runtime's admission compare it.
            record.revision = Some(count(field("revision"))?);
        }
        TaskEventKind::RequestLinked => {
            if !document.keys().all(|key| {
                matches!(
                    key.as_str(),
                    "schema"
                        | "taskId"
                        | "revision"
                        | "at"
                        | "requestId"
                        | "requestExecutionId"
                        | "issue"
                        | "linkedBy"
                )
            }) || !is_actor("linkedBy")
            {
                return None;
            }
            record.request_id = Some(task_identity(field("requestId"))?);
            if document.contains_key("requestExecutionId") {
                record.request_execution_id = Some(task_identity(field("requestExecutionId"))?);
            }
            record.issue = Some(count(field("issue"))?);
        }
        TaskEventKind::JourneyFrames => {
            if !document.keys().all(|key| {
                matches!(
                    key.as_str(),
                    "schema"
                        | "taskId"
                        | "revision"
                        | "at"
                        | "pr"
                        | "headSha"
                        | "journey"
                        | "result"
                        | "ranAt"
                        | "screens"
                        | "lane"
                )
            }) || !is_actor("lane")
            {
                return None;
            }
            let result = field("result").as_str()?;
            if !matches!(result, "pass" | "fail") {
                return None;
            }
            let screens = field("screens")
                .as_array()
                .filter(|screens| (1..=MAX_JOURNEY_FRAMES).contains(&screens.len()))?
                .iter()
                .map(screen_id)
                .collect::<Option<Vec<_>>>()?;
            if screens.iter().collect::<BTreeSet<_>>().len() != screens.len() {
                return None;
            }
            let ran_at = match document.get("ranAt") {
                None => None,
                Some(value) => Some(text(value, 64)?),
            };
            record.pr = Some(count(field("pr"))?);
            record.head_sha = Some(sha(field("headSha"))?);
            record.lane = Some(actor_id.to_owned());
            record.journey_frames = Some(JourneyFrames {
                journey: task_identity(field("journey"))?,
                result: result.to_owned(),
                ran_at,
                screens,
                evidence: Vec::new(),
            });
        }
        TaskEventKind::JourneyQa => {
            if !document.keys().all(|key| {
                matches!(
                    key.as_str(),
                    "schema" | "taskId" | "revision" | "at" | "flow" | "verdict" | "digest" | "by"
                )
            }) || !is_actor("by")
            {
                return None;
            }
            let digest = match document.get("digest") {
                None => None,
                Some(value) => Some(qa_digest(value)?),
            };
            record.journey_qa = Some(JourneyQaRecord {
                flow: task_identity(field("flow"))?,
                verdict: JourneyQaVerdict::parse(field("verdict").as_str()?)?,
                digest,
            });
        }
        TaskEventKind::LaneRetired => {
            let lanes = field("lanes")
                .as_array()
                .filter(|lanes| (1..=64).contains(&lanes.len()))?
                .iter()
                .map(|lane| text(lane, 128))
                .collect::<Option<Vec<_>>>()?;
            let reason = field("reason").as_str()?;
            if reason.chars().count() > 500 || has_control(reason) {
                return None;
            }
            record.retired = Some(field("retired").as_bool()?);
            record.reason = Some(text(field("reason"), 1000)?);
            record.lanes = Some(lanes);
        }
        TaskEventKind::Released => {
            let claim_sequence = count(field("claimSequence"))?;
            let reason = field("reason").as_str()?;
            if reason.chars().count() > 500 || has_control(reason) {
                return None;
            }
            let reason = text(field("reason"), 1000)?;
            let lane = text(field("lane"), 128)?;
            // #1193: `releasedBy: graphhelm` is the Stop reconciler ending another lane's lapsed
            // claim; it is read only when `graphhelm` signed it and `lane` names someone else.
            // Without it, the release is the lane's own (the same identity rule as the Runtime).
            let released_by = match document.get("releasedBy") {
                None => {
                    if lane != actor_id {
                        return None;
                    }
                    None
                }
                Some(value) => {
                    if value.as_str() != Some("graphhelm")
                        || actor_id != "graphhelm"
                        || lane == "graphhelm"
                    {
                        return None;
                    }
                    Some("graphhelm".to_owned())
                }
            };
            record.lane = Some(lane);
            record.claim_sequence = Some(claim_sequence);
            record.reason = Some(reason);
            record.released_by = released_by;
        }
        TaskEventKind::Heartbeat => {
            if !is_actor("lane")
                || !document.keys().all(|key| {
                    matches!(
                        key.as_str(),
                        "schema" | "taskId" | "revision" | "at" | "lane" | "reason"
                    )
                })
            {
                return None;
            }
            // #1556: an optional reason says what the waiting lane is waiting on, bounded as a
            // release reason. A heartbeat that carries one is a step for liveness; without one
            // (the Stop hook's) it renews the lease only.
            if document.contains_key("reason") {
                let reason = field("reason").as_str()?;
                if reason.is_empty() || reason.chars().count() > 500 || has_control(reason) {
                    return None;
                }
                record.reason = Some(reason.to_owned());
            }
            record.lane = Some(actor_id.to_owned());
        }
        TaskEventKind::PrOpened => {
            let repo = repository(document).ok()?;
            let pr = count(field("pr"))?;
            let head_sha = sha(field("headSha"))?;
            let lane = text(field("lane"), 128)?;
            let journeys = journey_ids(field("journeys"))?;
            let (title, summary) = words(document).ok()?;
            if lane != actor_id {
                return None;
            }
            record.pr = Some(pr);
            record.head_sha = Some(head_sha);
            record.lane = Some(lane);
            record.journeys = Some(journeys);
            record.title = title;
            record.summary = summary;
            record.repo = repo;
        }
        TaskEventKind::ReviewAssigned => {
            record.pr = Some(count(field("pr"))?);
            record.head_sha = Some(sha(field("headSha"))?);
            record.reviewer = Some(text(field("reviewer"), 128)?);
        }
        TaskEventKind::ReviewVerdict => {
            let pr = count(field("pr"))?;
            let head_sha = sha(field("headSha"))?;
            let verdict = Verdict::parse(field("verdict"))?;
            let comment_url = text(field("commentUrl"), 512)?;
            if !is_actor("reviewer") {
                return None;
            }
            record.pr = Some(pr);
            record.head_sha = Some(head_sha);
            record.reviewer = Some(actor_id.to_owned());
            record.verdict = Some(verdict);
            record.comment_url = Some(comment_url);
        }
        TaskEventKind::ReviewActivity => {
            if !document.keys().all(|key| {
                matches!(
                    key.as_str(),
                    "schema"
                        | "taskId"
                        | "revision"
                        | "at"
                        | "repo"
                        | "pr"
                        | "headSha"
                        | "reviewer"
                        | "reviewContextSequence"
                        | "activity"
                        | "reason"
                )
            }) || !is_actor("reviewer")
            {
                return None;
            }
            let activity = field("activity").as_str()?;
            let head = sha(field("headSha"))?;
            if head.len() != 40 {
                return None;
            }
            match activity {
                "waiting" => {
                    let reason = field("reason").as_str()?;
                    if reason.trim().is_empty()
                        || reason.chars().count() > 500
                        || has_control(reason)
                    {
                        return None;
                    }
                    record.reason = Some(reason.to_owned());
                }
                "started" | "resumed" if !document.contains_key("reason") => {}
                _ => return None,
            }
            record.repo = Some(repository(document).ok()??);
            record.pr = Some(count(field("pr"))?);
            record.head_sha = Some(head);
            record.reviewer = Some(actor_id.to_owned());
            record.review_context_sequence = Some(count(field("reviewContextSequence"))?);
            record.revision = Some(count(field("revision"))?);
            record.activity = Some(activity.to_owned());
        }
        TaskEventKind::Merged => {
            let pr = count(field("pr"))?;
            let merge_sha = sha(field("mergeSha"))?;
            let closes: Vec<u64> = field("closes")
                .as_array()?
                .iter()
                .map(count)
                .collect::<Option<_>>()?;
            if !is_actor("merger") {
                return None;
            }
            record.pr = Some(pr);
            record.merge_sha = Some(merge_sha);
            record.closes = Some(closes);
        }
        TaskEventKind::Closed => {
            let pr = count(field("pr"))?;
            let reason = match field("reason").as_str()? {
                "superseded" => CloseReason::Superseded,
                "abandoned" => CloseReason::Abandoned,
                _ => return None,
            };
            let by = count(field("by"))?;
            record.pr = Some(pr);
            record.close_reason = Some(reason);
            record.superseded_by = Some(by);
        }
        TaskEventKind::CriticVerdict => {
            // The same rule as the Runtime's admission: the verdict agrees with the score and the
            // round, so an old or foreign log cannot draw an under-threshold pass.
            let round = bounded(field("round"), 1, 5)?;
            let score = bounded(field("score"), 0, 10)?;
            let pass_score = bounded(field("passScore"), 1, 10)?;
            let max_rounds = bounded(field("maxRounds"), 1, 5)?;
            if round > max_rounds || !is_actor("lane") {
                return None;
            }
            let verdict = match field("verdict").as_str()? {
                "pass" if score >= pass_score => CriticOutcome::Pass,
                "revise" if score < pass_score && round < max_rounds => CriticOutcome::Revise,
                "exhausted" if score < pass_score && round == max_rounds => {
                    CriticOutcome::Exhausted
                }
                _ => return None,
            };
            record.lane = Some(actor_id.to_owned());
            record.critic = Some(CriticRound {
                round,
                score,
                pass_score,
                max_rounds,
                verdict,
            });
        }
        TaskEventKind::Queued => {
            let repo = repository(document).ok()?;
            if !document.keys().all(|key| {
                matches!(
                    key.as_str(),
                    "schema" | "taskId" | "revision" | "at" | "repo" | "issues"
                )
            }) {
                return None;
            }
            let items = field("issues").as_array()?;
            if items.len() > MAX_QUEUED_ISSUES {
                return None;
            }
            let mut queued = Vec::with_capacity(items.len());
            for item in items {
                let item = item.as_object()?;
                if !item
                    .keys()
                    .all(|key| matches!(key.as_str(), "issue" | "title" | "openedAt"))
                {
                    return None;
                }
                let get = |key: &str| item.get(key).unwrap_or(&serde_json::Value::Null);
                queued.push(QueuedIssue {
                    issue: count(get("issue"))?,
                    title: words_text(get("title"), 200)?,
                    opened_at: text(get("openedAt"), 64)?,
                });
            }
            record.repo = repo;
            record.queued = Some(queued);
        }
    }
    Some(record)
}

// ---- the fold ----

/// #480: a claimed task is planning until its `task.planned`; a `design` plan then waits on its
/// critic (#467) before implementation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskStep {
    Plan,
    Critic,
    Implement,
    Review,
    Merge,
    Merged,
}

impl TaskStep {
    /// The lowercase step name the views draw.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Plan => "plan",
            Self::Critic => "critic",
            Self::Implement => "implement",
            Self::Review => "review",
            Self::Merge => "merge",
            Self::Merged => "merged",
        }
    }
}

/// #502: when a slice entered its step and what it spent in the steps it left, from the Runtime's
/// append time of each record.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepClock {
    /// When the slice entered its current step, or `None` when no record carried a time.
    pub since: Option<PersistedTimestamp>,
    /// Time of the most recent record in the current step; idle time starts after this point.
    pub last_at: Option<PersistedTimestamp>,
    /// Milliseconds spent in each step the slice has left, summed over every visit.
    pub spent: BTreeMap<String, i64>,
}

/// Whether time spent in `step` is booked on the clock; a new step must say so here.
const fn timed_step(step: TaskStep) -> bool {
    match step {
        TaskStep::Plan
        | TaskStep::Critic
        | TaskStep::Implement
        | TaskStep::Review
        | TaskStep::Merge => true,
        TaskStep::Merged => false,
    }
}

/// #2703/#2739: the time a record gives the clock. A record that leaves the step as it was and
/// names a head other than the slice's current one (both known) gives none, so it cannot restart
/// the wait of the current head's reviewer. Any other record gives its own time: a record that
/// changes the step must always book it, and a record with no head, or one on a slice that has no
/// head yet, speaks for the current head.
fn clock_time(
    step_unchanged: bool,
    event_head: Option<&String>,
    current_head: Option<&String>,
    occurred_at: Option<PersistedTimestamp>,
) -> Option<PersistedTimestamp> {
    let older_head =
        event_head.is_some() && current_head.is_some() && !same_opt_head(event_head, current_head);
    if step_unchanged && older_head {
        None
    } else {
        occurred_at
    }
}

/// Moves the clock when a record changes the slice's step. A record that leaves the step as it
/// was (an assignment, a stray verdict) only starts the clock when it had no start yet.
pub fn clock_step(
    clock: &mut StepClock,
    before: TaskStep,
    after: TaskStep,
    at: Option<PersistedTimestamp>,
    resume_after_gap: bool,
) {
    let millis = |t: &PersistedTimestamp| t.as_datetime().timestamp_millis();
    let now = at.as_ref().map(millis);
    let since = clock.since.as_ref().map(millis);
    let last_at = clock.last_at.as_ref().or(clock.since.as_ref()).map(millis);
    if resume_after_gap
        && let (Some(since_ms), Some(last_ms), Some(now_ms)) = (since, last_at, now)
        && now_ms >= last_ms
        && now_ms - last_ms >= ACTIVE_GAP_MS
    {
        if last_ms > since_ms && timed_step(before) {
            *clock.spent.entry(before.as_str().to_owned()).or_insert(0) += last_ms - since_ms;
        }
        clock.since = at.clone();
        clock.last_at = at;
        return;
    }
    if before == after {
        if clock.since.is_none() && at.is_some() {
            clock.since = at.clone();
        }
        if at.is_some() {
            clock.last_at = at;
        }
        return;
    }
    if let (Some(since_ms), Some(now_ms)) = (since, now)
        && now_ms >= since_ms
        && timed_step(before)
    {
        *clock.spent.entry(before.as_str().to_owned()).or_insert(0) += now_ms - since_ms;
    }
    clock.since = at.clone();
    clock.last_at = at;
}

/// #514: one round of the review loop: the BLOCK, and the head the author pushed in answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewRound {
    pub reviewer: String,
    pub head_sha: String,
    pub comment_url: String,
    pub fix_head: Option<String>,
    pub blocked_at: Option<PersistedTimestamp>,
    pub fixed_at: Option<PersistedTimestamp>,
}

/// A BLOCK on the current head that no newer head or verdict has answered.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Blocker {
    pub reviewer: String,
    pub head_sha: String,
    pub comment_url: String,
}

/// APPROVE-WITH-RISK on the current head.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RiskApproval {
    pub reviewer: String,
    pub comment_url: String,
}

/// An assignment for a head no `pr_opened` has named yet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingReviewer {
    pub head_sha: String,
    pub reviewer: String,
}

/// #457: a verdict that does not speak for the current head, with its reason.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "lowercase")]
pub enum StrayVerdict {
    /// A head no `pr_opened` has named yet; applied if that `pr_opened` arrives later.
    #[serde(rename_all = "camelCase")]
    Unrecorded {
        reviewer: String,
        verdict: String,
        head_sha: String,
        record: Box<TaskEventRecord>,
    },
    /// An older recorded head that a newer push superseded.
    #[serde(rename_all = "camelCase")]
    Superseded {
        reviewer: String,
        verdict: String,
        head_sha: String,
        superseded_by: String,
    },
}

/// One slice of a task (#460: its PR once one is recorded, else its claim), with the step that is
/// lit and everything a view needs to draw it.
///
/// #1211: the wire shape is the Studio's `TaskState` contract (`apps/studio/src/runtime/team-tasks.ts`).
/// Fields that type declares `| null` serialise `null` when absent; fields it declares optional
/// (`?:`) and never writes as `null` — `pendingReviewer`, `approvedWithRisk`, `approvedBy`, `completionRecorded`,
/// `claimSequence`, `releasedBy` — are OMITTED when absent, because the views read
/// `releasedBy === undefined` as "the claim is live"; a `null` there emptied the Lanes kanban.
/// A reviewer statement bound to one current review generation; no lease or verdict semantics.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewActivity {
    pub activity: String,
    pub reviewer: String,
    pub head_sha: String,
    pub review_context_sequence: u64,
    pub revision: u64,
    pub sequence: u64,
    pub occurred_at: PersistedTimestamp,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskState {
    /// Unique in the fold: `<taskId>#pr-<N>` or `<taskId>#claim-<index>`.
    pub key: String,
    pub task_id: String,
    /// The branch the slice's `task.claimed` named, if any.
    pub branch: Option<String>,
    pub issue: Option<u64>,
    pub pr: Option<u64>,
    pub lane: Option<String>,
    pub assigned_by: Option<String>,
    /// Only explicit review assignments; `reviewers` also includes verdict authors.
    pub assigned_reviewers: Vec<String>,
    /// Assignment on the current head only; older reviewers remain in `reviewers`.
    pub current_reviewer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_context_sequence: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_activity_revision: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_activity: Option<ReviewActivity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_reviewer: Option<PendingReviewer>,
    pub head_sha: Option<String>,
    pub journeys: Vec<String>,
    /// #480: the lane's recorded keel plan; `None` when none was recorded.
    pub plan: Option<TaskPlan>,
    /// The step that is lit.
    pub step: TaskStep,
    pub blocked_by: Option<Blocker>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_with_risk: Option<RiskApproval>,
    /// #2829: the reviewer whose APPROVE or APPROVE-WITH-RISK on the current head left no block
    /// (the newest, when several approved). Cleared by a new head and by a BLOCK. Omitted while
    /// absent. The fold records who approved whatever the assignment says, and accepts an author's
    /// own verdict; whether that approval may merge is not decided here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_by: Option<String>,
    /// Sequence of the current unanswered BLOCK.
    pub blocked_sequence: Option<u64>,
    /// Most recent task record written by this slice's author.
    pub author_last_sequence: Option<u64>,
    /// Trusted Runtime time of this open claim's newest heartbeat; never a lifecycle step.
    pub last_heartbeat_at: Option<PersistedTimestamp>,
    pub reviewers: Vec<String>,
    pub merge_sha: Option<String>,
    /// True only when this slice's own PR was merged, not when a sibling merge cascaded over it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub completion_recorded: bool,
    /// `https://github.com/<owner>/<repo>`; links need it.
    pub repo_url: Option<String>,
    pub stray_verdicts: Vec<StrayVerdict>,
    /// #477: the issue's title and summary (from `task.claimed`) and the PR's (from `pr_opened`).
    pub title: Option<String>,
    pub summary: Option<String>,
    pub pr_title: Option<String>,
    pub pr_summary: Option<String>,
    /// #467: the design critic's newest recorded round.
    pub critic: Option<CriticRound>,
    /// Every head a `pr_opened` named, in order.
    pub recorded_heads: Vec<String>,
    /// #514: the issue whose work turned this task up.
    pub parent: Option<u64>,
    /// #514: the BLOCK rounds of the review loop, oldest first.
    pub rounds: Vec<ReviewRound>,
    pub clock: StepClock,
    pub last_sequence: u64,
    /// #729: sequence of this slice's original claim, used to reject releases of another claim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_sequence: Option<u64>,
    /// The lane that ended the claim: the lane itself, or `graphhelm` (#1193) when the Stop
    /// reconciler released it as lapsed. Absent, never `null`, while the claim is live (#1211).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub released_by: Option<String>,
    /// The slice's lane was retired while the slice was open: `released_by` is the retiring
    /// owner, and the work is free for another lane. Omitted while false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub orphaned: bool,
    /// The lane the owner reassigned this released slice to; omitted otherwise. The new lane's
    /// claim is its own record, so until then this is the only place the hand-over shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reassigned_to: Option<String>,
    /// #1193: the Runtime's time of this slice's original claim, and that claim's lease in
    /// seconds; the overdue state is computed where the Runtime's clock is, never here. Not in
    /// the Studio's type: omitted when absent so the reply adds nothing the fold never writes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claimed_at: Option<PersistedTimestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_seconds: Option<u64>,
    /// #1797: the paths of the newest `task.planned` of this slice that named any (its card's
    /// scope); a later plan without `paths` keeps them. The input of the file-collision read
    /// model. Omitted while empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    /// #2940: the newest `task.journey_qa` per flow, ordered by flow id. Omitted while empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub journey_qa: Vec<JourneyQa>,
}

impl TaskState {
    /// #2892: the one definition of an open slice: its work is still owed by its lane. A slice
    /// stops being open when its PR merged (`step`), when its claim was released (`released_by`),
    /// or when its lane was retired under it (`orphaned`, which the fold sets together with
    /// `released_by`). `step` alone only names the lit step, so a reader asks this instead of
    /// re-deriving it from the three fields.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.step != TaskStep::Merged && self.released_by.is_none() && !self.orphaned
    }
}

/// #562: a design critic round whose task nobody has claimed: no issue, PR or branch.
#[must_use]
pub fn is_unclaimed_critic(task: &TaskState) -> bool {
    task.critic.is_some() && task.issue.is_none() && task.pr.is_none() && task.branch.is_none()
}

/// #2384: the reviewer an open slice already has on this PR head, when it is not `reviewer`.
/// A second `task.review_assigned` on the same head is still admitted (a handover stays possible);
/// the Runtime only warns, naming the first. A new head or the same reviewer returns `None`.
/// With several open slices on that head, the newest one naming another reviewer answers, so the
/// result does not depend on the fold's slice order.
#[must_use]
pub fn other_reviewer_on_head<'a>(
    tasks: &'a [TaskState],
    pr: u64,
    head_sha: &str,
    reviewer: &str,
) -> Option<&'a str> {
    tasks
        .iter()
        .filter(|task| task.pr == Some(pr) && task.step != TaskStep::Merged)
        .filter(|task| {
            task.head_sha
                .as_deref()
                .is_some_and(|head| same_head(head, head_sha))
        })
        .filter_map(|task| {
            task.current_reviewer
                .as_deref()
                .filter(|current| *current != reviewer)
                .map(|current| (task.last_sequence, current))
        })
        .max_by_key(|(sequence, _)| *sequence)
        .map(|(_, current)| current)
}

#[derive(Clone, Debug)]
struct BlockerAt {
    reviewer: String,
    head_sha: String,
    comment_url: String,
    sequence: u64,
}

struct Slice {
    /// Stable across removals: the key `routes` and `slices` share (#1192).
    id: usize,
    state: TaskState,
    ended: bool,
    first_pr_opening: Option<u64>,
    blockers: Option<BTreeMap<String, BlockerAt>>,
}

/// #1192: where one record landed. `slice` is the id of a [`FoldSlice`], including slices that
/// were later closed or absorbed, so a timeline can draw every record where the fold put it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Route {
    pub sequence: u64,
    pub slice: usize,
}

/// #1192: one slice the fold created, live or not. `ended` is a `task.closed`; `absorbed` is a
/// PR-less claim a later `pr_opened` of the same lane folded into its PR's slice (it is not in
/// `tasks`). Live slices are the ones `tasks` returns, in `tasks`' order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FoldSlice {
    pub id: usize,
    pub ended: bool,
    pub absorbed: bool,
    pub state: TaskState,
}

/// The whole fold (#1192): the live slices the views list, every slice with its id, and the
/// record-to-slice routes a lane timeline needs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskFold {
    pub tasks: Vec<TaskState>,
    pub slices: Vec<FoldSlice>,
    pub routes: Vec<Route>,
    /// The lanes retired at the end of the log; their records after retirement are not folded.
    #[serde(default)]
    pub retired_lanes: Vec<String>,
}

fn new_state(event: &TaskEventRecord) -> TaskState {
    TaskState {
        key: String::new(),
        task_id: event.task_id.clone(),
        branch: None,
        issue: None,
        pr: if event.kind == TaskEventKind::Claimed {
            None
        } else {
            event.pr
        },
        lane: None,
        assigned_by: None,
        assigned_reviewers: Vec::new(),
        current_reviewer: None,
        review_context_sequence: None,
        review_activity_revision: None,
        review_activity: None,
        pending_reviewer: None,
        head_sha: None,
        journeys: Vec::new(),
        plan: None,
        step: if matches!(event.kind, TaskEventKind::Claimed | TaskEventKind::Planned) {
            TaskStep::Plan
        } else {
            TaskStep::Implement
        },
        blocked_by: None,
        approved_with_risk: None,
        approved_by: None,
        blocked_sequence: None,
        author_last_sequence: None,
        last_heartbeat_at: None,
        reviewers: Vec::new(),
        merge_sha: None,
        completion_recorded: false,
        repo_url: None,
        stray_verdicts: Vec::new(),
        title: None,
        summary: None,
        pr_title: None,
        pr_summary: None,
        critic: None,
        recorded_heads: Vec::new(),
        parent: None,
        rounds: Vec::new(),
        clock: StepClock::default(),
        last_sequence: 0,
        claim_sequence: None,
        released_by: None,
        orphaned: false,
        reassigned_to: None,
        claimed_at: None,
        lease_seconds: None,
        paths: Vec::new(),
        journey_qa: Vec::new(),
    }
}

fn reset_review_context(state: &mut TaskState, sequence: u64) {
    state.review_context_sequence = Some(sequence);
    state.review_activity_revision = Some(0);
    state.review_activity = None;
}

fn push_unique(list: &mut Vec<String>, value: &str) {
    if !list.iter().any(|known| known == value) {
        list.push(value.to_owned());
    }
}

/// `https://github.com/<owner>/<repo>` read off a verdict's comment URL, when it has that shape.
fn repo_url_of(comment_url: &str) -> Option<String> {
    let rest = comment_url.strip_prefix("https://github.com/")?;
    let mut parts = rest.splitn(3, '/');
    let owner = parts.next()?;
    let repo = parts.next()?;
    parts.next()?; // the pattern needs a `/` after the repository
    let segment_ok = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    };
    (segment_ok(owner) && segment_ok(repo)).then(|| format!("https://github.com/{owner}/{repo}"))
}

fn apply_verdict(
    state: &mut TaskState,
    event: &TaskEventRecord,
    blockers: &mut BTreeMap<String, BlockerAt>,
) {
    if let Some(reviewer) = &event.reviewer {
        push_unique(&mut state.reviewers, reviewer);
    }
    // Old logs carry no `repo`: a verdict's comment URL still names the repository.
    if state.repo_url.is_none() {
        state.repo_url = event.comment_url.as_deref().and_then(repo_url_of);
    }
    let reviewer = event.reviewer.clone().unwrap_or_default();
    let head_sha = event.head_sha.clone().unwrap_or_default();
    let comment_url = event.comment_url.clone().unwrap_or_default();
    if event.verdict == Some(Verdict::Block) {
        blockers.insert(
            reviewer.clone(),
            BlockerAt {
                reviewer: reviewer.clone(),
                head_sha: head_sha.clone(),
                comment_url: comment_url.clone(),
                sequence: event.sequence,
            },
        );
        // A second BLOCK on the same unanswered head (another reviewer) is the same round.
        let same_round = state.rounds.last().is_some_and(|last| {
            last.fix_head.is_none()
                && event
                    .head_sha
                    .as_deref()
                    .is_some_and(|head| same_head(&last.head_sha, head))
        });
        if !same_round {
            state.rounds.push(ReviewRound {
                reviewer,
                head_sha,
                comment_url,
                fix_head: None,
                blocked_at: event.occurred_at.clone(),
                fixed_at: None,
            });
        }
    } else {
        if event.verdict == Some(Verdict::ApproveWithRisk) {
            state.approved_with_risk = Some(RiskApproval {
                reviewer: reviewer.clone(),
                comment_url,
            });
        }
        if let Some(reviewer) = &event.reviewer {
            blockers.remove(reviewer);
        }
    }
    let oldest = blockers.values().min_by_key(|blocker| blocker.sequence);
    state.blocked_by = oldest.map(|blocker| Blocker {
        reviewer: blocker.reviewer.clone(),
        head_sha: blocker.head_sha.clone(),
        comment_url: blocker.comment_url.clone(),
    });
    state.blocked_sequence = oldest.map(|blocker| blocker.sequence);
    state.approved_by = if state.blocked_by.is_none() && event.verdict != Some(Verdict::Block) {
        event.reviewer.clone()
    } else {
        None
    };
    state.step = if state.blocked_by.is_none() {
        TaskStep::Merge
    } else {
        TaskStep::Review
    };
}

/// #460: the slice of its task a record belongs to (the index into `slices`). An issue can be
/// worked in several PRs; a claim on a branch no slice holds opens a slice, which that lane's next
/// `pr_opened` joins; every later record names its PR and lands in that PR's slice, so a merge
/// ends only its own.
fn slice_for(slices: &mut Vec<Slice>, next_id: &mut usize, event: &TaskEventRecord) -> usize {
    // Merge records may use `pr-N` as their task id even when the author claimed `issue-N`.
    // The PR identifies the existing slice across those task ids.
    let by_pr = event.pr.and_then(|pr| {
        let with_head = event.head_sha.is_some()
            && matches!(
                event.kind,
                TaskEventKind::ReviewVerdict | TaskEventKind::ReviewAssigned
            );
        if with_head {
            slices
                .iter()
                .position(|s| {
                    s.state.pr == Some(pr)
                        && same_opt_head(s.state.head_sha.as_ref(), event.head_sha.as_ref())
                })
                .or_else(|| slices.iter().position(|s| s.state.pr == Some(pr)))
        } else {
            slices.iter().position(|s| s.state.pr == Some(pr))
        }
    });
    // A lane may claim work for a PR another slice already holds. Its pr_opened belongs to
    // that lane's new claim; the PR's eventual merge/close then ends both claims together.
    if let Some(index) = by_pr {
        if event.kind != TaskEventKind::PrOpened {
            return index;
        }
        let held = &slices[index].state;
        if held.lane == event.lane && held.task_id == event.task_id {
            return index;
        }
    }
    let group: Vec<usize> = slices
        .iter()
        .enumerate()
        .filter(|(_, s)| s.state.task_id == event.task_id)
        .map(|(i, _)| i)
        .collect();
    let open = |s: &TaskState| {
        s.pr.is_none()
            && s.is_open()
            && (s.lane.is_none() || event.lane.is_none() || s.lane == event.lane)
    };
    let mut add = |slices: &mut Vec<Slice>| {
        let id = *next_id;
        *next_id += 1;
        slices.push(Slice {
            id,
            state: new_state(event),
            ended: false,
            first_pr_opening: None,
            blockers: None,
        });
        slices.len() - 1
    };
    // Each claim has its own sequence, even when a lane reuses a branch.
    if event.kind == TaskEventKind::Claimed {
        // A critic round recorded before the claim belongs to this task: the claim adopts it (#562).
        // A plan recorded before its claim belongs to that same lane's claim (#880).
        let adopted = group
            .iter()
            .copied()
            .find(|&i| {
                let s = &slices[i].state;
                s.lane == event.lane
                    && s.plan.is_some()
                    && s.claim_sequence.is_none()
                    && s.pr.is_none()
                    && s.last_sequence + 1 == event.sequence
            })
            .or_else(|| {
                group
                    .iter()
                    .copied()
                    .find(|&i| is_unclaimed_critic(&slices[i].state))
            });
        if let Some(index) = adopted {
            return index;
        }
        return add(slices);
    }
    // A PR no slice holds yet joins the latest open claim of its task (for pr_opened, the same
    // lane's). A merge recorded with no pr_opened still lands on the issue's claim instead of
    // opening a second graph.
    // #480: a plan or a critic round is the recording lane's own record and names no PR, so it
    // belongs to that lane's newest open claim, never to another lane's claim of the same issue.
    if matches!(
        event.kind,
        TaskEventKind::Planned | TaskEventKind::CriticVerdict
    ) && event.lane.is_some()
    {
        let own: Vec<usize> = group
            .iter()
            .copied()
            .filter(|&i| slices[i].state.lane == event.lane)
            .collect();
        let mine = own
            .iter()
            .copied()
            .rev()
            .find(|&i| slices[i].state.pr.is_none() && slices[i].state.step != TaskStep::Merged)
            .or_else(|| {
                own.iter()
                    .copied()
                    .rev()
                    .find(|&i| slices[i].state.step != TaskStep::Merged)
            });
        if let Some(index) = mine {
            return index;
        }
        // A plan after merge starts a fresh slice for the lane, as a claim would. Critic rounds
        // with no live claim keep #562's unclaimed route.
        if event.kind == TaskEventKind::Planned
            && (own.is_empty()
                || own
                    .last()
                    .is_some_and(|&i| slices[i].state.step == TaskStep::Merged))
        {
            return add(slices);
        }
    }
    let claimed = if event.kind == TaskEventKind::PrOpened {
        group
            .iter()
            .copied()
            .rev()
            .find(|&i| open(&slices[i].state))
    } else {
        group.iter().copied().find(|&i| {
            let s = &slices[i].state;
            s.pr.is_none() && s.is_open()
        })
    };
    if let Some(index) = claimed {
        if event.pr.is_some() {
            slices[index].state.pr = event.pr;
        }
        return index;
    }
    if let Some(index) = by_pr {
        return index;
    }
    // A record without a PR (none is admitted today) stays with the newest slice of its task.
    if event.pr.is_none()
        && let Some(&last) = group.last()
    {
        return last;
    }
    add(slices)
}

fn issue_from_task_id(task_id: &str) -> Option<u64> {
    let digits = task_id.strip_prefix("issue-")?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits
        .parse::<u64>()
        .ok()
        .filter(|n| *n > 0 && *n <= graphhelm_protocols::MAX_SAFE_INTEGER)
}

/// Rebuilt only after ordinary lifecycle writes, whose existing slice routing already scans the
/// slices. Consecutive activity records use an indexed binding, not a new per-record slice scan.
#[derive(Clone, PartialEq, Eq, Hash)]
struct ReviewBinding {
    task_id: String,
    pr: u64,
    repo_url: String,
    head: String,
    reviewer: String,
    context: u64,
}

fn review_binding(state: &TaskState) -> Option<ReviewBinding> {
    Some(ReviewBinding {
        task_id: state.task_id.clone(),
        pr: state.pr?,
        repo_url: state.repo_url.clone()?,
        head: state.head_sha.clone()?,
        reviewer: state.current_reviewer.clone()?,
        context: state.review_context_sequence?,
    })
}

/// Folds records in sequence order into one state per task slice (spec §7): a new head re-arms
/// review but keeps the red edge until a verdict lands on a newer head than the BLOCK's. Ended
/// (closed) slices are dropped; the rest come back ordered by their last record.
#[must_use]
pub fn fold_task_events(records: &[TaskEventRecord]) -> Vec<TaskState> {
    fold_task_events_with_routes(records).tasks
}

/// [`fold_task_events`] plus every slice and the route of every record (#1192).
#[must_use]
pub fn fold_task_events_with_routes(records: &[TaskEventRecord]) -> TaskFold {
    let mut ordered: Vec<&TaskEventRecord> = records.iter().collect();
    ordered.sort_by_key(|record| record.sequence);
    let mut slices: Vec<Slice> = Vec::new();
    let mut absorbed: Vec<Slice> = Vec::new();
    let mut routes: Vec<Route> = Vec::new();
    let mut next_id = 0_usize;
    let mut retired: BTreeSet<String> = BTreeSet::new();
    let mut review_index: HashMap<ReviewBinding, Option<usize>> = HashMap::new();
    let mut review_index_dirty = true;
    for event in ordered {
        if event.kind != TaskEventKind::ReviewActivity {
            review_index_dirty = true;
        }
        // #1469: the issue list belongs to no slice; `backlog` reads it. #1792: nor do requests.
        if matches!(
            event.kind,
            TaskEventKind::Queued
                | TaskEventKind::RequestRecorded
                | TaskEventKind::RequestLinked
                | TaskEventKind::JourneyFrames
        ) {
            continue;
        }
        if event.kind == TaskEventKind::LaneRetired {
            let lanes = event.lanes.as_deref().unwrap_or_default();
            if event.retired == Some(true) {
                for slice in slices.iter_mut().filter(|s| {
                    !s.ended
                        && s.state.is_open()
                        && s.state
                            .lane
                            .as_ref()
                            .is_some_and(|lane| lanes.contains(lane))
                }) {
                    slice.state.released_by = Some(event.actor_id.clone());
                    slice.state.orphaned = true;
                    reset_review_context(&mut slice.state, event.sequence);
                }
                for slice in &mut slices {
                    if slice
                        .state
                        .current_reviewer
                        .as_ref()
                        .is_some_and(|reviewer| lanes.contains(reviewer))
                    {
                        reset_review_context(&mut slice.state, event.sequence);
                    }
                }
                retired.extend(lanes.iter().cloned());
            } else {
                for lane in lanes {
                    retired.remove(lane);
                }
            }
            continue;
        }
        // Admission refuses a retired lane's records; one in an older log is not folded either.
        if retired.contains(&event.actor_id) {
            continue;
        }
        if event.kind == TaskEventKind::Released
            && let Some(key) = &event.slice_key
        {
            let found = slices.iter().enumerate().position(|(index, s)| {
                !s.ended
                    && s.state.is_open()
                    && s.state.lane == event.lane
                    && slice_key(&s.state, index) == *key
            });
            if let Some(index) = found {
                let slice = &mut slices[index];
                slice.state.released_by = event.released_by.clone();
                slice.state.reassigned_to = event.reassigned_to.clone();
                reset_review_context(&mut slice.state, event.sequence);
                routes.push(Route {
                    sequence: event.sequence,
                    slice: slice.id,
                });
            }
            continue;
        }
        if event.kind == TaskEventKind::ReviewActivity {
            if review_index_dirty {
                review_index.clear();
                for (index, slice) in slices.iter().enumerate() {
                    let state = &slice.state;
                    if !slice.ended
                        && state.released_by.is_none()
                        && !state.orphaned
                        && matches!(state.step, TaskStep::Review | TaskStep::Merge)
                        && state.blocked_by.is_none()
                        && let Some(binding) = review_binding(state)
                    {
                        review_index
                            .entry(binding)
                            .and_modify(|found| *found = None)
                            .or_insert(Some(index));
                    }
                }
                review_index_dirty = false;
            }
            let binding = event
                .pr
                .zip(event.repo.as_ref())
                .zip(event.head_sha.as_ref())
                .zip(event.reviewer.as_ref())
                .zip(event.review_context_sequence)
                .map(|((((pr, repo), head), reviewer), context)| ReviewBinding {
                    task_id: event.task_id.clone(),
                    pr,
                    repo_url: format!("https://github.com/{repo}"),
                    head: head.clone(),
                    reviewer: reviewer.clone(),
                    context,
                });
            let matching = binding
                .as_ref()
                .and_then(|binding| review_index.get(binding))
                .copied()
                .flatten();
            if let Some(index) = matching
                && event.reviewer.as_deref() == Some(event.actor_id.as_str())
                && event.revision.is_some_and(|revision| {
                    revision > slices[index].state.review_activity_revision.unwrap_or(0)
                })
                && let (Some(at), Some(context), Some(revision), Some(activity), Some(head)) = (
                    &event.occurred_at,
                    event.review_context_sequence,
                    event.revision,
                    &event.activity,
                    &event.head_sha,
                )
            {
                let slice = &mut slices[index];
                slice.state.review_activity_revision = Some(revision);
                slice.state.last_sequence = event.sequence;
                slice.state.review_activity = Some(ReviewActivity {
                    activity: activity.clone(),
                    reviewer: event.actor_id.clone(),
                    head_sha: head.clone(),
                    review_context_sequence: context,
                    revision,
                    sequence: event.sequence,
                    occurred_at: at.clone(),
                    reason: event.reason.clone(),
                });
                routes.push(Route {
                    sequence: event.sequence,
                    slice: slice.id,
                });
            }
            continue;
        }
        if event.kind == TaskEventKind::JourneyQa {
            // #2940: it moves no step and touches no clock; it lands on the task's newest open
            // slice, the one admission judged it against.
            let target = journey_qa_slice(
                slices
                    .iter()
                    .enumerate()
                    .filter(|(_, slice)| !slice.ended)
                    .map(|(index, slice)| (index, &slice.state)),
                &event.task_id,
            );
            if let (Some(index), Some(qa)) = (target, &event.journey_qa) {
                let slice = &mut slices[index];
                let entry = JourneyQa {
                    flow: qa.flow.clone(),
                    verdict: qa.verdict,
                    by: event.actor_id.clone(),
                    digest: qa.digest.clone(),
                };
                match slice
                    .state
                    .journey_qa
                    .binary_search_by(|known| known.flow.as_str().cmp(&entry.flow))
                {
                    Ok(at) => slice.state.journey_qa[at] = entry,
                    Err(at) => slice.state.journey_qa.insert(at, entry),
                }
                routes.push(Route {
                    sequence: event.sequence,
                    slice: slice.id,
                });
            }
            continue;
        }
        if event.kind == TaskEventKind::Heartbeat {
            let claim = slices.iter_mut().rev().find(|s| {
                s.state.task_id == event.task_id
                    && s.state.lane == event.lane
                    && s.state.released_by.is_none()
                    && s.state.claim_sequence.is_some_and(|c| c < event.sequence)
                    && !s.ended
            });
            if let Some(claim) = claim
                && claim.state.lane.as_deref() == Some(event.actor_id.as_str())
            {
                claim.state.last_heartbeat_at = event.occurred_at.clone();
                routes.push(Route {
                    sequence: event.sequence,
                    slice: claim.id,
                });
            }
            continue;
        }
        if event.kind == TaskEventKind::Released {
            let open = |s: &&mut Slice| {
                s.state.task_id == event.task_id
                    && s.state.lane == event.lane
                    && s.state.pr.is_none()
                    && s.state.released_by.is_none()
                    && s.state.claim_sequence.is_some_and(|c| c < event.sequence)
            };
            // #1556: `graphhelm` ends exactly the open claim it names; a lane, only its latest.
            let latest = if event.released_by.as_deref() == Some("graphhelm") {
                slices
                    .iter_mut()
                    .filter(open)
                    .find(|s| s.state.claim_sequence == event.claim_sequence)
            } else {
                slices.iter_mut().rev().find(open)
            };
            if let Some(latest) = latest
                && latest.state.claim_sequence == event.claim_sequence
            {
                reset_review_context(&mut latest.state, event.sequence);
                latest.state.released_by = event.released_by.clone().or_else(|| event.lane.clone());
                routes.push(Route {
                    sequence: event.sequence,
                    slice: latest.id,
                });
            }
            continue;
        }
        if event.kind == TaskEventKind::PrOpened {
            let existing = slices.iter().position(|s| {
                s.state.pr == event.pr
                    && s.state.task_id == event.task_id
                    && s.state.lane == event.lane
            });
            if let Some(existing) = existing
                && let Some(opened_at) = slices[existing].first_pr_opening
            {
                let mut index = slices.len();
                while index > 0 {
                    index -= 1;
                    if index == existing {
                        continue;
                    }
                    let claim = &slices[index].state;
                    if claim.task_id == event.task_id
                        && claim.lane == event.lane
                        && claim.pr.is_none()
                        && claim.is_open()
                        && claim
                            .claim_sequence
                            .is_some_and(|c| c > opened_at && c < event.sequence)
                    {
                        absorbed.push(slices.remove(index));
                    }
                }
            }
        }
        let mut index = slice_for(&mut slices, &mut next_id, event);
        if slices[index].blockers.is_none() {
            let mut blockers = BTreeMap::new();
            if let Some(blocked) = &slices[index].state.blocked_by {
                blockers.insert(
                    blocked.reviewer.clone(),
                    BlockerAt {
                        reviewer: blocked.reviewer.clone(),
                        head_sha: blocked.head_sha.clone(),
                        comment_url: blocked.comment_url.clone(),
                        sequence: slices[index].state.blocked_sequence.unwrap_or(0),
                    },
                );
            }
            slices[index].blockers = Some(blockers);
        }
        if event.kind == TaskEventKind::PrOpened
            && slices[index].first_pr_opening.is_none()
            && let Some(claim_sequence) = slices[index].state.claim_sequence
        {
            let mut at = slices.len();
            while at > 0 {
                at -= 1;
                if at == index {
                    continue;
                }
                let claim = &slices[at].state;
                if claim.task_id == event.task_id
                    && claim.lane == event.lane
                    && claim.pr.is_none()
                    && claim.is_open()
                    && claim.claim_sequence.is_some_and(|c| c < claim_sequence)
                {
                    absorbed.push(slices.remove(at));
                    if at < index {
                        index -= 1;
                    }
                }
            }
        }
        // A takeover: another lane opens a head on a PR of the same task. The PR has one owner,
        // so the superseded lane's slice of it is retired and the task shows one card.
        if event.kind == TaskEventKind::PrOpened && event.pr.is_some() {
            let mut at = slices.len();
            while at > 0 {
                at -= 1;
                let held = &slices[at];
                if at != index
                    && !held.ended
                    && held.state.step != TaskStep::Merged
                    && held.state.pr == event.pr
                    && held.state.task_id == event.task_id
                    && held.state.lane != event.lane
                {
                    absorbed.push(slices.remove(at));
                    if at < index {
                        index -= 1;
                    }
                }
            }
        }
        if event.kind == TaskEventKind::PrOpened && slices[index].first_pr_opening.is_none() {
            slices[index].first_pr_opening = Some(event.sequence);
        }
        routes.push(Route {
            sequence: event.sequence,
            slice: slices[index].id,
        });
        // A later opening by the same author revives this PR's closed slice. A merge remains
        // terminal.
        {
            let slice = &mut slices[index];
            if event.kind == TaskEventKind::PrOpened
                && slice.ended
                && slice.state.step != TaskStep::Merged
                && slice.state.pr == event.pr
                && slice.state.task_id == event.task_id
                && slice.state.lane == event.lane
                && event.lane.as_deref() == Some(event.actor_id.as_str())
            {
                slice.ended = false;
            }
            if slice.ended || slice.state.step == TaskStep::Merged {
                continue;
            }
        }
        let (state, blockers) = {
            let slice = &mut slices[index];
            (
                &mut slice.state,
                slice
                    .blockers
                    .as_mut()
                    .expect("blockers are created before the record is applied"),
            )
        };
        state.last_sequence = event.sequence;
        if state.lane.as_deref() == Some(event.actor_id.as_str()) {
            state.author_last_sequence = Some(event.sequence);
        }
        let before = state.step;
        let same_head_repeat = event.kind == TaskEventKind::PrOpened
            && same_opt_head(event.head_sha.as_ref(), state.head_sha.as_ref());
        match event.kind {
            TaskEventKind::Claimed => {
                state.assigned_by = event.assigned_by.clone();
                if event.branch.is_some() {
                    state.branch = event.branch.clone();
                }
                if event.parent.is_some() {
                    state.parent = event.parent;
                }
                if event.title.is_some() {
                    state.title = event.title.clone();
                }
                if event.summary.is_some() {
                    state.summary = event.summary.clone();
                }
                if let Some(repo) = &event.repo {
                    state.repo_url = Some(format!("https://github.com/{repo}"));
                }
                if event.issue.is_some() {
                    state.issue = event.issue;
                }
                if event.lane.is_some() {
                    state.lane = event.lane.clone();
                }
                if let Some(journeys) = &event.journeys
                    && !journeys.is_empty()
                {
                    state.journeys = journeys.clone();
                }
                if state.claim_sequence.is_none() {
                    state.claim_sequence = Some(event.sequence);
                    state.claimed_at = event.occurred_at.clone();
                    state.lease_seconds = event.lease_seconds;
                }
            }
            TaskEventKind::Planned => {
                if event.lane.is_some() {
                    state.lane = event.lane.clone();
                }
                if event.plan.is_some() {
                    state.plan = event.plan.clone();
                }
                if let Some(paths) = &event.paths {
                    state.paths.clone_from(paths);
                }
                // A plan recorded late (after the PR) informs the graph without moving it back.
                if matches!(state.step, TaskStep::Plan | TaskStep::Critic) {
                    state.step = if state
                        .plan
                        .as_ref()
                        .is_some_and(|plan| plan.critic.mode == "design")
                    {
                        TaskStep::Critic
                    } else {
                        TaskStep::Implement
                    };
                }
            }
            TaskEventKind::PrOpened => {
                if !same_head_repeat
                    || state.pending_reviewer.as_ref().is_some_and(|pending| {
                        event
                            .head_sha
                            .as_deref()
                            .is_some_and(|head| same_head(&pending.head_sha, head))
                    })
                {
                    reset_review_context(state, event.sequence);
                }
                if let Some(repo) = &event.repo {
                    state.repo_url = Some(format!("https://github.com/{repo}"));
                }
                if event.pr.is_some() {
                    state.pr = event.pr;
                }
                if event.lane.is_some() {
                    state.lane = event.lane.clone();
                }
                if event.title.is_some() {
                    state.pr_title = event.title.clone();
                }
                if event.summary.is_some() {
                    state.pr_summary = event.summary.clone();
                }
                if !same_opt_head(event.head_sha.as_ref(), state.head_sha.as_ref()) {
                    state.current_reviewer = None;
                    state.approved_with_risk = None;
                    state.approved_by = None;
                    blockers.clear();
                    state.blocked_by = None;
                    state.blocked_sequence = None;
                }
                if event.head_sha.is_some() {
                    state.head_sha = event.head_sha.clone();
                }
                if let Some(pending) = &state.pending_reviewer
                    && event
                        .head_sha
                        .as_deref()
                        .is_some_and(|head| same_head(&pending.head_sha, head))
                {
                    state.current_reviewer = Some(pending.reviewer.clone());
                    state.pending_reviewer = None;
                }
                // #577: an empty list on pr_opened does not erase the journeys named at claim.
                if let Some(journeys) = &event.journeys
                    && !journeys.is_empty()
                {
                    state.journeys = journeys.clone();
                }
                if !same_head_repeat {
                    state.step = TaskStep::Review;
                }
                // #514: a newer head after a BLOCK is the author's fix; its review is the re-review.
                if let Some(round) = state.rounds.last_mut()
                    && let Some(head) = &event.head_sha
                    && !same_head(head, &round.head_sha)
                {
                    round.fix_head = Some(head.clone());
                    round.fixed_at = event.occurred_at.clone();
                }
                // #608: the author answered the BLOCK with a newer head, so nothing is blocked now.
                if let Some(blocked) = &state.blocked_by
                    && let Some(head) = &event.head_sha
                    && !same_head(head, &blocked.head_sha)
                {
                    state.blocked_by = None;
                    state.blocked_sequence = None;
                }
                if let Some(head) = &event.head_sha {
                    push_unique(&mut state.recorded_heads, head);
                }
                // A verdict that arrived before this head's pr_opened (a back-fill) now speaks for
                // it.
                let mut kept = Vec::with_capacity(state.stray_verdicts.len());
                let mut apply = Vec::new();
                for stray in std::mem::take(&mut state.stray_verdicts) {
                    match stray {
                        StrayVerdict::Unrecorded {
                            ref head_sha,
                            ref record,
                            ..
                        } if state
                            .head_sha
                            .as_deref()
                            .is_some_and(|head| same_head(head_sha, head)) =>
                        {
                            apply.push(record.clone());
                        }
                        other => kept.push(other),
                    }
                }
                state.stray_verdicts = kept;
                for record in apply {
                    apply_verdict(state, &record, blockers);
                }
            }
            TaskEventKind::ReviewAssigned => {
                if let Some(reviewer) = &event.reviewer {
                    push_unique(&mut state.assigned_reviewers, reviewer);
                    push_unique(&mut state.reviewers, reviewer);
                }
                if state.head_sha.is_none() {
                    state.head_sha = event.head_sha.clone();
                }
                if same_opt_head(event.head_sha.as_ref(), state.head_sha.as_ref()) {
                    reset_review_context(state, event.sequence);
                    state.current_reviewer = event.reviewer.clone();
                } else if let (Some(head), Some(reviewer)) = (&event.head_sha, &event.reviewer)
                    && !state
                        .recorded_heads
                        .iter()
                        .any(|recorded| same_head(recorded, head))
                {
                    state.pending_reviewer = Some(PendingReviewer {
                        head_sha: head.clone(),
                        reviewer: reviewer.clone(),
                    });
                }
                if matches!(state.step, TaskStep::Implement | TaskStep::Plan) {
                    state.step = TaskStep::Review;
                }
            }
            TaskEventKind::ReviewVerdict => {
                // A verdict on a head other than the current one says nothing about the current
                // one.
                if same_opt_head(event.head_sha.as_ref(), state.head_sha.as_ref()) {
                    reset_review_context(state, event.sequence);
                    apply_verdict(state, event, blockers);
                } else {
                    let reviewer = event.reviewer.clone().unwrap_or_default();
                    let verdict = event
                        .verdict
                        .map(Verdict::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    let head_sha = event.head_sha.clone().unwrap_or_default();
                    let superseded = event.head_sha.as_ref().is_some_and(|head| {
                        state
                            .recorded_heads
                            .iter()
                            .any(|recorded| same_head(recorded, head))
                    });
                    state.stray_verdicts.push(if superseded {
                        StrayVerdict::Superseded {
                            reviewer,
                            verdict,
                            head_sha,
                            superseded_by: state.head_sha.clone().unwrap_or_default(),
                        }
                    } else {
                        StrayVerdict::Unrecorded {
                            reviewer,
                            verdict,
                            head_sha,
                            record: Box::new(event.clone()),
                        }
                    });
                }
            }
            TaskEventKind::CriticVerdict => {
                if event.critic.is_some() {
                    state.critic = event.critic.clone();
                }
                // The round names who recorded it; an unclaimed task has no other source for it.
                if state.lane.is_none() {
                    state.lane = event.lane.clone();
                }
                // #480: a passing round ends the Critic step; revise or exhausted keeps it lit.
                if state.step == TaskStep::Critic
                    && state
                        .critic
                        .as_ref()
                        .is_some_and(|round| round.verdict == CriticOutcome::Pass)
                {
                    state.step = TaskStep::Implement;
                }
            }
            TaskEventKind::Merged => {
                reset_review_context(state, event.sequence);
                if event.pr.is_some() {
                    state.pr = event.pr;
                }
                state.merge_sha = event.merge_sha.clone();
                state.completion_recorded = true;
                state.blocked_by = None;
                state.blocked_sequence = None;
                state.step = TaskStep::Merged;
            }
            TaskEventKind::Closed => reset_review_context(state, event.sequence),
            TaskEventKind::Heartbeat
            | TaskEventKind::Released
            | TaskEventKind::Queued
            | TaskEventKind::LaneRetired
            | TaskEventKind::RequestRecorded
            | TaskEventKind::RequestLinked
            | TaskEventKind::JourneyFrames
            | TaskEventKind::JourneyQa
            | TaskEventKind::ReviewActivity => {
                unreachable!("handled above")
            }
        }
        // #480: Plan and Critic hold time only once a plan is recorded. Before that, the claim's
        // time is Implement's. Judged after the record is applied, so the `task.planned` that ends
        // Plan books the claim's time as Plan's.
        let plan_missing = state.plan.is_none();
        let timed = |step: TaskStep| -> TaskStep {
            if matches!(step, TaskStep::Plan | TaskStep::Critic) && plan_missing {
                TaskStep::Implement
            } else {
                step
            }
        };
        let after = state.step;
        let resumes_after_gap =
            (matches!(event.kind, TaskEventKind::Claimed | TaskEventKind::Planned)
                || (event.kind == TaskEventKind::PrOpened && !same_head_repeat && before == after))
                && event.lane == state.lane;
        // #2703: a record for an older head that leaves the step as it was does not move the
        // clock, so it cannot restart the wait of the current head's reviewer.
        let at = clock_time(
            before == after,
            event.head_sha.as_ref(),
            state.head_sha.as_ref(),
            event.occurred_at.clone(),
        );
        clock_step(
            &mut state.clock,
            timed(before),
            timed(after),
            at,
            resumes_after_gap,
        );
        if event.kind == TaskEventKind::Closed {
            slices[index].ended = true;
        }
        if matches!(event.kind, TaskEventKind::Merged | TaskEventKind::Closed) {
            for (at, claim) in slices.iter_mut().enumerate() {
                if at == index
                    || claim.state.pr != event.pr
                    || claim.state.step == TaskStep::Merged
                    || claim.ended
                {
                    continue;
                }
                reset_review_context(&mut claim.state, event.sequence);
                let claim_before = claim.state.step;
                claim.state.last_sequence = event.sequence;
                if event.kind == TaskEventKind::Closed {
                    claim.ended = true;
                } else {
                    claim.state.step = TaskStep::Merged;
                    claim.state.merge_sha = event.merge_sha.clone();
                    claim.state.blocked_by = None;
                }
                let claim_after = claim.state.step;
                clock_step(
                    &mut claim.state.clock,
                    timed(claim_before),
                    timed(claim_after),
                    event.occurred_at.clone(),
                    false,
                );
            }
        }
        if event.kind == TaskEventKind::Merged
            && let Some(closes) = &event.closes
        {
            for (at, claim) in slices.iter_mut().enumerate() {
                let claim_issue = claim
                    .state
                    .issue
                    .or_else(|| issue_from_task_id(&claim.state.task_id));
                if at != index
                    && claim.state.step != TaskStep::Merged
                    && claim.state.pr != event.pr
                    && claim_issue.is_some_and(|issue| closes.contains(&issue))
                {
                    reset_review_context(&mut claim.state, event.sequence);
                    let claim_before = claim.state.step;
                    claim.state.step = TaskStep::Merged;
                    claim.state.merge_sha = event.merge_sha.clone();
                    claim.state.blocked_by = None;
                    claim.state.last_sequence = event.sequence;
                    clock_step(
                        &mut claim.state.clock,
                        timed(claim_before),
                        TaskStep::Merged,
                        event.occurred_at.clone(),
                        false,
                    );
                }
            }
        }
    }
    for index in 0..slices.len() {
        // A slice opened by a PR record (no claim seen) still belongs to its issue.
        if slices[index].state.issue.is_none() {
            let task_id = slices[index].state.task_id.clone();
            slices[index].state.issue = slices
                .iter()
                .find(|other| other.state.task_id == task_id && other.state.issue.is_some())
                .and_then(|other| other.state.issue);
        }
        let state = &mut slices[index].state;
        if state.issue.is_none() && !is_unclaimed_critic(state) {
            state.issue = issue_from_task_id(&state.task_id);
        }
        state.key = slice_key(state, index);
    }
    let mut tasks: Vec<TaskState> = slices
        .iter()
        .filter(|s| !s.ended)
        .map(|s| s.state.clone())
        .collect();
    tasks.sort_by_key(|state| state.last_sequence);
    let mut all: Vec<FoldSlice> = slices
        .into_iter()
        .map(|s| FoldSlice {
            id: s.id,
            ended: s.ended,
            absorbed: false,
            state: s.state,
        })
        .chain(absorbed.into_iter().map(|s| FoldSlice {
            id: s.id,
            ended: s.ended,
            absorbed: true,
            state: s.state,
        }))
        .collect();
    all.sort_by_key(|slice| slice.id);
    TaskFold {
        tasks,
        slices: all,
        routes,
        retired_lanes: retired.into_iter().collect(),
    }
}

/// The key the tasks route serves for the slice at `index` of the fold's slice list.
fn slice_key(state: &TaskState, index: usize) -> String {
    match state.pr {
        Some(pr) => format!("{}#pr-{pr}", state.task_id),
        None => format!("{}#claim-{index}", state.task_id),
    }
}

/// #1516: the steps of a delivery, named for what the slice waits on, in the order it meets them.
pub const DURATION_STEPS: [&str; 5] = ["implement", "review_wait", "fix", "merge_wait", "total"];

/// #1516: how long one PR slice spent in each step, in seconds. A step is present only when both
/// of its records exist, so an open slice shows the steps it has finished.
///
/// - `implement`: the lane's last claim before the PR, to the first `pr_opened`.
/// - `review_wait`: the first `pr_opened`, to the first verdict.
/// - `fix`: the first verdict, to the last `pr_opened` (a push); zero when nothing was pushed after.
/// - `merge_wait`: the last verdict, to the merge.
/// - `total`: the same claim, to the merge.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SliceDurations {
    pub key: String,
    pub pr: u64,
    pub merged: bool,
    /// When the slice merged, else `None`; the window `since` is judged against it.
    pub merged_at: Option<PersistedTimestamp>,
    pub steps: BTreeMap<String, i64>,
}

/// #1516: the median and the 90th percentile (nearest rank) of one step over the merged slices
/// in the window.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepSummary {
    pub count: usize,
    pub median_seconds: i64,
    pub p90_seconds: i64,
}

/// Counts merged slices in the window with and without a computed duration for each step.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DurationStepCoverage {
    pub eligible: usize,
    pub included: usize,
    pub missing: usize,
}

/// Structural slices that are outside the merged duration population.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DurationExclusions {
    pub before_window: usize,
    pub absorbed: usize,
    pub no_pr: usize,
    pub open: usize,
    pub closed: usize,
    pub duplicate: usize,
    pub merged_without_timestamp: usize,
    pub merged_without_matching_event: usize,
}

/// Population counts used to reconcile the duration projection without inferring provider cost.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DurationPopulation {
    pub scanned_raw_slices: usize,
    pub unique_pr_candidates: usize,
    pub merged: usize,
    pub open: usize,
    pub eligible_merged: usize,
}

const DURATION_TIME_SOURCE: &str = "runtime_event_append_time";

fn default_duration_time_source() -> String {
    DURATION_TIME_SOURCE.to_owned()
}

/// #1516: every step duration, derived from the `task.*` records already in the log.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskDurations {
    /// All duration timestamps come from the Runtime append time on `task.*` records.
    #[serde(default = "default_duration_time_source")]
    pub time_source: String,
    /// The window start the summary was judged against, when one was given.
    pub since: Option<PersistedTimestamp>,
    pub slices: Vec<SliceDurations>,
    /// Per step, over the slices that merged at or after `since`.
    pub summary: BTreeMap<String, StepSummary>,
    /// Per step, how many eligible merged slices supplied a duration. A missing step may lack
    /// an event or an event timestamp; this projection does not infer which was intended.
    #[serde(default)]
    pub coverage: BTreeMap<String, DurationStepCoverage>,
    /// Slices left out before a duration summary is formed.
    #[serde(default)]
    pub excluded: DurationExclusions,
    /// Counts over the folded slices used by this projection.
    #[serde(default)]
    pub population: DurationPopulation,
}

impl Default for TaskDurations {
    fn default() -> Self {
        Self {
            time_source: DURATION_TIME_SOURCE.to_owned(),
            since: None,
            slices: Vec::new(),
            summary: BTreeMap::new(),
            coverage: BTreeMap::new(),
            excluded: DurationExclusions::default(),
            population: DurationPopulation::default(),
        }
    }
}

fn seconds_between(from: &PersistedTimestamp, to: &PersistedTimestamp) -> i64 {
    (to.as_datetime().timestamp() - from.as_datetime().timestamp()).max(0)
}

/// Median (the mean of the two middle values when even) and nearest-rank p90 of `values`.
fn summarize(mut values: Vec<i64>) -> Option<StepSummary> {
    if values.is_empty() {
        return None;
    }
    values.sort_unstable();
    let n = values.len();
    let median = if n % 2 == 1 {
        values[n / 2]
    } else {
        (values[n / 2 - 1] + values[n / 2]) / 2
    };
    let rank = (n * 9).div_ceil(10);
    Some(StepSummary {
        count: n,
        median_seconds: median,
        p90_seconds: values[rank - 1],
    })
}

/// Derives [`TaskDurations`] from the verified records and the fold's slices. Records without the
/// Runtime's append time (`TaskEventRecord.occurred_at`) are skipped, so no step is ever invented.
/// The payload's lane-provided time is not used. `since` keeps merged slices that merged at or
/// after it (open slices are always listed); the summary counts merged slices only.
#[must_use]
pub fn task_durations(
    records: &[TaskEventRecord],
    slices: &[FoldSlice],
    since: Option<&PersistedTimestamp>,
) -> TaskDurations {
    let mut eligible_rows: Vec<(SliceDurations, bool)> = Vec::new();
    let mut excluded = DurationExclusions::default();
    let mut population = DurationPopulation {
        scanned_raw_slices: slices.len(),
        ..DurationPopulation::default()
    };
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for slice in slices {
        if slice.absorbed {
            excluded.absorbed += 1;
            continue;
        }
        let state = &slice.state;
        if !seen.insert(state.key.as_str()) {
            excluded.duplicate += 1;
            continue;
        }
        let Some(pr) = state.pr else {
            excluded.no_pr += 1;
            continue;
        };
        population.unique_pr_candidates += 1;
        let mine = |r: &&TaskEventRecord| r.task_id == state.task_id && r.pr == Some(pr);
        let timed = |kind: TaskEventKind| {
            records
                .iter()
                .filter(move |r| r.kind == kind)
                .filter_map(|r| r.occurred_at.as_ref().map(|at| (r, at)))
        };
        let opens: Vec<(u64, &PersistedTimestamp)> = timed(TaskEventKind::PrOpened)
            .filter(|(r, _)| mine(r))
            .map(|(r, at)| (r.sequence, at))
            .collect();
        let verdicts: Vec<&PersistedTimestamp> = timed(TaskEventKind::ReviewVerdict)
            .filter(|(r, _)| mine(r))
            .map(|(_, at)| at)
            .collect();
        let merge_events: Vec<&TaskEventRecord> = records
            .iter()
            .filter(|r| r.kind == TaskEventKind::Merged && mine(r))
            .collect();
        let merge_at = merge_events
            .iter()
            .filter_map(|r| r.occurred_at.as_ref())
            .next();
        let first_open = opens.iter().min_by_key(|(seq, _)| *seq);
        let claim_at = first_open.and_then(|(first_seq, _)| {
            timed(TaskEventKind::Claimed)
                .filter(|(r, _)| {
                    r.task_id == state.task_id && r.lane == state.lane && r.sequence < *first_seq
                })
                .max_by_key(|(r, _)| r.sequence)
                .map(|(_, at)| at)
        });
        let mut steps = BTreeMap::new();
        if let (Some(claim), Some((_, open))) = (claim_at, first_open) {
            steps.insert("implement".to_owned(), seconds_between(claim, open));
        }
        let first_verdict = verdicts.iter().min_by_key(|at| at.as_datetime());
        let last_verdict = verdicts.iter().max_by_key(|at| at.as_datetime());
        if let (Some((_, open)), Some(first)) = (first_open, first_verdict) {
            steps.insert("review_wait".to_owned(), seconds_between(open, first));
        }
        if let Some(first) = first_verdict {
            let last_push = opens
                .iter()
                .map(|(_, at)| *at)
                .max_by_key(|at| at.as_datetime());
            steps.insert(
                "fix".to_owned(),
                last_push.map_or(0, |push| seconds_between(first, push)),
            );
        }
        if let (Some(last), Some(merge)) = (last_verdict, merge_at) {
            steps.insert("merge_wait".to_owned(), seconds_between(last, merge));
        }
        if let (Some(claim), Some(merge)) = (claim_at, merge_at) {
            steps.insert("total".to_owned(), seconds_between(claim, merge));
        }
        let row = SliceDurations {
            key: state.key.clone(),
            pr,
            merged: merge_at.is_some(),
            merged_at: merge_at.cloned(),
            steps,
        };
        let fold_merged = state.step == TaskStep::Merged;
        let merged_population = fold_merged || !merge_events.is_empty();
        if merged_population {
            population.merged += 1;
        } else if slice.ended {
            excluded.closed += 1;
        } else {
            population.open += 1;
            excluded.open += 1;
        }
        let eligible = row.merged
            && since.is_none_or(|window| {
                row.merged_at
                    .as_ref()
                    .is_some_and(|at| at.as_datetime() >= window.as_datetime())
            });
        if row.merged {
            if !eligible {
                excluded.before_window += 1;
            }
        } else if merged_population {
            if merge_events.is_empty() {
                excluded.merged_without_matching_event += 1;
            } else {
                excluded.merged_without_timestamp += 1;
            }
        }
        eligible_rows.push((row, eligible));
    }
    let rows: Vec<SliceDurations> = eligible_rows
        .iter()
        .filter(|(row, eligible)| *eligible || !row.merged)
        .map(|(row, _)| row.clone())
        .collect();
    let mut summary = BTreeMap::new();
    for step in DURATION_STEPS {
        let values: Vec<i64> = rows
            .iter()
            .filter(|row| row.merged)
            .filter_map(|row| row.steps.get(step).copied())
            .collect();
        if let Some(stat) = summarize(values) {
            summary.insert(step.to_owned(), stat);
        }
    }
    let mut coverage = BTreeMap::new();
    for step in DURATION_STEPS {
        let eligible = eligible_rows
            .iter()
            .filter(|(_, is_eligible)| *is_eligible)
            .count();
        let included = eligible_rows
            .iter()
            .filter(|(row, is_eligible)| *is_eligible && row.steps.contains_key(step))
            .count();
        coverage.insert(
            step.to_owned(),
            DurationStepCoverage {
                eligible,
                included,
                missing: eligible.saturating_sub(included),
            },
        );
    }
    TaskDurations {
        time_source: DURATION_TIME_SOURCE.to_owned(),
        since: since.cloned(),
        slices: rows,
        summary,
        coverage,
        excluded,
        population: DurationPopulation {
            eligible_merged: eligible_rows
                .iter()
                .filter(|(_, is_eligible)| *is_eligible)
                .count(),
            ..population
        },
    }
}

#[cfg(test)]
mod verdict_word_tests {
    use super::*;

    #[test]
    fn a_verdict_word_is_read_exactly_as_it_is_written() {
        for verdict in [Verdict::Approve, Verdict::ApproveWithRisk, Verdict::Block] {
            assert_eq!(Verdict::from_word(verdict.as_str()), Some(verdict));
        }
        for word in ["approve", "APPROVE ", " BLOCK", "APPROVE-X", "LGTM", ""] {
            assert_eq!(Verdict::from_word(word), None, "{word:?}");
        }
    }
}

#[cfg(test)]
mod older_head_clock_tests {
    use super::*;

    fn at(value: &str) -> PersistedTimestamp {
        PersistedTimestamp::parse(value).unwrap()
    }

    #[test]
    fn a_same_step_record_without_a_time_keeps_the_last_record_time() {
        // #2703: the fold passes no time for a record for an older head that leaves the step as
        // it was, so the current head's idle clock is not moved by it.
        let mut clock = StepClock {
            since: Some(at("2026-10-24T10:00:00Z")),
            last_at: Some(at("2026-10-24T11:59:00Z")),
            spent: BTreeMap::new(),
        };
        clock_step(&mut clock, TaskStep::Review, TaskStep::Review, None, false);
        assert_eq!(clock.last_at, Some(at("2026-10-24T11:59:00Z")));
        assert_eq!(clock.since, Some(at("2026-10-24T10:00:00Z")));
    }

    #[test]
    fn leaving_a_step_books_its_time_under_its_name_except_merged() {
        for (step, key) in [
            (TaskStep::Plan, Some("plan")),
            (TaskStep::Critic, Some("critic")),
            (TaskStep::Implement, Some("implement")),
            (TaskStep::Review, Some("review")),
            (TaskStep::Merge, Some("merge")),
            (TaskStep::Merged, None),
        ] {
            let mut clock = StepClock {
                since: Some(at("2026-10-24T10:00:00Z")),
                last_at: None,
                spent: BTreeMap::new(),
            };
            let next = if step == TaskStep::Plan {
                TaskStep::Critic
            } else {
                TaskStep::Plan
            };
            clock_step(
                &mut clock,
                step,
                next,
                Some(at("2026-10-24T10:01:00Z")),
                false,
            );
            let booked: Vec<_> = clock.spent.iter().map(|(k, v)| (k.as_str(), *v)).collect();
            match key {
                Some(key) => assert_eq!(booked, vec![(key, 60_000)], "{step:?}"),
                None => assert!(booked.is_empty(), "{step:?}"),
            }
        }
    }

    fn event(kind: &str, sequence: u64, time: &str, extra: serde_json::Value) -> TaskEventRecord {
        let mut document = serde_json::json!({"schema": "graphhelm-task-event-v1",
            "taskId": "issue-7", "revision": 1, "at": time, "issue": 7,
            "lane": "lane-a", "branch": "issue-7-x"});
        if let (Some(base), Some(more)) = (document.as_object_mut(), extra.as_object()) {
            base.extend(more.clone());
        }
        parse_task_event(
            kind,
            "lane-a",
            &document.to_string(),
            sequence,
            Some(at(time)),
        )
        .expect("fixture event must parse")
    }

    #[test]
    fn an_older_head_review_assignment_does_not_move_the_current_heads_clock() {
        // #2703, fold level: head A is opened, then head B (the current head). A review
        // assignment for the older head A must not restart the wait on head B.
        let records = [
            event(
                "task.claimed",
                1,
                "2026-10-24T10:00:00Z",
                serde_json::json!({}),
            ),
            event(
                "task.pr_opened",
                2,
                "2026-10-24T10:01:00Z",
                serde_json::json!({"pr": 70, "headSha": "aaaaaaa", "journeys": []}),
            ),
            event(
                "task.pr_opened",
                3,
                "2026-10-24T10:02:00Z",
                serde_json::json!({"pr": 70, "headSha": "bbbbbbb", "journeys": []}),
            ),
            event(
                "task.review_assigned",
                4,
                "2026-10-24T10:03:00Z",
                serde_json::json!({"pr": 70, "headSha": "aaaaaaa", "reviewer": "lane-b"}),
            ),
        ];
        let state = fold_task_events(&records).remove(0);
        assert_eq!(state.head_sha.as_deref(), Some("bbbbbbb"));
        assert_eq!(state.clock.last_at, Some(at("2026-10-24T10:02:00Z")));
    }

    #[test]
    fn an_older_head_record_does_not_extend_the_review_span_booked_after_a_gap() {
        // #2754: `spent.review` follows `last_at`. A review assignment for the older head A at
        // 10:20 is not activity of head B, so when the lane resumes after a gap (a new head at
        // 11:30), review is booked from its entry (10:01) to head B's last record (10:02): one
        // minute, not the nineteen an extended clock would give.
        let mut records = vec![
            event(
                "task.claimed",
                1,
                "2026-10-24T10:00:00Z",
                serde_json::json!({}),
            ),
            event(
                "task.pr_opened",
                2,
                "2026-10-24T10:01:00Z",
                serde_json::json!({"pr": 70, "headSha": "aaaaaaa", "journeys": []}),
            ),
            event(
                "task.pr_opened",
                3,
                "2026-10-24T10:02:00Z",
                serde_json::json!({"pr": 70, "headSha": "bbbbbbb", "journeys": []}),
            ),
            event(
                "task.review_assigned",
                4,
                "2026-10-24T10:20:00Z",
                serde_json::json!({"pr": 70, "headSha": "aaaaaaa", "reviewer": "lane-b"}),
            ),
        ];
        records.push(event(
            "task.pr_opened",
            5,
            "2026-10-24T11:30:00Z",
            serde_json::json!({"pr": 70, "headSha": "ccccccc", "journeys": []}),
        ));
        let state = fold_task_events(&records).remove(0);
        assert_eq!(state.clock.spent.get("review"), Some(&60_000));
    }

    // #2739. The rule has three conditions; each test below fails when one is dropped.

    fn head(value: &str) -> String {
        value.to_owned()
    }

    #[test]
    fn the_clock_time_rule_names_each_condition() {
        let now = Some(at("2026-10-24T10:05:00Z"));
        let (a, b) = (head("aaaaaaa"), head("bbbbbbb"));
        // Older head, step unchanged: no time.
        assert_eq!(clock_time(true, Some(&a), Some(&b), now.clone()), None);
        // Older head, but the record CHANGES the step: the step change is always booked.
        // (`before == after` dropped makes this None and the fold would reset the clock.)
        assert_eq!(clock_time(false, Some(&a), Some(&b), now.clone()), now);
        // The same head, or a prefix of it (`same_head`), is the current head.
        assert_eq!(clock_time(true, Some(&a), Some(&a), now.clone()), now);
        assert_eq!(
            clock_time(true, Some(&head("aaaaaaaa")), Some(&a), now.clone()),
            now
        );
        // A record with no head speaks for the current head (`event.head_sha.is_some()` dropped).
        assert_eq!(clock_time(true, None, Some(&b), now.clone()), now);
        // A slice with no head yet has no older head (`state.head_sha.is_some()` dropped).
        assert_eq!(clock_time(true, Some(&a), None, now.clone()), now);
        // No time stays no time.
        assert_eq!(clock_time(true, Some(&a), Some(&b), None), None);
        assert_eq!(clock_time(false, None, None, None), None);
    }

    #[test]
    fn a_verdict_on_a_slice_with_no_head_yet_moves_the_clock() {
        // #2739, fold level (`state.head_sha.is_some()`): a verdict that arrives before any
        // pr_opened is a stray verdict and leaves the step as it was, but there is no current
        // head for it to be older than, so it is the slice's latest record.
        let records = [
            event(
                "task.claimed",
                1,
                "2026-10-24T10:00:00Z",
                serde_json::json!({}),
            ),
            event(
                "task.review_verdict",
                2,
                "2026-10-24T10:04:00Z",
                serde_json::json!({"pr": 70, "headSha": "ccccccc", "verdict": "BLOCK",
                    "commentUrl": "https://github.com/o/r/pull/70#c1", "reviewer": "lane-a"}),
            ),
        ];
        let state = fold_task_events(&records).remove(0);
        assert_eq!(state.head_sha, None);
        assert_eq!(state.clock.last_at, Some(at("2026-10-24T10:04:00Z")));
    }

    #[test]
    fn a_record_without_a_head_moves_the_clock_of_a_slice_that_has_one() {
        // #2739, fold level (`event.head_sha.is_some()`): a critic verdict recorded after the PR
        // carries no head and leaves the step as it was; it is not for an older head.
        let records = [
            event(
                "task.claimed",
                1,
                "2026-10-24T10:00:00Z",
                serde_json::json!({}),
            ),
            event(
                "task.pr_opened",
                2,
                "2026-10-24T10:01:00Z",
                serde_json::json!({"pr": 70, "headSha": "aaaaaaa", "journeys": []}),
            ),
            event(
                "task.critic_verdict",
                3,
                "2026-10-24T10:06:00Z",
                serde_json::json!({"round": 1, "score": 8, "passScore": 8, "maxRounds": 3,
                    "verdict": "pass", "lane": "lane-a"}),
            ),
        ];
        let state = fold_task_events(&records).remove(0);
        assert_eq!(state.head_sha.as_deref(), Some("aaaaaaa"));
        assert_eq!(state.clock.last_at, Some(at("2026-10-24T10:06:00Z")));
    }

    #[test]
    fn the_fold_of_the_same_records_is_the_same_every_time() {
        // #2739, replay determinism: the clock comes from the records' own times and order, never
        // from the wall clock, so folding the same stream twice gives the same clock.
        let records = [
            event(
                "task.claimed",
                1,
                "2026-10-24T10:00:00Z",
                serde_json::json!({}),
            ),
            event(
                "task.pr_opened",
                2,
                "2026-10-24T10:01:00Z",
                serde_json::json!({"pr": 70, "headSha": "aaaaaaa", "journeys": []}),
            ),
            event(
                "task.pr_opened",
                3,
                "2026-10-24T10:02:00Z",
                serde_json::json!({"pr": 70, "headSha": "bbbbbbb", "journeys": []}),
            ),
            event(
                "task.review_assigned",
                4,
                "2026-10-24T10:03:00Z",
                serde_json::json!({"pr": 70, "headSha": "aaaaaaa", "reviewer": "lane-b"}),
            ),
        ];
        let first = fold_task_events(&records).remove(0).clock;
        let second = fold_task_events(&records).remove(0).clock;
        assert_eq!(first, second);
    }
}
