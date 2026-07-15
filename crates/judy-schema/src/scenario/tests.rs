//! Cross-module contract tests for the public scenario schema.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::declaration::{
    MAX_PRESENTATION_ITEM_BYTES, MAX_PRESENTATION_ITEMS, MAX_PRESENTATION_PURPOSE_BYTES,
    MAX_PRESENTATION_TITLE_BYTES,
};
use super::*;

fn literal(value: impl Into<Value>) -> ValueRef {
    ValueRef::Literal { value: value.into() }
}

fn scenario() -> GenericScenario {
    GenericScenario {
        schema_version: 1,
        id: "generic-job".to_owned(),
        presentation: ScenarioPresentation {
            title: "Generic job lifecycle".to_owned(),
            purpose: "Exercise a small deterministic job model.".to_owned(),
            given: vec!["A new job reference model.".to_owned()],
            when: vec!["A job-started observation is accepted.".to_owned()],
            limitations: vec!["No external system or effect is exercised.".to_owned()],
        },
        budgets: ScenarioBudgets::default(),
        initial_model: serde_json::json!({"status": "pending", "attempts": 0}),
        transitions: vec![Transition {
            id: "start".to_owned(),
            matcher: EventMatcher {
                name: "job.started".to_owned(),
                source: Some("manual".to_owned()),
                subject: None,
                phase: None,
                attempt: None,
                data_equals: BTreeMap::new(),
            },
            actions: vec![ModelAction::Set {
                path: vec!["status".to_owned()],
                value: literal("running"),
            }],
        }],
        invariants: vec![AssertionSpec {
            id: "attempts-nonnegative".to_owned(),
            message: "attempts never becomes negative".to_owned(),
            predicate: Predicate::Ge {
                left: ValueRef::Model { path: vec!["attempts".to_owned()] },
                right: literal(0),
            },
        }],
        completion: AssertionSpec {
            id: "job-complete".to_owned(),
            message: "job reaches complete".to_owned(),
            predicate: Predicate::Eq {
                left: ValueRef::Model { path: vec!["status".to_owned()] },
                right: literal("complete"),
            },
        },
        temporal_claims: Vec::new(),
        faults: Vec::new(),
    }
}

fn initial_state(scenario: &GenericScenario) -> ScenarioState {
    ScenarioState {
        schema_version: SCENARIO_SCHEMA_VERSION,
        case_id: "case".to_owned(),
        seed: "seed".to_owned(),
        scenario_id: scenario.id.clone(),
        model: scenario.initial_model.clone(),
        last_sequence: None,
        logical_time: 0,
        watermark_time: None,
        finalized: false,
        fault_occurrences: BTreeMap::new(),
        invariant_failures: BTreeMap::new(),
        temporal_states: BTreeMap::new(),
        event_count: 0,
        effect_count: 0,
    }
}

#[test]
fn generic_scenario_round_trips_and_validates() {
    let scenario = scenario();
    scenario.validate().expect("scenario should validate");
    let encoded = serde_json::to_string(&scenario).expect("scenario should encode");
    let decoded: GenericScenario = serde_json::from_str(&encoded).expect("scenario should decode");
    assert_eq!(decoded, scenario);
}

#[test]
fn module_split_preserves_the_init_dispatch_wire_shape() {
    let encoded = serde_json::to_value(ScenarioDispatch::Init { scenario: Box::new(scenario()) })
        .expect("dispatch should encode");
    assert_eq!(encoded["kind"], "scenario.init");
    assert_eq!(encoded["scenario"]["schemaVersion"], 1);
    assert_eq!(encoded["scenario"]["id"], "generic-job");
    assert!(encoded.get("value").is_none(), "boxing must not change the wire contract");
}

#[test]
fn completion_cannot_depend_on_a_missing_final_event() {
    let mut scenario = scenario();
    scenario.completion.predicate =
        Predicate::Exists { value: ValueRef::Event { path: vec!["data".to_owned()] } };
    let error = scenario.validate().expect_err("event completion must fail");
    assert!(error.issues.iter().any(|issue| issue.path == "$.completion.predicate"));
}

#[test]
fn unknown_operators_fail_during_deserialization() {
    let mut value = serde_json::to_value(scenario()).expect("scenario should encode");
    value["transitions"][0]["actions"][0]["op"] = Value::String("shell".to_owned());
    let error = serde_json::from_value::<GenericScenario>(value)
        .expect_err("unknown action must fail closed");
    assert!(error.to_string().contains("unknown variant"));
}

#[test]
fn presentation_is_required_and_rejects_unknown_fields() {
    let mut missing = serde_json::to_value(scenario()).expect("scenario should encode");
    missing.as_object_mut().expect("scenario is an object").remove("presentation");
    let error = serde_json::from_value::<GenericScenario>(missing)
        .expect_err("presentation must be required");
    assert!(error.to_string().contains("missing field `presentation`"));

    let mut unknown = serde_json::to_value(scenario()).expect("scenario should encode");
    unknown["presentation"]["passCriteria"] = Value::String("trust this prose".to_owned());
    let error = serde_json::from_value::<GenericScenario>(unknown)
        .expect_err("unknown presentation fields must fail closed");
    assert!(error.to_string().contains("unknown field `passCriteria`"));
}

#[test]
fn presentation_is_small_honest_and_safe_to_render() {
    let mut scenario = scenario();
    scenario.presentation.title = "x".repeat(MAX_PRESENTATION_TITLE_BYTES + 1);
    scenario.presentation.purpose = "x".repeat(MAX_PRESENTATION_PURPOSE_BYTES + 1);
    scenario.presentation.given.clear();
    scenario.presentation.when = vec!["stimulus".to_owned(); MAX_PRESENTATION_ITEMS + 1];
    scenario.presentation.limitations =
        vec!["x".repeat(MAX_PRESENTATION_ITEM_BYTES + 1), "hidden\nverdict".to_owned()];

    let error = scenario.validate().expect_err("unsafe presentation must fail");
    let paths = error.issues.iter().map(|issue| issue.path.as_str()).collect::<BTreeSet<_>>();
    assert!(paths.contains("$.presentation.title"));
    assert!(paths.contains("$.presentation.purpose"));
    assert!(paths.contains("$.presentation.given"));
    assert!(paths.contains("$.presentation.when"));
    assert!(paths.contains("$.presentation.limitations[0]"));
    assert!(paths.contains("$.presentation.limitations[1]"));
}

#[test]
fn event_validation_enforces_case_budget() {
    let event = NormalizedEvent {
        schema_version: 1,
        sequence: 1,
        logical_time: 101,
        source: "manual".to_owned(),
        subject: "job-1".to_owned(),
        name: "job.started".to_owned(),
        phase: None,
        attempt: None,
        data: BTreeMap::new(),
    };
    let budgets = ScenarioBudgets { max_logical_time: 100, ..ScenarioBudgets::default() };
    assert!(event.validate(&budgets).is_err());
}

#[test]
fn semantic_state_round_trips_and_validates_against_case_inputs() {
    let scenario = scenario();
    let state = initial_state(&scenario);
    state.validate(&scenario, "case", "seed").expect("initial state should validate");

    let encoded = serde_json::to_value(&state).expect("state should encode");
    let decoded: ScenarioState =
        serde_json::from_value(encoded).expect("state should strict-decode");
    assert_eq!(decoded, state);
}

#[test]
fn semantic_state_rejects_unknown_fields_and_versions() {
    let scenario = scenario();
    let mut encoded = serde_json::to_value(initial_state(&scenario)).expect("state should encode");
    encoded["janetHeap"] = serde_json::json!("opaque bytes");
    let error = serde_json::from_value::<ScenarioState>(encoded)
        .expect_err("interpreter state must not enter the semantic contract");
    assert!(error.to_string().contains("unknown field `janetHeap`"));

    let mut state = initial_state(&scenario);
    state.schema_version = 2;
    let error = state.validate(&scenario, "case", "seed").expect_err("version must fail closed");
    assert!(error.issues.iter().any(|issue| issue.path == "$.schemaVersion"));
}

#[test]
fn semantic_state_checks_hidden_fault_and_invariant_history() {
    let mut scenario = scenario();
    scenario.faults.push(ScenarioFault {
        id: "lose-response".to_owned(),
        matcher: EventMatcher {
            name: "job.started".to_owned(),
            source: None,
            subject: None,
            phase: None,
            attempt: None,
            data_equals: BTreeMap::new(),
        },
        occurrence: 1,
        effect: ProposedEffect {
            kind: "aws.s3.loseResponse".to_owned(),
            target: Some("client".to_owned()),
            data: BTreeMap::new(),
        },
    });
    let mut state = initial_state(&scenario);
    state.last_sequence = Some(7);
    state.logical_time = 9;
    state.event_count = 1;
    state.effect_count = 1;
    state.fault_occurrences.insert("lose-response".to_owned(), 1);
    state.invariant_failures.insert(
        "attempts-nonnegative".to_owned(),
        InvariantFailure { sequence: 7, message: "attempts never becomes negative".to_owned() },
    );
    state.validate(&scenario, "case", "seed").expect("consistent history should validate");

    let mut wrong_effect_count = state.clone();
    wrong_effect_count.effect_count = 0;
    let error = wrong_effect_count
        .validate(&scenario, "case", "seed")
        .expect_err("fault history must bind the derived proposal count");
    assert!(error.issues.iter().any(|issue| issue.path == "$.effectCount"));

    let mut wrong_message = state;
    wrong_message
        .invariant_failures
        .get_mut("attempts-nonnegative")
        .expect("failure exists")
        .message = "rewritten explanation".to_owned();
    let error = wrong_message
        .validate(&scenario, "case", "seed")
        .expect_err("sticky invariant history must bind declaration prose");
    assert!(
        error
            .issues
            .iter()
            .any(|issue| issue.path == "$.invariantFailures.attempts-nonnegative.message")
    );
}

#[test]
fn temporal_claims_are_closed_bounded_and_model_only() {
    let mut scenario = scenario();
    scenario.temporal_claims.push(TemporalClaim {
        id: "eventually-ready".to_owned(),
        message: "ready is observed in time".to_owned(),
        rule: TemporalRule::Eventually {
            after: None,
            predicate: Predicate::Eq {
                left: ValueRef::Event { path: vec!["name".to_owned()] },
                right: literal("ready"),
            },
            within: 0,
        },
    });
    let error = scenario.validate().expect_err("unsafe temporal claim must fail");
    assert!(error.issues.iter().any(|issue| {
        issue.path == "$.temporalClaims[0].rule.predicate"
            && issue.message.contains("model state only")
    }));
    assert!(error.issues.iter().any(|issue| issue.path == "$.temporalClaims[0].rule.within"));

    let mut encoded =
        serde_json::to_value(&scenario.temporal_claims[0]).expect("temporal claim should encode");
    encoded["rule"]["shell"] = serde_json::json!(true);
    let error = serde_json::from_value::<TemporalClaim>(encoded)
        .expect_err("unknown temporal rule fields must fail closed");
    assert!(error.to_string().contains("unknown field `shell`"));
}

#[test]
fn unsupported_schema_is_rejected() {
    let mut value = serde_json::to_value(scenario()).expect("scenario should encode");
    value["schemaVersion"] = serde_json::json!(2);
    let unsupported: GenericScenario =
        serde_json::from_value(value).expect("version is a semantic validation boundary");
    let error = unsupported.validate().expect_err("unsupported schema must fail closed");
    assert!(error.issues.iter().any(|issue| issue.path == "$.schemaVersion"));
}
