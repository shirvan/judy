//! Local AWS-compatible protocol endpoint and state emulator for Judy scenarios.
//!
//! Clients aim their AWS SDKs at this local server. The crate does not discover
//! credentials or forward requests to an external AWS service.
//!
//! This crate owns HTTP parsing, REST-XML projection, response encoding,
//! connection-level faults, durable bucket/configuration state, and normalized
//! wire evidence. [`DurableS3Backend`] is authoritative for the local Provision
//! companion; [`S3Backend`] remains only a parser/renderer test seam. The surface
//! is a narrow declared S3 envelope, not a general S3-conformance claim.

#![allow(clippy::multiple_crate_versions)]
#![deny(missing_docs)]

mod authority;
mod authority_effect;
mod authority_model;
mod authority_replay;
mod bucket_create;
mod bucket_delete;
mod cleanup;
mod configuration;
mod durable_backend;
mod durable_model;
mod effect;
mod effect_inspection;
mod effect_model;
mod effect_record;
mod emulator;
mod emulator_schema;
mod emulator_store;
mod error;
mod ledger;
mod model;
mod process_crash;
mod provision_backend;
mod reference_sut;
mod request;
mod response;
mod server;
mod server_outcome;

pub use authority_model::{AwsAuthorityEffect, AwsAuthoritySummary};
pub use configuration::{
    BucketConfigurationInput, BucketConfigurationMutation, BucketConfigurationResult,
};
pub use durable_backend::{
    CommitDecision, CommitGate, CommitGateError, DeliverCommittedResponses, DurableS3Backend,
    LoseFirstCommittedResponse, ResponseLossSelection,
};
pub use durable_model::{
    AwsRunManifest, BucketObservation, BucketSnapshot, CleanupObservation, CommittedBucket,
    CreateBucketInput, CreateBucketResult, DeleteBucketInput, DeleteBucketResult, S3RunObservation,
};
pub use effect_inspection::EffectInspection;
pub use effect_model::{
    AuthorizedResponseLoss, EffectStatus, ResponseLossAttempt, ResponseLossObservation,
    ResponseLossPolicy, ResponseLossProposal,
};
pub use emulator::S3Emulator;
pub use error::EmulatorError;
pub use ledger::{LedgerOutcome, RequestLedger, RequestRecord};
pub use model::{
    AwsRequestContext, BackendFuture, BucketSummary, EncryptionAlgorithm, S3_OPERATION_NAMES,
    S3Backend, S3Error, S3Outcome, S3Request, S3Response, VersioningStatus,
};
pub use process_crash::{TEST_PROCESS_CRASH_ENV, validate_test_process_crash_environment};
pub use reference_sut::{ReferenceSut, SutResourceSpec, SutSnapshot, SutStatus};
pub use server::{RunningS3Server, S3Server, ServerError};

#[cfg(test)]
mod authority_tests;
#[cfg(test)]
mod cleanup_companion_tests;
#[cfg(test)]
mod crash_matrix_tests;
#[cfg(test)]
mod provision_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod vertical_tests;
