//! Host-owned terminal outcome derivation shared by execution and storage.
//!
//! Janet proposes a verdict, but it cannot turn a failed assertion or
//! obligation into a Judy pass. Keeping this small policy in the deterministic
//! core gives the runner and durable-store validator one implementation to use
//! when they independently inspect the final decision.

use judy_schema::{ObligationStatus, ProposedVerdictStatus, ScenarioDecision};
use serde::{Deserialize, Serialize};

use crate::CoreError;

/// Bounded reason for Judy's authoritative terminal outcome.
///
/// The enum deliberately stores a stable semantic code rather than human prose.
/// A scenario-provided failure explanation remains in the terminal decision
/// that the proof already binds, while renderers remain free to explain this
/// code clearly without changing durable proof semantics.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TerminalOutcome {
    /// Janet proposed pass and every host-checked final claim is green.
    Pass,
    /// Janet proposed a scenario-level failure.
    ScenarioProposedFail,
    /// At least one final assertion or obligation is non-green.
    CriteriaNonGreen,
    /// Every hard criterion passed, but a bounded temporal horizon remains open.
    Inconclusive,
}

impl TerminalOutcome {
    /// Whether this outcome authorizes a green Judy result.
    #[must_use]
    pub const fn passed(self) -> bool {
        matches!(self, Self::Pass)
    }

    /// Stable spelling used by compact durable representations.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::ScenarioProposedFail => "scenarioProposedFail",
            Self::CriteriaNonGreen => "criteriaNonGreen",
            Self::Inconclusive => "inconclusive",
        }
    }
}

/// Derive Judy's terminal outcome from one final, host-validated decision.
///
/// Scenario failure takes precedence over individual criteria in presentation,
/// matching the runner's existing conclusion order. A proposed pass can never
/// override a failed assertion or an unsatisfied obligation.
///
/// # Errors
///
/// Returns an error when the supplied decision is not terminal because it has
/// no verdict proposal.
pub fn derive_terminal_outcome(decision: &ScenarioDecision) -> Result<TerminalOutcome, CoreError> {
    let verdict = decision
        .verdict
        .as_ref()
        .ok_or(CoreError::InvalidTerminalDecision("terminal decision omitted its verdict"))?;
    if verdict.status == ProposedVerdictStatus::Fail {
        return Ok(TerminalOutcome::ScenarioProposedFail);
    }
    let hard_failure = decision.assertions.iter().any(|assertion| !assertion.passed)
        || decision
            .obligations
            .iter()
            .any(|obligation| obligation.status == ObligationStatus::Violated);
    if hard_failure {
        return Ok(TerminalOutcome::CriteriaNonGreen);
    }
    let unresolved = decision
        .obligations
        .iter()
        .any(|obligation| obligation.status == ObligationStatus::Pending);
    Ok(match (verdict.status, unresolved) {
        (ProposedVerdictStatus::Pass, false) => TerminalOutcome::Pass,
        (ProposedVerdictStatus::Inconclusive, true) => TerminalOutcome::Inconclusive,
        _ => TerminalOutcome::CriteriaNonGreen,
    })
}
