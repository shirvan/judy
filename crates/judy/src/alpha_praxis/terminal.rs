//! Fail-closed semantic validation for one Alpha terminal PASS.
//!
//! Artifact encoding and recovery live in [`super::terminal_reopen`]. This
//! module independently validates Judy's AWS audit, captured Praxis facts,
//! recovery metadata, and normal cleanup for both fresh and reopened proofs.

use judy_aws::{AwsAuthoritySummary, EffectStatus, ResponseLossObservation};

use super::{AlphaObservation, PraxisS3Case};

pub(super) use super::terminal_reopen::{
    AlphaTerminalProof, ProofReopenExpectation, reopen_published, validate_and_publish,
};

/// Apply the same complete semantic gate to fresh and reopened proof material.
pub(super) fn validate_terminal_inputs(
    observation: &AlphaObservation,
    aws: &AwsAuthoritySummary,
) -> Result<(), String> {
    if !observation.integration_green() {
        return Err("mechanical Alpha integration observation was non-green".to_owned());
    }
    validate_recovery_metadata(observation)?;
    observation.praxis_authority.validate()?;
    validate_praxis_terminal(observation)?;
    validate_aws(&AuthorityExpectation::from_observation(observation), aws)
}

fn validate_recovery_metadata(observation: &AlphaObservation) -> Result<(), String> {
    const PHASES: [&str; 8] = [
        "initialized",
        "applyIntent",
        "applied",
        "ready",
        "reconciled",
        "deleteIntent",
        "deleteAcknowledged",
        "deleted",
    ];
    let checkpoint = observation.orchestration_checkpoint.as_bytes();
    if checkpoint.len() != 64
        || !checkpoint.iter().all(u8::is_ascii_hexdigit)
        || !PHASES.contains(&observation.restored_phase.as_str())
        || (!observation.resumed && observation.restored_phase != "initialized")
        || observation.run_ledger.as_os_str().is_empty()
    {
        return Err("Alpha recovery metadata is missing, malformed, or contradictory".to_owned());
    }
    Ok(())
}

fn validate_praxis_terminal(observation: &AlphaObservation) -> Result<(), String> {
    let terminal = &observation.praxis_authority.terminal;
    let [ready] = terminal.ready_deployment.resources.as_slice() else {
        return Err("Praxis Ready detail did not contain exactly one resource".to_owned());
    };
    let [deleted] = terminal.deleted_deployment.resources.as_slice() else {
        return Err("Praxis Deleted detail did not retain exactly one tombstone".to_owned());
    };
    let identity = |resource: &judy_praxis::DeploymentResource| {
        resource.name == "bucket"
            && resource.kind == "S3Bucket"
            && resource.key == observation.bucket_name
    };
    if terminal.ready_deployment.key != observation.deployment_key
        || terminal.ready_deployment.status != "Complete"
        || !identity(ready)
        || ready.status != "Ready"
        || terminal.ready_resource.status != "Ready"
        || terminal.ready_resource.mode != "Managed"
        || terminal.ready_resource.generation != 1
        || terminal.reconcile.drift
        || terminal.reconcile.correcting
        || !terminal.reconcile.error.is_empty()
        || terminal.delete_acknowledgement.deployment_key != observation.deployment_key
        || terminal.delete_acknowledgement.status != "Deleting"
        || terminal.deleted_deployment.key != observation.deployment_key
        || terminal.deleted_deployment.status != "Deleted"
        || !identity(deleted)
        || deleted.status != "Deleted"
    {
        return Err(
            "Praxis terminal facts do not describe the exact normal S3 lifecycle".to_owned()
        );
    }
    Ok(())
}

pub(super) struct AuthorityExpectation<'a> {
    pub(super) case: PraxisS3Case,
    pub(super) run_id: &'a str,
    pub(super) model_authority_digest: &'a str,
    pub(super) final_state_digest: &'a str,
    pub(super) create_count: u64,
    pub(super) committed_creates: u64,
    pub(super) completed_faults: usize,
    pub(super) dropped_request_id: Option<&'a str>,
}

impl<'a> AuthorityExpectation<'a> {
    fn from_observation(observation: &'a AlphaObservation) -> Self {
        let commits = u64::try_from(observation.committed_create_count).unwrap_or(u64::MAX);
        let retries = u64::try_from(observation.already_owned_count).unwrap_or(u64::MAX);
        Self {
            case: observation.case,
            run_id: &observation.aws_run_id,
            model_authority_digest: &observation.model_authority_digest,
            final_state_digest: &observation.aws_state_after_delete,
            create_count: commits.saturating_add(retries),
            committed_creates: commits,
            completed_faults: observation.completed_fault_count,
            dropped_request_id: observation.dropped_create_request_ids.first().map(String::as_str),
        }
    }
}

pub(super) fn validate_aws(
    expected: &AuthorityExpectation<'_>,
    aws: &AwsAuthoritySummary,
) -> Result<(), String> {
    let expected_creates = if expected.case == PraxisS3Case::LostResponse { 2 } else { 1 };
    let expected_effects = usize::from(expected.case == PraxisS3Case::LostResponse);
    if aws.run_id != expected.run_id
        || aws.model_authority_digest != expected.model_authority_digest
        || aws.authority_head.len() != 64
        || aws.create_count != expected_creates
        || aws.create_count != expected.create_count
        || aws.configuration_count != 3
        || aws.delete_count != 1
        || aws.transition_count != expected_creates + 4
        || aws.committed_create_count != 1
        || aws.committed_create_count != expected.committed_creates
        || aws.cleanup_count != 0
        || !aws.final_state.buckets.is_empty()
        || aws.final_state.state_digest != expected.final_state_digest
        || aws.effects.len() != expected_effects
        || expected.completed_faults != expected_effects
        || aws.allocated_request_count < aws.transition_count
    {
        return Err("audited AWS authority differs from the exact Alpha lifecycle".to_owned());
    }
    if expected_effects == 1
        && (aws.effects[0].effect_id.len() != 64
            || Some(aws.effects[0].request_id.as_str()) != expected.dropped_request_id
            || !matches!(
                aws.effects[0].status,
                EffectStatus::OutcomeRecorded {
                    observation: ResponseLossObservation::ConnectionClosedBeforeResponse {
                        bytes_sent: 0
                    }
                }
            ))
    {
        return Err("audited AWS response loss is missing, ambiguous, or non-zero-byte".to_owned());
    }
    Ok(())
}
