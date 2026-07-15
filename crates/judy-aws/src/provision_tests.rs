//! Soundness tests for the durable S3 Provision companion surface.

use std::{
    collections::BTreeMap,
    path::PathBuf,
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
    AwsRunManifest, BucketConfigurationInput, BucketConfigurationMutation,
    DeliverCommittedResponses, DurableS3Backend, EmulatorError, EncryptionAlgorithm,
    ResponseLossPolicy, S3Emulator, S3Server, VersioningStatus, emulator_store::open,
};

static NEXT_DATABASE: AtomicU64 = AtomicU64::new(1);

#[derive(Debug)]
struct Database(PathBuf);

impl Database {
    fn new(label: &str) -> Self {
        let id = NEXT_DATABASE.fetch_add(1, Ordering::Relaxed);
        Self(
            std::env::temp_dir()
                .join(format!("judy-aws-provision-{label}-{}-{id}.sqlite", std::process::id())),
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
        run_id: "3".repeat(64),
        authority_digest: "4".repeat(64),
        account_id: "123456789012".to_owned(),
        default_region: "us-east-1".to_owned(),
        response_loss: Some(ResponseLossPolicy {
            fault_id: "lose-first-create-response".to_owned(),
            occurrence: 1,
        }),
    }
}

fn create_input(request_id: &str) -> crate::CreateBucketInput {
    crate::CreateBucketInput {
        request_id: request_id.to_owned(),
        bucket: "praxis-provision-bucket".to_owned(),
        region: "us-west-2".to_owned(),
    }
}

fn configuration(
    request_id: &str,
    mutation: BucketConfigurationMutation,
) -> BucketConfigurationInput {
    BucketConfigurationInput {
        request_id: request_id.to_owned(),
        bucket: "praxis-provision-bucket".to_owned(),
        mutation,
    }
}

#[test]
fn configuration_is_atomic_idempotent_and_independently_reopens() {
    let database = Database::new("semantic-reopen");
    let emulator = S3Emulator::open(&database.0, manifest()).expect("emulator should open");
    emulator.create_bucket(&create_input("create")).expect("bucket should commit");

    let versioning = configuration(
        "versioning-1",
        BucketConfigurationMutation::PutVersioning { status: VersioningStatus::Enabled },
    );
    let first = emulator.configure_bucket(&versioning).expect("versioning should commit");
    assert!(first.changed);
    assert_eq!(
        emulator.configure_bucket(&versioning).expect("exact replay should not execute"),
        first
    );
    let substituted = configuration(
        "versioning-1",
        BucketConfigurationMutation::PutVersioning { status: VersioningStatus::Suspended },
    );
    assert!(matches!(
        emulator.configure_bucket(&substituted),
        Err(EmulatorError::InvalidState("recorded configuration request binding mismatch"))
    ));
    let converged = emulator
        .configure_bucket(&configuration(
            "versioning-2",
            BucketConfigurationMutation::PutVersioning { status: VersioningStatus::Enabled },
        ))
        .expect("a new convergent request should record");
    assert!(!converged.changed);

    let tags = BTreeMap::from([
        ("environment".to_owned(), "test".to_owned()),
        ("praxis:managed".to_owned(), "true".to_owned()),
    ]);
    let tagging =
        configuration("tagging", BucketConfigurationMutation::PutTagging { tags: tags.clone() });
    assert!(matches!(
        emulator.configure_bucket_with_probe(&tagging, || Err(EmulatorError::InjectedFailure)),
        Err(EmulatorError::InjectedFailure)
    ));
    assert!(
        emulator
            .inspect_bucket("praxis-provision-bucket")
            .expect("rollback should inspect")
            .present()
            .expect("bucket should exist")
            .tags
            .is_empty()
    );
    emulator.configure_bucket(&tagging).expect("tags should commit");
    emulator
        .configure_bucket(&configuration(
            "encryption",
            BucketConfigurationMutation::PutEncryption { algorithm: EncryptionAlgorithm::AwsKms },
        ))
        .expect("encryption should commit");
    let replayed_create = emulator
        .create_bucket(&create_input("create"))
        .expect("historical create should replay without mutation");
    let crate::CreateBucketResult::Created(replayed_create) = replayed_create else {
        panic!("the original create request must retain its created classification");
    };
    assert_eq!(replayed_create.bucket().versioning, None);
    assert!(replayed_create.bucket().tags.is_empty());
    assert_eq!(replayed_create.bucket().encryption, None);
    drop(emulator);
    let reopened = S3Emulator::open(&database.0, manifest()).expect("emulator should reopen");
    let snapshot = reopened
        .inspect_bucket("praxis-provision-bucket")
        .expect("fresh state should inspect")
        .present()
        .expect("bucket should exist");
    assert_eq!(snapshot.versioning, Some(VersioningStatus::Enabled));
    assert_eq!(snapshot.tags, tags);
    assert_eq!(snapshot.encryption, Some(EncryptionAlgorithm::AwsKms));
    reopened
        .configure_bucket(&configuration("delete-tags", BucketConfigurationMutation::DeleteTagging))
        .expect("tag deletion should commit");
    assert!(
        reopened
            .inspect_bucket("praxis-provision-bucket")
            .expect("deleted tags should inspect")
            .present()
            .expect("bucket should remain")
            .tags
            .is_empty()
    );
}

#[test]
fn already_owned_replay_retains_its_exact_historical_configured_snapshot() {
    let database = Database::new("already-owned-history");
    let emulator = S3Emulator::open(&database.0, manifest()).expect("emulator should open");
    emulator.create_bucket(&create_input("create")).expect("bucket should commit");
    emulator
        .configure_bucket(&configuration(
            "versioning",
            BucketConfigurationMutation::PutVersioning { status: VersioningStatus::Enabled },
        ))
        .expect("preexisting configuration should commit");
    let already_owned_input = create_input("already-owned-after-configuration");
    let crate::CreateBucketResult::AlreadyOwned {
        bucket: historical,
        state_digest: historical_digest,
        ..
    } = emulator.create_bucket(&already_owned_input).expect("attempt should record")
    else {
        panic!("new request for an existing bucket must be already-owned");
    };
    assert_eq!(historical.versioning, Some(VersioningStatus::Enabled));
    assert!(historical.tags.is_empty());
    emulator
        .configure_bucket(&configuration(
            "later-tags",
            BucketConfigurationMutation::PutTagging {
                tags: BTreeMap::from([("later".to_owned(), "change".to_owned())]),
            },
        ))
        .expect("later configuration should commit");
    drop(emulator);

    let reopened = S3Emulator::open(&database.0, manifest()).expect("emulator should reopen");
    let crate::CreateBucketResult::AlreadyOwned {
        bucket: replayed,
        state_digest: replayed_digest,
        ..
    } = reopened
        .create_bucket(&already_owned_input)
        .expect("historical attempt should replay without reading current configuration")
    else {
        panic!("historical already-owned classification must remain stable");
    };
    assert_eq!(replayed, historical);
    assert_eq!(replayed_digest, historical_digest);
}

#[test]
fn corrupted_configuration_state_and_request_binding_fail_closed() {
    let database = Database::new("configuration-corruption");
    let emulator = S3Emulator::open(&database.0, manifest()).expect("emulator should open");
    emulator.create_bucket(&create_input("create")).expect("bucket should commit");
    let tagging = configuration(
        "tagging",
        BucketConfigurationMutation::PutTagging {
            tags: BTreeMap::from([("purpose".to_owned(), "verification".to_owned())]),
        },
    );
    emulator.configure_bucket(&tagging).expect("tagging should commit");
    let connection = open(&database.0).expect("raw test connection should open");
    connection
        .execute(
            "UPDATE s3_configuration_transitions SET input_digest=?1
             WHERE run_id=?2 AND request_id='tagging'",
            ["f".repeat(64), manifest().run_id],
        )
        .expect("transition mutant should write");
    assert!(matches!(
        emulator.configure_bucket(&tagging),
        Err(EmulatorError::InvalidState("recorded configuration request binding mismatch"))
    ));
    connection
        .execute("UPDATE s3_buckets SET tags_json='[]' WHERE run_id=?1", [manifest().run_id])
        .expect("state mutant should write");
    assert!(emulator.inspect_run().is_err(), "non-map tag state must never inspect as green");
}

#[tokio::test]
async fn http_sequence_matches_praxis_configure_and_describe() {
    let database = Database::new("http-provision");
    let emulator = S3Emulator::open(&database.0, manifest()).expect("emulator should open");
    let backend =
        Arc::new(DurableS3Backend::new(emulator.clone(), Arc::new(DeliverCommittedResponses)));
    let server =
        S3Server::bind_durable((std::net::Ipv4Addr::LOCALHOST, 0).into(), Arc::clone(&backend))
            .await
            .expect("server should bind");
    let address = server.local_addr();

    let create = create_request("praxis-provision-bucket", "us-west-2");
    assert_status(&send(address, &create).await, 200);
    assert_status(
        &send(
            address,
            "HEAD /praxis-provision-bucket HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await,
        200,
    );

    let versioning = "<VersioningConfiguration xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><Status>Enabled</Status></VersioningConfiguration>";
    assert_status(
        &send(address, &put("/praxis-provision-bucket?versioning", versioning)).await,
        200,
    );
    let encryption = "<ServerSideEncryptionConfiguration xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><Rule><ApplyServerSideEncryptionByDefault><SSEAlgorithm>AES256</SSEAlgorithm></ApplyServerSideEncryptionByDefault></Rule></ServerSideEncryptionConfiguration>";
    assert_status(
        &send(address, &put("/praxis-provision-bucket?encryption", encryption)).await,
        200,
    );
    let absent_tags = send(address, &get("/praxis-provision-bucket?tagging")).await;
    assert_status(&absent_tags, 404);
    assert!(absent_tags.contains("<Code>NoSuchTagSet</Code>"));
    let tags = "<Tagging xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><TagSet><Tag><Key>environment</Key><Value>test</Value></Tag><Tag><Key>praxis:managed</Key><Value>true</Value></Tag></TagSet></Tagging>";
    assert_status(&send(address, &put("/praxis-provision-bucket?tagging", tags)).await, 200);

    let location = send(address, &get("/praxis-provision-bucket?location")).await;
    assert_status(&location, 200);
    assert!(location.contains(">us-west-2</LocationConstraint>"));
    let observed_versioning = send(address, &get("/praxis-provision-bucket?versioning")).await;
    assert!(observed_versioning.contains("<Status>Enabled</Status>"));
    let observed_encryption = send(address, &get("/praxis-provision-bucket?encryption")).await;
    assert!(observed_encryption.contains("<SSEAlgorithm>AES256</SSEAlgorithm>"));
    let observed_tags = send(address, &get("/praxis-provision-bucket?tagging")).await;
    assert!(observed_tags.contains("<Key>environment</Key><Value>test</Value>"));
    assert!(observed_tags.contains("<Key>praxis:managed</Key><Value>true</Value>"));

    let delete_tags = send(
        address,
        "DELETE /praxis-provision-bucket?tagging HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert_status(&delete_tags, 204);
    assert_status(&send(address, &get("/praxis-provision-bucket?tagging")).await, 404);

    // Unsupported members must not be accepted as if they were verified.
    let unsupported_versioning = "<VersioningConfiguration><Status>Enabled</Status><MfaDelete>Enabled</MfaDelete></VersioningConfiguration>";
    assert_status(
        &send(address, &put("/praxis-provision-bucket?versioning", unsupported_versioning)).await,
        400,
    );
    let unsupported_header = "HEAD /praxis-provision-bucket HTTP/1.1\r\nHost: localhost\r\nx-amz-expected-bucket-owner: 123456789012\r\nConnection: close\r\n\r\n";
    assert_status(&send(address, unsupported_header).await, 501);
    let unsupported_query = get("/praxis-provision-bucket?versioning&unknown=true");
    assert_status(&send(address, &unsupported_query).await, 501);

    let snapshot = emulator
        .inspect_bucket("praxis-provision-bucket")
        .expect("configured state should inspect")
        .present()
        .expect("bucket should exist");
    assert_eq!(snapshot.versioning, Some(VersioningStatus::Enabled));
    assert_eq!(snapshot.encryption, Some(EncryptionAlgorithm::Aes256));
    assert!(snapshot.tags.is_empty());
    backend.emulator().cleanup_run().expect("cleanup should pass");
    server.shutdown().await.expect("server should stop");
    drop(database);
}

#[tokio::test]
async fn durable_request_ids_advance_across_server_reopen() {
    let database = Database::new("request-id-reopen");
    let emulator = S3Emulator::open(&database.0, manifest()).expect("emulator should open");
    let backend =
        Arc::new(DurableS3Backend::new(emulator.clone(), Arc::new(DeliverCommittedResponses)));
    let first_server =
        S3Server::bind_durable((std::net::Ipv4Addr::LOCALHOST, 0).into(), Arc::clone(&backend))
            .await
            .expect("first server should bind");
    let first =
        send(first_server.local_addr(), &create_request("praxis-provision-bucket", "us-west-2"))
            .await;
    assert!(first.contains("x-amz-request-id: judy-0000000000000001"), "{first}");
    first_server.shutdown().await.expect("first server should stop");
    drop(backend);
    drop(emulator);

    let reopened = S3Emulator::open(&database.0, manifest()).expect("emulator should reopen");
    let second_backend =
        Arc::new(DurableS3Backend::new(reopened.clone(), Arc::new(DeliverCommittedResponses)));
    let second_server = S3Server::bind_durable(
        (std::net::Ipv4Addr::LOCALHOST, 0).into(),
        Arc::clone(&second_backend),
    )
    .await
    .expect("second server should bind");
    let head = send(
        second_server.local_addr(),
        "HEAD /praxis-provision-bucket HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(head.contains("x-amz-request-id: judy-0000000000000002"), "{head}");
    assert!(head.contains("x-amz-bucket-region: us-west-2"), "{head}");
    assert_eq!(reopened.inspect_run().expect("reopened state should inspect").buckets.len(), 1);
    second_backend.emulator().cleanup_run().expect("cleanup should pass");
    second_server.shutdown().await.expect("second server should stop");
}

#[tokio::test]
async fn durable_request_allocator_skips_direct_semantic_journal_ids() {
    let database = Database::new("request-id-semantic-collision");
    let emulator = S3Emulator::open(&database.0, manifest()).expect("emulator should open");
    emulator
        .create_bucket(&create_input("judy-0000000000000001"))
        .expect("direct semantic create should commit");
    let backend =
        Arc::new(DurableS3Backend::new(emulator.clone(), Arc::new(DeliverCommittedResponses)));
    let server =
        S3Server::bind_durable((std::net::Ipv4Addr::LOCALHOST, 0).into(), Arc::clone(&backend))
            .await
            .expect("server should bind");
    let head = send(
        server.local_addr(),
        "HEAD /praxis-provision-bucket HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(head.contains("x-amz-request-id: judy-0000000000000002"), "{head}");
    backend.emulator().cleanup_run().expect("cleanup should pass");
    server.shutdown().await.expect("server should stop");
}

fn create_request(bucket: &str, region: &str) -> String {
    let body = format!(
        "<CreateBucketConfiguration xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><LocationConstraint>{region}</LocationConstraint></CreateBucketConfiguration>"
    );
    put(&format!("/{bucket}"), &body)
}

fn put(path: &str, body: &str) -> String {
    format!(
        "PUT {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn get(path: &str) -> String {
    format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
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

trait PresentBucket {
    fn present(self) -> Option<crate::BucketSnapshot>;
}

impl PresentBucket for crate::BucketObservation {
    fn present(self) -> Option<crate::BucketSnapshot> {
        match self {
            Self::Absent => None,
            Self::Present(snapshot) => Some(snapshot),
        }
    }
}
