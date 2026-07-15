//! Soundness tests for Praxis's exact empty-bucket cleanup companion.

use std::{
    path::PathBuf,
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

use crate::{
    AwsRunManifest, BucketObservation, CreateBucketInput, DeleteBucketInput, DeleteBucketResult,
    DeliverCommittedResponses, DurableS3Backend, EmulatorError, ResponseLossPolicy, S3Emulator,
    S3Server, emulator_store::open,
};

static NEXT_DATABASE: AtomicU64 = AtomicU64::new(1);

#[derive(Debug)]
struct Database(PathBuf);

impl Database {
    fn new(label: &str) -> Self {
        let id = NEXT_DATABASE.fetch_add(1, Ordering::Relaxed);
        Self(
            std::env::temp_dir()
                .join(format!("judy-aws-cleanup-{label}-{}-{id}.sqlite", std::process::id())),
        )
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let path = PathBuf::from(format!("{}{suffix}", self.0.display()));
            if path.exists() {
                std::fs::remove_file(path).expect("temporary AWS ledger should be removable");
            }
        }
    }
}

fn manifest() -> AwsRunManifest {
    AwsRunManifest {
        run_id: "7".repeat(64),
        authority_digest: "8".repeat(64),
        account_id: "123456789012".to_owned(),
        default_region: "us-east-1".to_owned(),
        response_loss: Some(ResponseLossPolicy {
            fault_id: "lose-first-create-response".to_owned(),
            occurrence: 1,
        }),
    }
}

fn create(request_id: &str, bucket: &str) -> CreateBucketInput {
    CreateBucketInput {
        request_id: request_id.to_owned(),
        bucket: bucket.to_owned(),
        region: "us-west-2".to_owned(),
    }
}

fn delete(request_id: &str, bucket: &str) -> DeleteBucketInput {
    DeleteBucketInput { request_id: request_id.to_owned(), bucket: bucket.to_owned() }
}

#[test]
fn delete_is_atomic_bound_idempotent_and_durable_across_reopen() {
    let database = Database::new("semantic");
    let emulator = S3Emulator::open(&database.0, manifest()).expect("emulator should open");
    emulator
        .create_bucket(&create("create", "praxis-cleanup-bucket"))
        .expect("fixture bucket should commit");
    let input = delete("delete", "praxis-cleanup-bucket");

    assert!(matches!(
        emulator.delete_bucket_with_probe(&input, || Err(EmulatorError::InjectedFailure)),
        Err(EmulatorError::InjectedFailure)
    ));
    assert!(matches!(
        emulator.inspect_bucket("praxis-cleanup-bucket").expect("rollback should inspect"),
        BucketObservation::Present(_)
    ));

    let first = emulator.delete_bucket(&input).expect("delete should commit");
    assert!(matches!(first, DeleteBucketResult::Deleted { .. }));
    assert_eq!(emulator.delete_bucket(&input).expect("exact replay should use its journal"), first);
    assert!(matches!(
        emulator.delete_bucket(&delete("delete", "substituted-bucket")),
        Err(EmulatorError::InvalidState("recorded delete request binding mismatch"))
    ));
    assert_eq!(
        emulator.inspect_bucket("praxis-cleanup-bucket").expect("post-delete should inspect"),
        BucketObservation::Absent
    );
    drop(emulator);

    let reopened = S3Emulator::open(&database.0, manifest()).expect("emulator should reopen");
    assert_eq!(
        reopened.delete_bucket(&input).expect("historical delete should replay after reopen"),
        first
    );
    assert_eq!(
        reopened.inspect_bucket("praxis-cleanup-bucket").expect("fresh inspection should pass"),
        BucketObservation::Absent
    );
    let missing = delete("delete-missing", "praxis-cleanup-bucket");
    assert!(matches!(
        reopened.delete_bucket(&missing).expect("new missing request should journal"),
        DeleteBucketResult::NotFound { .. }
    ));

    let connection = open(&database.0).expect("raw test connection should open");
    connection
        .execute(
            "UPDATE s3_delete_transitions SET input_digest=?1
             WHERE run_id=?2 AND request_id='delete-missing'",
            ["f".repeat(64), manifest().run_id],
        )
        .expect("transition mutant should write");
    assert!(matches!(
        reopened.delete_bucket(&missing),
        Err(EmulatorError::InvalidState("recorded delete request binding mismatch"))
    ));
}

#[tokio::test]
async fn http_cleanup_exposes_empty_lists_then_deletes_and_classifies_missing() {
    let database = Database::new("http");
    let emulator = S3Emulator::open(&database.0, manifest()).expect("emulator should open");
    let backend =
        Arc::new(DurableS3Backend::new(emulator.clone(), Arc::new(DeliverCommittedResponses)));
    let server =
        S3Server::bind_durable((std::net::Ipv4Addr::LOCALHOST, 0).into(), Arc::clone(&backend))
            .await
            .expect("server should bind");
    let address = server.local_addr();

    assert_status(&send(address, &create_request("praxis-cleanup-bucket")).await, 200);
    let versions = send(address, &get("/praxis-cleanup-bucket?versions")).await;
    assert_status(&versions, 200);
    assert!(versions.contains("<ListVersionsResult xmlns="), "{versions}");
    assert!(versions.contains("<Name>praxis-cleanup-bucket</Name>"), "{versions}");
    assert!(versions.contains("<IsTruncated>false</IsTruncated>"), "{versions}");
    assert!(!versions.contains("<Version>"), "{versions}");
    assert!(!versions.contains("<DeleteMarker>"), "{versions}");

    let objects = send(address, &get("/praxis-cleanup-bucket?list-type=2")).await;
    assert_status(&objects, 200);
    assert!(objects.contains("<ListBucketResult xmlns="), "{objects}");
    assert!(objects.contains("<KeyCount>0</KeyCount>"), "{objects}");
    assert!(objects.contains("<IsTruncated>false</IsTruncated>"), "{objects}");
    assert!(!objects.contains("<Contents>"), "{objects}");

    // Pagination is outside this exact empty-only envelope and must fail closed.
    assert_status(&send(address, &get("/praxis-cleanup-bucket?versions&key-marker=x")).await, 501);
    assert_status(
        &send(address, &get("/praxis-cleanup-bucket?list-type=2&continuation-token=x")).await,
        501,
    );

    assert_status(&send(address, &delete_request("/praxis-cleanup-bucket")).await, 204);
    assert_eq!(
        emulator.inspect_bucket("praxis-cleanup-bucket").expect("fresh state should inspect"),
        BucketObservation::Absent
    );
    assert_status(&send(address, &get("/praxis-cleanup-bucket?versions")).await, 404);
    let missing_delete = send(address, &delete_request("/praxis-cleanup-bucket")).await;
    assert_status(&missing_delete, 404);
    assert!(missing_delete.contains("<Code>NoSuchBucket</Code>"), "{missing_delete}");

    server.shutdown().await.expect("server should stop");
}

#[tokio::test]
async fn cleanup_listings_classify_a_missing_bucket_as_no_such_bucket() {
    let database = Database::new("missing");
    let emulator = S3Emulator::open(&database.0, manifest()).expect("emulator should open");
    let backend = Arc::new(DurableS3Backend::new(emulator, Arc::new(DeliverCommittedResponses)));
    let server =
        S3Server::bind_durable((std::net::Ipv4Addr::LOCALHOST, 0).into(), Arc::clone(&backend))
            .await
            .expect("server should bind");
    assert_status(&send(server.local_addr(), &get("/missing-bucket?list-type=2")).await, 404);
    server.shutdown().await.expect("server should stop");
}

#[tokio::test]
#[ignore = "optional pinned Go SDK oracle; run explicitly after cargo test"]
async fn generated_go_sdk_v1_96_4_accepts_the_cleanup_companion() {
    let database = Database::new("go-sdk-oracle");
    let emulator = S3Emulator::open(&database.0, manifest()).expect("emulator should open");
    emulator
        .create_bucket(&create("create", "praxis-sdk-oracle"))
        .expect("fixture bucket should commit");
    let backend =
        Arc::new(DurableS3Backend::new(emulator.clone(), Arc::new(DeliverCommittedResponses)));
    let server =
        S3Server::bind_durable((std::net::Ipv4Addr::LOCALHOST, 0).into(), Arc::clone(&backend))
            .await
            .expect("server should bind");
    let endpoint = format!("http://{}", server.local_addr());
    let oracle = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("sdk-oracle");
    let result = tokio::task::spawn_blocking(move || {
        Command::new("go")
            .args(["run", ".", &endpoint, "praxis-sdk-oracle"])
            .current_dir(oracle)
            .output()
            .expect("Go SDK oracle should start")
    })
    .await
    .expect("Go SDK oracle task should join");
    assert!(
        result.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        emulator.inspect_bucket("praxis-sdk-oracle").expect("oracle result should inspect"),
        BucketObservation::Absent
    );
    server.shutdown().await.expect("server should stop");
}

fn create_request(bucket: &str) -> String {
    let body = "<CreateBucketConfiguration xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><LocationConstraint>us-west-2</LocationConstraint></CreateBucketConfiguration>";
    format!(
        "PUT /{bucket} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn get(path: &str) -> String {
    format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
}

fn delete_request(path: &str) -> String {
    format!("DELETE {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
}

fn assert_status(response: &str, status: u16) {
    assert!(response.starts_with(&format!("HTTP/1.1 {status}")), "{response}");
}

async fn send(address: std::net::SocketAddr, source: &str) -> String {
    let mut stream = TcpStream::connect(address).await.expect("client should connect");
    stream.write_all(source.as_bytes()).await.expect("request should write");
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.expect("response should read");
    String::from_utf8(response).expect("HTTP response should be UTF-8")
}
