//! Bounded temporal declarations and their durable observable state.
//!
//! This is intentionally a small automaton vocabulary, not a general temporal
//! logic language. `eventually` and `quiescent` activate at most once; avoiding
//! per-trigger instance fan-out keeps retained state proportional to the number
//! of declarations. Rust authenticates time closure before Janet consumes a
//! watermark, while these types describe only deterministic policy data.

use serde::{Deserialize, Serialize};

use crate::ValidationIssue;

use super::declaration::EventMatcher;
use super::exchange::ObligationStatus;
use super::expression::Predicate;
use super::validation::{identifier, issue, nonempty_text};

/// One bounded temporal claim interpreted incrementally by Janet.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TemporalClaim {
    /// Stable identity in the scenario-wide claim namespace.
    pub id: String,
    /// Human explanation copied into every obligation update.
    pub message: String,
    /// Closed temporal operator and operands.
    pub rule: TemporalRule,
}

impl TemporalClaim {
    /// Validate identifiers, matchers, predicates, and bounded horizons.
    pub(super) fn validate(&self, issues: &mut Vec<ValidationIssue>, base: &str) {
        identifier(issues, &format!("{base}.id"), &self.id);
        nonempty_text(issues, &format!("{base}.message"), &self.message);
        match &self.rule {
            TemporalRule::Always { predicate } => {
                model_predicate(issues, &format!("{base}.rule.predicate"), predicate);
            }
            TemporalRule::Eventually { after, predicate, within } => {
                if let Some(after) = after {
                    after.validate(issues, &format!("{base}.rule.after"));
                }
                model_predicate(issues, &format!("{base}.rule.predicate"), predicate);
                positive_duration(issues, &format!("{base}.rule.within"), *within);
            }
            TemporalRule::Precedes { before, after } => {
                before.validate(issues, &format!("{base}.rule.before"));
                after.validate(issues, &format!("{base}.rule.after"));
            }
            TemporalRule::Quiescent { after, forbidden, duration } => {
                after.validate(issues, &format!("{base}.rule.after"));
                forbidden.validate(issues, &format!("{base}.rule.forbidden"));
                positive_duration(issues, &format!("{base}.rule.for"), *duration);
            }
        }
    }
}

/// The four bounded temporal operators supported by the initial public schema.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "operator", rename_all = "camelCase", deny_unknown_fields)]
pub enum TemporalRule {
    /// A model predicate must hold initially and after every accepted event.
    Always {
        /// Model-only predicate; event references are rejected.
        predicate: Predicate,
    },
    /// A model predicate must become true by an inclusive logical deadline.
    Eventually {
        /// Optional first matching event that activates the one-shot window.
        #[serde(skip_serializing_if = "Option::is_none")]
        after: Option<EventMatcher>,
        /// Model-only success predicate evaluated after transitions.
        predicate: Predicate,
        /// Positive logical-time duration from activation to deadline.
        within: u64,
    },
    /// Every matching `after` event requires a strictly earlier `before` event.
    Precedes {
        /// Event remembered as the latest qualifying predecessor.
        before: EventMatcher,
        /// Event that fails when no earlier predecessor exists.
        after: EventMatcher,
    },
    /// No forbidden event may occur in one post-activation quiet window.
    Quiescent {
        /// First matching event activates the one-shot quiet window.
        after: EventMatcher,
        /// Later matching event violates the claim through the inclusive deadline.
        forbidden: EventMatcher,
        /// Positive logical-time duration of the quiet window.
        #[serde(rename = "for")]
        duration: u64,
    },
}

/// Stable position in the semantic trace.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TracePoint {
    /// Event source sequence, absent for case start and watermark closure.
    pub event_sequence: Option<u64>,
    /// Explicit logical time at this position.
    pub logical_time: u64,
}

/// Complete bounded state retained for one temporal declaration.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TemporalClaimState {
    /// Current monotonic obligation state.
    pub status: ObligationStatus,
    /// First activation position, absent while a one-shot claim is inactive.
    pub activated_at: Option<TracePoint>,
    /// Inclusive deadline for duration-based claims.
    pub deadline: Option<u64>,
    /// Latest predecessor needed by `precedes`; no trace history is retained.
    pub latest_before: Option<TracePoint>,
    /// First bounded counterexample for a violated claim.
    pub counterexample: Option<TemporalCounterexample>,
}

/// Smallest evidence interval explaining one temporal violation.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TemporalCounterexample {
    /// Operator-specific reason the claim is false.
    pub cause: CounterexampleCause,
    /// First relevant trace position.
    pub start: TracePoint,
    /// Position that demonstrated or closed the failure.
    pub end: TracePoint,
}

/// Closed machine-readable temporal failure reasons.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CounterexampleCause {
    /// An `always` predicate evaluated false.
    PredicateFalse,
    /// An `eventually` deadline closed without satisfaction.
    DeadlineExpired,
    /// An `after` event had no strictly earlier predecessor.
    MissingPredecessor,
    /// A forbidden event occurred during a quiet window.
    ForbiddenEvent,
}

fn model_predicate(issues: &mut Vec<ValidationIssue>, base: &str, predicate: &Predicate) {
    predicate.validate(issues, base, 0);
    if predicate.uses_event() {
        issue(issues, base, "temporal predicates must reference model state only");
    }
}

fn positive_duration(issues: &mut Vec<ValidationIssue>, path: &str, duration: u64) {
    if duration == 0 {
        issue(issues, path, "must be greater than zero");
    }
}
