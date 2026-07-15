//! Atomic deletion for Judy's explicitly empty S3 bucket model.
//!
//! Judy has no object rows, versions, or delete markers. The two cleanup list
//! operations expose that modeled fact to Praxis, but are not durable authority
//! and need not precede this transition. Delete relies on the closed empty-only
//! model itself: it removes one bucket row and journals the exact request and
//! outcome atomically.

use rusqlite::{OptionalExtension, TransactionBehavior, params};

use crate::{
    DeleteBucketInput, DeleteBucketResult, EmulatorError, S3Emulator,
    bucket_create::{validate_bucket_name, validate_request_id},
    emulator_store::{
        bind_request_identity, digest_components, inspect_transaction, next_sequence, open,
    },
};

const INPUT_DOMAIN: &[u8] = b"judy-local-s3-delete-input-v1\0";
const TRANSITION_DOMAIN: &[u8] = b"judy-local-s3-delete-transition-v1\0";

impl S3Emulator {
    /// Delete one modeled empty bucket and journal the exact outcome atomically.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid input, request-ID substitution, a closed
    /// run, corrupt current state, or a failed transaction.
    pub fn delete_bucket(
        &self,
        input: &DeleteBucketInput,
    ) -> Result<DeleteBucketResult, EmulatorError> {
        self.delete_bucket_inner(input, || Ok(()))
    }

    /// Inspect one exact delete request journal entry without reapplying it.
    pub(crate) fn inspect_recorded_delete(
        &self,
        input: &DeleteBucketInput,
    ) -> Result<Option<DeleteBucketResult>, EmulatorError> {
        validate_input(input)?;
        let connection = open(self.path())?;
        load_recorded_delete(&connection, self, input)
    }

    fn delete_bucket_inner(
        &self,
        input: &DeleteBucketInput,
        before_commit: impl FnOnce() -> Result<(), EmulatorError>,
    ) -> Result<DeleteBucketResult, EmulatorError> {
        validate_input(input)?;
        let mut connection = open(self.path())?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        bind_request_identity(&transaction, &self.manifest().run_id, &input.request_id)?;
        reject_cross_journal_collision(&transaction, self, input)?;
        if let Some(result) = load_recorded_delete(&transaction, self, input)? {
            transaction.commit()?;
            return Ok(result);
        }
        let cleaned: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM cleanup_records WHERE run_id=?1)",
            [&self.manifest().run_id],
            |row| row.get(0),
        )?;
        if cleaned {
            return Err(EmulatorError::RunClosed);
        }

        // Inspection, deletion, post-state digest, and transition journal share
        // this one immediate transaction. No separate success return is trusted.
        let before = inspect_transaction(&transaction, self.manifest())?;
        let existed = before.buckets.iter().any(|bucket| bucket.name == input.bucket);
        if existed {
            let removed = transaction.execute(
                "DELETE FROM s3_buckets WHERE run_id=?1 AND name=?2",
                params![self.manifest().run_id, input.bucket],
            )?;
            if removed != 1 {
                return Err(EmulatorError::InvalidState(
                    "delete did not remove exactly one bucket",
                ));
            }
        }
        let after = inspect_transaction(&transaction, self.manifest())?;
        if after.buckets.iter().any(|bucket| bucket.name == input.bucket) {
            return Err(EmulatorError::InvalidState("deleted bucket remained visible"));
        }
        let sequence = next_sequence(&transaction, &self.manifest().run_id)?;
        let input_digest = delete_input_digest(&input.bucket);
        let (outcome, committed) = if existed { ("deleted", true) } else { ("notFound", false) };
        let transition_id = delete_transition_id(
            &self.manifest().run_id,
            sequence,
            &input.request_id,
            &input.bucket,
            &input_digest,
            outcome,
            &after.state_digest,
        );
        transaction.execute(
            "INSERT INTO s3_delete_transitions
             (transition_id,run_id,sequence,request_id,operation,bucket,input_digest,outcome,committed,state_digest)
             VALUES (?1,?2,?3,?4,'DeleteBucket',?5,?6,?7,?8,?9)",
            params![
                transition_id,
                self.manifest().run_id,
                sequence,
                input.request_id,
                input.bucket,
                input_digest,
                outcome,
                committed,
                after.state_digest,
            ],
        )?;
        before_commit()?;
        transaction.commit()?;
        Ok(delete_result(transition_id, after.state_digest, committed))
    }

    #[cfg(test)]
    pub(crate) fn delete_bucket_with_probe(
        &self,
        input: &DeleteBucketInput,
        before_commit: impl FnOnce() -> Result<(), EmulatorError>,
    ) -> Result<DeleteBucketResult, EmulatorError> {
        self.delete_bucket_inner(input, before_commit)
    }
}

fn reject_cross_journal_collision(
    connection: &rusqlite::Connection,
    emulator: &S3Emulator,
    input: &DeleteBucketInput,
) -> Result<(), EmulatorError> {
    let collision: bool = connection.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM aws_transitions WHERE run_id=?1 AND request_id=?2
            UNION ALL
            SELECT 1 FROM s3_configuration_transitions WHERE run_id=?1 AND request_id=?2
         )",
        params![emulator.manifest().run_id, input.request_id],
        |row| row.get(0),
    )?;
    if collision {
        return Err(EmulatorError::InvalidState(
            "requestId is already bound to another provider transition",
        ));
    }
    Ok(())
}

fn load_recorded_delete(
    connection: &rusqlite::Connection,
    emulator: &S3Emulator,
    input: &DeleteBucketInput,
) -> Result<Option<DeleteBucketResult>, EmulatorError> {
    let row = connection
        .query_row(
            "SELECT transition_id,sequence,bucket,input_digest,outcome,committed,state_digest
             FROM s3_delete_transitions WHERE run_id=?1 AND request_id=?2",
            params![emulator.manifest().run_id, input.request_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, u64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, bool>(5)?,
                    row.get::<_, String>(6)?,
                ))
            },
        )
        .optional()?;
    let Some((stored_id, sequence, bucket, input_digest, outcome, committed, state_digest)) = row
    else {
        return Ok(None);
    };
    let expected_id = delete_transition_id(
        &emulator.manifest().run_id,
        sequence,
        &input.request_id,
        &bucket,
        &input_digest,
        &outcome,
        &state_digest,
    );
    if stored_id != expected_id
        || bucket != input.bucket
        || input_digest != delete_input_digest(&input.bucket)
        || (outcome == "deleted") != committed
        || !matches!(outcome.as_str(), "deleted" | "notFound")
    {
        return Err(EmulatorError::InvalidState("recorded delete request binding mismatch"));
    }
    Ok(Some(delete_result(stored_id, state_digest, committed)))
}

const fn delete_result(
    transition_id: String,
    state_digest: String,
    committed: bool,
) -> DeleteBucketResult {
    if committed {
        DeleteBucketResult::Deleted { transition_id, state_digest }
    } else {
        DeleteBucketResult::NotFound { transition_id, state_digest }
    }
}

fn validate_input(input: &DeleteBucketInput) -> Result<(), EmulatorError> {
    validate_request_id(&input.request_id)?;
    validate_bucket_name(&input.bucket)
}

pub fn delete_input_digest(bucket: &str) -> String {
    digest_components(INPUT_DOMAIN, &["DeleteBucket", bucket])
}

#[allow(clippy::too_many_arguments)]
pub fn delete_transition_id(
    run_id: &str,
    sequence: u64,
    request_id: &str,
    bucket: &str,
    input_digest: &str,
    outcome: &str,
    state_digest: &str,
) -> String {
    digest_components(
        TRANSITION_DOMAIN,
        &[run_id, &sequence.to_string(), request_id, bucket, input_digest, outcome, state_digest],
    )
}
