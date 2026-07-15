//! HTTP request collection and narrow S3 REST-XML projection.
//!
//! This parser intentionally accepts only one path-style bucket segment and six
//! modeled subresources. It does not implement virtual-host routing, `SigV4`,
//! general URI normalization, or the complete Smithy REST-XML trait set. Those
//! omissions are authority limits, not behavior delegated silently to a generic
//! framework.

use std::collections::BTreeMap;

use bytes::{Bytes, BytesMut};
use http::{Method, Request, Uri};
use http_body_util::BodyExt;
use hyper::body::Incoming;
use quick_xml::de::from_str;
use serde::Deserialize;

use crate::{EncryptionAlgorithm, S3Error, S3Request, VersioningStatus};

/// Hard allocation bound for a collected request body.
///
/// The limit is checked incrementally for every data frame before extending the
/// buffer. HTTP trailers are ignored because none of the declared operations use
/// them. `saturating_add` keeps the check safe even for adversarial frame lengths.
const MAX_BODY_BYTES: usize = 1024 * 1024;

/// Parsed request plus the original method and URI retained for evidence.
#[derive(Debug)]
pub struct ParsedRequest {
    pub operation: S3Request,
    pub method: String,
    pub uri: String,
}

/// Collect and project one Hyper request into the declared semantic surface.
pub async fn parse_request(request: Request<Incoming>) -> Result<ParsedRequest, S3Error> {
    // Method and URI are copied before consuming the body so successful parsing
    // retains the same client-visible request identity used by ledger evidence.
    let method = request.method().clone();
    let uri = request.uri().clone();
    reject_unsupported_headers(&request)?;
    let bucket = parse_bucket(&uri)?;
    let query = uri.query().unwrap_or_default();
    let subresource = subresource(query)?;
    let body = read_body(request.into_body()).await?;

    let operation = match (method.clone(), bucket, subresource) {
        (Method::GET, None, None) => S3Request::ListBuckets,
        (Method::PUT, Some(bucket), None) => {
            let region = parse_create_region(&body)?;
            S3Request::CreateBucket { bucket, region }
        }
        (Method::HEAD, Some(bucket), None) => S3Request::HeadBucket { bucket },
        (Method::GET, Some(bucket), Some(Subresource::Versions)) => {
            S3Request::ListObjectVersions { bucket }
        }
        (Method::GET, Some(bucket), Some(Subresource::ListObjectsV2)) => {
            S3Request::ListObjectsV2 { bucket }
        }
        (Method::GET, Some(bucket), Some(Subresource::Location)) => {
            S3Request::GetBucketLocation { bucket }
        }
        (Method::GET, Some(bucket), Some(Subresource::Versioning)) => {
            S3Request::GetBucketVersioning { bucket }
        }
        (Method::PUT, Some(bucket), Some(Subresource::Versioning)) => {
            S3Request::PutBucketVersioning { bucket, status: parse_versioning(&body)? }
        }
        (Method::GET, Some(bucket), Some(Subresource::Tagging)) => {
            S3Request::GetBucketTagging { bucket }
        }
        (Method::PUT, Some(bucket), Some(Subresource::Tagging)) => {
            S3Request::PutBucketTagging { bucket, tags: parse_tags(&body)? }
        }
        (Method::DELETE, Some(bucket), Some(Subresource::Tagging)) => {
            S3Request::DeleteBucketTagging { bucket }
        }
        (Method::GET, Some(bucket), Some(Subresource::Encryption)) => {
            S3Request::GetBucketEncryption { bucket }
        }
        (Method::PUT, Some(bucket), Some(Subresource::Encryption)) => {
            S3Request::PutBucketEncryption { bucket, algorithm: parse_encryption(&body)? }
        }
        (Method::DELETE, Some(bucket), None) => S3Request::DeleteBucket { bucket },
        _ => return Err(protocol_error(501, "NotImplemented", "Operation is not modeled")),
    };
    Ok(ParsedRequest { operation, method: method.to_string(), uri: uri.to_string() })
}

/// Collect body data frames without trusting `Content-Length` as an allocation bound.
async fn read_body(mut body: Incoming) -> Result<Bytes, S3Error> {
    let mut result = BytesMut::new();
    while let Some(frame) = body.frame().await {
        let frame = frame
            .map_err(|_| protocol_error(400, "InvalidRequest", "Request body could not be read"))?;
        if let Ok(data) = frame.into_data() {
            if result.len().saturating_add(data.len()) > MAX_BODY_BYTES {
                return Err(protocol_error(
                    413,
                    "EntityTooLarge",
                    "Request body exceeds Judy's S3 boundary limit",
                ));
            }
            result.extend_from_slice(&data);
        }
    }
    Ok(result.freeze())
}

/// Parse the only supported addressing form: `/` or one path-style bucket segment.
fn parse_bucket(uri: &Uri) -> Result<Option<String>, S3Error> {
    let path = uri.path();
    if path == "/" || path.is_empty() {
        return Ok(None);
    }
    let encoded = path.strip_prefix('/').unwrap_or(path);
    if encoded.is_empty() || encoded.contains('/') {
        return Err(protocol_error(400, "InvalidURI", "Expected one path-style bucket segment"));
    }
    percent_decode(encoded).map(Some)
}

/// Decode `%HH` path bytes while leaving other bytes, including `+`, unchanged.
fn percent_decode(value: &str) -> Result<String, S3Error> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return Err(protocol_error(400, "InvalidURI", "Invalid percent encoding"));
            }
            let high = hex(bytes[index + 1])?;
            let low = hex(bytes[index + 2])?;
            decoded.push((high << 4) | low);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded)
        .map_err(|_| protocol_error(400, "InvalidURI", "Bucket path is not UTF-8"))
}

/// Convert one ASCII hexadecimal digit used by path percent encoding.
fn hex(value: u8) -> Result<u8, S3Error> {
    match value {
        b'0'..=b'9' => Ok(value - b'0'),
        b'a'..=b'f' => Ok(value - b'a' + 10),
        b'A'..=b'F' => Ok(value - b'A' + 10),
        _ => Err(protocol_error(400, "InvalidURI", "Invalid percent encoding")),
    }
}

/// Accept exactly one recognized raw query name, with or without an equals sign.
///
/// Query names are not percent-decoded. Unknown or combined members fail closed
/// so they cannot silently change the meaning of a claimed supported operation.
fn subresource(query: &str) -> Result<Option<Subresource>, S3Error> {
    let selected = match query {
        "" => None,
        "location" | "location=" => Some(Subresource::Location),
        "versioning" | "versioning=" => Some(Subresource::Versioning),
        "tagging" | "tagging=" => Some(Subresource::Tagging),
        "encryption" | "encryption=" => Some(Subresource::Encryption),
        "versions" | "versions=" => Some(Subresource::Versions),
        "list-type=2" => Some(Subresource::ListObjectsV2),
        _ => {
            return Err(protocol_error(
                501,
                "NotImplemented",
                "Query member is outside Judy's declared S3 envelope",
            ));
        }
    };
    Ok(selected)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Subresource {
    Location,
    Versioning,
    Tagging,
    Encryption,
    Versions,
    ListObjectsV2,
}

/// Reject modeled headers whose semantics the bounded parser cannot preserve.
fn reject_unsupported_headers(request: &Request<Incoming>) -> Result<(), S3Error> {
    for name in ["x-amz-expected-bucket-owner", "x-amz-mfa"] {
        if request.headers().contains_key(name) {
            return Err(protocol_error(
                501,
                "NotImplemented",
                "Request header is outside Judy's declared S3 envelope",
            ));
        }
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "PascalCase")]
struct CreateBucketConfiguration {
    #[serde(rename = "@xmlns", default)]
    _xmlns: Option<String>,
    location_constraint: String,
}

/// Decode `CreateBucketConfiguration`; an omitted body means `us-east-1`.
fn parse_create_region(body: &[u8]) -> Result<String, S3Error> {
    if body.is_empty() {
        return Ok("us-east-1".to_owned());
    }
    let config: CreateBucketConfiguration = parse_xml(body)?;
    if config.location_constraint.is_empty() {
        return Err(protocol_error(400, "MalformedXML", "LocationConstraint is empty"));
    }
    Ok(config.location_constraint)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "PascalCase")]
struct VersioningConfiguration {
    #[serde(rename = "@xmlns", default)]
    _xmlns: Option<String>,
    status: String,
}

/// Decode the two versioning states in Judy's declared surface.
fn parse_versioning(body: &[u8]) -> Result<VersioningStatus, S3Error> {
    let config: VersioningConfiguration = parse_xml(body)?;
    match config.status.as_str() {
        "Enabled" => Ok(VersioningStatus::Enabled),
        "Suspended" => Ok(VersioningStatus::Suspended),
        _ => Err(protocol_error(400, "MalformedXML", "Unsupported versioning status")),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "PascalCase")]
struct TaggingDocument {
    #[serde(rename = "@xmlns", default)]
    _xmlns: Option<String>,
    tag_set: TagSet,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "PascalCase")]
struct TagSet {
    #[serde(default)]
    tag: Vec<TagDocument>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "PascalCase")]
struct TagDocument {
    key: String,
    value: String,
}

/// Decode a non-empty replacement tag set and reject duplicate keys.
fn parse_tags(body: &[u8]) -> Result<BTreeMap<String, String>, S3Error> {
    let document: TaggingDocument = parse_xml(body)?;
    let mut tags = BTreeMap::new();
    for tag in document.tag_set.tag {
        if tags.insert(tag.key, tag.value).is_some() {
            return Err(protocol_error(400, "InvalidTag", "Duplicate tag key"));
        }
    }
    if tags.is_empty() {
        return Err(protocol_error(400, "MalformedXML", "TagSet must not be empty"));
    }
    Ok(tags)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "PascalCase")]
struct EncryptionDocument {
    #[serde(rename = "@xmlns", default)]
    _xmlns: Option<String>,
    rule: Vec<EncryptionRule>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "PascalCase")]
struct EncryptionRule {
    apply_server_side_encryption_by_default: EncryptionDefault,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "PascalCase")]
struct EncryptionDefault {
    #[serde(rename = "SSEAlgorithm")]
    algorithm: String,
}

/// Decode the first encryption rule in the currently modeled envelope.
///
/// Additional rules, KMS key IDs, bucket-key settings, and other Smithy members
/// are not projected yet. Serde may tolerate unknown XML members; their omission
/// must not be interpreted as conformance for those features.
fn parse_encryption(body: &[u8]) -> Result<EncryptionAlgorithm, S3Error> {
    let document: EncryptionDocument = parse_xml(body)?;
    if document.rule.len() != 1 {
        return Err(protocol_error(400, "MalformedXML", "Exactly one encryption rule is required"));
    }
    let rule = &document.rule[0];
    match rule.apply_server_side_encryption_by_default.algorithm.as_str() {
        "AES256" => Ok(EncryptionAlgorithm::Aes256),
        "aws:kms" => Ok(EncryptionAlgorithm::AwsKms),
        _ => Err(protocol_error(400, "InvalidArgument", "Unsupported encryption algorithm")),
    }
}

/// Decode UTF-8 REST-XML while presenting stable AWS-style protocol errors.
///
/// Parser diagnostics are intentionally not reflected to the client; doing so
/// would make wire output dependent on the XML library version and expose
/// implementation details instead of the declared protocol contract.
fn parse_xml<T: for<'de> Deserialize<'de>>(body: &[u8]) -> Result<T, S3Error> {
    let source = std::str::from_utf8(body)
        .map_err(|_| protocol_error(400, "MalformedXML", "XML body is not UTF-8"))?;
    from_str(source).map_err(|_| protocol_error(400, "MalformedXML", "XML body is malformed"))
}

/// Construct a parser-owned service-shaped error with no resource binding.
fn protocol_error(status: u16, code: &str, message: &str) -> S3Error {
    S3Error { status, code: code.to_owned(), message: message.to_owned(), resource: None }
}
