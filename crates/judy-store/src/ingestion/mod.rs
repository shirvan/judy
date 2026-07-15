//! Durable, bounded, once-authoritative reduction mechanics for one cursor source.
//!
//! Delivery and reduction are separate phases. Offering a delivery may retain
//! it in a bounded future window, but grants no scenario authority. Only the
//! atomic checkpoint-and-cursor commit acknowledges an observation.

mod acknowledge;
mod health;
mod identity;
mod ledger;
mod model;
mod record;

pub use acknowledge::require_generic_publication_allowed;
pub use health::source_authority_digest_for_run;

pub use model::{
    MAX_SOURCE_BUFFER_BYTES, MAX_SOURCE_BUFFER_ITEMS, SourceAcknowledgement, SourceHealth,
    SourceHeartbeat, SourceManifest, SourceObservation, SourceOffer, SourceProgress,
};
