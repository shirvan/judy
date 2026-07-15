//! Controlled corruption tests for the joined-orchestration ledger.

use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use rusqlite::{Connection, params};

use super::{
    PraxisS3Case,
    resume::{ResumeLedger, ResumeManifest, ResumeState},
};

const JUDY_STORE_ID: i64 = 0x4a55_4459;
const JUDY_AWS_ID: i64 = 0x4a41_5753;
static NEXT: AtomicU64 = AtomicU64::new(1);

struct Fixture(PathBuf);

impl Fixture {
    fn new(label: &str) -> Self {
        Self(std::env::temp_dir().join(format!(
            "judy-alpha-{label}-{}-{}.sqlite",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", self.0.display()));
        }
    }
}

fn manifest() -> ResumeManifest {
    ResumeManifest {
        run_label: "resume-test".to_owned(),
        case: PraxisS3Case::LostResponse,
        account: "judy-resume-test".to_owned(),
        deployment: "judy-resume-test".to_owned(),
        bucket: "judy-resume-test-bucket".to_owned(),
        praxis_endpoint: "http://127.0.0.1:8080".to_owned(),
        aws_bind: "127.0.0.1:49001".to_owned(),
        aws_endpoint: "http://127.0.0.1:49001".to_owned(),
        aws_run_id: "a".repeat(64),
        model_authority_digest: "b".repeat(64),
        scenario_path: Some("janet/scenarios/s3_response_loss.janet".to_owned()),
        scenario_digest: Some("c".repeat(64)),
    }
}

fn initialized(path: &Path) {
    let mut ledger = ResumeLedger::open(path, &manifest(), false).expect("fixture should create");
    ledger.publish(ResumeState::ApplyIntent).expect("intent should commit");
}

#[test]
fn exact_reopen_restores_phase_and_rejects_skips_or_manifest_substitution() {
    let fixture = Fixture::new("exact");
    let mut ledger = ResumeLedger::open(&fixture.0, &manifest(), false).expect("fresh ledger");
    assert!(ledger.publish(ResumeState::Applied).is_err());
    ledger.publish(ResumeState::ApplyIntent).expect("next phase");
    drop(ledger);
    assert_eq!(
        ResumeLedger::open(&fixture.0, &manifest(), true).expect("resume").state(),
        &ResumeState::ApplyIntent
    );
    let mut substituted = manifest();
    substituted.scenario_digest = Some("d".repeat(64));
    assert!(ResumeLedger::open(&fixture.0, &substituted, true).is_err());
}

#[test]
fn foreign_application_ids_and_wrong_schema_are_rejected_not_migrated() {
    for (label, application, schema) in [
        ("judy-store", JUDY_STORE_ID, 1),
        ("judy-aws", JUDY_AWS_ID, 1),
        ("future-schema", 0x4a41_4c50, 2),
    ] {
        let fixture = Fixture::new(label);
        initialized(&fixture.0);
        let connection = Connection::open(&fixture.0).expect("fixture should reopen raw");
        connection.pragma_update(None, "application_id", application).expect("app ID mutant");
        connection.pragma_update(None, "user_version", schema).expect("schema mutant");
        drop(connection);
        assert!(ResumeLedger::open(&fixture.0, &manifest(), true).is_err(), "{label}");
    }
}

#[test]
fn digest_flip_gap_and_state_substitution_fail_before_resume() {
    for mutant in ["digest", "gap", "state"] {
        let fixture = Fixture::new(mutant);
        initialized(&fixture.0);
        let connection = Connection::open(&fixture.0).expect("fixture should reopen raw");
        match mutant {
            "digest" => {
                connection
                    .execute(
                        "UPDATE alpha_checkpoints SET checkpoint_digest=?1 WHERE sequence=1",
                        ["0".repeat(64)],
                    )
                    .expect("digest mutant");
            }
            "gap" => {
                connection
                    .execute("DELETE FROM alpha_checkpoints WHERE sequence=0", [])
                    .expect("gap mutant");
            }
            "state" => {
                connection
                    .execute(
                        "UPDATE alpha_checkpoints SET state_json=?1 WHERE sequence=1",
                        params![r#"{"phase":"applied"}"#],
                    )
                    .expect("state mutant");
            }
            _ => unreachable!(),
        }
        drop(connection);
        assert!(ResumeLedger::open(&fixture.0, &manifest(), true).is_err(), "{mutant}");
    }
}
