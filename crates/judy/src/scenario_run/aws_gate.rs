//! Janet policy gate for Judy's durable S3 post-commit boundary.
//!
//! `judy-aws` owns provider state, effect intent, and transport execution; it
//! deliberately cannot load Janet. This orchestration module converts a private
//! committed bucket token into one normalized event, asks the restricted worker
//! for policy, independently validates the exact matcher occurrence, and
//! publishes the scenario checkpoint before returning effect authority.
//!
//! The AWS journal and Judy scenario ledger remain separate authorities. This
//! module does not register AWS commits as the identified source reserved for a
//! system-under-test adapter. A later terminal Alpha proof must bind both
//! independently validated authority heads.

use std::{collections::BTreeMap, path::Path, sync::Mutex};

use judy_aws::{
    AwsRequestContext, CommitDecision, CommitGate, CommitGateError, CommittedBucket,
    ResponseLossPolicy, ResponseLossSelection,
};
use judy_schema::{NormalizedEvent, ScenarioDispatch};
use serde_json::Value;

use super::{
    RunInput, RunOptions,
    aws_gate_contract::{
        EVENT_NAME, INTENT_EVENT_NAME, commit_ordinal_from_sequence, committed_event, intent_event,
        validate_aws_fault_contract,
    },
    decision::DecisionValidator,
    prepare::{PreparedRun, prepare_run},
    proof::{ProofRecorder, encode_dispatch},
    recovery::restore_published,
    worker::WorkerClient,
};
use crate::scenario_output::OutputFormat;
/// Durable Janet-backed policy authority for committed S3 responses.
#[derive(Debug)]
pub struct ScenarioCommitGate {
    state: Mutex<GateState>,
}
/// Validated scenario-side AWS authority available to Alpha proof aggregation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AwsScenarioAuthority {
    /// Current Judy scenario checkpoint bound to the complete accepted prefix.
    pub checkpoint_id: String,
    /// Greatest dense provider commit ordinal accepted, if any.
    pub accepted_commit_ordinal: Option<u64>,
    /// Commit whose Janet proposal lacks a bound AWS effect intent.
    pub unresolved_commit_ordinal: Option<u64>,
}
/// All mutable policy/proof state protected across concurrent HTTP handlers.
#[derive(Debug)]
struct GateState {
    worker: WorkerClient,
    scenario: judy_schema::GenericScenario,
    case_id: String,
    seed: String,
    decisions: DecisionValidator,
    proof: ProofRecorder,
    durable: super::durability::DurableRun,
    fault_occurrences: BTreeMap<String, u64>,
    accepted: BTreeMap<u64, NormalizedEvent>,
    pending: BTreeMap<u64, ResponseLossSelection>,
}

/// Recovered event prefix and selections not yet bound to an AWS intent.
struct RebuiltAuthority {
    accepted: BTreeMap<u64, NormalizedEvent>,
    pending: BTreeMap<u64, ResponseLossSelection>,
}

impl ScenarioCommitGate {
    /// Compile one checked-in scenario and restore its durable accepted prefix.
    ///
    /// # Errors
    ///
    /// Returns an error unless the scenario declares only Judy's exact S3
    /// response-loss capability and the ledger can be safely initialized or
    /// reconstructed through a fresh worker.
    pub fn open(
        scenario_path: &Path,
        ledger_path: &Path,
        case_id: &str,
        seed: &str,
    ) -> Result<Self, String> {
        // `prepare_run` does not read its input tape. Reusing it keeps scenario,
        // runtime, baseline, and durable run identity identical to normal Judy
        // runs without pretending AWS is the SUT's cursor source.
        let options = RunOptions {
            scenario_path,
            input: RunInput::Events(Path::new("-")),
            case_id,
            seed,
            output_format: OutputFormat::Human,
            verbose: false,
            report_path: None,
            ledger_path: Some(ledger_path),
            watermark: None,
            replace_worker_after: None,
        };
        Self::from_prepared(prepare_run(&options)?, case_id, seed)
    }

    /// Restore or initialize the worker session after shared preparation.
    fn from_prepared(prepared: PreparedRun, case_id: &str, seed: &str) -> Result<Self, String> {
        let PreparedRun {
            executable: _,
            mut worker,
            scenario,
            budgets,
            expectations,
            mut durable,
            crash,
            run_id,
            ..
        } = prepared;
        validate_aws_fault_contract(&scenario)?;
        worker.request(
            "aws-gate-start",
            "start_case",
            [
                ("caseId", Value::String(case_id.to_owned())),
                ("seed", Value::String(seed.to_owned())),
            ],
        )?;
        let mut decisions = DecisionValidator::new(&budgets, &expectations);
        let mut durable =
            durable.take().ok_or("AWS scenario gate requires a durable Judy scenario ledger")?;
        let published = durable.load()?;
        super::reject_unauthorized_fallback(published.as_ref())?;
        let (proof, acknowledged) = if let Some(recovery) = published {
            let recovered = restore_published(
                &mut worker,
                recovery.checkpoint(),
                &scenario,
                case_id,
                seed,
                &mut decisions,
                crash,
            )?;
            if recovered.final_decision.is_some() {
                return Err("AWS scenario gate ledger is already finalized".to_owned());
            }
            (recovered.proof, recovered.acknowledged)
        } else {
            let dispatch = ScenarioDispatch::Init { scenario: Box::new(scenario.clone()) };
            let value = worker.request(
                "aws-gate-init",
                "dispatch",
                [("input", encode_dispatch(&dispatch)?)],
            )?;
            let decision = decisions.decode(value, None, None, false, false)?;
            let mut proof = ProofRecorder::new(&run_id, &budgets);
            proof.record(0, dispatch, decision)?;
            let checkpoint = proof.checkpoint()?;
            let semantic_state =
                worker.scenario_state("aws-gate-init-state", &scenario, case_id, seed)?;
            durable.publish(&checkpoint, &semantic_state)?;
            (proof, Vec::new())
        };
        let RebuiltAuthority { accepted, pending } = rebuild_authority(acknowledged, &scenario)?;
        let fault_occurrences = scenario
            .faults
            .iter()
            .map(|fault| (fault.id.clone(), u64::from(fault.occurrence)))
            .collect();
        Ok(Self {
            state: Mutex::new(GateState {
                worker,
                scenario,
                case_id: case_id.to_owned(),
                seed: seed.to_owned(),
                decisions,
                proof,
                durable,
                fault_occurrences,
                accepted,
                pending,
            }),
        })
    }

    /// Return the current validated checkpoint and any unresolved selection.
    pub fn authority(&self) -> Result<AwsScenarioAuthority, String> {
        let state =
            self.state.lock().map_err(|_| "AWS scenario gate state was poisoned".to_owned())?;
        let accepted_commit_ordinal = state
            .accepted
            .values()
            .filter(|event| event.name == EVENT_NAME)
            .map(|event| commit_ordinal_from_sequence(event.sequence))
            .next_back()
            .transpose()?;
        let authority = AwsScenarioAuthority {
            checkpoint_id: state.durable.current_checkpoint_id()?.to_owned(),
            accepted_commit_ordinal,
            unresolved_commit_ordinal: state.pending.first_key_value().map(|(ordinal, _)| *ordinal),
        };
        drop(state);
        Ok(authority)
    }

    /// Return the immutable AWS manifest capability derived from the scenario.
    pub fn response_loss_policy(&self) -> Result<ResponseLossPolicy, String> {
        let state =
            self.state.lock().map_err(|_| "AWS scenario gate state was poisoned".to_owned())?;
        let fault = state
            .scenario
            .faults
            .first()
            .ok_or("validated AWS scenario lost its fault declaration")?;
        let policy = ResponseLossPolicy {
            fault_id: fault.id.clone(),
            occurrence: u64::from(fault.occurrence),
        };
        drop(state);
        Ok(policy)
    }
}

/// Reconstruct unresolved cross-ledger selections from verified replay pairs.
fn rebuild_authority(
    acknowledged: Vec<(NormalizedEvent, judy_schema::ScenarioDecision)>,
    scenario: &judy_schema::GenericScenario,
) -> Result<RebuiltAuthority, String> {
    let mut accepted = BTreeMap::new();
    let mut pending = BTreeMap::new();
    for (event, decision) in acknowledged {
        if event.name == EVENT_NAME {
            if let [proposal] = decision.effects.as_slice() {
                let occurrence = scenario
                    .faults
                    .iter()
                    .find(|fault| fault.id == proposal.fault_id)
                    .map(|fault| u64::from(fault.occurrence))
                    .ok_or("recovered AWS proposal has no declaration occurrence")?;
                pending.insert(
                    commit_ordinal_from_sequence(event.sequence)?,
                    ResponseLossSelection { fault_id: proposal.fault_id.clone(), occurrence },
                );
            }
        } else if event.name == INTENT_EVENT_NAME {
            let ordinal = event
                .data
                .get("commitOrdinal")
                .and_then(Value::as_u64)
                .ok_or("recovered AWS effect intent omitted commitOrdinal")?;
            pending
                .remove(&ordinal)
                .ok_or("recovered AWS effect intent has no preceding response-loss proposal")?;
        }
        accepted.insert(event.sequence, event);
    }
    Ok(RebuiltAuthority { accepted, pending })
}

impl CommitGate for ScenarioCommitGate {
    fn after_create_commit(
        &self,
        context: &AwsRequestContext,
        committed: &CommittedBucket,
    ) -> Result<CommitDecision, CommitGateError> {
        self.decide(context, committed).map_err(CommitGateError::Rejected)
    }

    fn response_loss_intent_recorded(
        &self,
        context: &AwsRequestContext,
        committed: &CommittedBucket,
        selection: &ResponseLossSelection,
        effect_id: &str,
    ) -> Result<(), CommitGateError> {
        self.record_intent(context, committed, selection, effect_id)
            .map_err(CommitGateError::Rejected)
    }
}

impl ScenarioCommitGate {
    /// Reduce, validate, and durably acknowledge one exact provider commit.
    fn decide(
        &self,
        context: &AwsRequestContext,
        committed: &CommittedBucket,
    ) -> Result<CommitDecision, String> {
        let mut state =
            self.state.lock().map_err(|_| "AWS scenario gate state was poisoned".to_owned())?;
        let event = committed_event(context, committed)?;
        if let Some(previous) = state.accepted.get(&event.sequence) {
            if previous == &event {
                return Err(format!(
                    "AWS commit ordinal {} was already reduced; Judy will not retroactively deliver or re-authorize its response",
                    committed.commit_ordinal()
                ));
            }
            return Err(format!(
                "AWS commit ordinal {} was rebound to different evidence",
                event.sequence
            ));
        }
        if state.accepted.last_key_value().is_some_and(|(last, _)| event.sequence <= *last) {
            return Err(format!(
                "AWS commit ordinal {} did not advance the durable scenario prefix",
                event.sequence
            ));
        }

        let dispatch = ScenarioDispatch::Event { event: event.clone() };
        let input = encode_dispatch(&dispatch)?;
        let value = state.worker.request(
            &format!("aws-commit-{}", event.sequence),
            "dispatch",
            [("input", input)],
        )?;
        let decision =
            state.decisions.decode(value, Some(event.sequence), Some(&event), false, true)?;
        state.proof.record(event.logical_time, dispatch, decision.clone())?;

        // Proof/state publication precedes returning a selection. A crash after
        // publication but before the AWS effect intent leaves accepted policy
        // evidence yet no executor authority; recovery must not apply it to a
        // later retry.
        let scenario = state.scenario.clone();
        let case_id = state.case_id.clone();
        let seed = state.seed.clone();
        let checkpoint = state.proof.checkpoint()?;
        let semantic_state =
            state.worker.scenario_state("aws-gate-checkpoint", &scenario, &case_id, &seed)?;
        state.durable.publish(&checkpoint, &semantic_state)?;
        state.accepted.insert(event.sequence, event);

        let result = match decision.effects.as_slice() {
            [] => Ok(CommitDecision::Deliver),
            [proposal] => {
                let occurrence = state
                    .fault_occurrences
                    .get(&proposal.fault_id)
                    .copied()
                    .ok_or("validated fault proposal has no declaration occurrence")?;
                let selection =
                    ResponseLossSelection { fault_id: proposal.fault_id.clone(), occurrence };
                state.pending.insert(committed.commit_ordinal(), selection.clone());
                Ok(CommitDecision::LoseResponse(selection))
            }
            _ => Err("AWS commit produced more than one effect proposal".to_owned()),
        };
        drop(state);
        result
    }

    /// Bind the AWS ledger's durable effect identity before any socket action.
    fn record_intent(
        &self,
        context: &AwsRequestContext,
        committed: &CommittedBucket,
        selection: &ResponseLossSelection,
        effect_id: &str,
    ) -> Result<(), String> {
        let mut state =
            self.state.lock().map_err(|_| "AWS scenario gate state was poisoned".to_owned())?;
        let ordinal = committed.commit_ordinal();
        let expected = state
            .pending
            .get(&ordinal)
            .ok_or("AWS effect intent has no unresolved Janet selection")?;
        if expected != selection {
            return Err(
                "AWS effect intent selection differs from Janet's durable proposal".to_owned()
            );
        }
        let event = intent_event(context, committed, selection, effect_id)?;
        if state.accepted.contains_key(&event.sequence) {
            return Err("AWS effect intent was already bound; replay cannot execute it".to_owned());
        }
        let dispatch = ScenarioDispatch::Event { event: event.clone() };
        let value = state.worker.request(
            &format!("aws-intent-{ordinal}"),
            "dispatch",
            [("input", encode_dispatch(&dispatch)?)],
        )?;
        let decision =
            state.decisions.decode(value, Some(event.sequence), Some(&event), false, true)?;
        if !decision.effects.is_empty() {
            return Err("effect-intent evidence unexpectedly proposed another effect".to_owned());
        }
        state.proof.record(event.logical_time, dispatch, decision)?;
        let checkpoint = state.proof.checkpoint()?;
        let scenario = state.scenario.clone();
        let case_id = state.case_id.clone();
        let seed = state.seed.clone();
        let semantic_state =
            state.worker.scenario_state("aws-intent-checkpoint", &scenario, &case_id, &seed)?;
        state.durable.publish(&checkpoint, &semantic_state)?;
        state.accepted.insert(event.sequence, event);
        state.pending.remove(&ordinal);
        drop(state);
        Ok(())
    }
}
