//! Closed public values for Judy's durable local S3 reference model.
//!
//! These types describe the declared run-scoped bucket and configuration
//! envelope. They deliberately do not imply global S3 namespace, IAM, object
//! storage, or real-AWS truth.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{EncryptionAlgorithm, ResponseLossPolicy, VersioningStatus};

/// Immutable identity and policy for one run-scoped local AWS namespace.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AwsRunManifest {
    /// Stable Judy run identity.
    pub run_id: String,
    /// Digest of the pinned AWS model/specification authority set.
    pub authority_digest: String,
    /// Fixed twelve-digit emulated account identity.
    pub account_id: String,
    /// Default region for empty `CreateBucket` request bodies.
    pub default_region: String,
    /// Optional single response-loss capability declared before execution.
    pub response_loss: Option<ResponseLossPolicy>,
}

/// One accepted semantic `CreateBucket` input.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateBucketInput {
    /// Stable request identity assigned before service execution.
    pub request_id: String,
    /// Bucket name inside this run's isolated namespace.
    pub bucket: String,
    /// Explicit region after REST-XML projection.
    pub region: String,
}

/// Immutable modeled bucket state returned by execution and inspection.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BucketSnapshot {
    /// Content-derived identity stable across retries and process restarts.
    pub resource_id: String,
    /// Modeled bucket name.
    pub name: String,
    /// Modeled bucket region.
    pub region: String,
    /// Owning emulated account.
    pub owner_account: String,
    /// Provider generation; the first narrow slice never increments it.
    pub generation: u64,
    /// Explicit versioning state, or `None` before configuration.
    pub versioning: Option<VersioningStatus>,
    /// Complete replacement tag set in deterministic key order.
    pub tags: BTreeMap<String, String>,
    /// Explicit default encryption, or `None` in the retained known divergence.
    pub encryption: Option<EncryptionAlgorithm>,
}

/// Private proof that the bucket insert and transition committed together.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommittedBucket {
    pub(crate) bucket: BucketSnapshot,
    pub(crate) transition_id: String,
    pub(crate) state_digest: String,
    pub(crate) commit_ordinal: u64,
}

impl CommittedBucket {
    /// Complete committed bucket state.
    #[must_use]
    pub const fn bucket(&self) -> &BucketSnapshot {
        &self.bucket
    }

    /// Immutable transition identity used by effect authorization.
    #[must_use]
    pub fn transition_id(&self) -> &str {
        &self.transition_id
    }

    /// Digest of complete run-owned bucket state after commit.
    #[must_use]
    pub fn state_digest(&self) -> &str {
        &self.state_digest
    }

    /// Dense run-owned order across bucket commits only.
    #[must_use]
    pub const fn commit_ordinal(&self) -> u64 {
        self.commit_ordinal
    }
}

/// Result of one semantic create attempt.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CreateBucketResult {
    /// Exactly one new bucket generation committed.
    Created(CommittedBucket),
    /// The name already belongs to this emulated account; no mutation occurred.
    AlreadyOwned {
        /// Stable existing bucket state.
        bucket: BucketSnapshot,
        /// Immutable non-committing attempt transition.
        transition_id: String,
        /// Unchanged complete provider-state digest.
        state_digest: String,
    },
}

/// Server-bound input for one durable empty-bucket deletion.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeleteBucketInput {
    /// Stable request identity assigned before service execution.
    pub request_id: String,
    /// Run-owned bucket name to remove.
    pub bucket: String,
}

/// Durable classification of one empty-bucket deletion request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DeleteBucketResult {
    /// The exact bucket row was removed atomically with this transition.
    Deleted {
        /// Immutable deletion-transition identity.
        transition_id: String,
        /// Complete provider-state digest after deletion.
        state_digest: String,
    },
    /// No bucket existed; no provider mutation occurred.
    NotFound {
        /// Immutable non-mutating transition identity.
        transition_id: String,
        /// Unchanged complete provider-state digest.
        state_digest: String,
    },
}

/// Fresh read-only observation of one named bucket.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum BucketObservation {
    /// No run-owned bucket has this name.
    Absent,
    /// One fully validated bucket exists.
    Present(BucketSnapshot),
}

/// Fresh read-only observation of all bucket state owned by one run.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct S3RunObservation {
    /// Buckets in deterministic name order.
    pub buckets: Vec<BucketSnapshot>,
    /// Digest of the complete ordered bucket set.
    pub state_digest: String,
}

/// Durable result of idempotent run-scoped internal cleanup.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CleanupObservation {
    /// Buckets removed by this invocation.
    pub removed: u64,
    /// Buckets remaining after fresh inspection; must be zero for green cleanup.
    pub remaining: u64,
    /// Empty-state digest observed after deletion.
    pub state_digest: String,
    /// Whether cleanup had already completed before this invocation.
    pub already_clean: bool,
}
