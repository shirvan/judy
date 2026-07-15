//! Bounded JSON-over-HTTP transport with no redirects or ambient endpoint.

use std::time::Duration;

use bytes::{Bytes, BytesMut};
use http::{Method, Request, header};
use http_body_util::{BodyExt as _, Full};
use hyper::body::Incoming;
use hyper_util::{client::legacy::Client, rt::TokioExecutor};
use serde::{Serialize, de::DeserializeOwned};

use crate::{AdapterError, LocalHttpEndpoint};

const MAX_RESPONSE_BYTES: usize = 4 * 1_024 * 1_024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// Reusable local HTTP client. It owns mechanism only, never polling policy.
#[derive(Clone, Debug)]
pub struct JsonTransport {
    endpoint: LocalHttpEndpoint,
    client: Client<hyper_util::client::legacy::connect::HttpConnector, Full<Bytes>>,
}

impl JsonTransport {
    pub(crate) fn new(endpoint: LocalHttpEndpoint) -> Self {
        let mut connector = hyper_util::client::legacy::connect::HttpConnector::new();
        connector.enforce_http(true);
        let client = Client::builder(TokioExecutor::new()).build(connector);
        Self { endpoint, client }
    }

    pub(crate) async fn post<I: Serialize + Sync, O: DeserializeOwned>(
        &self,
        path: &str,
        input: &I,
    ) -> Result<O, AdapterError> {
        let bytes = self.post_bytes(path, input).await?;
        serde_json::from_slice(&bytes).map_err(AdapterError::from)
    }

    /// Perform one exchange while leaving void-versus-JSON interpretation to
    /// the operation boundary. Restate represents a successful Go `Void`
    /// handler as a zero-byte body, which is not a JSON value.
    async fn post_bytes<I: Serialize + Sync>(
        &self,
        path: &str,
        input: &I,
    ) -> Result<Bytes, AdapterError> {
        let body = serde_json::to_vec(input)?;
        self.request_bytes(path, Bytes::from(body), true).await
    }

    /// Send the exact Restate void input: zero bytes and no Content-Type.
    pub(crate) async fn post_void<O: DeserializeOwned>(
        &self,
        path: &str,
    ) -> Result<O, AdapterError> {
        let bytes = self.request_bytes(path, Bytes::new(), false).await?;
        serde_json::from_slice(&bytes).map_err(AdapterError::from)
    }

    async fn request_bytes(
        &self,
        path: &str,
        body: Bytes,
        has_json_input: bool,
    ) -> Result<Bytes, AdapterError> {
        let mut builder = Request::builder()
            .method(Method::POST)
            .uri(self.endpoint.uri(path)?)
            .header(header::ACCEPT, "application/json");
        if has_json_input {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
        }
        let request = builder.body(Full::new(body))?;
        // The timeout covers both response headers and the complete bounded
        // body. A peer that sends headers and then stalls must not pin a Judy
        // verification worker forever.
        let exchange = async {
            let response = self
                .client
                .request(request)
                .await
                .map_err(|error| AdapterError::Transport(error.to_string()))?;
            let status = response.status();
            let bytes = collect_bounded(response.into_body()).await?;
            Ok::<_, AdapterError>((status, bytes))
        };
        let (status, bytes) = tokio::time::timeout(REQUEST_TIMEOUT, exchange)
            .await
            .map_err(|_| AdapterError::Transport("request timed out".to_owned()))??;
        if !status.is_success() {
            return Err(AdapterError::HttpStatus {
                status: status.as_u16(),
                body: String::from_utf8_lossy(&bytes).into_owned(),
            });
        }
        Ok(bytes)
    }

    pub(crate) async fn post_empty<I: Serialize + Sync>(
        &self,
        path: &str,
        input: &I,
    ) -> Result<(), AdapterError> {
        let bytes = self.post_bytes(path, input).await?;
        if bytes.is_empty() {
            return Ok(());
        }
        let value: serde_json::Value = serde_json::from_slice(&bytes)?;
        if value.is_null() || value.as_object().is_some_and(serde_json::Map::is_empty) {
            Ok(())
        } else {
            Err(AdapterError::InvalidResponse("void operation returned a non-empty JSON value"))
        }
    }
}

async fn collect_bounded(mut body: Incoming) -> Result<Bytes, AdapterError> {
    let mut output = BytesMut::new();
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(|error| AdapterError::Transport(error.to_string()))?;
        if let Ok(data) = frame.into_data() {
            if output.len().saturating_add(data.len()) > MAX_RESPONSE_BYTES {
                return Err(AdapterError::ResponseTooLarge { limit: MAX_RESPONSE_BYTES });
            }
            output.extend_from_slice(&data);
        }
    }
    Ok(output.freeze())
}
