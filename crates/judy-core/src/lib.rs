//! Provider-neutral evidence, checkpoint, and deterministic replay primitives.
//!
//! Judy's core is intentionally effect-free. It derives stable identities,
//! records typed facts in bounded hash chains, and verifies that the evidence
//! and replay views describe the same run. Filesystem, database, worker, and AWS
//! concerns belong in their owning crates.

#![deny(missing_docs)]

mod checkpoint;
mod error;
mod identity;
mod tape;
mod terminal;

pub use checkpoint::RunCheckpoint;
pub use error::CoreError;
pub use identity::{derive_proof_id, derive_run_id, scenario_digest, scenario_state_digest};
pub use tape::{EvidenceTape, ReplayTape};
pub use terminal::{TerminalOutcome, derive_terminal_outcome};

#[cfg(test)]
mod tests;
