//! Explicit local endpoint parsing and safe path-segment projection.

use std::fmt::Write as _;

use http::Uri;

use crate::AdapterError;

/// An explicit local plain-HTTP origin used by a Judy verification run.
///
/// Judy intentionally refuses HTTPS, default ports, credentials, paths, query
/// strings, and arbitrary hosts here. Ordinary verification must not turn a
/// user-controlled Praxis endpoint into general network authority.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocalHttpEndpoint {
    origin: String,
}

impl LocalHttpEndpoint {
    /// Parse `http://HOST:PORT` for loopback, `localhost`, or Docker's explicit
    /// host bridge name.
    ///
    /// # Errors
    ///
    /// Returns [`AdapterError::InvalidEndpoint`] for every non-local or
    /// ambiguous endpoint form.
    pub fn parse(value: &str) -> Result<Self, AdapterError> {
        let uri: Uri =
            value.parse().map_err(|_| AdapterError::InvalidEndpoint("endpoint is not a URI"))?;
        if uri.scheme_str() != Some("http") {
            return Err(AdapterError::InvalidEndpoint("scheme must be http"));
        }
        let authority =
            uri.authority().ok_or(AdapterError::InvalidEndpoint("authority is required"))?;
        if authority.as_str().contains('@') {
            return Err(AdapterError::InvalidEndpoint("credentials are not allowed"));
        }
        match authority.port_u16() {
            Some(1..) => {}
            Some(0) => return Err(AdapterError::InvalidEndpoint("port zero is not usable")),
            None => return Err(AdapterError::InvalidEndpoint("an explicit port is required")),
        }
        let host = authority.host();
        // `http::Authority` retains IPv6 brackets in some versions. Strip
        // only the syntactic pair before applying the loopback predicate.
        let address_host =
            host.strip_prefix('[').and_then(|host| host.strip_suffix(']')).unwrap_or(host);
        let local = host.eq_ignore_ascii_case("localhost")
            || host.eq_ignore_ascii_case("host.docker.internal")
            || address_host.parse::<std::net::IpAddr>().is_ok_and(|address| address.is_loopback());
        if !local {
            return Err(AdapterError::InvalidEndpoint("host is not an allowed local address"));
        }
        if uri.path() != "" && uri.path() != "/" {
            return Err(AdapterError::InvalidEndpoint("base path is not allowed"));
        }
        if uri.query().is_some() {
            return Err(AdapterError::InvalidEndpoint("query is not allowed"));
        }
        Ok(Self { origin: format!("http://{authority}") })
    }

    pub(crate) fn uri(&self, path: &str) -> Result<Uri, AdapterError> {
        format!("{}{path}", self.origin)
            .parse()
            .map_err(|_| AdapterError::InvalidEndpoint("operation path produced an invalid URI"))
    }

    /// Return the exact normalized origin without a trailing slash.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.origin
    }
}

/// Encode an opaque Praxis object key as exactly one URI path segment.
pub fn path_segment(value: &str) -> Result<String, AdapterError> {
    if value.is_empty() || value.len() > 256 || value.chars().any(char::is_control) {
        return Err(AdapterError::InvalidPathSegment(
            "segment is empty, oversized, or contains control text",
        ));
    }
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else {
            // Writing to a String cannot fail. Uppercase hex produces one
            // canonical path identity for evidence and request assertions.
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    Ok(encoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_is_explicit_and_local() {
        for accepted in [
            "http://127.0.0.1:8080",
            "http://[::1]:8080/",
            "http://localhost:8080",
            "http://host.docker.internal:4567",
        ] {
            LocalHttpEndpoint::parse(accepted).expect("explicit local endpoint should parse");
        }
        for rejected in [
            "https://localhost:8080",
            "http://localhost",
            "http://localhost:0",
            "http://example.com:8080",
            "http://user@localhost:8080",
            "http://localhost:8080/base",
            "http://localhost:8080/?query=yes",
        ] {
            assert!(LocalHttpEndpoint::parse(rejected).is_err(), "accepted {rejected}");
        }
    }

    #[test]
    fn object_keys_are_one_canonical_segment() {
        assert_eq!(path_segment("alpha/beta").expect("segment should encode"), "alpha%2Fbeta");
        assert!(path_segment("").is_err());
    }
}
