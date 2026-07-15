//! Declarative scenario contract accepted from checked-in Janet source.
//!
//! A declaration describes bounded pure policy: its reference model, event
//! matchers, ordered transitions, executable claims, and possible fault
//! proposals. It grants no effect authority. Rust validates the whole value
//! before dispatch; Janet later evaluates only this closed vocabulary.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ValidationIssue;

use super::SCENARIO_SCHEMA_VERSION;
use super::exchange::NormalizedEvent;
use super::expression::{AssertionSpec, ModelAction};
use super::temporal::TemporalClaim;
use super::validation::{
    ScenarioValidationError, bounded_len, identifier, issue, unique_id, validate_value,
};

// Presentation text is evidence-adjacent input: it is printed for a human, but
// never participates in deciding whether a run passes. Fixed small limits stop
// prose from burying executable checks or becoming an unbounded output channel.
pub(super) const MAX_PRESENTATION_TITLE_BYTES: usize = 120;
pub(super) const MAX_PRESENTATION_PURPOSE_BYTES: usize = 800;
pub(super) const MAX_PRESENTATION_ITEM_BYTES: usize = 300;
pub(super) const MAX_PRESENTATION_ITEMS: usize = 12;

/// A provider-neutral declarative scenario interpreted by checked-in Janet.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GenericScenario {
    /// Must equal [`SCENARIO_SCHEMA_VERSION`].
    pub schema_version: u32,
    /// Stable scenario identity.
    pub id: String,
    /// Bounded human explanation of the test's scope and setup.
    ///
    /// Presentation may explain the test, but only `invariants` and
    /// `completion` define what must pass.
    pub presentation: ScenarioPresentation,
    /// Hard limits enforced independently by Rust and Janet.
    pub budgets: ScenarioBudgets,
    /// Initial pure reference model. The root must be an object.
    pub initial_model: Value,
    /// Ordered transitions evaluated for every matching event.
    pub transitions: Vec<Transition>,
    /// Safety predicates evaluated after every event.
    pub invariants: Vec<AssertionSpec>,
    /// Predicate that must hold when the case is finalized.
    pub completion: AssertionSpec,
    /// Bounded logical-time claims evaluated by deterministic automata.
    pub temporal_claims: Vec<TemporalClaim>,
    /// Semantic matchers that may propose effects to the Rust host.
    pub faults: Vec<ScenarioFault>,
}

impl GenericScenario {
    /// Validate bounds, identifiers, expressions, paths, and cross-field rules.
    ///
    /// # Errors
    ///
    /// Returns every independently discoverable validation issue. A successful
    /// return establishes structural safety, not that the scenario will pass or
    /// that a proposed effect is authorized.
    pub fn validate(&self) -> Result<(), ScenarioValidationError> {
        let mut issues = Vec::new();
        if self.schema_version != SCENARIO_SCHEMA_VERSION {
            issue(&mut issues, "$.schemaVersion", "must equal 1");
        }
        identifier(&mut issues, "$.id", &self.id);
        self.presentation.validate(&mut issues);
        self.budgets.validate(&mut issues);
        if !self.initial_model.is_object() {
            issue(&mut issues, "$.initialModel", "must be an object");
        }
        validate_value(
            &mut issues,
            "$.initialModel",
            &self.initial_model,
            self.budgets.max_model_nodes,
        );
        bounded_len(
            &mut issues,
            "$.transitions",
            self.transitions.len(),
            self.budgets.max_transitions,
        );
        bounded_len(
            &mut issues,
            "$.invariants",
            self.invariants.len(),
            self.budgets.max_invariants,
        );
        bounded_len(&mut issues, "$.faults", self.faults.len(), self.budgets.max_faults);
        bounded_len(
            &mut issues,
            "$.temporalClaims",
            self.temporal_claims.len(),
            self.budgets.max_temporal_claims,
        );

        // One namespace avoids ambiguous result correlation across otherwise
        // different rule kinds.
        let mut ids = BTreeSet::new();
        for (index, transition) in self.transitions.iter().enumerate() {
            let path = format!("$.transitions[{index}]");
            transition.validate(&mut issues, &path, self.budgets.max_actions_per_transition);
            unique_id(&mut issues, &format!("{path}.id"), &transition.id, &mut ids);
        }
        for (index, invariant) in self.invariants.iter().enumerate() {
            let path = format!("$.invariants[{index}]");
            invariant.validate(&mut issues, &path, true);
            unique_id(&mut issues, &format!("{path}.id"), &invariant.id, &mut ids);
        }
        self.completion.validate(&mut issues, "$.completion", false);
        unique_id(&mut issues, "$.completion.id", &self.completion.id, &mut ids);
        for (index, claim) in self.temporal_claims.iter().enumerate() {
            let path = format!("$.temporalClaims[{index}]");
            claim.validate(&mut issues, &path);
            let duration = match &claim.rule {
                super::temporal::TemporalRule::Eventually { within, .. } => Some(*within),
                super::temporal::TemporalRule::Quiescent { duration, .. } => Some(*duration),
                super::temporal::TemporalRule::Always { .. }
                | super::temporal::TemporalRule::Precedes { .. } => None,
            };
            if duration.is_some_and(|value| value > self.budgets.max_logical_time) {
                issue(
                    &mut issues,
                    format!("{path}.rule"),
                    "duration exceeds the scenario logical-time budget",
                );
            }
            unique_id(&mut issues, &format!("{path}.id"), &claim.id, &mut ids);
        }
        for (index, fault) in self.faults.iter().enumerate() {
            let path = format!("$.faults[{index}]");
            fault.validate(&mut issues, &path);
            unique_id(&mut issues, &format!("{path}.id"), &fault.id, &mut ids);
        }

        if issues.is_empty() { Ok(()) } else { Err(ScenarioValidationError { issues }) }
    }
}

/// Human-authored context printed before the executable scenario result.
///
/// `limitations` is required and non-empty so examples cannot imply stronger
/// coverage than they provide. Pass criteria deliberately do not live here;
/// renderers derive them from executable invariant and completion declarations.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScenarioPresentation {
    /// Short name suitable for a terminal heading.
    pub title: String,
    /// One bounded paragraph explaining why this scenario exists.
    pub purpose: String,
    /// Preconditions and supplied observations, in reading order.
    pub given: Vec<String>,
    /// Stimuli or modeled actions, in reading order.
    pub when: Vec<String>,
    /// Honest boundaries on what this scenario can establish.
    pub limitations: Vec<String>,
}

impl ScenarioPresentation {
    /// Validate presentation independently of execution semantics.
    ///
    /// These limits are fixed rather than scenario-tunable: budgets govern
    /// computation, while presentation is a small public-output contract.
    fn validate(&self, issues: &mut Vec<ValidationIssue>) {
        presentation_text(
            issues,
            "$.presentation.title",
            &self.title,
            MAX_PRESENTATION_TITLE_BYTES,
        );
        presentation_text(
            issues,
            "$.presentation.purpose",
            &self.purpose,
            MAX_PRESENTATION_PURPOSE_BYTES,
        );
        presentation_list(issues, "$.presentation.given", &self.given);
        presentation_list(issues, "$.presentation.when", &self.when);
        presentation_list(issues, "$.presentation.limitations", &self.limitations);
    }
}

/// Independent execution limits for one standalone scenario.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScenarioBudgets {
    /// Maximum normalized events accepted in one case.
    pub max_events: u64,
    /// Maximum declared transition rules.
    pub max_transitions: u32,
    /// Maximum actions in one transition.
    pub max_actions_per_transition: u32,
    /// Maximum invariant predicates.
    pub max_invariants: u32,
    /// Maximum temporal automata retained for one case.
    pub max_temporal_claims: u32,
    /// Maximum fault matchers.
    pub max_faults: u32,
    /// Maximum effect proposals in one case.
    pub max_effects: u32,
    /// Maximum aggregate nodes in the initial or current model.
    pub max_model_nodes: u64,
    /// Maximum logical time accepted by the scenario.
    pub max_logical_time: u64,
}

impl Default for ScenarioBudgets {
    fn default() -> Self {
        Self {
            max_events: 10_000,
            max_transitions: 1_000,
            max_actions_per_transition: 100,
            max_invariants: 1_000,
            max_temporal_claims: 1_000,
            max_faults: 100,
            max_effects: 100,
            max_model_nodes: 100_000,
            max_logical_time: 100_000,
        }
    }
}

impl ScenarioBudgets {
    /// Reject zero limits, which would create misleading unusable declarations.
    fn validate(&self, issues: &mut Vec<ValidationIssue>) {
        for (name, value) in [
            ("maxEvents", self.max_events),
            ("maxTransitions", u64::from(self.max_transitions)),
            ("maxActionsPerTransition", u64::from(self.max_actions_per_transition)),
            ("maxInvariants", u64::from(self.max_invariants)),
            ("maxTemporalClaims", u64::from(self.max_temporal_claims)),
            ("maxFaults", u64::from(self.max_faults)),
            ("maxEffects", u64::from(self.max_effects)),
            ("maxModelNodes", self.max_model_nodes),
            ("maxLogicalTime", self.max_logical_time),
        ] {
            if value == 0 {
                issue(issues, format!("$.budgets.{name}"), "must be greater than zero");
            }
        }
    }
}

/// One event-triggered pure model transition.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Transition {
    /// Stable rule identity.
    pub id: String,
    /// Event constraints.
    pub matcher: EventMatcher,
    /// Ordered state changes.
    pub actions: Vec<ModelAction>,
}

impl Transition {
    /// Validate the matcher and every ordered action against its local budget.
    fn validate(&self, issues: &mut Vec<ValidationIssue>, base: &str, max_actions: u32) {
        identifier(issues, &format!("{base}.id"), &self.id);
        self.matcher.validate(issues, &format!("{base}.matcher"));
        if self.actions.is_empty() {
            issue(issues, format!("{base}.actions"), "must not be empty");
        }
        bounded_len(issues, &format!("{base}.actions"), self.actions.len(), max_actions);
        for (index, action) in self.actions.iter().enumerate() {
            action.validate(issues, &format!("{base}.actions[{index}]"));
        }
    }
}

/// Provider-neutral selector for a normalized semantic event.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EventMatcher {
    /// Required semantic event name.
    pub name: String,
    /// Optional evidence-source identity.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Optional logical subject identity.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    /// Optional semantic operation phase.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    /// Optional one-based operation attempt.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attempt: Option<u32>,
    /// Required recursive subset of event data.
    #[serde(default)]
    pub data_equals: BTreeMap<String, Value>,
}

impl EventMatcher {
    /// Compare this declared selector with one validated normalized event.
    ///
    /// `dataEquals` is recursive object-subset equality, matching Janet's pure
    /// policy helper exactly: undeclared observation fields are irrelevant,
    /// while every declared nested field remains an exact dependency.
    #[must_use]
    pub fn matches(&self, event: &NormalizedEvent) -> bool {
        self.name == event.name
            && self.source.as_ref().is_none_or(|value| value == &event.source)
            && self.subject.as_ref().is_none_or(|value| value == &event.subject)
            && self.phase.as_ref().is_none_or(|value| event.phase.as_ref() == Some(value))
            && self.attempt.is_none_or(|value| event.attempt == Some(value))
            && self.data_equals.iter().all(|(key, expected)| {
                event.data.get(key).is_some_and(|actual| value_is_subset(expected, actual))
            })
    }

    /// Validate matcher identities and one-based attempt semantics.
    pub(super) fn validate(&self, issues: &mut Vec<ValidationIssue>, base: &str) {
        identifier(issues, &format!("{base}.name"), &self.name);
        for (name, value) in [
            ("source", self.source.as_deref()),
            ("subject", self.subject.as_deref()),
            ("phase", self.phase.as_deref()),
        ] {
            if let Some(value) = value {
                identifier(issues, &format!("{base}.{name}"), value);
            }
        }
        if self.attempt == Some(0) {
            issue(issues, format!("{base}.attempt"), "must be one-based when present");
        }
    }
}

/// Mirror Janet's recursive table-subset rule without treating arrays as maps.
fn value_is_subset(expected: &Value, actual: &Value) -> bool {
    match expected {
        Value::Object(expected) => {
            let Value::Object(actual) = actual else {
                return false;
            };
            expected.iter().all(|(key, value)| {
                actual.get(key).is_some_and(|candidate| value_is_subset(value, candidate))
            })
        }
        _ => expected == actual,
    }
}

/// A semantic matcher that may emit one opaque effect proposal.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScenarioFault {
    /// Stable identity returned with a matching proposal.
    pub id: String,
    /// Event and occurrence constraints that select the proposal.
    pub matcher: EventMatcher,
    /// One-based matching occurrence on which to propose the effect.
    pub occurrence: u32,
    /// Bounded effect data that Rust must independently authorize.
    pub effect: ProposedEffect,
}

impl ScenarioFault {
    /// Validate proposal data without granting execution authority.
    fn validate(&self, issues: &mut Vec<ValidationIssue>, base: &str) {
        identifier(issues, &format!("{base}.id"), &self.id);
        self.matcher.validate(issues, &format!("{base}.matcher"));
        if self.occurrence == 0 {
            issue(issues, format!("{base}.occurrence"), "must be one-based");
        }
        self.effect.validate(issues, &format!("{base}.effect"));
    }
}

/// An opaque effect proposal that cannot execute without Rust authorization.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProposedEffect {
    /// Namespaced capability kind understood by an authorized host adapter.
    pub kind: String,
    /// Optional logical target identity.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// Capability-specific bounded parameters.
    #[serde(default)]
    pub data: BTreeMap<String, Value>,
}

impl ProposedEffect {
    /// Validate proposal identities; authorization happens outside this schema.
    pub(super) fn validate(&self, issues: &mut Vec<ValidationIssue>, base: &str) {
        identifier(issues, &format!("{base}.kind"), &self.kind);
        if let Some(target) = self.target.as_deref() {
            identifier(issues, &format!("{base}.target"), target);
        }
    }
}

/// Validate one line of prose that is safe to render as a terminal item.
///
/// Control characters are rejected because embedded terminal escapes or line
/// breaks could visually rewrite a limitation or Judy's verdict.
fn presentation_text(
    issues: &mut Vec<ValidationIssue>,
    path: &str,
    value: &str,
    maximum_bytes: usize,
) {
    if value.trim().is_empty() {
        issue(issues, path, "must not be empty");
    }
    if value.len() > maximum_bytes {
        issue(issues, path, format!("must be at most {maximum_bytes} bytes"));
    }
    if value.chars().any(char::is_control) {
        issue(issues, path, "must not contain control characters");
    }
}

/// Validate a bounded presentation list and retain an issue path per item.
fn presentation_list(issues: &mut Vec<ValidationIssue>, path: &str, items: &[String]) {
    if items.is_empty() {
        issue(issues, path, "must contain at least one item");
    }
    if items.len() > MAX_PRESENTATION_ITEMS {
        issue(
            issues,
            path,
            format!("contains {} items; maximum is {MAX_PRESENTATION_ITEMS}", items.len()),
        );
    }
    for (index, item) in items.iter().enumerate() {
        presentation_text(issues, &format!("{path}[{index}]"), item, MAX_PRESENTATION_ITEM_BYTES);
    }
}
