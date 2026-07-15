//! Errors reported by deterministic core operations.

use thiserror::Error;

/// Failure from a deterministic verification primitive.
#[derive(Debug, Error)]
pub enum CoreError {
    /// A configured hard limit was reached.
    #[error("run budget exceeded: {0}")]
    BudgetExceeded(&'static str),
    /// Logical time moved backwards.
    #[error("logical time regressed from {previous} to {next}")]
    LogicalTimeRegressed {
        /// Last logical time accepted by the tape.
        previous: u64,
        /// Regressing logical time supplied for the next record.
        next: u64,
    },
    /// A record could not cross the canonical JSON boundary.
    #[error("deterministic encoding failed: {0}")]
    Encoding(serde_json::Error),
    /// A restored checkpoint did not prove its own integrity.
    #[error("invalid checkpoint: {0}")]
    InvalidCheckpoint(&'static str),
    /// A decision presented as terminal omitted a required terminal fact.
    #[error("invalid terminal decision: {0}")]
    InvalidTerminalDecision(&'static str),
    /// A monotonic sequence counter exhausted its representation.
    #[error("monotonic sequence exhausted")]
    SequenceExhausted,
}
