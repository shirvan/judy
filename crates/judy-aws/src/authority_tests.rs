//! Corruption matrix for the complete read-only AWS authority audit.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use crate::{
    AwsAuthoritySummary, AwsRunManifest, BucketConfigurationInput, BucketConfigurationMutation,
    CreateBucketInput, DeleteBucketInput, EffectStatus, EmulatorError, EncryptionAlgorithm,
    ResponseLossObservation, ResponseLossPolicy, ResponseLossProposal, S3Emulator,
    effect_model::{CAPABILITY, OUTCOME_DOMAIN, PHASE},
    emulator_store::{digest_components, open, transition_id},
};

static NEXT_DATABASE: AtomicU64 = AtomicU64::new(1);

#[derive(Debug)]
struct Database(PathBuf);

impl Database {
    fn new(label: &str) -> Self {
        let id = NEXT_DATABASE.fetch_add(1, Ordering::Relaxed);
        Self(
            std::env::temp_dir()
                .join(format!("judy-aws-authority-{label}-{}-{id}.sqlite", std::process::id())),
        )
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let path = PathBuf::from(format!("{}{suffix}", self.0.display()));
            if path.exists() {
                std::fs::remove_file(path).expect("temporary authority ledger should be removable");
            }
        }
    }
}

fn manifest() -> AwsRunManifest {
    AwsRunManifest {
        run_id: "a".repeat(64),
        authority_digest: "b".repeat(64),
        account_id: "123456789012".to_owned(),
        default_region: "us-east-1".to_owned(),
        response_loss: Some(ResponseLossPolicy {
            fault_id: "lose-first-create-response".to_owned(),
            occurrence: 1,
        }),
    }
}

fn create_input() -> CreateBucketInput {
    CreateBucketInput {
        request_id: "create".to_owned(),
        bucket: "authority-bucket".to_owned(),
        region: "us-west-2".to_owned(),
    }
}

fn configuration_input() -> BucketConfigurationInput {
    BucketConfigurationInput {
        request_id: "configure".to_owned(),
        bucket: "authority-bucket".to_owned(),
        mutation: BucketConfigurationMutation::PutTagging {
            tags: BTreeMap::from([("purpose".to_owned(), "authority".to_owned())]),
        },
    }
}

fn populate(label: &str) -> (Database, S3Emulator, AwsAuthoritySummary) {
    let database = Database::new(label);
    let emulator = S3Emulator::open(&database.0, manifest()).expect("emulator should open");
    let created = emulator.create_bucket(&create_input()).expect("create should commit");
    let crate::CreateBucketResult::Created(committed) = created else {
        panic!("fixture create must commit");
    };
    let proposal = ResponseLossProposal {
        fault_id: "lose-first-create-response".to_owned(),
        capability: CAPABILITY.to_owned(),
        phase: PHASE.to_owned(),
        occurrence: 1,
        request_id: "create".to_owned(),
        transition_id: committed.transition_id().to_owned(),
        state_digest: committed.state_digest().to_owned(),
    };
    let authorized = emulator.authorize_response_loss(&proposal).expect("intent should commit");
    let attempt = emulator.begin_response_loss(&authorized).expect("attempt should commit");
    emulator
        .record_response_loss_outcome(
            &attempt,
            &ResponseLossObservation::ConnectionClosedBeforeResponse { bytes_sent: 0 },
        )
        .expect("outcome should commit");
    emulator.configure_bucket(&configuration_input()).expect("configuration should commit");
    emulator
        .delete_bucket(&DeleteBucketInput {
            request_id: "delete".to_owned(),
            bucket: "authority-bucket".to_owned(),
        })
        .expect("delete should commit");
    let summary = emulator.inspect_authority().expect("complete authority should validate");
    (database, emulator, summary)
}

#[test]
fn authority_summary_is_complete_deterministic_and_equal_after_reopen() {
    let (database, emulator, summary) = populate("control");
    assert_eq!(summary.transition_count, 3);
    assert_eq!(
        (summary.create_count, summary.configuration_count, summary.delete_count),
        (1, 1, 1)
    );
    assert_eq!(summary.committed_create_count, 1);
    assert!(summary.final_state.buckets.is_empty());
    assert_eq!(summary.effects.len(), 1);
    assert!(matches!(summary.effects[0].status, EffectStatus::OutcomeRecorded { .. }));
    assert_eq!(emulator.inspect_authority().expect("repeat audit should pass"), summary);
    drop(emulator);
    let reopened = S3Emulator::open(&database.0, manifest()).expect("emulator should reopen");
    assert_eq!(reopened.inspect_authority().expect("reopened audit should pass"), summary);
}

#[test]
fn authority_rejects_transition_gap_and_configuration_substitution() {
    let (gap_database, gap_emulator, _) = populate("gap");
    open(&gap_database.0)
        .expect("test connection should open")
        .execute("DELETE FROM s3_configuration_transitions WHERE run_id=?1", [&manifest().run_id])
        .expect("gap mutant should write");
    assert!(matches!(
        gap_emulator.inspect_authority(),
        Err(EmulatorError::InvalidState("authority transition sequence gap"))
    ));

    let (sub_database, sub_emulator, _) = populate("substitution");
    let substituted = serde_json::to_string(&BucketConfigurationMutation::PutEncryption {
        algorithm: EncryptionAlgorithm::Aes256,
    })
    .expect("substitute should encode");
    open(&sub_database.0)
        .expect("test connection should open")
        .execute(
            "UPDATE s3_configuration_transitions SET mutation_json=?1 WHERE run_id=?2",
            [substituted, manifest().run_id],
        )
        .expect("substitution mutant should write");
    assert!(matches!(
        sub_emulator.inspect_authority(),
        Err(EmulatorError::InvalidState(
            "authority configuration binding mismatch" | "authority transition identity mismatch"
        ))
    ));
}

#[test]
fn authority_rejects_corrupt_history_request_evidence_and_effect_shape() {
    let (snapshot_database, snapshot_emulator, _) = populate("snapshot");
    let connection = open(&snapshot_database.0).expect("test connection should open");
    let original: String = connection
        .query_row(
            "SELECT bucket_snapshot_json FROM aws_transitions WHERE run_id=?1",
            [&manifest().run_id],
            |row| row.get(0),
        )
        .expect("snapshot should exist");
    let mut snapshot: crate::BucketSnapshot =
        serde_json::from_str(&original).expect("snapshot should decode");
    snapshot.tags.insert("forged".to_owned(), "history".to_owned());
    connection
        .execute(
            "UPDATE aws_transitions SET bucket_snapshot_json=?1 WHERE run_id=?2",
            [serde_json::to_string(&snapshot).expect("mutant should encode"), manifest().run_id],
        )
        .expect("snapshot mutant should write");
    assert!(snapshot_emulator.inspect_authority().is_err());

    let request_database = Database::new("request-gap");
    let request_emulator =
        S3Emulator::open(&request_database.0, manifest()).expect("emulator should open");
    request_emulator
        .create_bucket(&CreateBucketInput {
            request_id: "judy-0000000000000001".to_owned(),
            bucket: "allocated-transition".to_owned(),
            region: "us-west-2".to_owned(),
        })
        .expect("server-shaped semantic request should reserve its allocation");
    open(&request_database.0)
        .expect("test connection should open")
        .execute("DELETE FROM aws_request_allocations WHERE run_id=?1", [&manifest().run_id])
        .expect("request gap mutant should write");
    assert!(matches!(
        request_emulator.inspect_authority(),
        Err(EmulatorError::InvalidState("authority request allocation gap"))
    ));

    let effect_database = Database::new("effect-shape");
    let effect_emulator =
        S3Emulator::open(&effect_database.0, manifest()).expect("emulator should open");
    let created = effect_emulator.create_bucket(&create_input()).expect("create should commit");
    let crate::CreateBucketResult::Created(committed) = created else { panic!("must create") };
    let proposal = ResponseLossProposal {
        fault_id: "lose-first-create-response".to_owned(),
        capability: CAPABILITY.to_owned(),
        phase: PHASE.to_owned(),
        occurrence: 1,
        request_id: "create".to_owned(),
        transition_id: committed.transition_id().to_owned(),
        state_digest: committed.state_digest().to_owned(),
    };
    let authorized =
        effect_emulator.authorize_response_loss(&proposal).expect("intent should commit");
    let effect_id = authorized.effect_id();
    let outcome = "connectionClosedBeforeResponse";
    let digest = digest_components(OUTCOME_DOMAIN, &[effect_id, outcome, "0"]);
    open(&effect_database.0)
        .expect("test connection should open")
        .execute(
            "INSERT INTO effect_outcomes(effect_id,outcome,bytes_sent,outcome_digest) VALUES (?1,?2,0,?3)",
            rusqlite::params![effect_id, outcome, digest],
        )
        .expect("orphaned outcome shape should write");
    assert!(matches!(
        effect_emulator.inspect_authority(),
        Err(EmulatorError::InvalidState("authority effect outcome has no attempt"))
    ));
}

#[test]
fn authority_replays_internal_cleanup_records_before_comparing_final_state() {
    let database = Database::new("cleanup");
    let emulator = S3Emulator::open(&database.0, manifest()).expect("emulator should open");
    emulator.create_bucket(&create_input()).expect("create should commit");
    emulator.cleanup_run().expect("cleanup should commit");
    let summary = emulator.inspect_authority().expect("cleanup authority should validate");
    assert_eq!(summary.cleanup_count, 1);
    assert!(summary.final_state.buckets.is_empty());
}

#[test]
fn authority_binds_reserved_transition_ids_and_write_rejects_malformed_lookalikes() {
    let database = Database::new("reserved-transition-substitution");
    let emulator = S3Emulator::open(&database.0, manifest()).expect("emulator should open");
    let created = emulator.create_bucket(&create_input()).expect("create should commit");
    let crate::CreateBucketResult::Created(committed) = created else { panic!("must create") };
    let substituted_request = "judy-0000000000000010";
    let substituted_transition = transition_id(
        &manifest().run_id,
        1,
        substituted_request,
        "authority-bucket",
        "us-west-2",
        "created",
        committed.state_digest(),
    );
    open(&database.0)
        .expect("test connection should open")
        .execute(
            "UPDATE aws_transitions SET request_id=?1,transition_id=?2 WHERE run_id=?3",
            rusqlite::params![substituted_request, substituted_transition, manifest().run_id],
        )
        .expect("fully rehashed request substitution should write");
    assert!(matches!(
        emulator.inspect_authority(),
        Err(EmulatorError::InvalidState("authority transition lacks its request allocation"))
    ));

    let malformed_database = Database::new("malformed-reserved-write");
    let malformed =
        S3Emulator::open(&malformed_database.0, manifest()).expect("emulator should open");
    let mut input = create_input();
    input.request_id = "judy-not-a-server-id".to_owned();
    assert!(matches!(
        malformed.create_bucket(&input),
        Err(EmulatorError::InvalidInput("requestId uses Judy's reserved namespace incorrectly"))
    ));
    assert!(malformed.inspect_run().expect("failed write should inspect").buckets.is_empty());
}
