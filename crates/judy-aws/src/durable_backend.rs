//! Authoritative bridge from parsed S3 requests to durable state and faults.
//!
//! Unlike the injected protocol-test backend, this path never accepts a caller
//! supplied `committed` bit or dropped-response outcome. A private
//! [`CommittedBucket`] produced after the state transaction reaches one narrow
//! Rust gate. If that gate selects loss, this backend durably authorizes and
//! claims the one attempt before the server closes the original connection.

use std::sync::atomic::{AtomicBool, Ordering};

use thiserror::Error;

use crate::{
    AwsRequestContext, CommittedBucket, CreateBucketInput, CreateBucketResult, EmulatorError,
    ResponseLossAttempt, ResponseLossObservation, ResponseLossProposal, S3Emulator, S3Error,
    S3Request, S3Response,
};

/// Narrow post-commit decision available to a Rust-owned response gate.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CommitDecision {
    /// Render the successful create response normally.
    Deliver,
    /// Lose only this original committed create response.
    LoseResponse(ResponseLossSelection),
}

/// Exact scenario proposal selected for one committed response.
///
/// The local AWS layer deliberately knows nothing about Janet. It accepts only
/// this small, typed identity and revalidates it against the immutable run
/// manifest before recording an effect intent.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResponseLossSelection {
    /// Stable scenario fault declaration identity.
    pub fault_id: String,
    /// One-based matcher occurrence selected by scenario policy.
    pub occurrence: u64,
}

/// Failure to reach a trustworthy post-commit policy decision.
///
/// A committed bucket cannot be rolled back. The backend therefore reports a
/// post-commit failure and sends no fabricated successful response when this
/// boundary fails.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum CommitGateError {
    /// Scenario evaluation, validation, or durable publication failed.
    #[error("post-commit scenario gate rejected the response: {0}")]
    Rejected(String),
}

/// Rust policy boundary reached only after an authoritative bucket commit.
pub trait CommitGate: Send + Sync + 'static {
    /// Decide delivery for one exact server request and private committed state.
    ///
    /// # Errors
    ///
    /// Returns an error when policy cannot produce a trustworthy durable
    /// decision; the backend then fails after commit without delivering success.
    fn after_create_commit(
        &self,
        context: &AwsRequestContext,
        committed: &CommittedBucket,
    ) -> Result<CommitDecision, CommitGateError>;

    /// Acknowledge that the exact selected effect intent is durable.
    ///
    /// Janet-backed orchestration uses this callback to bind the AWS effect ID
    /// into its own evidence before the executor claims the response slot.
    ///
    /// # Errors
    ///
    /// Returns an error when the cross-ledger intent binding cannot be durably
    /// proved; the executor slot is not claimed.
    fn response_loss_intent_recorded(
        &self,
        _context: &AwsRequestContext,
        _committed: &CommittedBucket,
        _selection: &ResponseLossSelection,
        _effect_id: &str,
    ) -> Result<(), CommitGateError> {
        Ok(())
    }
}

impl std::fmt::Debug for dyn CommitGate {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("CommitGate")
    }
}

/// Gate that never injects a connection fault.
#[derive(Clone, Copy, Debug, Default)]
pub struct DeliverCommittedResponses;

impl CommitGate for DeliverCommittedResponses {
    fn after_create_commit(
        &self,
        _context: &AwsRequestContext,
        _committed: &CommittedBucket,
    ) -> Result<CommitDecision, CommitGateError> {
        Ok(CommitDecision::Deliver)
    }
}

/// Deterministic reference gate that selects the first committed create once.
#[derive(Debug)]
pub struct LoseFirstCommittedResponse {
    selected: AtomicBool,
    selection: ResponseLossSelection,
}

impl LoseFirstCommittedResponse {
    /// Construct an unused one-shot gate.
    #[must_use]
    pub fn new(fault_id: impl Into<String>, occurrence: u64) -> Self {
        Self {
            selected: AtomicBool::new(false),
            selection: ResponseLossSelection { fault_id: fault_id.into(), occurrence },
        }
    }
}

impl CommitGate for LoseFirstCommittedResponse {
    fn after_create_commit(
        &self,
        _context: &AwsRequestContext,
        _committed: &CommittedBucket,
    ) -> Result<CommitDecision, CommitGateError> {
        if self.selected.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
        {
            Ok(CommitDecision::LoseResponse(self.selection.clone()))
        } else {
            Ok(CommitDecision::Deliver)
        }
    }
}

/// Production durable semantics used by [`crate::S3Server::bind_durable`].
#[derive(Debug)]
pub struct DurableS3Backend {
    emulator: S3Emulator,
    gate: std::sync::Arc<dyn CommitGate>,
    create_serialization: std::sync::Mutex<()>,
}

impl DurableS3Backend {
    /// Bind durable S3 state to one narrow post-commit gate.
    #[must_use]
    pub fn new(emulator: S3Emulator, gate: std::sync::Arc<dyn CommitGate>) -> Self {
        Self { emulator, gate, create_serialization: std::sync::Mutex::new(()) }
    }

    /// Durable state/inspection handle used by orchestration and cleanup.
    #[must_use]
    pub const fn emulator(&self) -> &S3Emulator {
        &self.emulator
    }

    pub(crate) fn allocate_request_context(&self) -> Result<AwsRequestContext, EmulatorError> {
        self.emulator.allocate_request_context()
    }

    pub(crate) fn execute(
        &self,
        context: &AwsRequestContext,
        request: S3Request,
    ) -> Result<DurableBackendOutcome, EmulatorError> {
        match request {
            S3Request::CreateBucket { bucket, region } => {
                // Keep provider commit order, Janet reduction, effect intent,
                // and response disposition in one in-process critical section.
                // SQLite supplies the durable ordinal; this mutex prevents two
                // connection tasks from presenting those ordinals to the gate
                // out of order after their independent transactions commit.
                let _guard = self.create_serialization.lock().map_err(|_| {
                    EmulatorError::InvalidState("CreateBucket serialization was poisoned")
                })?;
                self.create_bucket(context, &bucket, region)
            }
            request => crate::provision_backend::execute(self, context, request),
        }
    }

    fn create_bucket(
        &self,
        context: &AwsRequestContext,
        bucket: &str,
        region: String,
    ) -> Result<DurableBackendOutcome, EmulatorError> {
        let input = CreateBucketInput {
            request_id: context.request_id.clone(),
            bucket: bucket.to_owned(),
            region,
        };
        let result = match self.emulator.create_bucket(&input) {
            Ok(result) => result,
            Err(error) => {
                // SQLite commit errors can be acknowledgement-ambiguous. Do
                // not label the request uncommitted until a new connection has
                // checked the server-owned request journal.
                match self.emulator.inspect_recorded_create(&input) {
                    Ok(Some(result)) => result,
                    Ok(None) | Err(_) => return Err(error),
                }
            }
        };
        match result {
            CreateBucketResult::AlreadyOwned { .. } => Ok(DurableBackendOutcome::ServiceError(
                S3Error::bucket_already_owned_by_you(bucket),
            )),
            CreateBucketResult::Created(committed) => {
                match self.gate.after_create_commit(context, &committed) {
                    Ok(CommitDecision::Deliver) => Ok(success(
                        S3Response::CreateBucket { location: format!("/{bucket}") },
                        true,
                    )),
                    Ok(CommitDecision::LoseResponse(selection)) => {
                        let Some(_policy) = self.emulator.manifest().response_loss.as_ref() else {
                            return Ok(DurableBackendOutcome::PostCommitFailure);
                        };
                        let Ok(authorized) =
                            self.emulator.authorize_response_loss(&ResponseLossProposal {
                                fault_id: selection.fault_id.clone(),
                                capability: "aws.s3.loseResponse".to_owned(),
                                phase: "afterCommit".to_owned(),
                                occurrence: selection.occurrence,
                                request_id: context.request_id.clone(),
                                transition_id: committed.transition_id().to_owned(),
                                state_digest: committed.state_digest().to_owned(),
                            })
                        else {
                            return Ok(DurableBackendOutcome::PostCommitFailure);
                        };
                        crate::process_crash::reach(crate::process_crash::Point::AfterEffectIntent);
                        if self
                            .gate
                            .response_loss_intent_recorded(
                                context,
                                &committed,
                                &selection,
                                authorized.effect_id(),
                            )
                            .is_err()
                        {
                            return Ok(DurableBackendOutcome::PostCommitFailure);
                        }
                        crate::process_crash::reach(
                            crate::process_crash::Point::AfterScenarioIntent,
                        );
                        let Ok(attempt) = self.emulator.begin_response_loss(&authorized) else {
                            return Ok(DurableBackendOutcome::PostCommitFailure);
                        };
                        crate::process_crash::reach(
                            crate::process_crash::Point::AfterEffectAttempt,
                        );
                        Ok(DurableBackendOutcome::LoseResponse { attempt })
                    }
                    Err(_error) => Ok(DurableBackendOutcome::PostCommitFailure),
                }
            }
        }
    }

    pub(crate) fn record_response_lost(
        &self,
        attempt: &ResponseLossAttempt,
    ) -> Result<(), EmulatorError> {
        self.emulator.record_response_loss_outcome(
            attempt,
            &ResponseLossObservation::ConnectionClosedBeforeResponse { bytes_sent: 0 },
        )?;
        Ok(())
    }
}

/// Internal authoritative outcomes; each variant fixes its own commit meaning.
#[derive(Debug)]
pub enum DurableBackendOutcome {
    /// A modeled response with an authoritative provider commit classification.
    SuccessResponse {
        /// REST-XML response to render.
        response: S3Response,
        /// Whether this request committed a provider mutation.
        committed: bool,
    },
    /// No provider mutation occurred.
    ServiceError(S3Error),
    /// One committed create response has a durable authorized attempt.
    LoseResponse { attempt: ResponseLossAttempt },
    /// Bucket state committed, but the post-commit fault lifecycle failed.
    PostCommitFailure,
}

const fn success(response: S3Response, committed: bool) -> DurableBackendOutcome {
    DurableBackendOutcome::SuccessResponse { response, committed }
}
