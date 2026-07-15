//! Named transaction-boundary checks for the M4.1 store crash matrix.

use std::{path::Path, process::Command};

use crate::{Ledger, StoreError, tests::*};

const INJECTED_STAGE_STOP: &str = "injected stop before stage commit";
const INJECTED_PUBLISH_STOP: &str = "injected stop before publication commit";
const AMBIGUOUS_PUBLISH_RESULT: &str = "injected ambiguous publication result";

#[test]
fn crash_matrix_c01_before_staging_has_only_the_old_publication() {
    let database = TestDatabase::new("c01-before-stage");
    let (mut ledger, manifest) = registered_ledger(&database);
    let base = ledger
        .stage_checkpoint(&empty_checkpoint(&manifest.run_id), &state())
        .expect("base must stage");
    ledger.publish_checkpoint(&base).expect("base must publish");
    drop(ledger);

    assert_store_shape(database.path(), &manifest.run_id, Some(base.checkpoint_id()), 1, 0);
}

#[test]
fn crash_matrix_c02_stage_transaction_rollback_leaves_no_candidate_row() {
    let database = TestDatabase::new("c02-stage-rollback");
    let (mut ledger, manifest, base) = published_base(&database);
    let child = advanced_checkpoint(&manifest.run_id, "c02-child");

    let result = ledger.stage_checkpoint_with_probe(&child, &state(), || {
        Err(StoreError::Durability(INJECTED_STAGE_STOP))
    });
    assert!(matches!(result, Err(StoreError::Durability(INJECTED_STAGE_STOP))));
    drop(ledger);

    assert_store_shape(database.path(), &manifest.run_id, Some(base.checkpoint_id()), 1, 0);
}

#[test]
fn crash_matrix_c03_committed_stage_is_an_ignored_orphan_after_reopen() {
    let database = TestDatabase::new("c03-stage-commit");
    let (mut ledger, manifest, base) = published_base(&database);
    let child = ledger
        .stage_checkpoint(&advanced_checkpoint(&manifest.run_id, "c03-child"), &state())
        .expect("child must stage");
    drop(ledger);

    assert_store_shape(database.path(), &manifest.run_id, Some(base.checkpoint_id()), 2, 1);

    let mut reopened = Ledger::open(database.path()).expect("ledger must reopen");
    let restaged = reopened
        .stage_checkpoint(&advanced_checkpoint(&manifest.run_id, "c03-child"), &state())
        .expect("orphan must be restageable");
    assert_eq!(restaged, child, "restaging must recover the exact immutable candidate");
}

#[test]
fn crash_matrix_c04_stop_before_cas_keeps_the_old_pointer() {
    let database = TestDatabase::new("c04-before-cas");
    let (mut ledger, manifest, base) = published_base(&database);
    let child = ledger
        .stage_checkpoint(&advanced_checkpoint(&manifest.run_id, "c04-child"), &state())
        .expect("child must stage");

    let result = ledger.publish_checkpoint_with_before_cas_probe(&child, || {
        Err(StoreError::Durability("injected stop before publication CAS"))
    });
    assert!(matches!(result, Err(StoreError::Durability(_))));
    drop(ledger);

    assert_store_shape(database.path(), &manifest.run_id, Some(base.checkpoint_id()), 2, 1);
}

#[test]
fn crash_matrix_c05_pointer_write_rolls_back_before_commit() {
    let database = TestDatabase::new("c05-pointer-rollback");
    let (mut ledger, manifest, base) = published_base(&database);
    let child = ledger
        .stage_checkpoint(&advanced_checkpoint(&manifest.run_id, "c05-child"), &state())
        .expect("child must stage");

    let result = ledger.publish_checkpoint_with_probe(&child, || {
        Err(StoreError::Durability(INJECTED_PUBLISH_STOP))
    });
    assert!(matches!(result, Err(StoreError::Durability(INJECTED_PUBLISH_STOP))));
    drop(ledger);

    assert_store_shape(database.path(), &manifest.run_id, Some(base.checkpoint_id()), 2, 1);
}

#[test]
fn crash_matrix_c06_committed_publication_restores_the_complete_new_checkpoint() {
    let database = TestDatabase::new("c06-publish-commit");
    let (mut ledger, manifest, _base) = published_base(&database);
    let checkpoint = advanced_checkpoint(&manifest.run_id, "c06-child");
    let expected_state = state();
    let child = ledger.stage_checkpoint(&checkpoint, &expected_state).expect("child must stage");
    ledger.publish_checkpoint(&child).expect("child must publish");
    drop(ledger);

    assert_store_shape(database.path(), &manifest.run_id, Some(child.checkpoint_id()), 2, 1);
    let reopened = Ledger::open(database.path()).expect("ledger must reopen");
    let published = reopened
        .load_published_checkpoint(&manifest.run_id)
        .expect("publication lookup must succeed")
        .expect("new publication must exist");
    assert_eq!(published.checkpoint(), &checkpoint);
    assert_eq!(published.state(), &expected_state);
    assert_eq!(published.state_digest(), child.state_digest());
    assert_eq!(published.position(), child.position());
}

#[test]
fn crash_matrix_c07_stale_writer_cannot_move_the_pointer_backward() {
    let database = TestDatabase::new("c07-stale-cas");
    let (mut ledger, manifest, base) = published_base(&database);
    let winner = ledger
        .stage_checkpoint(&advanced_checkpoint(&manifest.run_id, "winner"), &state())
        .expect("winner must stage");
    let stale = ledger
        .stage_checkpoint(&advanced_checkpoint(&manifest.run_id, "stale"), &state())
        .expect("stale child must stage against the same parent");
    assert_eq!(winner.expected_parent(), Some(base.checkpoint_id()));
    assert_eq!(stale.expected_parent(), Some(base.checkpoint_id()));

    ledger.publish_checkpoint(&winner).expect("winner must publish");
    assert!(matches!(ledger.publish_checkpoint(&stale), Err(StoreError::StalePublication)));
    drop(ledger);

    assert_store_shape(database.path(), &manifest.run_id, Some(winner.checkpoint_id()), 3, 2);
}

#[test]
fn crash_matrix_c12_cross_run_checkpoint_substitution_fails_closed_without_fallback() {
    let database = TestDatabase::new("c12-cross-run-substitution");
    let (mut ledger, local_manifest, local_base) = published_base(&database);

    let foreign_manifest = manifest_for_seed("foreign-seed");
    ledger.register_run(&foreign_manifest).expect("foreign run must register");
    let foreign_base = ledger
        .stage_checkpoint(
            &empty_checkpoint(&foreign_manifest.run_id),
            &state_for_seed("foreign-seed"),
        )
        .expect("foreign checkpoint must stage");
    ledger.publish_checkpoint(&foreign_base).expect("foreign checkpoint must publish");

    // SQLite's composite foreign key normally makes this update impossible.
    // The mutant disables enforcement to model bytes substituted underneath
    // the store, then points run A at a complete, internally valid run-B row.
    // A loader that merely asks for "a valid checkpoint" could accept it; the
    // independent run/lineage binding must reject it before following B's path.
    ledger
        .connection
        .pragma_update(None, "foreign_keys", false)
        .expect("mutant must disable foreign keys");
    ledger
        .connection
        .execute(
            "UPDATE checkpoint_publications SET checkpoint_id = ?1 WHERE run_id = ?2",
            rusqlite::params![foreign_base.checkpoint_id(), local_manifest.run_id],
        )
        .expect("cross-run publication mutant must write");

    assert!(matches!(
        ledger.load_published_checkpoint(&local_manifest.run_id),
        Err(StoreError::InvalidCheckpointLineage("checkpoint run binding mismatch"))
    ));
    assert!(matches!(
        ledger.load_recovery_checkpoint(&local_manifest.run_id),
        Err(StoreError::InvalidCheckpointLineage("checkpoint run binding mismatch"))
    ));
    assert_ne!(local_base.checkpoint_id(), foreign_base.checkpoint_id());
}

#[test]
fn crash_matrix_c13_simulated_sqlite_full_result_rolls_back_the_stage_transaction() {
    let database = TestDatabase::new("c13-disk-full");
    let (mut ledger, manifest, base) = published_base(&database);
    let child = advanced_checkpoint(&manifest.run_id, "c13-child");

    let result =
        ledger.stage_checkpoint_with_probe(&child, &state(), || Err(injected_sqlite_full()));
    assert!(matches!(
        result,
        Err(StoreError::Database(rusqlite::Error::SqliteFailure(error, _)))
            if error.code == rusqlite::ErrorCode::DiskFull
    ));
    drop(ledger);

    assert_store_shape(database.path(), &manifest.run_id, Some(base.checkpoint_id()), 1, 0);
}

#[test]
fn crash_matrix_c14_simulated_lost_commit_ack_requires_pointer_inspection() {
    let before_commit = TestDatabase::new("c14-old");
    let (mut ledger, manifest, base) = published_base(&before_commit);
    let child = ledger
        .stage_checkpoint(&advanced_checkpoint(&manifest.run_id, "c14-old-child"), &state())
        .expect("child must stage");
    let old_result = ledger.publish_checkpoint_with_probe(&child, ambiguous_publish_error);
    assert!(matches!(old_result, Err(StoreError::Durability(AMBIGUOUS_PUBLISH_RESULT))));
    drop(ledger);
    assert_store_shape(before_commit.path(), &manifest.run_id, Some(base.checkpoint_id()), 2, 1);

    let after_commit = TestDatabase::new("c14-new");
    let (mut ledger, manifest, _base) = published_base(&after_commit);
    let child = ledger
        .stage_checkpoint(&advanced_checkpoint(&manifest.run_id, "c14-new-child"), &state())
        .expect("child must stage");
    let new_result =
        ledger.publish_checkpoint_with_after_commit_probe(&child, ambiguous_publish_error);
    assert!(matches!(new_result, Err(StoreError::Durability(AMBIGUOUS_PUBLISH_RESULT))));
    drop(ledger);
    assert_store_shape(after_commit.path(), &manifest.run_id, Some(child.checkpoint_id()), 2, 1);
}

#[test]
fn real_process_stops_expose_only_c03_c05_or_c06_states() {
    let database = TestDatabase::new("process-stop");
    let (ledger, manifest, base) = published_base(&database);
    drop(ledger);

    run_crash_helper(database.path(), "after-stage");
    assert_store_shape(database.path(), &manifest.run_id, Some(base.checkpoint_id()), 2, 1);

    run_crash_helper(database.path(), "before-publication-commit");
    assert_store_shape(database.path(), &manifest.run_id, Some(base.checkpoint_id()), 2, 1);

    run_crash_helper(database.path(), "after-publication-commit");
    let child = advanced_checkpoint(&manifest.run_id, "process-child");
    let mut reopened = Ledger::open(database.path()).expect("ledger must reopen");
    let restaged = reopened
        .stage_checkpoint(&child, &state())
        .expect("committed child must restage idempotently");
    assert_store_shape(database.path(), &manifest.run_id, Some(restaged.checkpoint_id()), 2, 1);
}

/// Private subprocess entry selected with the test harness's exact-name filter.
///
/// `process::exit` skips Rust destructors. At the pre-commit point, `SQLite` must
/// recover the abandoned WAL transaction when the parent reopens the database.
#[test]
fn subprocess_crash_helper() {
    let Ok(point) = std::env::var("JUDY_STORE_CRASH_POINT") else {
        return;
    };
    let path = std::env::var("JUDY_STORE_CRASH_PATH").expect("crash database path must be set");
    let mut ledger = Ledger::open(path).expect("crash helper ledger must open");
    let manifest = manifest();
    ledger.register_run(&manifest).expect("crash helper run must register");
    let child = advanced_checkpoint(&manifest.run_id, "process-child");
    let staged = ledger.stage_checkpoint(&child, &state()).expect("crash helper child must stage");
    match point.as_str() {
        "after-stage" => std::process::exit(86),
        "before-publication-commit" => {
            let _result = ledger.publish_checkpoint_with_probe(&staged, || {
                std::process::exit(86);
            });
            panic!("crash probe unexpectedly returned");
        }
        "after-publication-commit" => {
            ledger.publish_checkpoint(&staged).expect("child must publish before stop");
            std::process::exit(86);
        }
        _ => panic!("unknown crash point {point}"),
    }
}

fn published_base(
    database: &TestDatabase,
) -> (Ledger, crate::RunManifest, crate::StagedCheckpoint) {
    let (mut ledger, manifest) = registered_ledger(database);
    let base = ledger
        .stage_checkpoint(&empty_checkpoint(&manifest.run_id), &state())
        .expect("base must stage");
    ledger.publish_checkpoint(&base).expect("base must publish");
    (ledger, manifest, base)
}

fn assert_store_shape(
    path: &Path,
    run_id: &str,
    expected_publication: Option<&str>,
    checkpoint_rows: i64,
    orphan_rows: i64,
) {
    let ledger = Ledger::open(path).expect("ledger must reopen");
    let integrity: String = ledger
        .connection
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .expect("SQLite integrity check must run");
    assert_eq!(integrity, "ok", "SQLite must recover a structurally valid ledger");
    let actual_rows: i64 = ledger
        .connection
        .query_row("SELECT count(*) FROM checkpoints WHERE run_id = ?1", [run_id], |row| row.get(0))
        .expect("checkpoint count must read");
    let actual_orphans: i64 = ledger
        .connection
        .query_row(
            "SELECT count(*)
             FROM checkpoints AS c
             LEFT JOIN checkpoint_publications AS p
               ON p.run_id = c.run_id AND p.checkpoint_id = c.checkpoint_id
             WHERE c.run_id = ?1 AND p.checkpoint_id IS NULL",
            [run_id],
            |row| row.get(0),
        )
        .expect("orphan count must read");
    assert_eq!(actual_rows, checkpoint_rows, "unexpected immutable checkpoint row count");
    assert_eq!(actual_orphans, orphan_rows, "unexpected orphan checkpoint row count");

    let actual = ledger.load_published_checkpoint(run_id).expect("publication lookup must succeed");
    assert_eq!(
        actual.as_ref().map(crate::PublishedCheckpoint::checkpoint_id),
        expected_publication
    );
}

fn run_crash_helper(path: &Path, point: &str) {
    let executable = std::env::current_exe().expect("test executable path must resolve");
    let status = Command::new(executable)
        .args(["--exact", "crash_matrix_tests::subprocess_crash_helper", "--nocapture"])
        .env("JUDY_STORE_CRASH_POINT", point)
        .env("JUDY_STORE_CRASH_PATH", path)
        .status()
        .expect("crash helper must start");
    assert_eq!(status.code(), Some(86), "helper must stop at {point}");
}

fn injected_sqlite_full() -> StoreError {
    StoreError::Database(rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_FULL),
        Some("deterministic disk-full test probe".to_owned()),
    ))
}

fn ambiguous_publish_error() -> Result<(), StoreError> {
    Err(StoreError::Durability(AMBIGUOUS_PUBLISH_RESULT))
}
