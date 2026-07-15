//! Atomic publication and independent loading of terminal verification proofs.
//!
//! A checkpoint acknowledges reducer history; it does not say that a fresh
//! worker replayed that history or that Rust accepted the final outcome. This
//! module records those terminal facts in one immutable per-run row only after
//! the runner crosses independent replay. On restart every duplicated field is
//! rederived from the current checkpoint. The row is durable evidence of the
//! prior boundary, never permission to skip fresh semantic replay.

use judy_core::{derive_proof_id, derive_terminal_outcome};
use judy_schema::ScenarioDispatch;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use crate::{
    Ledger, PublishedTerminalProof, StoreError,
    record::{current_publication, load_and_validate_checkpoint, load_run, sqlite_cursor},
};

const TERMINAL_PROOF_FORMAT_VERSION: i64 = 1;

impl Ledger {
    /// Atomically publish the proof derived from the current terminal checkpoint.
    ///
    /// The caller supplies only identities. The store independently validates
    /// the current checkpoint, terminal dispatch/state, outcome, tape heads, and
    /// proof identity before inserting an immutable row. Repeating the exact
    /// publication is idempotent.
    ///
    /// # Errors
    ///
    /// Returns an error when the run/checkpoint is absent or non-current, the
    /// checkpoint is not terminal, an existing proof conflicts, or `SQLite`
    /// cannot commit the complete row.
    pub fn publish_terminal_proof(
        &mut self,
        run_id: &str,
        checkpoint_id: &str,
    ) -> Result<PublishedTerminalProof, StoreError> {
        self.publish_terminal_proof_inner(run_id, checkpoint_id, || Ok(()), || Ok(()))
    }

    /// Load and independently rederive a run's immutable terminal proof.
    ///
    /// A returned proof remains subject to fresh-worker replay by the runner.
    /// This loader proves only that the stored row is complete and agrees with
    /// the still-current, fully validated terminal checkpoint.
    ///
    /// # Errors
    ///
    /// Returns an error for a corrupt row, a non-current checkpoint binding,
    /// invalid terminal semantics, or an operational database failure.
    pub fn load_terminal_proof(
        &self,
        run_id: &str,
    ) -> Result<Option<PublishedTerminalProof>, StoreError> {
        let Some(raw) = load_raw_terminal_proof(&self.connection, run_id)? else {
            return Ok(None);
        };
        let expected = derive_current_terminal_proof(&self.connection, run_id, &raw.checkpoint_id)?;
        validate_raw_terminal_proof(&raw, &expected)?;
        Ok(Some(expected))
    }

    /// Deterministic P03 seam after the complete row write but before commit.
    #[cfg(test)]
    pub(crate) fn publish_terminal_proof_with_probe(
        &mut self,
        run_id: &str,
        checkpoint_id: &str,
        before_commit: impl FnOnce() -> Result<(), StoreError>,
    ) -> Result<PublishedTerminalProof, StoreError> {
        self.publish_terminal_proof_inner(run_id, checkpoint_id, before_commit, || Ok(()))
    }

    /// Deterministic lost-acknowledgement seam after terminal commit succeeds.
    #[cfg(test)]
    pub(crate) fn publish_terminal_proof_with_after_commit_probe(
        &mut self,
        run_id: &str,
        checkpoint_id: &str,
        after_commit: impl FnOnce() -> Result<(), StoreError>,
    ) -> Result<PublishedTerminalProof, StoreError> {
        self.publish_terminal_proof_inner(run_id, checkpoint_id, || Ok(()), after_commit)
    }

    fn publish_terminal_proof_inner(
        &mut self,
        run_id: &str,
        checkpoint_id: &str,
        before_commit: impl FnOnce() -> Result<(), StoreError>,
        after_commit: impl FnOnce() -> Result<(), StoreError>,
    ) -> Result<PublishedTerminalProof, StoreError> {
        let transaction =
            self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let expected = derive_current_terminal_proof(&transaction, run_id, checkpoint_id)?;
        transaction.execute(
            "INSERT OR IGNORE INTO terminal_proofs (
                run_id, checkpoint_id, format_version,
                evidence_cursor, evidence_head, replay_cursor, replay_head,
                state_digest, source_authority_digest, proof_id, replay_verified, outcome
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 1, ?11)",
            params![
                expected.run_id,
                expected.checkpoint_id,
                TERMINAL_PROOF_FORMAT_VERSION,
                sqlite_cursor(expected.position.evidence_cursor())?,
                expected.position.evidence_head(),
                sqlite_cursor(expected.position.replay_cursor())?,
                expected.position.replay_head(),
                expected.state_digest,
                expected.source_authority_digest,
                expected.proof_id,
                expected.outcome.as_str(),
            ],
        )?;
        let stored = load_raw_terminal_proof(&transaction, run_id)?
            .ok_or(StoreError::InvalidTerminalProof("terminal proof insert was not visible"))?;
        validate_raw_terminal_proof(&stored, &expected)?;

        // P03 stops here. The row may be complete inside this transaction, but
        // no reader may observe it until SQLite commits the entire terminal fact.
        before_commit()?;
        transaction.commit()?;
        // A lost success response cannot authorize output. The caller returns
        // non-green; restart inspects and revalidates either absent or complete.
        after_commit()?;
        Ok(expected)
    }
}

/// Return whether checkpoint authority is frozen by an immutable terminal row.
pub fn terminal_proof_exists(connection: &Connection, run_id: &str) -> Result<bool, StoreError> {
    Ok(connection
        .query_row("SELECT 1 FROM terminal_proofs WHERE run_id = ?1", [run_id], |_| Ok(()))
        .optional()?
        .is_some())
}

/// Derive every terminal fact from the current, fully validated checkpoint.
fn derive_current_terminal_proof(
    connection: &Connection,
    run_id: &str,
    checkpoint_id: &str,
) -> Result<PublishedTerminalProof, StoreError> {
    if current_publication(connection, run_id)?.as_deref() != Some(checkpoint_id) {
        return Err(StoreError::InvalidTerminalProof(
            "terminal checkpoint is not the current publication",
        ));
    }
    let run = load_run(connection, run_id)?.ok_or(StoreError::RunNotFound)?;
    let stored = load_and_validate_checkpoint(connection, checkpoint_id, &run)?;
    if !stored.state.finalized {
        return Err(StoreError::InvalidTerminalProof("terminal scenario state is not finalized"));
    }
    let records = stored.checkpoint.replay().records();
    let finalize_count = records
        .iter()
        .filter(|record| matches!(record.dispatch, ScenarioDispatch::Finalize { .. }))
        .count();
    let final_record = records
        .last()
        .ok_or(StoreError::InvalidTerminalProof("terminal checkpoint has no replay records"))?;
    if finalize_count != 1 || !matches!(final_record.dispatch, ScenarioDispatch::Finalize { .. }) {
        return Err(StoreError::InvalidTerminalProof(
            "terminal checkpoint must end in exactly one finalize dispatch",
        ));
    }
    let outcome = derive_terminal_outcome(&final_record.decision)?;
    let source_authority_digest =
        crate::ingestion::source_authority_digest_for_run(connection, run_id)?;
    let proof_id = derive_proof_id(
        stored.position.run_id(),
        stored.position.evidence_head(),
        stored.position.replay_head(),
        &stored.state_digest,
        source_authority_digest.as_deref(),
    );
    Ok(PublishedTerminalProof {
        run_id: run_id.to_owned(),
        checkpoint_id: checkpoint_id.to_owned(),
        position: stored.position,
        state_digest: stored.state_digest,
        source_authority_digest,
        proof_id,
        outcome,
    })
}

#[derive(Debug)]
struct RawTerminalProof {
    run_id: String,
    checkpoint_id: String,
    format_version: i64,
    evidence_cursor: i64,
    evidence_head: String,
    replay_cursor: i64,
    replay_head: String,
    state_digest: String,
    source_authority_digest: Option<String>,
    proof_id: String,
    replay_verified: i64,
    outcome: String,
}

fn load_raw_terminal_proof(
    connection: &Connection,
    run_id: &str,
) -> Result<Option<RawTerminalProof>, StoreError> {
    Ok(connection
        .query_row(
            "SELECT run_id, checkpoint_id, format_version,
                    evidence_cursor, evidence_head, replay_cursor, replay_head,
                    state_digest, source_authority_digest, proof_id, replay_verified, outcome
             FROM terminal_proofs WHERE run_id = ?1",
            [run_id],
            |row| {
                Ok(RawTerminalProof {
                    run_id: row.get(0)?,
                    checkpoint_id: row.get(1)?,
                    format_version: row.get(2)?,
                    evidence_cursor: row.get(3)?,
                    evidence_head: row.get(4)?,
                    replay_cursor: row.get(5)?,
                    replay_head: row.get(6)?,
                    state_digest: row.get(7)?,
                    source_authority_digest: row.get(8)?,
                    proof_id: row.get(9)?,
                    replay_verified: row.get(10)?,
                    outcome: row.get(11)?,
                })
            },
        )
        .optional()?)
}

fn validate_raw_terminal_proof(
    raw: &RawTerminalProof,
    expected: &PublishedTerminalProof,
) -> Result<(), StoreError> {
    let matches = raw.run_id == expected.run_id
        && raw.checkpoint_id == expected.checkpoint_id
        && raw.format_version == TERMINAL_PROOF_FORMAT_VERSION
        && raw.evidence_cursor == sqlite_cursor(expected.position.evidence_cursor())?
        && raw.evidence_head == expected.position.evidence_head()
        && raw.replay_cursor == sqlite_cursor(expected.position.replay_cursor())?
        && raw.replay_head == expected.position.replay_head()
        && raw.state_digest == expected.state_digest
        && raw.source_authority_digest == expected.source_authority_digest
        && raw.proof_id == expected.proof_id
        && raw.replay_verified == 1
        && raw.outcome == expected.outcome.as_str();
    if !matches {
        return Err(StoreError::InvalidTerminalProof(
            "terminal row differs from its checkpoint-derived facts",
        ));
    }
    Ok(())
}
