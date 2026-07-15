//! Stable failures from the durable storage boundary.

use judy_core::CoreError;
use thiserror::Error;

/// Failure while opening, validating, or advancing a Judy ledger.
#[derive(Debug, Error)]
pub enum StoreError {
    /// `SQLite` rejected an operation or reported storage corruption.
    #[error("SQLite ledger operation failed: {0}")]
    Database(#[from] rusqlite::Error),
    /// A checkpoint could not cross its canonical JSON storage boundary.
    #[error("checkpoint encoding failed: {0}")]
    Encoding(#[from] serde_json::Error),
    /// A checkpoint failed the deterministic core's tape validation.
    #[error("checkpoint integrity validation failed: {0}")]
    Core(#[from] CoreError),
    /// The file is not an empty database or the supported Judy schema.
    #[error(
        "incompatible Judy ledger identity: application_id={application_id}, user_version={user_version}"
    )]
    IncompatibleDatabase {
        /// `SQLite` application identifier read from the file.
        application_id: i64,
        /// Judy schema version read from the file.
        user_version: i64,
    },
    /// A required identity is empty or not a lowercase 64-character digest.
    #[error("invalid run manifest field: {0}")]
    InvalidManifest(&'static str),
    /// A run's typed scenario declaration failed semantic validation.
    #[error("stored scenario declaration is invalid: {0}")]
    InvalidScenario(String),
    /// A stored scenario or reducer state failed semantic validation.
    #[error("stored scenario state is invalid: {0}")]
    InvalidState(String),
    /// The run identifier already names different immutable inputs.
    #[error("run identifier is already registered with different inputs")]
    RunIdentityConflict,
    /// A checkpoint names a run that was not registered first.
    #[error("checkpoint run is not registered")]
    RunNotFound,
    /// Stored checkpoint bytes, duplicated metadata, or run binding disagree.
    #[error("stored checkpoint binding is invalid: {0}")]
    InvalidCheckpoint(&'static str),
    /// A parent link cannot be authenticated independently of candidate bytes.
    #[error("stored checkpoint lineage is invalid: {0}")]
    InvalidCheckpointLineage(&'static str),
    /// Every checkpoint on the authenticated parent path failed validation.
    #[error(
        "no valid checkpoint remains on the published lineage from {publication_id} ({rejected} rejected)"
    )]
    RecoveryExhausted {
        /// Checkpoint selected by the authoritative publication pointer.
        publication_id: String,
        /// Number of fully validated and rejected candidates.
        rejected: usize,
    },
    /// Recovery stopped before an unbounded or malicious lineage could consume resources.
    #[error("checkpoint fallback exceeded its {limit}-ancestor safety limit")]
    RecoveryLineageLimit {
        /// Maximum rejected ancestors accepted by this build.
        limit: usize,
    },
    /// A new checkpoint moved either tape cursor behind the published parent.
    #[error("checkpoint cursor regressed behind its published parent")]
    CursorRegression,
    /// A staged writer attempted to replace a publication it did not extend.
    #[error("checkpoint publication parent changed before compare-and-swap")]
    StalePublication,
    /// A terminal proof already freezes this run's checkpoint publication.
    #[error("terminal proof already freezes the run's checkpoint publication")]
    RunTerminal,
    /// A terminal proof row or its checkpoint binding failed validation.
    #[error("stored terminal proof is invalid: {0}")]
    InvalidTerminalProof(&'static str),
    /// A cursor-source manifest violates a bounded identity or pressure rule.
    #[error("invalid cursor source manifest field: {0}")]
    InvalidSourceManifest(&'static str),
    /// One run ID was rebound to a different immutable source identity.
    #[error("cursor source identity conflicts with the registered run source")]
    SourceIdentityConflict,
    /// No cursor source was registered for the requested run.
    #[error("cursor source is not registered for this run")]
    SourceNotFound,
    /// A delivery named a different source identity than the active run.
    #[error("cursor source identity changed during the run")]
    SourceIdentityChanged,
    /// A delivery has an invalid ordinal, cursor, event source, or encoding.
    #[error("invalid cursor source observation: {0}")]
    InvalidSourceObservation(&'static str),
    /// The same ordinal or opaque cursor was reused for different event bytes.
    #[error("cursor source redelivered an ordinal or cursor with different content")]
    SourceObservationMismatch,
    /// A reduction tried to acknowledge something other than the next ready delivery.
    #[error("cursor source observation is not the next ready authority position")]
    SourceObservationNotReady,
    /// The staged checkpoint does not contain exactly the observation being acknowledged.
    #[error("checkpoint does not represent exactly one reduction of the source observation")]
    SourceCheckpointMismatch,
    /// A source-backed event attempted to publish without the atomic cursor commit.
    #[error("source-backed checkpoint publication requires atomic cursor acknowledgement")]
    SourceCheckpointRequiresAcknowledgement,
    /// A completed or gapped source cannot accept additional observations.
    #[error("cursor source is no longer active")]
    SourceNotActive,
    /// An authoritative end marker conflicts with acknowledged or buffered positions.
    #[error("cursor source finalization is inconsistent: {0}")]
    InvalidSourceFinalization(&'static str),
    /// A heartbeat sequence was reused with different diagnostic content.
    #[error("cursor source heartbeat sequence was reused with different content")]
    SourceHeartbeatMismatch,
    /// An unsigned Judy cursor cannot fit `SQLite`'s signed integer domain.
    #[error("checkpoint cursor exceeds SQLite integer range")]
    CursorOutOfRange,
    /// `SQLite` could not activate the required crash-durability mode.
    #[error("SQLite durability configuration is unavailable: {0}")]
    Durability(&'static str),
}

impl StoreError {
    /// Return whether one fully read candidate is corrupt in a way that permits
    /// trying its already-authenticated parent.
    ///
    /// Database and durability failures are deliberately absent: a lock, I/O
    /// error, or malformed SQL value says nothing reliable about the candidate,
    /// so treating it as corruption could silently roll acknowledged history
    /// backward.
    pub(crate) const fn permits_authenticated_fallback(&self) -> bool {
        matches!(
            self,
            Self::Encoding(_)
                | Self::Core(_)
                | Self::InvalidState(_)
                | Self::InvalidCheckpoint(_)
                | Self::CursorOutOfRange
        )
    }
}
