//! Versioned, provider-neutral contracts exchanged by Judy components.
//!
//! This crate is the fail-closed data boundary between untrusted input,
//! restricted Janet policy, the Rust supervisor, and durable proof machinery.
//! Serde defines closed wire shapes; each domain type then validates the bounds
//! and cross-field invariants that serialization alone cannot express.

#![deny(missing_docs)]

use serde::{Deserialize, Serialize};

mod scenario;

pub use scenario::*;

pub(crate) const MAX_IDENTIFIER_BYTES: usize = 128;

/// One actionable validation issue with a JSON-style location.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ValidationIssue {
    /// JSON-style location of the invalid value.
    pub path: String,
    /// Stable human explanation of the violated rule.
    pub message: String,
}

/// Evidence schema version supported by this crate.
pub const EVIDENCE_SCHEMA_VERSION: u32 = 1;
/// Replay schema version supported by this crate.
pub const REPLAY_SCHEMA_VERSION: u32 = 1;

/// One record in a run's append-only evidence tape.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EvidenceEnvelope {
    /// Must equal [`EVIDENCE_SCHEMA_VERSION`].
    pub schema_version: u32,
    /// Zero-based contiguous tape sequence.
    pub sequence: u64,
    /// Monotonic logical time supplied by the runner.
    pub logical_time: u64,
    /// Stable identity of the verification run.
    pub run_id: String,
    /// Provider-neutral evidence payload.
    pub evidence: EvidenceKind,
}

/// Evidence emitted around the generic scenario boundary.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum EvidenceKind {
    /// A normalized observation was accepted for evaluation.
    EventAccepted {
        /// Exact event that crossed host validation.
        event: NormalizedEvent,
    },
    /// An authoritative source prefix was closed through explicit logical time.
    WatermarkAccepted {
        /// No later observation from the covered source set may be at or below this time.
        logical_time: u64,
    },
    /// Janet's typed decision passed host validation.
    DecisionAccepted {
        /// Exact decision accepted by the host.
        decision: ScenarioDecision,
    },
    /// The host authorized one declared fault effect for execution.
    EffectAuthorized {
        /// Stable declaration identity that proposed the effect.
        fault_id: String,
        /// Exact effect data authorized by the host.
        effect: ProposedEffect,
    },
    /// The host accepted the final scenario verdict proposal.
    VerdictRendered {
        /// Exact final proposal accepted for host outcome validation.
        verdict: VerdictProposal,
    },
}

/// One deterministic dispatch/decision pair in a replay tape.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReplayEnvelope {
    /// Must equal [`REPLAY_SCHEMA_VERSION`].
    pub schema_version: u32,
    /// Zero-based contiguous replay sequence.
    pub sequence: u64,
    /// Monotonic logical time associated with this dispatch.
    pub logical_time: u64,
    /// Stable identity of the verification run.
    pub run_id: String,
    /// Exact typed input delivered to the Janet scenario machine.
    pub dispatch: ScenarioDispatch,
    /// Exact typed decision accepted from the Janet scenario machine.
    pub decision: ScenarioDecision,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn evidence_is_provider_neutral_and_fails_closed() {
        let event = NormalizedEvent {
            schema_version: 1,
            sequence: 1,
            logical_time: 2,
            source: "scheduler".to_owned(),
            subject: "job/example".to_owned(),
            name: "job.accepted".to_owned(),
            phase: None,
            attempt: None,
            data: [("owner".to_owned(), json!("alice"))].into(),
        };
        let envelope = EvidenceEnvelope {
            schema_version: EVIDENCE_SCHEMA_VERSION,
            sequence: 0,
            logical_time: 2,
            run_id: "example-run".to_owned(),
            evidence: EvidenceKind::EventAccepted { event },
        };
        let mut encoded = serde_json::to_value(envelope).expect("evidence must encode");
        assert_eq!(encoded["evidence"]["kind"], "eventAccepted");
        encoded
            .as_object_mut()
            .expect("envelope is an object")
            .insert("provider".to_owned(), json!("s3"));
        let error = serde_json::from_value::<EvidenceEnvelope>(encoded)
            .expect_err("unknown fields must fail closed");
        assert!(error.to_string().contains("unknown field"));
    }
}
