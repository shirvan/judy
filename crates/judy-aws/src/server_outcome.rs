//! Final wire actions for protocol-test and durable backend outcomes.
//!
//! The listener owns sockets and request sequencing; this module owns the
//! smaller decision of turning one completed backend result into one ledger
//! record plus either an HTTP response or an intentional connection close.

use bytes::Bytes;
use http::Response;
use http_body_util::Full;
use thiserror::Error;

use crate::{
    LedgerOutcome, RequestLedger, RequestRecord, ResponseLossAttempt, S3Error, S3Outcome,
    durable_backend::DurableBackendOutcome,
    response::{render_error, render_success},
};

/// Internal Hyper error used solely to close a connection without a response.
#[derive(Debug, Error)]
#[error("connection intentionally dropped: {reason}")]
pub struct DropConnection {
    reason: String,
}

impl DropConnection {
    pub(super) fn new(reason: impl Into<String>) -> Self {
        Self { reason: reason.into() }
    }
}

/// Request fields shared by all final-outcome ledger records.
pub struct RequestEvidence {
    pub sequence: u64,
    pub request_id: String,
    pub method: String,
    pub uri: String,
    pub operation: String,
    pub bucket: Option<String>,
}

/// Preserve the broad synthetic backend solely for wire characterization.
pub fn handle_protocol_outcome(
    outcome: S3Outcome,
    evidence: RequestEvidence,
    ledger: &RequestLedger,
) -> Result<Response<Full<Bytes>>, DropConnection> {
    match outcome {
        S3Outcome::Respond { result: Ok(response), committed } => {
            ledger.append(RequestRecord {
                sequence: evidence.sequence,
                request_id: evidence.request_id.clone(),
                method: evidence.method,
                uri: evidence.uri,
                operation: evidence.operation,
                bucket: evidence.bucket,
                outcome: LedgerOutcome::Success,
                committed,
            });
            Ok(render_success(response, &evidence.request_id))
        }
        S3Outcome::Respond { result: Err(error), committed } => {
            let head_only = evidence.operation == "HeadBucket";
            ledger.append(RequestRecord {
                sequence: evidence.sequence,
                request_id: evidence.request_id.clone(),
                method: evidence.method,
                uri: evidence.uri,
                operation: evidence.operation,
                bucket: evidence.bucket,
                outcome: LedgerOutcome::ServiceError {
                    code: error.code.clone(),
                    status: error.status,
                },
                committed,
            });
            Ok(render_error(&error, &evidence.request_id, head_only))
        }
        S3Outcome::DropConnection { reason, committed } => {
            // This append precedes returning the transport error. For a
            // committed response-loss fault, the order is backend commit ->
            // ledger outcome -> connection close.
            ledger.append(RequestRecord {
                sequence: evidence.sequence,
                request_id: evidence.request_id,
                method: evidence.method,
                uri: evidence.uri,
                operation: evidence.operation,
                bucket: evidence.bucket,
                outcome: LedgerOutcome::ConnectionDropped { reason: reason.clone() },
                committed,
            });
            Err(DropConnection { reason })
        }
    }
}

/// Convert authoritative durable outcomes into exactly one wire action.
pub fn handle_durable_outcome(
    outcome: Result<DurableBackendOutcome, crate::EmulatorError>,
    evidence: RequestEvidence,
    ledger: &RequestLedger,
    pending_response_loss: &std::sync::Mutex<Option<ResponseLossAttempt>>,
) -> Result<Response<Full<Bytes>>, DropConnection> {
    match outcome {
        Ok(DurableBackendOutcome::SuccessResponse { response, committed }) => {
            ledger.append(RequestRecord {
                sequence: evidence.sequence,
                request_id: evidence.request_id.clone(),
                method: evidence.method,
                uri: evidence.uri,
                operation: evidence.operation,
                bucket: evidence.bucket,
                outcome: LedgerOutcome::Success,
                committed,
            });
            Ok(render_success(response, &evidence.request_id))
        }
        Ok(DurableBackendOutcome::ServiceError(error)) => {
            let head_only = evidence.operation == "HeadBucket";
            ledger.append(RequestRecord {
                sequence: evidence.sequence,
                request_id: evidence.request_id.clone(),
                method: evidence.method,
                uri: evidence.uri,
                operation: evidence.operation,
                bucket: evidence.bucket,
                outcome: LedgerOutcome::ServiceError {
                    code: error.code.clone(),
                    status: error.status,
                },
                committed: false,
            });
            Ok(render_error(&error, &evidence.request_id, head_only))
        }
        Ok(DurableBackendOutcome::LoseResponse { attempt }) => {
            // Hand the private attempt to the connection task before returning
            // the service error. Only that task can observe Hyper actually
            // terminate without a response; until then the durable state is
            // intentionally Ambiguous.
            let reason = "response_loss_selected_after_commit".to_owned();
            if let Ok(mut pending) = pending_response_loss.lock() {
                *pending = Some(attempt);
            } else {
                return Ok(internal_error(evidence, ledger, true));
            }
            ledger.append(RequestRecord {
                sequence: evidence.sequence,
                request_id: evidence.request_id,
                method: evidence.method,
                uri: evidence.uri,
                operation: evidence.operation,
                bucket: evidence.bucket,
                outcome: LedgerOutcome::ConnectionDropped { reason: reason.clone() },
                committed: true,
            });
            Err(DropConnection { reason })
        }
        Ok(DurableBackendOutcome::PostCommitFailure) => {
            // The bucket transaction is authoritative even though the
            // post-commit gate could not complete its fault lifecycle.
            Ok(internal_error(evidence, ledger, true))
        }
        Err(_error) => {
            // Storage failure before the backend produces a typed post-commit
            // outcome is not claimed as a successful provider transition. The
            // durable transition journal remains the authority for recovery.
            Ok(internal_error(evidence, ledger, false))
        }
    }
}

/// Render one stable internal error while preserving known commit state.
fn internal_error(
    evidence: RequestEvidence,
    ledger: &RequestLedger,
    committed: bool,
) -> Response<Full<Bytes>> {
    let error = S3Error::internal_error();
    ledger.append(RequestRecord {
        sequence: evidence.sequence,
        request_id: evidence.request_id.clone(),
        method: evidence.method,
        uri: evidence.uri,
        operation: evidence.operation,
        bucket: evidence.bucket,
        outcome: LedgerOutcome::ServiceError { code: error.code.clone(), status: error.status },
        committed,
    });
    render_error(&error, &evidence.request_id, false)
}
