//! Durable non-create operations for the Praxis S3 companion surface.
//!
//! This module keeps configuration and exact empty-bucket cleanup away from the
//! post-create fault gate. Every read uses fresh provider inspection; every
//! mutation delegates to an atomic emulator journal before producing a response.

use crate::{
    AwsRequestContext, BucketConfigurationInput, BucketConfigurationMutation, BucketObservation,
    BucketSnapshot, DeleteBucketInput, DeleteBucketResult, DurableS3Backend, EmulatorError,
    S3Emulator, S3Error, S3Request, S3Response, durable_backend::DurableBackendOutcome,
};

pub fn execute(
    backend: &DurableS3Backend,
    context: &AwsRequestContext,
    request: S3Request,
) -> Result<DurableBackendOutcome, EmulatorError> {
    match request {
        S3Request::HeadBucket { bucket } => read_bucket(backend.emulator(), &bucket, |snapshot| {
            S3Response::HeadBucket { region: snapshot.region }
        }),
        S3Request::ListObjectVersions { bucket } => {
            let response_bucket = bucket.clone();
            read_bucket(backend.emulator(), &bucket, |_| S3Response::EmptyObjectVersions {
                bucket: response_bucket,
            })
        }
        S3Request::ListObjectsV2 { bucket } => {
            let response_bucket = bucket.clone();
            read_bucket(backend.emulator(), &bucket, |_| S3Response::EmptyObjectsV2 {
                bucket: response_bucket,
            })
        }
        S3Request::GetBucketLocation { bucket } => {
            read_bucket(backend.emulator(), &bucket, |snapshot| S3Response::BucketLocation {
                region: snapshot.region,
            })
        }
        S3Request::GetBucketVersioning { bucket } => {
            read_bucket(backend.emulator(), &bucket, |snapshot| S3Response::BucketVersioning {
                status: snapshot.versioning,
            })
        }
        S3Request::GetBucketTagging { bucket } => {
            let Some(snapshot) = bucket_snapshot(backend.emulator(), &bucket)? else {
                return Ok(no_such_bucket(&bucket));
            };
            if snapshot.tags.is_empty() {
                Ok(DurableBackendOutcome::ServiceError(S3Error::no_such_tag_set(&bucket)))
            } else {
                Ok(success(S3Response::BucketTagging { tags: snapshot.tags }, false))
            }
        }
        S3Request::GetBucketEncryption { bucket } => {
            let Some(snapshot) = bucket_snapshot(backend.emulator(), &bucket)? else {
                return Ok(no_such_bucket(&bucket));
            };
            snapshot.encryption.map_or_else(
                || {
                    Ok(DurableBackendOutcome::ServiceError(S3Error::no_encryption_configuration(
                        &bucket,
                    )))
                },
                |algorithm| Ok(success(S3Response::BucketEncryption { algorithm }, false)),
            )
        }
        S3Request::PutBucketVersioning { bucket, status } => configure(
            backend.emulator(),
            context,
            &bucket,
            BucketConfigurationMutation::PutVersioning { status },
            S3Response::Empty,
        ),
        S3Request::PutBucketTagging { bucket, tags } => configure(
            backend.emulator(),
            context,
            &bucket,
            BucketConfigurationMutation::PutTagging { tags },
            S3Response::Empty,
        ),
        S3Request::DeleteBucketTagging { bucket } => configure(
            backend.emulator(),
            context,
            &bucket,
            BucketConfigurationMutation::DeleteTagging,
            S3Response::NoContent,
        ),
        S3Request::PutBucketEncryption { bucket, algorithm } => configure(
            backend.emulator(),
            context,
            &bucket,
            BucketConfigurationMutation::PutEncryption { algorithm },
            S3Response::Empty,
        ),
        S3Request::DeleteBucket { bucket } => delete(backend.emulator(), context, &bucket),
        S3Request::ListBuckets => Ok(not_implemented()),
        S3Request::CreateBucket { .. } => Err(EmulatorError::InvalidState(
            "CreateBucket reached the non-create companion backend",
        )),
    }
}

fn read_bucket(
    emulator: &S3Emulator,
    bucket: &str,
    response: impl FnOnce(BucketSnapshot) -> S3Response,
) -> Result<DurableBackendOutcome, EmulatorError> {
    Ok(bucket_snapshot(emulator, bucket)?
        .map_or_else(|| no_such_bucket(bucket), |snapshot| success(response(snapshot), false)))
}

fn bucket_snapshot(
    emulator: &S3Emulator,
    bucket: &str,
) -> Result<Option<BucketSnapshot>, EmulatorError> {
    Ok(match emulator.inspect_bucket(bucket)? {
        BucketObservation::Absent => None,
        BucketObservation::Present(snapshot) => Some(snapshot),
    })
}

fn configure(
    emulator: &S3Emulator,
    context: &AwsRequestContext,
    bucket: &str,
    mutation: BucketConfigurationMutation,
    response: S3Response,
) -> Result<DurableBackendOutcome, EmulatorError> {
    let input = BucketConfigurationInput {
        request_id: context.request_id.clone(),
        bucket: bucket.to_owned(),
        mutation,
    };
    match emulator.configure_bucket(&input) {
        Ok(result) => Ok(success(response, result.changed)),
        Err(EmulatorError::BucketNotFound(_)) => Ok(no_such_bucket(bucket)),
        Err(EmulatorError::InvalidInput(message)) => {
            Ok(DurableBackendOutcome::ServiceError(S3Error::invalid_argument(message)))
        }
        Err(error) => match emulator.inspect_recorded_configuration(&input) {
            Ok(Some(result)) => Ok(success(response, result.changed)),
            Ok(None) | Err(_) => Err(error),
        },
    }
}

fn delete(
    emulator: &S3Emulator,
    context: &AwsRequestContext,
    bucket: &str,
) -> Result<DurableBackendOutcome, EmulatorError> {
    let input =
        DeleteBucketInput { request_id: context.request_id.clone(), bucket: bucket.to_owned() };
    let result = match emulator.delete_bucket(&input) {
        Ok(result) => result,
        Err(error) => match emulator.inspect_recorded_delete(&input) {
            Ok(Some(result)) => result,
            Ok(None) | Err(_) => return Err(error),
        },
    };
    Ok(match result {
        DeleteBucketResult::Deleted { .. } => success(S3Response::NoContent, true),
        DeleteBucketResult::NotFound { .. } => no_such_bucket(bucket),
    })
}

const fn success(response: S3Response, committed: bool) -> DurableBackendOutcome {
    DurableBackendOutcome::SuccessResponse { response, committed }
}

fn no_such_bucket(bucket: &str) -> DurableBackendOutcome {
    DurableBackendOutcome::ServiceError(S3Error::no_such_bucket(bucket))
}

fn not_implemented() -> DurableBackendOutcome {
    DurableBackendOutcome::ServiceError(S3Error {
        status: 501,
        code: "NotImplemented".to_owned(),
        message: "Operation is outside Judy's durable S3 companion envelope".to_owned(),
        resource: None,
    })
}
