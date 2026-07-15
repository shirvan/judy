//! Human, machine, and artifact presentation for one standalone scenario run.
//!
//! JSONL remains streaming and byte-stable. Human facts are buffered into one
//! host-owned [`RunReport`] and rendered only after final validation and exact
//! fresh-worker replay. The terminal and HTML views therefore arrange the same
//! facts instead of independently interpreting Janet decisions.

use std::io::Write;
use std::path::{Path, PathBuf};

use clap::ValueEnum;
use judy_schema::{GenericScenario, NormalizedEvent, ScenarioDecision};
use serde::Serialize;

use crate::scenario_html;
pub use crate::scenario_report::{HostOutcome, ProofSummary};
use crate::scenario_report::{RecoverySummary, RunReport, RunReportBuilder};

/// The public standard-output presentation selected for `judy run`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, ValueEnum)]
pub enum OutputFormat {
    /// A conclusion-first report intended for a person.
    #[default]
    Human,
    /// The complete deterministic JSONL transcript intended for software.
    Json,
}

/// Coordinates stdout and an optional self-contained HTML artifact.
#[derive(Debug)]
pub struct ScenarioOutput<W> {
    writer: W,
    format: OutputFormat,
    verbose: bool,
    report_path: Option<PathBuf>,
    report: Option<RunReportBuilder>,
}

impl<W: Write> ScenarioOutput<W> {
    /// Configure views without writing or deciding any result.
    ///
    /// JSON remains streaming. Human and optional HTML views allocate a bounded
    /// report builder later in [`Self::begin`].
    pub fn new(writer: W, format: OutputFormat, verbose: bool, report_path: Option<&Path>) -> Self {
        Self {
            writer,
            format,
            verbose,
            report_path: report_path.map(Path::to_path_buf),
            report: None,
        }
    }

    /// Capture the validated declaration when either human view needs it.
    ///
    /// JSON-only execution leaves this empty and preserves its prior streaming
    /// behavior. Adding `--report` collects the same bounded facts without
    /// changing any JSON records written to stdout.
    pub fn begin(&mut self, scenario: &GenericScenario, case_id: &str, seed: &str) {
        if self.format == OutputFormat::Human || self.report_path.is_some() {
            self.report = Some(RunReportBuilder::new(scenario, case_id, seed));
        }
    }

    /// Accept one host-validated event/decision pair for selected views.
    ///
    /// Human/HTML facts are buffered for conclusion-first rendering; JSON writes
    /// immediately and flushes. Neither path evaluates a predicate or verdict.
    pub fn event(
        &mut self,
        event_index: usize,
        event: &NormalizedEvent,
        decision: &ScenarioDecision,
    ) -> std::io::Result<()> {
        self.record_event(event_index, None, event, decision)
    }

    /// Accept one acknowledged identified-source event with its cursor authority.
    pub fn source_event(
        &mut self,
        event_index: usize,
        ordinal: u64,
        cursor: &str,
        event: &NormalizedEvent,
        decision: &ScenarioDecision,
    ) -> std::io::Result<()> {
        self.record_event(event_index, Some((ordinal, cursor)), event, decision)
    }

    fn record_event(
        &mut self,
        event_index: usize,
        source_position: Option<(u64, &str)>,
        event: &NormalizedEvent,
        decision: &ScenarioDecision,
    ) -> std::io::Result<()> {
        if let Some(report) = &mut self.report {
            if let Some((ordinal, cursor)) = source_position {
                report.source_event(event_index, ordinal, cursor, event, decision);
            } else {
                report.event(event_index, event, decision);
            }
        }
        if self.format == OutputFormat::Json {
            write_json_line(
                &mut self.writer,
                &DecisionRecord {
                    kind: "decision",
                    event_index,
                    sequence: event.sequence,
                    source_ordinal: source_position.map(|(ordinal, _)| ordinal),
                    source_cursor: source_position.map(|(_, cursor)| cursor),
                    decision,
                },
            )?;
        }
        Ok(())
    }

    /// Render only after the runner has produced its host conclusion and proof.
    pub fn finish(
        &mut self,
        events_processed: usize,
        result: &ScenarioDecision,
        proof: &ProofSummary,
        host_outcome: &HostOutcome,
    ) -> std::io::Result<()> {
        if result.verdict.is_none() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "final result omitted its verdict",
            ));
        }

        let report = self
            .report
            .take()
            .map(|builder| {
                builder
                    .finish(events_processed, result, proof.clone(), host_outcome.clone())
                    .map_err(|message| {
                        std::io::Error::new(std::io::ErrorKind::InvalidData, message)
                    })
            })
            .transpose()?;

        // Write the requested artifact before the terminal/result record. A
        // failed artifact write is an execution error, never a scenario FAIL.
        if let Some(path) = &self.report_path {
            let report = report.as_ref().ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::InvalidData, "HTML report was not begun")
            })?;
            scenario_html::write_report(path, report).map_err(std::io::Error::other)?;
        }

        match self.format {
            OutputFormat::Human => {
                let report = report.as_ref().ok_or_else(|| {
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "human report was not begun",
                    )
                })?;
                write_terminal(&mut self.writer, report, self.verbose, self.report_path.as_deref())
            }
            OutputFormat::Json => write_json_line(
                &mut self.writer,
                &ResultRecord { kind: "result", events_processed, result, proof },
            ),
        }
    }
}

fn write_terminal(
    writer: &mut impl Write,
    report: &RunReport,
    verbose: bool,
    report_path: Option<&Path>,
) -> std::io::Result<()> {
    // Status comes only from HostOutcome. Everything below is a projection of
    // finalized facts and must never recompute that authoritative conclusion.
    let status = report.outcome.label();
    writeln!(writer, "{status} — {}", report.test.title)?;
    if !report.outcome.passed() {
        writeln!(writer, "Reason   {}", report.outcome.reason())?;
    }
    writeln!(writer)?;
    let event_noun = if report.events_processed == 1 { "event" } else { "events" };
    let input_label = if report.proof.source.is_some() { "acknowledged" } else { "supplied" };
    writeln!(
        writer,
        "Tested   {} with {} {input_label} {event_noun}",
        report.test.scenario_id, report.events_processed
    )?;
    if !report.supplied_events.is_empty() {
        let flow = report
            .supplied_events
            .iter()
            .map(|event| event.name.as_str())
            .collect::<Vec<_>>()
            .join(" → ");
        writeln!(writer, "         {flow}")?;
        if report.proof.source.is_some() {
            let authority_flow = report
                .supplied_events
                .iter()
                .filter_map(|event| {
                    event.source_position.as_ref().map(|position| {
                        format!("#{} {} {}", position.ordinal, position.cursor, event.name)
                    })
                })
                .collect::<Vec<_>>()
                .join(" → ");
            writeln!(writer, "Authority {authority_flow}")?;
        }
    }
    if let Some(watermark) = report.proof.source_watermark {
        writeln!(writer, "Closure  SUPPLIED watermark through logical time {watermark}")?;
    }
    for (index, criterion) in report.criteria.iter().enumerate() {
        let label = if index == 0 { "Criteria" } else { "        " };
        writeln!(
            writer,
            "{label} {}  {} {} — {}",
            criterion.status.label(),
            criterion.kind.label(),
            criterion.id,
            criterion.message
        )?;
        writeln!(writer, "               Exact: {}", criterion.exact_rule)?;
        if let Some(counterexample) = &criterion.counterexample {
            writeln!(
                writer,
                "               Counterexample: {:?}, {} → {}",
                counterexample.cause,
                crate::scenario_report::describe_trace_point(&counterexample.start),
                crate::scenario_report::describe_trace_point(&counterexample.end)
            )?;
        }
    }
    write_terminal_faults(writer, report)?;
    write_terminal_scope(writer, report)?;
    write_terminal_run_state(writer, &report.proof.recovery)?;
    writeln!(
        writer,
        "Proof    {} — a fresh Judy worker repeated all {} decisions and the final scenario state",
        if report.proof.replay_verified { "PASS" } else { "FAIL" },
        report.proof.replay_records
    )?;
    writeln!(
        writer,
        "         {} tamper-evident records · proof {}",
        report.proof.evidence_records,
        short(&report.proof.proof_id)
    )?;
    if let Some(path) = report_path {
        writeln!(writer, "Report  {}", path.display())?;
    }

    if !verbose {
        return Ok(());
    }

    writeln!(writer)?;
    write_terminal_details(writer, report)?;
    Ok(())
}

/// State exactly which Judy surfaces and source mechanics this run exercised.
fn write_terminal_scope(writer: &mut impl Write, report: &RunReport) -> std::io::Result<()> {
    if let Some(source) = &report.proof.source {
        writeln!(
            writer,
            "Source   COMPLETE  {} generation {} · ordinal {}/{} · cursor {}",
            source.instance_id,
            source.generation,
            source.acknowledged_ordinal,
            source.final_ordinal,
            source.acknowledged_cursor.as_deref().unwrap_or("none")
        )?;
        writeln!(
            writer,
            "         {} duplicate(s) suppressed · {} delivery(s) buffered · {} worker replacement(s)",
            source.duplicates_suppressed, source.deliveries_buffered, source.worker_replacements
        )?;
        writeln!(
            writer,
            "         authority {} · identity {}",
            short(&source.authority_digest),
            short(&source.identity_digest)
        )?;
        writeln!(writer, "Target   identified cursor source")?;
        writeln!(writer, "Mode     DURABLE IDENTIFIED-SOURCE SCENARIO")?;
        writeln!(writer, "Scope    source ordering, restart authority, and scenario rules")?;
    } else {
        // Name both the active Judy surface and inactive components directly.
        // This mode evaluates caller-supplied events in file order.
        writeln!(writer, "Target   supplied event tape")?;
        writeln!(writer, "Mode     STANDALONE EVENT SCENARIO")?;
        writeln!(writer, "Scope    scenario rules and state transitions only")?;
    }
    writeln!(writer, "Not run  Judy local AWS emulator · Praxis integration · fault execution")?;
    Ok(())
}

/// Explain every matched fault at its actual authority level.
fn write_terminal_faults(writer: &mut impl Write, report: &RunReport) -> std::io::Result<()> {
    let mut first = true;
    for event in &report.supplied_events {
        for fault in &event.proposed_faults {
            let label = if first { "Fault   " } else { "        " };
            let target = fault
                .target
                .as_deref()
                .map_or(String::new(), |target| format!(" targeting {target}"));
            writeln!(writer, "{label} PROPOSED ONLY  {} — {}{}", fault.id, fault.kind, target)?;
            writeln!(
                writer,
                "         {} matched the rule; Judy did not authorize or execute it.",
                event.name
            )?;
            writeln!(
                writer,
                "         This proves a rule match only; it does not prove the fault occurred or recovery worked."
            )?;
            first = false;
        }
    }
    if first {
        writeln!(writer, "Fault    NONE — no declared fault rule matched")?;
    }
    Ok(())
}

/// Render one truthful invocation state from the tagged persistence summary.
fn write_terminal_run_state(
    writer: &mut impl Write,
    recovery: &RecoverySummary,
) -> std::io::Result<()> {
    match recovery {
        RecoverySummary::Ephemeral => {
            writeln!(writer, "Run      NEW / EPHEMERAL — not saved for restart")
        }
        RecoverySummary::FreshDurable { .. } => writeln!(
            writer,
            "Run      NEW / DURABLE — checkpoints saved; no earlier state was restored"
        ),
        RecoverySummary::RecoveredDurable { recovered_decisions, fallback_depth, .. }
            if *fallback_depth > 0 =>
        {
            writeln!(
                writer,
                "Run      FALLBACK / DURABLE — rejected {fallback_depth} corrupt checkpoint(s) and restored {recovered_decisions} saved decisions"
            )
        }
        RecoverySummary::RecoveredDurable { recovered_decisions, .. } => writeln!(
            writer,
            "Run      RECOVERED / DURABLE — restored {recovered_decisions} saved decisions from the last complete checkpoint"
        ),
    }
}

fn write_terminal_details(writer: &mut impl Write, report: &RunReport) -> std::io::Result<()> {
    writeln!(writer, "Scenario declaration")?;
    writeln!(writer, "  {}", report.test.purpose)?;
    writeln!(
        writer,
        "  Scenario: {} · Case: {} · Seed: {}",
        report.test.scenario_id, report.test.case_id, report.test.seed
    )?;
    write_numbered(writer, "Given", &report.test.given)?;
    write_numbered(writer, "When", &report.test.when)?;

    write_terminal_mechanics(writer, report)?;

    writeln!(writer, "Scenario limitations")?;
    for limitation in &report.test.limitations {
        writeln!(writer, "  - {limitation}")?;
    }
    write_terminal_integrity(writer, report)
}

fn write_terminal_mechanics(writer: &mut impl Write, report: &RunReport) -> std::io::Result<()> {
    writeln!(
        writer,
        "{} input mechanics (--verbose)",
        if report.proof.source.is_some() { "Acknowledged source" } else { "Supplied" }
    )?;
    for event in &report.supplied_events {
        if let Some(position) = &event.source_position {
            writeln!(
                writer,
                "  Authority #{} cursor={} (acknowledged with checkpoint)",
                position.ordinal, position.cursor
            )?;
        }
        writeln!(
            writer,
            "  Event #{} sequence={} t={} {} — {} → {}",
            event.event_index + 1,
            event.sequence,
            event.logical_time,
            event.name,
            event.source,
            event.subject
        )?;
        if event.model_updates.is_empty() {
            writeln!(writer, "    Model: unchanged")?;
        } else {
            for update in &event.model_updates {
                writeln!(writer, "    Model: {update}")?;
            }
        }
        for check in &event.intermediate_checks {
            writeln!(writer, "    Check: {check}")?;
        }
    }
    Ok(())
}

fn write_terminal_integrity(writer: &mut impl Write, report: &RunReport) -> std::io::Result<()> {
    writeln!(writer, "Full proof identities")?;
    writeln!(
        writer,
        "  Replay {}: {} decisions matched a fresh worker.",
        if report.proof.replay_verified { "PASS" } else { "FAIL" },
        report.proof.replay_records
    )?;
    writeln!(
        writer,
        "  Evidence: {} hash-chained records (head {}).",
        report.proof.evidence_records,
        short(&report.proof.evidence_hash)
    )?;
    writeln!(writer, "  Proof ID: {}", short(&report.proof.proof_id))?;
    writeln!(writer, "  Semantic state: {}", short(&report.proof.state_digest))?;
    match &report.proof.recovery {
        RecoverySummary::Ephemeral => {
            writeln!(writer, "  Persistence: ephemeral; no ledger was requested.")?;
        }
        RecoverySummary::FreshDurable {
            ledger_path,
            final_checkpoint_id,
            checkpoints_published_this_invocation,
        } => {
            writeln!(writer, "  Persistence: new durable lineage in {ledger_path}.")?;
            writeln!(
                writer,
                "  Final checkpoint: {} ({} published this invocation).",
                short(final_checkpoint_id),
                checkpoints_published_this_invocation
            )?;
        }
        RecoverySummary::RecoveredDurable {
            ledger_path,
            recovered_checkpoint_id,
            recovered_decisions,
            publication_checkpoint_id,
            fallback_depth,
            rejected_checkpoint_ids,
            final_checkpoint_id,
            checkpoints_published_this_invocation,
        } => {
            writeln!(writer, "  Persistence: recovered durable lineage in {ledger_path}.")?;
            if *fallback_depth > 0 {
                writeln!(
                    writer,
                    "  Fallback: rejected {fallback_depth} corrupt checkpoint(s) from publication {}.",
                    short(publication_checkpoint_id)
                )?;
                for checkpoint_id in rejected_checkpoint_ids {
                    writeln!(writer, "    Rejected: {}", short(checkpoint_id))?;
                }
            }
            writeln!(
                writer,
                "  Recovery checkpoint: {} ({recovered_decisions} decisions reconstructed).",
                short(recovered_checkpoint_id)
            )?;
            writeln!(
                writer,
                "  Final checkpoint: {} ({} published this invocation).",
                short(final_checkpoint_id),
                checkpoints_published_this_invocation
            )?;
        }
    }
    Ok(())
}

fn write_numbered(
    writer: &mut impl Write,
    heading: &str,
    values: &[String],
) -> std::io::Result<()> {
    writeln!(writer, "{heading}")?;
    for (index, value) in values.iter().enumerate() {
        writeln!(writer, "  {}. {value}", index + 1)?;
    }
    Ok(())
}

fn short(digest: &str) -> &str {
    digest.get(..12).unwrap_or(digest)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DecisionRecord<'a> {
    kind: &'static str,
    event_index: usize,
    sequence: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_ordinal: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_cursor: Option<&'a str>,
    decision: &'a ScenarioDecision,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ResultRecord<'a> {
    kind: &'static str,
    events_processed: usize,
    result: &'a ScenarioDecision,
    proof: &'a ProofSummary,
}

fn write_json_line(writer: &mut impl Write, value: &impl Serialize) -> std::io::Result<()> {
    serde_json::to_writer(&mut *writer, value)?;
    writer.write_all(b"\n")?;
    // Each record is independently observable by a pipeline even when a later
    // event or finalization fails.
    writer.flush()
}
