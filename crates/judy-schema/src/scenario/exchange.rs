//! Typed event, dispatch, and decision values crossing the Rust/Janet boundary.
//!
//! Rust owns input parsing, source ordering, budgets, and final authorization.
//! Janet receives one closed dispatch at a time and returns a proposal-only
//! decision. These contracts preserve that authority split: deserialization
//! rejects invented fields, and host validation binds each decision to the
//! expected event cursor before it can enter evidence or replay tapes.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::SCENARIO_SCHEMA_VERSION;
use super::declaration::{GenericScenario, ProposedEffect, ScenarioBudgets};
use super::validation::{
    ScenarioValidationError, identifier, issue, nonempty_text, unique_id, validate_path,
    validate_value,
};

/// One normalized event supplied by Judy's local emulator, a SUT adapter, or a manual tape.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NormalizedEvent {
    /// Must equal [`SCENARIO_SCHEMA_VERSION`].
    pub schema_version: u32,
    /// Source-owned monotonic ordering key.
    pub sequence: u64,
    /// Explicit deterministic time used by scenario policy.
    pub logical_time: u64,
    /// Stable evidence-source identity.
    pub source: String,
    /// Stable logical resource or workflow identity.
    pub subject: String,
    /// Semantic event name.
    pub name: String,
    /// Optional operation boundary such as `afterCommit`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    /// Optional one-based operation attempt.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attempt: Option<u32>,
    /// Event-specific bounded facts.
    pub data: BTreeMap<String, Value>,
}

impl NormalizedEvent {
    /// Validate a standalone event independently of a case cursor.
    ///
    /// # Errors
    ///
    /// Returns all structural validation issues. Case-level monotonic sequence
    /// and time checks remain the runner's responsibility because they require
    /// the previously accepted source cursor.
    pub fn validate(&self, budgets: &ScenarioBudgets) -> Result<(), ScenarioValidationError> {
        let mut issues = Vec::new();
        if self.schema_version != SCENARIO_SCHEMA_VERSION {
            issue(&mut issues, "$.schemaVersion", "must equal 1");
        }
        for (name, value) in [
            ("source", self.source.as_str()),
            ("subject", self.subject.as_str()),
            ("name", self.name.as_str()),
        ] {
            identifier(&mut issues, &format!("$.{name}"), value);
        }
        if let Some(phase) = self.phase.as_deref() {
            identifier(&mut issues, "$.phase", phase);
        }
        if self.attempt == Some(0) {
            issue(&mut issues, "$.attempt", "must be one-based when present");
        }
        if self.logical_time > budgets.max_logical_time {
            issue(&mut issues, "$.logicalTime", "exceeds scenario budget");
        }
        validate_value(
            &mut issues,
            "$.data",
            &Value::Object(self.data.clone().into_iter().collect()),
            budgets.max_model_nodes,
        );
        if issues.is_empty() { Ok(()) } else { Err(ScenarioValidationError { issues }) }
    }
}

/// Fixed requests accepted by the checked-in Janet scenario machine.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", deny_unknown_fields)]
pub enum ScenarioDispatch {
    /// Install one validated declaration into a fresh started case.
    #[serde(rename = "scenario.init")]
    Init {
        /// Boxed to keep the dispatch enum small; serde's wire shape is unchanged.
        scenario: Box<GenericScenario>,
    },
    /// Apply one ordered normalized event transactionally.
    #[serde(rename = "scenario.event")]
    Event {
        /// Exact event accepted by the Rust host.
        event: NormalizedEvent,
    },
    /// Close an authoritative logical-time prefix without inventing an event.
    #[serde(rename = "scenario.watermark", rename_all = "camelCase")]
    Watermark {
        /// No later accepted observation may have logical time at or below this value.
        logical_time: u64,
    },
    /// Evaluate completion and sticky invariants without a current event.
    #[serde(rename = "scenario.finalize", rename_all = "camelCase")]
    Finalize {
        /// Final explicit logical time, which cannot move backwards.
        logical_time: u64,
    },
}

/// One typed decision returned by Janet for host validation.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScenarioDecision {
    /// Must equal [`SCENARIO_SCHEMA_VERSION`].
    pub schema_version: u32,
    /// Triggering sequence for event decisions; absent for init and finalize.
    pub event_sequence: Option<u64>,
    /// Complete post-decision reference-model snapshot.
    pub model: Value,
    /// Ordered mutations Janet reports for human explanation.
    pub model_updates: Vec<ModelUpdate>,
    /// Completion or future temporal-obligation states.
    pub obligations: Vec<ObligationUpdate>,
    /// Fault effect proposals; none are authorized by this value.
    pub effects: Vec<EffectProposal>,
    /// Invariant results for this decision.
    pub assertions: Vec<AssertionResult>,
    /// Non-authoritative final proposal, present only after finalization.
    pub verdict: Option<VerdictProposal>,
}

impl ScenarioDecision {
    /// Validate one Janet decision against the host cursor and execution budgets.
    ///
    /// # Errors
    ///
    /// Rejects malformed model updates, excess effects, duplicate result IDs,
    /// unsafe model values, and a decision attached to the wrong event.
    pub fn validate(
        &self,
        expected_sequence: Option<u64>,
        budgets: &ScenarioBudgets,
    ) -> Result<(), ScenarioValidationError> {
        let mut issues = Vec::new();
        if self.schema_version != SCENARIO_SCHEMA_VERSION {
            issue(&mut issues, "$.schemaVersion", "must equal 1");
        }
        if self.event_sequence != expected_sequence {
            issue(
                &mut issues,
                "$.eventSequence",
                format!("must equal host cursor {expected_sequence:?}"),
            );
        }
        if !self.model.is_object() {
            issue(&mut issues, "$.model", "must be an object");
        }
        validate_value(&mut issues, "$.model", &self.model, budgets.max_model_nodes);
        if self.effects.len() > budgets.max_effects as usize {
            issue(&mut issues, "$.effects", "exceeds scenario effect budget");
        }
        for (index, update) in self.model_updates.iter().enumerate() {
            let path = match update {
                ModelUpdate::Set { path, .. }
                | ModelUpdate::Copy { path, .. }
                | ModelUpdate::Increment { path, .. }
                | ModelUpdate::Remove { path } => path,
            };
            validate_path(&mut issues, &format!("$.modelUpdates[{index}].path"), path);
        }

        // Obligations and assertions share one result-ID namespace so a host
        // cannot accidentally join one declaration to two returned statuses.
        let mut identities = BTreeSet::new();
        for (index, obligation) in self.obligations.iter().enumerate() {
            identifier(&mut issues, &format!("$.obligations[{index}].id"), &obligation.id);
            unique_id(
                &mut issues,
                &format!("$.obligations[{index}].id"),
                &obligation.id,
                &mut identities,
            );
            if let Some(counterexample) = &obligation.counterexample {
                if counterexample.start.logical_time > counterexample.end.logical_time {
                    issue(
                        &mut issues,
                        format!("$.obligations[{index}].counterexample"),
                        "counterexample interval must not regress",
                    );
                }
                if counterexample.end.logical_time > budgets.max_logical_time {
                    issue(
                        &mut issues,
                        format!("$.obligations[{index}].counterexample.end.logicalTime"),
                        "exceeds scenario budget",
                    );
                }
            }
        }
        for (index, effect) in self.effects.iter().enumerate() {
            identifier(&mut issues, &format!("$.effects[{index}].faultId"), &effect.fault_id);
            effect.effect.validate(&mut issues, &format!("$.effects[{index}].effect"));
        }
        for (index, assertion) in self.assertions.iter().enumerate() {
            identifier(&mut issues, &format!("$.assertions[{index}].id"), &assertion.id);
            unique_id(
                &mut issues,
                &format!("$.assertions[{index}].id"),
                &assertion.id,
                &mut identities,
            );
        }
        if let Some(verdict) = &self.verdict {
            nonempty_text(&mut issues, "$.verdict.reason", &verdict.reason);
        }
        if issues.is_empty() { Ok(()) } else { Err(ScenarioValidationError { issues }) }
    }
}

/// A state change reported after Janet has applied it successfully.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub enum ModelUpdate {
    /// A `set` action replaced a value.
    Set {
        /// Updated model path.
        path: Vec<String>,
        /// Complete new value.
        value: Value,
    },
    /// A `copy` action copied a resolved value.
    Copy {
        /// Updated model path.
        path: Vec<String>,
        /// Complete copied value.
        value: Value,
    },
    /// An `increment` action produced a new integer.
    Increment {
        /// Updated model path.
        path: Vec<String>,
        /// Complete new integer value.
        value: Value,
    },
    /// A `remove` action removed a member.
    Remove {
        /// Removed model path.
        path: Vec<String>,
    },
}

/// State of a completion or future temporal obligation.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ObligationUpdate {
    /// Stable declaration identity.
    pub id: String,
    /// Current obligation state.
    pub status: ObligationStatus,
    /// Human explanation copied from the declaration.
    pub message: String,
    /// Bounded first failure for a temporal obligation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counterexample: Option<super::temporal::TemporalCounterexample>,
}

/// Current state of a completion or temporal obligation.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ObligationStatus {
    /// More evidence or finalization is required.
    Pending,
    /// The declared requirement has been met.
    Satisfied,
    /// Finalization established that the requirement was not met.
    Violated,
}

/// Opaque effect data paired with the fault declaration that proposed it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EffectProposal {
    /// Stable fault declaration identity.
    pub fault_id: String,
    /// Exact bounded effect proposal.
    pub effect: ProposedEffect,
}

/// Result of evaluating one invariant.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AssertionResult {
    /// Stable invariant declaration identity.
    pub id: String,
    /// Whether the predicate passed for this evaluation.
    pub passed: bool,
    /// Human explanation copied from the declaration.
    pub message: String,
}

/// Non-authoritative final verdict returned by Janet for Rust validation.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VerdictProposal {
    /// Proposed outcome based on Janet-owned policy.
    pub status: ProposedVerdictStatus,
    /// Bounded human reason for the proposal.
    pub reason: String,
}

/// Janet's proposed final status; Rust owns the authoritative host outcome.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ProposedVerdictStatus {
    /// Completion and sticky invariants passed.
    Pass,
    /// Completion or at least one sticky invariant failed.
    Fail,
    /// Required logical-time evidence did not close every temporal horizon.
    Inconclusive,
}
