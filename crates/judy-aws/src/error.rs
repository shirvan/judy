//! Fail-closed errors from Judy's durable local AWS reference vertical.

use thiserror::Error;

/// Failure while validating, storing, inspecting, or faulting emulated S3 state.
#[derive(Debug, Error)]
pub enum EmulatorError {
    /// The dedicated local AWS ledger could not be opened or advanced.
    #[error("local AWS ledger operation failed: {0}")]
    Database(#[from] rusqlite::Error),
    /// The file does not carry Judy's exact local AWS schema identity.
    #[error(
        "incompatible local AWS ledger: application_id={application_id}, user_version={user_version}"
    )]
    IncompatibleDatabase {
        /// `SQLite` application identifier read from the file.
        application_id: i64,
        /// Local AWS schema version read from the file.
        user_version: i64,
    },
    /// One immutable run identity was malformed or rebound.
    #[error("invalid local AWS run manifest: {0}")]
    InvalidManifest(&'static str),
    /// A bounded operation input was malformed or outside the declared envelope.
    #[error("invalid local S3 input: {0}")]
    InvalidInput(&'static str),
    /// A configuration operation targeted no run-owned bucket.
    #[error("local S3 bucket does not exist: {0}")]
    BucketNotFound(String),
    /// An existing run ID names different immutable inputs.
    #[error("local AWS run identity is already registered with different inputs")]
    RunIdentityConflict,
    /// The run has completed cleanup and cannot accept new provider mutations.
    #[error("local AWS run is closed after cleanup")]
    RunClosed,
    /// Stored provider bytes or duplicated identities disagree.
    #[error("local AWS state integrity failure: {0}")]
    InvalidState(&'static str),
    /// A response-loss proposal was not exactly authorized by the run policy.
    #[error("response-loss proposal is not authorized: {0}")]
    UnauthorizedEffect(&'static str),
    /// The requested effect occurrence was already bound to another request.
    #[error("response-loss occurrence is already consumed")]
    EffectOccurrenceConsumed,
    /// The same response-loss effect was asked to execute more than once.
    #[error("response-loss effect was already attempted")]
    EffectAlreadyAttempted,
    /// A reconciled or observed outcome already closes the effect lifecycle.
    #[error("response-loss effect already has a durable outcome")]
    EffectAlreadyResolved,
    /// An effect outcome was already recorded with different facts.
    #[error("response-loss outcome conflicts with the durable outcome")]
    EffectOutcomeConflict,
    /// Test-only deterministic failure used at a named persistence seam.
    #[cfg(test)]
    #[error("injected persistence-boundary failure")]
    InjectedFailure,
}
