//! Small SQL row decoders shared by ingestion operations.

use judy_schema::NormalizedEvent;
use rusqlite::{Connection, OptionalExtension};

use crate::{SourceHealth, SourceObservation, SourceProgress, StoreError};

use super::identity::{next_source_authority_head, observation_digest};

#[derive(Debug)]
pub(super) struct StoredSource {
    pub identity_digest: String,
    pub adapter_kind: String,
    pub protocol_version: u32,
    pub instance_id: String,
    pub generation: String,
    pub normalizer_digest: String,
    pub event_source: String,
    pub buffer_item_limit: u32,
    pub buffer_byte_limit: u64,
    pub acknowledged_ordinal: u64,
    pub acknowledged_cursor: Option<String>,
    pub acknowledged_digest: Option<String>,
    pub acknowledged_authority_head: Option<String>,
    pub health: SourceHealth,
}

#[derive(Debug)]
pub(super) struct StoredObservation {
    pub ordinal: u64,
    pub cursor: String,
    pub digest: String,
    pub event_payload: Vec<u8>,
    pub checkpoint_id: Option<String>,
    pub authority_head: Option<String>,
}

pub(super) fn load_source(
    connection: &Connection,
    run_id: &str,
) -> Result<Option<StoredSource>, StoreError> {
    let raw = connection
        .query_row(
            "SELECT identity_digest, adapter_kind, protocol_version,
                    instance_id, generation, normalizer_digest, event_source,
                    buffer_item_limit, buffer_byte_limit, acknowledged_ordinal,
                    acknowledged_cursor, acknowledged_digest,
                    acknowledged_authority_head, health,
                    declared_final_ordinal, gap_expected_ordinal,
                    gap_first_buffered_ordinal
             FROM ingestion_sources WHERE run_id = ?1",
            [run_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, i64>(7)?,
                    row.get::<_, i64>(8)?,
                    row.get::<_, i64>(9)?,
                    row.get::<_, Option<String>>(10)?,
                    row.get::<_, Option<String>>(11)?,
                    row.get::<_, Option<String>>(12)?,
                    row.get::<_, String>(13)?,
                    row.get::<_, Option<i64>>(14)?,
                    row.get::<_, Option<i64>>(15)?,
                    row.get::<_, Option<i64>>(16)?,
                ))
            },
        )
        .optional()?;
    let Some(raw) = raw else {
        return Ok(None);
    };
    let health = match raw.13.as_str() {
        "active" => SourceHealth::Active,
        "complete" => SourceHealth::Complete {
            final_ordinal: from_sql_u64(raw.14, "complete source final ordinal")?,
        },
        "gap" => SourceHealth::Gap {
            expected_ordinal: from_sql_u64(raw.15, "gap expected ordinal")?,
            first_buffered_ordinal: raw
                .16
                .map(|value| from_sql_nonnegative(value, "gap buffered ordinal"))
                .transpose()?,
            declared_final_ordinal: from_sql_u64(raw.14, "gap final ordinal")?,
        },
        _ => return Err(StoreError::InvalidSourceObservation("stored source health is unknown")),
    };
    Ok(Some(StoredSource {
        identity_digest: raw.0,
        adapter_kind: raw.1,
        protocol_version: u32::try_from(raw.2)
            .map_err(|_| StoreError::InvalidSourceManifest("stored protocolVersion"))?,
        instance_id: raw.3,
        generation: raw.4,
        normalizer_digest: raw.5,
        event_source: raw.6,
        buffer_item_limit: u32::try_from(raw.7)
            .map_err(|_| StoreError::InvalidSourceManifest("stored bufferItemLimit"))?,
        buffer_byte_limit: from_sql_nonnegative(raw.8, "stored buffer byte limit")?,
        acknowledged_ordinal: from_sql_nonnegative(raw.9, "acknowledged ordinal")?,
        acknowledged_cursor: raw.10,
        acknowledged_digest: raw.11,
        acknowledged_authority_head: raw.12,
        health,
    }))
}

pub(super) fn load_pending(
    connection: &Connection,
    run_id: &str,
    ordinal: u64,
) -> Result<Option<StoredObservation>, StoreError> {
    load_observation(connection, "source_pending_observations", run_id, ordinal, false)
}

pub(super) fn load_accepted(
    connection: &Connection,
    run_id: &str,
    ordinal: u64,
) -> Result<Option<StoredObservation>, StoreError> {
    load_observation(connection, "source_observations", run_id, ordinal, true)
}

fn load_observation(
    connection: &Connection,
    table: &str,
    run_id: &str,
    ordinal: u64,
    has_checkpoint: bool,
) -> Result<Option<StoredObservation>, StoreError> {
    let ordinal = i64::try_from(ordinal).map_err(|_| StoreError::CursorOutOfRange)?;
    // `table` is selected only by the two private constant callers above; no
    // untrusted identifier is interpolated into SQL.
    let sql = if has_checkpoint {
        format!(
            "SELECT ordinal, cursor, observation_digest, event_payload, checkpoint_id, authority_head
             FROM {table} WHERE run_id = ?1 AND ordinal = ?2"
        )
    } else {
        format!(
            "SELECT ordinal, cursor, observation_digest, event_payload, NULL, NULL
             FROM {table} WHERE run_id = ?1 AND ordinal = ?2"
        )
    };
    Ok(connection
        .query_row(&sql, rusqlite::params![run_id, ordinal], |row| {
            Ok(StoredObservation {
                ordinal: u64::try_from(row.get::<_, i64>(0)?)
                    .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(0, i64::MIN))?,
                cursor: row.get(1)?,
                digest: row.get(2)?,
                event_payload: row.get(3)?,
                checkpoint_id: row.get(4)?,
                authority_head: row.get(5)?,
            })
        })
        .optional()?)
}

pub(super) fn pending_usage(
    connection: &Connection,
    run_id: &str,
) -> Result<(u32, u64), StoreError> {
    let (items, bytes): (i64, i64) = connection.query_row(
        "SELECT count(*), coalesce(sum(payload_bytes), 0)
         FROM source_pending_observations WHERE run_id = ?1",
        [run_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok((
        u32::try_from(items)
            .map_err(|_| StoreError::InvalidSourceObservation("pending item count is invalid"))?,
        from_sql_nonnegative(bytes, "pending byte count")?,
    ))
}

/// Count only observations strictly beyond the currently required ordinal.
///
/// The required observation owns a separate single-item slot. Otherwise future
/// deliveries could consume the whole buffer and backpressure the very record
/// needed to close the gap, permanently deadlocking ingestion.
pub(super) fn future_usage(
    connection: &Connection,
    run_id: &str,
    required_ordinal: u64,
) -> Result<(u32, u64), StoreError> {
    let required = i64::try_from(required_ordinal).map_err(|_| StoreError::CursorOutOfRange)?;
    let (items, bytes): (i64, i64) = connection.query_row(
        "SELECT count(*), coalesce(sum(payload_bytes), 0)
         FROM source_pending_observations
         WHERE run_id = ?1 AND ordinal > ?2",
        rusqlite::params![run_id, required],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok((
        u32::try_from(items)
            .map_err(|_| StoreError::InvalidSourceObservation("future item count is invalid"))?,
        from_sql_nonnegative(bytes, "future byte count")?,
    ))
}

pub(super) fn progress(
    connection: &Connection,
    run_id: &str,
    source: &StoredSource,
) -> Result<SourceProgress, StoreError> {
    let (pending_items, pending_bytes) = pending_usage(connection, run_id)?;
    validate_acknowledged_prefix(connection, run_id, source)?;
    let first_pending: Option<i64> = connection.query_row(
        "SELECT min(ordinal) FROM source_pending_observations WHERE run_id = ?1",
        [run_id],
        |row| row.get(0),
    )?;
    if first_pending.is_some_and(|ordinal| {
        u64::try_from(ordinal).map_or(true, |ordinal| ordinal <= source.acknowledged_ordinal)
    }) {
        return Err(StoreError::SourceObservationMismatch);
    }
    match source.health {
        SourceHealth::Active => {}
        SourceHealth::Complete { final_ordinal }
            if final_ordinal == source.acknowledged_ordinal && pending_items == 0 => {}
        SourceHealth::Gap { expected_ordinal, .. }
            if expected_ordinal == source.acknowledged_ordinal + 1 => {}
        SourceHealth::Complete { .. } | SourceHealth::Gap { .. } => {
            return Err(StoreError::InvalidSourceFinalization(
                "stored source health disagrees with acknowledged progress",
            ));
        }
    }
    Ok(SourceProgress {
        source_identity_digest: source.identity_digest.clone(),
        acknowledged_ordinal: source.acknowledged_ordinal,
        acknowledged_cursor: source.acknowledged_cursor.clone(),
        acknowledged_observation_digest: source.acknowledged_digest.clone(),
        acknowledged_authority_head: source.acknowledged_authority_head.clone(),
        health: source.health.clone(),
        pending_items,
        pending_bytes,
    })
}

fn validate_acknowledged_prefix(
    connection: &Connection,
    run_id: &str,
    source: &StoredSource,
) -> Result<(), StoreError> {
    let (count, first, last): (i64, Option<i64>, Option<i64>) = connection.query_row(
        "SELECT count(*), min(ordinal), max(ordinal)
         FROM source_observations WHERE run_id = ?1",
        [run_id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    let count = from_sql_nonnegative(count, "accepted observation count")?;
    if source.acknowledged_ordinal == 0 {
        if count != 0
            || first.is_some()
            || last.is_some()
            || source.acknowledged_cursor.is_some()
            || source.acknowledged_digest.is_some()
            || source.acknowledged_authority_head.is_some()
        {
            return Err(StoreError::SourceObservationMismatch);
        }
        return Ok(());
    }
    if count != source.acknowledged_ordinal
        || first != Some(1)
        || last.and_then(|value| u64::try_from(value).ok()) != Some(source.acknowledged_ordinal)
    {
        return Err(StoreError::SourceObservationMismatch);
    }
    let mut statement = connection.prepare(
        "SELECT ordinal, cursor, observation_digest, event_payload, checkpoint_id, authority_head
         FROM source_observations WHERE run_id = ?1 ORDER BY ordinal",
    )?;
    let mut rows = statement.query([run_id])?;
    let mut expected_ordinal = 1_u64;
    let mut expected_authority_head: Option<String> = None;
    while let Some(row) = rows.next()? {
        let ordinal = u64::try_from(row.get::<_, i64>(0)?)
            .map_err(|_| StoreError::SourceObservationMismatch)?;
        let cursor: String = row.get(1)?;
        let stored_digest: String = row.get(2)?;
        let payload: Vec<u8> = row.get(3)?;
        let checkpoint_id: String = row.get(4)?;
        let stored_authority_head: String = row.get(5)?;
        let event: NormalizedEvent = serde_json::from_slice(&payload)?;
        let canonical = serde_json::to_vec(&event)?;
        let expected_digest =
            observation_digest(&source.identity_digest, ordinal, &cursor, &canonical);
        let next_authority_head = next_source_authority_head(
            &source.identity_digest,
            expected_authority_head.as_deref(),
            ordinal,
            &cursor,
            &expected_digest,
        );
        let event_source_matches = event.source == source.event_source;
        if ordinal != expected_ordinal
            || !event_source_matches
            || payload != canonical
            || stored_digest != expected_digest
            || stored_authority_head != next_authority_head
            || checkpoint_id.is_empty()
        {
            return Err(StoreError::SourceObservationMismatch);
        }
        expected_authority_head = Some(next_authority_head);
        expected_ordinal = expected_ordinal.checked_add(1).ok_or(StoreError::CursorOutOfRange)?;
    }
    let accepted = load_accepted(connection, run_id, source.acknowledged_ordinal)?
        .ok_or(StoreError::SourceObservationMismatch)?;
    if source.acknowledged_cursor.as_deref() != Some(accepted.cursor.as_str())
        || source.acknowledged_digest.as_deref() != Some(accepted.digest.as_str())
        || source.acknowledged_authority_head.as_deref() != accepted.authority_head.as_deref()
        || source.acknowledged_authority_head.as_deref() != expected_authority_head.as_deref()
        || accepted.checkpoint_id.is_none()
    {
        return Err(StoreError::SourceObservationMismatch);
    }
    Ok(())
}

pub(super) fn decode_observation(
    source: &StoredSource,
    stored: StoredObservation,
) -> Result<SourceObservation, StoreError> {
    let event: NormalizedEvent = serde_json::from_slice(&stored.event_payload)?;
    Ok(SourceObservation {
        source_identity_digest: source.identity_digest.clone(),
        ordinal: stored.ordinal,
        cursor: stored.cursor,
        event,
    })
}

fn from_sql_u64(value: Option<i64>, name: &'static str) -> Result<u64, StoreError> {
    value
        .ok_or(StoreError::InvalidSourceObservation(name))
        .and_then(|value| from_sql_nonnegative(value, name))
}

fn from_sql_nonnegative(value: i64, name: &'static str) -> Result<u64, StoreError> {
    u64::try_from(value).map_err(|_| StoreError::InvalidSourceObservation(name))
}
