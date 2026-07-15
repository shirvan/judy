//! Host validation of declarations and every Janet decision.
//!
//! Janet owns predicate evaluation, but it cannot define its own authority. This
//! module snapshots the declaration's claim text and fault effects, then checks
//! every returned decision against those exact values, the host cursor, and
//! cumulative budgets before evidence or human output can accept it.

use std::collections::BTreeMap;

use judy_schema::{
    EffectProposal, EventMatcher, GenericScenario, NormalizedEvent, ProposedEffect,
    ScenarioBudgets, ScenarioDecision, ScenarioValidationError,
};
use serde_json::Value;

/// Host-owned expectations copied from one validated scenario declaration.
#[derive(Clone, Debug)]
pub(super) struct ScenarioExpectations {
    pub(super) obligations: Vec<ClaimExpectation>,
    pub(super) invariants: Vec<ClaimExpectation>,
    pub(super) faults: Vec<FaultExpectation>,
}

/// Identity and wording for one executable claim.
///
/// Keeping both values together prevents a compromised policy response from
/// returning the right status under replacement prose that says something else.
#[derive(Clone, Debug)]
pub(super) struct ClaimExpectation {
    pub(super) id: String,
    pub(super) message: String,
}

/// Complete declaration facts needed to audit Janet's occurrence selection.
#[derive(Clone, Debug)]
pub(super) struct FaultExpectation {
    pub(super) id: String,
    pub(super) matcher: EventMatcher,
    pub(super) occurrence: u32,
    pub(super) effect: ProposedEffect,
}

impl ScenarioExpectations {
    /// Copy only facts that a later Janet decision must reproduce exactly.
    pub(super) fn from_scenario(scenario: &GenericScenario) -> Self {
        Self {
            obligations: std::iter::once(ClaimExpectation {
                id: scenario.completion.id.clone(),
                message: scenario.completion.message.clone(),
            })
            .chain(scenario.temporal_claims.iter().map(|claim| ClaimExpectation {
                id: claim.id.clone(),
                message: claim.message.clone(),
            }))
            .collect(),
            invariants: scenario
                .invariants
                .iter()
                .map(|claim| ClaimExpectation {
                    id: claim.id.clone(),
                    message: claim.message.clone(),
                })
                .collect(),
            faults: scenario
                .faults
                .iter()
                .map(|fault| FaultExpectation {
                    id: fault.id.clone(),
                    matcher: fault.matcher.clone(),
                    occurrence: fault.occurrence,
                    effect: fault.effect.clone(),
                })
                .collect(),
        }
    }
}

/// Stateful host gate for one ordered stream of Janet decisions.
#[derive(Debug)]
pub(super) struct DecisionValidator {
    budgets: ScenarioBudgets,
    expectations: ScenarioExpectations,
    effect_count: u32,
    fault_match_counts: BTreeMap<String, u32>,
}

impl DecisionValidator {
    /// Start validation with no accepted proposals or fired fault identities.
    pub(super) fn new(budgets: &ScenarioBudgets, expectations: &ScenarioExpectations) -> Self {
        Self {
            budgets: budgets.clone(),
            expectations: expectations.clone(),
            effect_count: 0,
            fault_match_counts: BTreeMap::new(),
        }
    }

    /// Decode and validate one decision before any downstream component sees it.
    pub(super) fn decode(
        &mut self,
        value: Value,
        expected_sequence: Option<u64>,
        event: Option<&NormalizedEvent>,
        finalizing: bool,
        assertions_expected: bool,
    ) -> Result<ScenarioDecision, String> {
        let decision: ScenarioDecision = serde_json::from_value(value)
            .map_err(|error| format!("Janet decision does not match schema version 1: {error}"))?;
        decision
            .validate(expected_sequence, &self.budgets)
            .map_err(|error| format_validation(&error))?;

        // The per-decision schema limit is not enough: one case could otherwise
        // emit a legal maximum repeatedly. Accumulate with checked arithmetic.
        let effects = u32::try_from(decision.effects.len())
            .map_err(|_| "Janet decision effect count exceeds u32".to_owned())?;
        let next_effect_count = self
            .effect_count
            .checked_add(effects)
            .ok_or("Janet decision effect count overflowed")?;
        if next_effect_count > self.budgets.max_effects {
            return Err(format!(
                "Janet proposed {} effects; scenario budget is {}",
                next_effect_count, self.budgets.max_effects
            ));
        }

        validate_declared_claims(&decision, &self.expectations, assertions_expected)?;

        // Independently reproduce matcher and occurrence policy from the
        // validated event. Merely checking that returned effects were declared
        // would let a compromised worker omit a required proposal or fire it
        // on the wrong matching occurrence.
        let mut next_match_counts = self.fault_match_counts.clone();
        let mut expected_effects = Vec::new();
        if let Some(event) = event {
            for fault in &self.expectations.faults {
                if fault.matcher.matches(event) {
                    let count = next_match_counts.entry(fault.id.clone()).or_default();
                    *count =
                        count.checked_add(1).ok_or("host fault occurrence count overflowed")?;
                    if *count == fault.occurrence {
                        expected_effects.push(EffectProposal {
                            fault_id: fault.id.clone(),
                            effect: fault.effect.clone(),
                        });
                    }
                }
            }
        }
        if decision.effects != expected_effects {
            return Err(format!(
                "Janet fault proposals did not exactly match the host-validated matcher occurrence: expected {expected_effects:?}, received {:?}",
                decision.effects
            ));
        }

        if finalizing != decision.verdict.is_some() {
            return Err(if finalizing {
                "final Janet decision omitted its verdict".to_owned()
            } else {
                "non-final Janet decision contained a verdict".to_owned()
            });
        }
        if finalizing
            && decision.obligations.first().is_some_and(|completion| {
                completion.status == judy_schema::ObligationStatus::Pending
            })
        {
            return Err("final completion obligation must be satisfied or violated".to_owned());
        }
        if finalizing && (!decision.model_updates.is_empty() || !decision.effects.is_empty()) {
            return Err(
                "final Janet decision must not mutate the model or propose effects".to_owned()
            );
        }

        // Commit state only after every structural, declaration, and lifecycle
        // check has passed. This matches event transaction semantics in Janet.
        self.effect_count = next_effect_count;
        self.fault_match_counts = next_match_counts;
        Ok(decision)
    }
}

/// Require Janet to reproduce every declared claim identity and wording exactly.
fn validate_declared_claims(
    decision: &ScenarioDecision,
    expectations: &ScenarioExpectations,
    assertions_expected: bool,
) -> Result<(), String> {
    let obligations = decision
        .obligations
        .iter()
        .map(|obligation| (obligation.id.as_str(), obligation.message.as_str()))
        .collect::<Vec<_>>();
    let expected_obligations = expectations
        .obligations
        .iter()
        .map(|claim| (claim.id.as_str(), claim.message.as_str()))
        .collect::<Vec<_>>();
    if obligations != expected_obligations {
        return Err(
            "Janet decision obligation IDs, order, or messages do not match the completion and temporal declarations"
                .to_owned(),
        );
    }
    if decision.obligations.first().is_some_and(|completion| completion.counterexample.is_some()) {
        return Err("completion obligation cannot invent a temporal counterexample".to_owned());
    }
    if decision.obligations.iter().skip(1).any(|obligation| {
        obligation.counterexample.is_some()
            && obligation.status != judy_schema::ObligationStatus::Violated
    }) {
        return Err("only a violated temporal obligation may carry a counterexample".to_owned());
    }

    let assertions = decision
        .assertions
        .iter()
        .map(|assertion| (assertion.id.as_str(), assertion.message.as_str()))
        .collect::<Vec<_>>();
    let expected_assertions = expectations
        .invariants
        .iter()
        .map(|claim| (claim.id.as_str(), claim.message.as_str()))
        .collect::<Vec<_>>();
    if assertions_expected && assertions != expected_assertions {
        return Err(
            "Janet decision assertion IDs and messages do not match the declared invariants"
                .to_owned(),
        );
    }
    if !assertions_expected && !assertions.is_empty() {
        return Err("initial Janet decision unexpectedly evaluated invariants".to_owned());
    }
    Ok(())
}

/// Flatten structured validation issues for the existing CLI error contract.
pub(super) fn format_validation(error: &ScenarioValidationError) -> String {
    let issues = error
        .issues
        .iter()
        .map(|issue| format!("{}: {}", issue.path, issue.message))
        .collect::<Vec<_>>()
        .join("; ");
    format!("{error}: {issues}")
}
