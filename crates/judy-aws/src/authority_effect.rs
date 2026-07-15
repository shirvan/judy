//! Complete read-only validation of run-scoped response-loss lifecycles.

use crate::{
    AwsAuthorityEffect, EffectStatus, EmulatorError, ResponseLossObservation, S3Emulator,
    effect_record::{load_outcome, validate_durable_intent},
};

pub fn validate_effects(
    connection: &rusqlite::Connection,
    emulator: &S3Emulator,
    facts: &mut Vec<String>,
) -> Result<Vec<AwsAuthorityEffect>, EmulatorError> {
    let mut statement = connection
        .prepare("SELECT effect_id FROM effect_intents WHERE run_id=?1 ORDER BY effect_id")?;
    let ids = statement
        .query_map([&emulator.manifest().run_id], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut effects = Vec::new();
    for effect_id in ids {
        let request_id = validate_durable_intent(connection, emulator.manifest(), &effect_id)?;
        let attempted: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM effect_attempts WHERE effect_id=?1)",
            [&effect_id],
            |row| row.get(0),
        )?;
        let outcome = load_outcome(connection, &effect_id)?;
        if outcome.is_some() && !attempted {
            return Err(EmulatorError::InvalidState("authority effect outcome has no attempt"));
        }
        let status = match outcome {
            Some(observation @ ResponseLossObservation::ConnectionClosedBeforeResponse { .. }) => {
                EffectStatus::OutcomeRecorded { observation }
            }
            None if attempted => EffectStatus::Ambiguous,
            None => EffectStatus::IntentRecorded,
        };
        let status_json = serde_json::to_string(&status)
            .map_err(|_| EmulatorError::InvalidState("authority effect encoding failed"))?;
        facts.push(format!("effect:{effect_id}:{request_id}:{status_json}"));
        effects.push(AwsAuthorityEffect { effect_id, request_id, status });
    }
    Ok(effects)
}
