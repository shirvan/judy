//! Validate local authority, derive run-owned names, and start Judy's S3 server.
//!
//! Setup owns environmental capabilities and persistent paths. It does not call
//! Praxis or interpret lifecycle results. Existing authority is reopened only
//! under explicit `--resume` with an exact immutable invocation manifest.

use std::{
    net::IpAddr,
    path::{Path, PathBuf},
    sync::Arc,
};

use judy_aws::{
    AwsRunManifest, CommitGate, DeliverCommittedResponses, DurableS3Backend, RunningS3Server,
    S3Emulator, S3Server,
};
use judy_praxis::LocalHttpEndpoint;

use super::{
    PraxisS3Args, PraxisS3Case,
    crash::CrashProbe,
    resume::{ResumeLedger, ResumeManifest},
};
use crate::scenario_run::aws_gate::ScenarioCommitGate;

const REGION: &str = "us-west-2";
const S3_AUTHORITY_BYTES: &[u8] = include_bytes!("../../../../conformance/aws/s3-initial-v1.json");

/// Names owned by exactly one integration invocation.
#[derive(Debug)]
pub(super) struct RunNames {
    pub(super) label: String,
    pub(super) account: String,
    pub(super) deployment: String,
    pub(super) bucket: String,
}

/// Resources handed to the lifecycle coordinator after validation.
#[derive(Debug)]
pub(super) struct PreparedRun {
    pub(super) names: RunNames,
    pub(super) praxis_endpoint: LocalHttpEndpoint,
    pub(super) advertised_aws: LocalHttpEndpoint,
    pub(super) aws_ledger: PathBuf,
    pub(super) scenario_ledger: PathBuf,
    pub(super) resume_ledger: ResumeLedger,
    pub(super) crash: CrashProbe,
    pub(super) aws_run_id: String,
    pub(super) model_authority_digest: String,
    pub(super) emulator: S3Emulator,
    pub(super) scenario_gate: Option<Arc<ScenarioCommitGate>>,
    pub(super) server: RunningS3Server,
}

/// Owned invocation identities used to validate an already-published proof.
pub(super) struct ReopenInputs {
    pub(super) proof: PathBuf,
    pub(super) case: PraxisS3Case,
    pub(super) run_label: String,
    pub(super) account: String,
    pub(super) deployment: String,
    pub(super) bucket: String,
    pub(super) aws_run_id: String,
    pub(super) model_authority_digest: String,
    pub(super) aws_ledger: PathBuf,
    pub(super) scenario_ledger: Option<PathBuf>,
    pub(super) run_ledger: PathBuf,
    pub(super) orchestration_checkpoint: String,
}

/// Return exact expected identities only when a resumed proof already exists.
pub(super) fn published_reopen_inputs(
    options: &PraxisS3Args,
) -> Result<Option<ReopenInputs>, String> {
    if !options.resume {
        return Ok(None);
    }
    if options.run_id.is_none() {
        return Err("--resume requires the exact original --run-id".to_owned());
    }
    let names = run_names(options.run_id.as_deref())?;
    validate_bind_address(options.aws_bind.ip())?;
    let praxis_endpoint = LocalHttpEndpoint::parse(&options.praxis_endpoint)
        .map_err(|error| format!("invalid --praxis-endpoint: {error}"))?;
    let advertised_aws = LocalHttpEndpoint::parse(&options.aws_endpoint)
        .map_err(|error| format!("invalid --aws-endpoint: {error}"))?;
    let proof = options.ledger_dir.join(format!("{}-proof.json", names.label));
    if !proof.exists() {
        return Ok(None);
    }
    let aws_ledger = options.ledger_dir.join(format!("{}-aws.sqlite", names.label));
    let run_ledger = options.ledger_dir.join(format!("{}-run.sqlite", names.label));
    let scenario_ledger = (options.case == PraxisS3Case::LostResponse)
        .then(|| options.ledger_dir.join(format!("{}-scenario.sqlite", names.label)));
    let aws_run_id = digest(&["run", &names.label]);
    let model_authority_digest = authority_digest(S3_AUTHORITY_BYTES);
    let (scenario_path, scenario_digest) = scenario_identity(options)?;
    let ledger = ResumeLedger::open(
        &run_ledger,
        &ResumeManifest {
            run_label: names.label.clone(),
            case: options.case,
            account: names.account.clone(),
            deployment: names.deployment.clone(),
            bucket: names.bucket.clone(),
            praxis_endpoint: praxis_endpoint.as_str().to_owned(),
            aws_bind: options.aws_bind.to_string(),
            aws_endpoint: advertised_aws.as_str().to_owned(),
            aws_run_id: aws_run_id.clone(),
            model_authority_digest: model_authority_digest.clone(),
            scenario_path,
            scenario_digest,
        },
        true,
    )?;
    if !matches!(ledger.state(), super::resume::ResumeState::Deleted { .. }) {
        return Err(
            "published Alpha proof is not backed by a terminal Deleted run ledger".to_owned()
        );
    }
    let orchestration_checkpoint = ledger.head().to_owned();
    drop(ledger);
    Ok(Some(ReopenInputs {
        proof,
        case: options.case,
        run_label: names.label.clone(),
        account: names.account,
        deployment: names.deployment,
        bucket: names.bucket,
        aws_run_id,
        model_authority_digest,
        aws_ledger,
        scenario_ledger,
        run_ledger,
        orchestration_checkpoint,
    }))
}

/// Validate all setup inputs and bind the durable local AWS endpoint.
pub(super) async fn prepare(options: &PraxisS3Args) -> Result<PreparedRun, String> {
    let crash = CrashProbe::from_environment()?;
    judy_aws::validate_test_process_crash_environment()?;
    if options.resume && options.run_id.is_none() {
        return Err("--resume requires the exact original --run-id".to_owned());
    }
    validate_bind_address(options.aws_bind.ip())?;
    let praxis_endpoint = LocalHttpEndpoint::parse(&options.praxis_endpoint)
        .map_err(|error| format!("invalid --praxis-endpoint: {error}"))?;
    let advertised_aws = LocalHttpEndpoint::parse(&options.aws_endpoint)
        .map_err(|error| format!("invalid --aws-endpoint: {error}"))?;
    let names = run_names(options.run_id.as_deref())?;
    std::fs::create_dir_all(&options.ledger_dir).map_err(|error| {
        format!("could not create ledger directory {}: {error}", options.ledger_dir.display())
    })?;
    let aws_ledger = options.ledger_dir.join(format!("{}-aws.sqlite", names.label));
    let scenario_ledger = options.ledger_dir.join(format!("{}-scenario.sqlite", names.label));
    let resume_path = options.ledger_dir.join(format!("{}-run.sqlite", names.label));
    require_ledger_mode(&aws_ledger, options.resume)?;
    if options.case == PraxisS3Case::LostResponse {
        require_ledger_mode(&scenario_ledger, options.resume)?;
    }

    let (gate, response_loss, scenario_gate): (
        Arc<dyn CommitGate>,
        Option<judy_aws::ResponseLossPolicy>,
        Option<Arc<ScenarioCommitGate>>,
    ) = match options.case {
        PraxisS3Case::Clean => (Arc::new(DeliverCommittedResponses), None, None),
        PraxisS3Case::LostResponse => {
            let gate = Arc::new(ScenarioCommitGate::open(
                &options.scenario,
                &scenario_ledger,
                &names.label,
                "0",
            )?);
            let policy = gate.response_loss_policy()?;
            (gate.clone(), Some(policy), Some(gate))
        }
    };
    let aws_run_id = digest(&["run", &names.label]);
    let model_authority_digest = authority_digest(S3_AUTHORITY_BYTES);
    let (scenario_path, scenario_digest) = scenario_identity(options)?;
    let resume_ledger = ResumeLedger::open(
        &resume_path,
        &ResumeManifest {
            run_label: names.label.clone(),
            case: options.case,
            account: names.account.clone(),
            deployment: names.deployment.clone(),
            bucket: names.bucket.clone(),
            praxis_endpoint: praxis_endpoint.as_str().to_owned(),
            aws_bind: options.aws_bind.to_string(),
            aws_endpoint: advertised_aws.as_str().to_owned(),
            aws_run_id: aws_run_id.clone(),
            model_authority_digest: model_authority_digest.clone(),
            scenario_path,
            scenario_digest,
        },
        options.resume,
    )?;
    let emulator = S3Emulator::open(
        &aws_ledger,
        AwsRunManifest {
            run_id: aws_run_id.clone(),
            authority_digest: model_authority_digest.clone(),
            account_id: "123456789012".to_owned(),
            default_region: REGION.to_owned(),
            response_loss,
        },
    )
    .map_err(|error| format!("could not initialize Judy AWS state: {error}"))?;
    let backend = Arc::new(DurableS3Backend::new(emulator.clone(), gate));
    let server = S3Server::bind_durable(options.aws_bind, backend)
        .await
        .map_err(|error| format!("could not bind Judy AWS endpoint: {error}"))?;
    if server.local_addr().port() != advertised_port(&advertised_aws)? {
        let address = server.local_addr();
        let _ = server.shutdown().await;
        return Err(format!(
            "Judy bound {address}, but --aws-endpoint advertises a different port; Praxis would call the wrong endpoint"
        ));
    }
    Ok(PreparedRun {
        names,
        praxis_endpoint,
        advertised_aws,
        aws_ledger,
        scenario_ledger,
        resume_ledger,
        crash,
        aws_run_id,
        model_authority_digest,
        emulator,
        scenario_gate,
        server,
    })
}

/// Emergency cleanup remains diagnostic and can never make the SUT run green.
pub(super) fn failed_lifecycle(emulator: &S3Emulator, names: &RunNames, cause: &str) -> String {
    match emulator.cleanup_run() {
        Ok(cleanup) => format!(
            "{cause}; emergency Judy cleanup for {} removed {} bucket(s), {} remain (this does not prove normal Praxis cleanup)",
            names.label, cleanup.removed, cleanup.remaining
        ),
        Err(error) => {
            format!("{cause}; emergency Judy cleanup for {} also failed: {error}", names.label)
        }
    }
}

fn run_names(requested: Option<&str>) -> Result<RunNames, String> {
    let label = requested.map_or_else(|| format!("p{}", std::process::id()), ToOwned::to_owned);
    if label.len() > 32
        || label.len() < 3
        || label.starts_with('-')
        || label.ends_with('-')
        || !label
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        return Err(
            "--run-id must be 3-32 lowercase letters, digits, or interior hyphens".to_owned()
        );
    }
    Ok(RunNames {
        account: format!("judy-{label}"),
        deployment: format!("judy-{label}"),
        bucket: format!("judy-{label}-bucket"),
        label,
    })
}

fn validate_bind_address(address: IpAddr) -> Result<(), String> {
    if address.is_loopback() || address.is_unspecified() {
        Ok(())
    } else {
        Err("--aws-bind must be loopback or an unspecified local-container bridge address"
            .to_owned())
    }
}

fn advertised_port(endpoint: &LocalHttpEndpoint) -> Result<u16, String> {
    endpoint
        .as_str()
        .parse::<http::Uri>()
        .ok()
        .and_then(|uri| uri.authority().and_then(http::uri::Authority::port_u16))
        .ok_or_else(|| "validated --aws-endpoint lost its explicit port".to_owned())
}

fn require_ledger_mode(path: &Path, resume: bool) -> Result<(), String> {
    if resume && !path.exists() {
        Err(format!("cannot resume because ledger {} does not exist", path.display()))
    } else if !resume && path.exists() {
        Err(format!(
            "ledger {} already exists; choose a fresh --run-id or pass --resume",
            path.display()
        ))
    } else {
        Ok(())
    }
}

fn authority_digest(bytes: &[u8]) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"judy-alpha1-s3-authority-artifact-v1\0");
    hasher.update(bytes);
    hasher.finalize().to_hex().to_string()
}

fn scenario_identity(options: &PraxisS3Args) -> Result<(Option<String>, Option<String>), String> {
    if options.case == PraxisS3Case::Clean {
        return Ok((None, None));
    }
    let path = options
        .scenario
        .to_str()
        .ok_or("--scenario path must be valid UTF-8 for durable identity")?
        .to_owned();
    let bytes = std::fs::read(&options.scenario)
        .map_err(|error| format!("could not read Alpha scenario identity: {error}"))?;
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"judy-alpha1-scenario-source-v1\0");
    hasher.update(&bytes);
    Ok((Some(path), Some(hasher.finalize().to_hex().to_string())))
}

fn digest(components: &[&str]) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"judy-alpha1-run-v1\0");
    for component in components {
        hasher.update(blake3::hash(component.as_bytes()).as_bytes());
    }
    hasher.finalize().to_hex().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_names_are_safe_across_all_three_public_namespaces() {
        let names = run_names(Some("review-42")).expect("valid label should produce names");
        assert_eq!(names.account, "judy-review-42");
        assert_eq!(names.deployment, "judy-review-42");
        assert_eq!(names.bucket, "judy-review-42-bucket");
        assert!(run_names(Some("Review_42")).is_err());
        assert!(run_names(Some("ab")).is_err());
    }

    #[test]
    fn authority_digest_changes_with_exact_artifact_bytes() {
        let original = authority_digest(S3_AUTHORITY_BYTES);
        let mut changed = S3_AUTHORITY_BYTES.to_vec();
        changed[0] ^= 1;
        assert_ne!(authority_digest(&changed), original);
    }
}
