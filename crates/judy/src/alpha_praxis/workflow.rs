//! Join resume-aware lifecycle, audited AWS authority, and bounded shutdown.
//!
//! Each phase delegates to a bounded module. This coordinator is intentionally
//! thin so reviewers can distinguish environmental setup, SUT behavior, and
//! the final integration observation without following one large state machine.

use judy_aws::{AwsAuthoritySummary, EffectStatus, ResponseLossObservation};
use judy_praxis::PraxisClient;

use super::{
    AlphaObservation, PraxisS3Args, PraxisS3Case, lifecycle, setup,
    terminal::{self, AlphaTerminalProof},
};

#[derive(Debug)]
struct AwsSemanticCounts {
    commits: usize,
    already_owned: usize,
    dropped: usize,
    completed_faults: usize,
    dropped_request_ids: Vec<String>,
}

/// Execute one joined lifecycle and always stop the local AWS listener.
pub(super) async fn run(options: PraxisS3Args) -> Result<AlphaTerminalProof, String> {
    let resume = options.resume;
    let mut prepared = setup::prepare(&options).await?;
    let client = PraxisClient::new(prepared.praxis_endpoint.clone());

    // One outer deadline covers the complete public SUT lifecycle. Adapter
    // request timeouts are subordinate and cannot extend this wall-time bound.
    let lifecycle = tokio::time::timeout(
        options.timeout,
        lifecycle::execute(
            &client,
            &prepared.emulator,
            &prepared.advertised_aws,
            &prepared.names,
            &mut prepared.resume_ledger,
            prepared.crash,
        ),
    )
    .await;
    prepared.server.shutdown().await.map_err(|error| {
        format!("Judy AWS server did not reach its bounded shutdown barrier: {error}")
    })?;
    prepared.crash.reach(super::crash::CrashPoint::AfterServerJoin);
    let lifecycle = match lifecycle {
        Ok(Ok(observation)) => observation,
        Ok(Err(error)) => {
            return Err(if resume {
                error
            } else {
                setup::failed_lifecycle(&prepared.emulator, &prepared.names, &error)
            });
        }
        Err(_) => {
            let error = format!(
                "public Praxis lifecycle exceeded the {:?} wall-time bound",
                options.timeout
            );
            return Err(if resume {
                error
            } else {
                setup::failed_lifecycle(&prepared.emulator, &prepared.names, &error)
            });
        }
    };

    // The full AWS journal is audited only after normal Praxis deletion and the
    // server join barrier. An emergency cleanup path returned above and can
    // never reach this PASS authority boundary.
    let aws_authority = prepared
        .emulator
        .inspect_authority()
        .map_err(|error| format!("AWS terminal authority audit failed: {error}"))?;
    let wire = semantic_counts(&aws_authority)?;
    let (scenario_checkpoint, accepted_commit_ordinal, unresolved_commit_ordinal) =
        if let Some(gate) = prepared.scenario_gate {
            let authority = gate.authority()?;
            (
                Some(authority.checkpoint_id),
                authority.accepted_commit_ordinal,
                authority.unresolved_commit_ordinal,
            )
        } else {
            (None, None, None)
        };

    let observation = AlphaObservation {
        run_label: prepared.names.label,
        case: options.case,
        resumed: prepared.resume_ledger.resumed(),
        restored_phase: prepared.resume_ledger.restored_phase().to_owned(),
        orchestration_checkpoint: prepared.resume_ledger.head().to_owned(),
        run_ledger: prepared.resume_ledger.path().to_owned(),
        account_alias: prepared.names.account,
        deployment_key: prepared.names.deployment,
        bucket_name: prepared.names.bucket,
        aws_run_id: prepared.aws_run_id,
        model_authority_digest: prepared.model_authority_digest,
        apply_status: lifecycle.apply_status,
        resource_status: lifecycle.resource_status,
        resource_generation: lifecycle.resource_generation,
        event_count: lifecycle.praxis_authority.events.len(),
        event_cursor: lifecycle.praxis_authority.terminal_count,
        praxis_authority: lifecycle.praxis_authority,
        reconcile_drift: lifecycle.reconcile_drift,
        reconcile_correcting: lifecycle.reconcile_correcting,
        aws_buckets_before_delete: lifecycle.aws_buckets_before_delete,
        aws_state_before_delete: lifecycle.aws_state_before_delete,
        committed_create_count: wire.commits,
        already_owned_count: wire.already_owned,
        dropped_create_count: wire.dropped,
        completed_fault_count: wire.completed_faults,
        dropped_create_request_ids: wire.dropped_request_ids,
        scenario_checkpoint,
        accepted_commit_ordinal,
        unresolved_commit_ordinal,
        delete_status: lifecycle.delete_status,
        aws_buckets_after_delete: lifecycle.aws_buckets_after_delete,
        aws_state_after_delete: lifecycle.aws_state_after_delete,
        server_joined: true,
        aws_ledger: prepared.aws_ledger,
        scenario_ledger: (options.case == PraxisS3Case::LostResponse)
            .then_some(prepared.scenario_ledger),
    };
    terminal::validate_and_publish(observation, aws_authority, &options.ledger_dir)
}

/// Derive restart-stable counts from the fully audited durable AWS authority.
fn semantic_counts(authority: &AwsAuthoritySummary) -> Result<AwsSemanticCounts, String> {
    let commits = usize::try_from(authority.committed_create_count)
        .map_err(|_| "AWS committed-create count exceeded this platform")?;
    let creates = usize::try_from(authority.create_count)
        .map_err(|_| "AWS create count exceeded this platform")?;
    let already_owned = creates
        .checked_sub(commits)
        .ok_or("audited AWS create count was smaller than its committed count")?;
    let mut dropped_request_ids = Vec::new();
    for effect in &authority.effects {
        match &effect.status {
            EffectStatus::IntentRecorded => {
                return Err(format!(
                    "NON-GREEN — effect {} is IntentRecorded; execution is unknowable and Judy will not repeat it",
                    effect.effect_id
                ));
            }
            EffectStatus::Ambiguous => {
                return Err(format!(
                    "NON-GREEN — effect {} is Ambiguous; execution is unknowable and Judy will not repeat it",
                    effect.effect_id
                ));
            }
            EffectStatus::OutcomeRecorded {
                observation:
                    ResponseLossObservation::ConnectionClosedBeforeResponse { bytes_sent: 0 },
            } => dropped_request_ids.push(effect.request_id.clone()),
            EffectStatus::OutcomeRecorded { .. } => {
                return Err(format!(
                    "NON-GREEN — effect {} did not prove the declared zero-byte response loss",
                    effect.effect_id
                ));
            }
        }
    }
    Ok(AwsSemanticCounts {
        commits,
        already_owned,
        dropped: dropped_request_ids.len(),
        completed_faults: dropped_request_ids.len(),
        dropped_request_ids,
    })
}
