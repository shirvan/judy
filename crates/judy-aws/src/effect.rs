//! Rust-owned durable response-loss authorization and outcome lifecycle.
//!
//! Janet may select when a declared fault applies, but only this module can bind
//! that proposal to a committed local S3 request and mint the private token used
//! for one execution attempt. Replay exposes stored facts and has no executor
//! callback, so it cannot accidentally close another response.

use rusqlite::{OptionalExtension, TransactionBehavior, params};

use crate::{
    AuthorizedResponseLoss, EffectStatus, EmulatorError, ResponseLossAttempt,
    ResponseLossObservation, ResponseLossProposal, S3Emulator,
    effect_model::{EFFECT_DOMAIN, OUTCOME_DOMAIN, validate_proposal},
    effect_record::{load_outcome, validate_durable_intent},
    emulator_store::{digest_components, open},
};

impl S3Emulator {
    /// Validate a proposal and durably record its exact response-loss intent.
    ///
    /// # Errors
    ///
    /// Returns an error for declaration mismatch, a non-committed or substituted
    /// transition, consumed occurrence, storage failure, or corrupt binding.
    pub(crate) fn authorize_response_loss(
        &self,
        proposal: &ResponseLossProposal,
    ) -> Result<AuthorizedResponseLoss, EmulatorError> {
        self.authorize_response_loss_inner(proposal, || Ok(()))
    }

    /// Claim the single execution-attempt slot for an authorized response loss.
    ///
    /// Calling this twice fails instead of applying an apparently idempotent
    /// test action twice. The actual socket close belongs between this method
    /// and [`Self::record_response_loss_outcome`].
    ///
    /// # Errors
    ///
    /// Returns an error for a forged token, duplicate attempt, or storage failure.
    pub(crate) fn begin_response_loss(
        &self,
        authorized: &AuthorizedResponseLoss,
    ) -> Result<ResponseLossAttempt, EmulatorError> {
        self.begin_response_loss_inner(authorized, || Ok(()))
    }

    fn begin_response_loss_inner(
        &self,
        authorized: &AuthorizedResponseLoss,
        before_commit: impl FnOnce() -> Result<(), EmulatorError>,
    ) -> Result<ResponseLossAttempt, EmulatorError> {
        let same_instance = authorized
            .instance
            .upgrade()
            .is_some_and(|instance| std::sync::Arc::ptr_eq(&instance, self.instance()));
        if !same_instance {
            // An intent without its original still-live transport authority is
            // ambiguous evidence, not permission to close a future response.
            return Err(EmulatorError::UnauthorizedEffect(
                "response-loss authorization cannot cross emulator restart",
            ));
        }
        if authorized.run != self.manifest().run_id {
            return Err(EmulatorError::UnauthorizedEffect("authorization belongs to another run"));
        }
        let mut connection = open(self.path())?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let request_id =
            validate_durable_intent(&transaction, self.manifest(), &authorized.effect)?;
        if request_id != authorized.request {
            return Err(EmulatorError::UnauthorizedEffect("authorization token is not durable"));
        }
        let resolved: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM effect_outcomes WHERE effect_id=?1)",
            [&authorized.effect],
            |row| row.get(0),
        )?;
        if resolved {
            return Err(EmulatorError::EffectAlreadyResolved);
        }
        let inserted = transaction.execute(
            "INSERT OR IGNORE INTO effect_attempts(effect_id,attempt_kind)
             VALUES (?1,'dropResponse')",
            [&authorized.effect],
        )?;
        if inserted != 1 {
            return Err(EmulatorError::EffectAlreadyAttempted);
        }
        before_commit()?;
        transaction.commit()?;
        Ok(ResponseLossAttempt { effect: authorized.effect.clone(), run: authorized.run.clone() })
    }

    /// Record the independently observed result after one execution attempt.
    ///
    /// # Errors
    ///
    /// Returns an error for nonzero delivered bytes, forged attempts, conflicting
    /// prior outcomes, or storage failure.
    pub(crate) fn record_response_loss_outcome(
        &self,
        attempt: &ResponseLossAttempt,
        observation: &ResponseLossObservation,
    ) -> Result<EffectStatus, EmulatorError> {
        self.record_outcome_inner(attempt, observation, || Ok(()))
    }

    /// Load effect facts for replay without exposing any execution capability.
    ///
    /// # Errors
    ///
    /// Returns an error when the effect is absent, corrupt, or storage fails.
    pub fn load_effect_for_replay(&self, effect_id: &str) -> Result<EffectStatus, EmulatorError> {
        let connection = open(self.path())?;
        validate_durable_intent(&connection, self.manifest(), effect_id)?;
        if let Some(observation) = load_outcome(&connection, effect_id)? {
            return Ok(EffectStatus::OutcomeRecorded { observation });
        }
        let attempted: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM effect_attempts WHERE effect_id=?1)",
            [effect_id],
            |row| row.get(0),
        )?;
        Ok(if attempted { EffectStatus::Ambiguous } else { EffectStatus::IntentRecorded })
    }

    fn authorize_response_loss_inner(
        &self,
        proposal: &ResponseLossProposal,
        before_commit: impl FnOnce() -> Result<(), EmulatorError>,
    ) -> Result<AuthorizedResponseLoss, EmulatorError> {
        validate_proposal(self, proposal)?;
        let effect_id = digest_components(
            EFFECT_DOMAIN,
            &[
                &self.manifest().run_id,
                &proposal.fault_id,
                &proposal.occurrence.to_string(),
                &proposal.request_id,
                &proposal.transition_id,
                &proposal.state_digest,
            ],
        );
        let mut connection = open(self.path())?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let transition = transaction
            .query_row(
                "SELECT request_id,state_digest,operation,committed
                 FROM aws_transitions WHERE transition_id=?1 AND run_id=?2",
                params![proposal.transition_id, self.manifest().run_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, bool>(3)?,
                    ))
                },
            )
            .optional()?
            .ok_or(EmulatorError::UnauthorizedEffect("target transition does not exist"))?;
        if transition
            != (
                proposal.request_id.clone(),
                proposal.state_digest.clone(),
                "CreateBucket".to_owned(),
                true,
            )
        {
            return Err(EmulatorError::UnauthorizedEffect(
                "target is not the exact committed CreateBucket transition",
            ));
        }
        let inserted = transaction.execute(
            "INSERT OR IGNORE INTO effect_intents
             (effect_id,run_id,fault_id,occurrence,request_id,transition_id,state_digest,capability,phase)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                effect_id,
                self.manifest().run_id,
                proposal.fault_id,
                proposal.occurrence,
                proposal.request_id,
                proposal.transition_id,
                proposal.state_digest,
                proposal.capability,
                proposal.phase
            ],
        )?;
        if inserted == 0 {
            let stored: Option<(String, String)> = transaction
                .query_row(
                    "SELECT effect_id,request_id FROM effect_intents
                     WHERE run_id=?1 AND fault_id=?2 AND occurrence=?3",
                    params![self.manifest().run_id, proposal.fault_id, proposal.occurrence],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            if stored.as_ref() != Some(&(effect_id.clone(), proposal.request_id.clone())) {
                return Err(EmulatorError::EffectOccurrenceConsumed);
            }
            validate_durable_intent(&transaction, self.manifest(), &effect_id)?;
            // A durable intent is replay evidence, never permission to mint a
            // fresh process-local executor after acknowledgement ambiguity or
            // restart. The original live authorization is the only authority.
            return Err(EmulatorError::EffectOccurrenceConsumed);
        }
        validate_durable_intent(&transaction, self.manifest(), &effect_id)?;
        before_commit()?;
        transaction.commit()?;
        Ok(AuthorizedResponseLoss {
            effect: effect_id,
            run: self.manifest().run_id.clone(),
            request: proposal.request_id.clone(),
            instance: std::sync::Arc::downgrade(self.instance()),
        })
    }

    fn record_outcome_inner(
        &self,
        attempt: &ResponseLossAttempt,
        observation: &ResponseLossObservation,
        before_commit: impl FnOnce() -> Result<(), EmulatorError>,
    ) -> Result<EffectStatus, EmulatorError> {
        if attempt.run != self.manifest().run_id {
            return Err(EmulatorError::UnauthorizedEffect("attempt belongs to another run"));
        }
        let (outcome, bytes_sent) = observation.parts();
        if bytes_sent != 0 {
            return Err(EmulatorError::UnauthorizedEffect(
                "loseResponse requires zero delivered response bytes",
            ));
        }
        let mut connection = open(self.path())?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        validate_durable_intent(&transaction, self.manifest(), &attempt.effect)?;
        let outcome_digest =
            digest_components(OUTCOME_DOMAIN, &[&attempt.effect, outcome, &bytes_sent.to_string()]);
        transaction.execute(
            "INSERT OR IGNORE INTO effect_outcomes(effect_id,outcome,bytes_sent,outcome_digest)
             VALUES (?1,?2,?3,?4)",
            params![attempt.effect, outcome, bytes_sent, outcome_digest],
        )?;
        let stored = load_outcome(&transaction, &attempt.effect)?
            .ok_or(EmulatorError::InvalidState("effect outcome insert was not visible"))?;
        if stored != *observation {
            return Err(EmulatorError::EffectOutcomeConflict);
        }
        before_commit()?;
        transaction.commit()?;
        Ok(EffectStatus::OutcomeRecorded { observation: observation.clone() })
    }

    #[cfg(test)]
    pub(crate) fn authorize_response_loss_with_probe(
        &self,
        proposal: &ResponseLossProposal,
        before_commit: impl FnOnce() -> Result<(), EmulatorError>,
    ) -> Result<AuthorizedResponseLoss, EmulatorError> {
        self.authorize_response_loss_inner(proposal, before_commit)
    }

    #[cfg(test)]
    pub(crate) fn begin_response_loss_with_probe(
        &self,
        authorized: &AuthorizedResponseLoss,
        before_commit: impl FnOnce() -> Result<(), EmulatorError>,
    ) -> Result<ResponseLossAttempt, EmulatorError> {
        self.begin_response_loss_inner(authorized, before_commit)
    }

    #[cfg(test)]
    pub(crate) fn record_response_loss_with_probe(
        &self,
        attempt: &ResponseLossAttempt,
        observation: &ResponseLossObservation,
        before_commit: impl FnOnce() -> Result<(), EmulatorError>,
    ) -> Result<EffectStatus, EmulatorError> {
        self.record_outcome_inner(attempt, observation, before_commit)
    }
}
