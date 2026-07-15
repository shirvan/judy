//! Atomic durable `CreateBucket` semantics and request replay validation.

use std::collections::BTreeMap;

use rusqlite::{OptionalExtension, TransactionBehavior, params};

use crate::{
    AwsRunManifest, BucketSnapshot, CommittedBucket, CreateBucketInput, CreateBucketResult,
    EmulatorError, S3Emulator,
    emulator_store::{
        bind_request_identity, inspect_transaction, next_commit_ordinal, next_sequence, open,
        resource_id, transition_id, validate_region,
    },
};

impl S3Emulator {
    /// Create one bucket or report the stable bucket already owned by this run.
    ///
    /// Repeating an identical `requestId` returns the recorded result. A new
    /// request for the same name records a non-mutating `alreadyOwned` result.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid input, closed runs, corrupt state, or a
    /// failed atomic mutation.
    pub fn create_bucket(
        &self,
        input: &CreateBucketInput,
    ) -> Result<CreateBucketResult, EmulatorError> {
        self.create_bucket_inner(input, || Ok(()))
    }

    /// Inspect one exact create request without executing it again.
    pub(crate) fn inspect_recorded_create(
        &self,
        input: &CreateBucketInput,
    ) -> Result<Option<CreateBucketResult>, EmulatorError> {
        let connection = open(self.path())?;
        load_recorded_request(&connection, self.manifest(), input)
    }

    fn create_bucket_inner(
        &self,
        input: &CreateBucketInput,
        before_commit: impl FnOnce() -> Result<(), EmulatorError>,
    ) -> Result<CreateBucketResult, EmulatorError> {
        validate_create_input(input)?;
        let mut connection = open(self.path())?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        bind_request_identity(&transaction, &self.manifest().run_id, &input.request_id)?;
        let cleaned: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM cleanup_records WHERE run_id=?1)",
            [&self.manifest().run_id],
            |row| row.get(0),
        )?;
        if cleaned {
            return Err(EmulatorError::RunClosed);
        }
        let companion_collision: bool = transaction.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM s3_configuration_transitions WHERE run_id=?1 AND request_id=?2
                UNION ALL
                SELECT 1 FROM s3_delete_transitions WHERE run_id=?1 AND request_id=?2
             )",
            params![self.manifest().run_id, input.request_id],
            |row| row.get(0),
        )?;
        if companion_collision {
            return Err(EmulatorError::InvalidState(
                "requestId is already bound to another provider transition",
            ));
        }
        if let Some(result) = load_recorded_request(&transaction, self.manifest(), input)? {
            transaction.commit()?;
            return Ok(result);
        }

        let existing = load_bucket(&transaction, self.manifest(), &input.bucket)?;
        let (outcome, commit_ordinal, bucket) = if let Some(bucket) = existing {
            ("alreadyOwned", None, bucket)
        } else {
            let bucket = BucketSnapshot {
                resource_id: resource_id(
                    &self.manifest().run_id,
                    &self.manifest().account_id,
                    &input.bucket,
                    &input.region,
                ),
                name: input.bucket.clone(),
                region: input.region.clone(),
                owner_account: self.manifest().account_id.clone(),
                generation: 1,
                versioning: None,
                tags: BTreeMap::new(),
                encryption: None,
            };
            transaction.execute(
                "INSERT INTO s3_buckets
                 (resource_id,run_id,name,region,owner_account,generation)
                 VALUES (?1,?2,?3,?4,?5,1)",
                params![
                    bucket.resource_id,
                    self.manifest().run_id,
                    bucket.name,
                    bucket.region,
                    bucket.owner_account
                ],
            )?;
            let ordinal = next_commit_ordinal(&transaction, &self.manifest().run_id)?;
            ("created", Some(ordinal), bucket)
        };
        let committed = commit_ordinal.is_some();
        let bucket_snapshot_json = serde_json::to_string(&bucket)
            .map_err(|_| EmulatorError::InvalidState("bucket snapshot could not be encoded"))?;
        let observation = inspect_transaction(&transaction, self.manifest())?;
        let sequence = next_sequence(&transaction, &self.manifest().run_id)?;
        let transition_id = transition_id(
            &self.manifest().run_id,
            sequence,
            &input.request_id,
            &input.bucket,
            &input.region,
            outcome,
            &observation.state_digest,
        );
        transaction.execute(
            "INSERT INTO aws_transitions
             (transition_id,run_id,sequence,request_id,operation,bucket,region,outcome,committed,commit_ordinal,bucket_snapshot_json,state_digest)
             VALUES (?1,?2,?3,?4,'CreateBucket',?5,?6,?7,?8,?9,?10,?11)",
            params![
                transition_id,
                self.manifest().run_id,
                sequence,
                input.request_id,
                input.bucket,
                input.region,
                outcome,
                committed,
                commit_ordinal,
                bucket_snapshot_json,
                observation.state_digest
            ],
        )?;
        before_commit()?;
        transaction.commit()?;
        Ok(create_result(bucket, transition_id, observation.state_digest, commit_ordinal))
    }

    #[cfg(test)]
    pub(crate) fn create_bucket_with_probe(
        &self,
        input: &CreateBucketInput,
        before_commit: impl FnOnce() -> Result<(), EmulatorError>,
    ) -> Result<CreateBucketResult, EmulatorError> {
        self.create_bucket_inner(input, before_commit)
    }
}

const fn create_result(
    bucket: BucketSnapshot,
    transition_id: String,
    state_digest: String,
    commit_ordinal: Option<u64>,
) -> CreateBucketResult {
    if let Some(commit_ordinal) = commit_ordinal {
        CreateBucketResult::Created(CommittedBucket {
            bucket,
            transition_id,
            state_digest,
            commit_ordinal,
        })
    } else {
        CreateBucketResult::AlreadyOwned { bucket, transition_id, state_digest }
    }
}

fn load_recorded_request(
    connection: &rusqlite::Connection,
    manifest: &AwsRunManifest,
    input: &CreateBucketInput,
) -> Result<Option<CreateBucketResult>, EmulatorError> {
    let row = connection
        .query_row(
            "SELECT transition_id,sequence,bucket,region,outcome,committed,commit_ordinal,bucket_snapshot_json,state_digest
             FROM aws_transitions WHERE run_id=?1 AND request_id=?2",
            params![manifest.run_id, input.request_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, u64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, bool>(5)?,
                    row.get::<_, Option<u64>>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, String>(8)?,
                    row.get::<_, String>(3)?,
                ))
            },
        )
        .optional()?;
    let Some((
        stored_id,
        sequence,
        bucket_name,
        outcome,
        committed,
        commit_ordinal,
        bucket_snapshot_json,
        state_digest,
        region,
    )) = row
    else {
        return Ok(None);
    };
    let expected_id = transition_id(
        &manifest.run_id,
        sequence,
        &input.request_id,
        &bucket_name,
        &region,
        &outcome,
        &state_digest,
    );
    if stored_id != expected_id
        || bucket_name != input.bucket
        || region != input.region
        || (outcome == "created") != committed
        || committed != commit_ordinal.is_some()
        || !matches!(outcome.as_str(), "created" | "alreadyOwned")
    {
        return Err(EmulatorError::InvalidState("recorded request binding mismatch"));
    }
    let canonical_snapshot: BucketSnapshot = serde_json::from_str(&bucket_snapshot_json)
        .map_err(|_| EmulatorError::InvalidState("recorded bucket snapshot is invalid"))?;
    let canonical_bytes = serde_json::to_string(&canonical_snapshot)
        .map_err(|_| EmulatorError::InvalidState("recorded bucket snapshot is invalid"))?;
    if canonical_bytes != bucket_snapshot_json
        || canonical_snapshot.name != bucket_name
        || canonical_snapshot.region != region
        || canonical_snapshot.owner_account != manifest.account_id
        || canonical_snapshot.resource_id
            != resource_id(
                &manifest.run_id,
                &canonical_snapshot.owner_account,
                &canonical_snapshot.name,
                &canonical_snapshot.region,
            )
        || canonical_snapshot.generation != 1
    {
        return Err(EmulatorError::InvalidState("recorded bucket snapshot binding mismatch"));
    }
    Ok(Some(create_result(canonical_snapshot, stored_id, state_digest, commit_ordinal)))
}

fn load_bucket(
    connection: &rusqlite::Connection,
    manifest: &AwsRunManifest,
    name: &str,
) -> Result<Option<BucketSnapshot>, EmulatorError> {
    let bucket = connection
        .query_row(
            "SELECT resource_id,name,region,owner_account,generation,versioning,tags_json,encryption
             FROM s3_buckets WHERE run_id=?1 AND name=?2",
            params![manifest.run_id, name],
            crate::emulator_store::decode_bucket_row,
        )
        .optional()?;
    if let Some(bucket) = &bucket
        && (bucket.resource_id
            != resource_id(&manifest.run_id, &bucket.owner_account, &bucket.name, &bucket.region)
            || bucket.owner_account != manifest.account_id
            || bucket.generation != 1)
    {
        return Err(EmulatorError::InvalidState("bucket identity mismatch"));
    }
    Ok(bucket)
}

fn validate_create_input(input: &CreateBucketInput) -> Result<(), EmulatorError> {
    validate_request_id(&input.request_id)?;
    validate_bucket_name(&input.bucket)?;
    validate_region(&input.region)
}

/// Validate one bounded durable request identity.
pub const fn validate_request_id(request_id: &str) -> Result<(), EmulatorError> {
    if request_id.is_empty() || request_id.len() > 128 {
        return Err(EmulatorError::InvalidInput("requestId must contain 1 to 128 bytes"));
    }
    Ok(())
}

/// Validate the declared DNS-compatible bucket-name subset.
pub fn validate_bucket_name(name: &str) -> Result<(), EmulatorError> {
    let bytes = name.as_bytes();
    if !(3..=63).contains(&bytes.len())
        || !bytes.first().is_some_and(u8::is_ascii_alphanumeric)
        || !bytes.last().is_some_and(u8::is_ascii_alphanumeric)
        || !bytes.iter().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'-')
        })
        || name.contains("..")
        || looks_like_ipv4(name)
    {
        return Err(EmulatorError::InvalidInput(
            "bucket name is outside the declared DNS-compatible envelope",
        ));
    }
    Ok(())
}

fn looks_like_ipv4(name: &str) -> bool {
    let parts = name.split('.').collect::<Vec<_>>();
    parts.len() == 4 && parts.iter().all(|part| part.parse::<u8>().is_ok())
}
