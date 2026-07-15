//! Typed, non-proof observation returned by the joined Alpha lifecycle.
//!
//! The value separates public Praxis facts, Judy AWS state, the selected fault,
//! and cleanup. Its integration predicate is intentionally mechanical; the
//! terminal module independently audits and binds both complete authorities.

use std::path::PathBuf;

use super::{PraxisS3Case, authority::PraxisAuthoritySummary};

/// Final states and counts observed during one Praxis/S3 lifecycle.
#[derive(Clone, Debug, Eq, PartialEq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "these are retained independent public facts, not mutually exclusive state flags"
)]
pub struct AlphaObservation {
    /// Human-sized run identity shared by run-owned names.
    pub(super) run_label: String,
    /// Requested control or response-loss behavior.
    pub(super) case: PraxisS3Case,
    /// Whether this invocation restored an existing joined run.
    pub(super) resumed: bool,
    /// Durable phase authenticated at process start.
    pub(super) restored_phase: String,
    /// Final append-only orchestration checkpoint head.
    pub(super) orchestration_checkpoint: String,
    /// Retained joined-orchestration ledger used for recovery review.
    pub(super) run_ledger: PathBuf,
    /// Fresh account alias configured only for this invocation.
    pub(super) account_alias: String,
    /// Stable Praxis deployment key.
    pub(super) deployment_key: String,
    /// Exact modeled bucket name.
    pub(super) bucket_name: String,
    /// Expected Judy AWS run identity derived before the emulator opens.
    pub(super) aws_run_id: String,
    /// Expected checked-in AWS model authority artifact digest.
    pub(super) model_authority_digest: String,
    /// Praxis terminal status after Apply.
    pub(super) apply_status: String,
    /// Public S3 driver status before deletion.
    pub(super) resource_status: String,
    /// Public S3 driver generation before deletion.
    pub(super) resource_generation: i64,
    /// Number of contiguous Praxis events read through `event_cursor`.
    pub(super) event_count: usize,
    /// Final contiguous public Praxis event cursor.
    pub(super) event_cursor: u64,
    /// Ordered event capture and terminal public-fact authority heads.
    pub(super) praxis_authority: PraxisAuthoritySummary,
    /// Whether explicit reconciliation observed drift.
    pub(super) reconcile_drift: bool,
    /// Whether explicit reconciliation attempted correction.
    pub(super) reconcile_correcting: bool,
    /// Fresh Judy AWS bucket count before normal Praxis deletion.
    pub(super) aws_buckets_before_delete: usize,
    /// Judy AWS provider-state digest before normal Praxis deletion.
    pub(super) aws_state_before_delete: String,
    /// Number of committed `CreateBucket` mutations at Judy's wire boundary.
    pub(super) committed_create_count: usize,
    /// Number of `BucketAlreadyOwnedByYou` retry responses.
    pub(super) already_owned_count: usize,
    /// Number of intentionally dropped `CreateBucket` responses.
    pub(super) dropped_create_count: usize,
    /// Number of durable response-loss effects with a zero-byte close outcome.
    pub(super) completed_fault_count: usize,
    /// Exact Judy request identities whose `CreateBucket` responses were dropped.
    pub(super) dropped_create_request_ids: Vec<String>,
    /// Scenario checkpoint binding the accepted AWS policy prefix, when used.
    pub(super) scenario_checkpoint: Option<String>,
    /// Dense AWS commit ordinal accepted by Janet policy, when used.
    pub(super) accepted_commit_ordinal: Option<u64>,
    /// Accepted commit lacking a bound AWS intent; must always be absent.
    pub(super) unresolved_commit_ordinal: Option<u64>,
    /// Praxis terminal status after normal non-orphan deletion.
    pub(super) delete_status: String,
    /// Fresh Judy AWS bucket count after Praxis reported `Deleted`.
    pub(super) aws_buckets_after_delete: usize,
    /// Empty Judy AWS state digest after deletion.
    pub(super) aws_state_after_delete: String,
    /// Whether every accepted S3 connection joined during bounded shutdown.
    pub(super) server_joined: bool,
    /// Retained AWS ledger path for review and later proof binding.
    pub(super) aws_ledger: PathBuf,
    /// Optional retained scenario ledger used by the response-loss gate.
    pub(super) scenario_ledger: Option<PathBuf>,
}

impl AlphaObservation {
    /// Return whether every currently implemented Alpha observation is green.
    ///
    /// This does not claim a terminal proof. It is the fail-closed predicate
    /// used by the public command until both durable authority heads are bound.
    #[must_use]
    pub(super) fn integration_green(&self) -> bool {
        let expected_faults = usize::from(self.case == PraxisS3Case::LostResponse);
        let scenario_authority = match self.case {
            PraxisS3Case::Clean => {
                self.scenario_checkpoint.is_none()
                    && self.accepted_commit_ordinal.is_none()
                    && self.unresolved_commit_ordinal.is_none()
            }
            PraxisS3Case::LostResponse => {
                self.scenario_checkpoint.as_ref().is_some_and(|value| value.len() == 64)
                    && self.accepted_commit_ordinal == Some(1)
                    && self.unresolved_commit_ordinal.is_none()
            }
        };
        self.apply_status == "Complete"
            && self.resource_status == "Ready"
            && self.resource_generation == 1
            && self.event_count > 0
            && usize::try_from(self.event_cursor).ok() == Some(self.event_count)
            && self.praxis_authority.events.len() == self.event_count
            && self.praxis_authority.terminal_count == self.event_cursor
            && self.praxis_authority.event_head.len() == 64
            && self.praxis_authority.terminal_head.len() == 64
            && !self.reconcile_drift
            && !self.reconcile_correcting
            && self.aws_buckets_before_delete == 1
            && self.committed_create_count == 1
            && self.dropped_create_count == expected_faults
            && self.completed_fault_count == expected_faults
            && self.dropped_create_request_ids.len() == expected_faults
            && scenario_authority
            && (self.case == PraxisS3Case::Clean || self.already_owned_count >= 1)
            && self.delete_status == "Deleted"
            && self.aws_buckets_after_delete == 0
            && self.server_joined
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use crate::alpha_praxis::authority::PraxisTerminalFacts;

    use super::*;

    fn terminal() -> PraxisTerminalFacts {
        let detail = judy_praxis::DeploymentDetail {
            key: "judy-manual".to_owned(),
            status: "Complete".to_owned(),
            workspace: String::new(),
            template_path: "inline://template.cue".to_owned(),
            resources: Vec::new(),
            error: String::new(),
            error_code: String::new(),
            resource_errors: BTreeMap::new(),
            created_at: "2026-01-01T00:00:00Z".to_owned(),
            updated_at: "2026-01-01T00:00:01Z".to_owned(),
        };
        PraxisTerminalFacts {
            ready_deployment: detail.clone(),
            ready_resource: judy_praxis::ResourceStatus {
                status: "Ready".to_owned(),
                mode: "Managed".to_owned(),
                generation: 1,
                error: String::new(),
            },
            reconcile: judy_praxis::ReconcileResult {
                drift: false,
                correcting: false,
                error: String::new(),
                conditions: Vec::new(),
            },
            delete_acknowledgement: judy_praxis::DeleteDeploymentResponse {
                deployment_key: "judy-manual".to_owned(),
                status: "Deleting".to_owned(),
            },
            deleted_deployment: judy_praxis::DeploymentDetail {
                status: "Deleted".to_owned(),
                ..detail
            },
        }
    }

    fn complete(case: PraxisS3Case) -> AlphaObservation {
        let faults = usize::from(case == PraxisS3Case::LostResponse);
        AlphaObservation {
            run_label: "manual".to_owned(),
            case,
            resumed: false,
            restored_phase: "initialized".to_owned(),
            orchestration_checkpoint: "9".repeat(64),
            run_ledger: PathBuf::from("run.sqlite"),
            account_alias: "judy-manual".to_owned(),
            deployment_key: "judy-manual".to_owned(),
            bucket_name: "judy-manual-bucket".to_owned(),
            aws_run_id: "f".repeat(64),
            model_authority_digest: "a".repeat(64),
            apply_status: "Complete".to_owned(),
            resource_status: "Ready".to_owned(),
            resource_generation: 1,
            event_count: 3,
            event_cursor: 3,
            praxis_authority: PraxisAuthoritySummary {
                events: vec![
                    judy_praxis::PraxisEvent {
                        sequence: 1,
                        event: serde_json::json!({"type":"one"}),
                    },
                    judy_praxis::PraxisEvent {
                        sequence: 2,
                        event: serde_json::json!({"type":"two"}),
                    },
                    judy_praxis::PraxisEvent {
                        sequence: 3,
                        event: serde_json::json!({"type":"three"}),
                    },
                ],
                event_head: "d".repeat(64),
                terminal_count: 3,
                terminal: terminal(),
                terminal_head: "e".repeat(64),
            },
            reconcile_drift: false,
            reconcile_correcting: false,
            aws_buckets_before_delete: 1,
            aws_state_before_delete: "a".repeat(64),
            committed_create_count: 1,
            already_owned_count: faults,
            dropped_create_count: faults,
            completed_fault_count: faults,
            dropped_create_request_ids: (faults == 1)
                .then(|| "judy-0000000000000002".to_owned())
                .into_iter()
                .collect(),
            scenario_checkpoint: (faults == 1).then(|| "c".repeat(64)),
            accepted_commit_ordinal: (faults == 1).then_some(1),
            unresolved_commit_ordinal: None,
            delete_status: "Deleted".to_owned(),
            aws_buckets_after_delete: 0,
            aws_state_after_delete: "b".repeat(64),
            server_joined: true,
            aws_ledger: PathBuf::from("aws.sqlite"),
            scenario_ledger: (faults == 1).then(|| PathBuf::from("scenario.sqlite")),
        }
    }

    #[test]
    fn case_controls_the_exact_fault_obligation() {
        assert!(complete(PraxisS3Case::Clean).integration_green());
        assert!(complete(PraxisS3Case::LostResponse).integration_green());
        let mut missing = complete(PraxisS3Case::LostResponse);
        missing.completed_fault_count = 0;
        assert!(!missing.integration_green());
        let mut unexpected = complete(PraxisS3Case::Clean);
        unexpected.dropped_create_count = 1;
        assert!(!unexpected.integration_green());
    }

    #[test]
    fn cleanup_or_cursor_ambiguity_is_non_green() {
        let mut leaked = complete(PraxisS3Case::Clean);
        leaked.aws_buckets_after_delete = 1;
        assert!(!leaked.integration_green());
        let mut gap = complete(PraxisS3Case::Clean);
        gap.event_cursor = 4;
        assert!(!gap.integration_green());
    }
}
