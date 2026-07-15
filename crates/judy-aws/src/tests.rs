//! Loopback characterization tests for the declared S3 wire envelope.

use std::{
    collections::BTreeMap,
    net::{IpAddr, Ipv4Addr},
    sync::{Arc, Mutex},
};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

use super::{
    AwsRequestContext, BackendFuture, BucketSummary, EncryptionAlgorithm, LedgerOutcome, S3Backend,
    S3Error, S3Outcome, S3Request, S3Response, S3Server, VersioningStatus,
};

#[derive(Debug, Default)]
struct ProtocolBackend {
    requests: Mutex<Vec<S3Request>>,
}

impl S3Backend for ProtocolBackend {
    fn execute(&self, _context: AwsRequestContext, request: S3Request) -> BackendFuture<'_> {
        let response = match &request {
            S3Request::ListBuckets => S3Response::ListBuckets {
                buckets: vec![BucketSummary {
                    name: "judy-bucket".to_owned(),
                    creation_date: "2026-01-02T03:04:05.000Z".to_owned(),
                }],
            },
            S3Request::HeadBucket { .. } => {
                S3Response::HeadBucket { region: "us-west-2".to_owned() }
            }
            S3Request::GetBucketLocation { .. } => {
                S3Response::BucketLocation { region: "us-west-2".to_owned() }
            }
            S3Request::GetBucketVersioning { .. } => {
                S3Response::BucketVersioning { status: Some(VersioningStatus::Enabled) }
            }
            S3Request::GetBucketTagging { .. } => S3Response::BucketTagging {
                tags: BTreeMap::from([("purpose".to_owned(), "verification".to_owned())]),
            },
            S3Request::GetBucketEncryption { .. } => {
                S3Response::BucketEncryption { algorithm: EncryptionAlgorithm::Aes256 }
            }
            S3Request::DeleteBucketTagging { .. } | S3Request::DeleteBucket { .. } => {
                S3Response::NoContent
            }
            _ => S3Response::Empty,
        };
        let committed = matches!(
            request,
            S3Request::CreateBucket { .. }
                | S3Request::PutBucketVersioning { .. }
                | S3Request::PutBucketTagging { .. }
                | S3Request::DeleteBucketTagging { .. }
                | S3Request::PutBucketEncryption { .. }
                | S3Request::DeleteBucket { .. }
        );
        self.requests.lock().expect("request mutex should not be poisoned").push(request);
        Box::pin(async move { S3Outcome::Respond { result: Ok(response), committed } })
    }
}

#[tokio::test]
async fn parses_praxis_bucket_operations_and_encodes_aws_xml() {
    let backend = Arc::new(ProtocolBackend::default());
    let server = S3Server::bind((IpAddr::V4(Ipv4Addr::LOCALHOST), 0).into(), backend.clone())
        .await
        .expect("server should bind");
    let address = server.local_addr();

    let create = request(
        address,
        "PUT /judy-bucket HTTP/1.1\r\nHost: localhost\r\nContent-Length: 153\r\nConnection: close\r\n\r\n<CreateBucketConfiguration xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><LocationConstraint>us-west-2</LocationConstraint></CreateBucketConfiguration>",
    )
    .await;
    assert!(create.starts_with("HTTP/1.1 200"), "{create}");

    let head = request(
        address,
        "HEAD /judy-bucket HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(head.contains("x-amz-bucket-region: us-west-2"), "{head}");

    let tags_body = "<Tagging xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><TagSet><Tag><Key>purpose</Key><Value>verification</Value></Tag></TagSet></Tagging>";
    let put_tags = format!(
        "PUT /judy-bucket?tagging HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{tags_body}",
        tags_body.len()
    );
    assert!(request(address, &put_tags).await.starts_with("HTTP/1.1 200"));

    let get_tags = request(
        address,
        "GET /judy-bucket?tagging HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(get_tags.contains("<Key>purpose</Key><Value>verification</Value>"));

    let version_body = "<VersioningConfiguration xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><Status>Enabled</Status></VersioningConfiguration>";
    let put_version = format!(
        "PUT /judy-bucket?versioning HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{version_body}",
        version_body.len()
    );
    assert!(request(address, &put_version).await.starts_with("HTTP/1.1 200"));
    let get_version = request(
        address,
        "GET /judy-bucket?versioning HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(get_version.contains("<Status>Enabled</Status>"));

    let encryption_body = "<ServerSideEncryptionConfiguration xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><Rule><ApplyServerSideEncryptionByDefault><SSEAlgorithm>AES256</SSEAlgorithm></ApplyServerSideEncryptionByDefault></Rule></ServerSideEncryptionConfiguration>";
    let put_encryption = format!(
        "PUT /judy-bucket?encryption HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{encryption_body}",
        encryption_body.len()
    );
    assert!(request(address, &put_encryption).await.starts_with("HTTP/1.1 200"));
    let get_encryption = request(
        address,
        "GET /judy-bucket?encryption HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(get_encryption.contains("<SSEAlgorithm>AES256</SSEAlgorithm>"));

    let location = request(
        address,
        "GET /judy-bucket?location= HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(location.contains(">us-west-2</LocationConstraint>"));

    let list =
        request(address, "GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").await;
    assert!(list.contains("<Name>judy-bucket</Name>"));

    assert_status(
        address,
        "DELETE /judy-bucket?tagging HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        204,
    )
    .await;
    assert_status(
        address,
        "DELETE /judy-bucket HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        204,
    )
    .await;

    {
        let requests = backend.requests.lock().expect("request mutex should not be poisoned");
        assert_eq!(requests.len(), 12);
        assert_eq!(
            requests[0],
            S3Request::CreateBucket {
                bucket: "judy-bucket".to_owned(),
                region: "us-west-2".to_owned(),
            }
        );
        assert!(matches!(requests[2], S3Request::PutBucketTagging { .. }));
        assert!(matches!(requests[4], S3Request::PutBucketVersioning { .. }));
        assert!(matches!(requests[6], S3Request::PutBucketEncryption { .. }));
        assert!(matches!(requests[7], S3Request::GetBucketEncryption { .. }));
        assert!(matches!(requests[10], S3Request::DeleteBucketTagging { .. }));
        assert!(matches!(requests[11], S3Request::DeleteBucket { .. }));
        drop(requests);
    }

    let ledger = server.ledger().snapshot();
    assert_eq!(ledger.len(), 12);
    assert_eq!(ledger[0].operation, "CreateBucket");
    assert!(ledger[0].committed);
    server.shutdown().await.expect("server should stop");
}

#[derive(Debug)]
struct DropAfterCreate;

impl S3Backend for DropAfterCreate {
    fn execute(&self, _context: AwsRequestContext, request: S3Request) -> BackendFuture<'_> {
        Box::pin(async move {
            if matches!(request, S3Request::CreateBucket { .. }) {
                S3Outcome::DropConnection {
                    reason: "after_create_commit".to_owned(),
                    committed: true,
                }
            } else {
                S3Outcome::Respond { result: Ok(S3Response::Empty), committed: false }
            }
        })
    }
}

#[tokio::test]
async fn drops_connection_after_committed_create_and_records_evidence() {
    let server =
        S3Server::bind((IpAddr::V4(Ipv4Addr::LOCALHOST), 0).into(), Arc::new(DropAfterCreate))
            .await
            .expect("server should bind");
    let response = request(
        server.local_addr(),
        "PUT /ambiguous HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(response.is_empty(), "connection must close before any response: {response}");

    let ledger = server.ledger().snapshot();
    assert_eq!(ledger.len(), 1);
    assert_eq!(ledger[0].operation, "CreateBucket");
    assert!(ledger[0].committed);
    assert_eq!(
        ledger[0].outcome,
        LedgerOutcome::ConnectionDropped { reason: "after_create_commit".to_owned() }
    );
    server.shutdown().await.expect("server should stop");
}

#[derive(Debug)]
struct MissingConfiguration;

impl S3Backend for MissingConfiguration {
    fn execute(&self, _context: AwsRequestContext, request: S3Request) -> BackendFuture<'_> {
        Box::pin(async move {
            let error = match request {
                S3Request::GetBucketTagging { bucket } => S3Error::no_such_tag_set(&bucket),
                S3Request::GetBucketEncryption { bucket } => {
                    S3Error::no_encryption_configuration(&bucket)
                }
                S3Request::HeadBucket { bucket } => S3Error::no_such_bucket(&bucket),
                _ => S3Error::no_such_bucket("missing"),
            };
            S3Outcome::Respond { result: Err(error), committed: false }
        })
    }
}

#[tokio::test]
async fn encodes_sdk_classifiable_missing_configuration_errors() {
    let server =
        S3Server::bind((IpAddr::V4(Ipv4Addr::LOCALHOST), 0).into(), Arc::new(MissingConfiguration))
            .await
            .expect("server should bind");
    let address = server.local_addr();

    let tags = request(
        address,
        "GET /missing?tagging HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(tags.starts_with("HTTP/1.1 404"));
    assert!(tags.contains("<Code>NoSuchTagSet</Code>"));

    let encryption = request(
        address,
        "GET /missing?encryption HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(encryption.contains("<Code>ServerSideEncryptionConfigurationNotFoundError</Code>"));

    let head =
        request(address, "HEAD /missing HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await;
    assert!(head.starts_with("HTTP/1.1 404"));
    assert!(head.contains("x-amz-error-code: NoSuchBucket"));
    assert!(!head.contains("<Error>"), "HEAD responses must not contain XML bodies");

    let ledger = server.ledger().snapshot();
    assert_eq!(ledger.len(), 3);
    assert!(ledger.iter().all(|record| !record.committed));
    server.shutdown().await.expect("server should stop");
}

/// Send one raw HTTP/1.1 request and collect the complete response or EOF.
async fn request(address: std::net::SocketAddr, source: &str) -> String {
    let mut stream = TcpStream::connect(address).await.expect("client should connect");
    stream.write_all(source.as_bytes()).await.expect("request should write");
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.expect("response should read");
    String::from_utf8(response).expect("HTTP response should be UTF-8")
}

/// Require one exact raw HTTP success status.
async fn assert_status(address: std::net::SocketAddr, source: &str, status: u16) {
    let response = request(address, source).await;
    assert!(response.starts_with(&format!("HTTP/1.1 {status}")), "{response}");
}
