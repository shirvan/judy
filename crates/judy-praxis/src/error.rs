//! Closed adapter failures suitable for a non-green Judy explanation.

use thiserror::Error;

/// Failure to construct, call, or validate Praxis's public HTTP boundary.
#[derive(Debug, Error)]
pub enum AdapterError {
    /// An endpoint is not an explicit supported local HTTP origin.
    #[error("invalid local HTTP endpoint: {0}")]
    InvalidEndpoint(&'static str),
    /// A public Praxis object key cannot be represented as one path segment.
    #[error("invalid Praxis path segment: {0}")]
    InvalidPathSegment(&'static str),
    /// Request construction failed before any network action.
    #[error("could not construct Praxis request: {0}")]
    RequestBuild(#[from] http::Error),
    /// The local HTTP exchange failed or timed out.
    #[error("Praxis HTTP exchange failed: {0}")]
    Transport(String),
    /// Praxis returned a non-success status with a bounded diagnostic body.
    #[error("Praxis returned HTTP {status}: {body}")]
    HttpStatus {
        /// Numeric HTTP response status.
        status: u16,
        /// Bounded UTF-8-lossy response body.
        body: String,
    },
    /// A response exceeded the adapter's hard allocation bound.
    #[error("Praxis response exceeded {limit} bytes")]
    ResponseTooLarge {
        /// Configured hard response limit.
        limit: usize,
    },
    /// A successful response was not the declared JSON projection.
    #[error("invalid Praxis JSON response: {0}")]
    InvalidJson(#[from] serde_json::Error),
    /// The event stream changed order or omitted an expected cursor position.
    #[error("Praxis event cursor gap: expected sequence {expected}, observed {observed}")]
    EventCursorGap {
        /// Next sequence required after the caller's cursor.
        expected: u64,
        /// Sequence returned by Praxis.
        observed: u64,
    },
    /// A response was structurally legal JSON but contradicted its endpoint.
    #[error("invalid Praxis response: {0}")]
    InvalidResponse(&'static str),
}
