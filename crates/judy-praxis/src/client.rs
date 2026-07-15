//! Shared client handle used by the operation-focused modules.

use crate::{LocalHttpEndpoint, transport::JsonTransport};

/// Client for the narrow Praxis public surface required by Judy Alpha 1.
#[derive(Clone, Debug)]
pub struct PraxisClient {
    pub(crate) transport: JsonTransport,
}

impl PraxisClient {
    /// Construct a client bound to one already-validated local Restate ingress.
    #[must_use]
    pub fn new(endpoint: LocalHttpEndpoint) -> Self {
        Self { transport: JsonTransport::new(endpoint) }
    }
}
