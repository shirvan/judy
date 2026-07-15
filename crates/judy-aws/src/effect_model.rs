//! Closed values and declaration checks for the response-loss capability.

use serde::{Deserialize, Serialize};

use crate::{EmulatorError, S3Emulator};

pub const EFFECT_DOMAIN: &[u8] = b"judy-local-s3-effect-v1\0";
pub const OUTCOME_DOMAIN: &[u8] = b"judy-local-s3-effect-outcome-v1\0";
pub const CAPABILITY: &str = "aws.s3.loseResponse";
pub const PHASE: &str = "afterCommit";

/// One response-loss occurrence declared before a run starts.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResponseLossPolicy {
    /// Scenario fault identity whose exact proposal may be authorized.
    pub fault_id: String,
    /// One-based declared occurrence.
    pub occurrence: u64,
}

/// Bounded proposal submitted after a committed create transition.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResponseLossProposal {
    /// Exact declared fault identity.
    pub fault_id: String,
    /// Exact declared capability name.
    pub capability: String,
    /// Must be `afterCommit`.
    pub phase: String,
    /// Exact declared one-based occurrence.
    pub occurrence: u64,
    /// Original response that may be lost; never a later retry.
    pub request_id: String,
    /// Committed create transition targeted by the effect.
    pub transition_id: String,
    /// Provider-state digest observed at that transition.
    pub state_digest: String,
}

/// Private capability minted only after the complete intent commits.
#[derive(Clone, Debug)]
pub struct AuthorizedResponseLoss {
    pub(crate) effect: String,
    pub(crate) run: String,
    pub(crate) request: String,
    pub(crate) instance: std::sync::Weak<()>,
}

impl AuthorizedResponseLoss {
    /// Stable effect identity suitable for evidence correlation.
    #[must_use]
    pub fn effect_id(&self) -> &str {
        &self.effect
    }

    /// Original request whose still-pending response is targeted.
    #[must_use]
    pub fn request_id(&self) -> &str {
        &self.request
    }
}

/// Private proof that the executor claimed its single attempt slot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResponseLossAttempt {
    pub(crate) effect: String,
    pub(crate) run: String,
}

impl ResponseLossAttempt {
    /// Stable effect identity paired with later boundary observation.
    #[must_use]
    pub fn effect_id(&self) -> &str {
        &self.effect
    }
}

/// Independently observed result of the connection-level action.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ResponseLossObservation {
    /// The local boundary closed before writing response bytes.
    ConnectionClosedBeforeResponse {
        /// Must be zero for this exact capability.
        bytes_sent: u64,
    },
}

impl ResponseLossObservation {
    pub(crate) const fn parts(&self) -> (&'static str, u64) {
        match self {
            Self::ConnectionClosedBeforeResponse { bytes_sent } => {
                ("connectionClosedBeforeResponse", *bytes_sent)
            }
        }
    }
}

/// Durable response-loss lifecycle returned to recovery and replay.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum EffectStatus {
    /// Authorization is durable; no execution attempt is recorded.
    IntentRecorded,
    /// Execution may have happened, but no trustworthy outcome is durable.
    Ambiguous,
    /// One exact boundary observation is durable.
    OutcomeRecorded {
        /// Observed or reconciled connection result.
        observation: ResponseLossObservation,
    },
}

pub fn validate_proposal(
    emulator: &S3Emulator,
    proposal: &ResponseLossProposal,
) -> Result<(), EmulatorError> {
    let policy = emulator
        .manifest()
        .response_loss
        .as_ref()
        .ok_or(EmulatorError::UnauthorizedEffect("run declares no response-loss capability"))?;
    if proposal.fault_id != policy.fault_id
        || proposal.occurrence != policy.occurrence
        || proposal.capability != CAPABILITY
        || proposal.phase != PHASE
    {
        return Err(EmulatorError::UnauthorizedEffect(
            "proposal differs from the declared fault, phase, occurrence, or capability",
        ));
    }
    Ok(())
}
