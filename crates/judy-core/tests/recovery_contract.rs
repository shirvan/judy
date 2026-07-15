//! Recovery-focused integration tests over Judy core's public tape boundary.
//!
//! These tests do not claim durable runner recovery. They pin the fail-closed
//! behavior a durable store must preserve when loading one paired checkpoint.

use judy_core::{CoreError, EvidenceTape, ReplayTape, RunCheckpoint};
use judy_schema::{EvidenceKind, NormalizedEvent, ScenarioDecision, ScenarioDispatch};
use serde_json::{Value, json};

fn event() -> NormalizedEvent {
    NormalizedEvent {
        schema_version: 1,
        sequence: 1,
        logical_time: 4,
        source: "recovery-test".to_owned(),
        subject: "job/example".to_owned(),
        name: "job.observed".to_owned(),
        phase: None,
        attempt: None,
        data: [("value".to_owned(), json!(1))].into(),
    }
}

fn decision(verdict: &Value) -> ScenarioDecision {
    serde_json::from_value(json!({
        "schemaVersion": 1,
        "eventSequence": 1,
        "model": {"value": 1},
        "modelUpdates": [],
        "assertions": [],
        "obligations": [],
        "effects": [],
        "verdict": verdict
    }))
    .expect("decision fixture must decode")
}

fn complete_tapes(decision: &ScenarioDecision) -> (EvidenceTape, ReplayTape) {
    let event = event();
    let dispatch = ScenarioDispatch::Event { event: event.clone() };
    let mut evidence = EvidenceTape::new("recovery-run", 4);
    evidence.append(4, EvidenceKind::EventAccepted { event }).expect("event evidence must append");
    evidence
        .append(4, EvidenceKind::DecisionAccepted { decision: decision.clone() })
        .expect("decision evidence must append");
    if let Some(verdict) = decision.verdict.clone() {
        evidence
            .append(4, EvidenceKind::VerdictRendered { verdict })
            .expect("verdict evidence must append");
    }
    let mut replay = ReplayTape::new("recovery-run", 2);
    replay.append(4, dispatch, decision.clone()).expect("replay pair must append");
    (evidence, replay)
}

#[test]
fn a_paired_checkpoint_round_trip_preserves_both_external_anchors() {
    let (evidence, replay) = complete_tapes(&decision(&Value::Null));
    let evidence_head = evidence.head_hash().to_owned();
    let replay_head = replay.head_hash().to_owned();
    let checkpoint =
        RunCheckpoint::new(evidence, replay).expect("complete paired tapes must checkpoint");

    let bytes = serde_json::to_vec(&checkpoint).expect("checkpoint must encode");
    let decoded: RunCheckpoint =
        serde_json::from_slice(&bytes).expect("checkpoint shape must decode");
    let revalidated = RunCheckpoint::new(decoded.evidence().clone(), decoded.replay().clone())
        .expect("durable load must reconstruct through the validating constructor");

    revalidated
        .evidence()
        .validate_anchored(&evidence_head)
        .expect("evidence anchor must survive round trip");
    revalidated
        .replay()
        .validate_anchored(&replay_head)
        .expect("replay anchor must survive round trip");
    assert_eq!(revalidated, checkpoint);
}

#[test]
fn separately_persisted_tape_prefixes_are_rejected_at_every_group_boundary() {
    let verdict = json!({"status": "pass", "reason": "fixture complete"});
    let decision = decision(&verdict);
    let event = event();
    let dispatch = ScenarioDispatch::Event { event: event.clone() };

    // Crash after event evidence, before decision evidence and replay append.
    let mut evidence_after_event = EvidenceTape::new("recovery-run", 4);
    evidence_after_event
        .append(4, EvidenceKind::EventAccepted { event: event.clone() })
        .expect("event evidence must append");
    assert!(matches!(
        RunCheckpoint::new(evidence_after_event, ReplayTape::new("recovery-run", 2)),
        Err(CoreError::InvalidCheckpoint("evidence/replay event mismatch"))
    ));

    // Crash after decision evidence, before verdict evidence and replay append.
    let mut evidence_after_decision = EvidenceTape::new("recovery-run", 4);
    evidence_after_decision
        .append(4, EvidenceKind::EventAccepted { event: event.clone() })
        .expect("event evidence must append");
    evidence_after_decision
        .append(4, EvidenceKind::DecisionAccepted { decision: decision.clone() })
        .expect("decision evidence must append");
    assert!(matches!(
        RunCheckpoint::new(evidence_after_decision, ReplayTape::new("recovery-run", 2)),
        Err(CoreError::InvalidCheckpoint("evidence/replay decision mismatch"))
    ));

    // The inverse split is also invalid: replay is durable but verdict evidence
    // is missing. This catches a future implementation that publishes the two
    // views independently in the opposite order.
    let mut evidence_without_verdict = EvidenceTape::new("recovery-run", 4);
    evidence_without_verdict
        .append(4, EvidenceKind::EventAccepted { event })
        .expect("event evidence must append");
    evidence_without_verdict
        .append(4, EvidenceKind::DecisionAccepted { decision: decision.clone() })
        .expect("decision evidence must append");
    let mut complete_replay = ReplayTape::new("recovery-run", 2);
    complete_replay.append(4, dispatch, decision).expect("replay pair must append");
    assert!(matches!(
        RunCheckpoint::new(evidence_without_verdict, complete_replay),
        Err(CoreError::InvalidCheckpoint("evidence/replay verdict mismatch"))
    ));
}

#[test]
fn serde_decoding_is_not_mistaken_for_recovery_validation() {
    let (evidence, replay) = complete_tapes(&decision(&Value::Null));
    let checkpoint =
        RunCheckpoint::new(evidence, replay).expect("complete paired tapes must checkpoint");
    let mut encoded = serde_json::to_value(checkpoint).expect("checkpoint must encode");
    encoded["evidence"]["records"][1]["evidence"]["decision"]["model"] = json!({"forged": true});

    // Serde validates the closed data shape, not the hash chain. Durable loaders
    // must reconstruct through RunCheckpoint::new before returning this value.
    let decoded: RunCheckpoint =
        serde_json::from_value(encoded).expect("corrupted but well-shaped data decodes");
    assert!(matches!(
        RunCheckpoint::new(decoded.evidence().clone(), decoded.replay().clone()),
        Err(CoreError::InvalidCheckpoint("evidence hash or cursor mismatch"))
    ));
}
