//! Identified JSONL source parsing and cursor-authoritative scenario reduction.
//!
//! Unlike a finite event tape, this path treats arrival order as untrusted. The
//! store first classifies each immutable delivery, and only a gap-free `Ready`
//! ordinal may enter Janet. A real Janet decision and complete state are then
//! staged before one `SQLite` transaction publishes the checkpoint and cursor.

use std::io::Write;
use std::path::Path;

use judy_schema::{NormalizedEvent, ScenarioBudgets, ScenarioDispatch};
use judy_store::{SourceHealth, SourceObservation, SourceOffer};
use serde_json::Value;

use crate::scenario_output::ScenarioOutput;
use crate::scenario_report::SourceSummary;

use super::crash::{CrashPoint, CrashProbe};
use super::decision::{DecisionValidator, ScenarioExpectations};
use super::durability::DurableRun;
use super::events::{MAX_EVENTS, TapeResult};
use super::proof::{ProofRecorder, encode_dispatch};
use super::recovery::restore_published;
use super::source_input::IdentifiedSourceTape;
use super::worker::{WorkerClient, WorkerIdentity};

/// Borrowed collaborators for one identified-source pass.
pub(super) struct SourceDrive<'a, 'validator, W> {
    pub(super) executable: &'a Path,
    pub(super) worker_identity: &'a WorkerIdentity,
    pub(super) worker: &'a mut WorkerClient,
    pub(super) scenario: &'validator judy_schema::GenericScenario,
    pub(super) case_id: &'a str,
    pub(super) seed: &'a str,
    pub(super) budgets: &'validator ScenarioBudgets,
    pub(super) expectations: &'validator ScenarioExpectations,
    pub(super) decisions: &'a mut DecisionValidator,
    pub(super) proof: &'a mut ProofRecorder,
    pub(super) output: &'a mut ScenarioOutput<W>,
    pub(super) durable: &'a mut DurableRun,
    pub(super) crash: CrashProbe,
    pub(super) replace_worker_after: Option<u64>,
}

/// Facts returned after the source end marker and every prior ordinal agree.
pub(super) struct SourceResult {
    pub(super) tape: TapeResult,
    pub(super) summary: SourceSummary,
}

/// Invocation facts needed only after the source horizon closes.
struct SourceCompletion {
    events_processed: usize,
    last_logical_time: u64,
    duplicates_suppressed: u64,
    deliveries_buffered: u64,
    worker_replacements: u64,
}

/// Classify arrivals, reduce only ready ordinals, and require explicit completeness.
pub(super) fn drive_identified_source<W: Write>(
    mut drive: SourceDrive<'_, '_, W>,
    tape: &IdentifiedSourceTape,
    source_identity: String,
    acknowledged: &[(NormalizedEvent, judy_schema::ScenarioDecision)],
) -> Result<SourceResult, String> {
    // Recovery presentation is allowed only after every artifact delivery in
    // the durable prefix has matched its stored cursor and event. This scans
    // even repeated old deliveries before emitting the first recovered
    // decision, so a late substituted duplicate cannot leave plausible output.
    present_acknowledged_prefix(drive.output, drive.durable, tape, &source_identity, acknowledged)?;
    let mut count = acknowledged.len();
    let mut previous_sequence = acknowledged.last().map(|(event, _)| event.sequence);
    let mut last_logical_time = acknowledged.last().map_or(0, |(event, _)| event.logical_time);
    let mut duplicates_suppressed = 0_u64;
    let mut deliveries_buffered = 0_u64;
    let mut worker_replacements = 0_u64;

    let acknowledged_horizon = u64::try_from(acknowledged.len())
        .map_err(|_| "recovered source horizon exceeds u64".to_owned())?;
    for delivery in
        tape.deliveries.iter().filter(|delivery| delivery.ordinal > acknowledged_horizon)
    {
        let observation = SourceObservation {
            source_identity_digest: source_identity.clone(),
            ordinal: delivery.ordinal,
            cursor: delivery.cursor.clone(),
            event: delivery.event.clone(),
        };
        let may_have_ready_tail = match drive.durable.offer_source(&observation)? {
            SourceOffer::DuplicateAcknowledged { .. } => {
                duplicates_suppressed = increment(duplicates_suppressed, "duplicate counter")?;
                false
            }
            SourceOffer::Ready { .. } => true,
            SourceOffer::Buffered { .. } => {
                deliveries_buffered = increment(deliveries_buffered, "buffered counter")?;
                true
            }
            SourceOffer::Backpressure { pending_items, pending_bytes } => {
                return Err(format!(
                    "identified source exceeded its bounded future window at ordinal {} ({} items, {} bytes retained); no evidence was dropped",
                    observation.ordinal, pending_items, pending_bytes
                ));
            }
        };

        // A completed source accepts exact old deliveries only as read-only
        // validation for terminal replay. It has no active pending queue, and
        // asking the store for one would correctly fail `SourceNotActive`.
        while may_have_ready_tail && let Some(ready) = drive.durable.next_ready_source()? {
            if count == MAX_EVENTS || count as u64 == drive.budgets.max_events {
                return Err(format!(
                    "identified source exceeds its {} accepted-event limit",
                    drive.budgets.max_events.min(MAX_EVENTS as u64)
                ));
            }
            require_event_order(&ready.event, count, previous_sequence, last_logical_time)?;
            let dispatch = ScenarioDispatch::Event { event: ready.event.clone() };
            let value = drive.worker.request(
                &format!("source-event-{}", ready.ordinal),
                "dispatch",
                [("input", encode_dispatch(&dispatch)?)],
            )?;
            let decision = drive.decisions.decode(
                value,
                Some(ready.event.sequence),
                Some(&ready.event),
                false,
                true,
            )?;
            drive.proof.record(ready.event.logical_time, dispatch, decision.clone())?;
            let state = drive.worker.scenario_state(
                "source-checkpoint-state",
                drive.scenario,
                drive.case_id,
                drive.seed,
            )?;
            let checkpoint = drive.proof.checkpoint()?;
            drive.durable.publish_source(&checkpoint, &state, &ready)?;
            drive.crash.reach(CrashPoint::AfterEventCheckpointPublication);
            drive
                .output
                .source_event(count, ready.ordinal, &ready.cursor, &ready.event, &decision)
                .map_err(|error| error.to_string())?;

            count += 1;
            previous_sequence = Some(ready.event.sequence);
            last_logical_time = ready.event.logical_time;
            if drive.replace_worker_after == Some(ready.ordinal) {
                replace_worker(&mut drive, count)?;
                worker_replacements = increment(worker_replacements, "worker replacement counter")?;
            }
        }
    }

    complete_source(
        drive.durable,
        tape,
        source_identity,
        &SourceCompletion {
            events_processed: count,
            last_logical_time,
            duplicates_suppressed,
            deliveries_buffered,
            worker_replacements,
        },
    )
}

/// Validate the complete recovered prefix, then present it in authority order.
fn present_acknowledged_prefix<W: Write>(
    output: &mut ScenarioOutput<W>,
    durable: &mut DurableRun,
    tape: &IdentifiedSourceTape,
    source_identity: &str,
    acknowledged: &[(NormalizedEvent, judy_schema::ScenarioDecision)],
) -> Result<(), String> {
    let recovered_deliveries =
        prevalidate_acknowledged_deliveries(durable, tape, source_identity, acknowledged.len())?;
    for (index, ((event, decision), delivery)) in
        acknowledged.iter().zip(recovered_deliveries).enumerate()
    {
        let ordinal = u64::try_from(index + 1)
            .map_err(|_| "recovered source ordinal exceeds u64".to_owned())?;
        output
            .source_event(index, ordinal, &delivery.cursor, event, decision)
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// Match the complete artifact prefix against durable authority before output.
///
/// One representative delivery is returned for each gap-free acknowledged
/// ordinal solely so presentation can name its cursor. Every duplicate in that
/// prefix is independently offered to the store and must match exactly.
fn prevalidate_acknowledged_deliveries<'a>(
    durable: &mut DurableRun,
    tape: &'a IdentifiedSourceTape,
    source_identity: &str,
    acknowledged_count: usize,
) -> Result<Vec<&'a super::source_input::Delivery>, String> {
    let acknowledged_horizon = u64::try_from(acknowledged_count)
        .map_err(|_| "recovered source horizon exceeds u64".to_owned())?;
    let mut representatives = vec![None; acknowledged_count];

    for delivery in
        tape.deliveries.iter().filter(|delivery| delivery.ordinal <= acknowledged_horizon)
    {
        let observation = SourceObservation {
            source_identity_digest: source_identity.to_owned(),
            ordinal: delivery.ordinal,
            cursor: delivery.cursor.clone(),
            event: delivery.event.clone(),
        };
        match durable.offer_source(&observation)? {
            SourceOffer::DuplicateAcknowledged { .. } => {}
            other => {
                return Err(format!(
                    "recovered source ordinal {} was not an exact acknowledged duplicate: {other:?}",
                    delivery.ordinal
                ));
            }
        }
        let index = usize::try_from(delivery.ordinal - 1)
            .map_err(|_| "recovered source ordinal exceeds usize".to_owned())?;
        representatives[index].get_or_insert(delivery);
    }

    representatives
        .into_iter()
        .enumerate()
        .map(|(index, delivery)| {
            delivery
                .ok_or_else(|| format!("source artifact omitted recovered ordinal {}", index + 1))
        })
        .collect()
}

/// Require a gap-free explicit horizon and build only validated final facts.
fn complete_source(
    durable: &mut DurableRun,
    tape: &IdentifiedSourceTape,
    source_identity: String,
    invocation: &SourceCompletion,
) -> Result<SourceResult, String> {
    let health = durable.finalize_source(tape.header.final_ordinal)?;
    if let SourceHealth::Gap { expected_ordinal, first_buffered_ordinal, declared_final_ordinal } =
        health
    {
        return Err(format!(
            "identified source ended at ordinal {declared_final_ordinal} with a gap at {expected_ordinal}{}; completeness is non-green",
            first_buffered_ordinal.map_or_else(String::new, |ordinal| {
                format!(" before buffered ordinal {ordinal}")
            })
        ));
    }
    let progress = durable
        .source_progress()?
        .ok_or("identified source progress disappeared after finalization")?;
    if progress.health() != &(SourceHealth::Complete { final_ordinal: tape.header.final_ordinal })
        || progress.acknowledged_ordinal() != tape.header.final_ordinal
        || progress.pending_items() != 0
    {
        return Err("identified source did not finish in an exact complete state".to_owned());
    }
    let authority_digest = durable
        .source_authority_digest()?
        .ok_or("complete identified source omitted its canonical authority digest")?;

    Ok(SourceResult {
        tape: TapeResult {
            events_processed: invocation.events_processed,
            last_logical_time: invocation.last_logical_time,
        },
        summary: SourceSummary {
            authority_digest,
            identity_digest: source_identity,
            instance_id: tape.header.instance_id.clone(),
            generation: tape.header.generation.clone(),
            final_ordinal: tape.header.final_ordinal,
            acknowledged_ordinal: progress.acknowledged_ordinal(),
            acknowledged_cursor: progress.acknowledged_cursor().map(ToOwned::to_owned),
            duplicates_suppressed: invocation.duplicates_suppressed,
            deliveries_buffered: invocation.deliveries_buffered,
            worker_replacements: invocation.worker_replacements,
        },
    })
}

fn replace_worker<W: Write>(
    drive: &mut SourceDrive<'_, '_, W>,
    expected_events: usize,
) -> Result<(), String> {
    let mut replacement = WorkerClient::spawn(drive.executable)?;
    let identity = replacement.identity("replacement-identity")?;
    if identity != *drive.worker_identity {
        return Err("replacement worker identity differed from the run identity".to_owned());
    }
    replacement.request(
        "replacement-start",
        "start_case",
        [
            ("caseId", Value::String(drive.case_id.to_owned())),
            ("seed", Value::String(drive.seed.to_owned())),
        ],
    )?;
    let old = std::mem::replace(drive.worker, replacement);
    old.shutdown()?;

    let published =
        drive.durable.load()?.ok_or("worker replacement found no published source checkpoint")?;
    let mut decisions = DecisionValidator::new(drive.budgets, drive.expectations);
    let recovered = restore_published(
        drive.worker,
        published.checkpoint(),
        drive.scenario,
        drive.case_id,
        drive.seed,
        &mut decisions,
        drive.crash,
    )?;
    if recovered.final_decision.is_some() || recovered.acknowledged.len() != expected_events {
        return Err("replacement worker reconstructed the wrong source prefix".to_owned());
    }
    *drive.decisions = decisions;
    *drive.proof = recovered.proof;
    Ok(())
}

fn require_event_order(
    event: &NormalizedEvent,
    prior_count: usize,
    previous_sequence: Option<u64>,
    last_logical_time: u64,
) -> Result<(), String> {
    if previous_sequence.is_some_and(|previous| event.sequence <= previous) {
        return Err(format!(
            "identified source ordinal {} has event sequence {} not greater than the prior sequence",
            prior_count + 1,
            event.sequence
        ));
    }
    if event.logical_time < last_logical_time {
        return Err(format!(
            "identified source ordinal {} has logicalTime {} less than prior logicalTime {last_logical_time}",
            prior_count + 1,
            event.logical_time
        ));
    }
    Ok(())
}

fn increment(value: u64, name: &str) -> Result<u64, String> {
    value.checked_add(1).ok_or_else(|| format!("identified source {name} overflowed"))
}
