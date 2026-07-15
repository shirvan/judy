//! Versioned semantic state used to prove fresh-machine recovery equivalence.
//!
//! This contract intentionally describes Judy's scenario semantics rather than
//! a Janet heap. Garbage-collector layout, the most recent input binding, and
//! interpreter internals are not correctness state. The reference model,
//! ordering cursor, sticky failures, and fault/budget counters are correctness
//! state because changing any of them can change a future decision.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::SCENARIO_SCHEMA_VERSION;
use super::declaration::GenericScenario;
use super::temporal::{TemporalClaimState, TemporalRule};
use super::validation::{ScenarioValidationError, issue, validate_value};

/// The first failure retained for one sticky invariant.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InvariantFailure {
    /// Event sequence at which the invariant first failed.
    pub sequence: u64,
    /// Exact human explanation copied from the invariant declaration.
    pub message: String,
}

/// Complete semantic state of one initialized scenario case.
///
/// The value is suitable for durable checkpoint metadata and exact equality
/// comparison after replaying an acknowledged prefix into a fresh machine. It
/// contains no claim that an external effect executed and grants no authority.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScenarioState {
    /// Must equal [`SCENARIO_SCHEMA_VERSION`].
    pub schema_version: u32,
    /// Explicit case identity supplied by the Rust supervisor.
    pub case_id: String,
    /// Explicit deterministic seed supplied by the Rust supervisor.
    pub seed: String,
    /// Installed scenario declaration identity.
    pub scenario_id: String,
    /// Complete current reference model.
    pub model: Value,
    /// Last accepted source-owned event sequence, or `None` before the first event.
    ///
    /// This cursor is strictly monotonic but need not be contiguous, so it is
    /// intentionally independent from [`Self::event_count`].
    pub last_sequence: Option<u64>,
    /// Last accepted explicit logical time.
    pub logical_time: u64,
    /// Greatest authoritative time closure, absent before the first watermark.
    pub watermark_time: Option<u64>,
    /// Whether finalization has made the case terminal.
    pub finalized: bool,
    /// Match count for every fault that has matched at least once.
    pub fault_occurrences: BTreeMap<String, u64>,
    /// First failure retained for every historically failed invariant.
    pub invariant_failures: BTreeMap<String, InvariantFailure>,
    /// Complete bounded automaton state for every temporal declaration.
    pub temporal_states: BTreeMap<String, TemporalClaimState>,
    /// Number of accepted events.
    pub event_count: u64,
    /// Number of effect proposals emitted; never an execution count.
    pub effect_count: u64,
}

impl ScenarioState {
    /// Validate semantic state against the declaration and explicit case inputs.
    ///
    /// # Errors
    ///
    /// Returns every independently discoverable identity, budget, cursor,
    /// declaration, and counter inconsistency. Passing validation establishes
    /// internal semantic consistency only; it does not establish tape integrity
    /// or prove that any external observation or effect is true.
    // Keeping the complete state audit in declaration order makes it possible
    // to compare each durable field with its authority without hidden passes.
    #[allow(clippy::too_many_lines)]
    pub fn validate(
        &self,
        scenario: &GenericScenario,
        expected_case_id: &str,
        expected_seed: &str,
    ) -> Result<(), ScenarioValidationError> {
        let mut issues = Vec::new();
        if self.schema_version != SCENARIO_SCHEMA_VERSION {
            issue(&mut issues, "$.schemaVersion", "must equal 1");
        }
        if self.case_id != expected_case_id {
            issue(&mut issues, "$.caseId", "does not match the restored case identity");
        }
        if self.seed != expected_seed {
            issue(&mut issues, "$.seed", "does not match the restored deterministic seed");
        }
        if self.scenario_id != scenario.id {
            issue(&mut issues, "$.scenarioId", "does not match the scenario declaration");
        }
        if !self.model.is_object() {
            issue(&mut issues, "$.model", "must be an object");
        }
        validate_value(&mut issues, "$.model", &self.model, scenario.budgets.max_model_nodes);

        if self.event_count > scenario.budgets.max_events {
            issue(&mut issues, "$.eventCount", "exceeds scenario event budget");
        }
        if self.logical_time > scenario.budgets.max_logical_time {
            issue(&mut issues, "$.logicalTime", "exceeds scenario logical-time budget");
        }
        if self.watermark_time.is_some_and(|watermark| watermark > self.logical_time) {
            issue(&mut issues, "$.watermarkTime", "must not exceed current logical time");
        }
        if (self.event_count == 0) != self.last_sequence.is_none() {
            issue(
                &mut issues,
                "$.lastSequence",
                "must be absent exactly when no event has been accepted",
            );
        }
        if self.effect_count > u64::from(scenario.budgets.max_effects) {
            issue(&mut issues, "$.effectCount", "exceeds scenario effect budget");
        }

        let declared_faults = scenario
            .faults
            .iter()
            .map(|fault| (fault.id.as_str(), fault))
            .collect::<BTreeMap<_, _>>();
        for (id, count) in &self.fault_occurrences {
            if !declared_faults.contains_key(id.as_str()) {
                issue(&mut issues, format!("$.faultOccurrences.{id}"), "is not a declared fault");
            }
            if *count == 0 || *count > self.event_count {
                issue(
                    &mut issues,
                    format!("$.faultOccurrences.{id}"),
                    "must be between one and the accepted event count",
                );
            }
        }
        let expected_effect_count = scenario
            .faults
            .iter()
            .filter(|fault| {
                self.fault_occurrences
                    .get(&fault.id)
                    .is_some_and(|count| *count >= u64::from(fault.occurrence))
            })
            .count();
        let effect_count_matches = usize::try_from(self.effect_count)
            .is_ok_and(|effect_count| effect_count == expected_effect_count);
        if !effect_count_matches {
            issue(
                &mut issues,
                "$.effectCount",
                "does not match the declared fault occurrences that have fired",
            );
        }

        let declared_invariants = scenario
            .invariants
            .iter()
            .map(|invariant| (invariant.id.as_str(), invariant.message.as_str()))
            .collect::<BTreeMap<_, _>>();
        for (id, failure) in &self.invariant_failures {
            let Some(message) = declared_invariants.get(id.as_str()) else {
                issue(
                    &mut issues,
                    format!("$.invariantFailures.{id}"),
                    "is not a declared invariant",
                );
                continue;
            };
            if failure.message != *message {
                issue(
                    &mut issues,
                    format!("$.invariantFailures.{id}.message"),
                    "does not match the invariant declaration",
                );
            }
            if self.last_sequence.is_none_or(|last| failure.sequence > last) {
                issue(
                    &mut issues,
                    format!("$.invariantFailures.{id}.sequence"),
                    "is later than the accepted event cursor",
                );
            }
        }

        let declared_temporal = scenario
            .temporal_claims
            .iter()
            .map(|claim| (claim.id.as_str(), claim))
            .collect::<BTreeMap<_, _>>();
        if self.temporal_states.len() != declared_temporal.len() {
            issue(
                &mut issues,
                "$.temporalStates",
                "must contain exactly one state for every temporal declaration",
            );
        }
        for (id, state) in &self.temporal_states {
            let Some(claim) = declared_temporal.get(id.as_str()) else {
                issue(
                    &mut issues,
                    format!("$.temporalStates.{id}"),
                    "is not a declared temporal claim",
                );
                continue;
            };
            let duration_based = matches!(
                claim.rule,
                TemporalRule::Eventually { .. } | TemporalRule::Quiescent { .. }
            );
            let inactive_vacuous_success = self.finalized
                && state.status == super::ObligationStatus::Satisfied
                && matches!(
                    claim.rule,
                    TemporalRule::Eventually { after: Some(_), .. }
                        | TemporalRule::Quiescent { .. }
                );
            if state.activated_at.is_none()
                && state.status != super::ObligationStatus::Pending
                && !inactive_vacuous_success
            {
                issue(
                    &mut issues,
                    format!("$.temporalStates.{id}.status"),
                    "an inactive one-shot claim must remain pending",
                );
            }
            if duration_based != state.deadline.is_some() && state.activated_at.is_some() {
                issue(
                    &mut issues,
                    format!("$.temporalStates.{id}.deadline"),
                    "does not match the temporal operator and activation state",
                );
            }
            let declared_duration = match &claim.rule {
                TemporalRule::Eventually { within, .. } => Some(*within),
                TemporalRule::Quiescent { duration, .. } => Some(*duration),
                TemporalRule::Always { .. } | TemporalRule::Precedes { .. } => None,
            };
            if let (Some(activated), Some(duration), Some(deadline)) =
                (&state.activated_at, declared_duration, state.deadline)
                && activated.logical_time.checked_add(duration) != Some(deadline)
            {
                issue(
                    &mut issues,
                    format!("$.temporalStates.{id}.deadline"),
                    "does not equal activation time plus the declared duration",
                );
            }
            if state.status == super::ObligationStatus::Violated && state.counterexample.is_none() {
                issue(
                    &mut issues,
                    format!("$.temporalStates.{id}.counterexample"),
                    "is required for a violated temporal claim",
                );
            }
            if state.status != super::ObligationStatus::Violated && state.counterexample.is_some() {
                issue(
                    &mut issues,
                    format!("$.temporalStates.{id}.counterexample"),
                    "is allowed only for a violated temporal claim",
                );
            }
            if let Some(counterexample) = &state.counterexample {
                let cause_matches = matches!(
                    (&claim.rule, counterexample.cause),
                    (TemporalRule::Always { .. }, super::CounterexampleCause::PredicateFalse)
                        | (
                            TemporalRule::Eventually { .. },
                            super::CounterexampleCause::DeadlineExpired
                        )
                        | (
                            TemporalRule::Precedes { .. },
                            super::CounterexampleCause::MissingPredecessor
                        )
                        | (
                            TemporalRule::Quiescent { .. },
                            super::CounterexampleCause::ForbiddenEvent
                        )
                );
                if !cause_matches {
                    issue(
                        &mut issues,
                        format!("$.temporalStates.{id}.counterexample.cause"),
                        "does not match the declared temporal operator",
                    );
                }
                if counterexample.start.logical_time > counterexample.end.logical_time
                    || counterexample.end.logical_time > self.logical_time
                {
                    issue(
                        &mut issues,
                        format!("$.temporalStates.{id}.counterexample"),
                        "interval is outside current semantic time",
                    );
                }
            }
            if state.latest_before.is_some() && !matches!(claim.rule, TemporalRule::Precedes { .. })
            {
                issue(
                    &mut issues,
                    format!("$.temporalStates.{id}.latestBefore"),
                    "is allowed only for a precedes claim",
                );
            }
            if state
                .activated_at
                .as_ref()
                .is_some_and(|point| point.logical_time > self.logical_time)
                || state
                    .latest_before
                    .as_ref()
                    .is_some_and(|point| point.logical_time > self.logical_time)
            {
                issue(
                    &mut issues,
                    format!("$.temporalStates.{id}"),
                    "contains a trace point later than current logical time",
                );
            }
        }

        if issues.is_empty() { Ok(()) } else { Err(ScenarioValidationError { issues }) }
    }
}
