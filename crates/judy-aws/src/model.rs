//! Typed contract between the S3 wire boundary and provider semantics.
//!
//! These values are Judy's current declared capability surface. They are not a
//! substitute for the complete AWS Smithy model: each operation must remain
//! represented in the checked-in conformance manifest, and omitted protocol or
//! semantic behavior remains an explicit assurance limit.

use std::{collections::BTreeMap, fmt, future::Future, pin::Pin};

use serde::{Deserialize, Serialize};

/// AWS operation names in Judy's declared initial S3 capability surface.
///
/// The checked-in conformance manifest is tested against this list. Adding an
/// operation to Judy's local emulator therefore requires an authority-record update.
pub const S3_OPERATION_NAMES: [&str; 14] = [
    "ListBuckets",
    "CreateBucket",
    "HeadBucket",
    "ListObjectVersions",
    "ListObjectsV2",
    "GetBucketLocation",
    "GetBucketVersioning",
    "PutBucketVersioning",
    "GetBucketTagging",
    "PutBucketTagging",
    "DeleteBucketTagging",
    "GetBucketEncryption",
    "PutBucketEncryption",
    "DeleteBucket",
];

/// A boxed, sendable backend operation.
pub type BackendFuture<'a> = Pin<Box<dyn Future<Output = S3Outcome> + Send + 'a>>;

/// Server-assigned request identity passed into every backend path.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AwsRequestContext {
    /// Stable request identifier generated before parsing or state mutation.
    pub request_id: String,
    /// Monotonic receive sequence within this server process.
    pub receive_sequence: u64,
}

/// Semantic S3 operations understood by Judy's first local emulator slice.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub enum S3Request {
    /// Enumerate all buckets visible to the modeled account.
    ListBuckets,
    /// Create a bucket in a region.
    CreateBucket {
        /// Path-style bucket name after percent decoding.
        bucket: String,
        /// Region from `LocationConstraint`, or `us-east-1` for an empty body.
        region: String,
    },
    /// Check whether a bucket exists and is accessible.
    HeadBucket {
        /// Target bucket name.
        bucket: String,
    },
    /// Return the only supported object-version view: an empty bucket.
    ListObjectVersions {
        /// Target bucket name.
        bucket: String,
    },
    /// Return the only supported current-object view: an empty bucket.
    ListObjectsV2 {
        /// Target bucket name.
        bucket: String,
    },
    /// Read the bucket region.
    GetBucketLocation {
        /// Target bucket name.
        bucket: String,
    },
    /// Read the versioning state.
    GetBucketVersioning {
        /// Target bucket name.
        bucket: String,
    },
    /// Replace the versioning state.
    PutBucketVersioning {
        /// Target bucket name.
        bucket: String,
        /// Requested versioning state.
        status: VersioningStatus,
    },
    /// Read all bucket tags.
    GetBucketTagging {
        /// Target bucket name.
        bucket: String,
    },
    /// Replace all bucket tags.
    PutBucketTagging {
        /// Target bucket name.
        bucket: String,
        /// Complete replacement tag set in deterministic key order.
        tags: BTreeMap<String, String>,
    },
    /// Remove all bucket tags.
    DeleteBucketTagging {
        /// Target bucket name.
        bucket: String,
    },
    /// Read server-side encryption configuration.
    GetBucketEncryption {
        /// Target bucket name.
        bucket: String,
    },
    /// Replace server-side encryption configuration.
    PutBucketEncryption {
        /// Target bucket name.
        bucket: String,
        /// Requested default encryption algorithm.
        algorithm: EncryptionAlgorithm,
    },
    /// Delete an empty bucket.
    DeleteBucket {
        /// Target bucket name.
        bucket: String,
    },
}

impl S3Request {
    /// Return the AWS operation name used in evidence and fault matchers.
    #[must_use]
    pub const fn operation_name(&self) -> &'static str {
        match self {
            Self::ListBuckets => S3_OPERATION_NAMES[0],
            Self::CreateBucket { .. } => S3_OPERATION_NAMES[1],
            Self::HeadBucket { .. } => S3_OPERATION_NAMES[2],
            Self::ListObjectVersions { .. } => S3_OPERATION_NAMES[3],
            Self::ListObjectsV2 { .. } => S3_OPERATION_NAMES[4],
            Self::GetBucketLocation { .. } => S3_OPERATION_NAMES[5],
            Self::GetBucketVersioning { .. } => S3_OPERATION_NAMES[6],
            Self::PutBucketVersioning { .. } => S3_OPERATION_NAMES[7],
            Self::GetBucketTagging { .. } => S3_OPERATION_NAMES[8],
            Self::PutBucketTagging { .. } => S3_OPERATION_NAMES[9],
            Self::DeleteBucketTagging { .. } => S3_OPERATION_NAMES[10],
            Self::GetBucketEncryption { .. } => S3_OPERATION_NAMES[11],
            Self::PutBucketEncryption { .. } => S3_OPERATION_NAMES[12],
            Self::DeleteBucket { .. } => S3_OPERATION_NAMES[13],
        }
    }

    /// Return the bucket targeted by this operation, if any.
    #[must_use]
    pub fn bucket(&self) -> Option<&str> {
        match self {
            Self::ListBuckets => None,
            Self::CreateBucket { bucket, .. }
            | Self::HeadBucket { bucket }
            | Self::ListObjectVersions { bucket }
            | Self::ListObjectsV2 { bucket }
            | Self::GetBucketLocation { bucket }
            | Self::GetBucketVersioning { bucket }
            | Self::PutBucketVersioning { bucket, .. }
            | Self::GetBucketTagging { bucket }
            | Self::PutBucketTagging { bucket, .. }
            | Self::DeleteBucketTagging { bucket }
            | Self::GetBucketEncryption { bucket }
            | Self::PutBucketEncryption { bucket, .. }
            | Self::DeleteBucket { bucket } => Some(bucket),
        }
    }
}

/// S3 bucket-versioning states exposed by the initial S3 surface.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum VersioningStatus {
    /// Object versioning is enabled.
    Enabled,
    /// Object versioning is suspended.
    Suspended,
}

/// Supported S3 server-side encryption algorithms.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum EncryptionAlgorithm {
    /// S3-managed AES-256 keys.
    #[serde(rename = "AES256")]
    Aes256,
    /// AWS KMS-managed keys.
    #[serde(rename = "aws:kms")]
    AwsKms,
}

impl EncryptionAlgorithm {
    /// Exact AWS REST-XML text used inside `SSEAlgorithm`.
    pub(crate) const fn as_aws_str(self) -> &'static str {
        match self {
            Self::Aes256 => "AES256",
            Self::AwsKms => "aws:kms",
        }
    }
}

/// A bucket returned from `ListBuckets`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct BucketSummary {
    /// Bucket name.
    pub name: String,
    /// Stable ISO-8601 creation timestamp supplied by the semantic model.
    pub creation_date: String,
}

/// Successful semantic responses encoded by the wire boundary.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "response", rename_all = "snake_case")]
pub enum S3Response {
    /// An operation with an empty success body.
    Empty,
    /// An operation with no body and an exact HTTP 204 success status.
    NoContent,
    /// Successful bucket creation with its modeled location header.
    CreateBucket {
        /// Path-style resource location, such as `/example`.
        location: String,
    },
    /// A bucket existence response. Region is included in response headers.
    HeadBucket {
        /// Region rendered as `x-amz-bucket-region`.
        region: String,
    },
    /// Empty version listing for an existing modeled bucket.
    EmptyObjectVersions {
        /// Bucket name echoed by S3 REST-XML.
        bucket: String,
    },
    /// Empty V2 object listing for an existing modeled bucket.
    EmptyObjectsV2 {
        /// Bucket name echoed by S3 REST-XML.
        bucket: String,
    },
    /// All visible buckets.
    ListBuckets {
        /// Buckets to render in supplied order.
        buckets: Vec<BucketSummary>,
    },
    /// Bucket location.
    BucketLocation {
        /// AWS region; `us-east-1` renders as an empty location value.
        region: String,
    },
    /// Bucket versioning. `None` represents never-enabled versioning.
    BucketVersioning {
        /// Current versioning status, when one has been configured.
        status: Option<VersioningStatus>,
    },
    /// Complete bucket tag set.
    BucketTagging {
        /// Tags rendered in deterministic key order.
        tags: BTreeMap<String, String>,
    },
    /// Server-side encryption configuration.
    BucketEncryption {
        /// Configured default encryption algorithm.
        algorithm: EncryptionAlgorithm,
    },
}

/// An AWS-compatible modeled service error.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct S3Error {
    /// HTTP status code.
    pub status: u16,
    /// Smithy/AWS error code.
    pub code: String,
    /// Human-readable diagnostic.
    pub message: String,
    /// Optional resource name.
    pub resource: Option<String>,
}

impl S3Error {
    /// Construct a standard missing-bucket response.
    #[must_use]
    pub fn no_such_bucket(bucket: &str) -> Self {
        Self {
            status: 404,
            code: "NoSuchBucket".to_owned(),
            message: "The specified bucket does not exist".to_owned(),
            resource: Some(bucket.to_owned()),
        }
    }

    /// Construct the retry result for a bucket already owned by this account.
    #[must_use]
    pub fn bucket_already_owned_by_you(bucket: &str) -> Self {
        Self {
            status: 409,
            code: "BucketAlreadyOwnedByYou".to_owned(),
            message: "Your previous request to create the named bucket succeeded".to_owned(),
            resource: Some(bucket.to_owned()),
        }
    }

    /// Construct the stable wire error for a local emulator execution failure.
    #[must_use]
    pub fn internal_error() -> Self {
        Self {
            status: 500,
            code: "InternalError".to_owned(),
            message: "Judy could not complete the local S3 operation".to_owned(),
            resource: None,
        }
    }

    /// Construct a stable invalid configuration response.
    #[must_use]
    pub fn invalid_argument(message: &str) -> Self {
        Self {
            status: 400,
            code: "InvalidArgument".to_owned(),
            message: message.to_owned(),
            resource: None,
        }
    }

    /// Construct the error returned when a bucket has no tags.
    #[must_use]
    pub fn no_such_tag_set(bucket: &str) -> Self {
        Self {
            status: 404,
            code: "NoSuchTagSet".to_owned(),
            message: "The TagSet does not exist".to_owned(),
            resource: Some(bucket.to_owned()),
        }
    }

    /// Construct the error returned when no explicit encryption exists.
    #[must_use]
    pub fn no_encryption_configuration(bucket: &str) -> Self {
        Self {
            status: 404,
            code: "ServerSideEncryptionConfigurationNotFoundError".to_owned(),
            message: "The server side encryption configuration was not found".to_owned(),
            resource: Some(bucket.to_owned()),
        }
    }
}

/// A protocol-test backend decision, including a synthetic connection loss.
///
/// This caller-constructible value is never used by [`crate::DurableS3Backend`]
/// and is not authoritative provider evidence.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum S3Outcome {
    /// Send a normal success or AWS service error.
    Respond {
        /// Semantic result to encode on the wire.
        result: Result<S3Response, S3Error>,
        /// Whether this request changed provider state.
        committed: bool,
    },
    /// Close the TCP connection without sending a response.
    DropConnection {
        /// Evidence-friendly reason for the injected transport failure.
        reason: String,
        /// Whether the provider transition committed before the response loss.
        committed: bool,
    },
}

/// Injected protocol-test behavior consumed by the S3 wire boundary.
///
/// Implementations may construct `committed` and dropped outcomes, so this trait
/// exists only for bounded parser/renderer characterization. Production local
/// state and fault authority use [`crate::DurableS3Backend`].
pub trait S3Backend: Send + Sync + 'static {
    /// Evaluate one normalized operation.
    fn execute(&self, context: AwsRequestContext, request: S3Request) -> BackendFuture<'_>;
}

impl fmt::Debug for dyn S3Backend {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("S3Backend")
    }
}
