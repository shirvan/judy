//! Bounded, append-only evidence and replay tapes.
//!
//! A tape head is an integrity checksum over one ordered run, not an
//! authenticity claim. [`EvidenceTape::validate_integrity`] and
//! [`ReplayTape::validate_integrity`] prove internal consistency. Their
//! `validate_anchored` counterparts additionally compare against a head the
//! caller retained outside the tape; only that comparison detects a completely
//! rebuilt, internally valid tape.

use judy_schema::{
    EVIDENCE_SCHEMA_VERSION, EvidenceEnvelope, EvidenceKind, REPLAY_SCHEMA_VERSION, ReplayEnvelope,
    ScenarioDecision, ScenarioDispatch,
};
use serde::{Deserialize, Serialize};

use crate::CoreError;

// Separate domains ensure an evidence record and byte-identical replay record
// can never be treated as members of the same hash-chain namespace.
const EVIDENCE_HASH_DOMAIN: &[u8] = b"judy-evidence-tape-v1\0";
const REPLAY_HASH_DOMAIN: &[u8] = b"judy-replay-tape-v1\0";

/// Append-only, hash-chained evidence for one verification run.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EvidenceTape {
    run_id: String,
    max_records: u64,
    next_sequence: u64,
    last_logical_time: u64,
    head_hash: String,
    records: Vec<EvidenceEnvelope>,
}

impl EvidenceTape {
    /// Creates an empty evidence tape with a hard record limit.
    #[must_use]
    pub fn new(run_id: impl Into<String>, max_records: u64) -> Self {
        let run_id = run_id.into();
        Self {
            head_hash: genesis_hash(EVIDENCE_HASH_DOMAIN, &run_id),
            run_id,
            max_records,
            next_sequence: 0,
            last_logical_time: 0,
            records: Vec::new(),
        }
    }

    /// Appends one record atomically.
    ///
    /// All fallible work happens before any field is changed. Callers can
    /// therefore retry or inspect the prior tape after an error without having
    /// to repair a partially advanced cursor or hash.
    ///
    /// # Errors
    ///
    /// Fails without mutation when the tape is full, time regresses, sequence
    /// space is exhausted, or the record cannot be encoded.
    pub fn append(&mut self, logical_time: u64, evidence: EvidenceKind) -> Result<(), CoreError> {
        if self.next_sequence >= self.max_records {
            return Err(CoreError::BudgetExceeded("maxEvidenceRecords"));
        }
        ensure_monotonic(self.last_logical_time, logical_time)?;
        let next_sequence =
            self.next_sequence.checked_add(1).ok_or(CoreError::SequenceExhausted)?;
        let record = EvidenceEnvelope {
            schema_version: EVIDENCE_SCHEMA_VERSION,
            sequence: self.next_sequence,
            logical_time,
            run_id: self.run_id.clone(),
            evidence,
        };
        let encoded = serde_json::to_vec(&record).map_err(CoreError::Encoding)?;
        let head_hash = extend_hash(EVIDENCE_HASH_DOMAIN, &self.head_hash, &encoded);

        // This is the commit section: no operation below can fail.
        self.records.push(record);
        self.next_sequence = next_sequence;
        self.last_logical_time = logical_time;
        self.head_hash = head_hash;
        Ok(())
    }

    /// Validates sequence, identity, time, and hash-chain integrity from genesis.
    ///
    /// This detects local corruption but cannot authenticate a self-contained
    /// tape against an actor capable of rebuilding the tape and its hash.
    ///
    /// # Errors
    ///
    /// Returns an error when serialized tape state has been corrupted or forged.
    pub fn validate_integrity(&self) -> Result<(), CoreError> {
        let mut expected = Self::new(self.run_id.clone(), self.max_records);
        for record in &self.records {
            if record.schema_version != EVIDENCE_SCHEMA_VERSION
                || record.run_id != self.run_id
                || record.sequence != expected.cursor()
            {
                return Err(CoreError::InvalidCheckpoint("evidence envelope mismatch"));
            }
            expected.append(record.logical_time, record.evidence.clone())?;
        }
        if expected.next_sequence != self.next_sequence
            || expected.last_logical_time != self.last_logical_time
            || expected.head_hash != self.head_hash
        {
            return Err(CoreError::InvalidCheckpoint("evidence hash or cursor mismatch"));
        }
        Ok(())
    }

    /// Validates internal integrity and equality with an externally captured head.
    ///
    /// The head is deliberately supplied by the caller: a head stored only inside
    /// the unkeyed tape is an integrity checksum, not an authenticity guarantee.
    ///
    /// # Errors
    ///
    /// Returns an error for internal corruption or an unexpected terminal head.
    pub fn validate_anchored(&self, expected_head: &str) -> Result<(), CoreError> {
        self.validate_integrity()?;
        if self.head_hash == expected_head {
            Ok(())
        } else {
            Err(CoreError::InvalidCheckpoint("evidence head does not match external anchor"))
        }
    }

    /// Stable run identity.
    #[must_use]
    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    /// Cursor immediately after the final record.
    #[must_use]
    pub const fn cursor(&self) -> u64 {
        self.next_sequence
    }

    /// Current hash-chain head.
    #[must_use]
    pub fn head_hash(&self) -> &str {
        &self.head_hash
    }

    /// Typed records in append order.
    #[must_use]
    pub fn records(&self) -> &[EvidenceEnvelope] {
        &self.records
    }
}

/// Append-only record of the exact typed inputs and accepted Janet decisions.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReplayTape {
    run_id: String,
    max_records: u64,
    next_sequence: u64,
    last_logical_time: u64,
    head_hash: String,
    records: Vec<ReplayEnvelope>,
}

impl ReplayTape {
    /// Creates an empty replay tape with a hard record limit.
    #[must_use]
    pub fn new(run_id: impl Into<String>, max_records: u64) -> Self {
        let run_id = run_id.into();
        Self {
            head_hash: genesis_hash(REPLAY_HASH_DOMAIN, &run_id),
            run_id,
            max_records,
            next_sequence: 0,
            last_logical_time: 0,
            records: Vec::new(),
        }
    }

    /// Appends an exact dispatch/decision pair atomically.
    ///
    /// Encoding and hash calculation precede the commit section so every error
    /// leaves the complete prior replay state intact.
    ///
    /// # Errors
    ///
    /// Fails without mutation on budget, time, sequence, or encoding errors.
    pub fn append(
        &mut self,
        logical_time: u64,
        dispatch: ScenarioDispatch,
        decision: ScenarioDecision,
    ) -> Result<(), CoreError> {
        if self.next_sequence >= self.max_records {
            return Err(CoreError::BudgetExceeded("maxReplayRecords"));
        }
        ensure_monotonic(self.last_logical_time, logical_time)?;
        let next_sequence =
            self.next_sequence.checked_add(1).ok_or(CoreError::SequenceExhausted)?;
        let record = ReplayEnvelope {
            schema_version: REPLAY_SCHEMA_VERSION,
            sequence: self.next_sequence,
            logical_time,
            run_id: self.run_id.clone(),
            dispatch,
            decision,
        };
        let encoded = serde_json::to_vec(&record).map_err(CoreError::Encoding)?;
        let head_hash = extend_hash(REPLAY_HASH_DOMAIN, &self.head_hash, &encoded);

        // This is the commit section: no operation below can fail.
        self.records.push(record);
        self.next_sequence = next_sequence;
        self.last_logical_time = logical_time;
        self.head_hash = head_hash;
        Ok(())
    }

    /// Validates sequence, identity, time, and hash-chain integrity from genesis.
    ///
    /// # Errors
    ///
    /// Returns an error when serialized replay state has been corrupted or forged.
    pub fn validate_integrity(&self) -> Result<(), CoreError> {
        let mut expected = Self::new(self.run_id.clone(), self.max_records);
        for record in &self.records {
            if record.schema_version != REPLAY_SCHEMA_VERSION
                || record.run_id != self.run_id
                || record.sequence != expected.cursor()
            {
                return Err(CoreError::InvalidCheckpoint("replay envelope mismatch"));
            }
            expected.append(
                record.logical_time,
                record.dispatch.clone(),
                record.decision.clone(),
            )?;
        }
        if expected.next_sequence != self.next_sequence
            || expected.last_logical_time != self.last_logical_time
            || expected.head_hash != self.head_hash
        {
            return Err(CoreError::InvalidCheckpoint("replay hash or cursor mismatch"));
        }
        Ok(())
    }

    /// Validates internal integrity and equality with an externally captured head.
    ///
    /// As with evidence, this is stronger than self-validation only when the
    /// caller retained `expected_head` outside the replay tape.
    ///
    /// # Errors
    ///
    /// Returns an error for internal corruption or an unexpected terminal head.
    pub fn validate_anchored(&self, expected_head: &str) -> Result<(), CoreError> {
        self.validate_integrity()?;
        if self.head_hash == expected_head {
            Ok(())
        } else {
            Err(CoreError::InvalidCheckpoint("replay head does not match external anchor"))
        }
    }

    /// Cursor immediately after the final replay record.
    #[must_use]
    pub const fn cursor(&self) -> u64 {
        self.next_sequence
    }

    /// Current replay hash-chain head.
    #[must_use]
    pub fn head_hash(&self) -> &str {
        &self.head_hash
    }

    /// Typed replay records in append order.
    #[must_use]
    pub fn records(&self) -> &[ReplayEnvelope] {
        &self.records
    }

    /// Stable run identity used for checkpoint pairing.
    pub(crate) fn run_id(&self) -> &str {
        &self.run_id
    }
}

/// Rejects logical-time regression without imposing a strictly increasing clock.
///
/// Equal logical times are legal because multiple ordered facts can occur at
/// the same semantic instant. Tape sequence remains their authoritative order.
const fn ensure_monotonic(previous: u64, next: u64) -> Result<(), CoreError> {
    if next < previous { Err(CoreError::LogicalTimeRegressed { previous, next }) } else { Ok(()) }
}

/// Seeds a run-specific chain so empty tapes from different runs do not alias.
fn genesis_hash(domain: &[u8], run_id: &str) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(domain);
    hasher.update(run_id.as_bytes());
    hasher.finalize().to_hex().to_string()
}

/// Extends a chain over the previous printable head and canonical record bytes.
///
/// Hashing the hex head preserves the established v1 wire behavior. It must not
/// be changed to decoded hash bytes without a deliberate evidence-format bump.
fn extend_hash(domain: &[u8], previous_hex: &str, payload: &[u8]) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(domain);
    hasher.update(previous_hex.as_bytes());
    hasher.update(payload);
    hasher.finalize().to_hex().to_string()
}
