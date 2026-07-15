//! Authenticated prior-checkpoint selection for recovery.
//!
//! The ordinary loader is deliberately strict: the publication tip either
//! validates or produces an error. Recovery sometimes needs a prior generation
//! after local corruption, but accepting an arbitrary valid row would silently
//! invent history. This module permits exactly one downgrade path: validate the
//! tip's independently bound parent edge, reject the whole candidate, and walk
//! that authenticated lineage under a fixed resource bound.

use std::collections::HashSet;

use crate::{
    Ledger, RecoveryCheckpoint, StoreError,
    ledger::published_checkpoint,
    record::{current_publication, load_and_validate_checkpoint, load_checkpoint_link, load_run},
};

/// Hard resource bound for a corrupt or maliciously extended parent chain.
///
/// Normal recovery uses depth zero, and genuine local corruption should need a
/// nearby ancestor. A fixed cap prevents a syntactically valid ledger from
/// turning fallback into an unbounded CPU/database-read operation.
const MAX_RECOVERY_FALLBACK_DEPTH: usize = 1_024;

impl Ledger {
    /// Select a fully validated recovery checkpoint, following only the
    /// publication tip's authenticated parent lineage when corruption requires
    /// fallback.
    ///
    /// This is intentionally distinct from [`Self::load_published_checkpoint`]:
    /// strict loading is useful for diagnostics, while recovery needs an
    /// explicit, observable downgrade path. Every candidate is fully validated.
    /// An invalid lineage edge, operational database error, cycle, excessive
    /// depth, or absence of a valid ancestor fails closed.
    ///
    /// # Errors
    ///
    /// Returns a lineage/integrity error when traversal is unsafe, the
    /// authenticated chain contains no valid checkpoint, or storage fails.
    pub fn load_recovery_checkpoint(
        &self,
        run_id: &str,
    ) -> Result<Option<RecoveryCheckpoint>, StoreError> {
        let Some(publication_checkpoint_id) = current_publication(&self.connection, run_id)? else {
            return Ok(None);
        };
        let run = load_run(&self.connection, run_id)?.ok_or(StoreError::RunNotFound)?;
        let mut candidate_id = publication_checkpoint_id.clone();
        let mut rejected_checkpoint_ids = Vec::new();
        let mut visited = HashSet::new();

        loop {
            if !visited.insert(candidate_id.clone()) {
                return Err(StoreError::InvalidCheckpointLineage("checkpoint parent cycle"));
            }
            // The edge is checked before candidate payload decoding. Therefore
            // a bad payload cannot redirect recovery, and a bad edge cannot be
            // excused as ordinary candidate corruption.
            let link = load_checkpoint_link(&self.connection, &candidate_id, run_id)?;
            match load_and_validate_checkpoint(&self.connection, &candidate_id, &run) {
                Ok(stored) => {
                    return Ok(Some(RecoveryCheckpoint {
                        checkpoint: published_checkpoint(candidate_id, stored),
                        publication_checkpoint_id,
                        rejected_checkpoint_ids,
                    }));
                }
                Err(error) if error.permits_authenticated_fallback() => {
                    rejected_checkpoint_ids.push(candidate_id);
                }
                Err(error) => return Err(error),
            }

            let Some(parent_id) = link.parent_id else {
                return Err(StoreError::RecoveryExhausted {
                    publication_id: publication_checkpoint_id,
                    rejected: rejected_checkpoint_ids.len(),
                });
            };
            if rejected_checkpoint_ids.len() > MAX_RECOVERY_FALLBACK_DEPTH {
                return Err(StoreError::RecoveryLineageLimit {
                    limit: MAX_RECOVERY_FALLBACK_DEPTH,
                });
            }
            candidate_id = parent_id;
        }
    }
}
