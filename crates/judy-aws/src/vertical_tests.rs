//! Soundness tests for the durable local `CreateBucket` reference vertical.

use std::{
    path::PathBuf,
    sync::{
        Arc, Barrier, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread,
};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

use crate::{
    AwsRequestContext, AwsRunManifest, BucketObservation, CommitDecision, CommitGate,
    CommitGateError, CommittedBucket, CreateBucketInput, CreateBucketResult, DurableS3Backend,
    EffectStatus, EmulatorError, LedgerOutcome, LoseFirstCommittedResponse, ReferenceSut,
    ResponseLossObservation, ResponseLossPolicy, ResponseLossProposal, S3Emulator, S3Request,
    S3Server, SutResourceSpec, SutStatus, emulator_store::open,
};

static NEXT_DATABASE: AtomicU64 = AtomicU64::new(1);

#[derive(Debug)]
struct Database(PathBuf);

impl Database {
    fn new(label: &str) -> Self {
        let id = NEXT_DATABASE.fetch_add(1, Ordering::Relaxed);
        Self(
            std::env::temp_dir()
                .join(format!("judy-aws-{label}-{}-{id}.sqlite", std::process::id())),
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
        run_id: "1".repeat(64),
        authority_digest: "2".repeat(64),
        account_id: "123456789012".to_owned(),
        default_region: "us-east-1".to_owned(),
        response_loss: Some(ResponseLossPolicy {
            fault_id: "lose-first-create-response".to_owned(),
            occurrence: 1,
        }),
    }
}

fn emulator(label: &str) -> (Database, S3Emulator) {
    let database = Database::new(label);
    let emulator = S3Emulator::open(&database.0, manifest()).expect("emulator should open");
    (database, emulator)
}

fn input(request_id: &str) -> CreateBucketInput {
    CreateBucketInput {
        request_id: request_id.to_owned(),
        bucket: "judy-sound-bucket".to_owned(),
        region: "us-west-2".to_owned(),
    }
}

fn committed(result: &CreateBucketResult) -> &crate::CommittedBucket {
    match result {
        CreateBucketResult::Created(committed) => committed,
        CreateBucketResult::AlreadyOwned { .. } => panic!("fixture create should commit"),
    }
}

fn proposal(result: &CreateBucketResult, request_id: &str) -> ResponseLossProposal {
    let committed = committed(result);
    ResponseLossProposal {
        fault_id: "lose-first-create-response".to_owned(),
        capability: "aws.s3.loseResponse".to_owned(),
        phase: "afterCommit".to_owned(),
        occurrence: 1,
        request_id: request_id.to_owned(),
        transition_id: committed.transition_id().to_owned(),
        state_digest: committed.state_digest().to_owned(),
    }
}

#[derive(Debug, Default)]
struct RecordingCommitGate {
    ordinals: Mutex<Vec<u64>>,
}

impl CommitGate for RecordingCommitGate {
    fn after_create_commit(
        &self,
        _context: &AwsRequestContext,
        committed: &CommittedBucket,
    ) -> Result<CommitDecision, CommitGateError> {
        self.ordinals
            .lock()
            .expect("recording gate should not poison")
            .push(committed.commit_ordinal());
        Ok(CommitDecision::Deliver)
    }
}

#[test]
fn concurrent_backend_commits_reach_the_gate_in_dense_durable_order() {
    let (database, emulator) = emulator("commit-order");
    let gate = Arc::new(RecordingCommitGate::default());
    let backend = Arc::new(DurableS3Backend::new(emulator, gate.clone()));
    let mut workers = Vec::new();
    for sequence in 1..=4 {
        let backend = Arc::clone(&backend);
        workers.push(thread::spawn(move || {
            backend
                .execute(
                    &AwsRequestContext {
                        request_id: format!("concurrent-{sequence}"),
                        receive_sequence: sequence,
                    },
                    S3Request::CreateBucket {
                        bucket: format!("dense-order-{sequence}"),
                        region: "us-east-1".to_owned(),
                    },
                )
                .expect("concurrent create should reach a typed outcome");
        }));
    }
    for worker in workers {
        worker.join().expect("concurrent create should not panic");
    }
    assert_eq!(*gate.ordinals.lock().expect("recording gate should inspect"), vec![1, 2, 3, 4]);

    drop(backend);
    let reopened = S3Emulator::open(&database.0, manifest()).expect("emulator should reopen");
    let reopened_gate = Arc::new(RecordingCommitGate::default());
    let reopened_backend = DurableS3Backend::new(reopened, reopened_gate.clone());
    reopened_backend
        .execute(
            &AwsRequestContext { request_id: "after-restart".to_owned(), receive_sequence: 5 },
            S3Request::CreateBucket {
                bucket: "dense-order-after-restart".to_owned(),
                region: "us-east-1".to_owned(),
            },
        )
        .expect("post-restart create should reach the gate");
    assert_eq!(*reopened_gate.ordinals.lock().expect("reopened gate should inspect"), vec![5]);
}

#[test]
fn create_is_durable_idempotent_and_independently_inspectable() {
    let (database, emulator) = emulator("create-reopen");
    let first = emulator.create_bucket(&input("request-1")).expect("first create should commit");
    let first_bucket = committed(&first).bucket().clone();

    let repeated_request = emulator
        .create_bucket(&input("request-1"))
        .expect("same request should return its recorded result");
    assert_eq!(repeated_request, first);
    let mut substituted = input("request-1");
    substituted.region = "eu-west-1".to_owned();
    assert!(matches!(
        emulator.create_bucket(&substituted),
        Err(EmulatorError::InvalidState("recorded request binding mismatch"))
    ));

    let retry = emulator.create_bucket(&input("request-2")).expect("retry should classify");
    assert!(matches!(retry, CreateBucketResult::AlreadyOwned { .. }));
    let observed = emulator.inspect_run().expect("fresh inspection should pass");
    assert_eq!(observed.buckets, vec![first_bucket.clone()]);

    drop(emulator);
    let reopened = S3Emulator::open(&database.0, manifest()).expect("emulator should reopen");
    assert_eq!(
        reopened.inspect_bucket(&first_bucket.name).expect("bucket should inspect"),
        BucketObservation::Present(first_bucket)
    );
    let cleanup = reopened.cleanup_run().expect("first cleanup should commit");
    assert_eq!(cleanup.removed, 1);
    assert_eq!(cleanup.remaining, 0);
    assert!(!cleanup.already_clean);
    let repeated = reopened.cleanup_run().expect("cleanup should be idempotent");
    assert_eq!(repeated.removed, 0);
    assert!(repeated.already_clean);
    assert!(matches!(
        reopened.create_bucket(&input("after-cleanup")),
        Err(EmulatorError::RunClosed)
    ));
}

#[test]
fn concurrent_creates_commit_exactly_one_generation() {
    let (_database, emulator) = emulator("concurrent-create");
    let emulator = Arc::new(emulator);
    let barrier = Arc::new(Barrier::new(3));
    let mut threads = Vec::new();
    for request_id in ["concurrent-a", "concurrent-b"] {
        let emulator = Arc::clone(&emulator);
        let barrier = Arc::clone(&barrier);
        threads.push(thread::spawn(move || {
            barrier.wait();
            emulator.create_bucket(&input(request_id))
        }));
    }
    barrier.wait();
    let results = threads
        .into_iter()
        .map(|thread| {
            thread.join().expect("create thread should not panic").expect("create should finish")
        })
        .collect::<Vec<_>>();
    assert_eq!(
        results.iter().filter(|result| matches!(result, CreateBucketResult::Created(_))).count(),
        1
    );
    assert_eq!(
        results
            .iter()
            .filter(|result| matches!(result, CreateBucketResult::AlreadyOwned { .. }))
            .count(),
        1
    );
    let observed = emulator.inspect_run().expect("state should inspect");
    assert_eq!(observed.buckets.len(), 1);
    assert_eq!(observed.buckets[0].generation, 1);
}

#[test]
fn failed_create_and_cleanup_transactions_leave_the_prior_state() {
    let (_database, emulator) = emulator("mutation-rollback");
    assert!(matches!(
        emulator.create_bucket_with_probe(&input("rollback-create"), || {
            Err(EmulatorError::InjectedFailure)
        }),
        Err(EmulatorError::InjectedFailure)
    ));
    assert!(emulator.inspect_run().expect("rollback should inspect").buckets.is_empty());

    emulator.create_bucket(&input("committed-create")).expect("create should commit");
    assert!(matches!(
        emulator.cleanup_run_with_probe(|| Err(EmulatorError::InjectedFailure)),
        Err(EmulatorError::InjectedFailure)
    ));
    assert_eq!(emulator.inspect_run().expect("rollback should retain bucket").buckets.len(), 1);
}

#[test]
fn effect_matrix_fails_closed_and_replay_has_no_executor() {
    let (database, emulator) = emulator("effect-matrix");
    let created = emulator.create_bucket(&input("fault-request")).expect("create should commit");
    let proposal = proposal(&created, "fault-request");

    // E01: no intent call means no durable effect exists.
    assert!(matches!(
        emulator.load_effect_for_replay(&"0".repeat(64)),
        Err(EmulatorError::UnauthorizedEffect(_))
    ));
    // E02 rollback: a complete uncommitted intent remains invisible on reopen.
    assert!(matches!(
        emulator.authorize_response_loss_with_probe(&proposal, || {
            Err(EmulatorError::InjectedFailure)
        }),
        Err(EmulatorError::InjectedFailure)
    ));

    let authorized = emulator.authorize_response_loss(&proposal).expect("intent should commit");
    assert_eq!(
        emulator.load_effect_for_replay(authorized.effect_id()).expect("intent should load"),
        EffectStatus::IntentRecorded
    );
    // E03: after attempt but before an outcome, recovery must say ambiguous.
    let attempt = emulator.begin_response_loss(&authorized).expect("attempt should commit");
    assert!(matches!(
        emulator.begin_response_loss(&authorized),
        Err(EmulatorError::EffectAlreadyAttempted)
    ));
    assert_eq!(
        emulator.load_effect_for_replay(attempt.effect_id()).expect("attempt should load"),
        EffectStatus::Ambiguous
    );

    let observation = ResponseLossObservation::ConnectionClosedBeforeResponse { bytes_sent: 0 };
    // E04: observed action without a committed outcome remains ambiguous.
    assert!(matches!(
        emulator.record_response_loss_with_probe(&attempt, &observation, || {
            Err(EmulatorError::InjectedFailure)
        }),
        Err(EmulatorError::InjectedFailure)
    ));
    assert_eq!(
        emulator.load_effect_for_replay(attempt.effect_id()).expect("rollback should load"),
        EffectStatus::Ambiguous
    );
    // E05: replay returns the recorded fact and has no path that executes it.
    let recorded = emulator
        .record_response_loss_outcome(&attempt, &observation)
        .expect("outcome should commit");
    assert_eq!(recorded, EffectStatus::OutcomeRecorded { observation: observation.clone() });
    drop(emulator);
    let reopened = S3Emulator::open(&database.0, manifest()).expect("emulator should reopen");
    assert_eq!(
        reopened.load_effect_for_replay(attempt.effect_id()).expect("outcome should replay"),
        EffectStatus::OutcomeRecorded { observation }
    );
    assert_eq!(reopened.inspect_run().expect("state should remain").buckets.len(), 1);
}

#[test]
fn restart_keeps_unwitnessed_intent_non_green_and_cannot_apply_it_retroactively() {
    let (database, emulator) = emulator("effect-reconcile");
    let created =
        emulator.create_bucket(&input("reconcile-request")).expect("create should commit");
    let proposal = proposal(&created, "reconcile-request");
    let authorized = emulator.authorize_response_loss(&proposal).expect("intent should commit");
    drop(emulator);

    let reopened = S3Emulator::open(&database.0, manifest()).expect("emulator should reopen");
    assert!(matches!(
        reopened.begin_response_loss(&authorized),
        Err(EmulatorError::UnauthorizedEffect(
            "response-loss authorization cannot cross emulator restart"
        ))
    ));
    assert_eq!(
        reopened.load_effect_for_replay(authorized.effect_id()).expect("replay should load"),
        EffectStatus::IntentRecorded
    );
}

#[test]
fn effect_authorization_rejects_substitution_and_occurrence_reuse() {
    let (_database, emulator) = emulator("effect-negative");
    let first = emulator.create_bucket(&input("first-request")).expect("create should commit");
    let mut wrong = proposal(&first, "first-request");
    wrong.phase = "beforeCommit".to_owned();
    assert!(matches!(
        emulator.authorize_response_loss(&wrong),
        Err(EmulatorError::UnauthorizedEffect(_))
    ));

    let valid = proposal(&first, "first-request");
    emulator.authorize_response_loss(&valid).expect("first occurrence should bind");
    let retry = emulator.create_bucket(&input("retry-request")).expect("retry should classify");
    let (transition_id, state_digest) = match retry {
        CreateBucketResult::AlreadyOwned { transition_id, state_digest, .. } => {
            (transition_id, state_digest)
        }
        CreateBucketResult::Created(_) => panic!("retry must not create another bucket"),
    };
    let substituted = ResponseLossProposal {
        request_id: "retry-request".to_owned(),
        transition_id,
        state_digest,
        ..valid
    };
    assert!(matches!(
        emulator.authorize_response_loss(&substituted),
        Err(EmulatorError::UnauthorizedEffect(_) | EmulatorError::EffectOccurrenceConsumed)
    ));
}

#[test]
fn reference_sut_recovers_from_lost_response_without_aws_or_fault_authority() {
    let (_database, emulator) = emulator("reference-sut");
    let mut sut = ReferenceSut::new(SutResourceSpec {
        submission_id: "reference/resource-1".to_owned(),
        bucket: "judy-sound-bucket".to_owned(),
        region: "us-west-2".to_owned(),
    });
    let created = sut.submit_create(&emulator, "sut-request-1").expect("SUT create should commit");
    let proposal = proposal(&created, "sut-request-1");
    let authorized = emulator.authorize_response_loss(&proposal).expect("fault should authorize");
    let attempt = emulator.begin_response_loss(&authorized).expect("fault should attempt once");
    emulator
        .record_response_loss_outcome(
            &attempt,
            &ResponseLossObservation::ConnectionClosedBeforeResponse { bytes_sent: 0 },
        )
        .expect("fault outcome should record");
    sut.observe_response_loss().expect("pending response should become ambiguous");
    assert_eq!(sut.snapshot().status, SutStatus::Ambiguous);
    let ready = sut.reconcile(&emulator).expect("fresh inspection should reconcile");
    assert_eq!(ready.status, SutStatus::Ready);
    assert_eq!(ready.create_attempts, 1);
    assert!(ready.bucket_resource_id.is_some());
    let cleanup = sut.cleanup(&emulator).expect("cleanup should be independently observed");
    assert_eq!(cleanup.remaining, 0);
    assert_eq!(sut.snapshot().status, SutStatus::Cleaned);
}

#[test]
fn corrupted_resource_identity_fails_independent_inspection() {
    let (database, emulator) = emulator("corrupt-inspection");
    emulator.create_bucket(&input("corrupt-request")).expect("create should commit");
    let connection = open(&database.0).expect("raw test connection should open");
    connection
        .execute(
            "UPDATE s3_buckets SET resource_id=?1 WHERE run_id=?2",
            ["f".repeat(64), manifest().run_id],
        )
        .expect("test mutant should write");
    assert!(matches!(
        emulator.inspect_run(),
        Err(EmulatorError::InvalidState("bucket identity mismatch"))
    ));
}

#[test]
fn corrupted_effect_and_cleanup_digests_fail_closed() {
    let (database, emulator) = emulator("corrupt-journals");
    let created = emulator.create_bucket(&input("journal-request")).expect("create should commit");
    let authorized = emulator
        .authorize_response_loss(&proposal(&created, "journal-request"))
        .expect("intent should commit");
    let attempt = emulator.begin_response_loss(&authorized).expect("attempt should commit");
    emulator
        .record_response_loss_outcome(
            &attempt,
            &ResponseLossObservation::ConnectionClosedBeforeResponse { bytes_sent: 0 },
        )
        .expect("outcome should commit");
    emulator.cleanup_run().expect("cleanup should commit");

    let connection = open(&database.0).expect("raw test connection should open");
    connection
        .execute(
            "UPDATE effect_outcomes SET outcome_digest=?1 WHERE effect_id=?2",
            ["f".repeat(64), authorized.effect_id().to_owned()],
        )
        .expect("effect mutant should write");
    assert!(matches!(
        emulator.load_effect_for_replay(authorized.effect_id()),
        Err(EmulatorError::InvalidState("effect outcome digest mismatch"))
    ));
    connection
        .execute(
            "UPDATE cleanup_records SET record_digest=?1 WHERE run_id=?2",
            ["e".repeat(64), manifest().run_id],
        )
        .expect("cleanup mutant should write");
    assert!(matches!(
        emulator.cleanup_run(),
        Err(EmulatorError::InvalidState("cleanup record digest mismatch"))
    ));
}

#[tokio::test]
async fn durable_http_create_loses_one_response_and_retry_observes_the_commit() {
    let (_database, emulator) = emulator("durable-http-response-loss");
    let backend = Arc::new(DurableS3Backend::new(
        emulator.clone(),
        Arc::new(LoseFirstCommittedResponse::new("lose-first-create-response", 1)),
    ));
    let server =
        S3Server::bind_durable((std::net::Ipv4Addr::LOCALHOST, 0).into(), Arc::clone(&backend))
            .await
            .expect("durable server should bind");

    let create_body = "<CreateBucketConfiguration xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><LocationConstraint>us-west-2</LocationConstraint></CreateBucketConfiguration>";
    let create_request = format!(
        "PUT /judy-sound-bucket HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{create_body}",
        create_body.len()
    );
    let first = raw_request(server.local_addr(), &create_request).await;
    assert!(first.is_empty(), "the selected response must lose zero bytes: {first}");

    // State and fault evidence are inspected separately from the operation
    // return. The request ID is assigned by the server, not supplied by this
    // test or by a scenario script.
    let observed = emulator.inspect_run().expect("durable state should inspect");
    assert_eq!(observed.buckets.len(), 1);
    assert_eq!(observed.buckets[0].name, "judy-sound-bucket");
    assert_eq!(observed.buckets[0].generation, 1);
    let effects = emulator
        .inspect_response_losses_for_request("judy-0000000000000001")
        .expect("fault evidence should inspect");
    assert_eq!(effects.len(), 1, "only the declared one-shot effect may exist");
    assert_eq!(
        effects[0].status(),
        &EffectStatus::OutcomeRecorded {
            observation: ResponseLossObservation::ConnectionClosedBeforeResponse { bytes_sent: 0 },
        }
    );

    let retry = raw_request(server.local_addr(), &create_request).await;
    assert!(retry.starts_with("HTTP/1.1 409"), "{retry}");
    assert!(retry.contains("<Code>BucketAlreadyOwnedByYou</Code>"), "{retry}");
    assert!(retry.contains("x-amz-error-code: BucketAlreadyOwnedByYou"), "{retry}");
    assert_eq!(emulator.inspect_run().expect("retry state should inspect").buckets.len(), 1);
    assert_eq!(
        emulator
            .inspect_response_losses_for_request("judy-0000000000000001")
            .expect("effect should replay without execution"),
        effects
    );

    let records = server.ledger().snapshot();
    assert_eq!(records.len(), 2);
    assert_eq!(
        records[0].outcome,
        LedgerOutcome::ConnectionDropped {
            reason: "response_loss_selected_after_commit".to_owned()
        }
    );
    assert!(records[0].committed);
    assert_eq!(
        records[1].outcome,
        LedgerOutcome::ServiceError { code: "BucketAlreadyOwnedByYou".to_owned(), status: 409 }
    );
    assert!(!records[1].committed);

    let cleanup = backend.emulator().cleanup_run().expect("run cleanup should commit");
    assert_eq!(cleanup.removed, 1);
    assert_eq!(cleanup.remaining, 0);
    assert!(backend.emulator().inspect_run().expect("cleanup should inspect").buckets.is_empty());
    server.shutdown().await.expect("durable server should stop");
}

/// Send one complete HTTP/1.1 request and collect either its response or EOF.
async fn raw_request(address: std::net::SocketAddr, source: &str) -> String {
    let mut stream = TcpStream::connect(address).await.expect("client should connect");
    stream.write_all(source.as_bytes()).await.expect("request should write");
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.expect("response should read");
    String::from_utf8(response).expect("HTTP response should be UTF-8")
}
