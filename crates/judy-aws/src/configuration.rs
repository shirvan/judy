//! Atomic configuration mutations over Judy's single durable bucket model.
//!
//! Versioning, tags, and encryption are columns of the same bucket row used by
//! independent inspection. A separate generic transition journal records what
//! configuration input was applied, but never becomes an alternate source of
//! provider state. Replaying an exact request ID validates its binding and
//! returns without executing the mutation again.

use std::collections::BTreeMap;

use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::{
    BucketSnapshot, EmulatorError, EncryptionAlgorithm, S3Emulator, VersioningStatus,
    bucket_create::{validate_bucket_name, validate_request_id},
    emulator_store::{
        bind_request_identity, digest_components, inspect_transaction, next_sequence, open,
    },
};

const INPUT_DOMAIN: &[u8] = b"judy-local-s3-configuration-input-v1\0";
const TRANSITION_DOMAIN: &[u8] = b"judy-local-s3-configuration-transition-v1\0";

/// One bounded configuration change accepted by the durable companion.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "camelCase", deny_unknown_fields)]
pub enum BucketConfigurationMutation {
    /// Replace the explicit versioning state.
    PutVersioning {
        /// Complete replacement versioning status.
        status: VersioningStatus,
    },
    /// Replace the complete tag set.
    PutTagging {
        /// Complete replacement tag set.
        tags: BTreeMap<String, String>,
    },
    /// Remove the complete tag set.
    DeleteTagging,
    /// Replace the explicit default encryption algorithm.
    PutEncryption {
        /// Complete replacement default algorithm.
        algorithm: EncryptionAlgorithm,
    },
}

impl BucketConfigurationMutation {
    pub(crate) const fn operation_name(&self) -> &'static str {
        match self {
            Self::PutVersioning { .. } => "PutBucketVersioning",
            Self::PutTagging { .. } => "PutBucketTagging",
            Self::DeleteTagging => "DeleteBucketTagging",
            Self::PutEncryption { .. } => "PutBucketEncryption",
        }
    }
}

/// Server-bound input for one atomic configuration transition.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BucketConfigurationInput {
    /// Request identity assigned by the local HTTP boundary.
    pub request_id: String,
    /// Existing bucket to configure.
    pub bucket: String,
    /// Exact bounded replacement or deletion.
    pub mutation: BucketConfigurationMutation,
}

/// Durable result of a configuration request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BucketConfigurationResult {
    /// Whether this request changed the provider row.
    pub changed: bool,
}

impl S3Emulator {
    /// Apply one idempotent configuration mutation and journal it atomically.
    ///
    /// # Errors
    ///
    /// Returns an error for a missing bucket, invalid tags, request-ID
    /// substitution, closed run, corrupt current state, or failed transaction.
    pub fn configure_bucket(
        &self,
        input: &BucketConfigurationInput,
    ) -> Result<BucketConfigurationResult, EmulatorError> {
        self.configure_bucket_inner(input, || Ok(()))
    }

    /// Inspect an exact configuration request journal entry without reapplying it.
    pub(crate) fn inspect_recorded_configuration(
        &self,
        input: &BucketConfigurationInput,
    ) -> Result<Option<BucketConfigurationResult>, EmulatorError> {
        validate_input(input)?;
        let digest = input_digest(input)?;
        let mut connection = open(self.path())?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        bind_request_identity(&transaction, &self.manifest().run_id, &input.request_id)?;
        let result = load_recorded_configuration(&transaction, self, input, &digest)?;
        transaction.commit()?;
        Ok(result)
    }

    fn configure_bucket_inner(
        &self,
        input: &BucketConfigurationInput,
        before_commit: impl FnOnce() -> Result<(), EmulatorError>,
    ) -> Result<BucketConfigurationResult, EmulatorError> {
        validate_input(input)?;
        let mutation_json = mutation_json(&input.mutation)?;
        let input_digest = input_digest_from_json(&input.bucket, &mutation_json);
        let mut connection = open(self.path())?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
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
                SELECT 1 FROM aws_transitions WHERE run_id=?1 AND request_id=?2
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
        if let Some(result) = load_recorded_configuration(&transaction, self, input, &input_digest)?
        {
            transaction.commit()?;
            return Ok(result);
        }

        let before = require_bucket(&transaction, self, &input.bucket)?;
        let changed = apply_mutation(&transaction, self, input, &before)?;
        let observation = inspect_transaction(&transaction, self.manifest())?;
        let _after = observation
            .buckets
            .iter()
            .find(|bucket| bucket.name == input.bucket)
            .ok_or(EmulatorError::InvalidState("configured bucket disappeared"))?;
        let sequence = next_sequence(&transaction, &self.manifest().run_id)?;
        let outcome = if changed { "changed" } else { "unchanged" };
        let transition_id = configuration_transition_id(
            &self.manifest().run_id,
            sequence,
            &input.request_id,
            input.mutation.operation_name(),
            &input.bucket,
            &input_digest,
            outcome,
            &observation.state_digest,
        );
        transaction.execute(
            "INSERT INTO s3_configuration_transitions
             (transition_id,run_id,sequence,request_id,operation,bucket,mutation_json,input_digest,outcome,state_digest)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            params![
                transition_id,
                self.manifest().run_id,
                sequence,
                input.request_id,
                input.mutation.operation_name(),
                input.bucket,
                mutation_json,
                input_digest,
                outcome,
                observation.state_digest,
            ],
        )?;
        before_commit()?;
        transaction.commit()?;
        Ok(BucketConfigurationResult { changed })
    }

    #[cfg(test)]
    pub(crate) fn configure_bucket_with_probe(
        &self,
        input: &BucketConfigurationInput,
        before_commit: impl FnOnce() -> Result<(), EmulatorError>,
    ) -> Result<BucketConfigurationResult, EmulatorError> {
        self.configure_bucket_inner(input, before_commit)
    }
}

fn apply_mutation(
    transaction: &rusqlite::Transaction<'_>,
    emulator: &S3Emulator,
    input: &BucketConfigurationInput,
    before: &BucketSnapshot,
) -> Result<bool, EmulatorError> {
    let changed = match &input.mutation {
        BucketConfigurationMutation::PutVersioning { status } => {
            let changed = before.versioning != Some(*status);
            if changed {
                transaction.execute(
                    "UPDATE s3_buckets SET versioning=?1 WHERE run_id=?2 AND name=?3",
                    params![versioning_text(*status), emulator.manifest().run_id, input.bucket],
                )?;
            }
            changed
        }
        BucketConfigurationMutation::PutTagging { tags } => {
            let changed = before.tags != *tags;
            if changed {
                let encoded = serde_json::to_string(tags)
                    .map_err(|_| EmulatorError::InvalidInput("tags could not be encoded"))?;
                transaction.execute(
                    "UPDATE s3_buckets SET tags_json=?1 WHERE run_id=?2 AND name=?3",
                    params![encoded, emulator.manifest().run_id, input.bucket],
                )?;
            }
            changed
        }
        BucketConfigurationMutation::DeleteTagging => {
            let changed = !before.tags.is_empty();
            if changed {
                transaction.execute(
                    "UPDATE s3_buckets SET tags_json='{}' WHERE run_id=?1 AND name=?2",
                    params![emulator.manifest().run_id, input.bucket],
                )?;
            }
            changed
        }
        BucketConfigurationMutation::PutEncryption { algorithm } => {
            let changed = before.encryption != Some(*algorithm);
            if changed {
                transaction.execute(
                    "UPDATE s3_buckets SET encryption=?1 WHERE run_id=?2 AND name=?3",
                    params![algorithm.as_aws_str(), emulator.manifest().run_id, input.bucket],
                )?;
            }
            changed
        }
    };
    Ok(changed)
}

fn load_recorded_configuration(
    transaction: &rusqlite::Transaction<'_>,
    emulator: &S3Emulator,
    input: &BucketConfigurationInput,
    input_digest: &str,
) -> Result<Option<BucketConfigurationResult>, EmulatorError> {
    let row = transaction
        .query_row(
            "SELECT transition_id,sequence,operation,bucket,mutation_json,input_digest,outcome,state_digest
             FROM s3_configuration_transitions WHERE run_id=?1 AND request_id=?2",
            params![emulator.manifest().run_id, input.request_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, u64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, String>(7)?,
                ))
            },
        )
        .optional()?;
    let Some((
        stored_id,
        sequence,
        operation,
        bucket,
        stored_json,
        stored_input,
        outcome,
        state_digest,
    )) = row
    else {
        return Ok(None);
    };
    let expected_id = configuration_transition_id(
        &emulator.manifest().run_id,
        sequence,
        &input.request_id,
        &operation,
        &bucket,
        &stored_input,
        &outcome,
        &state_digest,
    );
    if stored_id != expected_id
        || operation != input.mutation.operation_name()
        || bucket != input.bucket
        || stored_json != mutation_json(&input.mutation)?
        || stored_input != input_digest
        || !matches!(outcome.as_str(), "changed" | "unchanged")
    {
        return Err(EmulatorError::InvalidState("recorded configuration request binding mismatch"));
    }
    let _current = require_bucket(transaction, emulator, &input.bucket)?;
    Ok(Some(BucketConfigurationResult { changed: outcome == "changed" }))
}

fn require_bucket(
    transaction: &rusqlite::Transaction<'_>,
    emulator: &S3Emulator,
    name: &str,
) -> Result<BucketSnapshot, EmulatorError> {
    inspect_transaction(transaction, emulator.manifest())?
        .buckets
        .into_iter()
        .find(|bucket| bucket.name == name)
        .ok_or_else(|| EmulatorError::BucketNotFound(name.to_owned()))
}

fn validate_input(input: &BucketConfigurationInput) -> Result<(), EmulatorError> {
    validate_request_id(&input.request_id)?;
    validate_bucket_name(&input.bucket)?;
    validate_mutation(&input.mutation)
}

pub fn validate_mutation(mutation: &BucketConfigurationMutation) -> Result<(), EmulatorError> {
    if let BucketConfigurationMutation::PutTagging { tags } = mutation {
        if tags.is_empty() || tags.len() > 50 {
            return Err(EmulatorError::InvalidInput("tag set must contain 1 to 50 entries"));
        }
        if tags.iter().any(|(key, value)| {
            key.is_empty() || key.len() > 128 || value.len() > 256 || key.starts_with("aws:")
        }) {
            return Err(EmulatorError::InvalidInput(
                "tag key or value is outside the declared S3 envelope",
            ));
        }
    }
    Ok(())
}

pub fn mutation_json(mutation: &BucketConfigurationMutation) -> Result<String, EmulatorError> {
    serde_json::to_string(mutation)
        .map_err(|_| EmulatorError::InvalidInput("configuration could not be encoded"))
}

pub fn input_digest(input: &BucketConfigurationInput) -> Result<String, EmulatorError> {
    Ok(input_digest_from_json(&input.bucket, &mutation_json(&input.mutation)?))
}

pub fn input_digest_from_json(bucket: &str, encoded: &str) -> String {
    digest_components(INPUT_DOMAIN, &[bucket, encoded])
}

#[allow(clippy::too_many_arguments)]
pub fn configuration_transition_id(
    run_id: &str,
    sequence: u64,
    request_id: &str,
    operation: &str,
    bucket: &str,
    input_digest: &str,
    outcome: &str,
    state_digest: &str,
) -> String {
    digest_components(
        TRANSITION_DOMAIN,
        &[
            run_id,
            &sequence.to_string(),
            request_id,
            operation,
            bucket,
            input_digest,
            outcome,
            state_digest,
        ],
    )
}

const fn versioning_text(status: VersioningStatus) -> &'static str {
    match status {
        VersioningStatus::Enabled => "Enabled",
        VersioningStatus::Suspended => "Suspended",
    }
}
