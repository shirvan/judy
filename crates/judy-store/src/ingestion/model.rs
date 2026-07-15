//! Public values at the durable cursor-source boundary.
//!
//! These are deliberately AWS- and adapter-neutral mechanics. A future Praxis
//! adapter chooses the identity fields and produces a typed normalized event;
//! this store only binds that identified source, its opaque resume cursor, and
//! the exact event bytes to one acknowledged checkpoint.

use judy_schema::NormalizedEvent;

/// Absolute buffer item cap enforced independently of caller policy.
pub const MAX_SOURCE_BUFFER_ITEMS: u32 = 4_096;
/// Absolute buffer byte cap enforced independently of caller policy.
pub const MAX_SOURCE_BUFFER_BYTES: u64 = 64 * 1_024 * 1_024;

/// Immutable identity and pressure policy for one run's sole cursor source.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceManifest {
    /// Registered Judy run receiving this source.
    pub run_id: String,
    /// Stable adapter/source implementation name, such as `judy.fixture`.
    pub adapter_kind: String,
    /// Version of the adapter cursor contract.
    pub protocol_version: u32,
    /// Stable identity of the external stream or fixture.
    pub instance_id: String,
    /// Incarnation that changes whenever an instance resets its cursor history.
    pub generation: String,
    /// Digest of the exact normalization policy producing Judy events.
    pub normalizer_digest: String,
    /// Required value of every normalized event's `source` field.
    pub event_source: String,
    /// Maximum number of not-yet-reduced future observations retained durably.
    pub buffer_item_limit: u32,
    /// Maximum canonical event/cursor bytes retained in that future buffer.
    pub buffer_byte_limit: u64,
}

impl SourceManifest {
    /// Validate bounded source identity and pressure policy without storage.
    ///
    /// Runners use this pure check before starting an evaluator or presenting
    /// output. [`crate::Ledger::register_source`] repeats the same validation at
    /// the transaction boundary before trusting the manifest.
    ///
    /// # Errors
    ///
    /// Returns [`crate::StoreError::InvalidSourceManifest`] for an empty,
    /// oversized, malformed, or out-of-policy field.
    pub fn validate(&self) -> Result<(), crate::StoreError> {
        super::identity::validate_manifest(self)
    }
}

/// One immutable delivery from an identified cursor source.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceObservation {
    /// Digest returned when the source was registered.
    pub source_identity_digest: String,
    /// One-based contiguous authority position, independent of event sequence.
    pub ordinal: u64,
    /// Opaque resume token meaningful only to this source identity.
    pub cursor: String,
    /// Exact typed event to reduce after cursor validation.
    pub event: NormalizedEvent,
}

/// Result of offering one delivery to the bounded durable window.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SourceOffer {
    /// This exact authority position was already durably reduced.
    DuplicateAcknowledged {
        /// Existing acknowledged ordinal.
        ordinal: u64,
    },
    /// This is the next authority position and may now be dispatched.
    Ready {
        /// Ready ordinal.
        ordinal: u64,
    },
    /// The delivery is retained while one or more earlier positions are absent.
    Buffered {
        /// Total retained future observations.
        pending_items: u32,
        /// Total retained cursor and event bytes.
        pending_bytes: u64,
    },
    /// The delivery was not retained because the declared window is full.
    Backpressure {
        /// Current retained future observations.
        pending_items: u32,
        /// Current retained cursor and event bytes.
        pending_bytes: u64,
    },
}

/// Durable source completeness state.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SourceHealth {
    /// More observations or an authoritative end marker may arrive.
    Active,
    /// The declared final ordinal and every prior position were acknowledged.
    Complete {
        /// Complete final source ordinal, zero for an empty source.
        final_ordinal: u64,
    },
    /// Finalization exposed at least one unobserved authority position.
    Gap {
        /// First required but unacknowledged ordinal.
        expected_ordinal: u64,
        /// First later buffered ordinal, when one was received.
        first_buffered_ordinal: Option<u64>,
        /// End position declared by the identified source.
        declared_final_ordinal: u64,
    },
}

/// Revalidated cursor/source facts used to resume polling after a restart.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceProgress {
    pub(crate) source_identity_digest: String,
    pub(crate) acknowledged_ordinal: u64,
    pub(crate) acknowledged_cursor: Option<String>,
    pub(crate) acknowledged_observation_digest: Option<String>,
    pub(crate) acknowledged_authority_head: Option<String>,
    pub(crate) health: SourceHealth,
    pub(crate) pending_items: u32,
    pub(crate) pending_bytes: u64,
}

impl SourceProgress {
    /// Registered source identity digest callers must echo on every delivery.
    #[must_use]
    pub fn source_identity_digest(&self) -> &str {
        &self.source_identity_digest
    }

    /// Last ordinal atomically acknowledged with a checkpoint publication.
    #[must_use]
    pub const fn acknowledged_ordinal(&self) -> u64 {
        self.acknowledged_ordinal
    }

    /// Opaque resume cursor after the acknowledged ordinal.
    #[must_use]
    pub fn acknowledged_cursor(&self) -> Option<&str> {
        self.acknowledged_cursor.as_deref()
    }

    /// Digest of the exact last acknowledged observation.
    #[must_use]
    pub fn acknowledged_observation_digest(&self) -> Option<&str> {
        self.acknowledged_observation_digest.as_deref()
    }

    /// Head binding every acknowledged ordinal, cursor, and observation digest.
    #[must_use]
    pub fn acknowledged_authority_head(&self) -> Option<&str> {
        self.acknowledged_authority_head.as_deref()
    }

    /// Completeness state; only `Complete` can support a gap-free final claim.
    #[must_use]
    pub const fn health(&self) -> &SourceHealth {
        &self.health
    }

    /// Number of durable future observations waiting behind a gap.
    #[must_use]
    pub const fn pending_items(&self) -> u32 {
        self.pending_items
    }

    /// Canonical cursor/event bytes retained behind the gap.
    #[must_use]
    pub const fn pending_bytes(&self) -> u64 {
        self.pending_bytes
    }
}

/// Latest non-authoritative liveness diagnostic for one source.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceHeartbeat {
    /// Caller-owned monotonic diagnostic sequence.
    pub sequence: u64,
    /// Source cursor position reported by the collector.
    pub observed_ordinal: u64,
    /// Bounded human diagnostic; never evidence of completeness.
    pub diagnostic: String,
}

/// Successful atomic observation/checkpoint acknowledgement.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceAcknowledgement {
    pub(crate) checkpoint_id: String,
    pub(crate) ordinal: u64,
    pub(crate) cursor: String,
    pub(crate) observation_digest: String,
}

impl SourceAcknowledgement {
    /// Checkpoint made authoritative by the same `SQLite` commit.
    #[must_use]
    pub fn checkpoint_id(&self) -> &str {
        &self.checkpoint_id
    }

    /// Newly acknowledged source ordinal.
    #[must_use]
    pub const fn ordinal(&self) -> u64 {
        self.ordinal
    }

    /// Opaque source resume cursor committed with the checkpoint.
    #[must_use]
    pub fn cursor(&self) -> &str {
        &self.cursor
    }

    /// Digest of the exact acknowledged source delivery.
    #[must_use]
    pub fn observation_digest(&self) -> &str {
        &self.observation_digest
    }
}
