//! Adversarial tests for durable bounded cursor ingestion.

use judy_core::{EvidenceTape, ReplayTape, RunCheckpoint};
use judy_schema::{
    EvidenceKind, NormalizedEvent, ScenarioDecision, ScenarioDispatch, ScenarioState,
};
use serde_json::json;

use crate::{
    Ledger, SourceHealth, SourceHeartbeat, SourceManifest, SourceObservation, SourceOffer,
    StoreError,
    tests::{TestDatabase, empty_checkpoint, registered_ledger, state},
};

const PROBE_STOP: &str = "injected source acknowledgement stop";

fn source_manifest(run_id: &str, item_limit: u32, byte_limit: u64) -> SourceManifest {
    SourceManifest {
        run_id: run_id.to_owned(),
        adapter_kind: "judy.fixture".to_owned(),
        protocol_version: 1,
        instance_id: "fixture-stream".to_owned(),
        generation: "generation-1".to_owned(),
        normalizer_digest: "c".repeat(64),
        event_source: "fixture".to_owned(),
        buffer_item_limit: item_limit,
        buffer_byte_limit: byte_limit,
    }
}

fn event(sequence: u64) -> NormalizedEvent {
    serde_json::from_value(json!({
        "schemaVersion": judy_schema::SCENARIO_SCHEMA_VERSION,
        "sequence": sequence,
        "logicalTime": sequence,
        "source": "fixture",
        "subject": "job/demo",
        "name": "fixture.observed",
        "data": {"value": sequence}
    }))
    .expect("source event must decode")
}

fn observation(identity: &str, ordinal: u64, event_sequence: u64) -> SourceObservation {
    SourceObservation {
        source_identity_digest: identity.to_owned(),
        ordinal,
        cursor: format!("cursor-{ordinal}"),
        event: event(event_sequence),
    }
}

fn decision(event: &NormalizedEvent) -> ScenarioDecision {
    serde_json::from_value(json!({
        "schemaVersion": judy_schema::SCENARIO_SCHEMA_VERSION,
        "eventSequence": event.sequence,
        "model": {"value": "initial"},
        "modelUpdates": [],
        "assertions": [],
        "obligations": [],
        "effects": [],
        "verdict": null
    }))
    .expect("source decision must decode")
}

fn checkpoint(run_id: &str, events: &[NormalizedEvent]) -> RunCheckpoint {
    let mut evidence = EvidenceTape::new(run_id, 256);
    let mut replay = ReplayTape::new(run_id, 128);
    for event in events {
        let decision = decision(event);
        evidence
            .append(event.logical_time, EvidenceKind::EventAccepted { event: event.clone() })
            .expect("event evidence must append");
        evidence
            .append(
                event.logical_time,
                EvidenceKind::DecisionAccepted { decision: decision.clone() },
            )
            .expect("decision evidence must append");
        replay
            .append(event.logical_time, ScenarioDispatch::Event { event: event.clone() }, decision)
            .expect("source replay must append");
    }
    RunCheckpoint::new(evidence, replay).expect("source checkpoint must validate")
}

fn scenario_state(events: &[NormalizedEvent]) -> ScenarioState {
    let mut state = state();
    state.event_count = events.len() as u64;
    state.last_sequence = events.last().map(|event| event.sequence);
    state.logical_time = events.last().map_or(0, |event| event.logical_time);
    state
}

fn setup(
    database: &TestDatabase,
    item_limit: u32,
    byte_limit: u64,
) -> (Ledger, crate::RunManifest, crate::StagedCheckpoint, String) {
    let (mut ledger, manifest) = registered_ledger(database);
    let base = ledger
        .stage_checkpoint(&empty_checkpoint(&manifest.run_id), &state())
        .expect("base checkpoint must stage");
    ledger.publish_checkpoint(&base).expect("base checkpoint must publish");
    let identity = ledger
        .register_source(&source_manifest(&manifest.run_id, item_limit, byte_limit))
        .expect("source must register");
    (ledger, manifest, base, identity)
}

fn stage_history(
    ledger: &mut Ledger,
    run_id: &str,
    history: &[NormalizedEvent],
) -> crate::StagedCheckpoint {
    ledger
        .stage_checkpoint(&checkpoint(run_id, history), &scenario_state(history))
        .expect("source reduction checkpoint must stage")
}

/// Complete the same two-event source while varying only its first opaque cursor.
fn two_event_authority(database: &TestDatabase, first_cursor: &str) -> String {
    let (mut ledger, manifest, _base, identity) = setup(database, 2, 4_096);
    let mut first = observation(&identity, 1, 1);
    first.cursor = first_cursor.to_owned();
    let second = observation(&identity, 2, 2);
    let mut history = Vec::new();
    for current in [&first, &second] {
        assert!(matches!(
            ledger
                .offer_source_observation(&manifest.run_id, current)
                .expect("source position must offer"),
            SourceOffer::Ready { .. }
        ));
        history.push(current.event.clone());
        let staged = stage_history(&mut ledger, &manifest.run_id, &history);
        ledger
            .publish_checkpoint_and_ack_source(&staged, current)
            .expect("source position must acknowledge");
    }
    ledger.finalize_source(&manifest.run_id, 2).expect("source must complete");
    ledger
        .load_source_authority_digest(&manifest.run_id)
        .expect("complete source authority must derive")
        .expect("identified source must have authority")
}

#[test]
fn source_registration_is_idempotent_and_rejects_replacement() {
    let database = TestDatabase::new("source-identity");
    let (mut ledger, manifest) = registered_ledger(&database);
    let manifest_source = source_manifest(&manifest.run_id, 2, 4_096);
    let first = ledger.register_source(&manifest_source).expect("source must register");
    let second = ledger.register_source(&manifest_source).expect("same source must be idempotent");
    assert_eq!(first, second);

    let mut replacement = manifest_source;
    replacement.generation = "generation-2".to_owned();
    assert!(matches!(
        ledger.register_source(&replacement),
        Err(StoreError::SourceIdentityConflict)
    ));
}

#[test]
fn source_identity_digest_binds_both_pressure_limits() {
    let first_database = TestDatabase::new("source-bound-identity-first");
    let (mut first, manifest) = registered_ledger(&first_database);
    let baseline = first
        .register_source(&source_manifest(&manifest.run_id, 2, 4_096))
        .expect("baseline source must register");

    let second_database = TestDatabase::new("source-bound-identity-second");
    let (mut second, second_manifest) = registered_ledger(&second_database);
    assert_eq!(manifest.run_id, second_manifest.run_id);
    let changed_items = second
        .register_source(&source_manifest(&second_manifest.run_id, 3, 4_096))
        .expect("changed item bound source must register in an isolated ledger");

    let third_database = TestDatabase::new("source-bound-identity-third");
    let (mut third, third_manifest) = registered_ledger(&third_database);
    let changed_bytes = third
        .register_source(&source_manifest(&third_manifest.run_id, 2, 8_192))
        .expect("changed byte bound source must register in an isolated ledger");

    assert_ne!(baseline, changed_items, "item bound must affect source identity");
    assert_ne!(baseline, changed_bytes, "byte bound must affect source identity");
}

#[test]
fn source_authority_digest_binds_every_cursor_in_the_complete_prefix() {
    let first_database = TestDatabase::new("source-prefix-first");
    let baseline = two_event_authority(&first_database, "cursor-1");
    let second_database = TestDatabase::new("source-prefix-second");
    let substituted = two_event_authority(&second_database, "substituted-first-cursor");

    assert_ne!(
        baseline, substituted,
        "changing an earlier cursor with the same events and final cursor must change authority"
    );
}

#[test]
fn exact_duplicate_is_suppressed_but_changed_duplicate_fails_closed() {
    let database = TestDatabase::new("source-duplicate");
    let (mut ledger, manifest, _base, identity) = setup(&database, 2, 4_096);
    let first = observation(&identity, 1, 1);
    assert_eq!(
        ledger.offer_source_observation(&manifest.run_id, &first).expect("first offer must work"),
        SourceOffer::Ready { ordinal: 1 }
    );
    let staged = stage_history(&mut ledger, &manifest.run_id, std::slice::from_ref(&first.event));
    ledger
        .publish_checkpoint_and_ack_source(&staged, &first)
        .expect("first source position must acknowledge");
    assert_eq!(
        ledger.offer_source_observation(&manifest.run_id, &first).expect("duplicate must compare"),
        SourceOffer::DuplicateAcknowledged { ordinal: 1 }
    );

    let changed = observation(&identity, 1, 2);
    assert!(matches!(
        ledger.offer_source_observation(&manifest.run_id, &changed),
        Err(StoreError::SourceObservationMismatch)
    ));
}

#[test]
fn completed_source_allows_only_exact_read_only_redelivery() {
    let database = TestDatabase::new("source-complete-redelivery");
    let (mut ledger, manifest, _base, identity) = setup(&database, 2, 4_096);
    let first = observation(&identity, 1, 1);
    ledger.offer_source_observation(&manifest.run_id, &first).expect("first offer must work");
    let staged = stage_history(&mut ledger, &manifest.run_id, std::slice::from_ref(&first.event));
    ledger
        .publish_checkpoint_and_ack_source(&staged, &first)
        .expect("first source position must acknowledge");
    ledger.finalize_source(&manifest.run_id, 1).expect("source must complete");

    assert_eq!(
        ledger
            .offer_source_observation(&manifest.run_id, &first)
            .expect("exact completed delivery must validate read-only"),
        SourceOffer::DuplicateAcknowledged { ordinal: 1 }
    );
    let mut changed = first.clone();
    changed.cursor = "substituted-cursor".to_owned();
    assert!(matches!(
        ledger.offer_source_observation(&manifest.run_id, &changed),
        Err(StoreError::SourceObservationMismatch)
    ));
    let future = observation(&identity, 2, 2);
    assert!(matches!(
        ledger.offer_source_observation(&manifest.run_id, &future),
        Err(StoreError::SourceNotActive)
    ));
}

#[test]
fn ordinary_checkpoint_publication_cannot_bypass_source_acknowledgement() {
    let database = TestDatabase::new("source-publication-bypass");
    let (mut ledger, manifest, base, identity) = setup(&database, 2, 4_096);
    let first = observation(&identity, 1, 1);
    ledger
        .offer_source_observation(&manifest.run_id, &first)
        .expect("first source delivery must enter");
    let staged = stage_history(&mut ledger, &manifest.run_id, std::slice::from_ref(&first.event));

    assert!(matches!(
        ledger.publish_checkpoint(&staged),
        Err(StoreError::SourceCheckpointRequiresAcknowledgement)
    ));
    assert_eq!(
        ledger
            .load_published_checkpoint(&manifest.run_id)
            .expect("checkpoint lookup must work")
            .expect("base must remain current")
            .checkpoint_id(),
        base.checkpoint_id()
    );
    assert_eq!(
        ledger
            .load_source_progress(&manifest.run_id)
            .expect("progress must load")
            .expect("source must exist")
            .acknowledged_ordinal(),
        0
    );
}

#[test]
fn corrupted_accepted_observation_is_rejected_before_new_delivery_enters() {
    let database = TestDatabase::new("source-prefix-corruption");
    let (mut ledger, manifest, _base, identity) = setup(&database, 2, 4_096);
    let first = observation(&identity, 1, 1);
    ledger
        .offer_source_observation(&manifest.run_id, &first)
        .expect("first source delivery must enter");
    let staged = stage_history(&mut ledger, &manifest.run_id, std::slice::from_ref(&first.event));
    ledger
        .publish_checkpoint_and_ack_source(&staged, &first)
        .expect("first source position must acknowledge");
    ledger
        .connection
        .execute(
            "UPDATE source_observations SET event_payload = ?1
             WHERE run_id = ?2 AND ordinal = 1",
            rusqlite::params![b"{}".as_slice(), manifest.run_id],
        )
        .expect("accepted observation corruption mutant must write");

    let second = observation(&identity, 2, 2);
    assert!(matches!(
        ledger.offer_source_observation(&manifest.run_id, &second),
        Err(StoreError::SourceObservationMismatch | StoreError::Encoding(_))
    ));
    let pending: i64 = ledger
        .connection
        .query_row(
            "SELECT count(*) FROM source_pending_observations WHERE run_id = ?1",
            [&manifest.run_id],
            |row| row.get(0),
        )
        .expect("pending observation count must read");
    assert_eq!(pending, 0, "corruption must be detected before accepting a tail");
}

#[test]
fn future_window_backpressures_without_blocking_the_missing_ready_position() {
    let database = TestDatabase::new("source-pressure");
    let (mut ledger, manifest, _base, identity) = setup(&database, 2, 4_096);
    let third = observation(&identity, 3, 3);
    let fourth = observation(&identity, 4, 4);
    let fifth = observation(&identity, 5, 5);
    assert!(matches!(
        ledger.offer_source_observation(&manifest.run_id, &third),
        Ok(SourceOffer::Buffered { .. })
    ));
    assert!(matches!(
        ledger.offer_source_observation(&manifest.run_id, &fourth),
        Ok(SourceOffer::Buffered { .. })
    ));
    assert!(matches!(
        ledger.offer_source_observation(&manifest.run_id, &fifth),
        Ok(SourceOffer::Backpressure { pending_items: 2, .. })
    ));

    // The missing ordinal has its own bounded ready slot. Accepting it despite
    // the full future window is what lets the reducer make forward progress.
    let first = observation(&identity, 1, 1);
    assert_eq!(
        ledger.offer_source_observation(&manifest.run_id, &first).expect("gap closer must enter"),
        SourceOffer::Ready { ordinal: 1 }
    );
}

#[test]
fn finalization_records_complete_or_an_explicit_durable_gap() {
    let complete_db = TestDatabase::new("source-complete");
    let (mut complete, manifest, _base, identity) = setup(&complete_db, 2, 4_096);
    let first = observation(&identity, 1, 1);
    complete.offer_source_observation(&manifest.run_id, &first).expect("first offer must work");
    let staged = stage_history(&mut complete, &manifest.run_id, std::slice::from_ref(&first.event));
    complete.publish_checkpoint_and_ack_source(&staged, &first).expect("first must acknowledge");
    assert_eq!(
        complete.finalize_source(&manifest.run_id, 1).expect("complete end must persist"),
        SourceHealth::Complete { final_ordinal: 1 }
    );

    let gap_db = TestDatabase::new("source-gap");
    let (mut gap, manifest, _base, identity) = setup(&gap_db, 2, 4_096);
    let third = observation(&identity, 3, 3);
    gap.offer_source_observation(&manifest.run_id, &third)
        .expect("late source position must buffer");
    let expected = SourceHealth::Gap {
        expected_ordinal: 1,
        first_buffered_ordinal: Some(3),
        declared_final_ordinal: 3,
    };
    assert_eq!(gap.finalize_source(&manifest.run_id, 3).expect("gap must persist"), expected);
    drop(gap);
    let reopened = Ledger::open(gap_db.path()).expect("gap ledger must reopen");
    assert_eq!(
        reopened
            .load_source_progress(&manifest.run_id)
            .expect("gap progress must load")
            .expect("source must exist")
            .health(),
        &expected
    );
}

#[test]
fn heartbeat_is_diagnostic_and_never_advances_the_authoritative_cursor() {
    let database = TestDatabase::new("source-heartbeat");
    let (mut ledger, manifest, _base, _identity) = setup(&database, 2, 4_096);
    let heartbeat = SourceHeartbeat {
        sequence: 1,
        observed_ordinal: 42,
        diagnostic: "collector alive".to_owned(),
    };
    ledger.record_source_heartbeat(&manifest.run_id, &heartbeat).expect("heartbeat must record");
    ledger
        .record_source_heartbeat(&manifest.run_id, &heartbeat)
        .expect("same heartbeat must be idempotent");
    assert_eq!(
        ledger.load_source_heartbeat(&manifest.run_id).expect("heartbeat must load"),
        Some(heartbeat)
    );
    assert_eq!(
        ledger
            .load_source_progress(&manifest.run_id)
            .expect("progress must load")
            .expect("source must exist")
            .acknowledged_ordinal(),
        0
    );
}

#[test]
fn acknowledgement_transaction_never_exposes_cursor_ahead_of_checkpoint() {
    let database = TestDatabase::new("source-ack-crash");
    let (mut ledger, manifest, base, identity) = setup(&database, 2, 4_096);
    let first = observation(&identity, 1, 1);
    ledger.offer_source_observation(&manifest.run_id, &first).expect("first offer must work");
    let staged = stage_history(&mut ledger, &manifest.run_id, std::slice::from_ref(&first.event));
    let result = ledger.publish_checkpoint_and_ack_source_with_probe(&staged, &first, || {
        Err(StoreError::Durability(PROBE_STOP))
    });
    assert!(matches!(result, Err(StoreError::Durability(PROBE_STOP))));
    drop(ledger);

    let mut reopened = Ledger::open(database.path()).expect("ledger must reopen after rollback");
    assert_eq!(
        reopened
            .load_published_checkpoint(&manifest.run_id)
            .expect("checkpoint lookup must work")
            .expect("base must remain published")
            .checkpoint_id(),
        base.checkpoint_id()
    );
    let progress = reopened
        .load_source_progress(&manifest.run_id)
        .expect("progress must load")
        .expect("source must exist");
    assert_eq!(progress.acknowledged_ordinal(), 0);
    assert_eq!(progress.pending_items(), 1);
    reopened
        .publish_checkpoint_and_ack_source(&staged, &first)
        .expect("same pending source position must retry");
    assert_eq!(
        reopened
            .load_source_progress(&manifest.run_id)
            .expect("progress must load")
            .expect("source must exist")
            .acknowledged_ordinal(),
        1
    );
}

#[test]
fn lost_commit_response_is_resolved_by_reopening_joint_authority() {
    let database = TestDatabase::new("source-ack-lost-response");
    let (mut ledger, manifest, _base, identity) = setup(&database, 2, 4_096);
    let first = observation(&identity, 1, 1);
    ledger.offer_source_observation(&manifest.run_id, &first).expect("first offer must work");
    let staged = stage_history(&mut ledger, &manifest.run_id, std::slice::from_ref(&first.event));
    let result =
        ledger.publish_checkpoint_and_ack_source_with_after_commit_probe(&staged, &first, || {
            Err(StoreError::Durability(PROBE_STOP))
        });
    assert!(matches!(result, Err(StoreError::Durability(PROBE_STOP))));
    drop(ledger);

    let mut reopened = Ledger::open(database.path()).expect("ledger must reopen");
    let published = reopened
        .load_published_checkpoint(&manifest.run_id)
        .expect("checkpoint lookup must work")
        .expect("child must be published");
    let progress = reopened
        .load_source_progress(&manifest.run_id)
        .expect("progress must load")
        .expect("source must exist");
    assert_eq!(published.checkpoint_id(), staged.checkpoint_id());
    assert_eq!(progress.acknowledged_ordinal(), 1);
    reopened
        .publish_checkpoint_and_ack_source(&staged, &first)
        .expect("ambiguous commit retry must be idempotent");
}

#[test]
fn generated_delays_duplicates_and_restarts_publish_one_authoritative_reduction_per_ordinal() {
    let database = TestDatabase::new("source-generated-stream");
    let (mut ledger, manifest, _base, identity) = setup(&database, 2, 8_192);
    let mut history = Vec::new();

    for ordinal in 1..=4 {
        // Deliver one position early. On the following iteration it is an
        // exact pending duplicate and becomes ready only after the prior
        // checkpoint/cursor pair commits.
        if ordinal < 4 {
            let future = observation(&identity, ordinal + 1, ordinal + 1);
            let result = ledger
                .offer_source_observation(&manifest.run_id, &future)
                .expect("early delivery must be bounded");
            assert!(matches!(result, SourceOffer::Buffered { .. }));
        }
        let current = observation(&identity, ordinal, ordinal);
        assert_eq!(
            ledger
                .offer_source_observation(&manifest.run_id, &current)
                .expect("current delivery must be ready"),
            SourceOffer::Ready { ordinal }
        );
        if ordinal > 1 {
            let prior = observation(&identity, ordinal - 1, ordinal - 1);
            assert_eq!(
                ledger
                    .offer_source_observation(&manifest.run_id, &prior)
                    .expect("old exact delivery must suppress"),
                SourceOffer::DuplicateAcknowledged { ordinal: ordinal - 1 }
            );
        }

        history.push(current.event.clone());
        let staged = stage_history(&mut ledger, &manifest.run_id, &history);
        ledger
            .publish_checkpoint_and_ack_source(&staged, &current)
            .expect("generated position must acknowledge once");

        if ordinal % 2 == 0 {
            drop(ledger);
            ledger = Ledger::open(database.path()).expect("generated stream ledger must reopen");
            let progress = ledger
                .load_source_progress(&manifest.run_id)
                .expect("generated progress must load")
                .expect("generated source must exist");
            assert_eq!(progress.acknowledged_ordinal(), ordinal);
        }
    }

    assert_eq!(
        ledger.finalize_source(&manifest.run_id, 4).expect("generated source must complete"),
        SourceHealth::Complete { final_ordinal: 4 }
    );
    let accepted: i64 = ledger
        .connection
        .query_row(
            "SELECT count(*) FROM source_observations WHERE run_id = ?1",
            [&manifest.run_id],
            |row| row.get(0),
        )
        .expect("accepted observation count must read");
    assert_eq!(accepted, 4, "duplicates must not create durable reductions");
}
