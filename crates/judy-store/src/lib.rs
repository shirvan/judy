//! Crash-safe `SQLite` checkpoint publication for Judy verification runs.
//!
//! The store treats an immutable checkpoint row and its publication as separate
//! durability events. A staged row is complete but invisible to recovery. A
//! single per-run pointer becomes authoritative only through a parent-checked
//! transaction. Crashes therefore reveal either the old publication or the new
//! one, never a partially published checkpoint.

#![deny(missing_docs)]

mod connection;
mod error;
mod fallback;
mod ingestion;
mod ledger;
mod model;
mod record;
mod schema;
mod terminal;

pub use error::StoreError;
pub use ingestion::{
    MAX_SOURCE_BUFFER_BYTES, MAX_SOURCE_BUFFER_ITEMS, SourceAcknowledgement, SourceHealth,
    SourceHeartbeat, SourceManifest, SourceObservation, SourceOffer, SourceProgress,
};
pub use ledger::Ledger;
pub use model::{
    CheckpointPosition, PublishedCheckpoint, PublishedTerminalProof, RecoveryCheckpoint,
    RunManifest, StagedCheckpoint,
};

#[cfg(test)]
mod crash_matrix_tests;
#[cfg(test)]
mod ingestion_tests;
#[cfg(test)]
mod terminal_tests;
#[cfg(test)]
mod tests;
