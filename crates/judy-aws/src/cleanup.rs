//! Idempotent run-scoped cleanup and digest validation.
//!
//! Cleanup is Judy lifecycle machinery, not S3 `DeleteBucket` conformance.

use rusqlite::TransactionBehavior;

use crate::{
    CleanupObservation, EmulatorError, S3Emulator,
    emulator_store::{digest_components, inspect_transaction, open},
};

const CLEANUP_DOMAIN: &[u8] = b"judy-local-s3-cleanup-v1\0";

impl S3Emulator {
    /// Remove all run-owned bucket state and durably record the observation.
    ///
    /// The first call closes the run against future mutations. Repeated calls
    /// are safe and append an `alreadyClean` observation.
    ///
    /// # Errors
    ///
    /// Returns an error if deletion, inspection, or durable recording fails.
    pub fn cleanup_run(&self) -> Result<CleanupObservation, EmulatorError> {
        self.cleanup_run_inner(|| Ok(()))
    }

    fn cleanup_run_inner(
        &self,
        before_commit: impl FnOnce() -> Result<(), EmulatorError>,
    ) -> Result<CleanupObservation, EmulatorError> {
        let mut connection = open(self.path())?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        validate_cleanup_records(&transaction, &self.manifest().run_id)?;
        let prior_cleanups: u64 = transaction.query_row(
            "SELECT count(*) FROM cleanup_records WHERE run_id=?1",
            [&self.manifest().run_id],
            |row| row.get(0),
        )?;
        let removed = u64::try_from(
            transaction
                .execute("DELETE FROM s3_buckets WHERE run_id=?1", [&self.manifest().run_id])?,
        )
        .map_err(|_| EmulatorError::InvalidState("cleanup removal count overflowed"))?;
        let observation = inspect_transaction(&transaction, self.manifest())?;
        let remaining = u64::try_from(observation.buckets.len())
            .map_err(|_| EmulatorError::InvalidState("cleanup remaining count overflowed"))?;
        let result = CleanupObservation {
            removed,
            remaining,
            state_digest: observation.state_digest,
            already_clean: prior_cleanups > 0,
        };
        let record_digest = cleanup_digest(&self.manifest().run_id, prior_cleanups + 1, &result);
        transaction.execute(
            "INSERT INTO cleanup_records
             (run_id,ordinal,removed,remaining,state_digest,already_clean,record_digest)
             VALUES (?1,?2,?3,?4,?5,?6,?7)",
            rusqlite::params![
                self.manifest().run_id,
                prior_cleanups + 1,
                result.removed,
                result.remaining,
                result.state_digest,
                result.already_clean,
                record_digest
            ],
        )?;
        before_commit()?;
        transaction.commit()?;
        Ok(result)
    }

    #[cfg(test)]
    pub(crate) fn cleanup_run_with_probe(
        &self,
        before_commit: impl FnOnce() -> Result<(), EmulatorError>,
    ) -> Result<CleanupObservation, EmulatorError> {
        self.cleanup_run_inner(before_commit)
    }
}

pub fn cleanup_digest(run_id: &str, ordinal: u64, observation: &CleanupObservation) -> String {
    digest_components(
        CLEANUP_DOMAIN,
        &[
            run_id,
            &ordinal.to_string(),
            &observation.removed.to_string(),
            &observation.remaining.to_string(),
            &observation.state_digest,
            if observation.already_clean { "true" } else { "false" },
        ],
    )
}

pub fn validate_cleanup_records(
    connection: &rusqlite::Connection,
    run_id: &str,
) -> Result<(), EmulatorError> {
    let mut statement = connection.prepare(
        "SELECT ordinal,removed,remaining,state_digest,already_clean,record_digest
         FROM cleanup_records WHERE run_id=?1 ORDER BY ordinal",
    )?;
    let rows = statement.query_map([run_id], |row| {
        Ok((
            row.get::<_, u64>(0)?,
            CleanupObservation {
                removed: row.get(1)?,
                remaining: row.get(2)?,
                state_digest: row.get(3)?,
                already_clean: row.get(4)?,
            },
            row.get::<_, String>(5)?,
        ))
    })?;
    for row in rows {
        let (ordinal, observation, stored_digest) = row?;
        if stored_digest != cleanup_digest(run_id, ordinal, &observation) {
            return Err(EmulatorError::InvalidState("cleanup record digest mismatch"));
        }
    }
    Ok(())
}
