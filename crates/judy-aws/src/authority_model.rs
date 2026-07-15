//! Typed, read-only facts exposed after complete AWS-journal validation.

use serde::{Deserialize, Serialize};

use crate::{EffectStatus, S3RunObservation};

/// Complete trusted local-AWS authority projection for one terminal proof.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AwsAuthoritySummary {
    /// Domain-separated digest of every validated manifest and journal fact.
    pub authority_head: String,
    /// Immutable Judy run identity bound by the audited manifest.
    pub run_id: String,
    /// Pinned model/specification digest bound by the audited manifest.
    pub model_authority_digest: String,
    /// Server-shaped request identities durably allocated, including read-only calls.
    pub allocated_request_count: u64,
    /// Complete provider transition count across create/configure/delete.
    pub transition_count: u64,
    /// Durable `CreateBucket` attempt count, including already-owned outcomes.
    pub create_count: u64,
    /// Configuration transition count.
    pub configuration_count: u64,
    /// Empty-bucket deletion transition count, including not-found outcomes.
    pub delete_count: u64,
    /// Dense committed-create ordinal count.
    pub committed_create_count: u64,
    /// Validated internal cleanup-record count.
    pub cleanup_count: u64,
    /// Independently replayed and freshly inspected final provider state.
    pub final_state: S3RunObservation,
    /// Every validated response-loss effect in deterministic identity order.
    pub effects: Vec<AwsAuthorityEffect>,
}

/// One completely bound response-loss lifecycle in the authority summary.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AwsAuthorityEffect {
    /// Content-derived durable effect identity.
    pub effect_id: String,
    /// Original server request whose response was targeted.
    pub request_id: String,
    /// Fail-closed durable lifecycle classification.
    pub status: EffectStatus,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[allow(missing_docs)]
pub enum AuditTransition {
    Create(CreateAudit),
    Configuration(ConfigurationAudit),
    Delete(DeleteAudit),
}

impl AuditTransition {
    pub const fn sequence(&self) -> u64 {
        match self {
            Self::Create(row) => row.sequence,
            Self::Configuration(row) => row.sequence,
            Self::Delete(row) => row.sequence,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
#[allow(missing_docs)]
pub struct CreateAudit {
    pub transition_id: String,
    pub sequence: u64,
    pub request_id: String,
    pub bucket: String,
    pub region: String,
    pub outcome: String,
    pub committed: bool,
    pub commit_ordinal: Option<u64>,
    pub bucket_snapshot_json: String,
    pub state_digest: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
#[allow(missing_docs)]
pub struct ConfigurationAudit {
    pub transition_id: String,
    pub sequence: u64,
    pub request_id: String,
    pub operation: String,
    pub bucket: String,
    pub mutation_json: String,
    pub input_digest: String,
    pub outcome: String,
    pub state_digest: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
#[allow(missing_docs)]
pub struct DeleteAudit {
    pub transition_id: String,
    pub sequence: u64,
    pub request_id: String,
    pub bucket: String,
    pub input_digest: String,
    pub outcome: String,
    pub committed: bool,
    pub state_digest: String,
}
