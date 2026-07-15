//! Shared structural validation for scenario boundary values.
//!
//! Serde rejects missing, mistyped, and unknown fields before these helpers run.
//! This module then enforces semantic bounds that serde cannot express: safe
//! identifiers, bounded JSON trees, unique rule identities, and model paths.
//! Helpers append every independently discoverable issue so a scenario author
//! can repair one declaration pass without weakening fail-closed validation.

use std::collections::BTreeSet;

use serde_json::Value;
use thiserror::Error;

use crate::{MAX_IDENTIFIER_BYTES, ValidationIssue};

/// Maximum number of object members traversed by one model path.
pub(super) const MAX_PATH_SEGMENTS: usize = 64;

const MAX_VALUE_DEPTH: usize = 64;

/// Aggregate error returned after validating a scenario boundary value.
///
/// Issues use JSON-style paths so CLI diagnostics can point back to the exact
/// declaration or decision member that failed.
#[derive(Clone, Debug, Error, Eq, PartialEq)]
#[error("scenario validation failed with {count} issue(s)", count = .issues.len())]
pub struct ScenarioValidationError {
    /// Every independently discoverable issue, in deterministic traversal order.
    pub issues: Vec<ValidationIssue>,
}

/// Append one issue without short-circuiting validation of sibling fields.
pub(super) fn issue(
    issues: &mut Vec<ValidationIssue>,
    path: impl Into<String>,
    message: impl Into<String>,
) {
    issues.push(ValidationIssue { path: path.into(), message: message.into() });
}

/// Validate an identity used for matching, correlation, or cross-record lookup.
pub(super) fn identifier(issues: &mut Vec<ValidationIssue>, path: &str, value: &str) {
    if value.is_empty() {
        issue(issues, path, "must not be empty");
    } else if value.len() > MAX_IDENTIFIER_BYTES {
        issue(issues, path, format!("must be at most {MAX_IDENTIFIER_BYTES} bytes"));
    } else if value.chars().any(char::is_control) {
        issue(issues, path, "must not contain control characters");
    }
}

/// Require explanatory text to contain at least one non-whitespace character.
pub(super) fn nonempty_text(issues: &mut Vec<ValidationIssue>, path: &str, value: &str) {
    if value.trim().is_empty() {
        issue(issues, path, "must not be empty");
    }
}

/// Claim an ID in a shared namespace spanning rules, claims, and faults.
pub(super) fn unique_id<'a>(
    issues: &mut Vec<ValidationIssue>,
    path: &str,
    id: &'a str,
    ids: &mut BTreeSet<&'a str>,
) {
    if !ids.insert(id) {
        issue(issues, path, "must be unique across scenario rules and claims");
    }
}

/// Enforce a declaration-owned collection budget.
pub(super) fn bounded_len(
    issues: &mut Vec<ValidationIssue>,
    path: &str,
    actual: usize,
    maximum: u32,
) {
    if actual > maximum as usize {
        issue(issues, path, format!("contains {actual} items; maximum is {maximum}"));
    }
}

/// Validate a non-empty, bounded model path and every identity segment in it.
pub(super) fn validate_path(issues: &mut Vec<ValidationIssue>, path: &str, segments: &[String]) {
    if segments.is_empty() {
        issue(issues, path, "must not be empty");
    }
    if segments.len() > MAX_PATH_SEGMENTS {
        issue(issues, path, format!("must contain at most {MAX_PATH_SEGMENTS} segments"));
    }
    for (index, segment) in segments.iter().enumerate() {
        identifier(issues, &format!("{path}[{index}]"), segment);
    }
}

/// Walk a JSON value once to enforce both nesting and aggregate-node bounds.
///
/// The node counter saturates rather than overflowing on hostile input. Depth
/// failure does not suppress the independent aggregate-size issue.
pub(super) fn validate_value(
    issues: &mut Vec<ValidationIssue>,
    path: &str,
    value: &Value,
    max_nodes: u64,
) {
    fn visit(value: &Value, depth: usize, nodes: &mut u64) -> bool {
        *nodes = nodes.saturating_add(1);
        if depth > MAX_VALUE_DEPTH {
            return false;
        }
        match value {
            Value::Array(values) => values.iter().all(|value| visit(value, depth + 1, nodes)),
            Value::Object(values) => values.values().all(|value| visit(value, depth + 1, nodes)),
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => true,
        }
    }

    let mut nodes = 0;
    if !visit(value, 0, &mut nodes) {
        issue(issues, path, format!("exceeds maximum value depth {MAX_VALUE_DEPTH}"));
    }
    if nodes > max_nodes {
        issue(issues, path, format!("contains {nodes} nodes; maximum is {max_nodes}"));
    }
}
