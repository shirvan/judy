use janetrs::JanetSymbol;
use judy_schema::{
    GenericScenario, NormalizedEvent, REPLAY_SCHEMA_VERSION, ReplayEnvelope, ScenarioDecision,
    ScenarioDispatch, ScenarioState,
};
use serde_json::json;

use super::Machine;

const COUNTER_SCENARIO: &str = include_str!("../../../janet/scenarios/counter.janet");
const COUNTER_EVENTS: &str = include_str!("../../../janet/scenarios/counter.events.jsonl");

/// Produce the same typed prefix the durable supervisor acknowledges in order.
///
/// This fixture intentionally records decisions from one machine and returns
/// only portable schema values. The originating Janet heap is dropped before a
/// recovery test boots its independent replacement.
fn acknowledged_prefix(
    event_count: usize,
    finalize: bool,
) -> (GenericScenario, Vec<ReplayEnvelope>, ScenarioState) {
    let mut machine = Machine::boot().expect("source machine should boot");
    let scenario_value = machine.compile_scenario(COUNTER_SCENARIO).expect("scenario compiles");
    let scenario: GenericScenario =
        serde_json::from_value(scenario_value).expect("compiled scenario should be typed");
    machine.start_case("recovery-case", "seed-41").expect("case should start");

    let mut prefix = Vec::new();
    let init = ScenarioDispatch::Init { scenario: Box::new(scenario.clone()) };
    prefix.push(replay_record(&mut machine, 0, 0, init));

    for event in counter_events().into_iter().take(event_count) {
        let logical_time = event.logical_time;
        let sequence = u64::try_from(prefix.len()).expect("fixture prefix fits u64");
        let dispatch = ScenarioDispatch::Event { event };
        prefix.push(replay_record(&mut machine, sequence, logical_time, dispatch));
    }
    if finalize {
        let logical_time = prefix.last().map_or(0, |record| record.logical_time);
        let sequence = u64::try_from(prefix.len()).expect("fixture prefix fits u64");
        let dispatch = ScenarioDispatch::Finalize { logical_time };
        prefix.push(replay_record(&mut machine, sequence, logical_time, dispatch));
    }

    let state = machine
        .scenario_state(&scenario, "recovery-case", "seed-41")
        .expect("source state should validate");
    (scenario, prefix, state)
}

fn replay_record(
    machine: &mut Machine,
    sequence: u64,
    logical_time: u64,
    dispatch: ScenarioDispatch,
) -> ReplayEnvelope {
    let request = serde_json::to_value(&dispatch).expect("fixture dispatch should encode");
    let decision: ScenarioDecision = serde_json::from_value(
        machine.dispatch(&request).expect("fixture dispatch should evaluate"),
    )
    .expect("fixture decision should be typed");
    ReplayEnvelope {
        schema_version: REPLAY_SCHEMA_VERSION,
        sequence,
        logical_time,
        run_id: "recovery-run".to_owned(),
        dispatch,
        decision,
    }
}

fn counter_events() -> Vec<NormalizedEvent> {
    COUNTER_EVENTS
        .lines()
        .map(|line| serde_json::from_str(line).expect("fixture event must be typed"))
        .collect()
}

#[test]
fn boots_and_reports_stable_identity() {
    let machine = Machine::boot().expect("machine should boot");
    assert!(!machine.identity().digest().is_empty());
    assert!(!machine.baseline_digest().is_empty());
    let identity = machine.identity().clone();
    let baseline = machine.baseline_digest().to_owned();
    drop(machine);

    let second = Machine::boot().expect("second machine should boot from the same source order");
    assert_eq!(&identity, second.identity());
    assert_eq!(baseline, second.baseline_digest());
}

#[test]
fn reset_removes_case_mutation() {
    let mut machine = Machine::boot().expect("machine should boot");
    machine.start_case("first", "seed-1").expect("case should start");
    assert_eq!(
        machine
            .dispatch(&json!({"kind": "probe.increment", "amount": 3}))
            .expect("increment should succeed"),
        json!({"counter": 3})
    );
    machine.start_case("second", "seed-2").expect("second case should start");
    assert_eq!(
        machine.dispatch(&json!({"kind": "probe.state"})).expect("state should read"),
        json!({"counter": 0, "seed": "seed-2"})
    );
}

#[test]
fn strings_cross_without_source_interpolation() {
    let mut machine = Machine::boot().expect("machine should boot");
    machine.start_case("injection", "seed").expect("case should start");
    let hostile = r#"")] (error "injected") (def x ["#;
    assert_eq!(
        machine
            .dispatch(&json!({"kind": "probe.echo", "value": hostile}))
            .expect("echo should succeed"),
        json!({"echo": hostile})
    );
}

#[test]
fn integers_outside_the_exact_boundary_are_rejected() {
    let mut machine = Machine::boot().expect("machine should boot");
    let error = machine
        .dispatch(&json!({
            "kind": "probe.echo",
            "value": 9_007_199_254_740_992_u64
        }))
        .expect_err("an inexact integer must not cross into Janet");
    assert!(error.to_string().contains("exact Janet/JSON range"));
}

#[test]
fn restricted_machine_has_no_ambient_authority() {
    let machine = Machine::boot().expect("machine should boot");
    let table = machine.machine_table().expect("machine table should exist");
    let names = table
        .iter()
        .filter_map(|(key, _)| JanetSymbol::try_from(*key).ok())
        .map(|symbol| String::from_utf8_lossy(symbol.as_bytes()).into_owned())
        .collect::<Vec<_>>();
    for forbidden in [
        "file/open",
        "net/connect",
        "os/getenv",
        "ffi/native",
        "thread/new",
        "math/random",
        "make-image",
        "load-image",
        "eval",
    ] {
        assert!(
            !names.iter().any(|name| name == forbidden),
            "forbidden binding {forbidden} unexpectedly exists"
        );
    }
}

#[test]
fn corrupt_baseline_fails_closed() {
    let mut machine = Machine::boot().expect("machine should boot");
    let mut corrupt = machine.baseline.clone();
    corrupt.payload[0] ^= 0xff;
    let error = machine.restore(&corrupt).expect_err("corrupt image must be rejected");
    assert!(error.to_string().contains("payload hash mismatch"));
}

#[test]
fn many_cases_do_not_leak_state() {
    let mut machine = Machine::boot().expect("machine should boot");
    for index in 0..250 {
        machine
            .start_case(&format!("case-{index}"), &format!("seed-{index}"))
            .expect("case should start");
        let state = machine.dispatch(&json!({"kind": "probe.state"})).expect("state should read");
        assert_eq!(state["counter"], 0.0);
        assert_eq!(state["seed"], format!("seed-{index}"));
        machine
            .dispatch(&json!({"kind": "probe.increment", "amount": index}))
            .expect("increment should succeed");
    }
}

#[test]
fn provider_neutral_scenario_reaches_a_deterministic_verdict() {
    let mut machine = Machine::boot().expect("machine should boot");
    let scenario = machine.compile_scenario(COUNTER_SCENARIO).expect("scenario should compile");
    assert_eq!(scenario["id"], "counter-lifecycle");
    assert_eq!(scenario["presentation"]["title"], "Complete one accepted job");
    assert_eq!(scenario["presentation"]["limitations"].as_array().map(Vec::len), Some(2));

    machine.start_case("counter-case", "seed-17").expect("case should start");
    let initialized = machine
        .dispatch(&json!({"kind": "scenario.init", "scenario": scenario}))
        .expect("scenario should initialize");
    assert_eq!(initialized["model"], json!({"attempts": 0, "status": "new"}));
    assert_eq!(initialized["obligations"][0]["status"], "pending");

    let events = COUNTER_EVENTS
        .lines()
        .map(|line| serde_json::from_str(line).expect("fixture event must be JSON"))
        .collect::<Vec<serde_json::Value>>();
    let accepted = machine
        .dispatch(&json!({"kind": "scenario.event", "event": events[0]}))
        .expect("accepted event should be ingested");
    assert_eq!(accepted["model"]["status"], "running");
    assert_eq!(accepted["model"]["attempts"], 1);
    assert_eq!(accepted["model"]["owner"], "alice");
    assert_eq!(accepted["assertions"].as_array().map(Vec::len), Some(1));
    assert_eq!(accepted["assertions"][0]["passed"], true);

    let committed = machine
        .dispatch(&json!({"kind": "scenario.event", "event": events[1]}))
        .expect("commit event should be ingested");
    assert_eq!(committed["effects"].as_array().map(Vec::len), Some(1));
    assert_eq!(committed["effects"][0]["faultId"], "lose-first-commit-response");
    assert_eq!(committed["effects"][0]["effect"]["kind"], "aws.s3.loseResponse");

    let completed = machine
        .dispatch(&json!({"kind": "scenario.event", "event": events[2]}))
        .expect("completion event should be ingested");
    assert_eq!(completed["model"]["status"], "complete");
    assert_eq!(completed["model"]["result"], "ok");
    assert_eq!(completed["obligations"][0]["status"], "satisfied");

    let verdict = machine
        .dispatch(&json!({"kind": "scenario.finalize", "logicalTime": 3}))
        .expect("scenario should finalize");
    assert_eq!(verdict["verdict"]["status"], "pass");
    assert_eq!(
        verdict["model"],
        json!({"attempts": 1, "owner": "alice", "result": "ok", "status": "complete"})
    );
}

#[test]
fn scenario_machine_validates_the_bounded_presentation_contract() {
    let mut missing_machine = Machine::boot().expect("machine should boot");
    let mut missing =
        missing_machine.compile_scenario(COUNTER_SCENARIO).expect("scenario should compile");
    missing.as_object_mut().expect("scenario is an object").remove("presentation");
    missing_machine.start_case("missing-presentation", "seed").expect("case should start");
    let error = missing_machine
        .dispatch(&json!({"kind": "scenario.init", "scenario": missing}))
        .expect_err("missing presentation must fail closed in Janet");
    assert!(error.to_string().contains("evaluation failed"));
    drop(missing_machine);

    let mut unknown_machine = Machine::boot().expect("machine should boot");
    let mut unknown =
        unknown_machine.compile_scenario(COUNTER_SCENARIO).expect("scenario should compile");
    unknown["presentation"]["passCriteria"] = json!(["prose says pass"]);
    unknown_machine.start_case("unknown-presentation", "seed").expect("case should start");
    let error = unknown_machine
        .dispatch(&json!({"kind": "scenario.init", "scenario": unknown}))
        .expect_err("unknown presentation fields must fail closed in Janet");
    assert!(error.to_string().contains("evaluation failed"));
    drop(unknown_machine);

    let mut oversized_machine = Machine::boot().expect("machine should boot");
    let mut oversized =
        oversized_machine.compile_scenario(COUNTER_SCENARIO).expect("scenario should compile");
    oversized["presentation"]["given"] = json!([]);
    oversized_machine.start_case("empty-presentation-list", "seed").expect("case should start");
    let error = oversized_machine
        .dispatch(&json!({"kind": "scenario.init", "scenario": oversized}))
        .expect_err("empty presentation lists must fail closed in Janet");
    assert!(error.to_string().contains("evaluation failed"));
}

#[test]
fn scenario_rejects_reordered_events_and_unknown_operators() {
    let mut machine = Machine::boot().expect("machine should boot");
    let scenario = machine.compile_scenario(COUNTER_SCENARIO).expect("scenario should compile");
    machine.start_case("ordering", "seed").expect("case should start");
    machine
        .dispatch(&json!({"kind": "scenario.init", "scenario": scenario}))
        .expect("scenario should initialize");

    let event = json!({
        "schemaVersion": 1,
        "sequence": 1,
        "logicalTime": 1,
        "source": "scheduler",
        "subject": "job/demo",
        "name": "job.accepted",
        "data": {"owner": "alice"}
    });
    machine
        .dispatch(&json!({"kind": "scenario.event", "event": event}))
        .expect("first event should be accepted");
    let error = machine
        .dispatch(&json!({"kind": "scenario.event", "event": event}))
        .expect_err("duplicate event sequence must fail closed");
    assert!(error.to_string().contains("evaluation failed"));
    let state = machine
        .dispatch(&json!({"kind": "scenario.state"}))
        .expect("failed dispatch should roll back pure Janet state");
    assert_eq!(state["lastSequence"], 1);
    assert_eq!(state["model"]["attempts"], 1);
    drop(machine);

    let mut invalid =
        Machine::boot().expect("a failed machine should be replaced, as the worker does");
    let mut scenario = invalid.compile_scenario(COUNTER_SCENARIO).expect("scenario should compile");
    scenario["transitions"][0]["actions"][0]["op"] = json!("executeShell");
    invalid.start_case("invalid", "seed").expect("case should start");
    let error = invalid
        .dispatch(&json!({"kind": "scenario.init", "scenario": scenario}))
        .expect_err("unknown model action must fail closed");
    assert!(error.to_string().contains("evaluation failed"));
    drop(invalid);

    let mut duplicate = Machine::boot().expect("machine should boot");
    let mut scenario =
        duplicate.compile_scenario(COUNTER_SCENARIO).expect("scenario should compile");
    scenario["completion"]["id"] = scenario["transitions"][0]["id"].clone();
    duplicate.start_case("duplicate", "seed").expect("case should start");
    let error = duplicate
        .dispatch(&json!({"kind": "scenario.init", "scenario": scenario}))
        .expect_err("duplicate rule ids must fail closed");
    assert!(error.to_string().contains("evaluation failed"));
}

#[test]
fn invariant_failures_remain_sticky_after_the_model_recovers() {
    let mut machine = Machine::boot().expect("machine should boot");
    let mut scenario = machine.compile_scenario(COUNTER_SCENARIO).expect("scenario should compile");
    scenario["invariants"][0]["predicate"] = json!({
        "op": "ne",
        "left": {"kind": "model", "path": ["status"]},
        "right": {"kind": "literal", "value": "running"}
    });
    machine.start_case("sticky", "seed").expect("case should start");
    machine
        .dispatch(&json!({"kind": "scenario.init", "scenario": scenario}))
        .expect("scenario should initialize");

    let events = COUNTER_EVENTS
        .lines()
        .map(|line| serde_json::from_str(line).expect("fixture event must be JSON"))
        .collect::<Vec<serde_json::Value>>();
    let failed = machine
        .dispatch(&json!({"kind": "scenario.event", "event": events[0]}))
        .expect("event should be ingested");
    assert_eq!(failed["assertions"][0]["passed"], false);
    machine
        .dispatch(&json!({"kind": "scenario.event", "event": events[1]}))
        .expect("event should be ingested");
    let recovered = machine
        .dispatch(&json!({"kind": "scenario.event", "event": events[2]}))
        .expect("event should be ingested");
    assert_eq!(recovered["assertions"][0]["passed"], true);

    let final_decision = machine
        .dispatch(&json!({"kind": "scenario.finalize", "logicalTime": 3}))
        .expect("scenario should finalize");
    assert_eq!(final_decision["assertions"][0]["passed"], false);
    assert_eq!(final_decision["verdict"]["status"], "fail");
}

#[test]
fn fresh_machine_replays_an_acknowledged_prefix_and_can_continue() {
    let (_scenario, prefix, expected_state) = acknowledged_prefix(2, false);
    assert_eq!(expected_state.effect_count, 1, "fixture includes one fault proposal");

    let mut replacement = Machine::boot().expect("replacement machine should boot fresh");
    let recovered = replacement
        .restore_acknowledged_prefix("recovery-case", "seed-41", &prefix, &expected_state)
        .expect("acknowledged decisions should reconstruct exact semantic state");
    assert_eq!(recovered, expected_state);

    // Recovery did not need an opaque Janet heap and did not finalize the case.
    // It can therefore accept the next source-owned sequence exactly once.
    let tail = counter_events().remove(2);
    let decision = replacement
        .dispatch(
            &serde_json::to_value(ScenarioDispatch::Event { event: tail })
                .expect("tail dispatch should encode"),
        )
        .expect("recovered case should remain resumable");
    assert_eq!(decision["model"]["status"], "complete");
}

#[test]
fn recovery_rejects_an_unsupported_replay_schema_with_the_supported_version() {
    let (_scenario, mut prefix, expected_state) = acknowledged_prefix(1, false);
    prefix[0].schema_version = REPLAY_SCHEMA_VERSION + 1;

    let mut replacement = Machine::boot().expect("replacement machine should boot fresh");
    let error = replacement
        .restore_acknowledged_prefix("recovery-case", "seed-41", &prefix, &expected_state)
        .expect_err("an unsupported replay schema must fail closed");

    assert!(
        error.to_string().contains(&format!("schema version is not {REPLAY_SCHEMA_VERSION}")),
        "diagnostic must name the schema Judy accepts: {error}"
    );
}

#[test]
fn recovery_rejects_a_changed_decision_and_changed_semantic_state() {
    let (scenario, prefix, expected_state) = acknowledged_prefix(2, false);
    let mut changed_prefix = prefix.clone();
    changed_prefix[1].decision.model["status"] = json!("forged");
    let mut replacement = Machine::boot().expect("replacement machine should boot fresh");
    let error = replacement
        .restore_acknowledged_prefix("recovery-case", "seed-41", &changed_prefix, &expected_state)
        .expect_err("a structurally changed recorded decision must fail");
    assert!(error.to_string().contains("differs structurally"));
    drop(replacement);

    // The expected model remains schema-valid, so this specifically exercises
    // exact replay-state equality rather than superficial state validation.
    let mut changed_state = expected_state;
    changed_state.model["unacknowledged"] = json!(true);
    changed_state
        .validate(&scenario, "recovery-case", "seed-41")
        .expect("changed model is still structurally valid state");
    let mut replacement = Machine::boot().expect("second replacement should boot fresh");
    let error = replacement
        .restore_acknowledged_prefix("recovery-case", "seed-41", &prefix, &changed_state)
        .expect_err("unreproduced semantic state must fail");
    assert!(error.to_string().contains("semantic state differs"));
}

#[test]
fn fresh_machine_validates_a_published_terminal_checkpoint() {
    let (_scenario, prefix, expected_state) = acknowledged_prefix(3, true);
    assert!(expected_state.finalized);

    let mut replacement = Machine::boot().expect("replacement machine should boot fresh");
    let recovered = replacement
        .restore_acknowledged_prefix("recovery-case", "seed-41", &prefix, &expected_state)
        .expect("a final published record should reconstruct terminal state");
    assert_eq!(recovered, expected_state);
    assert!(recovered.finalized);
    drop(replacement);

    let mut mismatched_state = expected_state;
    mismatched_state.finalized = false;
    let mut replacement = Machine::boot().expect("second replacement should boot fresh");
    let error = replacement
        .restore_acknowledged_prefix("recovery-case", "seed-41", &prefix, &mismatched_state)
        .expect_err("terminal tape and checkpoint state must agree");
    assert!(error.to_string().contains("finalization status"));
}

#[test]
fn recovery_rejects_finalize_before_the_end_of_the_prefix() {
    let (_scenario, mut prefix, expected_state) = acknowledged_prefix(3, true);
    let trailing = prefix[3].clone();
    prefix.push(trailing);
    prefix.last_mut().expect("trailing record exists").sequence = 5;

    let mut replacement = Machine::boot().expect("replacement machine should boot fresh");
    let error = replacement
        .restore_acknowledged_prefix("recovery-case", "seed-41", &prefix, &expected_state)
        .expect_err("finalize must be the final acknowledged record");
    assert!(error.to_string().contains("final acknowledged record"));
}
