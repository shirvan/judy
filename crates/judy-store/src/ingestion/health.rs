//! Durable source completion/gap state and bounded diagnostic heartbeat.
//!
//! Completion is authoritative source metadata. Heartbeats are not: they help
//! a supervisor decide when to replace a worker or collector, but can never
//! prove that an absent event did not happen or that a source is gap-free.

use rusqlite::{OptionalExtension, TransactionBehavior, params};

use crate::{Ledger, SourceHealth, SourceHeartbeat, StoreError};

use super::identity::source_authority_digest;
use super::record::{load_source, pending_usage};

impl Ledger {
    /// Seal one source as complete or durably non-green with a cursor gap.
    ///
    /// The declared final ordinal comes from the identified source's
    /// authoritative end marker. Judy never infers completion from an idle poll
    /// or heartbeat. Once finalized, the source cannot accept more deliveries.
    ///
    /// # Errors
    ///
    /// Returns an inconsistency, source-state, cursor-range, or database error.
    pub fn finalize_source(
        &mut self,
        run_id: &str,
        declared_final_ordinal: u64,
    ) -> Result<SourceHealth, StoreError> {
        let transaction =
            self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let source = load_source(&transaction, run_id)?.ok_or(StoreError::SourceNotFound)?;
        super::record::progress(&transaction, run_id, &source)?;
        if source.health != SourceHealth::Active {
            let stored_final = match source.health {
                SourceHealth::Complete { final_ordinal } => final_ordinal,
                SourceHealth::Gap { declared_final_ordinal, .. } => declared_final_ordinal,
                SourceHealth::Active => unreachable!(),
            };
            if stored_final == declared_final_ordinal {
                transaction.commit()?;
                return Ok(source.health);
            }
            return Err(StoreError::InvalidSourceFinalization(
                "source end marker changed after finalization",
            ));
        }
        if declared_final_ordinal < source.acknowledged_ordinal {
            return Err(StoreError::InvalidSourceFinalization(
                "final ordinal is behind the acknowledged cursor",
            ));
        }
        let first_buffered: Option<i64> = transaction.query_row(
            "SELECT min(ordinal) FROM source_pending_observations WHERE run_id = ?1",
            [run_id],
            |row| row.get(0),
        )?;
        let last_buffered: Option<i64> = transaction.query_row(
            "SELECT max(ordinal) FROM source_pending_observations WHERE run_id = ?1",
            [run_id],
            |row| row.get(0),
        )?;
        if last_buffered.is_some_and(|value| {
            u64::try_from(value).is_err()
                || u64::try_from(value).is_ok_and(|v| v > declared_final_ordinal)
        }) {
            return Err(StoreError::InvalidSourceFinalization(
                "buffer contains an ordinal beyond the declared end",
            ));
        }
        let (pending_items, _) = pending_usage(&transaction, run_id)?;
        let health = if source.acknowledged_ordinal == declared_final_ordinal && pending_items == 0
        {
            SourceHealth::Complete { final_ordinal: declared_final_ordinal }
        } else {
            SourceHealth::Gap {
                expected_ordinal: source
                    .acknowledged_ordinal
                    .checked_add(1)
                    .ok_or(StoreError::CursorOutOfRange)?,
                first_buffered_ordinal: first_buffered
                    .map(|value| u64::try_from(value).map_err(|_| StoreError::CursorOutOfRange))
                    .transpose()?,
                declared_final_ordinal,
            }
        };
        let (status, gap_expected, gap_first) = match health {
            SourceHealth::Complete { .. } => ("complete", None, None),
            SourceHealth::Gap { expected_ordinal, first_buffered_ordinal, .. } => (
                "gap",
                Some(i64::try_from(expected_ordinal).map_err(|_| StoreError::CursorOutOfRange)?),
                first_buffered_ordinal
                    .map(|value| i64::try_from(value).map_err(|_| StoreError::CursorOutOfRange))
                    .transpose()?,
            ),
            SourceHealth::Active => unreachable!(),
        };
        transaction.execute(
            "UPDATE ingestion_sources
             SET health = ?1, declared_final_ordinal = ?2,
                 gap_expected_ordinal = ?3, gap_first_buffered_ordinal = ?4
             WHERE run_id = ?5 AND health = 'active'",
            params![
                status,
                i64::try_from(declared_final_ordinal).map_err(|_| StoreError::CursorOutOfRange)?,
                gap_expected,
                gap_first,
                run_id,
            ],
        )?;
        transaction.commit()?;
        Ok(health)
    }

    /// Retain only the latest bounded liveness diagnostic for one source.
    ///
    /// Repeating the exact same sequence/value is idempotent. Reusing or
    /// regressing a sequence with different content is rejected. This method
    /// never advances the acknowledged source cursor or checkpoint pointer.
    ///
    /// # Errors
    ///
    /// Returns a bounds, sequence-reuse, source-registration, or database error.
    pub fn record_source_heartbeat(
        &mut self,
        run_id: &str,
        heartbeat: &SourceHeartbeat,
    ) -> Result<(), StoreError> {
        if heartbeat.sequence == 0 {
            return Err(StoreError::InvalidSourceObservation(
                "heartbeat sequence must be one-based",
            ));
        }
        if heartbeat.diagnostic.len() > 512 || heartbeat.diagnostic.chars().any(char::is_control) {
            return Err(StoreError::InvalidSourceObservation(
                "heartbeat diagnostic is oversized or control text",
            ));
        }
        let transaction =
            self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        load_source(&transaction, run_id)?.ok_or(StoreError::SourceNotFound)?;
        let existing: Option<(i64, i64, String)> = transaction
            .query_row(
                "SELECT heartbeat_sequence, observed_ordinal, diagnostic
                 FROM source_heartbeats WHERE run_id = ?1",
                [run_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        if let Some((sequence, observed, diagnostic)) = existing {
            let sequence =
                u64::try_from(sequence).map_err(|_| StoreError::SourceHeartbeatMismatch)?;
            let observed =
                u64::try_from(observed).map_err(|_| StoreError::SourceHeartbeatMismatch)?;
            if sequence == heartbeat.sequence
                && observed == heartbeat.observed_ordinal
                && diagnostic == heartbeat.diagnostic
            {
                transaction.commit()?;
                return Ok(());
            }
            if heartbeat.sequence <= sequence {
                return Err(StoreError::SourceHeartbeatMismatch);
            }
        }
        transaction.execute(
            "INSERT INTO source_heartbeats (
                run_id, heartbeat_sequence, observed_ordinal, diagnostic
             ) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(run_id) DO UPDATE SET
                heartbeat_sequence = excluded.heartbeat_sequence,
                observed_ordinal = excluded.observed_ordinal,
                diagnostic = excluded.diagnostic",
            params![
                run_id,
                i64::try_from(heartbeat.sequence).map_err(|_| StoreError::CursorOutOfRange)?,
                i64::try_from(heartbeat.observed_ordinal)
                    .map_err(|_| StoreError::CursorOutOfRange)?,
                heartbeat.diagnostic,
            ],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Load the latest diagnostic heartbeat without treating it as authority.
    ///
    /// # Errors
    ///
    /// Returns an integrity or database error for malformed stored values.
    pub fn load_source_heartbeat(
        &self,
        run_id: &str,
    ) -> Result<Option<SourceHeartbeat>, StoreError> {
        let raw: Option<(i64, i64, String)> = self
            .connection
            .query_row(
                "SELECT heartbeat_sequence, observed_ordinal, diagnostic
                 FROM source_heartbeats WHERE run_id = ?1",
                [run_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        raw.map(|(sequence, observed_ordinal, diagnostic)| {
            Ok(SourceHeartbeat {
                sequence: u64::try_from(sequence)
                    .map_err(|_| StoreError::SourceHeartbeatMismatch)?,
                observed_ordinal: u64::try_from(observed_ordinal)
                    .map_err(|_| StoreError::SourceHeartbeatMismatch)?,
                diagnostic,
            })
        })
        .transpose()
    }

    /// Derive the canonical authority bound into an identified-source proof.
    ///
    /// Returns `None` for a finite run with no registered source. An active or
    /// gapped source fails rather than producing a digest that could authorize
    /// a terminal result.
    ///
    /// # Errors
    ///
    /// Returns an integrity, health, cursor, or database error.
    pub fn load_source_authority_digest(&self, run_id: &str) -> Result<Option<String>, StoreError> {
        source_authority_digest_for_run(&self.connection, run_id)
    }
}

/// Independently rederive final source authority inside terminal transactions.
pub fn source_authority_digest_for_run(
    connection: &rusqlite::Connection,
    run_id: &str,
) -> Result<Option<String>, StoreError> {
    let Some(source) = load_source(connection, run_id)? else {
        return Ok(None);
    };
    let progress = super::record::progress(connection, run_id, &source)?;
    let SourceHealth::Complete { final_ordinal } = progress.health else {
        return Err(StoreError::InvalidSourceFinalization(
            "terminal proof requires a complete identified source",
        ));
    };
    if progress.acknowledged_ordinal != final_ordinal {
        return Err(StoreError::InvalidSourceFinalization(
            "complete source ordinal differs from its acknowledged cursor",
        ));
    }
    Ok(Some(source_authority_digest(
        &progress.source_identity_digest,
        progress.acknowledged_ordinal,
        progress.acknowledged_cursor.as_deref(),
        progress.acknowledged_observation_digest.as_deref(),
        progress.acknowledged_authority_head.as_deref(),
        final_ordinal,
    )))
}
