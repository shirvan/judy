//! S3 driver status and explicit reconciliation through public object handlers.

use serde::{Deserialize, Serialize};

use crate::{AdapterError, PraxisClient, endpoint::path_segment};

/// One public Praxis resource condition.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Condition {
    /// Stable condition kind such as `Healthy` or `DriftFree`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Three-state condition text.
    pub status: String,
    /// Stable machine-oriented reason.
    #[serde(default)]
    pub reason: String,
    /// Optional human diagnostic.
    #[serde(default)]
    pub message: String,
    /// RFC3339 transition timestamp.
    pub last_transition_time: String,
}

/// Public S3 driver status returned by `GetStatus`.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResourceStatus {
    /// Driver lifecycle status.
    pub status: String,
    /// Managed or observed reconciliation mode.
    pub mode: String,
    /// Driver state generation.
    pub generation: i64,
    /// Current driver error.
    #[serde(default)]
    pub error: String,
}

/// Public result of one explicit S3 reconciliation.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReconcileResult {
    /// Whether observed state differs from desired state.
    pub drift: bool,
    /// Whether Praxis attempted corrective configuration.
    pub correcting: bool,
    /// Reconciliation diagnostic on failure.
    #[serde(default)]
    pub error: String,
    /// Structured health and drift conditions.
    #[serde(default)]
    pub conditions: Vec<Condition>,
}

impl PraxisClient {
    /// Read one S3 bucket driver's public status.
    ///
    /// # Errors
    ///
    /// Returns an unsafe-key, HTTP, or strict response-projection error.
    pub async fn get_s3_status(&self, bucket: &str) -> Result<ResourceStatus, AdapterError> {
        let key = path_segment(bucket)?;
        self.transport.post_void(&format!("/S3Bucket/{key}/GetStatus")).await
    }

    /// Trigger and await one explicit S3 reconciliation.
    ///
    /// # Errors
    ///
    /// Returns an unsafe-key, HTTP, or strict response-projection error.
    pub async fn reconcile_s3(&self, bucket: &str) -> Result<ReconcileResult, AdapterError> {
        let key = path_segment(bucket)?;
        self.transport.post_void(&format!("/S3Bucket/{key}/Reconcile")).await
    }
}
