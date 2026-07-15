//! Fresh-machine reconstruction from an acknowledged pure replay prefix.
//!
//! Recovery deliberately replays typed inputs instead of restoring a serialized
//! Janet heap. Checked-in source, an explicit case/seed, and the acknowledged
//! dispatch/decision prefix are authoritative. Heap bytes would be an opaque,
//! platform-bound cache and still could not prove which observations or effects
//! were durably acknowledged.
//!
//! This module has no effect executor. Replaying a decision can reproduce fault
//! proposal data, but nothing in [`Machine`] can authorize or perform it. A
//! durable supervisor remains responsible for tape anchoring and for consuming
//! recorded effect intent/outcome facts without calling an adapter during replay.

use judy_schema::{
    GenericScenario, REPLAY_SCHEMA_VERSION, ReplayEnvelope, ScenarioDecision, ScenarioDispatch,
    ScenarioState,
};

use crate::value_codec::janet_to_json;
use crate::{Machine, VmError};

impl Machine {
    /// Inspect complete semantic scenario state through one fixed Janet entry point.
    ///
    /// The returned value is strict-decoded and validated against the declaration
    /// and explicit case inputs. It excludes interpreter internals and carries no
    /// external-effect authority.
    ///
    /// # Errors
    ///
    /// Returns [`VmError::State`] if Janet returns a stale version, an unknown or
    /// missing field, a mismatched identity, an invalid counter, or state outside
    /// scenario budgets. Evaluation and value-codec failures retain their normal
    /// [`VmError`] variants.
    pub fn scenario_state(
        &mut self,
        scenario: &GenericScenario,
        case_id: &str,
        seed: &str,
    ) -> Result<ScenarioState, VmError> {
        scenario
            .validate()
            .map_err(|error| VmError::State(format!("scenario declaration is invalid: {error}")))?;
        // Call the fixed function directly. Sending an arbitrary dispatch merely
        // to inspect recovery state would expand the replayable policy protocol.
        let value = janet_to_json(self.eval_source("(judy/scenario-state)")?)?;
        let state: ScenarioState = serde_json::from_value(value)
            .map_err(|error| VmError::State(format!("state does not match schema 1: {error}")))?;
        state
            .validate(scenario, case_id, seed)
            .map_err(|error| VmError::State(format_validation(&error)))?;
        Ok(state)
    }

    /// Reconstruct a case from an acknowledged replay prefix.
    ///
    /// The prefix must begin with exactly one `scenario.init` and contain only
    /// subsequent events and, optionally, one final `scenario.finalize`. That
    /// terminal record is accepted only as the last record when `expected_state`
    /// is also finalized. Every envelope, logical time, typed decision, and
    /// canonical decision encoding is checked before the final semantic state is
    /// compared exactly with `expected_state`. The caller decides whether the
    /// validated case is resumable or is a terminal checkpoint awaiting output.
    ///
    /// Tape hash validation and external-head anchoring intentionally remain the
    /// durable supervisor's responsibility. Callers must pass only the complete
    /// acknowledged prefix of an already validated [`judy_schema::ReplayEnvelope`]
    /// tape. This method establishes deterministic reconstruction, not storage
    /// authenticity or external-effect outcome.
    ///
    /// Callers should dedicate a fresh worker to this operation and discard it
    /// on error. A mismatch can be discovered after a valid earlier record has
    /// already advanced the private candidate machine; no partial state is ever
    /// returned as an acknowledged recovery result.
    ///
    /// # Errors
    ///
    /// Returns [`VmError::Replay`] for malformed prefix structure, divergent
    /// decisions, or unequal terminal semantic state. Machine, codec, and state
    /// failures retain their more specific variants.
    pub fn restore_acknowledged_prefix(
        &mut self,
        case_id: &str,
        seed: &str,
        prefix: &[ReplayEnvelope],
        expected_state: &ScenarioState,
    ) -> Result<ScenarioState, VmError> {
        let first = prefix
            .first()
            .ok_or_else(|| VmError::Replay("acknowledged prefix is empty".to_owned()))?;
        let ScenarioDispatch::Init { scenario } = &first.dispatch else {
            return Err(VmError::Replay(
                "acknowledged prefix must begin with scenario.init".to_owned(),
            ));
        };
        let scenario = scenario.as_ref().clone();
        scenario.validate().map_err(|error| {
            VmError::Replay(format!("scenario declaration is invalid: {error}"))
        })?;
        expected_state.validate(&scenario, case_id, seed).map_err(|error| {
            VmError::Replay(format!("expected state is invalid: {}", format_validation(&error)))
        })?;
        validate_prefix(prefix, &scenario, expected_state)?;
        self.start_case(case_id, seed)?;
        for record in prefix {
            let expected_sequence = match &record.dispatch {
                ScenarioDispatch::Event { event } => Some(event.sequence),
                ScenarioDispatch::Init { .. }
                | ScenarioDispatch::Watermark { .. }
                | ScenarioDispatch::Finalize { .. } => None,
            };
            let dispatch = serde_json::to_value(&record.dispatch).map_err(|error| {
                VmError::Replay(format!("could not encode replay dispatch: {error}"))
            })?;
            let actual_value = self.dispatch(&dispatch)?;
            let actual: ScenarioDecision =
                serde_json::from_value(actual_value).map_err(|error| {
                    VmError::Replay(format!("replayed decision does not match schema 1: {error}"))
                })?;
            actual.validate(expected_sequence, &scenario.budgets).map_err(|error| {
                VmError::Replay(format!(
                    "replayed decision is invalid: {}",
                    format_validation(&error)
                ))
            })?;
            require_exact_decision(record, &actual)?;
        }

        let actual_state = self.scenario_state(&scenario, case_id, seed)?;
        if actual_state != *expected_state {
            return Err(VmError::Replay(
                "replayed semantic state differs from the acknowledged checkpoint".to_owned(),
            ));
        }
        Ok(actual_state)
    }
}

/// Validate prefix envelopes and bind the expected cursor before mutating a VM.
// One linear pass makes ordering, watermark closure, and terminal position
// visibly inseparable; splitting it would require a second cursor state type.
#[allow(clippy::too_many_lines)]
fn validate_prefix(
    prefix: &[ReplayEnvelope],
    scenario: &GenericScenario,
    expected_state: &ScenarioState,
) -> Result<(), VmError> {
    let run_id = prefix[0].run_id.as_str();
    if run_id.is_empty() {
        return Err(VmError::Replay("replay run identity is empty".to_owned()));
    }
    let mut previous_time = 0;
    let mut event_count = 0_u64;
    let mut last_sequence = None;
    let mut state_logical_time = 0;
    let mut watermark_time = None;
    let mut saw_finalize = false;
    for (index, record) in prefix.iter().enumerate() {
        if record.schema_version != REPLAY_SCHEMA_VERSION {
            return Err(VmError::Replay(format!(
                "replay record {index} schema version is not {REPLAY_SCHEMA_VERSION}"
            )));
        }
        let expected_tape_sequence = u64::try_from(index).map_err(|_| {
            VmError::Replay("acknowledged prefix is too large to address".to_owned())
        })?;
        if record.sequence != expected_tape_sequence {
            return Err(VmError::Replay(format!(
                "replay record {index} has a non-contiguous tape sequence"
            )));
        }
        if record.run_id != run_id {
            return Err(VmError::Replay(format!(
                "replay record {index} has a different run identity"
            )));
        }
        if record.logical_time < previous_time {
            return Err(VmError::Replay(format!("replay record {index} logical time regressed")));
        }
        previous_time = record.logical_time;
        match &record.dispatch {
            ScenarioDispatch::Init { .. } if index == 0 => {
                if record.logical_time != 0 {
                    return Err(VmError::Replay(
                        "scenario.init replay record must have logical time zero".to_owned(),
                    ));
                }
            }
            ScenarioDispatch::Init { .. } => {
                return Err(VmError::Replay(
                    "acknowledged prefix contains more than one scenario.init".to_owned(),
                ));
            }
            ScenarioDispatch::Event { event } => {
                event.validate(&scenario.budgets).map_err(|error| {
                    VmError::Replay(format!(
                        "replay event record {index} is invalid: {}",
                        format_validation(&error)
                    ))
                })?;
                if record.logical_time != event.logical_time {
                    return Err(VmError::Replay(format!(
                        "replay event record {index} logical time differs from its dispatch"
                    )));
                }
                if last_sequence.is_some_and(|last| event.sequence <= last) {
                    return Err(VmError::Replay(format!(
                        "replay event record {index} does not advance the event sequence"
                    )));
                }
                if watermark_time.is_some_and(|watermark| event.logical_time <= watermark) {
                    return Err(VmError::Replay(format!(
                        "replay event record {index} occurs inside an already closed watermark"
                    )));
                }
                event_count += 1;
                last_sequence = Some(event.sequence);
                state_logical_time = event.logical_time;
            }
            ScenarioDispatch::Watermark { logical_time } => {
                if record.logical_time != *logical_time {
                    return Err(VmError::Replay(format!(
                        "replay watermark record {index} logical time differs from its dispatch"
                    )));
                }
                if *logical_time > scenario.budgets.max_logical_time {
                    return Err(VmError::Replay(
                        "scenario.watermark logical time exceeds the scenario budget".to_owned(),
                    ));
                }
                watermark_time = Some(*logical_time);
                state_logical_time = *logical_time;
            }
            ScenarioDispatch::Finalize { logical_time } => {
                if index + 1 != prefix.len() {
                    return Err(VmError::Replay(
                        "scenario.finalize must be the final acknowledged record".to_owned(),
                    ));
                }
                if record.logical_time != *logical_time {
                    return Err(VmError::Replay(
                        "scenario.finalize replay time differs from its dispatch".to_owned(),
                    ));
                }
                if *logical_time > scenario.budgets.max_logical_time {
                    return Err(VmError::Replay(
                        "scenario.finalize logical time exceeds the scenario budget".to_owned(),
                    ));
                }
                state_logical_time = *logical_time;
                saw_finalize = true;
            }
        }
    }
    if expected_state.event_count != event_count
        || expected_state.last_sequence != last_sequence
        || expected_state.logical_time != state_logical_time
        || expected_state.watermark_time != watermark_time
        || expected_state.finalized != saw_finalize
    {
        return Err(VmError::Replay(
            "expected state cursor or finalization status does not match the acknowledged prefix"
                .to_owned(),
        ));
    }
    Ok(())
}

/// Compare both typed semantics and deterministic serialized representation.
fn require_exact_decision(
    record: &ReplayEnvelope,
    actual: &judy_schema::ScenarioDecision,
) -> Result<(), VmError> {
    if record.decision != *actual {
        return Err(VmError::Replay(format!(
            "replay decision {} differs structurally",
            record.sequence
        )));
    }
    let expected_bytes = serde_json::to_vec(&record.decision)
        .map_err(|error| VmError::Replay(format!("could not encode expected decision: {error}")))?;
    let actual_bytes = serde_json::to_vec(actual)
        .map_err(|error| VmError::Replay(format!("could not encode actual decision: {error}")))?;
    if expected_bytes != actual_bytes {
        return Err(VmError::Replay(format!(
            "replay decision {} differs byte-for-byte",
            record.sequence
        )));
    }
    Ok(())
}

/// Preserve every schema issue in one deterministic VM-boundary diagnostic.
fn format_validation(error: &judy_schema::ScenarioValidationError) -> String {
    let issues = error
        .issues
        .iter()
        .map(|issue| format!("{}: {}", issue.path, issue.message))
        .collect::<Vec<_>>()
        .join("; ");
    format!("{error}: {issues}")
}
