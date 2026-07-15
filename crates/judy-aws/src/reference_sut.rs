//! Deterministic reference SUT adapter for proving Judy's component separation.
//!
//! This is not Praxis and does not emulate an `IaC` engine. It exercises the
//! smallest adapter contract: submit desired state through the public emulator,
//! treat a lost response as ambiguous, reconcile through independent inspection,
//! and report cleanup. It never opens the AWS ledger or executes a fault.

use serde::{Deserialize, Serialize};

use crate::{
    BucketObservation, BucketSnapshot, CleanupObservation, CreateBucketInput, CreateBucketResult,
    EmulatorError, S3Emulator,
};

/// Desired S3 resource supplied to the reference adapter.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SutResourceSpec {
    /// Adapter-owned stable desired-resource identity.
    pub submission_id: String,
    /// Desired bucket name.
    pub bucket: String,
    /// Desired bucket region.
    pub region: String,
}

/// Bounded lifecycle states exposed by the reference SUT.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SutStatus {
    /// Desired state exists only inside the adapter.
    Desired,
    /// A create request was sent and its response has not been classified.
    AwaitingResponse,
    /// The create result is ambiguous to the SUT.
    Ambiguous,
    /// Independent inspection matched the desired resource.
    Ready,
    /// Judy cleanup was independently observed empty.
    Cleaned,
}

/// Public adapter snapshot suitable for a typed SUT observation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SutSnapshot {
    /// Adapter-owned submission identity.
    pub submission_id: String,
    /// Current bounded lifecycle state.
    pub status: SutStatus,
    /// Number of actual create submissions.
    pub create_attempts: u64,
    /// Stable AWS resource identity learned through response or inspection.
    pub bucket_resource_id: Option<String>,
}

/// Tiny deterministic SUT state machine used by M4.3 contract tests.
#[derive(Clone, Debug)]
pub struct ReferenceSut {
    spec: SutResourceSpec,
    status: SutStatus,
    create_attempts: u64,
    bucket_resource_id: Option<String>,
}

impl ReferenceSut {
    /// Construct a desired resource without contacting the emulator.
    #[must_use]
    pub const fn new(spec: SutResourceSpec) -> Self {
        Self { spec, status: SutStatus::Desired, create_attempts: 0, bucket_resource_id: None }
    }

    /// Submit one create through the emulator's public semantic API.
    ///
    /// The caller remains responsible for delivering or deliberately losing the
    /// result. This keeps response fault authority outside the SUT adapter.
    ///
    /// # Errors
    ///
    /// Returns an emulator validation or durable-state failure.
    pub fn submit_create(
        &mut self,
        emulator: &S3Emulator,
        request_id: &str,
    ) -> Result<CreateBucketResult, EmulatorError> {
        let result = emulator.create_bucket(&CreateBucketInput {
            request_id: request_id.to_owned(),
            bucket: self.spec.bucket.clone(),
            region: self.spec.region.clone(),
        })?;
        self.create_attempts = self
            .create_attempts
            .checked_add(1)
            .ok_or(EmulatorError::InvalidState("SUT create-attempt counter overflowed"))?;
        self.status = SutStatus::AwaitingResponse;
        Ok(result)
    }

    /// Accept a normally delivered create result and expose the stable identity.
    /// # Errors
    ///
    /// Returns an error if a response for another desired resource is supplied.
    pub fn observe_create_response(
        &mut self,
        result: &CreateBucketResult,
    ) -> Result<(), EmulatorError> {
        let bucket = match result {
            CreateBucketResult::Created(committed) => committed.bucket(),
            CreateBucketResult::AlreadyOwned { bucket, .. } => bucket,
        };
        if bucket.name != self.spec.bucket || bucket.region != self.spec.region {
            return Err(EmulatorError::InvalidState(
                "SUT received a create response for another desired resource",
            ));
        }
        self.bucket_resource_id = Some(bucket.resource_id.clone());
        self.status = SutStatus::Ready;
        Ok(())
    }

    /// Record that the current response was unavailable to the SUT.
    ///
    /// # Errors
    ///
    /// Returns an error unless a submitted response is currently pending.
    pub fn observe_response_loss(&mut self) -> Result<(), EmulatorError> {
        if self.status != SutStatus::AwaitingResponse {
            return Err(EmulatorError::InvalidState("SUT has no pending create response to lose"));
        }
        self.status = SutStatus::Ambiguous;
        Ok(())
    }

    /// Reconcile desired state through the emulator's independent inspection API.
    ///
    /// # Errors
    ///
    /// Returns non-green when state is absent or differs from the desired region.
    pub fn reconcile(&mut self, emulator: &S3Emulator) -> Result<SutSnapshot, EmulatorError> {
        match emulator.inspect_bucket(&self.spec.bucket)? {
            BucketObservation::Present(bucket) if bucket.region == self.spec.region => {
                self.learn_bucket(&bucket);
                self.status = SutStatus::Ready;
                Ok(self.snapshot())
            }
            BucketObservation::Present(_) => Err(EmulatorError::InvalidState(
                "SUT inspection found the bucket in a different region",
            )),
            BucketObservation::Absent => {
                Err(EmulatorError::InvalidState("SUT inspection found no desired bucket"))
            }
        }
    }

    /// Invoke run-scoped cleanup, require fresh empty inspection, and mark clean.
    ///
    /// # Errors
    ///
    /// Returns non-green when cleanup or the independent empty inspection fails.
    pub fn cleanup(&mut self, emulator: &S3Emulator) -> Result<CleanupObservation, EmulatorError> {
        let cleanup = emulator.cleanup_run()?;
        let observed = emulator.inspect_run()?;
        if cleanup.remaining != 0 || !observed.buckets.is_empty() {
            return Err(EmulatorError::InvalidState(
                "SUT cleanup did not independently observe an empty namespace",
            ));
        }
        self.status = SutStatus::Cleaned;
        Ok(cleanup)
    }

    /// Current typed adapter state without reading emulator internals.
    #[must_use]
    pub fn snapshot(&self) -> SutSnapshot {
        SutSnapshot {
            submission_id: self.spec.submission_id.clone(),
            status: self.status,
            create_attempts: self.create_attempts,
            bucket_resource_id: self.bucket_resource_id.clone(),
        }
    }

    fn learn_bucket(&mut self, bucket: &BucketSnapshot) {
        self.bucket_resource_id = Some(bucket.resource_id.clone());
    }
}
