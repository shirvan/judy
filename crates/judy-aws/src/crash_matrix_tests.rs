//! Real-process durability matrix for Judy's local AWS authority boundaries.
//!
//! The child exits with status 86 inside or immediately after a transaction.
//! The parent never trusts child output: it reopens the sidecar and compares the
//! complete audited authority with an uninterrupted control.

use std::{
    path::{Path, PathBuf},
    process::{Command, ExitStatus},
};

use crate::{
    AwsAuthoritySummary, AwsRunManifest, BucketConfigurationInput, BucketConfigurationMutation,
    CreateBucketInput, CreateBucketResult, DeleteBucketInput, EffectStatus, EmulatorError,
    ResponseLossObservation, ResponseLossPolicy, ResponseLossProposal, S3Emulator,
    effect_model::{CAPABILITY, PHASE},
};

const EXIT: i32 = 86;
const POINTS: &[&str] = &[
    "create-before",
    "create-after",
    "configuration-before",
    "configuration-after",
    "delete-before",
    "delete-after",
    "effect-intent-before",
    "effect-intent-after",
    "effect-attempt-before",
    "effect-attempt-after",
    "response-outcome-before",
    "response-outcome-after",
    "cleanup-before",
    "cleanup-after",
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Stage {
    Empty,
    Created,
    Configured,
    Deleted,
    Intent,
    Attempt,
    Outcome,
    Cleaned,
}

#[derive(Debug)]
struct Database(PathBuf);

impl Database {
    fn new(label: &str) -> Self {
        Self(
            std::env::temp_dir()
                .join(format!("judy-aws-crash-{label}-{}.sqlite", std::process::id())),
        )
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        remove_sqlite(&self.0);
    }
}

fn manifest() -> AwsRunManifest {
    AwsRunManifest {
        run_id: "c".repeat(64),
        authority_digest: "d".repeat(64),
        account_id: "123456789012".to_owned(),
        default_region: "us-east-1".to_owned(),
        response_loss: Some(ResponseLossPolicy {
            fault_id: "crash-response-loss".to_owned(),
            occurrence: 1,
        }),
    }
}

fn create_input() -> CreateBucketInput {
    CreateBucketInput {
        request_id: "crash-create".to_owned(),
        bucket: "crash-matrix-bucket".to_owned(),
        region: "us-west-2".to_owned(),
    }
}

fn configuration_input() -> BucketConfigurationInput {
    BucketConfigurationInput {
        request_id: "crash-configuration".to_owned(),
        bucket: "crash-matrix-bucket".to_owned(),
        mutation: BucketConfigurationMutation::PutVersioning {
            status: crate::VersioningStatus::Enabled,
        },
    }
}

fn delete_input() -> DeleteBucketInput {
    DeleteBucketInput {
        request_id: "crash-delete".to_owned(),
        bucket: "crash-matrix-bucket".to_owned(),
    }
}

fn created(emulator: &S3Emulator) -> crate::CommittedBucket {
    match emulator.create_bucket(&create_input()).expect("create should commit") {
        CreateBucketResult::Created(committed) => committed,
        CreateBucketResult::AlreadyOwned { .. } => panic!("fixture create must commit once"),
    }
}

fn proposal(committed: &crate::CommittedBucket) -> ResponseLossProposal {
    ResponseLossProposal {
        fault_id: "crash-response-loss".to_owned(),
        capability: CAPABILITY.to_owned(),
        phase: PHASE.to_owned(),
        occurrence: 1,
        request_id: "crash-create".to_owned(),
        transition_id: committed.transition_id().to_owned(),
        state_digest: committed.state_digest().to_owned(),
    }
}

fn apply_stage(emulator: &S3Emulator, stage: Stage) {
    if stage == Stage::Empty {
        return;
    }
    let committed = created(emulator);
    match stage {
        Stage::Empty | Stage::Created => {}
        Stage::Configured => {
            emulator.configure_bucket(&configuration_input()).expect("configuration should commit");
        }
        Stage::Deleted => {
            emulator.delete_bucket(&delete_input()).expect("delete should commit");
        }
        Stage::Intent => {
            emulator.authorize_response_loss(&proposal(&committed)).expect("intent should commit");
        }
        Stage::Attempt | Stage::Outcome => {
            let authorized = emulator
                .authorize_response_loss(&proposal(&committed))
                .expect("intent should commit");
            let attempt = emulator.begin_response_loss(&authorized).expect("attempt should commit");
            if stage == Stage::Outcome {
                emulator
                    .record_response_loss_outcome(
                        &attempt,
                        &ResponseLossObservation::ConnectionClosedBeforeResponse { bytes_sent: 0 },
                    )
                    .expect("outcome should commit");
            }
        }
        Stage::Cleaned => {
            emulator.cleanup_run().expect("cleanup should commit");
        }
    }
}

#[test]
fn crash_child() {
    let Ok(point) = std::env::var("JUDY_AWS_CRASH_POINT") else {
        return;
    };
    let path = PathBuf::from(
        std::env::var_os("JUDY_AWS_CRASH_DB").expect("child database path must be supplied"),
    );
    let emulator = S3Emulator::open(path, manifest()).expect("child emulator should open");
    run_child(&emulator, &point);
    panic!("crash child did not exit at {point}");
}

fn run_child(emulator: &S3Emulator, point: &str) {
    match point {
        "create-before" | "create-after" => {
            emulator
                .create_bucket_with_probe(&create_input(), || {
                    exit_before(point, "create-before");
                    Ok(())
                })
                .expect("create should reach boundary");
        }
        "configuration-before" | "configuration-after" => {
            created(emulator);
            emulator
                .configure_bucket_with_probe(&configuration_input(), || {
                    exit_before(point, "configuration-before");
                    Ok(())
                })
                .expect("configuration should reach boundary");
        }
        "delete-before" | "delete-after" => {
            created(emulator);
            emulator
                .delete_bucket_with_probe(&delete_input(), || {
                    exit_before(point, "delete-before");
                    Ok(())
                })
                .expect("delete should reach boundary");
        }
        "effect-intent-before" | "effect-intent-after" => {
            let committed = created(emulator);
            emulator
                .authorize_response_loss_with_probe(&proposal(&committed), || {
                    exit_before(point, "effect-intent-before");
                    Ok(())
                })
                .expect("intent should reach boundary");
        }
        "effect-attempt-before" | "effect-attempt-after" => {
            let committed = created(emulator);
            let authorized = emulator
                .authorize_response_loss(&proposal(&committed))
                .expect("intent should commit");
            emulator
                .begin_response_loss_with_probe(&authorized, || {
                    exit_before(point, "effect-attempt-before");
                    Ok(())
                })
                .expect("attempt should reach boundary");
        }
        "response-outcome-before" | "response-outcome-after" => {
            let committed = created(emulator);
            let authorized = emulator
                .authorize_response_loss(&proposal(&committed))
                .expect("intent should commit");
            let attempt = emulator.begin_response_loss(&authorized).expect("attempt should commit");
            emulator
                .record_response_loss_with_probe(
                    &attempt,
                    &ResponseLossObservation::ConnectionClosedBeforeResponse { bytes_sent: 0 },
                    || {
                        exit_before(point, "response-outcome-before");
                        Ok(())
                    },
                )
                .expect("outcome should reach boundary");
        }
        "cleanup-before" | "cleanup-after" => {
            created(emulator);
            emulator
                .cleanup_run_with_probe(|| {
                    exit_before(point, "cleanup-before");
                    Ok(())
                })
                .expect("cleanup should reach boundary");
        }
        _ => panic!("unknown crash point {point}"),
    }
    std::process::exit(EXIT);
}

fn exit_before(point: &str, before: &str) {
    if point == before {
        std::process::exit(EXIT);
    }
}

#[test]
fn real_process_crash_matrix_recovers_exact_authority_or_typed_non_green_effect() {
    for point in POINTS {
        let actual = Database::new(&format!("actual-{point}"));
        remove_sqlite(&actual.0);
        let status = spawn_child(point, &actual.0);
        assert_exit_86(status, point);

        let reopened = S3Emulator::open(&actual.0, manifest()).expect("actual should reopen");
        let actual_summary = reopened.inspect_authority().expect("actual authority should audit");
        let control = Database::new(&format!("control-{point}"));
        remove_sqlite(&control.0);
        let control_emulator =
            S3Emulator::open(&control.0, manifest()).expect("control should open");
        let stage = expected_stage(point);
        apply_stage(&control_emulator, stage);
        let control_summary =
            control_emulator.inspect_authority().expect("control authority should audit");
        assert_eq!(actual_summary, control_summary, "authority mismatch at {point}");
        require_effect_status(&actual_summary, stage);
        prove_no_fresh_executor(&reopened, stage);
    }
}

fn spawn_child(point: &str, path: &Path) -> ExitStatus {
    Command::new(std::env::current_exe().expect("test executable should resolve"))
        .args(["--exact", "crash_matrix_tests::crash_child", "--nocapture"])
        .env("JUDY_AWS_CRASH_POINT", point)
        .env("JUDY_AWS_CRASH_DB", path)
        .status()
        .expect("crash child should start")
}

fn assert_exit_86(status: ExitStatus, point: &str) {
    assert_eq!(status.code(), Some(EXIT), "child did not exit 86 at {point}: {status}");
}

fn expected_stage(point: &str) -> Stage {
    match point {
        "create-before" => Stage::Empty,
        "create-after"
        | "configuration-before"
        | "delete-before"
        | "effect-intent-before"
        | "cleanup-before" => Stage::Created,
        "configuration-after" => Stage::Configured,
        "delete-after" => Stage::Deleted,
        "effect-intent-after" | "effect-attempt-before" => Stage::Intent,
        "effect-attempt-after" | "response-outcome-before" => Stage::Attempt,
        "response-outcome-after" => Stage::Outcome,
        "cleanup-after" => Stage::Cleaned,
        _ => panic!("unknown crash point"),
    }
}

fn require_effect_status(summary: &AwsAuthoritySummary, stage: Stage) {
    match stage {
        Stage::Intent => assert!(matches!(summary.effects[0].status, EffectStatus::IntentRecorded)),
        Stage::Attempt => assert!(matches!(summary.effects[0].status, EffectStatus::Ambiguous)),
        Stage::Outcome => {
            assert!(matches!(summary.effects[0].status, EffectStatus::OutcomeRecorded { .. }));
        }
        _ => assert!(summary.effects.is_empty()),
    }
}

fn prove_no_fresh_executor(emulator: &S3Emulator, stage: Stage) {
    if !matches!(stage, Stage::Intent | Stage::Attempt | Stage::Outcome) {
        return;
    }
    let historical = emulator.create_bucket(&create_input()).expect("create should replay");
    let CreateBucketResult::Created(committed) = historical else { panic!("must replay create") };
    assert!(matches!(
        emulator.authorize_response_loss(&proposal(&committed)),
        Err(EmulatorError::EffectOccurrenceConsumed)
    ));
}

fn remove_sqlite(path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let candidate = PathBuf::from(format!("{}{suffix}", path.display()));
        if candidate.exists() {
            let _ = std::fs::remove_file(candidate);
        }
    }
}
