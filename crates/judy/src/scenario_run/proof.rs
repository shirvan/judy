//! Evidence/replay recording and independent fresh-worker verification.
//!
//! Recording preserves exact typed dispatch/decision pairs plus accepted event
//! and verdict evidence. Replay boots a separate worker with the same identity,
//! re-evaluates every dispatch, and compares both typed values and serialized
//! bytes. Replay never executes an external effect; standalone decisions contain
//! proposals only.

use std::path::Path;

use judy_core::{EvidenceTape, ReplayTape, RunCheckpoint, scenario_state_digest};
use judy_schema::{
    EvidenceKind, GenericScenario, ReplayEnvelope, ScenarioBudgets, ScenarioDecision,
    ScenarioDispatch, ScenarioState,
};
use serde_json::Value;

use super::events::MAX_EVENTS;
use super::worker::{WorkerClient, WorkerIdentity};

/// In-memory proof tapes for one finite standalone run.
#[derive(Debug)]
pub(super) struct ProofRecorder {
    evidence: EvidenceTape,
    replay: ReplayTape,
}

impl ProofRecorder {
    /// Derive tape bounds from the lesser of host and scenario event limits.
    pub(super) fn new(run_id: &str, budgets: &ScenarioBudgets) -> Self {
        let event_limit = budgets.max_events.min(MAX_EVENTS as u64);
        // A cursorable source may close at most one watermark per accepted
        // event interval. Each event or watermark has one accepted-input record
        // plus one decision record; init and finalize add the fixed tail.
        let evidence_limit = event_limit * 4 + 3;
        let replay_limit = event_limit * 2 + 2;
        Self {
            evidence: EvidenceTape::new(run_id, evidence_limit),
            replay: ReplayTape::new(run_id, replay_limit),
        }
    }

    /// Rebuild the mutable recorder from a fully validated durable checkpoint.
    ///
    /// The store revalidates the checkpoint before exposing it. Cloning here
    /// creates the next private candidate generation; it does not grant a
    /// deserialized tape permission to bypass [`RunCheckpoint::new`].
    pub(super) fn from_checkpoint(checkpoint: &RunCheckpoint) -> Self {
        Self { evidence: checkpoint.evidence().clone(), replay: checkpoint.replay().clone() }
    }

    /// Append all evidence for one already validated dispatch/decision pair.
    pub(super) fn record(
        &mut self,
        logical_time: u64,
        dispatch: ScenarioDispatch,
        decision: ScenarioDecision,
    ) -> Result<(), String> {
        // Evidence and replay are two views of one accepted reduction. Build
        // both views on private clones first so a late budget, time, or encoding
        // failure cannot advance only one tape. The durable store can then
        // publish the resulting checkpoint as one indivisible value.
        let mut next_evidence = self.evidence.clone();
        let mut next_replay = self.replay.clone();
        if let ScenarioDispatch::Event { event } = &dispatch {
            next_evidence
                .append(logical_time, EvidenceKind::EventAccepted { event: event.clone() })
                .map_err(|error| format!("could not record accepted event: {error}"))?;
        }
        if let ScenarioDispatch::Watermark { logical_time } = &dispatch {
            next_evidence
                .append(
                    *logical_time,
                    EvidenceKind::WatermarkAccepted { logical_time: *logical_time },
                )
                .map_err(|error| format!("could not record accepted watermark: {error}"))?;
        }
        next_evidence
            .append(logical_time, EvidenceKind::DecisionAccepted { decision: decision.clone() })
            .map_err(|error| format!("could not record accepted decision: {error}"))?;
        if let Some(verdict) = decision.verdict.clone() {
            next_evidence
                .append(logical_time, EvidenceKind::VerdictRendered { verdict })
                .map_err(|error| format!("could not record rendered verdict: {error}"))?;
        }
        next_replay
            .append(logical_time, dispatch, decision)
            .map_err(|error| format!("could not record replay pair: {error}"))?;

        // No operation below can fail: this is the in-memory commit point for
        // the paired proof views.
        self.evidence = next_evidence;
        self.replay = next_replay;
        Ok(())
    }

    /// Cross-check evidence and replay tapes under one run checkpoint.
    pub(super) fn finish(self) -> Result<RunCheckpoint, String> {
        RunCheckpoint::new(self.evidence, self.replay)
            .map_err(|error| format!("proof checkpoint failed integrity validation: {error}"))
    }

    /// Snapshot both proof views for one durable publication generation.
    ///
    /// The clone is intentional: the live recorder may continue only after the
    /// store has staged and published this independently validated pair.
    pub(super) fn checkpoint(&self) -> Result<RunCheckpoint, String> {
        RunCheckpoint::new(self.evidence.clone(), self.replay.clone())
            .map_err(|error| format!("proof checkpoint failed integrity validation: {error}"))
    }
}

/// Replay exact recorded inputs through a newly booted worker.
pub(super) fn verify_replay(
    executable: &Path,
    case_id: &str,
    seed: &str,
    expected_identity: &WorkerIdentity,
    replay: &ReplayTape,
    scenario: &GenericScenario,
    expected_state: &ScenarioState,
) -> Result<(), String> {
    replay
        .validate_integrity()
        .map_err(|error| format!("replay tape failed integrity validation: {error}"))?;
    let mut worker = WorkerClient::spawn(executable)?;
    let actual_identity = worker.identity("replay-identity")?;
    if actual_identity != *expected_identity {
        return Err("fresh replay worker identity differed from the recorded worker".to_owned());
    }
    worker.request(
        "replay-start",
        "start_case",
        [("caseId", Value::String(case_id.to_owned())), ("seed", Value::String(seed.to_owned()))],
    )?;
    for record in replay.records() {
        let value = worker.request(
            &format!("replay-{}", record.sequence),
            "dispatch",
            [("input", encode_dispatch(&record.dispatch)?)],
        )?;
        let actual: ScenarioDecision = serde_json::from_value(value)
            .map_err(|error| format!("replayed Janet decision is invalid: {error}"))?;
        require_exact_decision(record, &actual)?;
    }
    // Decision equality is necessary but insufficient: hidden occurrence,
    // budget, and sticky-failure state can affect the next decision. Require
    // the fresh replay worker to reproduce the complete terminal state too.
    let actual_state = worker.scenario_state("replay-state", scenario, case_id, seed)?;
    if actual_state != *expected_state {
        return Err("fresh replay worker semantic state differed from execution".to_owned());
    }
    let actual_digest = scenario_state_digest(&actual_state)
        .map_err(|error| format!("could not derive replayed state identity: {error}"))?;
    let expected_digest = scenario_state_digest(expected_state)
        .map_err(|error| format!("could not derive expected state identity: {error}"))?;
    if actual_digest != expected_digest {
        return Err("fresh replay worker semantic state digest differed from execution".to_owned());
    }
    worker.shutdown()
}

/// Require semantic and canonical-byte equality for one replayed decision.
pub(super) fn require_exact_decision(
    record: &ReplayEnvelope,
    actual: &ScenarioDecision,
) -> Result<(), String> {
    if record.decision != *actual {
        return Err(format!(
            "replay decision {} differed structurally from the recorded decision",
            record.sequence
        ));
    }
    let expected_bytes = serde_json::to_vec(&record.decision)
        .map_err(|error| format!("could not encode recorded replay decision: {error}"))?;
    let actual_bytes = serde_json::to_vec(actual)
        .map_err(|error| format!("could not encode replayed decision: {error}"))?;
    if expected_bytes != actual_bytes {
        return Err(format!(
            "replay decision {} differed byte-for-byte from the recorded decision",
            record.sequence
        ));
    }
    Ok(())
}

/// Encode a typed dispatch for the private worker without hand-built field names.
pub(super) fn encode_dispatch(dispatch: &ScenarioDispatch) -> Result<Value, String> {
    serde_json::to_value(dispatch).map_err(|error| format!("could not encode dispatch: {error}"))
}

#[cfg(test)]
mod tests {
    use judy_schema::{ObligationStatus, ObligationUpdate, ScenarioBudgets};
    use serde_json::json;

    use super::*;

    fn decision() -> ScenarioDecision {
        ScenarioDecision {
            schema_version: 1,
            event_sequence: None,
            model: json!({}),
            model_updates: Vec::new(),
            obligations: vec![ObligationUpdate {
                id: "complete".to_owned(),
                status: ObligationStatus::Pending,
                message: "not complete".to_owned(),
                counterexample: None,
            }],
            effects: Vec::new(),
            assertions: Vec::new(),
            verdict: None,
        }
    }

    #[test]
    fn replay_failure_does_not_advance_only_the_evidence_view() {
        let budgets = ScenarioBudgets { max_events: 1, ..ScenarioBudgets::default() };
        let mut recorder = ProofRecorder::new("transactional-proof", &budgets);
        let dispatch = ScenarioDispatch::Finalize { logical_time: 0 };

        // The replay limit permits one event and one watermark per event plus
        // init/finalize = four records.
        // Fill it while leaving spare evidence capacity, then make the late
        // replay append fail after the candidate evidence append succeeded.
        for _ in 0..4 {
            recorder
                .record(0, dispatch.clone(), decision())
                .expect("record within both limits must succeed");
        }
        let evidence_cursor = recorder.evidence.cursor();
        let replay_cursor = recorder.replay.cursor();
        let checkpoint_before =
            recorder.checkpoint().expect("the paired pre-failure views must form a checkpoint");

        let error = recorder
            .record(0, dispatch, decision())
            .expect_err("the full replay view must reject another pair");
        assert!(error.contains("maxReplayRecords"));
        assert_eq!(recorder.evidence.cursor(), evidence_cursor);
        assert_eq!(recorder.replay.cursor(), replay_cursor);
        assert_eq!(
            recorder.checkpoint().expect("a rejected record must leave the prior checkpoint valid"),
            checkpoint_before
        );
    }
}
