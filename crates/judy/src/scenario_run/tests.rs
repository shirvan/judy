//! Focused unit tests for boundaries that do not require a child process.

use std::collections::BTreeMap;
use std::io::Cursor;

use judy_schema::{
    EventMatcher, NormalizedEvent, ProposedEffect, ReplayEnvelope, ScenarioBudgets,
    ScenarioDecision, ScenarioDispatch,
};
use serde_json::json;

use super::decision::{
    ClaimExpectation, DecisionValidator, FaultExpectation, ScenarioExpectations,
};
use super::events::read_event;
use super::proof::require_exact_decision;

fn claim_expectations() -> ScenarioExpectations {
    ScenarioExpectations {
        obligations: vec![ClaimExpectation {
            id: "job-complete".to_owned(),
            message: "the job reaches complete".to_owned(),
        }],
        invariants: vec![ClaimExpectation {
            id: "attempts-bounded".to_owned(),
            message: "attempts never exceeds two".to_owned(),
        }],
        faults: Vec::new(),
    }
}

fn event_decision(invariant_message: &str, completion_message: &str) -> serde_json::Value {
    json!({
        "schemaVersion": 1,
        "eventSequence": 1,
        "model": {},
        "modelUpdates": [],
        "assertions": [{
            "id": "attempts-bounded",
            "passed": true,
            "message": invariant_message
        }],
        "obligations": [{
            "id": "job-complete",
            "status": "pending",
            "message": completion_message
        }],
        "effects": [],
        "verdict": null
    })
}

#[test]
fn event_reader_requires_one_object_per_line() {
    let error = read_event(&mut Cursor::new(b"[]\n"), 0).expect_err("arrays must fail closed");
    assert!(error.contains("invalid JSON"));
}

#[test]
fn event_reader_rejects_empty_lines() {
    let error = read_event(&mut Cursor::new(b"\n"), 0).expect_err("empty event must fail closed");
    assert!(error.contains("event line 1 is empty"));
}

#[test]
fn replay_decision_mismatch_fails_closed() {
    let expected: ScenarioDecision = serde_json::from_value(json!({
        "schemaVersion": 1,
        "eventSequence": null,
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
    let record = ReplayEnvelope {
        schema_version: 1,
        sequence: 7,
        logical_time: 0,
        run_id: "run".to_owned(),
        dispatch: ScenarioDispatch::Finalize { logical_time: 0 },
        decision: expected,
    };
    let error = require_exact_decision(&record, &actual)
        .expect_err("mismatched replay decisions must fail closed");
    assert!(error.contains("differed structurally"));
    assert!(error.contains('7'));
}

#[test]
fn decision_rejects_invariant_message_drift() {
    let budgets = ScenarioBudgets::default();
    let expectations = claim_expectations();
    let mut validator = DecisionValidator::new(&budgets, &expectations);

    let error = validator
        .decode(
            event_decision("this is not the declared invariant", "the job reaches complete"),
            Some(1),
            None,
            false,
            true,
        )
        .expect_err("altered invariant text must fail closed");

    assert!(error.contains("assertion IDs and messages"));
    assert!(error.contains("declared invariants"));
}

#[test]
fn decision_rejects_completion_message_drift() {
    let budgets = ScenarioBudgets::default();
    let expectations = claim_expectations();
    let mut validator = DecisionValidator::new(&budgets, &expectations);

    let error = validator
        .decode(
            event_decision("attempts never exceeds two", "this is not the declared completion"),
            Some(1),
            None,
            false,
            true,
        )
        .expect_err("altered completion text must fail closed");

    assert!(error.contains("obligation IDs, order, or messages"));
    assert!(error.contains("completion and temporal declarations"));
}

#[test]
fn rejected_decision_does_not_consume_effect_budget_or_fault_occurrence() {
    let effect = ProposedEffect {
        kind: "aws.s3.loseResponse".to_owned(),
        target: Some("currentAwsResponse".to_owned()),
        data: BTreeMap::new(),
    };
    let expectations = ScenarioExpectations {
        obligations: vec![ClaimExpectation {
            id: "job-complete".to_owned(),
            message: "the job reaches complete".to_owned(),
        }],
        invariants: vec![ClaimExpectation {
            id: "attempts-bounded".to_owned(),
            message: "attempts never exceeds two".to_owned(),
        }],
        faults: vec![FaultExpectation {
            id: "lose-response".to_owned(),
            matcher: EventMatcher {
                name: "aws.operation.committed".to_owned(),
                source: Some("judy.aws".to_owned()),
                subject: None,
                phase: Some("afterCommit".to_owned()),
                attempt: Some(1),
                data_equals: BTreeMap::new(),
            },
            occurrence: 1,
            effect,
        }],
    };
    let budgets = ScenarioBudgets { max_effects: 1, ..ScenarioBudgets::default() };
    let mut validator = DecisionValidator::new(&budgets, &expectations);
    let event = NormalizedEvent {
        schema_version: 1,
        sequence: 1,
        logical_time: 1,
        source: "judy.aws".to_owned(),
        subject: "s3.bucket.demo".to_owned(),
        name: "aws.operation.committed".to_owned(),
        phase: Some("afterCommit".to_owned()),
        attempt: Some(1),
        data: BTreeMap::new(),
    };
    let decision = |completion_message: &str, include_effect: bool| {
        let effects = if include_effect {
            json!([{
                "faultId": "lose-response",
                "effect": {
                    "kind": "aws.s3.loseResponse",
                    "target": "currentAwsResponse",
                    "data": {}
                }
            }])
        } else {
            json!([])
        };
        json!({
            "schemaVersion": 1,
            "eventSequence": 1,
            "model": {},
            "modelUpdates": [],
            "assertions": [{
                "id": "attempts-bounded",
                "passed": true,
                "message": "attempts never exceeds two"
            }],
            "obligations": [{
                "id": "job-complete",
                "status": "pending",
                "message": completion_message
            }],
            "effects": effects,
            "verdict": null
        })
    };

    validator
        .decode(decision("replacement text", true), Some(1), Some(&event), false, true)
        .expect_err("message drift must reject the whole decision");
    let omission = validator
        .decode(decision("the job reaches complete", false), Some(1), Some(&event), false, true)
        .expect_err("the matching occurrence must return its exact declared proposal");
    assert!(omission.contains("did not exactly match"));
    validator
        .decode(decision("the job reaches complete", true), Some(1), Some(&event), false, true)
        .expect("the corrected decision must retain the original effect budget and occurrence");
}
