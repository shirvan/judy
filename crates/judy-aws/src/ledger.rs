//! In-memory wire-observation ledger.
//!
//! Records are produced by Judy's HTTP boundary, not by an external AWS source.
//! They prove what this emulator parsed, what its backend reported, and what the
//! boundary did with the connection. They do not independently prove hidden
//! provider state. Receive sequence supplies stable order even when concurrent
//! requests finish and acquire the ledger lock out of order.

use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};

/// Normalized request evidence recorded independently of provider state.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RequestRecord {
    /// Monotonic receive sequence.
    pub sequence: u64,
    /// AWS request identifier returned on the wire when a response exists.
    pub request_id: String,
    /// HTTP method.
    pub method: String,
    /// Request URI, including subresource query.
    pub uri: String,
    /// Parsed AWS operation, or `Unrecognized` for parser errors.
    pub operation: String,
    /// Target bucket, if parsed.
    pub bucket: Option<String>,
    /// Final wire outcome.
    pub outcome: LedgerOutcome,
    /// Whether a semantic provider mutation committed.
    pub committed: bool,
}

/// Coarse wire outcomes suitable for assertions and fault reports.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LedgerOutcome {
    /// Successful service response.
    Success,
    /// AWS service error response.
    ServiceError {
        /// Smithy/AWS error code returned to the client.
        code: String,
        /// HTTP response status.
        status: u16,
    },
    /// Request rejected by the wire parser.
    ProtocolError {
        /// Judy protocol error code returned to the client.
        code: String,
        /// HTTP response status.
        status: u16,
    },
    /// Connection closed without a response.
    ConnectionDropped {
        /// Evidence-friendly reason supplied by the backend.
        reason: String,
    },
}

/// Thread-safe, append-only request ledger.
///
/// The lock protects only short clone or append sections; backend execution and
/// response rendering never occur while it is held. A poisoned private lock
/// yields an empty snapshot or ignores an append, preserving the established
/// non-panicking diagnostic behavior. Durable proof storage will use a separate
/// fail-closed ledger rather than treating this in-memory view as authoritative.
#[derive(Clone, Debug, Default)]
pub struct RequestLedger(Arc<RwLock<Vec<RequestRecord>>>);

impl RequestLedger {
    /// Return a stable snapshot ordered by receive sequence.
    #[must_use]
    pub fn snapshot(&self) -> Vec<RequestRecord> {
        let mut records = self.0.read().map_or_else(|_| Vec::new(), |records| records.clone());
        records.sort_unstable_by_key(|record| record.sequence);
        records
    }

    /// Append after the request reaches a final wire outcome.
    pub(crate) fn append(&self, record: RequestRecord) {
        if let Ok(mut records) = self.0.write() {
            records.push(record);
        }
    }
}
