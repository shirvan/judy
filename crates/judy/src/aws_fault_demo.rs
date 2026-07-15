//! Human-sized executable proof of Judy-authorized S3 response loss.
//!
//! This command is intentionally a bounded demonstration, not a persistent AWS
//! development endpoint. It boots a fresh Janet worker and local S3 namespace,
//! commits one bucket, binds the selected effect across both ledgers, observes a
//! zero-byte response, and cleans all temporary state before returning.

use std::{path::Path, sync::Arc};

use judy_aws::{
    AwsRunManifest, CommitGate, DurableS3Backend, EffectStatus, ResponseLossObservation,
    S3Emulator, S3Server,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

use crate::scenario_run::aws_gate::ScenarioCommitGate;

/// Run the self-cleaning local demonstration from a synchronous CLI.
pub fn run(scenario_path: &Path) -> Result<(), String> {
    let runtime = tokio::runtime::Runtime::new()
        .map_err(|error| format!("could not start AWS demo runtime: {error}"))?;
    runtime.block_on(run_async(scenario_path))
}

async fn run_async(scenario_path: &Path) -> Result<(), String> {
    let base = std::env::temp_dir().join(format!("judy-janet-aws-{}", std::process::id()));
    let scenario_ledger = base.with_extension("scenario.sqlite");
    let aws_ledger = base.with_extension("aws.sqlite");
    remove_sqlite(&scenario_ledger);
    remove_sqlite(&aws_ledger);

    let result = run_isolated(scenario_path, &scenario_ledger, &aws_ledger).await;
    remove_sqlite(&scenario_ledger);
    remove_sqlite(&aws_ledger);
    result
}

async fn run_isolated(
    scenario_path: &Path,
    scenario_ledger: &Path,
    aws_ledger: &Path,
) -> Result<(), String> {
    let gate =
        Arc::new(ScenarioCommitGate::open(scenario_path, scenario_ledger, "aws-fault-demo", "0")?);
    let policy = gate.response_loss_policy()?;
    let emulator = S3Emulator::open(
        aws_ledger,
        AwsRunManifest {
            run_id: "a".repeat(64),
            authority_digest: "b".repeat(64),
            account_id: "123456789012".to_owned(),
            default_region: "us-east-1".to_owned(),
            response_loss: Some(policy),
        },
    )
    .map_err(|error| format!("could not open local S3 state: {error}"))?;
    let policy_gate: Arc<dyn CommitGate> = gate.clone();
    let backend = Arc::new(DurableS3Backend::new(emulator.clone(), policy_gate));
    let server =
        S3Server::bind_durable((std::net::Ipv4Addr::LOCALHOST, 0).into(), Arc::clone(&backend))
            .await
            .map_err(|error| format!("could not bind local S3 endpoint: {error}"))?;

    let request = "PUT /judy-janet-proof HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
    let first = send(server.local_addr(), request).await?;
    let retry = send(server.local_addr(), request).await?;
    // Client EOF and the server-side transport observation are concurrent.
    // Joining every accepted connection is the deterministic authority barrier;
    // no sleep or polling race is allowed to decide whether the effect is green.
    server
        .shutdown()
        .await
        .map_err(|error| format!("could not stop local S3 endpoint: {error}"))?;
    let state = emulator
        .inspect_run()
        .map_err(|error| format!("could not independently inspect local S3 state: {error}"))?;
    let effects = emulator
        .inspect_response_losses_for_request("judy-0000000000000001")
        .map_err(|error| format!("could not inspect response-loss evidence: {error}"))?;
    let authority = gate.authority()?;

    let response_lost = first.is_empty()
        && effects.len() == 1
        && matches!(
            effects[0].status(),
            EffectStatus::OutcomeRecorded {
                observation: ResponseLossObservation::ConnectionClosedBeforeResponse {
                    bytes_sent: 0
                }
            }
        );
    let retry_proves_commit =
        retry.starts_with("HTTP/1.1 409") && retry.contains("<Code>BucketAlreadyOwnedByYou</Code>");
    let one_generation = state.buckets.len() == 1 && state.buckets[0].generation == 1;
    let authority_bound = authority.accepted_commit_ordinal == Some(1)
        && authority.unresolved_commit_ordinal.is_none();
    let passed = response_lost && retry_proves_commit && one_generation && authority_bound;

    let cleanup = emulator
        .cleanup_run()
        .map_err(|error| format!("could not clean local S3 state: {error}"))?;

    println!(
        "{} — Judy authorized one scenario-selected post-commit S3 response loss",
        if passed { "PASS" } else { "FAIL" }
    );
    println!(
        "Tested   local CreateBucket commit → Judy scenario selection → durable effect intent → zero-byte close → retry"
    );
    println!(
        "Policy   checked-in scenario selected lose-first-create-response occurrence 1; Judy validated and authorized it"
    );
    println!("State    {} bucket generation observed independently", state.buckets.len());
    println!(
        "Fault    {} durable response-loss record; first client response contained {} bytes",
        effects.len(),
        first.len()
    );
    println!(
        "Retry    {}",
        if retry_proves_commit {
            "409 BucketAlreadyOwnedByYou confirmed the original commit"
        } else {
            "did not confirm the original commit"
        }
    );
    let accepted = authority
        .accepted_commit_ordinal
        .map_or_else(|| "none".to_owned(), |value| value.to_string());
    let unresolved = authority
        .unresolved_commit_ordinal
        .map_or_else(|| "none".to_owned(), |value| value.to_string());
    println!(
        "Binding  scenario checkpoint {} · AWS commit ordinal {accepted} · unresolved {unresolved}",
        &authority.checkpoint_id[..12]
    );
    println!("Cleanup  {} removed · {} remaining", cleanup.removed, cleanup.remaining);
    println!("Scope    local Judy S3 endpoint + SQLite · Praxis not exercised");

    if passed && cleanup.remaining == 0 {
        Ok(())
    } else {
        Err("Judy-authorized AWS fault demonstration was non-green".to_owned())
    }
}

async fn send(address: std::net::SocketAddr, source: &str) -> Result<String, String> {
    let mut stream = TcpStream::connect(address)
        .await
        .map_err(|error| format!("could not connect to local S3 endpoint: {error}"))?;
    stream
        .write_all(source.as_bytes())
        .await
        .map_err(|error| format!("could not send local S3 request: {error}"))?;
    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .await
        .map_err(|error| format!("could not read local S3 response: {error}"))?;
    String::from_utf8(response).map_err(|error| format!("local S3 response was not UTF-8: {error}"))
}

/// Delete only PID-scoped demo files created by this command.
fn remove_sqlite(path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let candidate = std::path::PathBuf::from(format!("{}{suffix}", path.display()));
        if candidate.exists() {
            let _ = std::fs::remove_file(candidate);
        }
    }
}
