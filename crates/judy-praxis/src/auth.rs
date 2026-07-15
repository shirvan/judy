//! Runtime account configuration through Praxis's public `AuthService` object.

use std::fmt;

use serde::Serialize;

use crate::{AdapterError, LocalHttpEndpoint, PraxisClient, endpoint::path_segment};

/// Static test account configuration pointing Praxis's AWS SDK at Judy.
#[derive(Clone, Eq, PartialEq)]
pub struct AccountConfiguration {
    /// AWS region supplied to the Praxis AWS client.
    pub region: String,
    /// Dummy access key used only for local request signing.
    pub access_key_id: String,
    /// Dummy secret used only for local request signing.
    pub secret_access_key: String,
    /// Judy's endpoint as reachable from the Praxis process or container.
    pub aws_endpoint: LocalHttpEndpoint,
}

impl fmt::Debug for AccountConfiguration {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AccountConfiguration")
            .field("region", &self.region)
            .field("access_key_id", &"<redacted>")
            .field("secret_access_key", &"<redacted>")
            .field("aws_endpoint", &self.aws_endpoint)
            .finish()
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ConfigureRequest<'a> {
    config: ConfigureBody<'a>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ConfigureBody<'a> {
    region: &'a str,
    credential_source: &'static str,
    access_key_id: &'a str,
    secret_access_key: &'a str,
    endpoint_url: &'a str,
}

impl PraxisClient {
    /// Configure one isolated Praxis account alias to send AWS traffic to Judy.
    ///
    /// # Errors
    ///
    /// Returns an error for an unsafe alias, HTTP failure, or non-void response.
    pub async fn configure_account(
        &self,
        alias: &str,
        configuration: &AccountConfiguration,
    ) -> Result<(), AdapterError> {
        if configuration.region.is_empty()
            || configuration.access_key_id.is_empty()
            || configuration.secret_access_key.is_empty()
        {
            return Err(AdapterError::InvalidResponse(
                "account region and static credentials must be non-empty",
            ));
        }
        let alias = path_segment(alias)?;
        self.transport
            .post_empty(
                &format!("/AuthService/{alias}/Configure"),
                &ConfigureRequest {
                    config: ConfigureBody {
                        region: &configuration.region,
                        credential_source: "static",
                        access_key_id: &configuration.access_key_id,
                        secret_access_key: &configuration.secret_access_key,
                        endpoint_url: configuration.aws_endpoint.as_str(),
                    },
                },
            )
            .await
    }
}
