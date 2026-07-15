//! Storage, corruption, compare-and-swap, and transaction-boundary tests.

use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use judy_core::{EvidenceTape, ReplayTape, RunCheckpoint, derive_run_id};
use judy_schema::{
    EvidenceKind, GenericScenario, ScenarioDecision, ScenarioDispatch, ScenarioState,
};
use rusqlite::{Connection, params};
use serde_json::json;

use super::{
    Ledger, RunManifest, StoreError, record::checkpoint_lineage_digest, schema::APPLICATION_ID,
};

static NEXT_PATH: AtomicU64 = AtomicU64::new(1);

pub struct TestDatabase {
    path: PathBuf,
}

impl TestDatabase {
    pub fn new(label: &str) -> Self {
        let suffix = NEXT_PATH.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir()
            .join(format!("judy-store-{label}-{}-{suffix}.sqlite", std::process::id()));
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TestDatabase {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let path = PathBuf::from(format!("{}{suffix}", self.path.display()));
            let _ = std::fs::remove_file(path);
        }
    }
}

fn scenario() -> GenericScenario {
    serde_json::from_value(json!({
        "schemaVersion": 1,
        "id": "store-test",
        "presentation": {
            "title": "Durable store fixture",
            "purpose": "Exercise checkpoint publication without external effects.",
            "given": ["One deterministic empty scenario."],
            "when": ["Judy stages and publishes a checkpoint."],
            "limitations": ["This fixture starts no local emulator or system under test."]
        },
        "budgets": {
            "maxEvents": 4,
            "maxTransitions": 1,
            "maxActionsPerTransition": 1,
            "maxInvariants": 1,
            "maxTemporalClaims": 1,
            "maxFaults": 1,
            "maxEffects": 1,
            "maxModelNodes": 16,
            "maxLogicalTime": 8
        },
        "initialModel": {"value": "initial"},
        "transitions": [],
        "invariants": [],
        "temporalClaims": [],
        "completion": {
            "id": "complete",
            "message": "the initial value remains present",
            "predicate": {
                "op": "exists",
                "value": {"kind": "model", "path": ["value"]}
            }
        },
        "faults": []
    }))
    .expect("scenario fixture must decode")
}

pub fn manifest() -> RunManifest {
    manifest_for_seed("seed")
}

pub fn manifest_for_seed(seed: &str) -> RunManifest {
    let scenario = scenario();
    let runtime_identity_digest = "a".repeat(64);
    let baseline_digest = "b".repeat(64);
    let run_id = derive_run_id(&scenario, "case", seed, &runtime_identity_digest, &baseline_digest)
        .expect("run identity must derive");
    RunManifest {
        run_id,
        scenario,
        case_id: "case".to_owned(),
        seed: seed.to_owned(),
        runtime_identity_digest,
        baseline_digest,
    }
}

pub fn state() -> ScenarioState {
    state_for_seed("seed")
}

pub fn state_for_seed(seed: &str) -> ScenarioState {
    serde_json::from_value(json!({
        "schemaVersion": 1,
        "caseId": "case",
        "seed": seed,
        "scenarioId": "store-test",
        "model": {"value": "initial"},
        "lastSequence": null,
        "logicalTime": 0,
        "watermarkTime": null,
        "finalized": false,
        "faultOccurrences": {},
        "invariantFailures": {},
        "temporalStates": {},
        "eventCount": 0,
        "effectCount": 0
    }))
    .expect("state fixture must decode")
}

pub fn empty_checkpoint(run_id: &str) -> RunCheckpoint {
    RunCheckpoint::new(EvidenceTape::new(run_id, 8), ReplayTape::new(run_id, 4))
        .expect("empty checkpoint must validate")
}

pub fn advanced_checkpoint(run_id: &str, marker: &str) -> RunCheckpoint {
    let decision: ScenarioDecision = serde_json::from_value(json!({
        "schemaVersion": 1,
        "eventSequence": null,
        "model": {"value": marker},
        "modelUpdates": [],
        "assertions": [],
        "obligations": [],
        "effects": [],
        "verdict": null
    }))
    .expect("decision fixture must decode");
    let dispatch = ScenarioDispatch::Init { scenario: Box::new(scenario()) };
    let mut evidence = EvidenceTape::new(run_id, 8);
    evidence
        .append(0, EvidenceKind::DecisionAccepted { decision: decision.clone() })
        .expect("evidence append must succeed");
    let mut replay = ReplayTape::new(run_id, 4);
    replay.append(0, dispatch, decision).expect("replay append must succeed");
    RunCheckpoint::new(evidence, replay).expect("advanced checkpoint must validate")
}

pub fn registered_ledger(database: &TestDatabase) -> (Ledger, RunManifest) {
    let mut ledger = Ledger::open(database.path()).expect("ledger must open");
    let manifest = manifest();
    ledger.register_run(&manifest).expect("run must register");
    (ledger, manifest)
}

#[test]
fn open_initializes_versioned_full_sync_wal_schema() {
    let database = TestDatabase::new("schema");
    let ledger = Ledger::open(database.path()).expect("ledger must initialize");
    let application_id: i64 = ledger
        .connection
        .pragma_query_value(None, "application_id", |row| row.get(0))
        .expect("application ID must read");
    let user_version: i64 = ledger
        .connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .expect("user version must read");
    let synchronous: i64 = ledger
        .connection
        .pragma_query_value(None, "synchronous", |row| row.get(0))
        .expect("synchronous mode must read");
    let journal_mode: String = ledger
        .connection
        .pragma_query_value(None, "journal_mode", |row| row.get(0))
        .expect("journal mode must read");
    assert_eq!(application_id, APPLICATION_ID);
    assert_eq!(user_version, 1);
    assert_eq!(synchronous, 2);
    assert_eq!(journal_mode, "wal");
}

#[test]
fn open_rejects_foreign_or_unmarked_nonempty_databases() {
    let foreign = TestDatabase::new("foreign");
    let connection = Connection::open(foreign.path()).expect("foreign database must open");
    connection.pragma_update(None, "application_id", 7).expect("foreign application ID must write");
    drop(connection);
    assert!(matches!(
        Ledger::open(foreign.path()),
        Err(StoreError::IncompatibleDatabase { application_id: 7, user_version: 0 })
    ));

    let unmarked = TestDatabase::new("unmarked");
    let connection = Connection::open(unmarked.path()).expect("unmarked database must open");
    connection
        .execute("CREATE TABLE unrelated (value TEXT)", [])
        .expect("unrelated table must create");
    drop(connection);
    assert!(matches!(
        Ledger::open(unmarked.path()),
        Err(StoreError::IncompatibleDatabase { application_id: 0, user_version: 0 })
    ));
}

#[test]
fn open_rejects_an_unsupported_future_schema() {
    let unsupported = TestDatabase::new("unsupported-schema");
    let connection =
        Connection::open(unsupported.path()).expect("unsupported schema fixture must open");
    connection
        .pragma_update(None, "application_id", APPLICATION_ID)
        .expect("unsupported application ID must write");
    connection
        .pragma_update(None, "user_version", 2)
        .expect("unsupported schema version must write");
    drop(connection);

    assert!(matches!(
        Ledger::open(unsupported.path()),
        Err(StoreError::IncompatibleDatabase { application_id: APPLICATION_ID, user_version: 2 })
    ));
}

#[test]
fn run_registration_is_idempotent_and_binds_the_derived_run_identity() {
    let database = TestDatabase::new("manifest");
    let mut ledger = Ledger::open(database.path()).expect("ledger must open");
    let manifest = manifest();
    ledger.register_run(&manifest).expect("run must register");
    ledger.register_run(&manifest).expect("same run must register idempotently");

    let mut forged = manifest;
    forged.run_id = "c".repeat(64);
    assert!(matches!(
        ledger.register_run(&forged),
        Err(StoreError::InvalidManifest("runId binding"))
    ));
}

#[test]
fn published_parent_prevents_cursor_regression() {
    let database = TestDatabase::new("regression");
    let (mut ledger, manifest) = registered_ledger(&database);
    let advanced = ledger
        .stage_checkpoint(&advanced_checkpoint(&manifest.run_id, "advanced"), &state())
        .expect("advanced checkpoint must stage");
    ledger.publish_checkpoint(&advanced).expect("advanced checkpoint must publish");
    assert!(matches!(
        ledger.stage_checkpoint(&empty_checkpoint(&manifest.run_id), &state()),
        Err(StoreError::CursorRegression)
    ));
}

#[test]
fn stage_rejects_semantically_invalid_hidden_state() {
    let database = TestDatabase::new("state-invalid");
    let (mut ledger, manifest) = registered_ledger(&database);
    let mut invalid = state();
    invalid.effect_count = 1;
    assert!(matches!(
        ledger.stage_checkpoint(&empty_checkpoint(&manifest.run_id), &invalid),
        Err(StoreError::InvalidState(_))
    ));
}

#[test]
fn load_rejects_checkpoint_metadata_and_state_digest_corruption() {
    let database = TestDatabase::new("corruption");
    let (mut ledger, manifest) = registered_ledger(&database);
    let staged = ledger
        .stage_checkpoint(&empty_checkpoint(&manifest.run_id), &state())
        .expect("checkpoint must stage");
    ledger.publish_checkpoint(&staged).expect("checkpoint must publish");

    ledger
        .connection
        .execute(
            "UPDATE checkpoints SET evidence_head = ?1 WHERE checkpoint_id = ?2",
            params!["0".repeat(64), staged.checkpoint_id()],
        )
        .expect("evidence-head corruption must write");
    assert!(matches!(
        ledger.load_published_checkpoint(&manifest.run_id),
        Err(StoreError::InvalidCheckpoint("checkpoint SQL metadata mismatch"))
    ));

    ledger
        .connection
        .execute(
            "UPDATE checkpoints SET evidence_head = ?1, state_digest = ?2 WHERE checkpoint_id = ?3",
            params![staged.position().evidence_head(), "0".repeat(64), staged.checkpoint_id()],
        )
        .expect("state-digest corruption must write");
    assert!(matches!(
        ledger.load_published_checkpoint(&manifest.run_id),
        Err(StoreError::InvalidCheckpoint("scenario state digest mismatch"))
    ));
}

#[test]
fn load_rejects_rewritten_checkpoint_or_state_payloads() {
    let database = TestDatabase::new("payload-corruption");
    let (mut ledger, manifest) = registered_ledger(&database);
    let staged = ledger
        .stage_checkpoint(&empty_checkpoint(&manifest.run_id), &state())
        .expect("checkpoint must stage");
    ledger.publish_checkpoint(&staged).expect("checkpoint must publish");

    ledger
        .connection
        .execute(
            "UPDATE checkpoints SET state_payload = ?1 WHERE checkpoint_id = ?2",
            params![b"{}".as_slice(), staged.checkpoint_id()],
        )
        .expect("state-payload corruption must write");
    assert!(matches!(
        ledger.load_published_checkpoint(&manifest.run_id),
        Err(StoreError::InvalidCheckpoint("checkpoint content digest mismatch"))
    ));
}

#[test]
fn recovery_loader_reports_an_authenticated_fallback_and_ignores_valid_orphans() {
    let database = TestDatabase::new("fallback-parent-only");
    let (mut ledger, manifest) = registered_ledger(&database);
    let base = ledger
        .stage_checkpoint(&empty_checkpoint(&manifest.run_id), &state())
        .expect("base must stage");
    ledger.publish_checkpoint(&base).expect("base must publish");

    // Both candidates capture `base` as parent. Only `published` receives
    // authority; the otherwise-valid sibling exists specifically to prove the
    // loader does not select an arbitrary usable/new row after corruption.
    let published = ledger
        .stage_checkpoint(&advanced_checkpoint(&manifest.run_id, "published"), &state())
        .expect("published child must stage");
    let orphan = ledger
        .stage_checkpoint(&advanced_checkpoint(&manifest.run_id, "orphan"), &state())
        .expect("orphan sibling must stage");
    ledger.publish_checkpoint(&published).expect("child must publish");

    ledger
        .connection
        .execute(
            "UPDATE checkpoints SET state_payload = ?1 WHERE checkpoint_id = ?2",
            params![b"{}".as_slice(), published.checkpoint_id()],
        )
        .expect("published payload corruption must write");

    let recovered = ledger
        .load_recovery_checkpoint(&manifest.run_id)
        .expect("authenticated parent fallback must succeed")
        .expect("a fallback checkpoint must exist");
    assert!(recovered.used_fallback());
    assert_eq!(recovered.fallback_depth(), 1);
    assert_eq!(recovered.publication_checkpoint_id(), published.checkpoint_id());
    assert_eq!(recovered.rejected_checkpoint_ids(), &[published.checkpoint_id().to_owned()]);
    assert_eq!(recovered.checkpoint().checkpoint_id(), base.checkpoint_id());
    assert_ne!(recovered.checkpoint().checkpoint_id(), orphan.checkpoint_id());
}

#[test]
fn recovery_loader_fails_closed_when_genesis_is_invalid() {
    let database = TestDatabase::new("fallback-exhausted");
    let (mut ledger, manifest) = registered_ledger(&database);
    let genesis = ledger
        .stage_checkpoint(&empty_checkpoint(&manifest.run_id), &state())
        .expect("genesis must stage");
    ledger.publish_checkpoint(&genesis).expect("genesis must publish");
    ledger
        .connection
        .execute(
            "UPDATE checkpoints SET checkpoint_payload = ?1 WHERE checkpoint_id = ?2",
            params![b"{}".as_slice(), genesis.checkpoint_id()],
        )
        .expect("genesis payload corruption must write");

    assert!(matches!(
        ledger.load_recovery_checkpoint(&manifest.run_id),
        Err(StoreError::RecoveryExhausted { publication_id, rejected: 1 })
            if publication_id == genesis.checkpoint_id()
    ));
}

#[test]
fn recovery_loader_rejects_a_rewritten_parent_before_following_it() {
    let database = TestDatabase::new("fallback-lineage-rewrite");
    let (mut ledger, manifest) = registered_ledger(&database);
    let base = ledger
        .stage_checkpoint(&empty_checkpoint(&manifest.run_id), &state())
        .expect("base must stage");
    ledger.publish_checkpoint(&base).expect("base must publish");
    let child = ledger
        .stage_checkpoint(&advanced_checkpoint(&manifest.run_id, "child"), &state())
        .expect("child must stage");
    let sibling = ledger
        .stage_checkpoint(&advanced_checkpoint(&manifest.run_id, "sibling"), &state())
        .expect("sibling must stage");
    ledger.publish_checkpoint(&child).expect("child must publish");

    // The sibling is a real same-run row, so a naive "parent exists" check
    // would accept this redirect. The unchanged lineage digest must reject the
    // edge before the deliberately corrupt child payload enables fallback.
    ledger
        .connection
        .execute(
            "UPDATE checkpoints
             SET parent_id = ?1, checkpoint_payload = ?2
             WHERE checkpoint_id = ?3",
            params![sibling.checkpoint_id(), b"{}".as_slice(), child.checkpoint_id()],
        )
        .expect("lineage rewrite mutant must write");

    assert!(matches!(
        ledger.load_recovery_checkpoint(&manifest.run_id),
        Err(StoreError::InvalidCheckpointLineage("checkpoint lineage digest mismatch"))
    ));
}

#[test]
fn recovery_loader_detects_an_authenticated_cycle() {
    let database = TestDatabase::new("fallback-cycle");
    let (mut ledger, manifest) = registered_ledger(&database);
    let base = ledger
        .stage_checkpoint(&empty_checkpoint(&manifest.run_id), &state())
        .expect("base must stage");
    ledger.publish_checkpoint(&base).expect("base must publish");
    let child = ledger
        .stage_checkpoint(&advanced_checkpoint(&manifest.run_id, "child"), &state())
        .expect("child must stage");
    ledger.publish_checkpoint(&child).expect("child must publish");

    let rewritten_base_lineage = checkpoint_lineage_digest(
        &manifest.run_id,
        Some(child.checkpoint_id()),
        base.checkpoint_id(),
    );
    ledger
        .connection
        .execute(
            "UPDATE checkpoints
             SET parent_id = ?1, lineage_digest = ?2, checkpoint_payload = ?3
             WHERE checkpoint_id = ?4",
            params![
                child.checkpoint_id(),
                rewritten_base_lineage,
                b"{}".as_slice(),
                base.checkpoint_id()
            ],
        )
        .expect("base cycle mutant must write");
    ledger
        .connection
        .execute(
            "UPDATE checkpoints SET checkpoint_payload = ?1 WHERE checkpoint_id = ?2",
            params![b"{}".as_slice(), child.checkpoint_id()],
        )
        .expect("child corruption must write");

    assert!(matches!(
        ledger.load_recovery_checkpoint(&manifest.run_id),
        Err(StoreError::InvalidCheckpointLineage("checkpoint parent cycle"))
    ));
}

#[test]
fn recovery_loader_bounds_an_authenticated_but_invalid_lineage() {
    let database = TestDatabase::new("fallback-depth-limit");
    let (mut ledger, manifest) = registered_ledger(&database);
    let base = ledger
        .stage_checkpoint(&empty_checkpoint(&manifest.run_id), &state())
        .expect("base must stage");
    ledger.publish_checkpoint(&base).expect("base must publish");

    // Copy the base SQL envelope into 1,025 deliberately invalid content IDs.
    // Every parent digest and foreign key is valid, so only the explicit
    // recovery bound stops the walk before it becomes open-ended work.
    let base_id = base.checkpoint_id().to_owned();
    let run_id = manifest.run_id.clone();
    let transaction = ledger.connection.transaction().expect("mutant transaction must start");
    let mut parent_id = base_id.clone();
    for index in 0_u64..=1_024 {
        let checkpoint_id = format!("{index:064x}");
        let lineage_digest = checkpoint_lineage_digest(&run_id, Some(&parent_id), &checkpoint_id);
        transaction
            .execute(
                "INSERT INTO checkpoints (
                    checkpoint_id, run_id, parent_id, lineage_digest, format_version,
                    evidence_cursor, evidence_head, replay_cursor, replay_head,
                    checkpoint_payload, state_digest, state_payload
                 )
                 SELECT ?1, run_id, ?2, ?3, format_version,
                        evidence_cursor, evidence_head, replay_cursor, replay_head,
                        checkpoint_payload, state_digest, state_payload
                 FROM checkpoints WHERE checkpoint_id = ?4",
                params![checkpoint_id, parent_id, lineage_digest, base_id],
            )
            .expect("bounded-lineage mutant row must insert");
        parent_id = checkpoint_id;
    }
    transaction
        .execute(
            "UPDATE checkpoint_publications SET checkpoint_id = ?1 WHERE run_id = ?2",
            params![parent_id, run_id],
        )
        .expect("bounded-lineage mutant must publish its tip");
    transaction.commit().expect("bounded-lineage mutant must commit");

    assert!(matches!(
        ledger.load_recovery_checkpoint(&manifest.run_id),
        Err(StoreError::RecoveryLineageLimit { limit: 1_024 })
    ));
}
