//! Fresh-worker reconstruction of one published durable checkpoint.
//!
//! `SQLite` selects and revalidates the acknowledged generation, but it does not
//! certify Janet semantics. This module dispatches that generation through the
//! same isolated worker used for normal execution, repeats host validation,
//! requires exact recorded decisions, and compares complete semantic state.
//! Only after this function succeeds may the runner accept a source tail.

use judy_core::scenario_state_digest;
use judy_schema::{GenericScenario, NormalizedEvent, ScenarioDecision, ScenarioDispatch};
use judy_store::PublishedCheckpoint;

use super::crash::{CrashPoint, CrashProbe};
use super::decision::DecisionValidator;
use super::proof::{ProofRecorder, encode_dispatch, require_exact_decision};
use super::worker::WorkerClient;

/// Reconstructed facts needed to continue or present a completed run.
#[derive(Debug)]
pub(super) struct RecoveredRun {
    pub(super) proof: ProofRecorder,
    pub(super) acknowledged: Vec<(NormalizedEvent, ScenarioDecision)>,
    pub(super) final_decision: Option<ScenarioDecision>,
}

/// Reproduce the publication on a fresh isolated worker and compare full state.
pub(super) fn restore_published(
    worker: &mut WorkerClient,
    published: &PublishedCheckpoint,
    scenario: &GenericScenario,
    case_id: &str,
    seed: &str,
    decisions: &mut DecisionValidator,
    crash: CrashProbe,
) -> Result<RecoveredRun, String> {
    let records = published.checkpoint().replay().records();
    if records.is_empty() {
        return Err("published checkpoint has no scenario.init record".to_owned());
    }

    let mut recovered_events = Vec::new();
    let mut final_decision = None;
    for (index, record) in records.iter().enumerate() {
        let (expected_sequence, event, finalizing, assertions_expected) = match &record.dispatch {
            ScenarioDispatch::Init { scenario: recorded } => {
                if index != 0 || recorded.as_ref() != scenario {
                    return Err(
                        "published checkpoint scenario.init differs from the registered run"
                            .to_owned(),
                    );
                }
                (None, None, false, false)
            }
            ScenarioDispatch::Event { event } => (Some(event.sequence), Some(event), false, true),
            ScenarioDispatch::Watermark { .. } => (None, None, false, false),
            ScenarioDispatch::Finalize { .. } => (None, None, true, true),
        };
        let value = worker.request(
            &format!("recover-{}", record.sequence),
            "dispatch",
            [("input", encode_dispatch(&record.dispatch)?)],
        )?;
        let actual =
            decisions.decode(value, expected_sequence, event, finalizing, assertions_expected)?;
        require_exact_decision(record, &actual)?;
        crash.reach(CrashPoint::DuringRecoveryReplay);

        match &record.dispatch {
            ScenarioDispatch::Init { .. } | ScenarioDispatch::Watermark { .. } => {}
            ScenarioDispatch::Event { event } => {
                // Presentation is delayed until the complete reconstructed
                // state matches. Exact decisions alone do not prove that hidden
                // counters and sticky failures recovered correctly.
                recovered_events.push((event.clone(), actual));
            }
            ScenarioDispatch::Finalize { .. } => {
                if index + 1 != records.len() {
                    return Err("published finalize record is not terminal".to_owned());
                }
                final_decision = Some(actual);
            }
        }
    }

    let actual_state = worker.scenario_state("recovery-state", scenario, case_id, seed)?;
    if actual_state != *published.state() {
        return Err("fresh-worker semantic state differs from the published checkpoint".to_owned());
    }
    let actual_digest = scenario_state_digest(&actual_state)
        .map_err(|error| format!("could not derive recovered state identity: {error}"))?;
    if actual_digest != published.state_digest() {
        return Err("fresh-worker semantic state digest differs from publication".to_owned());
    }

    Ok(RecoveredRun {
        proof: ProofRecorder::from_checkpoint(published.checkpoint()),
        acknowledged: recovered_events,
        final_decision,
    })
}
