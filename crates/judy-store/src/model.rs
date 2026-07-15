//! Small values passed across the durable-store API.
//!
//! Staged and published handles keep their fields private. Callers can inspect
//! them, but cannot construct a forged handle that bypasses the store's parent
//! capture or checkpoint validation.

use judy_core::{RunCheckpoint, TerminalOutcome};
use judy_schema::{GenericScenario, ScenarioState};

/// Immutable identities registered before a run can publish checkpoints.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RunManifest {
    /// Stable run identity binding all deterministic inputs.
    pub run_id: String,
    /// Complete typed scenario needed to validate restored hidden state.
    pub scenario: GenericScenario,
    /// Human-selected case identity included in `run_id`.
    pub case_id: String,
    /// Explicit deterministic seed included in `run_id`.
    pub seed: String,
    /// Restricted Janet runtime identity digest.
    pub runtime_identity_digest: String,
    /// Immutable Janet baseline image digest.
    pub baseline_digest: String,
}

impl RunManifest {
    /// Validate the bounded identity shape expected by this schema version.
    pub(crate) fn validate(&self) -> Result<(), crate::StoreError> {
        for (name, value) in [
            ("runId", self.run_id.as_str()),
            ("runtimeIdentityDigest", self.runtime_identity_digest.as_str()),
            ("baselineDigest", self.baseline_digest.as_str()),
        ] {
            if value.len() != 64
                || !value.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            {
                return Err(crate::StoreError::InvalidManifest(name));
            }
        }
        if self.case_id.is_empty() {
            return Err(crate::StoreError::InvalidManifest("caseId"));
        }
        if self.seed.is_empty() {
            return Err(crate::StoreError::InvalidManifest("seed"));
        }
        Ok(())
    }
}

/// Exact evidence and replay position bound to one checkpoint payload.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckpointPosition {
    run_id: String,
    evidence_cursor: u64,
    evidence_head: String,
    replay_cursor: u64,
    replay_head: String,
}

impl CheckpointPosition {
    /// Stable run identity shared by both tapes.
    #[must_use]
    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    /// Cursor immediately after the final evidence record.
    #[must_use]
    pub const fn evidence_cursor(&self) -> u64 {
        self.evidence_cursor
    }

    /// Hash-chain head after the final evidence record.
    #[must_use]
    pub fn evidence_head(&self) -> &str {
        &self.evidence_head
    }

    /// Cursor immediately after the final replay record.
    #[must_use]
    pub const fn replay_cursor(&self) -> u64 {
        self.replay_cursor
    }

    /// Hash-chain head after the final replay record.
    #[must_use]
    pub fn replay_head(&self) -> &str {
        &self.replay_head
    }

    /// Derive position only after complete checkpoint revalidation.
    pub(crate) fn from_checkpoint(checkpoint: &RunCheckpoint) -> Result<Self, crate::StoreError> {
        // Serde establishes shape only. Reconstructing through the public core
        // constructor independently checks both chains and their shared facts.
        let validated =
            RunCheckpoint::new(checkpoint.evidence().clone(), checkpoint.replay().clone())?;
        Ok(Self {
            run_id: validated.evidence().run_id().to_owned(),
            evidence_cursor: validated.evidence().cursor(),
            evidence_head: validated.evidence().head_hash().to_owned(),
            replay_cursor: validated.replay().cursor(),
            replay_head: validated.replay().head_hash().to_owned(),
        })
    }
}

/// Durable but not necessarily published checkpoint plus its captured parent.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StagedCheckpoint {
    pub(crate) checkpoint_id: String,
    pub(crate) expected_parent: Option<String>,
    pub(crate) position: CheckpointPosition,
    pub(crate) state_digest: String,
}

impl StagedCheckpoint {
    /// Content-derived identity of the immutable checkpoint row.
    #[must_use]
    pub fn checkpoint_id(&self) -> &str {
        &self.checkpoint_id
    }

    /// Publication visible when this checkpoint was staged.
    #[must_use]
    pub fn expected_parent(&self) -> Option<&str> {
        self.expected_parent.as_deref()
    }

    /// Tape position duplicated alongside the checkpoint payload.
    #[must_use]
    pub const fn position(&self) -> &CheckpointPosition {
        &self.position
    }

    /// Digest of the complete expected Janet scenario state.
    #[must_use]
    pub fn state_digest(&self) -> &str {
        &self.state_digest
    }
}

/// Revalidated checkpoint loaded through the authoritative publication pointer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublishedCheckpoint {
    pub(crate) checkpoint_id: String,
    pub(crate) position: CheckpointPosition,
    pub(crate) checkpoint: RunCheckpoint,
    pub(crate) state: ScenarioState,
    pub(crate) state_digest: String,
}

impl PublishedCheckpoint {
    /// Content-derived identity selected by the publication pointer.
    #[must_use]
    pub fn checkpoint_id(&self) -> &str {
        &self.checkpoint_id
    }

    /// Duplicated SQL tape position verified against the payload.
    #[must_use]
    pub const fn position(&self) -> &CheckpointPosition {
        &self.position
    }

    /// Fully decoded and integrity-validated core checkpoint.
    #[must_use]
    pub const fn checkpoint(&self) -> &RunCheckpoint {
        &self.checkpoint
    }

    /// Complete expected reducer state for fresh-worker recovery comparison.
    #[must_use]
    pub const fn state(&self) -> &ScenarioState {
        &self.state
    }

    /// Domain-separated digest recomputed from [`Self::state`].
    #[must_use]
    pub fn state_digest(&self) -> &str {
        &self.state_digest
    }
}

/// A fully validated checkpoint selected for recovery, with fallback evidence.
///
/// The publication pointer remains the acknowledged tip even when its bytes
/// are corrupt. This value records every rejected checkpoint between that tip
/// and the first valid ancestor so callers cannot accidentally present a
/// fallback as an ordinary restore.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecoveryCheckpoint {
    pub(crate) checkpoint: PublishedCheckpoint,
    pub(crate) publication_checkpoint_id: String,
    pub(crate) rejected_checkpoint_ids: Vec<String>,
}

impl RecoveryCheckpoint {
    /// Fully validated checkpoint safe to replay into a fresh worker.
    #[must_use]
    pub const fn checkpoint(&self) -> &PublishedCheckpoint {
        &self.checkpoint
    }

    /// Checkpoint named by the authoritative publication pointer at load time.
    #[must_use]
    pub fn publication_checkpoint_id(&self) -> &str {
        &self.publication_checkpoint_id
    }

    /// Whether recovery rejected the publication tip and selected an ancestor.
    #[must_use]
    pub const fn used_fallback(&self) -> bool {
        !self.rejected_checkpoint_ids.is_empty()
    }

    /// Number of authenticated parent edges followed before finding a valid row.
    #[must_use]
    pub const fn fallback_depth(&self) -> usize {
        self.rejected_checkpoint_ids.len()
    }

    /// Invalid checkpoints rejected in tip-to-ancestor traversal order.
    #[must_use]
    pub fn rejected_checkpoint_ids(&self) -> &[String] {
        &self.rejected_checkpoint_ids
    }
}

/// Fully revalidated terminal proof selected by its run identity.
///
/// Row presence means a prior Judy process completed independent replay and
/// atomically published these facts. Callers must still perform fresh replay
/// after restart; this value records a durable boundary, not an authority to
/// skip semantic verification.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublishedTerminalProof {
    pub(crate) run_id: String,
    pub(crate) checkpoint_id: String,
    pub(crate) position: CheckpointPosition,
    pub(crate) state_digest: String,
    pub(crate) source_authority_digest: Option<String>,
    pub(crate) proof_id: String,
    pub(crate) outcome: TerminalOutcome,
}

impl PublishedTerminalProof {
    /// Run whose deterministic inputs and runtime identity are bound by the proof.
    #[must_use]
    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    /// Terminal checkpoint that was current when the proof committed.
    #[must_use]
    pub fn checkpoint_id(&self) -> &str {
        &self.checkpoint_id
    }

    /// Exact evidence and replay heads/cursors independently revalidated on load.
    #[must_use]
    pub const fn position(&self) -> &CheckpointPosition {
        &self.position
    }

    /// Digest of the complete terminal reducer state.
    #[must_use]
    pub fn state_digest(&self) -> &str {
        &self.state_digest
    }

    /// Canonical complete cursor-source authority, absent for finite runs.
    #[must_use]
    pub fn source_authority_digest(&self) -> Option<&str> {
        self.source_authority_digest.as_deref()
    }

    /// Portable identity derived from run, tape heads, state, and source authority.
    #[must_use]
    pub fn proof_id(&self) -> &str {
        &self.proof_id
    }

    /// Bounded host-owned outcome derived from the terminal decision.
    #[must_use]
    pub const fn outcome(&self) -> TerminalOutcome {
        self.outcome
    }
}
