//! Durable run lifecycle, request identity allocation, and fresh inspection.

use std::path::{Path, PathBuf};

use rusqlite::TransactionBehavior;

use crate::{
    AwsRequestContext, AwsRunManifest, BucketObservation, EmulatorError, S3RunObservation,
    bucket_create::validate_bucket_name,
    emulator_store::{inspect_run, open, register_run},
};

/// One durable, isolated local S3 namespace.
#[derive(Clone, Debug)]
pub struct S3Emulator {
    path: PathBuf,
    manifest: AwsRunManifest,
    instance: std::sync::Arc<()>,
}

impl S3Emulator {
    /// Open or create a dedicated local AWS sidecar and register exact run inputs.
    ///
    /// # Errors
    ///
    /// Returns an error for incompatible storage, invalid identities, or an
    /// attempt to rebind an existing run ID.
    pub fn open(path: impl AsRef<Path>, manifest: AwsRunManifest) -> Result<Self, EmulatorError> {
        let path = path.as_ref().to_path_buf();
        let mut connection = open(&path)?;
        register_run(&mut connection, &manifest)?;
        Ok(Self { path, manifest, instance: std::sync::Arc::new(()) })
    }

    /// Durably allocate the next server request identity before request parsing.
    ///
    /// This counter is separate from provider transition order: malformed and
    /// read-only requests still need identities but do not invent transitions.
    pub(crate) fn allocate_request_context(&self) -> Result<AwsRequestContext, EmulatorError> {
        let mut connection = open(&self.path)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut sequence: u64 = transaction.query_row(
            "SELECT next_request_sequence FROM aws_runs WHERE run_id=?1",
            [&self.manifest.run_id],
            |row| row.get(0),
        )?;
        // Public semantic APIs can be used without the HTTP server. Skip any
        // manually assigned identity already present in their journals so a
        // later server start cannot collide with that durable history.
        loop {
            let request_id = format!("judy-{sequence:016x}");
            let used: bool = transaction.query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM aws_transitions WHERE run_id=?1 AND request_id=?2
                    UNION ALL
                    SELECT 1 FROM s3_configuration_transitions WHERE run_id=?1 AND request_id=?2
                    UNION ALL
                    SELECT 1 FROM s3_delete_transitions WHERE run_id=?1 AND request_id=?2
                 )",
                rusqlite::params![self.manifest.run_id, request_id],
                |row| row.get(0),
            )?;
            if !used {
                break;
            }
            sequence = sequence
                .checked_add(1)
                .ok_or(EmulatorError::InvalidState("request sequence exhausted"))?;
        }
        let next = sequence
            .checked_add(1)
            .ok_or(EmulatorError::InvalidState("request sequence exhausted"))?;
        transaction.execute(
            "UPDATE aws_runs SET next_request_sequence=?1 WHERE run_id=?2",
            rusqlite::params![next, self.manifest.run_id],
        )?;
        let request_id = format!("judy-{sequence:016x}");
        transaction.execute(
            "INSERT INTO aws_request_allocations(run_id,sequence,request_id) VALUES (?1,?2,?3)",
            rusqlite::params![self.manifest.run_id, sequence, request_id],
        )?;
        transaction.commit()?;
        Ok(AwsRequestContext { request_id, receive_sequence: sequence })
    }

    /// Freshly inspect one name without trusting an operation outcome record.
    ///
    /// # Errors
    ///
    /// Returns an error if storage or any resource identity fails validation.
    pub fn inspect_bucket(&self, name: &str) -> Result<BucketObservation, EmulatorError> {
        validate_bucket_name(name)?;
        let observation = self.inspect_run()?;
        Ok(observation
            .buckets
            .into_iter()
            .find(|bucket| bucket.name == name)
            .map_or(BucketObservation::Absent, BucketObservation::Present))
    }

    /// Freshly inspect the complete deterministic run-owned bucket set.
    ///
    /// # Errors
    ///
    /// Returns an error if storage or any duplicated identity is invalid.
    pub fn inspect_run(&self) -> Result<S3RunObservation, EmulatorError> {
        let connection = open(&self.path)?;
        inspect_run(&connection, &self.manifest)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) const fn manifest(&self) -> &AwsRunManifest {
        &self.manifest
    }

    /// Process-local authority epoch for non-replayable effect tokens.
    pub(crate) const fn instance(&self) -> &std::sync::Arc<()> {
        &self.instance
    }
}
