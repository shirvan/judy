//! Apply, public deployment state, and normal deployment deletion.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{AdapterError, PraxisClient, endpoint::path_segment};

/// Minimal public Apply input needed by the Alpha 1 adapter.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ApplyRequest {
    /// Complete inline CUE source.
    pub template: String,
    /// Stable run-owned deployment identity.
    pub deployment_key: String,
    /// Isolated account alias previously configured for Judy.
    pub account: String,
}

/// Accepted asynchronous Praxis deployment.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ApplyResponse {
    /// Stable deployment identity returned by Praxis.
    pub deployment_key: String,
    /// Initial deployment status.
    pub status: String,
    /// Optional public plan projection; retained as evidence, not interpreted.
    #[serde(default)]
    pub plan: Option<Value>,
}

/// One generic resource in Praxis's public deployment read model.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeploymentResource {
    /// Template-local resource name.
    pub name: String,
    /// Praxis resource kind.
    pub kind: String,
    /// Driver object key.
    pub key: String,
    /// Deployment-scoped lifecycle status.
    pub status: String,
    /// Normalized driver outputs.
    #[serde(default)]
    pub outputs: BTreeMap<String, Value>,
    /// Terminal resource error, when present.
    #[serde(default)]
    pub error: String,
    /// Template-local dependencies.
    #[serde(default)]
    pub depends_on: Vec<String>,
    /// Structured public conditions retained without importing Praxis types.
    #[serde(default)]
    pub conditions: Vec<Value>,
}

/// Complete public deployment read model returned by `GetDetail`.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeploymentDetail {
    /// Stable deployment identity.
    pub key: String,
    /// Deployment lifecycle status.
    pub status: String,
    /// Optional workspace namespace.
    #[serde(default)]
    pub workspace: String,
    /// Original template source label.
    pub template_path: String,
    /// All deployment resources.
    pub resources: Vec<DeploymentResource>,
    /// Terminal deployment error.
    #[serde(default)]
    pub error: String,
    /// Stable Praxis error code.
    #[serde(default)]
    pub error_code: String,
    /// Per-resource error map.
    #[serde(default)]
    pub resource_errors: BTreeMap<String, String>,
    /// Public creation timestamp retained as RFC3339 text.
    pub created_at: String,
    /// Public update timestamp retained as RFC3339 text.
    pub updated_at: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DeleteDeploymentRequest<'a> {
    deployment_key: &'a str,
    force: bool,
}

/// Immediate acknowledgement that normal deployment deletion was queued.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeleteDeploymentResponse {
    /// Stable deployment identity.
    pub deployment_key: String,
    /// Initial delete status, normally `Deleting`.
    pub status: String,
}

impl PraxisClient {
    /// Submit one inline deployment through `PraxisCommandService.Apply`.
    ///
    /// # Errors
    ///
    /// Returns an HTTP or strict response-projection error.
    pub async fn apply(&self, request: &ApplyRequest) -> Result<ApplyResponse, AdapterError> {
        self.transport.post("/PraxisCommandService/Apply", request).await
    }

    /// Read the complete public deployment detail.
    ///
    /// # Errors
    ///
    /// Returns an unsafe-key, HTTP, or strict response-projection error.
    pub async fn get_deployment(
        &self,
        deployment_key: &str,
    ) -> Result<DeploymentDetail, AdapterError> {
        let key = path_segment(deployment_key)?;
        self.transport.post_void(&format!("/DeploymentStateObj/{key}/GetDetail")).await
    }

    /// Probe whether a deployment identity has become publicly observable.
    ///
    /// Praxis represents an uninitialized `GetDetail` object as JSON `null`.
    /// The normal getter intentionally rejects that value; joined crash recovery
    /// needs to distinguish exact absence from a malformed deployment object
    /// without treating absence as permission to repeat `Apply`.
    ///
    /// # Errors
    ///
    /// Returns an unsafe-key, HTTP, or strict non-null response-projection error.
    pub async fn find_deployment(
        &self,
        deployment_key: &str,
    ) -> Result<Option<DeploymentDetail>, AdapterError> {
        let key = path_segment(deployment_key)?;
        self.transport.post_void(&format!("/DeploymentStateObj/{key}/GetDetail")).await
    }

    /// Queue Praxis's normal provider-backed deployment deletion.
    ///
    /// `force` affects lifecycle protection only; this adapter deliberately
    /// exposes no orphan mode because Alpha 1 must exercise real cleanup.
    ///
    /// # Errors
    ///
    /// Returns an HTTP or strict response-projection error.
    pub async fn delete_deployment(
        &self,
        deployment_key: &str,
        force: bool,
    ) -> Result<DeleteDeploymentResponse, AdapterError> {
        self.transport
            .post(
                "/PraxisCommandService/DeleteDeployment",
                &DeleteDeploymentRequest { deployment_key, force },
            )
            .await
    }
}
