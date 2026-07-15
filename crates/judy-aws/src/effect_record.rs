//! Independent validation of durable response-loss intent and outcome rows.
//!
//! Lifecycle orchestration lives in `effect`; this module is the narrower read
//! boundary recovery uses to recompute content identities before trusting any
//! stored transition or outcome classification.

use rusqlite::{OptionalExtension, params};

use crate::{
    AwsRunManifest, EmulatorError, ResponseLossObservation,
    effect_model::{CAPABILITY, EFFECT_DOMAIN, OUTCOME_DOMAIN, PHASE},
    emulator_store::{digest_components, transition_id},
};

/// Decode and verify the outcome digest plus the zero-byte capability rule.
pub fn load_outcome(
    connection: &rusqlite::Connection,
    effect_id: &str,
) -> Result<Option<ResponseLossObservation>, EmulatorError> {
    let row = connection
        .query_row(
            "SELECT outcome,bytes_sent,outcome_digest FROM effect_outcomes WHERE effect_id=?1",
            [effect_id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, u64>(1)?, row.get::<_, String>(2)?)),
        )
        .optional()?;
    row.map_or(Ok(None), |(outcome, bytes_sent, stored_digest)| {
        if stored_digest
            != digest_components(OUTCOME_DOMAIN, &[effect_id, &outcome, &bytes_sent.to_string()])
        {
            return Err(EmulatorError::InvalidState("effect outcome digest mismatch"));
        }
        let observation = match outcome.as_str() {
            "connectionClosedBeforeResponse" => {
                ResponseLossObservation::ConnectionClosedBeforeResponse { bytes_sent }
            }
            _ => return Err(EmulatorError::InvalidState("unknown effect outcome")),
        };
        if bytes_sent != 0 {
            return Err(EmulatorError::InvalidState("response-loss outcome delivered bytes"));
        }
        Ok(Some(observation))
    })
}

/// Recompute an intent and its target transition before any recovery decision.
pub fn validate_durable_intent(
    connection: &rusqlite::Connection,
    manifest: &AwsRunManifest,
    effect_id: &str,
) -> Result<String, EmulatorError> {
    let intent = connection
        .query_row(
            "SELECT fault_id,occurrence,request_id,transition_id,state_digest,capability,phase
             FROM effect_intents WHERE effect_id=?1 AND run_id=?2",
            params![effect_id, manifest.run_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, u64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                ))
            },
        )
        .optional()?
        .ok_or(EmulatorError::UnauthorizedEffect("effect intent does not exist"))?;
    let (fault_id, occurrence, request_id, target_id, state_digest, capability, phase) = intent;
    let policy = manifest
        .response_loss
        .as_ref()
        .ok_or(EmulatorError::InvalidState("stored effect has no declared policy"))?;
    if fault_id != policy.fault_id
        || occurrence != policy.occurrence
        || capability != CAPABILITY
        || phase != PHASE
        || effect_id
            != digest_components(
                EFFECT_DOMAIN,
                &[
                    &manifest.run_id,
                    &fault_id,
                    &occurrence.to_string(),
                    &request_id,
                    &target_id,
                    &state_digest,
                ],
            )
    {
        return Err(EmulatorError::InvalidState("effect intent binding mismatch"));
    }
    let transition = connection
        .query_row(
            "SELECT sequence,request_id,bucket,region,outcome,committed,state_digest
             FROM aws_transitions WHERE transition_id=?1 AND run_id=?2",
            params![target_id, manifest.run_id],
            |row| {
                Ok((
                    row.get::<_, u64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, bool>(5)?,
                    row.get::<_, String>(6)?,
                ))
            },
        )
        .optional()?
        .ok_or(EmulatorError::InvalidState("effect target transition is missing"))?;
    let (sequence, transition_request, bucket, region, outcome, committed, transition_state) =
        transition;
    if transition_request != request_id
        || transition_state != state_digest
        || outcome != "created"
        || !committed
        || target_id
            != transition_id(
                &manifest.run_id,
                sequence,
                &request_id,
                &bucket,
                &region,
                &outcome,
                &transition_state,
            )
    {
        return Err(EmulatorError::InvalidState("effect target transition binding mismatch"));
    }
    Ok(request_id)
}
