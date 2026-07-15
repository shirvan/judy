//! Orchestration for one finite standalone Judy scenario run.
//!
//! This module is the readable happy-path map. Focused children own event-tape
//! ingestion, worker containment, decision authority, and proof/replay. The
//! orchestration order is itself a correctness property: validate before use,
//! record before presentation, stop the live worker before replay, and derive one
//! host outcome for both process exit and every human view.

pub mod aws_gate;
mod aws_gate_contract;
mod crash;
mod decision;
mod durability;
mod events;
mod prepare;
mod proof;
mod recovery;
mod source;
mod source_input;
mod terminal;
mod worker;

use std::io;
use std::path::Path;

use judy_core::scenario_state_digest;
use judy_schema::{GenericScenario, ScenarioDispatch};
use serde_json::Value;

use crate::scenario_output::{OutputFormat, ScenarioOutput};
use crate::scenario_report::RecoverySummary;

use crash::CrashPoint;
use decision::DecisionValidator;
use durability::DurableRun;
use events::{EventDrive, drive_event_tape};
use prepare::{PreparedRun, prepare_run};
use proof::{ProofRecorder, encode_dispatch};
use recovery::restore_published;
use source::{SourceDrive, drive_identified_source};
use source_input::IdentifiedSourceTape;
use terminal::{FinalRun, verify_and_present};
use worker::WorkerClient;

/// One caller-selected observation boundary.
#[derive(Clone, Copy, Debug)]
pub enum RunInput<'a> {
    /// Ordered finite event tape whose file order is authority order.
    Events(&'a Path),
    /// Identified cursor source whose ordinals establish authority order.
    Source(&'a Path),
}

/// Borrowed inputs for one standalone scenario invocation.
#[derive(Clone, Copy, Debug)]
pub struct RunOptions<'a> {
    /// Janet scenario source path.
    pub scenario_path: &'a Path,
    /// Finite tape or identified durable cursor source.
    pub input: RunInput<'a>,
    /// Explicit deterministic case identity.
    pub case_id: &'a str,
    /// Explicit deterministic seed.
    pub seed: &'a str,
    /// Standard-output representation.
    pub output_format: OutputFormat,
    /// Whether human output includes mechanical detail.
    pub verbose: bool,
    /// Optional self-contained HTML artifact path.
    pub report_path: Option<&'a Path>,
    /// Optional crash-recoverable `SQLite` ledger path.
    pub ledger_path: Option<&'a Path>,
    /// Explicit caller assertion that the supplied source is complete through this time.
    pub watermark: Option<u64>,
    /// Optional deterministic replacement seam for identified-source verification.
    pub replace_worker_after: Option<u64>,
}

/// Compile one fixed-entry-point Janet scenario and drive its ordered event tape.
///
/// The returned error controls the process's nonzero exit. Reports are written
/// from the same host-owned outcome before a scenario-level FAIL is returned, so
/// a failing experiment still produces its requested diagnostic artifact.
#[allow(
    clippy::too_many_lines,
    reason = "the authority sequence stays visible in one happy-path map; bounded parsing, reduction, recovery, and terminal proof live in focused modules"
)]
pub fn run(options: RunOptions<'_>) -> Result<(), String> {
    let RunOptions {
        input,
        case_id,
        seed,
        output_format,
        verbose,
        report_path,
        watermark,
        replace_worker_after,
        ..
    } = options;
    // Parse the complete source artifact before worker mutation or durable run
    // registration. Malformed JSON or an oversized file leaves no run at all.
    let identified_source = match input {
        RunInput::Events(_) => None,
        RunInput::Source(path) => Some(IdentifiedSourceTape::read(path)?),
    };
    let PreparedRun {
        executable,
        mut worker,
        worker_identity,
        scenario,
        scenario_digest,
        run_id,
        budgets,
        expectations,
        mut durable,
        crash,
    } = prepare_run(&options)?;

    // Source mode has stricter authority requirements than an event tape. Check
    // all pure manifest semantics and mode constraints after the scenario/run
    // identity exists, but before starting Janet, writing output, or publishing
    // init. The immutable run identity row may exist after rejection; no
    // execution prefix may.
    let identified_source = match identified_source {
        None => None,
        Some(source) => {
            if watermark.is_some() {
                return Err("identified sources use their explicit final ordinal, not --watermark"
                    .to_owned());
            }
            if !scenario.temporal_claims.is_empty() {
                return Err(
                    "identified source mode does not yet accept temporal claims: finalOrdinal proves cursor completeness but does not supply a logical-time watermark"
                        .to_owned(),
                );
            }
            if durable.is_none() {
                return Err("identified source mode requires a durable Judy ledger".to_owned());
            }
            let manifest = source.manifest(&run_id);
            manifest
                .validate()
                .map_err(|error| format!("invalid identified source manifest: {error}"))?;
            Some((source, manifest))
        }
    };

    worker.request(
        "start",
        "start_case",
        [("caseId", Value::String(case_id.to_owned())), ("seed", Value::String(seed.to_owned()))],
    )?;

    let mut decisions = DecisionValidator::new(&budgets, &expectations);
    let published = durable.as_mut().map(DurableRun::load).transpose()?.flatten();
    reject_unauthorized_fallback(published.as_ref())?;
    crash.require_recovery_publication(published.is_some())?;
    let (mut proof, acknowledged, recovered_final, recovered_decisions) =
        if let Some(recovery_checkpoint) = &published {
            let published = recovery_checkpoint.checkpoint();
            let recovered = restore_published(
                &mut worker,
                published,
                &scenario,
                case_id,
                seed,
                &mut decisions,
                crash,
            )?;
            let recovered_decisions = published.checkpoint().replay().cursor();
            (recovered.proof, recovered.acknowledged, recovered.final_decision, recovered_decisions)
        } else {
            let init_input = ScenarioDispatch::Init { scenario: Box::new(scenario.clone()) };
            let init_value =
                worker.request("init", "dispatch", [("input", encode_dispatch(&init_input)?)])?;
            let init = decisions.decode(init_value, None, None, false, false)?;
            let mut proof = ProofRecorder::new(&run_id, &budgets);
            proof.record(0, init_input, init)?;
            publish_current(&mut durable, &mut worker, &proof, &scenario, case_id, seed)?;
            (proof, Vec::new(), None, 0)
        };

    // Init is source-independent, so its durable publication precedes source
    // registration. From registration onward, the store rejects every event
    // checkpoint that is not atomically paired with its cursor acknowledgement.
    let identified_source = match identified_source {
        None => None,
        Some((source, manifest)) => {
            let durable =
                durable.as_mut().ok_or("identified source mode requires a durable Judy ledger")?;
            let source_identity = durable.register_source(&manifest)?;
            Some((source, source_identity))
        }
    };

    // Presentation starts only after recovery selection and source registration
    // succeed. An authority conflict therefore cannot emit a plausible prefix.
    let stdout = io::stdout();
    let mut output = ScenarioOutput::new(stdout.lock(), output_format, verbose, report_path);
    output.begin(&scenario, case_id, seed);

    crash.require_final_publication(recovered_final.is_none())?;
    let (tape, source_summary) = match input {
        RunInput::Events(events_path) => (
            drive_event_tape(EventDrive {
                worker: &mut worker,
                events_path,
                budgets: &budgets,
                decisions: &mut decisions,
                proof: &mut proof,
                output: &mut output,
                acknowledged: &acknowledged,
                publish: |worker: &mut WorkerClient, proof: &ProofRecorder| {
                    publish_current(&mut durable, worker, proof, &scenario, case_id, seed)?;
                    crash.reach(CrashPoint::AfterEventCheckpointPublication);
                    Ok(())
                },
            })?,
            None,
        ),
        RunInput::Source(_) => {
            let (source, source_identity) = identified_source
                .as_ref()
                .ok_or("identified source parser did not retain its validated artifact")?;
            let durable =
                durable.as_mut().ok_or("identified source mode requires a durable Judy ledger")?;
            let result = drive_identified_source(
                SourceDrive {
                    executable: &executable,
                    worker_identity: &worker_identity,
                    worker: &mut worker,
                    scenario: &scenario,
                    case_id,
                    seed,
                    budgets: &budgets,
                    expectations: &expectations,
                    decisions: &mut decisions,
                    proof: &mut proof,
                    output: &mut output,
                    durable,
                    crash,
                    replace_worker_after,
                },
                source,
                source_identity.clone(),
                &acknowledged,
            )?;
            (result.tape, Some(result.summary))
        }
    };

    let final_logical_time = if let Some(watermark) = watermark {
        if watermark < tape.last_logical_time {
            return Err(format!(
                "watermark logical time {watermark} is earlier than the last supplied event at {}",
                tape.last_logical_time
            ));
        }
        if watermark > budgets.max_logical_time {
            return Err(format!(
                "watermark logical time {watermark} exceeds maxLogicalTime {}",
                budgets.max_logical_time
            ));
        }
        let already_recorded = published
            .as_ref()
            .and_then(|checkpoint| checkpoint.checkpoint().state().watermark_time)
            .is_some_and(|saved| saved == watermark);
        if !already_recorded && recovered_final.is_none() {
            let watermark_input = ScenarioDispatch::Watermark { logical_time: watermark };
            let decision_value = worker.request(
                "watermark",
                "dispatch",
                [("input", encode_dispatch(&watermark_input)?)],
            )?;
            let decision = decisions.decode(decision_value, None, None, false, false)?;
            proof.record(watermark, watermark_input, decision)?;
            publish_current(&mut durable, &mut worker, &proof, &scenario, case_id, seed)?;
        }
        watermark
    } else {
        tape.last_logical_time
    };

    let result = if let Some(result) = recovered_final {
        result
    } else {
        let finalize_input = ScenarioDispatch::Finalize { logical_time: final_logical_time };
        let result_value = worker.request(
            "finalize",
            "dispatch",
            [("input", encode_dispatch(&finalize_input)?)],
        )?;
        let result = decisions.decode(result_value, None, None, true, true)?;
        proof.record(final_logical_time, finalize_input, result.clone())?;
        publish_current(&mut durable, &mut worker, &proof, &scenario, case_id, seed)?;
        crash.reach(CrashPoint::AfterFinalCheckpointPublication);
        result
    };
    crash.reject_missed_publication_hook()?;

    // State equality is part of every terminal proof, including runs that did
    // not request durable storage. Read it before shutting down the only live
    // evaluator, then bind its digest into the human/machine proof summary.
    let final_state = worker.scenario_state("final-state", &scenario, case_id, seed)?;
    let recovery = recovery_summary(durable.as_ref(), published.as_ref(), recovered_decisions)?;
    verify_and_present(FinalRun {
        executable: &executable,
        worker,
        worker_identity,
        scenario: &scenario,
        scenario_digest,
        case_id,
        seed,
        recovery,
        durable,
        crash,
        output,
        proof,
        result,
        final_state,
        events_processed: tape.events_processed,
        source_summary,
    })
}

/// Stop before replay when selection found an ancestor but authority is corrupt.
fn reject_unauthorized_fallback(
    recovered: Option<&judy_store::RecoveryCheckpoint>,
) -> Result<(), String> {
    let Some(fallback) = recovered.filter(|checkpoint| checkpoint.used_fallback()) else {
        return Ok(());
    };
    // Selection is deliberately read-only. Silently rewinding the pointer
    // would erase evidence that newer acknowledged history was corrupt. Stop
    // before replay, tail acceptance, or output until an audited repair exists.
    Err(format!(
        "published Judy checkpoint {} failed integrity; verified fallback {} at depth {} is available, but automatic publication repair is not authorized (rejected: {})",
        fallback.publication_checkpoint_id(),
        fallback.checkpoint().checkpoint_id(),
        fallback.fallback_depth(),
        fallback.rejected_checkpoint_ids().join(", "),
    ))
}

/// Convert durable implementation facts into one truthful presentation state.
fn recovery_summary(
    durable: Option<&DurableRun>,
    published: Option<&judy_store::RecoveryCheckpoint>,
    recovered_decisions: u64,
) -> Result<RecoverySummary, String> {
    let Some(durable) = durable else {
        return Ok(RecoverySummary::Ephemeral);
    };
    let ledger_path = durable.ledger_path().display().to_string();
    let final_checkpoint_id = durable.current_checkpoint_id()?.to_owned();
    let checkpoints_published_this_invocation = durable.publications_this_invocation();
    Ok(match published {
        None => RecoverySummary::FreshDurable {
            ledger_path,
            final_checkpoint_id,
            checkpoints_published_this_invocation,
        },
        Some(published) => RecoverySummary::RecoveredDurable {
            ledger_path,
            recovered_checkpoint_id: published.checkpoint().checkpoint_id().to_owned(),
            recovered_decisions,
            publication_checkpoint_id: published.publication_checkpoint_id().to_owned(),
            fallback_depth: published.fallback_depth(),
            rejected_checkpoint_ids: published.rejected_checkpoint_ids().to_vec(),
            final_checkpoint_id,
            checkpoints_published_this_invocation,
        },
    })
}

/// Atomically publish the paired proof views and complete semantic state.
fn publish_current(
    durable: &mut Option<DurableRun>,
    worker: &mut WorkerClient,
    proof: &ProofRecorder,
    scenario: &GenericScenario,
    case_id: &str,
    seed: &str,
) -> Result<Option<String>, String> {
    let Some(durable) = durable else {
        return Ok(None);
    };
    let state = worker.scenario_state("checkpoint-state", scenario, case_id, seed)?;
    let state_digest = scenario_state_digest(&state)
        .map_err(|error| format!("could not derive checkpoint state identity: {error}"))?;
    let checkpoint = proof.checkpoint()?;
    durable.publish(&checkpoint, &state)?;
    Ok(Some(state_digest))
}

#[cfg(test)]
mod tests;
