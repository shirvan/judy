//! One `SQLite` commit for checkpoint publication and source acknowledgement.
//!
//! The Janet worker necessarily evaluates before this transaction. If the
//! transaction fails, that worker is unacknowledged and must be discarded. A
//! restart can then re-read the still-pending observation and reconstruct the
//! prior published checkpoint without duplicating durable reduction history.

use judy_schema::ScenarioDispatch;
use rusqlite::{TransactionBehavior, params};

use crate::{
    Ledger, SourceAcknowledgement, SourceHealth, SourceObservation, StagedCheckpoint, StoreError,
    record::{current_publication, load_and_validate_checkpoint, load_run},
    terminal::terminal_proof_exists,
};

use super::identity::{next_source_authority_head, observation_digest, validate_observation_shape};
use super::record::{load_accepted, load_pending, load_source};

impl Ledger {
    /// Atomically publish one staged reduction and acknowledge its exact source cursor.
    ///
    /// The staged checkpoint must extend the current publication by exactly one
    /// event dispatch whose event equals `observation`. The observation must be
    /// the next ready source ordinal previously retained by
    /// [`Self::offer_source_observation`]. A successful return means both the
    /// checkpoint pointer and cursor commit exist; neither can outrun the other.
    ///
    /// # Errors
    ///
    /// Returns a stale-parent, source-order, checkpoint-binding, terminal-run,
    /// integrity, or database error.
    pub fn publish_checkpoint_and_ack_source(
        &mut self,
        staged: &StagedCheckpoint,
        observation: &SourceObservation,
    ) -> Result<SourceAcknowledgement, StoreError> {
        self.publish_checkpoint_and_ack_source_inner(staged, observation, || Ok(()), || Ok(()))
    }

    /// Test seam immediately after both transactional mutations, before commit.
    #[cfg(test)]
    pub(crate) fn publish_checkpoint_and_ack_source_with_probe(
        &mut self,
        staged: &StagedCheckpoint,
        observation: &SourceObservation,
        before_commit: impl FnOnce() -> Result<(), StoreError>,
    ) -> Result<SourceAcknowledgement, StoreError> {
        self.publish_checkpoint_and_ack_source_inner(staged, observation, before_commit, || Ok(()))
    }

    /// Test seam for a lost acknowledgement after the joint commit succeeds.
    #[cfg(test)]
    pub(crate) fn publish_checkpoint_and_ack_source_with_after_commit_probe(
        &mut self,
        staged: &StagedCheckpoint,
        observation: &SourceObservation,
        after_commit: impl FnOnce() -> Result<(), StoreError>,
    ) -> Result<SourceAcknowledgement, StoreError> {
        self.publish_checkpoint_and_ack_source_inner(staged, observation, || Ok(()), after_commit)
    }

    #[allow(
        clippy::too_many_lines,
        reason = "the single SQLite transaction keeps checkpoint publication, prefix-head extension, cursor acknowledgement, and pending-row deletion visibly ordered"
    )]
    fn publish_checkpoint_and_ack_source_inner(
        &mut self,
        staged: &StagedCheckpoint,
        observation: &SourceObservation,
        before_commit: impl FnOnce() -> Result<(), StoreError>,
        after_commit: impl FnOnce() -> Result<(), StoreError>,
    ) -> Result<SourceAcknowledgement, StoreError> {
        let run_id = staged.position.run_id();
        let transaction =
            self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (run, source, event_payload, digest) =
            validate_source_observation(&transaction, run_id, observation)?;

        let current = current_publication(&transaction, run_id)?;
        if current.as_deref() == Some(staged.checkpoint_id.as_str()) {
            let accepted = load_accepted(&transaction, run_id, observation.ordinal)?
                .ok_or(StoreError::SourceCheckpointMismatch)?;
            if source.acknowledged_ordinal != observation.ordinal
                || accepted.digest != digest
                || accepted.cursor != observation.cursor
                || accepted.event_payload != event_payload
                || accepted.checkpoint_id.as_deref() != Some(staged.checkpoint_id())
            {
                return Err(StoreError::SourceCheckpointMismatch);
            }
            transaction.commit()?;
            after_commit()?;
            return Ok(acknowledgement(staged, observation, digest));
        }
        if terminal_proof_exists(&transaction, run_id)? {
            return Err(StoreError::RunTerminal);
        }
        if current != staged.expected_parent {
            return Err(StoreError::StalePublication);
        }
        let expected_ordinal =
            source.acknowledged_ordinal.checked_add(1).ok_or(StoreError::CursorOutOfRange)?;
        if observation.ordinal != expected_ordinal {
            return Err(StoreError::SourceObservationNotReady);
        }
        require_exact_pending(&transaction, run_id, observation, &digest, &event_payload)?;
        let authority_head = next_source_authority_head(
            &source.identity_digest,
            source.acknowledged_authority_head.as_deref(),
            observation.ordinal,
            &observation.cursor,
            &digest,
        );

        let stored = load_and_validate_checkpoint(&transaction, staged.checkpoint_id(), &run)?;
        if stored.position != staged.position || stored.state_digest != staged.state_digest {
            return Err(StoreError::InvalidCheckpoint("staged handle does not match stored row"));
        }
        let parent_id =
            staged.expected_parent.as_deref().ok_or(StoreError::SourceCheckpointMismatch)?;
        let parent = load_and_validate_checkpoint(&transaction, parent_id, &run)?;
        require_one_event_reduction(&parent, &stored, observation)?;

        let changed = transaction.execute(
            "UPDATE checkpoint_publications
             SET checkpoint_id = ?1
             WHERE run_id = ?2 AND checkpoint_id = ?3",
            params![staged.checkpoint_id(), run_id, parent_id],
        )?;
        if changed != 1 {
            return Err(StoreError::StalePublication);
        }
        transaction.execute(
            "INSERT INTO source_observations (
                run_id, ordinal, cursor, observation_digest, authority_head,
                event_payload, checkpoint_id
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                run_id,
                i64::try_from(observation.ordinal).map_err(|_| StoreError::CursorOutOfRange)?,
                observation.cursor,
                digest,
                authority_head,
                event_payload,
                staged.checkpoint_id(),
            ],
        )?;
        let advanced = transaction.execute(
            "UPDATE ingestion_sources
             SET acknowledged_ordinal = ?1,
                 acknowledged_cursor = ?2,
                 acknowledged_digest = ?3,
                 acknowledged_authority_head = ?4
             WHERE run_id = ?5 AND identity_digest = ?6
               AND health = 'active' AND acknowledged_ordinal = ?7",
            params![
                i64::try_from(observation.ordinal).map_err(|_| StoreError::CursorOutOfRange)?,
                observation.cursor,
                digest,
                authority_head,
                run_id,
                source.identity_digest,
                i64::try_from(source.acknowledged_ordinal)
                    .map_err(|_| StoreError::CursorOutOfRange)?,
            ],
        )?;
        if advanced != 1 {
            return Err(StoreError::SourceObservationNotReady);
        }
        let removed = transaction.execute(
            "DELETE FROM source_pending_observations WHERE run_id = ?1 AND ordinal = ?2",
            params![
                run_id,
                i64::try_from(observation.ordinal).map_err(|_| StoreError::CursorOutOfRange)?,
            ],
        )?;
        if removed != 1 {
            return Err(StoreError::SourceObservationNotReady);
        }

        // A process stop here rolls back the checkpoint pointer, accepted row,
        // cursor, and pending-row deletion together. No recovery state can
        // observe an acknowledgement without its exact reduction checkpoint.
        before_commit()?;
        transaction.commit()?;
        after_commit()?;
        Ok(acknowledgement(staged, observation, digest))
    }
}

fn require_one_event_reduction(
    parent: &crate::record::StoredCheckpoint,
    child: &crate::record::StoredCheckpoint,
    observation: &SourceObservation,
) -> Result<(), StoreError> {
    let Some(last) = child.checkpoint.replay().records().last() else {
        return Err(StoreError::SourceCheckpointMismatch);
    };
    let ScenarioDispatch::Event { event } = &last.dispatch else {
        return Err(StoreError::SourceCheckpointMismatch);
    };
    if event != &observation.event
        || last.decision.event_sequence != Some(observation.event.sequence)
        || last.decision.verdict.is_some()
        || child.position.replay_cursor() != parent.position.replay_cursor() + 1
        || child.position.evidence_cursor() != parent.position.evidence_cursor() + 2
        || child.state.event_count != parent.state.event_count + 1
        || child.state.last_sequence != Some(observation.event.sequence)
        || child.state.logical_time != observation.event.logical_time
    {
        return Err(StoreError::SourceCheckpointMismatch);
    }
    Ok(())
}

fn acknowledgement(
    staged: &StagedCheckpoint,
    observation: &SourceObservation,
    observation_digest: String,
) -> SourceAcknowledgement {
    SourceAcknowledgement {
        checkpoint_id: staged.checkpoint_id().to_owned(),
        ordinal: observation.ordinal,
        cursor: observation.cursor.clone(),
        observation_digest,
    }
}

/// Prevent an ordinary checkpoint publication from bypassing cursor authority.
///
/// Once a source is registered, event reductions must use the joint commit.
/// After the source is proven complete, one exact finalize reduction may use
/// the ordinary checkpoint path because it consumes no source observation.
pub fn require_generic_publication_allowed(
    connection: &rusqlite::Connection,
    run_id: &str,
    child: &crate::record::StoredCheckpoint,
    current_checkpoint_id: Option<&str>,
) -> Result<(), StoreError> {
    let Some(source) = load_source(connection, run_id)? else {
        return Ok(());
    };
    super::record::progress(connection, run_id, &source)?;
    let SourceHealth::Complete { .. } = source.health else {
        return Err(StoreError::SourceCheckpointRequiresAcknowledgement);
    };
    let parent_id = current_checkpoint_id.ok_or(StoreError::SourceCheckpointMismatch)?;
    let run = load_run(connection, run_id)?.ok_or(StoreError::RunNotFound)?;
    let parent = load_and_validate_checkpoint(connection, parent_id, &run)?;
    let Some(last) = child.checkpoint.replay().records().last() else {
        return Err(StoreError::SourceCheckpointMismatch);
    };
    let replay_next =
        parent.position.replay_cursor().checked_add(1).ok_or(StoreError::CursorOutOfRange)?;
    if !matches!(last.dispatch, ScenarioDispatch::Finalize { .. })
        || child.position.replay_cursor() != replay_next
        || !child.state.finalized
        || child.state.event_count != parent.state.event_count
    {
        return Err(StoreError::SourceCheckpointRequiresAcknowledgement);
    }
    Ok(())
}

fn validate_source_observation(
    connection: &rusqlite::Connection,
    run_id: &str,
    observation: &SourceObservation,
) -> Result<(crate::record::RunContext, super::record::StoredSource, Vec<u8>, String), StoreError> {
    let run = load_run(connection, run_id)?.ok_or(StoreError::RunNotFound)?;
    let source = load_source(connection, run_id)?.ok_or(StoreError::SourceNotFound)?;
    super::record::progress(connection, run_id, &source)?;
    if source.health != SourceHealth::Active {
        return Err(StoreError::SourceNotActive);
    }
    let event_payload = validate_observation_shape(
        observation,
        &source.identity_digest,
        &source.event_source,
        &observation.event,
    )?;
    observation
        .event
        .validate(&run.scenario.budgets)
        .map_err(|error| StoreError::InvalidState(error.to_string()))?;
    let digest = observation_digest(
        &source.identity_digest,
        observation.ordinal,
        &observation.cursor,
        &event_payload,
    );
    Ok((run, source, event_payload, digest))
}

fn require_exact_pending(
    connection: &rusqlite::Connection,
    run_id: &str,
    observation: &SourceObservation,
    digest: &str,
    event_payload: &[u8],
) -> Result<(), StoreError> {
    let pending = load_pending(connection, run_id, observation.ordinal)?
        .ok_or(StoreError::SourceObservationNotReady)?;
    if pending.cursor == observation.cursor
        && pending.digest == digest
        && pending.event_payload == event_payload
    {
        Ok(())
    } else {
        Err(StoreError::SourceObservationMismatch)
    }
}
