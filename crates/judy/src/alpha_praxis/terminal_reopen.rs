//! Durable Alpha proof encoding, publication, and strict terminal reopen.
//!
//! This module owns artifact mechanics. Semantic PASS authority remains in
//! [`super::terminal`], and both fresh publication and reopen call the same
//! fail-closed terminal validator before exposing a human result.

use std::{
    fs::OpenOptions,
    io::{Read as _, Write as _},
    path::{Path, PathBuf},
};

use judy_aws::AwsAuthoritySummary;
use serde::{Deserialize, Serialize};

use super::{
    AlphaObservation, PraxisS3Case, authority::PraxisAuthoritySummary,
    terminal::validate_terminal_inputs,
};

const PROOF_DOMAIN: &[u8] = b"judy-alpha1-dual-authority-proof-v1\0";
const MAX_PROOF_BYTES: u64 = 16 * 1024 * 1024;

/// A published PASS with all typed inputs used to derive it.
#[derive(Debug)]
pub(super) struct AlphaTerminalProof {
    pub(super) observation: AlphaObservation,
    pub(super) aws: AwsAuthoritySummary,
    pub(super) proof_id: String,
    pub(super) path: PathBuf,
    /// Whether this process reopened an existing durable artifact.
    pub(super) reopened: bool,
}

/// Invocation-owned identities that an existing terminal artifact must match.
pub(super) struct ProofReopenExpectation<'a> {
    pub(super) case: PraxisS3Case,
    pub(super) run_label: &'a str,
    pub(super) account_alias: &'a str,
    pub(super) deployment_key: &'a str,
    pub(super) bucket_name: &'a str,
    pub(super) aws_run_id: &'a str,
    pub(super) model_authority_digest: &'a str,
    pub(super) run_ledger: &'a Path,
    pub(super) orchestration_checkpoint: &'a str,
    pub(super) aws_ledger: &'a Path,
    pub(super) scenario_ledger: Option<&'a Path>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProofMaterial {
    artifact_schema_version: u8,
    verdict: String,
    judy_version: String,
    case: PraxisS3Case,
    run_label: String,
    mechanical: MechanicalSummary,
    aws: AwsAuthoritySummary,
    praxis: PraxisAuthoritySummary,
    scenario: ScenarioSummary,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MechanicalSummary {
    resumed: bool,
    restored_phase: String,
    orchestration_checkpoint: String,
    run_ledger: PathBuf,
    account_alias: String,
    deployment_key: String,
    bucket_name: String,
    resource_generation: i64,
    committed_creates: usize,
    already_owned_retries: usize,
    dropped_create_responses: usize,
    completed_response_losses: usize,
    dropped_create_request_ids: Vec<String>,
    aws_buckets_before_delete: usize,
    aws_state_before_delete: String,
    delete_status: String,
    aws_buckets_after_delete: usize,
    aws_state_after_delete: String,
    server_joined: bool,
    aws_ledger: PathBuf,
    scenario_ledger: Option<PathBuf>,
    normal_cleanup: bool,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ScenarioSummary {
    checkpoint_id: Option<String>,
    accepted_commit_ordinal: Option<u64>,
    unresolved_commit_ordinal: Option<u64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProofBundle {
    proof_id: String,
    #[serde(flatten)]
    material: ProofMaterial,
}

/// Strict top-level wire shape used only when reopening a published artifact.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PublishedProof {
    proof_id: String,
    artifact_schema_version: u8,
    verdict: String,
    judy_version: String,
    case: PraxisS3Case,
    run_label: String,
    mechanical: MechanicalSummary,
    aws: AwsAuthoritySummary,
    praxis: PraxisAuthoritySummary,
    scenario: ScenarioSummary,
}

impl PublishedProof {
    fn into_parts(self) -> (String, ProofMaterial) {
        (
            self.proof_id,
            ProofMaterial {
                artifact_schema_version: self.artifact_schema_version,
                verdict: self.verdict,
                judy_version: self.judy_version,
                case: self.case,
                run_label: self.run_label,
                mechanical: self.mechanical,
                aws: self.aws,
                praxis: self.praxis,
                scenario: self.scenario,
            },
        )
    }
}

/// Validate both authorities and atomically publish one deterministic bundle.
pub(super) fn validate_and_publish(
    observation: AlphaObservation,
    aws: AwsAuthoritySummary,
    directory: &Path,
) -> Result<AlphaTerminalProof, String> {
    validate_terminal_inputs(&observation, &aws)?;
    let material = proof_material(&observation, &aws);
    let proof_id = derive_proof_id(&material)?;
    let path = directory.join(format!("{}-proof.json", observation.run_label));
    let bundle = ProofBundle { proof_id: proof_id.clone(), material };
    write_bundle(&path, &bundle)?;
    Ok(AlphaTerminalProof { observation, aws, proof_id, path, reopened: false })
}

/// Reopen a previously published PASS without rewriting or trusting it blindly.
///
/// This path is reserved for an explicit resume after the atomic proof rename.
/// It bounds and strictly decodes the artifact, recomputes its proof identity,
/// matches every invocation-owned identity, and repeats all terminal validators.
pub(super) fn reopen_published(
    path: &Path,
    expected: &ProofReopenExpectation<'_>,
) -> Result<AlphaTerminalProof, String> {
    let file = std::fs::File::open(path)
        .map_err(|error| format!("could not open published Alpha proof: {error}"))?;
    let length = file
        .metadata()
        .map_err(|error| format!("could not inspect published Alpha proof: {error}"))?
        .len();
    if length > MAX_PROOF_BYTES {
        return Err(format!(
            "published Alpha proof exceeds the {MAX_PROOF_BYTES}-byte review bound"
        ));
    }
    let mut bytes = Vec::with_capacity(usize::try_from(length).unwrap_or(0));
    file.take(MAX_PROOF_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("could not read published Alpha proof: {error}"))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_PROOF_BYTES {
        return Err(format!(
            "published Alpha proof changed beyond the {MAX_PROOF_BYTES}-byte review bound"
        ));
    }
    let published: PublishedProof = serde_json::from_slice(&bytes)
        .map_err(|error| format!("published Alpha proof has an invalid strict shape: {error}"))?;
    let (claimed_proof_id, material) = published.into_parts();
    validate_reopen_identity(&material, expected)?;
    let recomputed_proof_id = derive_proof_id(&material)?;
    if claimed_proof_id != recomputed_proof_id {
        return Err("published Alpha proof identity does not match its retained facts".to_owned());
    }
    let (observation, aws) = observation_from_material(material);
    validate_terminal_inputs(&observation, &aws)?;
    Ok(AlphaTerminalProof {
        observation,
        aws,
        proof_id: recomputed_proof_id,
        path: path.to_owned(),
        reopened: true,
    })
}

fn validate_reopen_identity(
    material: &ProofMaterial,
    expected: &ProofReopenExpectation<'_>,
) -> Result<(), String> {
    let mechanical = &material.mechanical;
    if material.artifact_schema_version != 1
        || material.verdict != "PASS"
        || material.judy_version != env!("CARGO_PKG_VERSION")
        || material.case != expected.case
        || material.run_label != expected.run_label
        || mechanical.account_alias != expected.account_alias
        || mechanical.deployment_key != expected.deployment_key
        || mechanical.bucket_name != expected.bucket_name
        || material.aws.run_id != expected.aws_run_id
        || material.aws.model_authority_digest != expected.model_authority_digest
        || mechanical.run_ledger != expected.run_ledger
        || mechanical.orchestration_checkpoint != expected.orchestration_checkpoint
        || mechanical.aws_ledger != expected.aws_ledger
        || mechanical.scenario_ledger.as_deref() != expected.scenario_ledger
        || !mechanical.normal_cleanup
    {
        return Err(
            "published Alpha proof differs from the exact resumed invocation identities".to_owned()
        );
    }
    Ok(())
}

fn observation_from_material(material: ProofMaterial) -> (AlphaObservation, AwsAuthoritySummary) {
    let ProofMaterial { case, run_label, mechanical, aws, praxis, scenario, .. } = material;
    let event_count = praxis.events.len();
    let apply_status = praxis.terminal.ready_deployment.status.clone();
    let resource_status = praxis.terminal.ready_resource.status.clone();
    let reconcile_drift = praxis.terminal.reconcile.drift;
    let reconcile_correcting = praxis.terminal.reconcile.correcting;
    let observation = AlphaObservation {
        run_label,
        case,
        resumed: mechanical.resumed,
        restored_phase: mechanical.restored_phase,
        orchestration_checkpoint: mechanical.orchestration_checkpoint,
        run_ledger: mechanical.run_ledger,
        account_alias: mechanical.account_alias,
        deployment_key: mechanical.deployment_key,
        bucket_name: mechanical.bucket_name,
        aws_run_id: aws.run_id.clone(),
        model_authority_digest: aws.model_authority_digest.clone(),
        apply_status,
        resource_status,
        resource_generation: mechanical.resource_generation,
        event_count,
        event_cursor: praxis.terminal_count,
        praxis_authority: praxis,
        reconcile_drift,
        reconcile_correcting,
        aws_buckets_before_delete: mechanical.aws_buckets_before_delete,
        aws_state_before_delete: mechanical.aws_state_before_delete,
        committed_create_count: mechanical.committed_creates,
        already_owned_count: mechanical.already_owned_retries,
        dropped_create_count: mechanical.dropped_create_responses,
        completed_fault_count: mechanical.completed_response_losses,
        dropped_create_request_ids: mechanical.dropped_create_request_ids,
        scenario_checkpoint: scenario.checkpoint_id,
        accepted_commit_ordinal: scenario.accepted_commit_ordinal,
        unresolved_commit_ordinal: scenario.unresolved_commit_ordinal,
        delete_status: mechanical.delete_status,
        aws_buckets_after_delete: mechanical.aws_buckets_after_delete,
        aws_state_after_delete: mechanical.aws_state_after_delete,
        server_joined: mechanical.server_joined,
        aws_ledger: mechanical.aws_ledger,
        scenario_ledger: mechanical.scenario_ledger,
    };
    (observation, aws)
}

fn proof_material(observation: &AlphaObservation, aws: &AwsAuthoritySummary) -> ProofMaterial {
    ProofMaterial {
        artifact_schema_version: 1,
        verdict: "PASS".to_owned(),
        judy_version: env!("CARGO_PKG_VERSION").to_owned(),
        case: observation.case,
        run_label: observation.run_label.clone(),
        mechanical: MechanicalSummary {
            account_alias: observation.account_alias.clone(),
            deployment_key: observation.deployment_key.clone(),
            bucket_name: observation.bucket_name.clone(),
            resource_generation: observation.resource_generation,
            committed_creates: observation.committed_create_count,
            already_owned_retries: observation.already_owned_count,
            dropped_create_responses: observation.dropped_create_count,
            completed_response_losses: observation.completed_fault_count,
            dropped_create_request_ids: observation.dropped_create_request_ids.clone(),
            aws_buckets_before_delete: observation.aws_buckets_before_delete,
            aws_state_before_delete: observation.aws_state_before_delete.clone(),
            delete_status: observation.delete_status.clone(),
            aws_buckets_after_delete: observation.aws_buckets_after_delete,
            aws_state_after_delete: observation.aws_state_after_delete.clone(),
            server_joined: observation.server_joined,
            aws_ledger: observation.aws_ledger.clone(),
            scenario_ledger: observation.scenario_ledger.clone(),
            resumed: observation.resumed,
            restored_phase: observation.restored_phase.clone(),
            orchestration_checkpoint: observation.orchestration_checkpoint.clone(),
            run_ledger: observation.run_ledger.clone(),
            normal_cleanup: observation.delete_status == "Deleted"
                && observation.aws_buckets_after_delete == 0
                && aws.cleanup_count == 0,
        },
        aws: aws.clone(),
        praxis: observation.praxis_authority.clone(),
        scenario: ScenarioSummary {
            checkpoint_id: observation.scenario_checkpoint.clone(),
            accepted_commit_ordinal: observation.accepted_commit_ordinal,
            unresolved_commit_ordinal: observation.unresolved_commit_ordinal,
        },
    }
}

pub(super) fn derive_proof_id(material: &impl Serialize) -> Result<String, String> {
    let encoded = serde_json::to_vec(material)
        .map_err(|error| format!("could not encode Alpha proof material: {error}"))?;
    let mut hasher = blake3::Hasher::new();
    hasher.update(PROOF_DOMAIN);
    hasher.update(&encoded);
    Ok(hasher.finalize().to_hex().to_string())
}

fn write_bundle(path: &Path, bundle: &ProofBundle) -> Result<(), String> {
    let mut bytes = serde_json::to_vec_pretty(bundle)
        .map_err(|error| format!("could not encode Alpha proof bundle: {error}"))?;
    bytes.push(b'\n');
    persist_bytes(path, &bytes)
}

/// Publish one file durably without deleting a stale or concurrent temp file.
pub(super) fn persist_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if path.exists() {
        return Err(format!("proof bundle {} already exists", path.display()));
    }
    let temporary = PathBuf::from(format!("{}.tmp", path.display()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .map_err(|error| {
            format!(
                "could not create proof temp file {}: {error}; Judy will not delete stale evidence automatically",
                temporary.display()
            )
        })?;
    if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = std::fs::remove_file(&temporary);
        return Err(format!("could not persist proof temp file: {error}"));
    }
    drop(file);
    if let Err(error) = std::fs::rename(&temporary, path) {
        let _ = std::fs::remove_file(&temporary);
        return Err(format!("could not atomically publish proof bundle: {error}"));
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::File::open(parent)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| {
            format!(
                "proof rename became visible but parent directory durability could not be confirmed: {error}"
            )
        })
}
