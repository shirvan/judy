//! Human-oriented proof story for Judy's durable identified-source ingestion.
//!
//! This is intentionally an executable example, not a second test harness. It
//! uses only `judy-store`'s public boundary and translates the important facts
//! into the questions a human reviewer is likely to ask.

use std::{collections::BTreeMap, error::Error, io, path::PathBuf};

use judy_core::{EvidenceTape, ReplayTape, RunCheckpoint, derive_run_id};
use judy_schema::{
    EvidenceKind, GenericScenario, NormalizedEvent, SCENARIO_SCHEMA_VERSION, ScenarioDecision,
    ScenarioDispatch, ScenarioState,
};
use judy_store::{
    Ledger, RunManifest, SourceHealth, SourceManifest, SourceObservation, SourceOffer,
};
use serde_json::json;

type ExampleResult<T> = Result<T, Box<dyn Error>>;

// Keeping the six claims in one linear function lets a reader follow the same
// story in source and terminal output. Fixture construction lives below it.
#[allow(clippy::too_many_lines)]
fn main() -> ExampleResult<()> {
    let database = TemporaryDatabase::new();
    let scenario = scenario();
    let manifest = run_manifest(scenario)?;
    let mut ledger = Ledger::open(&database.path)?;
    ledger.register_run(&manifest)?;

    // Publication starts with an explicit empty checkpoint. Source-backed
    // event checkpoints are not allowed to bypass the joint acknowledgement.
    let base = ledger.stage_checkpoint(&checkpoint(&manifest.run_id, &[])?, &state(&[]))?;
    ledger.publish_checkpoint(&base)?;
    let source_identity = ledger.register_source(&source_manifest(&manifest.run_id))?;

    let observations = (1..=5)
        .map(|ordinal| observation(&source_identity, ordinal))
        .collect::<ExampleResult<Vec<_>>>()?;

    println!("JUDY M4.2 — durable ingestion proof\n");
    println!("What this example tests");
    println!("  Delivery order:  3 -> 4 -> 5 (pressure) -> 1 -> 2");
    println!("  Authority order: 1 -> 2 -> RESTART -> 3 -> 4 -> COMPLETE");
    println!("  Buffer policy:   at most 2 future observations\n");

    let third_offer = ledger.offer_source_observation(&manifest.run_id, &observations[2])?;
    let fourth_offer = ledger.offer_source_observation(&manifest.run_id, &observations[3])?;
    ensure(matches!(third_offer, SourceOffer::Buffered { .. }), "ordinal 3 was not buffered")?;
    ensure(matches!(fourth_offer, SourceOffer::Buffered { .. }), "ordinal 4 was not buffered")?;
    let gap_progress = required_progress(&ledger, &manifest.run_id)?;
    ensure(gap_progress.acknowledged_ordinal() == 0, "a future delivery advanced authority")?;
    ensure(gap_progress.pending_items() == 2, "future observations were not retained")?;
    ensure(
        ledger.next_ready_source_observation(&manifest.run_id)?.is_none(),
        "Judy dispatched through a missing authority position",
    )?;
    pass(
        "OUT-OF-ORDER + GAP VISIBILITY",
        "ordinals 3 and 4 are durable, but ordinal 1 is visibly missing and nothing is ready",
    );

    let pressure = ledger.offer_source_observation(&manifest.run_id, &observations[4])?;
    ensure(
        matches!(pressure, SourceOffer::Backpressure { pending_items: 2, .. }),
        "the third future observation did not meet backpressure",
    )?;
    ensure(
        required_progress(&ledger, &manifest.run_id)?.pending_items() == 2,
        "pressure mutated the buffer",
    )?;
    pass(
        "BOUNDED BACKPRESSURE",
        "ordinal 5 was refused without displacing buffered ordinals 3 and 4",
    );

    let first_offer = ledger.offer_source_observation(&manifest.run_id, &observations[0])?;
    ensure(first_offer == SourceOffer::Ready { ordinal: 1 }, "the gap closer was not ready")?;
    let first = ledger
        .next_ready_source_observation(&manifest.run_id)?
        .ok_or_else(|| example_error("ordinal 1 disappeared before reduction"))?;
    let mut history = vec![first.event.clone()];
    let first_checkpoint =
        ledger.stage_checkpoint(&checkpoint(&manifest.run_id, &history)?, &state(&history))?;
    let first_ack = ledger.publish_checkpoint_and_ack_source(&first_checkpoint, &first)?;

    // Reading both public authorities after the call demonstrates the durable
    // postcondition: the published reduction and resume cursor name one commit.
    let published = ledger
        .load_published_checkpoint(&manifest.run_id)?
        .ok_or_else(|| example_error("the acknowledged checkpoint was not published"))?;
    let after_first = required_progress(&ledger, &manifest.run_id)?;
    ensure(
        published.checkpoint_id() == first_ack.checkpoint_id()
            && after_first.acknowledged_ordinal() == 1
            && after_first.acknowledged_cursor() == Some("cursor-1"),
        "checkpoint publication and source cursor disagree",
    )?;
    pass(
        "ATOMIC CHECKPOINT + SOURCE ACKNOWLEDGEMENT",
        "checkpoint publication and resume cursor both name ordinal 1",
    );

    let duplicate = ledger.offer_source_observation(&manifest.run_id, &observations[0])?;
    ensure(
        duplicate == SourceOffer::DuplicateAcknowledged { ordinal: 1 },
        "the exact acknowledged redelivery was not suppressed",
    )?;
    ensure(
        required_progress(&ledger, &manifest.run_id)?.acknowledged_ordinal() == 1
            && ledger
                .load_published_checkpoint(&manifest.run_id)?
                .is_some_and(|checkpoint| checkpoint.checkpoint_id() == first_ack.checkpoint_id()),
        "duplicate advanced the cursor or published a second reduction",
    )?;
    pass(
        "EXACT DUPLICATE SUPPRESSION",
        "redelivering ordinal 1 produced no second authority advance",
    );

    let second_offer = ledger.offer_source_observation(&manifest.run_id, &observations[1])?;
    ensure(second_offer == SourceOffer::Ready { ordinal: 2 }, "ordinal 2 did not close the gap")?;
    let second = ledger
        .next_ready_source_observation(&manifest.run_id)?
        .ok_or_else(|| example_error("ordinal 2 disappeared before reduction"))?;
    history.push(second.event.clone());
    acknowledge(&mut ledger, &manifest.run_id, &history, &second)?;

    // Dropping the only connection is the actual process-boundary analogue.
    // No in-memory queue or cursor is available to help the reopened ledger.
    drop(ledger);
    let mut ledger = Ledger::open(&database.path)?;
    let resumed = required_progress(&ledger, &manifest.run_id)?;
    ensure(
        resumed.acknowledged_ordinal() == 2
            && resumed.acknowledged_cursor() == Some("cursor-2")
            && resumed.pending_items() == 2,
        "restart did not recover the acknowledged cursor and buffered suffix",
    )?;
    ensure(
        ledger.next_ready_source_observation(&manifest.run_id)?.as_ref().map(|item| item.ordinal)
            == Some(3),
        "restart did not resume at the next authority position",
    )?;
    pass(
        "RESTART + RESUME",
        "a fresh ledger recovered cursor 2 and continued with buffered ordinal 3",
    );

    for ordinal in 3..=4 {
        let ready = ledger
            .next_ready_source_observation(&manifest.run_id)?
            .ok_or_else(|| example_error(format!("ordinal {ordinal} was not ready")))?;
        ensure(ready.ordinal == ordinal, "buffered observations resumed out of authority order")?;
        history.push(ready.event.clone());
        acknowledge(&mut ledger, &manifest.run_id, &history, &ready)?;
    }
    let health = ledger.finalize_source(&manifest.run_id, 4)?;
    ensure(
        health == SourceHealth::Complete { final_ordinal: 4 },
        "gap-free source did not complete",
    )?;
    let final_progress = required_progress(&ledger, &manifest.run_id)?;
    ensure(
        final_progress.acknowledged_ordinal() == 4
            && final_progress.pending_items() == 0
            && final_progress.health() == &SourceHealth::Complete { final_ordinal: 4 },
        "final source authority is not complete and gap-free",
    )?;
    pass(
        "ORDERED SOURCE COMPLETION",
        "exactly ordinals 1 through 4 were acknowledged; the buffer is empty and the end marker agrees",
    );

    println!("\nPASS — all 6 durable-ingestion claims were checked through Judy's public API");
    println!("Proof boundary");
    println!("  Proves: ordering, visible gaps, duplicate suppression, bounded pressure,");
    println!("          joint durable authority, restart/resume, and explicit source completion.");
    println!("  Does not prove: physical disk/power behavior or any external AWS source.");
    Ok(())
}

fn acknowledge(
    ledger: &mut Ledger,
    run_id: &str,
    history: &[NormalizedEvent],
    observation: &SourceObservation,
) -> ExampleResult<()> {
    let staged = ledger.stage_checkpoint(&checkpoint(run_id, history)?, &state(history))?;
    ledger.publish_checkpoint_and_ack_source(&staged, observation)?;
    Ok(())
}

fn required_progress(ledger: &Ledger, run_id: &str) -> ExampleResult<judy_store::SourceProgress> {
    ledger
        .load_source_progress(run_id)?
        .ok_or_else(|| example_error("registered source progress was absent"))
}

fn pass(claim: &str, explanation: &str) {
    println!("PASS  {claim}");
    println!("      {explanation}");
}

fn ensure(condition: bool, message: impl Into<String>) -> ExampleResult<()> {
    if condition { Ok(()) } else { Err(example_error(message)) }
}

fn example_error(message: impl Into<String>) -> Box<dyn Error> {
    Box::new(io::Error::other(message.into()))
}

fn source_manifest(run_id: &str) -> SourceManifest {
    SourceManifest {
        run_id: run_id.to_owned(),
        adapter_kind: "judy.example".to_owned(),
        protocol_version: 1,
        instance_id: "m4-ingestion-stream".to_owned(),
        generation: "generation-1".to_owned(),
        normalizer_digest: "c".repeat(64),
        event_source: "fixture".to_owned(),
        buffer_item_limit: 2,
        buffer_byte_limit: 8_192,
    }
}

fn observation(identity: &str, ordinal: u64) -> ExampleResult<SourceObservation> {
    let event = serde_json::from_value(json!({
        "schemaVersion": SCENARIO_SCHEMA_VERSION,
        "sequence": ordinal,
        "logicalTime": ordinal,
        "source": "fixture",
        "subject": "job/demo",
        "name": "fixture.observed",
        "data": {"value": ordinal}
    }))?;
    Ok(SourceObservation {
        source_identity_digest: identity.to_owned(),
        ordinal,
        cursor: format!("cursor-{ordinal}"),
        event,
    })
}

fn decision(event: &NormalizedEvent) -> ExampleResult<ScenarioDecision> {
    Ok(serde_json::from_value(json!({
        "schemaVersion": SCENARIO_SCHEMA_VERSION,
        "eventSequence": event.sequence,
        "model": {"value": "initial"},
        "modelUpdates": [],
        "assertions": [],
        "obligations": [],
        "effects": [],
        "verdict": null
    }))?)
}

fn checkpoint(run_id: &str, events: &[NormalizedEvent]) -> ExampleResult<RunCheckpoint> {
    let mut evidence = EvidenceTape::new(run_id, 32);
    let mut replay = ReplayTape::new(run_id, 16);
    for event in events {
        let decision = decision(event)?;
        evidence
            .append(event.logical_time, EvidenceKind::EventAccepted { event: event.clone() })?;
        evidence.append(
            event.logical_time,
            EvidenceKind::DecisionAccepted { decision: decision.clone() },
        )?;
        replay.append(
            event.logical_time,
            ScenarioDispatch::Event { event: event.clone() },
            decision,
        )?;
    }
    Ok(RunCheckpoint::new(evidence, replay)?)
}

fn state(events: &[NormalizedEvent]) -> ScenarioState {
    ScenarioState {
        schema_version: SCENARIO_SCHEMA_VERSION,
        case_id: "m4-ingestion".to_owned(),
        seed: "0".to_owned(),
        scenario_id: "m4-ingestion".to_owned(),
        model: json!({"value": "initial"}),
        last_sequence: events.last().map(|event| event.sequence),
        logical_time: events.last().map_or(0, |event| event.logical_time),
        watermark_time: None,
        finalized: false,
        fault_occurrences: BTreeMap::default(),
        invariant_failures: BTreeMap::default(),
        temporal_states: BTreeMap::default(),
        event_count: events.len() as u64,
        effect_count: 0,
    }
}

fn scenario() -> GenericScenario {
    serde_json::from_value(json!({
        "schemaVersion": SCENARIO_SCHEMA_VERSION,
        "id": "m4-ingestion",
        "presentation": {
            "title": "Durable ingestion example",
            "purpose": "Explain source ordering and durability through one bounded story.",
            "given": ["One identified source with a two-item future window."],
            "when": ["Observations arrive out of order and Judy restarts."],
            "limitations": ["No external AWS source is contacted."]
        },
        "budgets": {
            "maxEvents": 8,
            "maxTransitions": 1,
            "maxActionsPerTransition": 1,
            "maxInvariants": 1,
            "maxTemporalClaims": 1,
            "maxFaults": 1,
            "maxEffects": 1,
            "maxModelNodes": 16,
            "maxLogicalTime": 16
        },
        "initialModel": {"value": "initial"},
        "transitions": [],
        "invariants": [],
        "temporalClaims": [],
        "completion": {
            "id": "complete",
            "message": "the reference value remains present",
            "predicate": {"op": "exists", "value": {"kind": "model", "path": ["value"]}}
        },
        "faults": []
    }))
    .expect("static example scenario must be valid")
}

fn run_manifest(scenario: GenericScenario) -> ExampleResult<RunManifest> {
    let runtime_identity_digest = "a".repeat(64);
    let baseline_digest = "b".repeat(64);
    let run_id =
        derive_run_id(&scenario, "m4-ingestion", "0", &runtime_identity_digest, &baseline_digest)?;
    Ok(RunManifest {
        run_id,
        scenario,
        case_id: "m4-ingestion".to_owned(),
        seed: "0".to_owned(),
        runtime_identity_digest,
        baseline_digest,
    })
}

/// Unique scratch storage makes repeated manual runs independent while still
/// allowing this process to close and reopen the same durable ledger.
struct TemporaryDatabase {
    path: PathBuf,
}

impl TemporaryDatabase {
    fn new() -> Self {
        Self {
            path: std::env::temp_dir()
                .join(format!("judy-m4-ingestion-example-{}.sqlite", std::process::id())),
        }
    }
}

impl Drop for TemporaryDatabase {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", self.path.display()));
        }
    }
}
