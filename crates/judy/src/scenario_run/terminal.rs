//! Independent terminal verification, durable proof publication, and output.
//!
//! This module owns the final authority sequence for a finite run. The live
//! evaluator is stopped, a fresh worker must reproduce the complete replay and
//! semantic state, and a durable run publishes an immutable terminal proof
//! before any terminal result is rendered. A stored `replayVerified` assertion
//! is never a substitute for the fresh verification performed here.

use std::io::Write;
use std::path::Path;

use judy_core::{TerminalOutcome, derive_proof_id, derive_terminal_outcome, scenario_state_digest};
use judy_schema::{GenericScenario, ScenarioDecision, ScenarioState};

use crate::scenario_output::{HostOutcome, ProofSummary, ScenarioOutput};
use crate::scenario_report::RecoverySummary;
use crate::scenario_report::SourceSummary;

use super::crash::{CrashPoint, CrashProbe};
use super::durability::DurableRun;
use super::proof::{ProofRecorder, verify_replay};
use super::worker::{WorkerClient, WorkerIdentity};

/// Terminal facts passed from live reduction to independent verification.
pub(super) struct FinalRun<'a, W> {
    pub(super) executable: &'a Path,
    pub(super) worker: WorkerClient,
    pub(super) worker_identity: WorkerIdentity,
    pub(super) scenario: &'a GenericScenario,
    pub(super) scenario_digest: String,
    pub(super) case_id: &'a str,
    pub(super) seed: &'a str,
    pub(super) recovery: RecoverySummary,
    pub(super) durable: Option<DurableRun>,
    pub(super) crash: CrashProbe,
    pub(super) output: ScenarioOutput<W>,
    pub(super) proof: ProofRecorder,
    pub(super) result: ScenarioDecision,
    pub(super) final_state: ScenarioState,
    pub(super) events_processed: usize,
    pub(super) source_summary: Option<SourceSummary>,
}

/// Recheck terminal state in a second worker, publish proof, then render once.
pub(super) fn verify_and_present<W: Write>(final_run: FinalRun<'_, W>) -> Result<(), String> {
    let FinalRun {
        executable,
        worker,
        worker_identity,
        scenario,
        scenario_digest,
        case_id,
        seed,
        recovery,
        mut durable,
        crash,
        mut output,
        proof,
        result,
        final_state,
        events_processed,
        source_summary,
    } = final_run;
    let state_digest = scenario_state_digest(&final_state)
        .map_err(|error| format!("could not derive final scenario state identity: {error}"))?;
    let outcome = derive_terminal_outcome(&result)
        .map_err(|error| format!("could not derive Judy terminal outcome: {error}"))?;

    // The live evaluator must be gone before replay begins. This ensures the
    // second pass is genuinely fresh and cannot observe live worker heap state.
    worker.shutdown()?;
    let checkpoint = proof.finish()?;
    verify_replay(
        executable,
        case_id,
        seed,
        &worker_identity,
        checkpoint.replay(),
        scenario,
        &final_state,
    )?;
    crash.reach(CrashPoint::AfterReplayVerificationBeforeProofPublication);

    let source_authority_digest =
        source_summary.as_ref().map(|source| source.authority_digest.as_str());
    let proof_id = derive_proof_id(
        checkpoint.evidence().run_id(),
        checkpoint.evidence().head_hash(),
        checkpoint.replay().head_hash(),
        &state_digest,
        source_authority_digest,
    );
    if let Some(durable) = &mut durable {
        let published = durable.publish_terminal_proof()?;
        // The store independently derives these facts from the current terminal
        // checkpoint. Compare every one rather than trusting row presence or a
        // durable `replayVerified` marker to authorize presentation.
        if published.run_id() != checkpoint.evidence().run_id()
            || published.checkpoint_id() != durable.current_checkpoint_id()?
            || published.position().evidence_cursor() != checkpoint.evidence().cursor()
            || published.position().evidence_head() != checkpoint.evidence().head_hash()
            || published.position().replay_cursor() != checkpoint.replay().cursor()
            || published.position().replay_head() != checkpoint.replay().head_hash()
            || published.state_digest() != state_digest
            || published.source_authority_digest() != source_authority_digest
            || published.proof_id() != proof_id
            || published.outcome() != outcome
        {
            return Err(
                "durable terminal proof differed from independently verified terminal facts"
                    .to_owned(),
            );
        }
    }
    crash.reach(CrashPoint::AfterTerminalProofPublicationBeforeOutput);

    let proof = ProofSummary {
        proof_id,
        run_id: checkpoint.evidence().run_id().to_owned(),
        scenario_digest,
        runtime_identity_digest: worker_identity.runtime_identity_digest,
        baseline_digest: worker_identity.baseline_digest,
        evidence_records: checkpoint.evidence().cursor(),
        evidence_hash: checkpoint.evidence().head_hash().to_owned(),
        replay_records: checkpoint.replay().cursor(),
        replay_hash: checkpoint.replay().head_hash().to_owned(),
        replay_verified: true,
        source_watermark: final_state.watermark_time,
        state_digest,
        recovery,
        source: source_summary,
    };
    let host_outcome = host_outcome(outcome, &result)?;
    output
        .finish(events_processed, &result, &proof, &host_outcome)
        .map_err(|error| error.to_string())?;

    terminal_result(outcome, &result)
}

/// Preserve the host outcome as the single source for process success or error.
fn terminal_result(outcome: TerminalOutcome, result: &ScenarioDecision) -> Result<(), String> {
    match outcome {
        TerminalOutcome::Pass => Ok(()),
        TerminalOutcome::ScenarioProposedFail => {
            let reason = result
                .verdict
                .as_ref()
                .expect("terminal outcome derivation required the verdict")
                .reason
                .as_str();
            Err(format!("scenario proposed a failing verdict: {reason}"))
        }
        TerminalOutcome::CriteriaNonGreen => {
            Err("Janet proposed pass while a final claim was non-green".to_owned())
        }
        TerminalOutcome::Inconclusive => {
            Err("temporal evidence horizon remained unresolved".to_owned())
        }
    }
}

/// Map a bounded proof outcome to presentation prose without re-deciding it.
fn host_outcome(
    outcome: TerminalOutcome,
    result: &ScenarioDecision,
) -> Result<HostOutcome, String> {
    match outcome {
        TerminalOutcome::Pass => Ok(HostOutcome::pass("All declared criteria passed.")),
        TerminalOutcome::CriteriaNonGreen => {
            Ok(HostOutcome::fail("One or more declared criteria were non-green."))
        }
        TerminalOutcome::ScenarioProposedFail => {
            let reason = result
                .verdict
                .as_ref()
                .ok_or("terminal scenario failure omitted its verdict")?
                .reason
                .as_str();
            Ok(HostOutcome::fail(format!("Judy scenario proposed FAIL: {reason}")))
        }
        TerminalOutcome::Inconclusive => Ok(HostOutcome::inconclusive(
            "A temporal horizon remained open because no authoritative watermark closed it.",
        )),
    }
}
