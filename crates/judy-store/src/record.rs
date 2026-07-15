//! Decoding and independent validation of durable run/checkpoint rows.
//!
//! SQL constraints reject many malformed writes, but load never treats them as
//! proof. It recomputes scenario, checkpoint, tape, and hidden-state identities
//! from strict typed payloads and compares every duplicated lookup column before
//! recovery receives a value.

use judy_core::{RunCheckpoint, scenario_digest, scenario_state_digest};
use judy_schema::{GenericScenario, ScenarioState};
use rusqlite::{Connection, OptionalExtension};

use crate::{CheckpointPosition, StoreError, schema::CHECKPOINT_FORMAT_VERSION};

const CHECKPOINT_ID_DOMAIN: &[u8] = b"judy-durable-checkpoint-v1\0";
const CHECKPOINT_LINEAGE_DOMAIN: &[u8] = b"judy-checkpoint-lineage-v1\0";

/// Stored scenario context needed to validate complete reducer state.
#[derive(Debug)]
pub struct RunContext {
    pub run_id: String,
    pub scenario: GenericScenario,
    pub case_id: String,
    pub seed: String,
}

/// Fully validated immutable row used by stage, publish, and recovery.
#[derive(Debug)]
pub struct StoredCheckpoint {
    pub parent_id: Option<String>,
    pub position: CheckpointPosition,
    pub checkpoint: RunCheckpoint,
    pub state: ScenarioState,
    pub state_digest: String,
}

/// Parent edge verified independently from the candidate's mutable payload bytes.
///
/// Recovery reads this small envelope first. Only a link whose run, checkpoint,
/// parent, and domain-separated digest agree may authorize movement to an older
/// row after full candidate validation fails.
#[derive(Debug, Eq, PartialEq)]
pub struct CheckpointLink {
    pub parent_id: Option<String>,
}

#[derive(Debug)]
struct RawCheckpoint {
    checkpoint_id: String,
    run_id: String,
    parent_id: Option<String>,
    lineage_digest: String,
    format_version: i64,
    evidence_cursor: i64,
    evidence_head: String,
    replay_cursor: i64,
    replay_head: String,
    checkpoint_payload: Vec<u8>,
    state_digest: String,
    state_payload: Vec<u8>,
}

/// Load and validate the scenario authority registered for one run.
pub fn load_run(connection: &Connection, run_id: &str) -> Result<Option<RunContext>, StoreError> {
    let row = connection
        .query_row(
            "SELECT scenario_digest, scenario_payload, case_id, seed
             FROM runs WHERE run_id = ?1",
            [run_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Vec<u8>>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            },
        )
        .optional()?;
    let Some((stored_digest, payload, case_id, seed)) = row else {
        return Ok(None);
    };
    let scenario: GenericScenario = serde_json::from_slice(&payload)?;
    scenario.validate().map_err(|error| StoreError::InvalidScenario(error.to_string()))?;
    if scenario_digest(&scenario)? != stored_digest {
        return Err(StoreError::InvalidCheckpoint("scenario payload digest mismatch"));
    }
    Ok(Some(RunContext { run_id: run_id.to_owned(), scenario, case_id, seed }))
}

/// Read the sole authoritative checkpoint pointer for a run.
pub fn current_publication(
    connection: &Connection,
    run_id: &str,
) -> Result<Option<String>, StoreError> {
    Ok(connection
        .query_row(
            "SELECT checkpoint_id FROM checkpoint_publications WHERE run_id = ?1",
            [run_id],
            |row| row.get(0),
        )
        .optional()?)
}

/// Load a row and independently validate every payload and duplicated binding.
pub fn load_and_validate_checkpoint(
    connection: &Connection,
    checkpoint_id: &str,
    run: &RunContext,
) -> Result<StoredCheckpoint, StoreError> {
    let raw = connection
        .query_row(
            "SELECT checkpoint_id, run_id, parent_id, lineage_digest,
                    format_version, evidence_cursor, evidence_head,
                    replay_cursor, replay_head, checkpoint_payload,
                    state_digest, state_payload
             FROM checkpoints WHERE checkpoint_id = ?1",
            [checkpoint_id],
            |row| {
                Ok(RawCheckpoint {
                    checkpoint_id: row.get(0)?,
                    run_id: row.get(1)?,
                    parent_id: row.get(2)?,
                    lineage_digest: row.get(3)?,
                    format_version: row.get(4)?,
                    evidence_cursor: row.get(5)?,
                    evidence_head: row.get(6)?,
                    replay_cursor: row.get(7)?,
                    replay_head: row.get(8)?,
                    checkpoint_payload: row.get(9)?,
                    state_digest: row.get(10)?,
                    state_payload: row.get(11)?,
                })
            },
        )
        .optional()?
        .ok_or(StoreError::InvalidCheckpoint("checkpoint row is missing"))?;
    validate_checkpoint_link_fields(
        checkpoint_id,
        &raw.checkpoint_id,
        &raw.run_id,
        raw.parent_id.as_deref(),
        &raw.lineage_digest,
        &run.run_id,
    )?;
    if raw.format_version != CHECKPOINT_FORMAT_VERSION {
        return Err(StoreError::InvalidCheckpoint("checkpoint format version mismatch"));
    }
    if raw.run_id != run.run_id {
        return Err(StoreError::InvalidCheckpoint("checkpoint run binding mismatch"));
    }
    if durable_checkpoint_id(&raw.checkpoint_payload, &raw.state_payload) != raw.checkpoint_id {
        return Err(StoreError::InvalidCheckpoint("checkpoint content digest mismatch"));
    }
    let checkpoint: RunCheckpoint = serde_json::from_slice(&raw.checkpoint_payload)?;
    let position = CheckpointPosition::from_checkpoint(&checkpoint)?;
    if position.run_id() != raw.run_id
        || sqlite_cursor(position.evidence_cursor())? != raw.evidence_cursor
        || position.evidence_head() != raw.evidence_head
        || sqlite_cursor(position.replay_cursor())? != raw.replay_cursor
        || position.replay_head() != raw.replay_head
    {
        return Err(StoreError::InvalidCheckpoint("checkpoint SQL metadata mismatch"));
    }
    let state: ScenarioState = serde_json::from_slice(&raw.state_payload)?;
    state
        .validate(&run.scenario, &run.case_id, &run.seed)
        .map_err(|error| StoreError::InvalidState(error.to_string()))?;
    if scenario_state_digest(&state)? != raw.state_digest {
        return Err(StoreError::InvalidCheckpoint("scenario state digest mismatch"));
    }
    Ok(StoredCheckpoint {
        parent_id: raw.parent_id,
        position,
        checkpoint,
        state,
        state_digest: raw.state_digest,
    })
}

/// Read and authenticate only the parent edge needed by fallback traversal.
///
/// This function intentionally does not decode candidate payloads. Corrupt
/// payload bytes must not make their adjacent parent edge unreadable, while a
/// corrupt parent/run/link field must stop traversal before it can redirect
/// recovery to an unrelated but otherwise valid checkpoint.
pub fn load_checkpoint_link(
    connection: &Connection,
    checkpoint_id: &str,
    expected_run_id: &str,
) -> Result<CheckpointLink, StoreError> {
    let raw = connection
        .query_row(
            "SELECT checkpoint_id, run_id, parent_id, lineage_digest
             FROM checkpoints WHERE checkpoint_id = ?1",
            [checkpoint_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, String>(3)?,
                ))
            },
        )
        .optional()?
        .ok_or(StoreError::InvalidCheckpointLineage("checkpoint row is missing"))?;
    validate_checkpoint_link_fields(
        checkpoint_id,
        &raw.0,
        &raw.1,
        raw.2.as_deref(),
        &raw.3,
        expected_run_id,
    )?;
    Ok(CheckpointLink { parent_id: raw.2 })
}

fn validate_checkpoint_link_fields(
    requested_checkpoint_id: &str,
    stored_checkpoint_id: &str,
    stored_run_id: &str,
    stored_parent_id: Option<&str>,
    stored_lineage_digest: &str,
    expected_run_id: &str,
) -> Result<(), StoreError> {
    if stored_checkpoint_id != requested_checkpoint_id {
        return Err(StoreError::InvalidCheckpointLineage("checkpoint lookup identity mismatch"));
    }
    if stored_run_id != expected_run_id {
        return Err(StoreError::InvalidCheckpointLineage("checkpoint run binding mismatch"));
    }
    if stored_parent_id == Some(stored_checkpoint_id) {
        return Err(StoreError::InvalidCheckpointLineage("checkpoint names itself as parent"));
    }
    if checkpoint_lineage_digest(stored_run_id, stored_parent_id, stored_checkpoint_id)
        != stored_lineage_digest
    {
        return Err(StoreError::InvalidCheckpointLineage("checkpoint lineage digest mismatch"));
    }
    Ok(())
}

/// Bind both typed payloads with explicit lengths into one immutable row ID.
pub fn durable_checkpoint_id(checkpoint_payload: &[u8], state_payload: &[u8]) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(CHECKPOINT_ID_DOMAIN);
    for payload in [checkpoint_payload, state_payload] {
        hasher.update(&(payload.len() as u64).to_be_bytes());
        hasher.update(payload);
    }
    hasher.finalize().to_hex().to_string()
}

/// Bind one immutable checkpoint identity to its run and captured parent.
///
/// The payload digest (`checkpoint_id`) remains separate so a payload bit flip
/// can be distinguished from a parent-link bit flip. That distinction is what
/// lets recovery safely follow an intact parent when candidate bytes are bad.
pub fn checkpoint_lineage_digest(
    run_id: &str,
    parent_id: Option<&str>,
    checkpoint_id: &str,
) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(CHECKPOINT_LINEAGE_DOMAIN);
    hash_string(&mut hasher, run_id);
    match parent_id {
        Some(parent_id) => {
            hasher.update(&[1]);
            hash_string(&mut hasher, parent_id);
        }
        None => {
            hasher.update(&[0]);
        }
    }
    hash_string(&mut hasher, checkpoint_id);
    hasher.finalize().to_hex().to_string()
}

fn hash_string(hasher: &mut blake3::Hasher, value: &str) {
    hasher.update(&(value.len() as u64).to_be_bytes());
    hasher.update(value.as_bytes());
}

/// Convert a core cursor without allowing signed wrap in SQL comparisons.
pub fn sqlite_cursor(cursor: u64) -> Result<i64, StoreError> {
    i64::try_from(cursor).map_err(|_| StoreError::CursorOutOfRange)
}
