//! Stable identities for scenarios, runs, and terminal proofs.
//!
//! Each identity has its own domain prefix. Domain separation prevents equal
//! input bytes used for different purposes from accidentally producing an
//! interchangeable Judy identity. Length-delimited component hashes prevent
//! ambiguous concatenation without making the public identifiers verbose.

use judy_schema::{GenericScenario, ScenarioState};

use crate::CoreError;

const SCENARIO_DIGEST_DOMAIN: &[u8] = b"judy-scenario-ir-v1\0";
const SCENARIO_STATE_DIGEST_DOMAIN: &[u8] = b"judy-scenario-state-v1\0";
const RUN_ID_DOMAIN: &[u8] = b"judy-run-id-v1\0";
const PROOF_ID_DOMAIN: &[u8] = b"judy-proof-id-v1\0";
const SOURCE_BOUND_PROOF_ID_DOMAIN: &[u8] = b"judy-source-bound-proof-id-v1\0";

/// Returns a stable digest of the complete typed scenario IR.
///
/// # Errors
///
/// Returns an error if the scenario cannot cross the canonical JSON boundary.
pub fn scenario_digest(scenario: &GenericScenario) -> Result<String, CoreError> {
    let encoded = serde_json::to_vec(scenario).map_err(CoreError::Encoding)?;
    let mut hasher = blake3::Hasher::new();
    hasher.update(SCENARIO_DIGEST_DOMAIN);
    hasher.update(&encoded);
    Ok(hasher.finalize().to_hex().to_string())
}

/// Returns a stable digest of complete, validated scenario semantic state.
///
/// The digest deliberately excludes Janet heap layout and supervisor storage.
/// Callers must validate the state against its scenario and case inputs before
/// treating the digest as a recovery-equivalence oracle.
///
/// # Errors
///
/// Returns an error if state cannot cross the canonical JSON boundary.
pub fn scenario_state_digest(state: &ScenarioState) -> Result<String, CoreError> {
    let encoded = serde_json::to_vec(state).map_err(CoreError::Encoding)?;
    let mut hasher = blake3::Hasher::new();
    hasher.update(SCENARIO_STATE_DIGEST_DOMAIN);
    hasher.update(&encoded);
    Ok(hasher.finalize().to_hex().to_string())
}

/// Derives a compact identity binding scenario IR, case inputs, and VM identity.
///
/// # Errors
///
/// Returns an error if the scenario cannot cross the canonical JSON boundary.
pub fn derive_run_id(
    scenario: &GenericScenario,
    case_id: &str,
    seed: &str,
    runtime_identity_digest: &str,
    baseline_digest: &str,
) -> Result<String, CoreError> {
    let scenario_digest = scenario_digest(scenario)?;
    let mut hasher = blake3::Hasher::new();
    hasher.update(RUN_ID_DOMAIN);
    for component in
        [scenario_digest.as_str(), case_id, seed, runtime_identity_digest, baseline_digest]
    {
        // Hashing each component separately makes the boundary between values
        // explicit: ("ab", "c") cannot alias ("a", "bc").
        hasher.update(blake3::hash(component.as_bytes()).as_bytes());
    }
    Ok(hasher.finalize().to_hex().to_string())
}

/// Derives a compact terminal identity from a run, its tape heads, and semantic state.
///
/// Version two binds complete reducer state because tape equality alone does not
/// independently demonstrate that hidden fault counters or sticky failures
/// survived recovery. Durable `SQLite` checkpoint IDs remain outside the portable
/// proof: they are recovery machinery. Finite runs bind the four execution
/// values below; identified-source runs additionally bind the canonical source
/// authority digest under a separate domain.
#[must_use]
pub fn derive_proof_id(
    run_id: &str,
    evidence_head: &str,
    replay_head: &str,
    state_digest: &str,
    source_authority_digest: Option<&str>,
) -> String {
    if let Some(source_authority_digest) = source_authority_digest {
        let mut hasher = blake3::Hasher::new();
        hasher.update(SOURCE_BOUND_PROOF_ID_DOMAIN);
        for component in [run_id, evidence_head, replay_head, state_digest, source_authority_digest]
        {
            hasher.update(blake3::hash(component.as_bytes()).as_bytes());
        }
        return hasher.finalize().to_hex().to_string();
    }
    let mut hasher = blake3::Hasher::new();
    hasher.update(PROOF_ID_DOMAIN);
    for component in [run_id, evidence_head, replay_head, state_digest] {
        hasher.update(blake3::hash(component.as_bytes()).as_bytes());
    }
    hasher.finalize().to_hex().to_string()
}
