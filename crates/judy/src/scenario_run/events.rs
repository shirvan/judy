//! Bounded scenario-source and ordered JSONL event-tape ingestion.
//!
//! This module turns untrusted files or standard input into validated events in
//! authority order. It rejects gaps in local framing, duplicate/regressing
//! sequences, backward logical time, and budget overflow before dispatching an
//! event. An accepted decision is recorded in proof before it reaches output.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;

use judy_schema::{NormalizedEvent, ScenarioBudgets, ScenarioDecision, ScenarioDispatch};

use crate::protocol::{MAX_LINE_BYTES, read_protocol_line};
use crate::scenario_output::ScenarioOutput;

use super::decision::{DecisionValidator, format_validation};
use super::proof::{ProofRecorder, encode_dispatch};
use super::worker::WorkerClient;

/// Absolute process safety cap independent of a scenario-authored budget.
pub(super) const MAX_EVENTS: usize = 100_000;

/// Cursor facts needed to finalize after a complete input tape.
#[derive(Clone, Copy, Debug)]
pub(super) struct TapeResult {
    pub(super) events_processed: usize,
    pub(super) last_logical_time: u64,
}

/// All collaborators for one finite event-tape pass.
///
/// Naming this bounded context keeps the orchestration call readable and makes
/// the publication callback's proof-before-presentation position explicit.
pub(super) struct EventDrive<'a, W, F> {
    pub(super) worker: &'a mut WorkerClient,
    pub(super) events_path: &'a Path,
    pub(super) budgets: &'a ScenarioBudgets,
    pub(super) decisions: &'a mut DecisionValidator,
    pub(super) proof: &'a mut ProofRecorder,
    pub(super) output: &'a mut ScenarioOutput<W>,
    pub(super) acknowledged: &'a [(NormalizedEvent, ScenarioDecision)],
    pub(super) publish: F,
}

/// Read a bounded UTF-8 scenario source without evaluating it.
pub(super) fn read_bounded_source(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path)
        .map_err(|error| format!("could not read scenario {}: {error}", path.display()))?;
    if bytes.len() > MAX_LINE_BYTES {
        return Err(format!("scenario {} exceeds the {MAX_LINE_BYTES} byte limit", path.display()));
    }
    String::from_utf8(bytes)
        .map_err(|error| format!("scenario {} is not UTF-8: {error}", path.display()))
}

/// Drive the complete tape, preserving proof-before-presentation ordering.
pub(super) fn drive_event_tape<W, F>(drive: EventDrive<'_, W, F>) -> Result<TapeResult, String>
where
    W: Write,
    F: FnMut(&mut WorkerClient, &ProofRecorder) -> Result<(), String>,
{
    let EventDrive {
        worker,
        events_path,
        budgets,
        decisions,
        proof,
        output,
        acknowledged,
        mut publish,
    } = drive;
    let mut events = open_events(events_path)?;
    consume_acknowledged_prefix(&mut events, budgets, acknowledged)?;
    // Only after the caller's finite source reproduces the published prefix may
    // presentation regenerate those accepted records.
    for (index, (event, decision)) in acknowledged.iter().enumerate() {
        output.event(index, event, decision).map_err(|error| error.to_string())?;
    }
    let mut previous_sequence = acknowledged.last().map(|(event, _)| event.sequence);
    let mut last_logical_time = acknowledged.last().map_or(0, |(event, _)| event.logical_time);
    let mut count = acknowledged.len();
    while let Some(event) = read_event(&mut events, count)? {
        if count == MAX_EVENTS || count as u64 == budgets.max_events {
            return Err(format!(
                "event tape exceeds its {} event limit",
                budgets.max_events.min(MAX_EVENTS as u64)
            ));
        }
        event
            .validate(budgets)
            .map_err(|error| format!("event line {}: {}", count + 1, format_validation(&error)))?;
        let sequence = event.sequence;
        if previous_sequence.is_some_and(|previous| sequence <= previous) {
            return Err(format!(
                "event line {} sequence {sequence} is not greater than the prior sequence",
                count + 1
            ));
        }
        let logical_time = event.logical_time;
        if logical_time < last_logical_time {
            return Err(format!(
                "event line {} logicalTime {logical_time} is less than the prior logicalTime",
                count + 1
            ));
        }
        previous_sequence = Some(sequence);
        last_logical_time = logical_time;

        let event_input = ScenarioDispatch::Event { event: event.clone() };
        let decision_value = worker.request(
            &format!("event-{count}"),
            "dispatch",
            [("input", encode_dispatch(&event_input)?)],
        )?;
        let decision =
            decisions.decode(decision_value, Some(sequence), Some(&event), false, true)?;
        // Evidence is authoritative; a report is a derived view. Record first
        // so output failure cannot leave an unrecorded fact presented as proof.
        proof.record(logical_time, event_input, decision.clone())?;
        // Publication acknowledges the event. If it fails, no derived human
        // output may imply that the event belongs to the recoverable prefix.
        publish(worker, proof)?;
        output.event(count, &event, &decision).map_err(|error| error.to_string())?;
        count += 1;
    }
    Ok(TapeResult { events_processed: count, last_logical_time })
}

/// Require the finite source to reproduce every already acknowledged event.
///
/// M4.1 resumes seekable finite tapes. It cannot yet assert source identity or
/// gap-free long-running ingestion; those are M4.2. Exact prefix comparison
/// prevents a caller from silently attaching a different file tail to an old
/// durable checkpoint.
fn consume_acknowledged_prefix(
    events: &mut impl BufRead,
    budgets: &ScenarioBudgets,
    acknowledged: &[(NormalizedEvent, ScenarioDecision)],
) -> Result<(), String> {
    for (index, (expected, _)) in acknowledged.iter().enumerate() {
        let actual = read_event(events, index)?
            .ok_or_else(|| format!("event tape ended before acknowledged event {}", index + 1))?;
        actual
            .validate(budgets)
            .map_err(|error| format!("event line {}: {}", index + 1, format_validation(&error)))?;
        if actual != *expected {
            return Err(format!(
                "event line {} differs from the durable acknowledged prefix",
                index + 1
            ));
        }
    }
    Ok(())
}

/// Select standard input or one file without changing downstream parsing rules.
fn open_events(path: &Path) -> Result<Box<dyn BufRead>, String> {
    if path == Path::new("-") {
        Ok(Box::new(BufReader::new(io::stdin())))
    } else {
        let file = File::open(path)
            .map_err(|error| format!("could not open event tape {}: {error}", path.display()))?;
        Ok(Box::new(BufReader::new(file)))
    }
}

/// Decode exactly one non-empty JSON object while preserving line diagnostics.
pub(super) fn read_event(
    reader: &mut impl BufRead,
    prior_count: usize,
) -> Result<Option<NormalizedEvent>, String> {
    let line = match read_protocol_line(reader)
        .map_err(|error| format!("could not read event line {}: {error}", prior_count + 1))?
    {
        None => return Ok(None),
        Some(Ok(line)) => line,
        Some(Err("request_too_large")) => {
            return Err(format!(
                "event line {} exceeds the {MAX_LINE_BYTES} byte limit",
                prior_count + 1
            ));
        }
        Some(Err(_)) => return Err(format!("event line {} is not UTF-8", prior_count + 1)),
    };
    if line.trim().is_empty() {
        return Err(format!("event line {} is empty", prior_count + 1));
    }
    let event: NormalizedEvent = serde_json::from_str(&line)
        .map_err(|error| format!("event line {} is invalid JSON: {error}", prior_count + 1))?;
    Ok(Some(event))
}
