//! Deterministic rendering of modeled outcomes into S3 REST-XML responses.
//!
//! Rendering is deliberately explicit rather than a general-purpose XML object
//! mapper. This makes element order, namespace placement, empty-element choices,
//! error bodies, and escaping visible to reviewers and stable for SDK oracles.
//! Members omitted here remain unimplemented even if the semantic model could
//! carry similar information.

use std::fmt::Write as _;

use bytes::Bytes;
use http::{HeaderValue, Response, StatusCode, header};
use http_body_util::Full;

use crate::{S3Error, S3Response, VersioningStatus};

const XML_CONTENT_TYPE: &str = "application/xml";

/// Render one modeled successful result.
pub fn render_success(response: S3Response, request_id: &str) -> Response<Full<Bytes>> {
    let (status, body, region, location) = match response {
        S3Response::Empty => (StatusCode::OK, String::new(), None, None),
        S3Response::NoContent => (StatusCode::NO_CONTENT, String::new(), None, None),
        S3Response::CreateBucket { location } => {
            (StatusCode::OK, String::new(), None, Some(location))
        }
        S3Response::HeadBucket { region } => (StatusCode::OK, String::new(), Some(region), None),
        S3Response::EmptyObjectVersions { bucket } => {
            (StatusCode::OK, empty_versions_xml(&bucket), None, None)
        }
        S3Response::EmptyObjectsV2 { bucket } => {
            (StatusCode::OK, empty_objects_v2_xml(&bucket), None, None)
        }
        S3Response::ListBuckets { buckets } => {
            (StatusCode::OK, list_buckets_xml(buckets), None, None)
        }
        S3Response::BucketLocation { region } => {
            // S3 represents us-east-1 with an empty LocationConstraint value.
            let wire_region = if region == "us-east-1" { "" } else { region.as_str() };
            (
                StatusCode::OK,
                format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?><LocationConstraint xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">{}</LocationConstraint>",
                    xml_escape(wire_region)
                ),
                None,
                None,
            )
        }
        S3Response::BucketVersioning { status } => {
            // Never-configured versioning is omission of Status, not an invented
            // disabled state or an empty Status element.
            let status = status.map_or(String::new(), |status| {
                let value = match status {
                    VersioningStatus::Enabled => "Enabled",
                    VersioningStatus::Suspended => "Suspended",
                };
                format!("<Status>{value}</Status>")
            });
            (
                StatusCode::OK,
                format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?><VersioningConfiguration xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">{status}</VersioningConfiguration>"
                ),
                None,
                None,
            )
        }
        S3Response::BucketTagging { tags } => {
            let mut entries = String::new();
            for (key, value) in tags {
                let _ = write!(
                    entries,
                    "<Tag><Key>{}</Key><Value>{}</Value></Tag>",
                    xml_escape(&key),
                    xml_escape(&value)
                );
            }
            (
                StatusCode::OK,
                format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Tagging xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><TagSet>{entries}</TagSet></Tagging>"
                ),
                None,
                None,
            )
        }
        S3Response::BucketEncryption { algorithm } => (
            StatusCode::OK,
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ServerSideEncryptionConfiguration xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><Rule><ApplyServerSideEncryptionByDefault><SSEAlgorithm>{}</SSEAlgorithm></ApplyServerSideEncryptionByDefault></Rule></ServerSideEncryptionConfiguration>",
                algorithm.as_aws_str()
            ),
            None,
            None,
        ),
    };
    // Each closed response variant carries the exact status distinction needed
    // by the declared envelope; callers cannot supply an arbitrary status.
    let mut rendered = response_builder(status, request_id, &body);
    if let Some(region) = region
        && let Ok(value) = HeaderValue::from_str(&region)
    {
        rendered.headers_mut().insert("x-amz-bucket-region", value);
    }
    if let Some(location) = location
        && let Ok(value) = HeaderValue::from_str(&location)
    {
        rendered.headers_mut().insert(header::LOCATION, value);
    }
    rendered
}

/// Render only the closed, empty result Judy's no-object model can prove.
fn empty_versions_xml(bucket: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ListVersionsResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><Name>{}</Name><Prefix></Prefix><KeyMarker></KeyMarker><VersionIdMarker></VersionIdMarker><MaxKeys>1000</MaxKeys><IsTruncated>false</IsTruncated></ListVersionsResult>",
        xml_escape(bucket)
    )
}

/// Render only the closed, empty V2 listing Judy's no-object model can prove.
fn empty_objects_v2_xml(bucket: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ListBucketResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><Name>{}</Name><Prefix></Prefix><KeyCount>0</KeyCount><MaxKeys>1000</MaxKeys><IsTruncated>false</IsTruncated></ListBucketResult>",
        xml_escape(bucket)
    )
}

fn list_buckets_xml(buckets: Vec<crate::BucketSummary>) -> String {
    let mut entries = String::new();
    for bucket in buckets {
        // Writing into String is infallible; `write!` avoids temporary entries.
        let _ = write!(
            entries,
            "<Bucket><Name>{}</Name><CreationDate>{}</CreationDate></Bucket>",
            xml_escape(&bucket.name),
            xml_escape(&bucket.creation_date)
        );
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ListAllMyBucketsResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><Owner><ID>judy</ID><DisplayName>judy</DisplayName></Owner><Buckets>{entries}</Buckets></ListAllMyBucketsResult>"
    )
}

/// Render a service or parser error, omitting XML for `HeadBucket`.
pub fn render_error(error: &S3Error, request_id: &str, head_only: bool) -> Response<Full<Bytes>> {
    let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let resource = error
        .resource
        .as_ref()
        .map_or(String::new(), |value| format!("<Resource>{}</Resource>", xml_escape(value)));
    let body = if head_only {
        String::new()
    } else {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Error><Code>{}</Code><Message>{}</Message>{resource}<RequestId>{}</RequestId></Error>",
            xml_escape(&error.code),
            xml_escape(&error.message),
            xml_escape(request_id)
        )
    };
    let mut response = response_builder(status, request_id, &body);
    if let Ok(value) = HeaderValue::from_str(&error.code) {
        response.headers_mut().insert("x-amz-error-code", value);
    }
    response
}

/// Build the common response envelope without adding inferred AWS headers.
fn response_builder(status: StatusCode, request_id: &str, body: &str) -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::new(Bytes::copy_from_slice(body.as_bytes())));
    *response.status_mut() = status;
    response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static(XML_CONTENT_TYPE));
    if let Ok(value) = HeaderValue::from_str(request_id) {
        response.headers_mut().insert("x-amz-request-id", value);
    }
    response
}

/// Escape all five XML special characters in client- or model-supplied text.
fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
