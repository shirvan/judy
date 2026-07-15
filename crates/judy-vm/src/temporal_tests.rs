//! Differential tests for the bounded temporal evaluator.
//!
//! Janet is incremental and checkpoint-friendly. The reference code below is
//! intentionally an obvious batch scan over the complete trace: it shares no
//! temporal transition helpers with Janet and is deliberately inefficient.

use std::collections::BTreeMap;

use judy_schema::{
    CounterexampleCause, EventMatcher, GenericScenario, NormalizedEvent, ObligationStatus,
    Predicate, REPLAY_SCHEMA_VERSION, ReplayEnvelope, ScenarioDecision, ScenarioDispatch,
    TemporalClaim, TemporalRule, ValueRef,
};
use serde_json::{Value, json};

use crate::Machine;

const TEMPORAL_SCENARIO: &str = include_str!("../../../janet/scenarios/temporal.janet");

#[derive(Clone, Debug)]
enum Step {
    Event(NormalizedEvent),
    Watermark(u64),
}

#[derive(Clone, Debug)]
struct Frame {
    event: NormalizedEvent,
    post_model: Value,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Expected {
    status: ObligationStatus,
    cause: Option<CounterexampleCause>,
}

#[test]
fn all_four_temporal_operators_reach_a_sound_pass() {
    let steps = vec![
        event(1, 1, "commit"),
        event(2, 1, "trigger"),
        event(3, 2, "ready"),
        Step::Watermark(4),
    ];
    let (scenario, frames, decision) = execute(&steps, 4);
    compare_reference(&scenario, &frames, &steps, 4, &decision);
    assert_eq!(
        decision.verdict.expect("final verdict").status,
        judy_schema::ProposedVerdictStatus::Pass
    );
}

#[test]
fn temporal_counterexamples_cover_every_failure_cause() {
    let cases = [
        vec![event(1, 0, "ready"), event(2, 1, "drift"), Step::Watermark(2)],
        vec![event(1, 0, "commit"), event(2, 0, "trigger"), Step::Watermark(2)],
    ];
    let mut observed_causes = Vec::new();
    for steps in cases {
        let (scenario, frames, decision) = execute(&steps, 2);
        compare_reference(&scenario, &frames, &steps, 2, &decision);
        observed_causes.extend(
            decision.obligations.iter().filter_map(|obligation| {
                obligation.counterexample.as_ref().map(|value| value.cause)
            }),
        );
    }
    for cause in [
        CounterexampleCause::PredicateFalse,
        CounterexampleCause::DeadlineExpired,
        CounterexampleCause::MissingPredecessor,
        CounterexampleCause::ForbiddenEvent,
    ] {
        assert!(observed_causes.contains(&cause), "missing counterexample cause {cause:?}");
    }
}

#[test]
fn watermark_closes_equal_time_and_early_horizons_stay_pending() {
    let mut machine = Machine::boot().expect("machine boots");
    let scenario_value = machine.compile_scenario(TEMPORAL_SCENARIO).expect("scenario compiles");
    let scenario: GenericScenario = serde_json::from_value(scenario_value.clone()).expect("typed");
    machine.start_case("watermark", "seed").expect("case starts");
    dispatch(&mut machine, ScenarioDispatch::Init { scenario: Box::new(scenario) });
    dispatch(&mut machine, unwrap_event(event(1, 0, "trigger")));
    let watermark = dispatch(&mut machine, ScenarioDispatch::Watermark { logical_time: 1 });
    assert_eq!(obligation(&watermark, "eventually-ready").status, ObligationStatus::Pending);

    let error = machine
        .dispatch(&json!({"kind":"scenario.event","event":{
            "schemaVersion": 1,"sequence":2,"logicalTime":1,"source":"test",
            "subject":"case","name":"ready","data":{}}}))
        .expect_err("watermark must reject a later equal-time event");
    assert!(error.to_string().contains("evaluation failed"));

    // Strict decoding also proves the complete temporal automata are present in
    // checkpoint state rather than hidden only in Janet heap memory.
    let state = machine
        .scenario_state(
            &serde_json::from_value(scenario_value).expect("typed scenario"),
            "watermark",
            "seed",
        )
        .expect("state validates");
    assert_eq!(state.watermark_time, Some(1));
    assert_eq!(state.temporal_states.len(), 4);
}

#[test]
fn exhaustive_small_traces_match_the_obvious_batch_reference() {
    let names = ["commit", "trigger", "ready", "drift"];
    let mut traces = vec![Vec::new()];
    for first in names {
        traces.push(vec![event(1, 0, first)]);
        for second in names {
            traces.push(vec![event(1, 0, first), event(2, 0, second)]);
            traces.push(vec![event(1, 0, first), event(2, 1, second)]);
        }
    }
    for mut steps in traces {
        steps.push(Step::Watermark(2));
        let (scenario, frames, decision) = execute(&steps, 2);
        compare_reference(&scenario, &frames, &steps, 2, &decision);
    }
}

#[test]
fn temporal_checkpoint_state_reconstructs_in_a_fresh_machine() {
    let mut source = Machine::boot().expect("source boots");
    let scenario: GenericScenario = serde_json::from_value(
        source.compile_scenario(TEMPORAL_SCENARIO).expect("scenario compiles"),
    )
    .expect("scenario is typed");
    source.start_case("restore", "seed").expect("case starts");
    let mut prefix = Vec::new();
    record(
        &mut source,
        &mut prefix,
        0,
        ScenarioDispatch::Init { scenario: Box::new(scenario.clone()) },
    );
    for step in [event(1, 1, "commit"), event(2, 1, "trigger"), event(3, 2, "ready")] {
        let Step::Event(event) = step else { unreachable!("fixture event") };
        let logical_time = event.logical_time;
        record(&mut source, &mut prefix, logical_time, ScenarioDispatch::Event { event });
    }
    record(&mut source, &mut prefix, 4, ScenarioDispatch::Watermark { logical_time: 4 });
    let expected =
        source.scenario_state(&scenario, "restore", "seed").expect("checkpoint state validates");
    drop(source);

    let mut replacement = Machine::boot().expect("replacement boots");
    let actual = replacement
        .restore_acknowledged_prefix("restore", "seed", &prefix, &expected)
        .expect("fresh replay reconstructs temporal state");
    assert_eq!(actual, expected);
}

fn execute(steps: &[Step], final_time: u64) -> (GenericScenario, Vec<Frame>, ScenarioDecision) {
    let mut machine = Machine::boot().expect("machine boots");
    let scenario: GenericScenario = serde_json::from_value(
        machine.compile_scenario(TEMPORAL_SCENARIO).expect("scenario compiles"),
    )
    .expect("scenario is typed");
    machine.start_case("temporal", "seed").expect("case starts");
    dispatch(&mut machine, ScenarioDispatch::Init { scenario: Box::new(scenario.clone()) });
    let mut frames = Vec::new();
    for step in steps {
        match step {
            Step::Event(event) => {
                let decision =
                    dispatch(&mut machine, ScenarioDispatch::Event { event: event.clone() });
                frames.push(Frame { event: event.clone(), post_model: decision.model });
            }
            Step::Watermark(logical_time) => {
                dispatch(&mut machine, ScenarioDispatch::Watermark { logical_time: *logical_time });
            }
        }
    }
    let final_decision =
        dispatch(&mut machine, ScenarioDispatch::Finalize { logical_time: final_time });
    (scenario, frames, final_decision)
}

fn dispatch(machine: &mut Machine, input: ScenarioDispatch) -> ScenarioDecision {
    let value = serde_json::to_value(input).expect("dispatch encodes");
    serde_json::from_value(machine.dispatch(&value).expect("dispatch succeeds"))
        .expect("decision is typed")
}

fn record(
    machine: &mut Machine,
    prefix: &mut Vec<ReplayEnvelope>,
    logical_time: u64,
    input: ScenarioDispatch,
) {
    let decision = dispatch(machine, input.clone());
    prefix.push(ReplayEnvelope {
        schema_version: REPLAY_SCHEMA_VERSION,
        sequence: u64::try_from(prefix.len()).expect("fixture length fits u64"),
        logical_time,
        run_id: "temporal-recovery".to_owned(),
        dispatch: input,
        decision,
    });
}

fn event(sequence: u64, logical_time: u64, name: &str) -> Step {
    Step::Event(NormalizedEvent {
        schema_version: 1,
        sequence,
        logical_time,
        source: "test".to_owned(),
        subject: "case".to_owned(),
        name: name.to_owned(),
        phase: None,
        attempt: None,
        data: BTreeMap::new(),
    })
}

fn unwrap_event(step: Step) -> ScenarioDispatch {
    let Step::Event(event) = step else { unreachable!("fixture is an event") };
    ScenarioDispatch::Event { event }
}

fn obligation<'a>(decision: &'a ScenarioDecision, id: &str) -> &'a judy_schema::ObligationUpdate {
    decision.obligations.iter().find(|value| value.id == id).expect("obligation exists")
}

fn compare_reference(
    scenario: &GenericScenario,
    frames: &[Frame],
    steps: &[Step],
    final_time: u64,
    decision: &ScenarioDecision,
) {
    let actual = decision
        .obligations
        .iter()
        .skip(1)
        .map(|value| {
            (
                value.id.as_str(),
                Expected {
                    status: value.status,
                    cause: value.counterexample.as_ref().map(|counterexample| counterexample.cause),
                },
            )
        })
        .collect::<BTreeMap<_, _>>();
    for claim in &scenario.temporal_claims {
        assert_eq!(
            actual[claim.id.as_str()],
            reference(claim, &scenario.initial_model, frames, steps, final_time),
            "claim {} diverged",
            claim.id
        );
    }
}

/// Obvious full-trace oracle. It searches the retained trace directly instead
/// of reproducing Janet's checkpoint automata.
fn reference(
    claim: &TemporalClaim,
    initial_model: &Value,
    frames: &[Frame],
    steps: &[Step],
    final_time: u64,
) -> Expected {
    match &claim.rule {
        TemporalRule::Always { predicate } => {
            let failed = !predicate_value(predicate, initial_model)
                || frames.iter().any(|frame| !predicate_value(predicate, &frame.post_model));
            expected(!failed, CounterexampleCause::PredicateFalse)
        }
        TemporalRule::Eventually { after, predicate, within } => {
            let activation = after.as_ref().map_or(Some((0, 0)), |matcher| {
                frames
                    .iter()
                    .enumerate()
                    .find(|(_, frame)| matches(matcher, &frame.event))
                    .map(|(index, frame)| (index, frame.event.logical_time))
            });
            let Some((start, time)) = activation else { return satisfied() };
            let deadline = time + within;
            let fulfilled = frames.iter().skip(start).any(|frame| {
                frame.event.logical_time <= deadline
                    && predicate_value(predicate, &frame.post_model)
            });
            if fulfilled {
                satisfied()
            } else if closes(steps, deadline, final_time) {
                violated(CounterexampleCause::DeadlineExpired)
            } else {
                pending()
            }
        }
        TemporalRule::Precedes { before, after } => {
            let orphan = frames.iter().enumerate().any(|(index, frame)| {
                matches(after, &frame.event)
                    && !frames[..index].iter().any(|prior| matches(before, &prior.event))
            });
            expected(!orphan, CounterexampleCause::MissingPredecessor)
        }
        TemporalRule::Quiescent { after, forbidden, duration } => {
            let Some((index, activation)) =
                frames.iter().enumerate().find(|(_, frame)| matches(after, &frame.event))
            else {
                return satisfied();
            };
            let deadline = activation.event.logical_time + duration;
            let forbidden = frames.iter().skip(index + 1).any(|frame| {
                frame.event.logical_time <= deadline && matches(forbidden, &frame.event)
            });
            if forbidden {
                violated(CounterexampleCause::ForbiddenEvent)
            } else if closes(steps, deadline, final_time) {
                satisfied()
            } else {
                pending()
            }
        }
    }
}

fn closes(steps: &[Step], deadline: u64, final_time: u64) -> bool {
    steps.iter().any(|step| match step {
        Step::Watermark(time) => *time >= deadline,
        Step::Event(event) => event.logical_time > deadline,
    }) || final_time >= deadline
}

fn matches(matcher: &EventMatcher, event: &NormalizedEvent) -> bool {
    matcher.name == event.name
        && matcher.source.as_ref().is_none_or(|value| value == &event.source)
        && matcher.subject.as_ref().is_none_or(|value| value == &event.subject)
        && matcher.phase == event.phase
        && matcher.attempt == event.attempt
        && matcher.data_equals.iter().all(|(key, value)| event.data.get(key) == Some(value))
}

fn predicate_value(predicate: &Predicate, model: &Value) -> bool {
    match predicate {
        Predicate::All { predicates } => {
            predicates.iter().all(|value| predicate_value(value, model))
        }
        Predicate::Any { predicates } => {
            predicates.iter().any(|value| predicate_value(value, model))
        }
        Predicate::Not { predicate } => !predicate_value(predicate, model),
        Predicate::Exists { value } => resolve(value, model).is_some(),
        Predicate::Eq { left, right } => resolve(left, model) == resolve(right, model),
        Predicate::Ne { left, right } => resolve(left, model) != resolve(right, model),
        Predicate::Lt { left, right } => integers(left, right, model).is_some_and(|(a, b)| a < b),
        Predicate::Le { left, right } => integers(left, right, model).is_some_and(|(a, b)| a <= b),
        Predicate::Gt { left, right } => integers(left, right, model).is_some_and(|(a, b)| a > b),
        Predicate::Ge { left, right } => integers(left, right, model).is_some_and(|(a, b)| a >= b),
    }
}

fn resolve<'a>(value: &'a ValueRef, model: &'a Value) -> Option<&'a Value> {
    match value {
        ValueRef::Literal { value } => Some(value),
        ValueRef::Model { path } => path.iter().try_fold(model, |current, key| current.get(key)),
        ValueRef::Event { .. } => None,
    }
}

fn integers(left: &ValueRef, right: &ValueRef, model: &Value) -> Option<(i64, i64)> {
    Some((resolve(left, model)?.as_i64()?, resolve(right, model)?.as_i64()?))
}

const fn expected(pass: bool, cause: CounterexampleCause) -> Expected {
    if pass { satisfied() } else { violated(cause) }
}

const fn satisfied() -> Expected {
    Expected { status: ObligationStatus::Satisfied, cause: None }
}
const fn pending() -> Expected {
    Expected { status: ObligationStatus::Pending, cause: None }
}
const fn violated(cause: CounterexampleCause) -> Expected {
    Expected { status: ObligationStatus::Violated, cause: Some(cause) }
}
