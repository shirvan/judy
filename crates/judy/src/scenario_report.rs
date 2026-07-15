//! Final, host-owned facts shared by Judy's human report renderers.
//!
//! This module does not evaluate Janet predicates or decide whether a run
//! passes. It joins the already validated scenario declaration, accepted event
//! decisions, host conclusion, and replay proof into one bounded value. Both
//! the terminal and HTML views consume that value so presentation cannot drift
//! into a second correctness engine.

use judy_schema::{
    EventMatcher, GenericScenario, ModelUpdate, NormalizedEvent, ObligationStatus, Predicate,
    ScenarioDecision, TemporalCounterexample, TemporalRule, TracePoint, ValueRef,
};

/// Host-derived persistence state displayed with a finalized run.
///
/// A tagged enum makes impossible combinations unrepresentable. In
/// particular, a first durable invocation cannot be mislabeled as a recovery,
/// and an ephemeral run cannot claim reconstructed decisions.
#[derive(Clone, Debug, serde::Serialize)]
#[serde(tag = "mode", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum RecoverySummary {
    /// No ledger was requested; process loss cannot resume this run.
    Ephemeral,
    /// This invocation created a new durable checkpoint lineage.
    FreshDurable {
        /// CLI-supplied ledger path, retained only as operational metadata.
        ledger_path: String,
        /// Last checkpoint published by this invocation.
        final_checkpoint_id: String,
        /// Publications made by this invocation, not the lineage total.
        checkpoints_published_this_invocation: u64,
    },
    /// This invocation reconstructed an already published checkpoint.
    RecoveredDurable {
        /// CLI-supplied ledger path, retained only as operational metadata.
        ledger_path: String,
        /// Publication used as the recovery authority at invocation start.
        recovered_checkpoint_id: String,
        /// Replay decisions reconstructed from that publication.
        recovered_decisions: u64,
        /// Checkpoint named by the publication pointer before fallback selection.
        publication_checkpoint_id: String,
        /// Number of corrupt authenticated descendants rejected during fallback.
        fallback_depth: usize,
        /// Rejected checkpoint identities in publication-to-ancestor order.
        rejected_checkpoint_ids: Vec<String>,
        /// Authoritative publication when this invocation completed.
        final_checkpoint_id: String,
        /// Publications made by this invocation, not the lineage total.
        checkpoints_published_this_invocation: u64,
    },
}

/// Host-derived proof facts displayed at the end of a finite or identified-source run.
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProofSummary {
    /// Identity binding both tape heads, semantic state, and optional source authority.
    pub proof_id: String,
    /// Identity binding scenario, case, seed, runtime, and baseline.
    pub run_id: String,
    /// Digest of the validated scenario declaration.
    pub scenario_digest: String,
    /// Digest of the restricted runtime policy and source set.
    pub runtime_identity_digest: String,
    /// Digest of the pristine worker image.
    pub baseline_digest: String,
    /// Number of accepted hash-chained evidence records.
    pub evidence_records: u64,
    /// Terminal evidence tape head.
    pub evidence_hash: String,
    /// Number of exact dispatch/decision replay pairs.
    pub replay_records: u64,
    /// Terminal replay tape head.
    pub replay_hash: String,
    /// Whether a fresh worker reproduced every recorded decision.
    pub replay_verified: bool,
    /// Finite-tape logical-time watermark, when one was supplied and authenticated.
    pub source_watermark: Option<u64>,
    /// Digest of terminal semantic state, including hidden reducer counters.
    pub state_digest: String,
    /// Explicit persistence/recovery state for this invocation.
    pub recovery: RecoverySummary,
    /// Identified cursor authority used by source mode, absent for finite tapes.
    pub source: Option<SourceSummary>,
}

/// Final host-validated facts for one identified cursor source.
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceSummary {
    /// Canonical final cursor authority bound into the terminal proof ID.
    pub authority_digest: String,
    /// Digest binding run, adapter protocol, instance, generation, normalizer, event source, and bounds.
    pub identity_digest: String,
    /// Human-sized stable source instance name.
    pub instance_id: String,
    /// Source incarnation; a reset must change this value.
    pub generation: String,
    /// Explicit source-owned end position.
    pub final_ordinal: u64,
    /// Last ordinal atomically acknowledged with a real Janet checkpoint.
    pub acknowledged_ordinal: u64,
    /// Opaque resume cursor paired with the acknowledged checkpoint.
    pub acknowledged_cursor: Option<String>,
    /// Exact old deliveries suppressed during this invocation.
    pub duplicates_suppressed: u64,
    /// Out-of-order deliveries durably buffered during this invocation.
    pub deliveries_buffered: u64,
    /// Deliberate fresh-worker restorations performed during this invocation.
    pub worker_replacements: u64,
}

/// The single Rust-owned conclusion used by reports and process exit behavior.
#[derive(Clone, Debug)]
pub struct HostOutcome {
    passed: bool,
    label: &'static str,
    reason: String,
}

impl HostOutcome {
    /// Construct the authoritative green conclusion used by output and exit.
    pub fn pass(reason: impl Into<String>) -> Self {
        Self { passed: true, label: "PASS", reason: reason.into() }
    }

    /// Construct the authoritative non-green conclusion used by output and exit.
    pub fn fail(reason: impl Into<String>) -> Self {
        Self { passed: false, label: "FAIL", reason: reason.into() }
    }

    /// Construct an honest unknown result for an unclosed evidence horizon.
    pub fn inconclusive(reason: impl Into<String>) -> Self {
        Self { passed: false, label: "INCONCLUSIVE", reason: reason.into() }
    }

    /// Return the exact Boolean that controls report headlines and process logic.
    pub const fn passed(&self) -> bool {
        self.passed
    }

    /// Stable human status derived from the host-owned terminal outcome.
    pub const fn label(&self) -> &'static str {
        self.label
    }

    /// Return the host-owned explanation paired with the conclusion.
    pub fn reason(&self) -> &str {
        &self.reason
    }
}

/// One finalized report. No renderer may add facts that are absent here.
#[derive(Clone, Debug)]
pub struct RunReport {
    /// Host conclusion; renderers must not derive another verdict.
    pub outcome: HostOutcome,
    /// Validated human scenario declaration and run identity.
    pub test: TestDeclaration,
    /// Executable criteria joined to their host-validated final states.
    pub criteria: Vec<ReportCriterion>,
    /// Ordered inputs accepted by the standalone runner.
    pub supplied_events: Vec<SuppliedEvent>,
    /// Total accepted event count.
    pub events_processed: usize,
    /// Host-generated integrity facts after fresh replay.
    pub proof: ProofSummary,
}

/// Human test context copied from the validated scenario and CLI identity.
#[derive(Clone, Debug)]
pub struct TestDeclaration {
    /// Stable scenario ID.
    pub scenario_id: String,
    /// Explicit case ID.
    pub case_id: String,
    /// Explicit deterministic seed.
    pub seed: String,
    /// Bounded result heading.
    pub title: String,
    /// Bounded explanation of why the test exists.
    pub purpose: String,
    /// Declared setup facts, not independently observed facts.
    pub given: Vec<String>,
    /// Declared stimuli, not an execution transcript.
    pub when: Vec<String>,
    /// Scenario-authored limits on what the run establishes.
    pub limitations: Vec<String>,
}

/// Executable claim category used only for human labeling.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CriterionKind {
    /// Safety claim evaluated after every event and retained when failed.
    Invariant,
    /// Final state claim evaluated when the tape ends.
    Completion,
    /// Bounded ordered-behavior claim evaluated over logical time.
    Temporal,
}

impl CriterionKind {
    /// Stable human label; this does not participate in evaluation.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Invariant => "Invariant",
            Self::Completion => "Completion",
            Self::Temporal => "Temporal",
        }
    }
}

/// Host-validated final state of one declared criterion.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CriterionStatus {
    /// The criterion was satisfied.
    Pass,
    /// The criterion was violated.
    Fail,
    /// The criterion remained unresolved at the report boundary.
    Pending,
}

impl CriterionStatus {
    /// Stable human label for terminal and HTML renderers.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Fail => "FAIL",
            Self::Pending => "PENDING",
        }
    }
}

/// One executable declaration joined with its accepted final status.
#[derive(Clone, Debug)]
pub struct ReportCriterion {
    /// Invariant or completion classification.
    pub kind: CriterionKind,
    /// Stable declaration ID.
    pub id: String,
    /// The scenario declaration is authoritative for human wording.
    pub message: String,
    /// A mechanical rendering of the exact typed predicate Janet evaluated.
    pub exact_rule: String,
    /// Status supplied by the host-validated final decision.
    pub status: CriterionStatus,
    /// First bounded temporal failure, when one exists.
    pub counterexample: Option<TemporalCounterexample>,
}

/// One event supplied to the standalone runner, in accepted causal order.
#[derive(Clone, Debug)]
pub struct SuppliedEvent {
    /// Zero-based position in the accepted tape.
    pub event_index: usize,
    /// Source-provided semantic sequence.
    pub sequence: u64,
    /// Explicit logical time.
    pub logical_time: u64,
    /// Durable ordinal and cursor provenance, present only for identified sources.
    pub source_position: Option<SourcePosition>,
    /// Normalized event name.
    pub name: String,
    /// Declared input source; not proof the source is authoritative.
    pub source: String,
    /// Logical input subject.
    pub subject: String,
    /// Matched proposals returned by Janet for this input.
    pub proposed_faults: Vec<ProposedFault>,
    /// Human descriptions of accepted model updates.
    pub model_updates: Vec<String>,
    /// Human descriptions of intermediate claim states.
    pub intermediate_checks: Vec<String>,
}

/// Cursor authority attached to one acknowledged identified-source event.
#[derive(Clone, Debug)]
pub struct SourcePosition {
    /// Contiguous one-based authority position.
    pub ordinal: u64,
    /// Opaque adapter resume cursor acknowledged with the same checkpoint.
    pub cursor: String,
}

/// Fault rule match rendered strictly as proposed data, never authorization.
#[derive(Clone, Debug)]
pub struct ProposedFault {
    /// Stable fault declaration ID.
    pub id: String,
    /// Declared effect capability kind.
    pub kind: String,
    /// Optional declared logical target.
    pub target: Option<String>,
}

/// Collects the declaration and event facts until a host conclusion exists.
#[derive(Debug)]
pub struct RunReportBuilder {
    test: TestDeclaration,
    declared_criteria: Vec<DeclaredCriterion>,
    supplied_events: Vec<SuppliedEvent>,
}

#[derive(Debug)]
struct DeclaredCriterion {
    kind: CriterionKind,
    id: String,
    message: String,
    exact_rule: String,
}

impl RunReportBuilder {
    /// Snapshot validated declaration wording before the scenario is moved.
    ///
    /// Predicates are mechanically described; no criterion is evaluated here.
    pub fn new(scenario: &GenericScenario, case_id: &str, seed: &str) -> Self {
        let mut declared_criteria = scenario
            .invariants
            .iter()
            .map(|criterion| DeclaredCriterion {
                kind: CriterionKind::Invariant,
                id: criterion.id.clone(),
                message: criterion.message.clone(),
                exact_rule: describe_predicate(&criterion.predicate),
            })
            .collect::<Vec<_>>();
        declared_criteria.push(DeclaredCriterion {
            kind: CriterionKind::Completion,
            id: scenario.completion.id.clone(),
            message: scenario.completion.message.clone(),
            exact_rule: describe_predicate(&scenario.completion.predicate),
        });
        declared_criteria.extend(scenario.temporal_claims.iter().map(|criterion| {
            DeclaredCriterion {
                kind: CriterionKind::Temporal,
                id: criterion.id.clone(),
                message: criterion.message.clone(),
                exact_rule: describe_temporal(&criterion.rule),
            }
        }));
        Self {
            test: TestDeclaration {
                scenario_id: scenario.id.clone(),
                case_id: case_id.to_owned(),
                seed: seed.to_owned(),
                title: scenario.presentation.title.clone(),
                purpose: scenario.presentation.purpose.clone(),
                given: scenario.presentation.given.clone(),
                when: scenario.presentation.when.clone(),
                limitations: scenario.presentation.limitations.clone(),
            },
            declared_criteria,
            supplied_events: Vec::new(),
        }
    }

    /// Append one already host-validated input/decision as report provenance.
    ///
    /// The event remains labeled supplied input. A proposed effect remains a
    /// match only and is not promoted to authorization or observation.
    pub fn event(
        &mut self,
        event_index: usize,
        event: &NormalizedEvent,
        decision: &ScenarioDecision,
    ) {
        self.record_event(event_index, event, decision, None);
    }

    /// Append one cursor-authoritative source input/decision as report provenance.
    pub fn source_event(
        &mut self,
        event_index: usize,
        ordinal: u64,
        cursor: &str,
        event: &NormalizedEvent,
        decision: &ScenarioDecision,
    ) {
        self.record_event(
            event_index,
            event,
            decision,
            Some(SourcePosition { ordinal, cursor: cursor.to_owned() }),
        );
    }

    fn record_event(
        &mut self,
        event_index: usize,
        event: &NormalizedEvent,
        decision: &ScenarioDecision,
        source_position: Option<SourcePosition>,
    ) {
        self.supplied_events.push(SuppliedEvent {
            event_index,
            sequence: event.sequence,
            logical_time: event.logical_time,
            source_position,
            name: event.name.clone(),
            source: event.source.clone(),
            subject: event.subject.clone(),
            proposed_faults: decision
                .effects
                .iter()
                .map(|proposal| ProposedFault {
                    id: proposal.fault_id.clone(),
                    kind: proposal.effect.kind.clone(),
                    target: proposal.effect.target.clone(),
                })
                .collect(),
            model_updates: decision.model_updates.iter().map(describe_update).collect(),
            intermediate_checks: describe_checks(decision),
        });
    }

    /// Join final statuses to declarations after the runner validated their IDs.
    ///
    /// Returned messages always come from the scenario declaration. Janet's
    /// result can provide status but cannot replace the human test contract.
    pub fn finish(
        self,
        events_processed: usize,
        result: &ScenarioDecision,
        proof: ProofSummary,
        outcome: HostOutcome,
    ) -> Result<RunReport, &'static str> {
        let mut statuses = result
            .assertions
            .iter()
            .map(|assertion| {
                (
                    assertion.id.as_str(),
                    (
                        if assertion.passed {
                            CriterionStatus::Pass
                        } else {
                            CriterionStatus::Fail
                        },
                        None,
                    ),
                )
            })
            .collect::<std::collections::BTreeMap<_, _>>();
        for obligation in &result.obligations {
            let status = match obligation.status {
                ObligationStatus::Satisfied => CriterionStatus::Pass,
                ObligationStatus::Violated => CriterionStatus::Fail,
                ObligationStatus::Pending => CriterionStatus::Pending,
            };
            statuses.insert(obligation.id.as_str(), (status, obligation.counterexample.clone()));
        }
        let mut criteria = Vec::with_capacity(self.declared_criteria.len());
        for declaration in self.declared_criteria {
            let (status, counterexample) = statuses
                .remove(declaration.id.as_str())
                .ok_or("final result omitted a declared report criterion")?;
            criteria.push(ReportCriterion {
                kind: declaration.kind,
                id: declaration.id,
                message: declaration.message,
                exact_rule: declaration.exact_rule,
                status,
                counterexample,
            });
        }
        if !statuses.is_empty() {
            return Err("final result contained an undeclared report criterion");
        }
        Ok(RunReport {
            outcome,
            test: self.test,
            criteria,
            supplied_events: self.supplied_events,
            events_processed,
            proof,
        })
    }
}

fn describe_checks(decision: &ScenarioDecision) -> Vec<String> {
    decision
        .assertions
        .iter()
        .map(|assertion| {
            format!(
                "{} invariant {} — {}",
                if assertion.passed { "PASS" } else { "FAIL" },
                assertion.id,
                assertion.message
            )
        })
        .chain(decision.obligations.iter().map(|obligation| {
            let status = match obligation.status {
                ObligationStatus::Pending => "PENDING",
                ObligationStatus::Satisfied => "PASS",
                ObligationStatus::Violated => "FAIL",
            };
            format!("{status} obligation {} — {}", obligation.id, obligation.message)
        }))
        .collect()
}

/// Render one temporal rule from its typed operands without paraphrasing it.
fn describe_temporal(rule: &TemporalRule) -> String {
    match rule {
        TemporalRule::Always { predicate } => {
            format!("always ({})", describe_predicate(predicate))
        }
        TemporalRule::Eventually { after, predicate, within } => format!(
            "eventually{} ({}) within {within}",
            after.as_ref().map_or_else(String::new, |matcher| {
                format!(" after {}", describe_matcher(matcher))
            }),
            describe_predicate(predicate)
        ),
        TemporalRule::Precedes { before, after } => {
            format!("{} strictly precedes {}", describe_matcher(before), describe_matcher(after))
        }
        TemporalRule::Quiescent { after, forbidden, duration } => format!(
            "after {}, no {} for {duration}",
            describe_matcher(after),
            describe_matcher(forbidden)
        ),
    }
}

fn describe_matcher(matcher: &EventMatcher) -> String {
    let mut parts = vec![format!("name={}", matcher.name)];
    if let Some(source) = &matcher.source {
        parts.push(format!("source={source}"));
    }
    if let Some(subject) = &matcher.subject {
        parts.push(format!("subject={subject}"));
    }
    if let Some(phase) = &matcher.phase {
        parts.push(format!("phase={phase}"));
    }
    if let Some(attempt) = matcher.attempt {
        parts.push(format!("attempt={attempt}"));
    }
    parts.join(", ")
}

/// Compact proof position used by terminal and HTML counterexample views.
pub fn describe_trace_point(point: &TracePoint) -> String {
    point.event_sequence.map_or_else(
        || format!("watermark/start at t={}", point.logical_time),
        |sequence| format!("event #{sequence} at t={}", point.logical_time),
    )
}

fn describe_update(update: &ModelUpdate) -> String {
    match update {
        ModelUpdate::Set { path, value } => format!("set {} = {value}", display_path(path)),
        ModelUpdate::Copy { path, value } => format!("copy {} = {value}", display_path(path)),
        ModelUpdate::Increment { path, value } => {
            format!("increment {} -> {value}", display_path(path))
        }
        ModelUpdate::Remove { path } => format!("remove {}", display_path(path)),
    }
}

/// Render the executable predicate without weakening or paraphrasing it.
fn describe_predicate(predicate: &Predicate) -> String {
    match predicate {
        Predicate::All { predicates } => join_predicates(predicates, " AND "),
        Predicate::Any { predicates } => join_predicates(predicates, " OR "),
        Predicate::Not { predicate } => format!("NOT ({})", describe_predicate(predicate)),
        Predicate::Exists { value } => format!("exists({})", describe_value_ref(value)),
        Predicate::Eq { left, right } => comparison(left, "==", right),
        Predicate::Ne { left, right } => comparison(left, "!=", right),
        Predicate::Lt { left, right } => comparison(left, "<", right),
        Predicate::Le { left, right } => comparison(left, "<=", right),
        Predicate::Gt { left, right } => comparison(left, ">", right),
        Predicate::Ge { left, right } => comparison(left, ">=", right),
    }
}

fn join_predicates(predicates: &[Predicate], separator: &str) -> String {
    let parts = predicates.iter().map(describe_predicate).collect::<Vec<_>>();
    format!("({})", parts.join(separator))
}

fn comparison(left: &ValueRef, operator: &str, right: &ValueRef) -> String {
    format!("{} {operator} {}", describe_value_ref(left), describe_value_ref(right))
}

fn describe_value_ref(value: &ValueRef) -> String {
    match value {
        ValueRef::Literal { value } => value.to_string(),
        ValueRef::Model { path } => format!("model.{}", display_path(path)),
        ValueRef::Event { path } => format!("event.{}", display_path(path)),
    }
}

fn display_path(path: &[String]) -> String {
    path.join(".")
}
