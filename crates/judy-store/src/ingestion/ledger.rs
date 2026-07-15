//! Source registration, bounded delivery offers, and restart inspection.

use rusqlite::{OptionalExtension, TransactionBehavior, params};

use crate::{Ledger, SourceHealth, SourceManifest, SourceObservation, SourceOffer, SourceProgress};
use crate::{StoreError, record::load_run, terminal::terminal_proof_exists};

use super::identity::{
    max_observation_bytes, observation_digest, source_identity_digest, validate_observation_shape,
};
use super::record::{
    StoredObservation, future_usage, load_accepted, load_pending, load_source, pending_usage,
    progress,
};

impl Ledger {
    /// Register the one immutable cursor source allowed to feed a run.
    ///
    /// Repeating the identical registration returns the same identity digest.
    /// Any changed generation, adapter, normalizer, source name, or pressure
    /// policy is source replacement and fails rather than starting a second
    /// history under the same run ID.
    ///
    /// # Errors
    ///
    /// Returns an identity, bounds, run-registration, or database error.
    pub fn register_source(&mut self, manifest: &SourceManifest) -> Result<String, StoreError> {
        manifest.validate()?;
        let identity_digest = source_identity_digest(manifest);
        let transaction =
            self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        load_run(&transaction, &manifest.run_id)?.ok_or(StoreError::RunNotFound)?;
        if terminal_proof_exists(&transaction, &manifest.run_id)? {
            let stored =
                load_source(&transaction, &manifest.run_id)?.ok_or(StoreError::RunTerminal)?;
            require_same_source(&stored, manifest, &identity_digest)?;
            // Terminal authority is immutable, but an exact registration retry
            // is a read-only identity check needed to replay a proof after Judy
            // stopped between terminal publication and presentation.
            transaction.commit()?;
            return Ok(identity_digest);
        }
        transaction.execute(
            "INSERT OR IGNORE INTO ingestion_sources (
                run_id, identity_digest, adapter_kind, protocol_version,
                instance_id, generation, normalizer_digest, event_source,
                buffer_item_limit, buffer_byte_limit
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                manifest.run_id,
                identity_digest,
                manifest.adapter_kind,
                i64::from(manifest.protocol_version),
                manifest.instance_id,
                manifest.generation,
                manifest.normalizer_digest,
                manifest.event_source,
                i64::from(manifest.buffer_item_limit),
                i64::try_from(manifest.buffer_byte_limit)
                    .map_err(|_| StoreError::InvalidSourceManifest("bufferByteLimit"))?,
            ],
        )?;
        let stored =
            load_source(&transaction, &manifest.run_id)?.ok_or(StoreError::SourceNotFound)?;
        require_same_source(&stored, manifest, &identity_digest)?;
        transaction.commit()?;
        Ok(identity_digest)
    }

    /// Offer one immutable delivery to the bounded durable source window.
    ///
    /// Exact acknowledged duplicates are suppressed. Future positions are
    /// stored only while both declared pressure limits permit them. Reusing an
    /// ordinal or cursor with changed bytes fails closed. `Ready` grants only
    /// permission to dispatch; acknowledgement occurs through
    /// [`Self::publish_checkpoint_and_ack_source`].
    ///
    /// # Errors
    ///
    /// Returns a source identity, event validation, substitution, or database error.
    pub fn offer_source_observation(
        &mut self,
        run_id: &str,
        observation: &SourceObservation,
    ) -> Result<SourceOffer, StoreError> {
        let transaction =
            self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let source = load_source(&transaction, run_id)?.ok_or(StoreError::SourceNotFound)?;
        // Revalidate the complete accepted source prefix before any new fact is
        // retained. A cursor row and checkpoint agreeing at the tip cannot hide
        // corruption in an older immutable observation.
        progress(&transaction, run_id, &source)?;
        let run = load_run(&transaction, run_id)?.ok_or(StoreError::RunNotFound)?;
        observation
            .event
            .validate(&run.scenario.budgets)
            .map_err(|error| StoreError::InvalidState(error.to_string()))?;
        let payload = validate_observation_shape(
            observation,
            &source.identity_digest,
            &source.event_source,
            &observation.event,
        )?;
        let digest = observation_digest(
            &source.identity_digest,
            observation.ordinal,
            &observation.cursor,
            &payload,
        );

        if observation.ordinal <= source.acknowledged_ordinal {
            let accepted = load_accepted(&transaction, run_id, observation.ordinal)?
                .ok_or(StoreError::SourceObservationMismatch)?;
            require_same(&accepted, observation, &digest, &payload)?;
            transaction.commit()?;
            return Ok(SourceOffer::DuplicateAcknowledged { ordinal: observation.ordinal });
        }
        if source.health != SourceHealth::Active {
            return Err(StoreError::SourceNotActive);
        }
        if let Some(pending) = load_pending(&transaction, run_id, observation.ordinal)? {
            require_same(&pending, observation, &digest, &payload)?;
            let (pending_items, pending_bytes) = pending_usage(&transaction, run_id)?;
            transaction.commit()?;
            return Ok(if observation.ordinal == source.acknowledged_ordinal + 1 {
                SourceOffer::Ready { ordinal: observation.ordinal }
            } else {
                SourceOffer::Buffered { pending_items, pending_bytes }
            });
        }
        reject_cursor_reuse(&transaction, run_id, observation)?;

        let payload_bytes = payload
            .len()
            .checked_add(observation.cursor.len())
            .ok_or(StoreError::InvalidSourceObservation("observation byte count overflow"))?;
        let payload_bytes = u64::try_from(payload_bytes)
            .map_err(|_| StoreError::InvalidSourceObservation("observation byte count overflow"))?;
        if payload_bytes > max_observation_bytes() {
            return Err(StoreError::InvalidSourceObservation(
                "observation exceeds the absolute byte limit",
            ));
        }
        let (pending_items, pending_bytes) = pending_usage(&transaction, run_id)?;
        let next_items = pending_items
            .checked_add(1)
            .ok_or(StoreError::InvalidSourceObservation("pending item count overflow"))?;
        let next_bytes = pending_bytes
            .checked_add(payload_bytes)
            .ok_or(StoreError::InvalidSourceObservation("pending byte count overflow"))?;
        let required_ordinal =
            source.acknowledged_ordinal.checked_add(1).ok_or(StoreError::CursorOutOfRange)?;
        let (future_items, future_bytes) = future_usage(&transaction, run_id, required_ordinal)?;
        let next_future_items = future_items
            .checked_add(u32::from(observation.ordinal > required_ordinal))
            .ok_or(StoreError::InvalidSourceObservation("future item count overflow"))?;
        let next_future_bytes = future_bytes
            .checked_add(if observation.ordinal > required_ordinal { payload_bytes } else { 0 })
            .ok_or(StoreError::InvalidSourceObservation("future byte count overflow"))?;
        if next_future_items > source.buffer_item_limit
            || next_future_bytes > source.buffer_byte_limit
        {
            return Ok(SourceOffer::Backpressure { pending_items, pending_bytes });
        }

        transaction.execute(
            "INSERT INTO source_pending_observations (
                run_id, ordinal, cursor, observation_digest, event_payload, payload_bytes
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                run_id,
                i64::try_from(observation.ordinal).map_err(|_| StoreError::CursorOutOfRange)?,
                observation.cursor,
                digest,
                payload,
                i64::try_from(payload_bytes).map_err(|_| StoreError::CursorOutOfRange)?,
            ],
        )?;
        transaction.commit()?;
        Ok(if observation.ordinal == source.acknowledged_ordinal + 1 {
            SourceOffer::Ready { ordinal: observation.ordinal }
        } else {
            SourceOffer::Buffered { pending_items: next_items, pending_bytes: next_bytes }
        })
    }

    /// Load durable cursor, health, and pressure facts after a restart.
    ///
    /// # Errors
    ///
    /// Returns an integrity or database error for malformed stored state.
    pub fn load_source_progress(&self, run_id: &str) -> Result<Option<SourceProgress>, StoreError> {
        let Some(source) = load_source(&self.connection, run_id)? else {
            return Ok(None);
        };
        Ok(Some(progress(&self.connection, run_id, &source)?))
    }

    /// Return the next buffered authority position, if it is gap-free and ready.
    ///
    /// # Errors
    ///
    /// Returns an integrity, encoding, source-health, or database error.
    pub fn next_ready_source_observation(
        &self,
        run_id: &str,
    ) -> Result<Option<SourceObservation>, StoreError> {
        let source = load_source(&self.connection, run_id)?.ok_or(StoreError::SourceNotFound)?;
        if source.health != SourceHealth::Active {
            return Err(StoreError::SourceNotActive);
        }
        let ordinal =
            source.acknowledged_ordinal.checked_add(1).ok_or(StoreError::CursorOutOfRange)?;
        let Some(stored) = load_pending(&self.connection, run_id, ordinal)? else {
            return Ok(None);
        };
        let observation = super::record::decode_observation(&source, stored)?;
        let run = load_run(&self.connection, run_id)?.ok_or(StoreError::RunNotFound)?;
        observation
            .event
            .validate(&run.scenario.budgets)
            .map_err(|error| StoreError::InvalidState(error.to_string()))?;
        let payload = validate_observation_shape(
            &observation,
            &source.identity_digest,
            &source.event_source,
            &observation.event,
        )?;
        let expected = observation_digest(
            &source.identity_digest,
            observation.ordinal,
            &observation.cursor,
            &payload,
        );
        let stored_digest: String = self.connection.query_row(
            "SELECT observation_digest FROM source_pending_observations
             WHERE run_id = ?1 AND ordinal = ?2",
            params![run_id, i64::try_from(ordinal).map_err(|_| StoreError::CursorOutOfRange)?],
            |row| row.get(0),
        )?;
        if stored_digest != expected {
            return Err(StoreError::SourceObservationMismatch);
        }
        Ok(Some(observation))
    }
}

fn require_same_source(
    stored: &super::record::StoredSource,
    manifest: &SourceManifest,
    identity_digest: &str,
) -> Result<(), StoreError> {
    if stored.identity_digest != identity_digest
        || stored.adapter_kind != manifest.adapter_kind
        || stored.protocol_version != manifest.protocol_version
        || stored.instance_id != manifest.instance_id
        || stored.generation != manifest.generation
        || stored.normalizer_digest != manifest.normalizer_digest
        || stored.event_source != manifest.event_source
        || stored.buffer_item_limit != manifest.buffer_item_limit
        || stored.buffer_byte_limit != manifest.buffer_byte_limit
    {
        return Err(StoreError::SourceIdentityConflict);
    }
    Ok(())
}

fn require_same(
    stored: &StoredObservation,
    offered: &SourceObservation,
    digest: &str,
    payload: &[u8],
) -> Result<(), StoreError> {
    if stored.ordinal == offered.ordinal
        && stored.cursor == offered.cursor
        && stored.digest == digest
        && stored.event_payload == payload
    {
        Ok(())
    } else {
        Err(StoreError::SourceObservationMismatch)
    }
}

fn reject_cursor_reuse(
    connection: &rusqlite::Connection,
    run_id: &str,
    observation: &SourceObservation,
) -> Result<(), StoreError> {
    let existing: Option<i64> = connection
        .query_row(
            "SELECT ordinal FROM source_pending_observations
             WHERE run_id = ?1 AND cursor = ?2
             UNION ALL
             SELECT ordinal FROM source_observations
             WHERE run_id = ?1 AND cursor = ?2
             LIMIT 1",
            params![run_id, observation.cursor],
            |row| row.get(0),
        )
        .optional()?;
    if existing.is_some() { Err(StoreError::SourceObservationMismatch) } else { Ok(()) }
}
