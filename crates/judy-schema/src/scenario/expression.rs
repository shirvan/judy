//! Pure model-update and predicate declarations interpreted by Janet.
//!
//! These types are data, not executable Rust callbacks. Rust validates their
//! shape, depth, paths, and authority limits; the restricted Janet machine owns
//! evaluation against the current model and event. Keeping the expression
//! vocabulary closed lets serde reject invented operators before policy runs.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ValidationIssue;

use super::validation::{identifier, issue, nonempty_text, validate_path, validate_value};

const MAX_EXPRESSION_DEPTH: usize = 64;

/// A pure mutation applied to the reference model after an event matches.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub enum ModelAction {
    /// Replace one model value with a resolved value.
    Set {
        /// Destination path in the reference model.
        path: Vec<String>,
        /// Literal, model, or event value to resolve.
        value: ValueRef,
    },
    /// Copy a resolved value into the model and report a `copy` update.
    Copy {
        /// Destination path in the reference model.
        path: Vec<String>,
        /// Literal, model, or event value to resolve.
        from: ValueRef,
    },
    /// Add a non-negative resolved integer to a model integer.
    Increment {
        /// Destination path in the reference model.
        path: Vec<String>,
        /// Non-negative increment to resolve.
        by: ValueRef,
    },
    /// Remove a model member when its parent exists.
    Remove {
        /// Path of the member to remove.
        path: Vec<String>,
    },
}

impl ModelAction {
    /// Validate every path and referenced value without evaluating the action.
    pub(super) fn validate(&self, issues: &mut Vec<ValidationIssue>, base: &str) {
        match self {
            Self::Set { path, value } => {
                validate_path(issues, &format!("{base}.path"), path);
                value.validate(issues, &format!("{base}.value"));
            }
            Self::Copy { path, from } => {
                validate_path(issues, &format!("{base}.path"), path);
                from.validate(issues, &format!("{base}.from"));
            }
            Self::Increment { path, by } => {
                validate_path(issues, &format!("{base}.path"), path);
                by.validate(issues, &format!("{base}.by"));
            }
            Self::Remove { path } => validate_path(issues, &format!("{base}.path"), path),
        }
    }
}

/// A value resolved by Janet for a predicate or model action.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum ValueRef {
    /// Use an embedded JSON value.
    Literal {
        /// The value copied into evaluation.
        value: Value,
    },
    /// Read a path from the current reference model.
    Model {
        /// Non-empty object path.
        path: Vec<String>,
    },
    /// Read a path from the currently accepted event.
    Event {
        /// Non-empty object path.
        path: Vec<String>,
    },
}

impl ValueRef {
    /// Validate the embedded value or lookup path without resolving it.
    fn validate(&self, issues: &mut Vec<ValidationIssue>, base: &str) {
        match self {
            Self::Literal { value } => validate_value(issues, base, value, 10_000),
            Self::Model { path } | Self::Event { path } => validate_path(issues, base, path),
        }
    }

    /// Identify event-dependent expressions so final completion stays replayable.
    const fn uses_event(&self) -> bool {
        matches!(self, Self::Event { .. })
    }
}

/// A bounded Boolean expression evaluated by the restricted Janet machine.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub enum Predicate {
    /// Require every non-empty child expression to pass.
    All {
        /// Child expressions evaluated in declaration order.
        predicates: Vec<Self>,
    },
    /// Require at least one non-empty child expression to pass.
    Any {
        /// Child expressions evaluated in declaration order.
        predicates: Vec<Self>,
    },
    /// Negate one child expression.
    Not {
        /// Expression whose Boolean result is negated.
        predicate: Box<Self>,
    },
    /// Pass when a value reference resolves.
    Exists {
        /// Reference whose presence is tested.
        value: ValueRef,
    },
    /// Compare two resolved JSON values for equality.
    Eq {
        /// Left operand.
        left: ValueRef,
        /// Right operand.
        right: ValueRef,
    },
    /// Compare two resolved JSON values for inequality.
    Ne {
        /// Left operand.
        left: ValueRef,
        /// Right operand.
        right: ValueRef,
    },
    /// Require the left resolved integer to be less than the right.
    Lt {
        /// Left integer operand.
        left: ValueRef,
        /// Right integer operand.
        right: ValueRef,
    },
    /// Require the left resolved integer to be at most the right.
    Le {
        /// Left integer operand.
        left: ValueRef,
        /// Right integer operand.
        right: ValueRef,
    },
    /// Require the left resolved integer to be greater than the right.
    Gt {
        /// Left integer operand.
        left: ValueRef,
        /// Right integer operand.
        right: ValueRef,
    },
    /// Require the left resolved integer to be at least the right.
    Ge {
        /// Left integer operand.
        left: ValueRef,
        /// Right integer operand.
        right: ValueRef,
    },
}

impl Predicate {
    /// Validate the closed expression tree and reject hostile nesting.
    pub(super) fn validate(&self, issues: &mut Vec<ValidationIssue>, base: &str, depth: usize) {
        if depth > MAX_EXPRESSION_DEPTH {
            issue(issues, base, "exceeds maximum predicate depth");
            return;
        }
        match self {
            Self::All { predicates } | Self::Any { predicates } => {
                if predicates.is_empty() {
                    issue(issues, format!("{base}.predicates"), "must not be empty");
                }
                for (index, predicate) in predicates.iter().enumerate() {
                    predicate.validate(issues, &format!("{base}.predicates[{index}]"), depth + 1);
                }
            }
            Self::Not { predicate } => {
                predicate.validate(issues, &format!("{base}.predicate"), depth + 1);
            }
            Self::Exists { value } => value.validate(issues, &format!("{base}.value")),
            Self::Eq { left, right }
            | Self::Ne { left, right }
            | Self::Lt { left, right }
            | Self::Le { left, right }
            | Self::Gt { left, right }
            | Self::Ge { left, right } => {
                left.validate(issues, &format!("{base}.left"));
                right.validate(issues, &format!("{base}.right"));
            }
        }
    }

    /// Report whether any descendant reads the current event.
    pub(super) fn uses_event(&self) -> bool {
        match self {
            Self::All { predicates } | Self::Any { predicates } => {
                predicates.iter().any(Self::uses_event)
            }
            Self::Not { predicate } => predicate.uses_event(),
            Self::Exists { value } => value.uses_event(),
            Self::Eq { left, right }
            | Self::Ne { left, right }
            | Self::Lt { left, right }
            | Self::Le { left, right }
            | Self::Gt { left, right }
            | Self::Ge { left, right } => left.uses_event() || right.uses_event(),
        }
    }
}

/// An executable invariant or final completion claim.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AssertionSpec {
    /// Stable identity shared with the returned result.
    pub id: String,
    /// Human explanation of the requirement.
    pub message: String,
    /// Exact expression Janet evaluates.
    pub predicate: Predicate,
}

impl AssertionSpec {
    /// Validate one claim and its event-authority rule.
    ///
    /// Invariants may inspect the event that triggered them. Completion runs at
    /// finalization where no current event exists, so allowing an event lookup
    /// there would make the meaning of the final claim accidental.
    pub(super) fn validate(
        &self,
        issues: &mut Vec<ValidationIssue>,
        base: &str,
        allow_event: bool,
    ) {
        identifier(issues, &format!("{base}.id"), &self.id);
        nonempty_text(issues, &format!("{base}.message"), &self.message);
        self.predicate.validate(issues, &format!("{base}.predicate"), 0);
        if !allow_event && self.predicate.uses_event() {
            issue(
                issues,
                format!("{base}.predicate"),
                "completion predicates must not reference the final event",
            );
        }
    }
}
