//! Composition proof for the M4.1 store and fresh-machine recovery primitives.
//!
//! This is deliberately below the CLI runner: it proves a published composite
//! checkpoint can cross a real `SQLite` reopen and reconstruct exact semantic
//! state in a newly booted Janet machine. Crash-hook runner coverage remains a
//! separate M4.1 exit requirement.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use judy_core::{EvidenceTape, ReplayTape, RunCheckpoint, derive_run_id, scenario_state_digest};
use judy_schema::{
    EvidenceKind, GenericScenario, NormalizedEvent, ScenarioDecision, ScenarioDispatch,
};
use judy_store::{Ledger, RunManifest};
use judy_vm::Machine;

const CASE_ID: &str = "recovery-components";
const SEED: &str = "seed-41";
const COUNTER_SCENARIO: &str = include_str!("../../../janet/scenarios/counter.janet");
const COUNTER_EVENTS: &str = include_str!("../../../janet/scenarios/counter.events.jsonl");
static NEXT_DATABASE: AtomicU64 = AtomicU64::new(0);

/// Temporary `SQLite` path whose sidecars are removed even after an assertion panic.
#[derive(Debug)]
struct TestDatabase(PathBuf);

impl TestDatabase {
    fn new() -> Self {
        let serial = NEXT_DATABASE.fetch_add(1, Ordering::Relaxed);
        Self(
            std::env::temp_dir()
                .join(format!("judy-recovery-components-{}-{serial}.sqlite", std::process::id())),
        )
    }
}

impl Drop for TestDatabase {
    fn drop(&mut self) {
        for path in [
            self.0.clone(),
            PathBuf::from(format!("{}-wal", self.0.display())),
            PathBuf::from(format!("{}-shm", self.0.display())),
        ] {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Record exactly the same accepted views the finite runner places in its tapes.
fn record(
    machine: &mut Machine,
    evidence: &mut EvidenceTape,
    replay: &mut ReplayTape,
    logical_time: u64,
    dispatch: ScenarioDispatch,
) {
    let input = serde_json::to_value(&dispatch).expect("typed dispatch must encode");
    let decision: ScenarioDecision =
        serde_json::from_value(machine.dispatch(&input).expect("counter dispatch must evaluate"))
            .expect("Janet decision must match the typed schema");
    if let ScenarioDispatch::Event { event } = &dispatch {
        evidence
            .append(logical_time, EvidenceKind::EventAccepted { event: event.clone() })
            .expect("event evidence must append");
    }
    evidence
        .append(logical_time, EvidenceKind::DecisionAccepted { decision: decision.clone() })
        .expect("decision evidence must append");
    if let Some(verdict) = decision.verdict.clone() {
        evidence
            .append(logical_time, EvidenceKind::VerdictRendered { verdict })
            .expect("verdict evidence must append");
    }
    replay.append(logical_time, dispatch, decision).expect("replay pair must append");
}

#[test]
fn published_composite_checkpoint_restores_exact_state_in_a_fresh_machine() {
    let database = TestDatabase::new();
    let mut live = Machine::boot().expect("live machine must boot");
    let runtime_digest = live.identity().digest();
    let baseline_digest = live.baseline_digest().to_owned();
    let scenario: GenericScenario = serde_json::from_value(
        live.compile_scenario(COUNTER_SCENARIO).expect("counter scenario must compile"),
    )
    .expect("compiled scenario must match the typed schema");
    scenario.validate().expect("counter scenario must validate");
    let run_id = derive_run_id(&scenario, CASE_ID, SEED, &runtime_digest, &baseline_digest)
        .expect("run identity must derive");

    live.start_case(CASE_ID, SEED).expect("live case must start");
    let mut evidence = EvidenceTape::new(&run_id, 8);
    let mut replay = ReplayTape::new(&run_id, 4);
    record(
        &mut live,
        &mut evidence,
        &mut replay,
        0,
        ScenarioDispatch::Init { scenario: Box::new(scenario.clone()) },
    );
    for event in COUNTER_EVENTS.lines().take(2) {
        let event: NormalizedEvent =
            serde_json::from_str(event).expect("counter event must decode");
        let logical_time = event.logical_time;
        record(
            &mut live,
            &mut evidence,
            &mut replay,
            logical_time,
            ScenarioDispatch::Event { event },
        );
    }
    let expected_state =
        live.scenario_state(&scenario, CASE_ID, SEED).expect("live state must validate");
    assert_eq!(expected_state.event_count, 2);
    assert_eq!(expected_state.effect_count, 1, "proposal count is recovery state");
    let checkpoint =
        RunCheckpoint::new(evidence, replay).expect("paired tapes must form a checkpoint");

    let manifest = RunManifest {
        run_id: run_id.clone(),
        scenario,
        case_id: CASE_ID.to_owned(),
        seed: SEED.to_owned(),
        runtime_identity_digest: runtime_digest.clone(),
        baseline_digest: baseline_digest.clone(),
    };
    let mut ledger = Ledger::open(&database.0).expect("ledger must open");
    ledger.register_run(&manifest).expect("run must register");
    let staged = ledger
        .stage_checkpoint(&checkpoint, &expected_state)
        .expect("composite checkpoint must stage");
    assert!(
        ledger
            .load_published_checkpoint(&run_id)
            .expect("unpublished lookup must succeed")
            .is_none(),
        "a durable staged row has no recovery authority"
    );
    ledger.publish_checkpoint(&staged).expect("checkpoint must publish");
    drop(ledger);
    drop(live);

    // Reopen both authorities rather than retaining a SQLite connection or Janet
    // heap from the uninterrupted path.
    let reopened = Ledger::open(&database.0).expect("ledger must reopen");
    let published = reopened
        .load_published_checkpoint(&run_id)
        .expect("published checkpoint must validate")
        .expect("published checkpoint must exist");
    assert_eq!(published.checkpoint_id(), staged.checkpoint_id());
    assert_eq!(published.state(), &expected_state);
    assert_eq!(
        published.state_digest(),
        scenario_state_digest(&expected_state).expect("state digest must derive")
    );

    let mut recovered = Machine::boot().expect("fresh recovery machine must boot");
    assert_eq!(recovered.identity().digest(), runtime_digest);
    assert_eq!(recovered.baseline_digest(), baseline_digest);
    let restored = recovered
        .restore_acknowledged_prefix(
            CASE_ID,
            SEED,
            published.checkpoint().replay().records(),
            published.state(),
        )
        .expect("fresh machine must reconstruct the acknowledged prefix exactly");
    assert_eq!(restored, expected_state);
}
