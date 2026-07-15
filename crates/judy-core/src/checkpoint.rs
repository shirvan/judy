//! Atomic pairing and cross-validation of evidence and replay tapes.
//!
//! Each tape can be internally valid while describing a different execution.
//! A checkpoint therefore verifies both chains and then compares the facts that
//! deliberately appear in both views. This prevents a valid evidence tape from
//! being paired with a valid but unrelated replay tape.

use judy_schema::{EvidenceKind, ScenarioDispatch};
use serde::{Deserialize, Serialize};

use crate::{CoreError, EvidenceTape, ReplayTape};

/// Serializable atomic pairing of evidence and replay state.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunCheckpoint {
    evidence: EvidenceTape,
    replay: ReplayTape,
}

impl RunCheckpoint {
    /// Pairs tapes only after independently validating both hash chains.
    ///
    /// # Errors
    ///
    /// Returns an error for different run identities, invalid tape integrity,
    /// or disagreement between facts represented in both tapes.
    pub fn new(evidence: EvidenceTape, replay: ReplayTape) -> Result<Self, CoreError> {
        evidence.validate_integrity()?;
        replay.validate_integrity()?;
        if evidence.run_id() != replay.run_id() {
            return Err(CoreError::InvalidCheckpoint("run identity mismatch"));
        }
        validate_cross_tape(&evidence, &replay)?;
        Ok(Self { evidence, replay })
    }

    /// Evidence tape captured by this checkpoint.
    #[must_use]
    pub const fn evidence(&self) -> &EvidenceTape {
        &self.evidence
    }

    /// Replay tape captured by this checkpoint.
    #[must_use]
    pub const fn replay(&self) -> &ReplayTape {
        &self.replay
    }
}

/// Requires the redundant portions of both tape views to agree exactly.
///
/// Evidence includes observations and selected host facts; replay includes every
/// exact Janet dispatch/decision pair. Only events, decisions, and verdicts are
/// currently redundant, so effects and other evidence kinds must not be inferred
/// from absence in replay.
fn validate_cross_tape(evidence: &EvidenceTape, replay: &ReplayTape) -> Result<(), CoreError> {
    let evidence_decisions =
        evidence.records().iter().filter_map(|record| match &record.evidence {
            EvidenceKind::DecisionAccepted { decision } => Some((record.logical_time, decision)),
            _ => None,
        });
    let replay_decisions =
        replay.records().iter().map(|record| (record.logical_time, &record.decision));
    if !evidence_decisions.eq(replay_decisions) {
        return Err(CoreError::InvalidCheckpoint("evidence/replay decision mismatch"));
    }

    let evidence_events = evidence.records().iter().filter_map(|record| match &record.evidence {
        EvidenceKind::EventAccepted { event } => Some((record.logical_time, event)),
        _ => None,
    });
    let replay_events = replay.records().iter().filter_map(|record| match &record.dispatch {
        ScenarioDispatch::Event { event } => Some((record.logical_time, event)),
        _ => None,
    });
    if !evidence_events.eq(replay_events) {
        return Err(CoreError::InvalidCheckpoint("evidence/replay event mismatch"));
    }

    let evidence_watermarks =
        evidence.records().iter().filter_map(|record| match &record.evidence {
            EvidenceKind::WatermarkAccepted { logical_time } => {
                Some((record.logical_time, *logical_time))
            }
            _ => None,
        });
    let replay_watermarks = replay.records().iter().filter_map(|record| match &record.dispatch {
        ScenarioDispatch::Watermark { logical_time } => Some((record.logical_time, *logical_time)),
        _ => None,
    });
    if !evidence_watermarks.eq(replay_watermarks) {
        return Err(CoreError::InvalidCheckpoint("evidence/replay watermark mismatch"));
    }

    let evidence_verdicts = evidence.records().iter().filter_map(|record| match &record.evidence {
        EvidenceKind::VerdictRendered { verdict } => Some((record.logical_time, verdict)),
        _ => None,
    });
    let replay_verdicts = replay.records().iter().filter_map(|record| {
        record.decision.verdict.as_ref().map(|verdict| (record.logical_time, verdict))
    });
    if !evidence_verdicts.eq(replay_verdicts) {
        return Err(CoreError::InvalidCheckpoint("evidence/replay verdict mismatch"));
    }
    Ok(())
}
