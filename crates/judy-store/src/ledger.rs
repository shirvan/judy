//! `SQLite` lifecycle, immutable checkpoint staging, and CAS publication.
//!
//! Staging and publication intentionally use separate transactions. Once stage
//! commits, every byte needed for recovery is durable, but recovery still sees
//! the prior publication. Publication then changes one authoritative pointer in
//! a parent-checked transaction. `SQLite` rollback/WAL recovery makes a crash
//! before that commit indistinguishable from never attempting the publication.

use std::path::Path;

use judy_core::{RunCheckpoint, derive_run_id, scenario_digest, scenario_state_digest};
use judy_schema::ScenarioState;
use rusqlite::{Connection, TransactionBehavior, params};

use crate::{
    CheckpointPosition, PublishedCheckpoint, RunManifest, StagedCheckpoint, StoreError,
    connection::open_connection,
    record::{
        checkpoint_lineage_digest, current_publication, durable_checkpoint_id,
        load_and_validate_checkpoint, load_run, sqlite_cursor,
    },
    schema::CHECKPOINT_FORMAT_VERSION,
    terminal::terminal_proof_exists,
};

/// One connection to a versioned Judy `SQLite` ledger.
///
/// `Ledger` is deliberately single-connection and requires mutable access for
/// writes. `SQLite` still serializes competing processes, while Rust prevents one
/// supervisor instance from accidentally overlapping its own transactions.
#[derive(Debug)]
pub struct Ledger {
    pub(crate) connection: Connection,
}

impl Ledger {
    /// Open or initialize a ledger at `path` with crash-safe synchronization.
    ///
    /// Empty `SQLite` files receive Judy's initial schema. Non-empty unmarked files,
    /// foreign application IDs, and unknown schema versions fail closed.
    ///
    /// # Errors
    ///
    /// Returns an error when the database is incompatible, cannot enable WAL
    /// with full synchronization, or `SQLite` rejects schema initialization.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        Ok(Self { connection: open_connection(path.as_ref())? })
    }

    /// Register the immutable scenario and runtime identities for one run.
    ///
    /// Repeating an identical registration is safe. Reusing a run ID with any
    /// changed input is rejected rather than silently rebinding old checkpoints.
    ///
    /// # Errors
    ///
    /// Returns an error for malformed identities, an invalid scenario, an
    /// identity conflict, encoding failure, or `SQLite` failure.
    pub fn register_run(&mut self, manifest: &RunManifest) -> Result<(), StoreError> {
        manifest.validate()?;
        manifest
            .scenario
            .validate()
            .map_err(|error| StoreError::InvalidScenario(error.to_string()))?;
        let expected_run_id = derive_run_id(
            &manifest.scenario,
            &manifest.case_id,
            &manifest.seed,
            &manifest.runtime_identity_digest,
            &manifest.baseline_digest,
        )?;
        if manifest.run_id != expected_run_id {
            return Err(StoreError::InvalidManifest("runId binding"));
        }
        let scenario_digest = scenario_digest(&manifest.scenario)?;
        let scenario_payload = serde_json::to_vec(&manifest.scenario)?;
        let transaction =
            self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "INSERT OR IGNORE INTO runs (
                run_id, scenario_digest, scenario_payload, case_id, seed,
                runtime_identity_digest, baseline_digest
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                manifest.run_id,
                scenario_digest,
                scenario_payload,
                manifest.case_id,
                manifest.seed,
                manifest.runtime_identity_digest,
                manifest.baseline_digest,
            ],
        )?;
        let stored = transaction.query_row(
            "SELECT scenario_digest, scenario_payload, case_id, seed,
                    runtime_identity_digest, baseline_digest
             FROM runs WHERE run_id = ?1",
            [&manifest.run_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Vec<u8>>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                ))
            },
        )?;
        if stored
            != (
                scenario_digest,
                scenario_payload,
                manifest.case_id.clone(),
                manifest.seed.clone(),
                manifest.runtime_identity_digest.clone(),
                manifest.baseline_digest.clone(),
            )
        {
            return Err(StoreError::RunIdentityConflict);
        }
        transaction.commit()?;
        Ok(())
    }

    /// Durably stage a paired tape checkpoint and complete expected reducer state.
    ///
    /// The state is validated against the run's stored scenario, case, and seed.
    /// Its digest includes hidden recovery-significant counters and sticky
    /// failures that cannot be reconstructed from the final visible model alone.
    /// Staging does not change what recovery loads.
    ///
    /// # Errors
    ///
    /// Returns an error for an unregistered run, invalid checkpoint or state,
    /// cursor regression, conflicting immutable row, or `SQLite` failure.
    pub fn stage_checkpoint(
        &mut self,
        checkpoint: &RunCheckpoint,
        state: &ScenarioState,
    ) -> Result<StagedCheckpoint, StoreError> {
        self.stage_checkpoint_inner(checkpoint, state, || Ok(()))
    }

    /// Test seam for a failure after the candidate row is complete but before
    /// its staging transaction commits.
    #[cfg(test)]
    pub(crate) fn stage_checkpoint_with_probe(
        &mut self,
        checkpoint: &RunCheckpoint,
        state: &ScenarioState,
        before_commit: impl FnOnce() -> Result<(), StoreError>,
    ) -> Result<StagedCheckpoint, StoreError> {
        self.stage_checkpoint_inner(checkpoint, state, before_commit)
    }

    fn stage_checkpoint_inner(
        &mut self,
        checkpoint: &RunCheckpoint,
        state: &ScenarioState,
        before_commit: impl FnOnce() -> Result<(), StoreError>,
    ) -> Result<StagedCheckpoint, StoreError> {
        let position = CheckpointPosition::from_checkpoint(checkpoint)?;
        let checkpoint_payload = serde_json::to_vec(checkpoint)?;
        let state_payload = serde_json::to_vec(state)?;
        let state_digest = scenario_state_digest(state)?;
        let checkpoint_id = durable_checkpoint_id(&checkpoint_payload, &state_payload);
        let evidence_cursor = sqlite_cursor(position.evidence_cursor())?;
        let replay_cursor = sqlite_cursor(position.replay_cursor())?;

        let transaction =
            self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let run = load_run(&transaction, position.run_id())?.ok_or(StoreError::RunNotFound)?;
        state
            .validate(&run.scenario, &run.case_id, &run.seed)
            .map_err(|error| StoreError::InvalidState(error.to_string()))?;
        let expected_parent = current_publication(&transaction, position.run_id())?;
        let lineage_digest = checkpoint_lineage_digest(
            position.run_id(),
            expected_parent.as_deref(),
            &checkpoint_id,
        );

        if let Some(parent_id) = &expected_parent {
            let parent = load_and_validate_checkpoint(&transaction, parent_id, &run)?;
            if position.evidence_cursor() < parent.position.evidence_cursor()
                || position.replay_cursor() < parent.position.replay_cursor()
            {
                return Err(StoreError::CursorRegression);
            }
            if checkpoint_id != *parent_id
                && position.evidence_cursor() == parent.position.evidence_cursor()
                && position.replay_cursor() == parent.position.replay_cursor()
            {
                return Err(StoreError::InvalidCheckpoint(
                    "checkpoint content changed without advancing a tape cursor",
                ));
            }
        }

        transaction.execute(
            "INSERT OR IGNORE INTO checkpoints (
                checkpoint_id, run_id, parent_id, lineage_digest, format_version,
                evidence_cursor, evidence_head, replay_cursor, replay_head,
                checkpoint_payload, state_digest, state_payload
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                checkpoint_id,
                position.run_id(),
                expected_parent,
                lineage_digest,
                CHECKPOINT_FORMAT_VERSION,
                evidence_cursor,
                position.evidence_head(),
                replay_cursor,
                position.replay_head(),
                checkpoint_payload,
                state_digest,
                state_payload,
            ],
        )?;
        let stored = load_and_validate_checkpoint(&transaction, &checkpoint_id, &run)?;
        let already_published = expected_parent.as_deref() == Some(checkpoint_id.as_str());
        if stored.position != position
            || stored.state != *state
            || (!already_published && stored.parent_id != expected_parent)
        {
            return Err(StoreError::InvalidCheckpoint("immutable checkpoint row conflicts"));
        }
        // A deterministic test failure here exercises the same rollback
        // boundary as an insert/write error: all candidate bytes exist only in
        // the uncommitted transaction, so reopen must expose no partial row.
        before_commit()?;
        transaction.commit()?;
        Ok(StagedCheckpoint { checkpoint_id, expected_parent, position, state_digest })
    }

    /// Publish a staged checkpoint if its captured parent is still current.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::StalePublication`] when another writer published a
    /// different child after staging, or an integrity/SQLite error otherwise.
    pub fn publish_checkpoint(&mut self, staged: &StagedCheckpoint) -> Result<(), StoreError> {
        self.publish_checkpoint_inner(staged, || Ok(()), || Ok(()), || Ok(()))
    }

    /// Test seam for a failure immediately before the publication CAS.
    #[cfg(test)]
    pub(crate) fn publish_checkpoint_with_before_cas_probe(
        &mut self,
        staged: &StagedCheckpoint,
        probe: impl FnOnce() -> Result<(), StoreError>,
    ) -> Result<(), StoreError> {
        self.publish_checkpoint_inner(staged, probe, || Ok(()), || Ok(()))
    }

    /// Load and fully revalidate the one checkpoint authoritative for `run_id`.
    ///
    /// Unreferenced staged rows are deliberately ignored. The checkpoint ID,
    /// both tape positions, strict scenario state, scenario binding, and state
    /// digest are all checked before any value is returned to recovery code.
    ///
    /// # Errors
    ///
    /// Returns an integrity, state-validation, encoding, or `SQLite` error.
    pub fn load_published_checkpoint(
        &self,
        run_id: &str,
    ) -> Result<Option<PublishedCheckpoint>, StoreError> {
        let Some(checkpoint_id) = current_publication(&self.connection, run_id)? else {
            return Ok(None);
        };
        let run = load_run(&self.connection, run_id)?.ok_or(StoreError::RunNotFound)?;
        let stored = load_and_validate_checkpoint(&self.connection, &checkpoint_id, &run)?;
        Ok(Some(published_checkpoint(checkpoint_id, stored)))
    }

    /// Test seam for a failure after pointer mutation but before transaction commit.
    #[cfg(test)]
    pub(crate) fn publish_checkpoint_with_probe(
        &mut self,
        staged: &StagedCheckpoint,
        probe: impl FnOnce() -> Result<(), StoreError>,
    ) -> Result<(), StoreError> {
        self.publish_checkpoint_inner(staged, || Ok(()), probe, || Ok(()))
    }

    /// Test seam for a failure reported after the publication commit succeeds.
    #[cfg(test)]
    pub(crate) fn publish_checkpoint_with_after_commit_probe(
        &mut self,
        staged: &StagedCheckpoint,
        probe: impl FnOnce() -> Result<(), StoreError>,
    ) -> Result<(), StoreError> {
        self.publish_checkpoint_inner(staged, || Ok(()), || Ok(()), probe)
    }

    fn publish_checkpoint_inner(
        &mut self,
        staged: &StagedCheckpoint,
        before_compare_and_swap: impl FnOnce() -> Result<(), StoreError>,
        after_pointer_write: impl FnOnce() -> Result<(), StoreError>,
        after_commit: impl FnOnce() -> Result<(), StoreError>,
    ) -> Result<(), StoreError> {
        let transaction =
            self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let run =
            load_run(&transaction, staged.position.run_id())?.ok_or(StoreError::RunNotFound)?;
        let stored = load_and_validate_checkpoint(&transaction, &staged.checkpoint_id, &run)?;
        if stored.position != staged.position || stored.state_digest != staged.state_digest {
            return Err(StoreError::InvalidCheckpoint("staged handle does not match stored row"));
        }

        let current = current_publication(&transaction, staged.position.run_id())?;
        before_compare_and_swap()?;
        if current.as_deref() == Some(staged.checkpoint_id.as_str()) {
            transaction.commit()?;
            return after_commit();
        }
        // A terminal row is the immutable final authority for this run. Moving
        // the checkpoint pointer afterward would detach that proof from current
        // history and make two components disagree about whether the run ended.
        if terminal_proof_exists(&transaction, staged.position.run_id())? {
            return Err(StoreError::RunTerminal);
        }
        if current != staged.expected_parent {
            return Err(StoreError::StalePublication);
        }
        crate::ingestion::require_generic_publication_allowed(
            &transaction,
            staged.position.run_id(),
            &stored,
            current.as_deref(),
        )?;

        let changed = if let Some(parent) = &staged.expected_parent {
            transaction.execute(
                "UPDATE checkpoint_publications
                 SET checkpoint_id = ?1
                 WHERE run_id = ?2 AND checkpoint_id = ?3",
                params![staged.checkpoint_id, staged.position.run_id(), parent],
            )?
        } else {
            transaction.execute(
                "INSERT INTO checkpoint_publications (run_id, checkpoint_id) VALUES (?1, ?2)",
                params![staged.position.run_id(), staged.checkpoint_id],
            )?
        };
        if changed != 1 {
            return Err(StoreError::StalePublication);
        }

        // Tests fail here to model a process stop after SQLite has modified the
        // transaction but before the commit record exists. Dropping the
        // transaction must restore the old publication on reopen.
        after_pointer_write()?;
        transaction.commit()?;
        // A failure returned here deliberately represents the ambiguous
        // outcome seen when the caller loses the successful commit response.
        // Recovery must inspect the pointer instead of trusting this result.
        after_commit()
    }
}

pub fn published_checkpoint(
    checkpoint_id: String,
    stored: crate::record::StoredCheckpoint,
) -> PublishedCheckpoint {
    PublishedCheckpoint {
        checkpoint_id,
        position: stored.position,
        checkpoint: stored.checkpoint,
        state: stored.state,
        state_digest: stored.state_digest,
    }
}
