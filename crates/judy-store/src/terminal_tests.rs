//! Terminal-proof transaction, integrity, and process-boundary regressions.

use std::{path::Path, process::Command};

use judy_core::RunCheckpoint;
use judy_schema::{EvidenceKind, ScenarioDecision, ScenarioDispatch, ScenarioState};
use serde_json::json;

use crate::{Ledger, StoreError, tests::*};

const P03_STOP: &str = "injected P03 stop before terminal proof commit";
const LOST_TERMINAL_ACK: &str = "injected lost terminal proof commit acknowledgement";

#[test]
fn terminal_proof_round_trip_is_derived_from_the_current_checkpoint() {
    let database = TestDatabase::new("terminal-round-trip");
    let (mut ledger, manifest, checkpoint_id) = published_terminal(&database);

    let published = ledger
        .publish_terminal_proof(&manifest.run_id, &checkpoint_id)
        .expect("terminal proof must publish");
    assert_eq!(published.run_id(), manifest.run_id);
    assert_eq!(published.checkpoint_id(), checkpoint_id);
    assert!(published.outcome().passed());
    assert_eq!(published.proof_id().len(), 64);
    drop(ledger);

    let reopened = Ledger::open(database.path()).expect("ledger must reopen");
    assert_eq!(
        reopened
            .load_terminal_proof(&manifest.run_id)
            .expect("terminal proof must validate")
            .expect("terminal proof must exist"),
        published
    );
}

#[test]
fn terminal_proof_rejects_resumable_noncurrent_and_cross_run_checkpoints() {
    let database = TestDatabase::new("terminal-invalid-targets");
    let (mut ledger, manifest) = registered_ledger(&database);
    let resumable = ledger
        .stage_checkpoint(&advanced_checkpoint(&manifest.run_id, "resumable"), &state())
        .expect("resumable checkpoint must stage");
    ledger.publish_checkpoint(&resumable).expect("resumable checkpoint must publish");
    assert!(matches!(
        ledger.publish_terminal_proof(&manifest.run_id, resumable.checkpoint_id()),
        Err(StoreError::InvalidTerminalProof("terminal scenario state is not finalized"))
    ));

    let (terminal, terminal_state) = terminal_checkpoint(&manifest.run_id);
    let staged =
        ledger.stage_checkpoint(&terminal, &terminal_state).expect("terminal child must stage");
    assert!(matches!(
        ledger.publish_terminal_proof(&manifest.run_id, staged.checkpoint_id()),
        Err(StoreError::InvalidTerminalProof("terminal checkpoint is not the current publication"))
    ));
    assert!(matches!(
        ledger.publish_terminal_proof(&"f".repeat(64), staged.checkpoint_id()),
        Err(StoreError::InvalidTerminalProof("terminal checkpoint is not the current publication"))
    ));
}

#[test]
fn terminal_proof_p03_and_lost_ack_expose_only_absent_or_complete_rows() {
    let database = TestDatabase::new("terminal-transaction");
    let (mut ledger, manifest, checkpoint_id) = published_terminal(&database);

    let result = ledger.publish_terminal_proof_with_probe(&manifest.run_id, &checkpoint_id, || {
        Err(StoreError::Durability(P03_STOP))
    });
    assert!(matches!(result, Err(StoreError::Durability(P03_STOP))));
    drop(ledger);
    let mut reopened = Ledger::open(database.path()).expect("ledger must reopen after rollback");
    assert!(reopened.load_terminal_proof(&manifest.run_id).expect("absence must load").is_none());

    let result = reopened.publish_terminal_proof_with_after_commit_probe(
        &manifest.run_id,
        &checkpoint_id,
        || Err(StoreError::Durability(LOST_TERMINAL_ACK)),
    );
    assert!(matches!(result, Err(StoreError::Durability(LOST_TERMINAL_ACK))));
    drop(reopened);
    let reopened = Ledger::open(database.path()).expect("ledger must reopen after commit");
    assert!(
        reopened
            .load_terminal_proof(&manifest.run_id)
            .expect("committed proof must validate")
            .is_some()
    );
}

#[test]
fn terminal_proof_is_idempotent_and_freezes_checkpoint_authority() {
    let database = TestDatabase::new("terminal-freeze");
    let (mut ledger, manifest) = registered_ledger(&database);
    let base = ledger
        .stage_checkpoint(&advanced_checkpoint(&manifest.run_id, "base"), &state())
        .expect("base must stage");
    ledger.publish_checkpoint(&base).expect("base must publish");
    let (terminal, terminal_state) = terminal_checkpoint(&manifest.run_id);
    let terminal = ledger
        .stage_checkpoint(&terminal, &terminal_state)
        .expect("terminal checkpoint must stage");
    let stale_sibling = ledger
        .stage_checkpoint(&continued_checkpoint(&manifest.run_id), &terminal_state)
        .expect("sibling must stage before terminal publication");
    ledger.publish_checkpoint(&terminal).expect("terminal checkpoint must publish");

    let first = ledger
        .publish_terminal_proof(&manifest.run_id, terminal.checkpoint_id())
        .expect("terminal proof must publish");
    let second = ledger
        .publish_terminal_proof(&manifest.run_id, terminal.checkpoint_id())
        .expect("identical proof retry must be idempotent");
    assert_eq!(second, first);
    assert!(matches!(ledger.publish_checkpoint(&stale_sibling), Err(StoreError::RunTerminal)));
}

#[test]
fn terminal_proof_rejects_every_rewritten_bound_fact() {
    for (label, assignment) in [
        ("checkpoint", "checkpoint_id = lower(hex(randomblob(32)))"),
        ("format", "format_version = 2"),
        ("evidence-cursor", "evidence_cursor = evidence_cursor + 1"),
        ("evidence-head", "evidence_head = printf('%064d', 0)"),
        ("replay-cursor", "replay_cursor = replay_cursor + 1"),
        ("replay-head", "replay_head = printf('%064d', 0)"),
        ("state", "state_digest = printf('%064d', 0)"),
        ("source-authority", "source_authority_digest = printf('%064d', 0)"),
        ("proof", "proof_id = printf('%064d', 0)"),
        ("verified", "replay_verified = 0"),
        ("outcome", "outcome = 'criteriaNonGreen'"),
    ] {
        let database = TestDatabase::new(label);
        let (mut ledger, manifest, checkpoint_id) = published_terminal(&database);
        ledger
            .publish_terminal_proof(&manifest.run_id, &checkpoint_id)
            .expect("terminal proof must publish before mutation");
        ledger
            .connection
            .pragma_update(None, "foreign_keys", false)
            .expect("test must disable foreign keys");
        ledger
            .connection
            .pragma_update(None, "ignore_check_constraints", true)
            .expect("test must disable check constraints");
        ledger
            .connection
            .execute(
                &format!("UPDATE terminal_proofs SET {assignment} WHERE run_id = ?1"),
                [&manifest.run_id],
            )
            .expect("controlled terminal row mutation must apply");
        assert!(
            ledger.load_terminal_proof(&manifest.run_id).is_err(),
            "rewritten {label} must fail closed"
        );
    }
}

#[test]
fn terminal_proof_p03_process_stop_rolls_back_and_p04_commit_survives() {
    let database = TestDatabase::new("terminal-process");
    let (ledger, manifest, checkpoint_id) = published_terminal(&database);
    drop(ledger);

    run_terminal_helper(database.path(), &manifest.run_id, &checkpoint_id, "before-commit");
    let reopened = Ledger::open(database.path()).expect("ledger must reopen after P03");
    assert!(
        reopened.load_terminal_proof(&manifest.run_id).expect("P03 absence must load").is_none()
    );
    drop(reopened);

    run_terminal_helper(database.path(), &manifest.run_id, &checkpoint_id, "after-commit");
    let reopened = Ledger::open(database.path()).expect("ledger must reopen after P04 commit");
    assert!(
        reopened.load_terminal_proof(&manifest.run_id).expect("P04 proof must validate").is_some()
    );
}

/// Private child selected through the test harness's exact-name filter.
#[test]
fn terminal_proof_process_helper() {
    let Ok(point) = std::env::var("JUDY_TERMINAL_CRASH_POINT") else {
        return;
    };
    let path = std::env::var("JUDY_TERMINAL_CRASH_PATH").expect("helper path must exist");
    let run_id = std::env::var("JUDY_TERMINAL_RUN_ID").expect("helper run must exist");
    let checkpoint_id =
        std::env::var("JUDY_TERMINAL_CHECKPOINT_ID").expect("helper checkpoint must exist");
    let mut ledger = Ledger::open(path).expect("helper ledger must open");
    match point.as_str() {
        "before-commit" => {
            let _ = ledger.publish_terminal_proof_with_probe(&run_id, &checkpoint_id, || {
                std::process::exit(86)
            });
        }
        "after-commit" => {
            let _ = ledger.publish_terminal_proof_with_after_commit_probe(
                &run_id,
                &checkpoint_id,
                || std::process::exit(86),
            );
        }
        _ => panic!("unknown terminal crash point {point}"),
    }
    panic!("terminal crash helper unexpectedly returned");
}

fn published_terminal(database: &TestDatabase) -> (Ledger, crate::RunManifest, String) {
    let (mut ledger, manifest) = registered_ledger(database);
    let (checkpoint, state) = terminal_checkpoint(&manifest.run_id);
    let staged =
        ledger.stage_checkpoint(&checkpoint, &state).expect("terminal checkpoint must stage");
    ledger.publish_checkpoint(&staged).expect("terminal checkpoint must publish");
    let checkpoint_id = staged.checkpoint_id().to_owned();
    (ledger, manifest, checkpoint_id)
}

fn terminal_checkpoint(run_id: &str) -> (RunCheckpoint, ScenarioState) {
    let resumable = advanced_checkpoint(run_id, "terminal");
    let mut evidence = resumable.evidence().clone();
    let mut replay = resumable.replay().clone();
    let decision = terminal_decision();
    let dispatch = ScenarioDispatch::Finalize { logical_time: 0 };
    evidence
        .append(0, EvidenceKind::DecisionAccepted { decision: decision.clone() })
        .expect("terminal evidence must append");
    evidence
        .append(
            0,
            EvidenceKind::VerdictRendered {
                verdict: decision.verdict.clone().expect("terminal decision must have verdict"),
            },
        )
        .expect("terminal verdict evidence must append");
    replay.append(0, dispatch, decision).expect("terminal replay must append");
    let mut terminal_state = state();
    terminal_state.finalized = true;
    (
        RunCheckpoint::new(evidence, replay).expect("terminal checkpoint must validate"),
        terminal_state,
    )
}

fn continued_checkpoint(run_id: &str) -> RunCheckpoint {
    let (terminal, _) = terminal_checkpoint(run_id);
    let mut evidence = terminal.evidence().clone();
    let mut replay = terminal.replay().clone();
    let decision = terminal_decision();
    evidence
        .append(0, EvidenceKind::DecisionAccepted { decision: decision.clone() })
        .expect("continued evidence must append");
    evidence
        .append(
            0,
            EvidenceKind::VerdictRendered {
                verdict: decision.verdict.clone().expect("continued decision must have verdict"),
            },
        )
        .expect("continued verdict evidence must append");
    replay
        .append(0, ScenarioDispatch::Finalize { logical_time: 0 }, decision)
        .expect("continued replay must append");
    RunCheckpoint::new(evidence, replay).expect("continued checkpoint must validate")
}

fn terminal_decision() -> ScenarioDecision {
    serde_json::from_value(json!({
        "schemaVersion": 1,
        "eventSequence": null,
        "model": {"value": "initial"},
        "modelUpdates": [],
        "assertions": [],
        "obligations": [],
        "effects": [],
        "verdict": {"status": "pass", "reason": "terminal store fixture passed"}
    }))
    .expect("terminal decision must decode")
}

fn run_terminal_helper(path: &Path, run_id: &str, checkpoint_id: &str, point: &str) {
    let executable = std::env::current_exe().expect("test executable must resolve");
    let status = Command::new(executable)
        .args(["--exact", "terminal_tests::terminal_proof_process_helper", "--nocapture"])
        .env("JUDY_TERMINAL_CRASH_POINT", point)
        .env("JUDY_TERMINAL_CRASH_PATH", path)
        .env("JUDY_TERMINAL_RUN_ID", run_id)
        .env("JUDY_TERMINAL_CHECKPOINT_ID", checkpoint_id)
        .status()
        .expect("terminal crash helper must start");
    assert_eq!(status.code(), Some(86), "terminal helper must stop at {point}");
}
