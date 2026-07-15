//! Human-sized durable S3 Provision-companion demonstration.
//!
//! This starts Judy's local S3 endpoint, commits one bucket, deliberately loses
//! that successful response, and retries over a new connection. It demonstrates
//! the Rust reference-gated response loss plus the local Configure/Describe
//! operations Praxis Provision needs. It is not Praxis or AWS SDK integration.

use std::sync::Arc;

use judy_aws::{
    AwsRunManifest, DurableS3Backend, EffectStatus, LedgerOutcome, LoseFirstCommittedResponse,
    ResponseLossObservation, ResponseLossPolicy, S3Emulator, S3Server,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::temp_dir().join(format!("judy-m43-demo-{}.sqlite", std::process::id()));
    remove_sqlite(&path);

    let emulator = S3Emulator::open(
        &path,
        AwsRunManifest {
            run_id: "1".repeat(64),
            authority_digest: "2".repeat(64),
            account_id: "123456789012".to_owned(),
            default_region: "us-east-1".to_owned(),
            response_loss: Some(ResponseLossPolicy {
                fault_id: "lose-first-create-response".to_owned(),
                occurrence: 1,
            }),
        },
    )?;
    let backend = Arc::new(DurableS3Backend::new(
        emulator.clone(),
        Arc::new(LoseFirstCommittedResponse::new("lose-first-create-response", 1)),
    ));
    let server =
        S3Server::bind_durable((std::net::Ipv4Addr::LOCALHOST, 0).into(), Arc::clone(&backend))
            .await?;

    let body = "<CreateBucketConfiguration xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><LocationConstraint>us-west-2</LocationConstraint></CreateBucketConfiguration>";
    let request = format!(
        "PUT /judy-m4-reference HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let first_response = send(server.local_addr(), &request).await?;
    let state_after_first = emulator.inspect_run()?;
    let effects = emulator.inspect_response_losses_for_request("judy-0000000000000001")?;

    let retry_response = send(server.local_addr(), &request).await?;
    let versioning = "<VersioningConfiguration xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><Status>Enabled</Status></VersioningConfiguration>";
    let versioning_response =
        send(server.local_addr(), &put("/judy-m4-reference?versioning", versioning)).await?;
    let encryption = "<ServerSideEncryptionConfiguration xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><Rule><ApplyServerSideEncryptionByDefault><SSEAlgorithm>AES256</SSEAlgorithm></ApplyServerSideEncryptionByDefault></Rule></ServerSideEncryptionConfiguration>";
    let encryption_response =
        send(server.local_addr(), &put("/judy-m4-reference?encryption", encryption)).await?;
    let tags = "<Tagging xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><TagSet><Tag><Key>purpose</Key><Value>verification</Value></Tag></TagSet></Tagging>";
    let tagging_response =
        send(server.local_addr(), &put("/judy-m4-reference?tagging", tags)).await?;

    let head = send(
        server.local_addr(),
        "HEAD /judy-m4-reference HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    )
    .await?;
    let location = send(server.local_addr(), &get("/judy-m4-reference?location")).await?;
    let observed_versioning =
        send(server.local_addr(), &get("/judy-m4-reference?versioning")).await?;
    let observed_encryption =
        send(server.local_addr(), &get("/judy-m4-reference?encryption")).await?;
    let observed_tags = send(server.local_addr(), &get("/judy-m4-reference?tagging")).await?;
    let state_after_configuration = emulator.inspect_run()?;
    let cleanup_http = empty_cleanup(server.local_addr()).await?;
    let state_after_cleanup = backend.emulator().inspect_run()?;
    let ledger = server.ledger().snapshot();

    let first_dropped = first_response.is_empty()
        && matches!(
            ledger.first().map(|record| &record.outcome),
            Some(LedgerOutcome::ConnectionDropped { .. })
        );
    let effect_recorded = effects.len() == 1
        && matches!(
            effects[0].status(),
            EffectStatus::OutcomeRecorded {
                observation: ResponseLossObservation::ConnectionClosedBeforeResponse {
                    bytes_sent: 0
                }
            }
        );
    let retry_classified = retry_response.starts_with("HTTP/1.1 409")
        && retry_response.contains("<Code>BucketAlreadyOwnedByYou</Code>");
    let one_generation = state_after_first.buckets.len() == 1
        && state_after_configuration.buckets.len() == 1
        && state_after_configuration.buckets[0].generation == 1;
    let configured = [versioning_response, encryption_response, tagging_response]
        .iter()
        .all(|response| response.starts_with("HTTP/1.1 200"));
    let described = head.starts_with("HTTP/1.1 200")
        && head.contains("x-amz-bucket-region: us-west-2")
        && location.contains(">us-west-2</LocationConstraint>")
        && observed_versioning.contains("<Status>Enabled</Status>")
        && observed_encryption.contains("<SSEAlgorithm>AES256</SSEAlgorithm>")
        && observed_tags.contains("<Key>purpose</Key><Value>verification</Value>");
    let cleaned = cleanup_http && state_after_cleanup.buckets.is_empty();
    let passed = first_dropped
        && effect_recorded
        && retry_classified
        && one_generation
        && configured
        && described
        && cleaned;

    print_report(passed, state_after_cleanup.buckets.len());

    server.shutdown().await?;
    drop(backend);
    drop(emulator);
    remove_sqlite(&path);
    if passed { Ok(()) } else { Err("durable Provision reference vertical was non-green".into()) }
}

async fn empty_cleanup(address: std::net::SocketAddr) -> Result<bool, Box<dyn std::error::Error>> {
    let versions = send(address, &get("/judy-m4-reference?versions")).await?;
    let objects = send(address, &get("/judy-m4-reference?list-type=2")).await?;
    let deleted = send(
        address,
        "DELETE /judy-m4-reference HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    )
    .await?;
    Ok(versions.starts_with("HTTP/1.1 200")
        && versions.contains("<IsTruncated>false</IsTruncated>")
        && !versions.contains("<Version>")
        && !versions.contains("<DeleteMarker>")
        && objects.starts_with("HTTP/1.1 200")
        && objects.contains("<KeyCount>0</KeyCount>")
        && !objects.contains("<Contents>")
        && deleted.starts_with("HTTP/1.1 204"))
}

fn print_report(passed: bool, remaining: usize) {
    println!(
        "{} — durable S3 Provision companion survived one lost create response",
        if passed { "PASS" } else { "FAIL" }
    );
    println!("Tested   Create/retry, Configure, Describe, independent state, and cleanup");
    println!("First    bucket committed; Judy closed the connection before response bytes");
    println!("State    fresh inspection found exactly one bucket generation");
    println!("Fault    one authorized attempt has a durable zero-byte outcome");
    println!("Retry    HTTP 409 BucketAlreadyOwnedByYou proved the first PUT took effect");
    println!("Configure versioning Enabled · encryption AES256 · one replacement tag set");
    println!("Describe Head, location, versioning, encryption, and tags matched state");
    println!(
        "Cleanup  0 versions · 0 current objects · DeleteBucket 204 · {remaining} buckets remaining"
    );
    println!("Gate     Rust reference gate selected the first committed response once");
    println!("Surface  READY — Judy implements the companion calls Praxis Provision needs");
    println!(
        "Scope    local loopback + SQLite · exact empty cleanup only · no objects or ListBuckets"
    );
    println!(
        "Separate Judy fault demo · Praxis not exercised · pinned Go cleanup oracle available"
    );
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

async fn send(
    address: std::net::SocketAddr,
    source: &str,
) -> Result<String, Box<dyn std::error::Error>> {
    let mut stream = TcpStream::connect(address).await?;
    stream.write_all(source.as_bytes()).await?;
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await?;
    Ok(String::from_utf8(response)?)
}

fn remove_sqlite(path: &std::path::Path) {
    for suffix in ["", "-wal", "-shm"] {
        let candidate = std::path::PathBuf::from(format!("{}{suffix}", path.display()));
        if candidate.exists() {
            let _ = std::fs::remove_file(candidate);
        }
    }
}
