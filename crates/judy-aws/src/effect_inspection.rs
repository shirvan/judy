//! Read-only, digest-validating inspection of durable fault evidence.
//!
//! Tests and reports need to count and explain effects without receiving any
//! capability that could execute them. This module therefore returns only an
//! effect identity and its validated lifecycle status.

use rusqlite::params;

use crate::{
    EffectStatus, EmulatorError, S3Emulator, effect_record::validate_durable_intent,
    emulator_store::open,
};

/// One validated response-loss effect associated with an original request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EffectInspection {
    effect_id: String,
    status: EffectStatus,
}

impl EffectInspection {
    /// Stable content-derived identity of the durable effect intent.
    #[must_use]
    pub fn effect_id(&self) -> &str {
        &self.effect_id
    }

    /// Validated intent, ambiguous-attempt, or recorded-outcome state.
    #[must_use]
    pub const fn status(&self) -> &EffectStatus {
        &self.status
    }
}

impl S3Emulator {
    /// Inspect all response-loss effects for one server-assigned request.
    ///
    /// Results are ordered by stable effect identity. Every returned row has
    /// its content identity, target transition, and any outcome digest checked
    /// before it becomes visible to the caller.
    ///
    /// # Errors
    ///
    /// Returns an error if storage fails or any selected effect is corrupt.
    pub fn inspect_response_losses_for_request(
        &self,
        request_id: &str,
    ) -> Result<Vec<EffectInspection>, EmulatorError> {
        let connection = open(self.path())?;
        let mut statement = connection.prepare(
            "SELECT effect_id FROM effect_intents
             WHERE run_id=?1 AND request_id=?2 ORDER BY effect_id",
        )?;
        let ids = statement
            .query_map(params![self.manifest().run_id, request_id], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(statement);
        ids.into_iter()
            .map(|effect_id| {
                let bound_request =
                    validate_durable_intent(&connection, self.manifest(), &effect_id)?;
                if bound_request != request_id {
                    return Err(EmulatorError::InvalidState(
                        "effect request inspection binding mismatch",
                    ));
                }
                let status = self.load_effect_for_replay(&effect_id)?;
                Ok(EffectInspection { effect_id, status })
            })
            .collect()
    }
}
