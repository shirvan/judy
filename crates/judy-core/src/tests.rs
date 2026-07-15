//! Characterization tests for the public deterministic-core contract.

use judy_schema::{
    AssertionResult, EvidenceKind, GenericScenario, NormalizedEvent, ObligationStatus,
    ObligationUpdate, ProposedVerdictStatus, ScenarioDecision, ScenarioDispatch, ScenarioState,
    VerdictProposal,
};
use serde_json::json;

use super::*;

fn event(sequence: u64, logical_time: u64) -> NormalizedEvent {
    NormalizedEvent {
        schema_version: 1,
        sequence,
        logical_time,
        source: "test".to_owned(),
        subject: "job/example".to_owned(),
        name: "job.observed".to_owned(),
        phase: None,
        attempt: None,
        data: [("value".to_owned(), json!(sequence))].into(),
    }
}

fn scenario_state() -> ScenarioState {
    serde_json::from_value(json!({
        "schemaVersion": 1,
        "caseId": "case",
        "seed": "seed",
        "scenarioId": "identity-test",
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

fn scenario() -> GenericScenario {
    serde_json::from_value(json!({
        "schemaVersion": 1,
        "id": "identity-test",
        "presentation": {
            "title": "Run identity fixture",
            "purpose": "Bind deterministic scenario inputs into one run identity.",
            "given": ["A fixed scenario, case, seed, runtime, and baseline."],
            "when": ["Judy derives the run identity more than once."],
            "limitations": ["This fixture does not execute scenario events."]
        },
        "budgets": {
            "maxEvents": 2,
            "maxTransitions": 1,
            "maxActionsPerTransition": 1,
            "maxInvariants": 1,
            "maxTemporalClaims": 1,
            "maxFaults": 1,
            "maxEffects": 1,
            "maxModelNodes": 8,
            "maxLogicalTime": 8
        },
        "initialModel": {"value": "initial"},
        "transitions": [],
        "invariants": [],
        "completion": {
            "id": "complete",
            "message": "value exists",
            "predicate": {
                "op": "exists",
                "value": {"kind": "model", "path": ["value"]}
            }
        },
        "temporalClaims": [],
        "faults": []
    }))
    .expect("scenario fixture must decode")
}

fn terminal_decision(status: ProposedVerdictStatus) -> ScenarioDecision {
    ScenarioDecision {
        schema_version: 1,
        event_sequence: None,
        model: json!({}),
        model_updates: Vec::new(),
        obligations: vec![ObligationUpdate {
            id: "complete".to_owned(),
            status: ObligationStatus::Satisfied,
            message: "complete".to_owned(),
            counterexample: None,
        }],
        effects: Vec::new(),
        assertions: vec![AssertionResult {
            id: "sound".to_owned(),
            passed: true,
            message: "sound".to_owned(),
        }],
        verdict: Some(VerdictProposal { status, reason: "terminal fixture".to_owned() }),
    }
}

#[test]
fn evidence_is_deterministic_and_failed_appends_are_transactional() {
    let mut first = EvidenceTape::new("run", 1);
    first
        .append(2, EvidenceKind::EventAccepted { event: event(1, 2) })
        .expect("first append should succeed");
    let expected = first.clone();
    assert!(matches!(
        first.append(3, EvidenceKind::EventAccepted { event: event(2, 3) }),
        Err(CoreError::BudgetExceeded("maxEvidenceRecords"))
    ));
    assert_eq!(first, expected);

    let mut second = EvidenceTape::new("run", 1);
    second
        .append(2, EvidenceKind::EventAccepted { event: event(1, 2) })
        .expect("same append should succeed");
    assert_eq!(first.head_hash(), second.head_hash());
}

#[test]
fn run_identity_binds_scenario_case_seed_and_vm_identity() {
    let scenario = scenario();
    let baseline = derive_run_id(&scenario, "case", "seed", "runtime", "baseline")
        .expect("identity must derive");
    assert_eq!(
        baseline,
        derive_run_id(&scenario, "case", "seed", "runtime", "baseline")
            .expect("same identity must derive")
    );
    for changed in [
        derive_run_id(&scenario, "other-case", "seed", "runtime", "baseline"),
        derive_run_id(&scenario, "case", "other-seed", "runtime", "baseline"),
        derive_run_id(&scenario, "case", "seed", "other-runtime", "baseline"),
        derive_run_id(&scenario, "case", "seed", "runtime", "other-baseline"),
    ] {
        assert_ne!(baseline, changed.expect("changed identity must derive"));
    }
    let mut changed_scenario = scenario;
    changed_scenario.initial_model = json!({"value": "changed"});
    assert_ne!(
        baseline,
        derive_run_id(&changed_scenario, "case", "seed", "runtime", "baseline")
            .expect("changed scenario identity must derive")
    );
}

#[test]
fn scenario_state_identity_is_deterministic_and_binds_hidden_counters() {
    let baseline = scenario_state_digest(&scenario_state()).expect("state identity must derive");
    assert_eq!(
        baseline,
        scenario_state_digest(&scenario_state()).expect("equal state identity must derive")
    );
    let mut changed = scenario_state();
    changed.event_count = 1;
    assert_ne!(
        baseline,
        scenario_state_digest(&changed).expect("changed state identity must derive")
    );
}

#[test]
fn proof_identity_binds_both_terminal_heads() {
    let baseline = derive_proof_id("run", "evidence", "replay", "state", None);
    assert_eq!(baseline, derive_proof_id("run", "evidence", "replay", "state", None));
    assert_ne!(baseline, derive_proof_id("other-run", "evidence", "replay", "state", None));
    assert_ne!(baseline, derive_proof_id("run", "other-evidence", "replay", "state", None));
    assert_ne!(baseline, derive_proof_id("run", "evidence", "other-replay", "state", None));
    assert_ne!(baseline, derive_proof_id("run", "evidence", "replay", "other-state", None));
}

#[test]
fn source_bound_proof_identity_rejects_authority_substitution() {
    let baseline = derive_proof_id("run", "evidence", "replay", "state", Some("source-authority"));
    assert_ne!(
        baseline,
        derive_proof_id("run", "evidence", "replay", "state", Some("changed-authority"),)
    );
    assert_ne!(baseline, derive_proof_id("run", "evidence", "replay", "state", None));
}

#[test]
fn terminal_outcome_never_allows_janet_to_override_host_claims() {
    let passing = terminal_decision(ProposedVerdictStatus::Pass);
    assert_eq!(
        derive_terminal_outcome(&passing).expect("complete passing decision should derive"),
        TerminalOutcome::Pass
    );
    assert!(TerminalOutcome::Pass.passed());
    assert_eq!(TerminalOutcome::Pass.as_str(), "pass");

    let scenario_fail = terminal_decision(ProposedVerdictStatus::Fail);
    assert_eq!(
        derive_terminal_outcome(&scenario_fail).expect("complete scenario failure should derive"),
        TerminalOutcome::ScenarioProposedFail
    );

    let mut assertion_fail = terminal_decision(ProposedVerdictStatus::Pass);
    assertion_fail.assertions[0].passed = false;
    assert_eq!(
        derive_terminal_outcome(&assertion_fail).expect("complete assertion failure should derive"),
        TerminalOutcome::CriteriaNonGreen
    );

    let mut obligation_pending = terminal_decision(ProposedVerdictStatus::Pass);
    obligation_pending.obligations[0].status = ObligationStatus::Pending;
    assert_eq!(
        derive_terminal_outcome(&obligation_pending)
            .expect("complete obligation failure should derive"),
        TerminalOutcome::CriteriaNonGreen
    );

    let mut temporal_pending = terminal_decision(ProposedVerdictStatus::Inconclusive);
    temporal_pending.obligations.push(ObligationUpdate {
        id: "bounded-horizon".to_owned(),
        status: ObligationStatus::Pending,
        message: "waiting for an authenticated watermark".to_owned(),
        counterexample: None,
    });
    assert_eq!(
        derive_terminal_outcome(&temporal_pending)
            .expect("unresolved temporal evidence should derive"),
        TerminalOutcome::Inconclusive
    );
    assert!(!TerminalOutcome::Inconclusive.passed());
    assert_eq!(TerminalOutcome::Inconclusive.as_str(), "inconclusive");

    let mut incomplete = terminal_decision(ProposedVerdictStatus::Pass);
    incomplete.verdict = None;
    assert!(matches!(
        derive_terminal_outcome(&incomplete),
        Err(CoreError::InvalidTerminalDecision("terminal decision omitted its verdict"))
    ));
}

#[test]
fn serialized_tape_tampering_is_detected() {
    let mut tape = EvidenceTape::new("run", 2);
    tape.append(1, EvidenceKind::EventAccepted { event: event(1, 1) })
        .expect("append should succeed");
    let mut encoded = serde_json::to_value(tape).expect("tape must encode");
    encoded["records"][0]["logicalTime"] = json!(9);
    let corrupted: EvidenceTape = serde_json::from_value(encoded).expect("shape remains valid");
    assert!(matches!(
        corrupted.validate_integrity(),
        Err(CoreError::InvalidCheckpoint("evidence hash or cursor mismatch"))
    ));
}

#[test]
fn externally_anchored_head_detects_a_rebuilt_valid_tape() {
    let original = EvidenceTape::new("run", 2);
    let anchor = original.head_hash().to_owned();
    let mut rebuilt = EvidenceTape::new("run", 2);
    rebuilt
        .append(1, EvidenceKind::EventAccepted { event: event(1, 1) })
        .expect("rebuilt tape should remain internally valid");
    rebuilt.validate_integrity().expect("rebuilt chain is internally valid");
    assert!(matches!(
        rebuilt.validate_anchored(&anchor),
        Err(CoreError::InvalidCheckpoint("evidence head does not match external anchor"))
    ));
}

#[test]
fn checkpoint_rejects_mixed_run_identities() {
    let evidence = EvidenceTape::new("run-a", 1);
    let replay = ReplayTape::new("run-b", 1);
    assert!(matches!(
        RunCheckpoint::new(evidence, replay),
        Err(CoreError::InvalidCheckpoint("run identity mismatch"))
    ));
}

#[test]
fn replay_records_exact_typed_boundary_values() {
    let dispatch = ScenarioDispatch::Event { event: event(1, 4) };
    let decision: ScenarioDecision = serde_json::from_value(json!({
        "schemaVersion": 1,
        "eventSequence": 1,
        "model": {},
        "modelUpdates": [],
        "assertions": [],
        "obligations": [],
        "effects": [],
        "verdict": null
    }))
    .expect("decision fixture must decode");
    let mut replay = ReplayTape::new("run", 2);
    replay.append(4, dispatch.clone(), decision.clone()).expect("append should succeed");
    replay.validate_integrity().expect("replay should validate");
    assert_eq!(replay.records()[0].dispatch, dispatch);
    assert_eq!(replay.records()[0].decision, decision);
}

#[test]
fn serialized_replay_tampering_is_detected() {
    let dispatch = ScenarioDispatch::Event { event: event(1, 4) };
    let decision: ScenarioDecision = serde_json::from_value(json!({
        "schemaVersion": 1,
        "eventSequence": 1,
        "model": {},
        "modelUpdates": [],
        "assertions": [],
        "obligations": [],
        "effects": [],
        "verdict": null
    }))
    .expect("decision fixture must decode");
    let mut replay = ReplayTape::new("run", 2);
    replay.append(4, dispatch, decision).expect("append should succeed");
    let mut encoded = serde_json::to_value(replay).expect("replay must encode");
    encoded["records"][0]["decision"]["model"] = json!({"forged": true});
    let corrupted: ReplayTape =
        serde_json::from_value(encoded).expect("corrupted shape remains valid");
    assert!(matches!(
        corrupted.validate_integrity(),
        Err(CoreError::InvalidCheckpoint("replay hash or cursor mismatch"))
    ));
}

#[test]
fn checkpoint_rejects_individually_valid_but_mismatched_tapes() {
    let dispatch = ScenarioDispatch::Event { event: event(1, 4) };
    let expected: ScenarioDecision = serde_json::from_value(json!({
        "schemaVersion": 1,
        "eventSequence": 1,
        "model": {"value": "expected"},
        "modelUpdates": [],
        "assertions": [],
        "obligations": [],
        "effects": [],
        "verdict": null
    }))
    .expect("decision fixture must decode");
    let mut actual = expected.clone();
    actual.model = json!({"value": "different"});

    let mut evidence = EvidenceTape::new("run", 2);
    evidence
        .append(4, EvidenceKind::EventAccepted { event: event(1, 4) })
        .expect("event evidence should append");
    evidence
        .append(4, EvidenceKind::DecisionAccepted { decision: expected })
        .expect("decision evidence should append");
    let mut replay = ReplayTape::new("run", 1);
    replay.append(4, dispatch, actual).expect("replay should append");

    assert!(matches!(
        RunCheckpoint::new(evidence, replay),
        Err(CoreError::InvalidCheckpoint("evidence/replay decision mismatch"))
    ));
}

#[test]
fn checkpoint_serialization_keeps_the_existing_closed_camel_case_shape() {
    let checkpoint =
        RunCheckpoint::new(EvidenceTape::new("shape-run", 3), ReplayTape::new("shape-run", 2))
            .expect("empty tapes for one run must form a checkpoint");
    let mut encoded = serde_json::to_value(&checkpoint).expect("checkpoint must encode");

    assert_eq!(encoded["evidence"]["runId"], "shape-run");
    assert_eq!(encoded["evidence"]["maxRecords"], 3);
    assert_eq!(encoded["evidence"]["nextSequence"], 0);
    assert_eq!(encoded["evidence"]["lastLogicalTime"], 0);
    assert!(encoded["evidence"]["headHash"].is_string());
    assert_eq!(encoded["evidence"]["records"], json!([]));
    assert_eq!(encoded["replay"]["runId"], "shape-run");
    assert_eq!(
        serde_json::from_value::<RunCheckpoint>(encoded.clone())
            .expect("unchanged checkpoint shape must decode"),
        checkpoint
    );

    encoded
        .as_object_mut()
        .expect("checkpoint must remain an object")
        .insert("futureField".to_owned(), json!(true));
    let error = serde_json::from_value::<RunCheckpoint>(encoded)
        .expect_err("unknown checkpoint fields must remain rejected");
    assert!(error.to_string().contains("unknown field"));
}
