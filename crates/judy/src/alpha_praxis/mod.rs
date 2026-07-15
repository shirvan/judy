//! Bounded Alpha orchestration for Praxis managing one Judy-hosted S3 bucket.
//!
//! This module owns the public command shape and lifecycle resource ownership.
//! [`AlphaObservation`] keeps AWS and Praxis facts separate until the terminal
//! validator audits and binds both authority heads into one published proof.

mod authority;
mod crash;
mod lifecycle;
mod observation;
mod output;
mod resume;
#[cfg(test)]
mod resume_tests;
mod setup;
mod terminal;
mod terminal_reopen;
#[cfg(test)]
mod terminal_tests;
mod workflow;

use std::{net::SocketAddr, path::PathBuf, time::Duration};

use clap::{Args, ValueEnum};

pub use observation::AlphaObservation;

/// Public inputs for `judy verify praxis-s3`.
#[derive(Clone, Debug, Args)]
pub struct PraxisS3Args {
    /// Local Restate ingress serving Praxis's documented HTTP API.
    #[arg(long, default_value = "http://127.0.0.1:8080")]
    pub(super) praxis_endpoint: String,
    /// Local socket on which Judy accepts AWS SDK traffic.
    #[arg(long, default_value = "127.0.0.1:4567")]
    pub(super) aws_bind: SocketAddr,
    /// Judy AWS URL as reachable from the Praxis process or container.
    #[arg(long, default_value = "http://host.docker.internal:4567")]
    pub(super) aws_endpoint: String,
    /// Clean control or one scenario-selected lost `CreateBucket` response.
    #[arg(long, value_enum, default_value_t)]
    pub(super) case: PraxisS3Case,
    /// Checked-in Janet policy used by the lost-response case.
    #[arg(long, default_value = "janet/scenarios/s3_response_loss.janet")]
    pub(super) scenario: PathBuf,
    /// Run identity prefix used for the Praxis account, deployment, and bucket.
    #[arg(long)]
    pub(super) run_id: Option<String>,
    /// Directory retaining the AWS and scenario recovery ledgers for review.
    #[arg(long, default_value = "target/judy-alpha1")]
    pub(super) ledger_dir: PathBuf,
    /// Hard wall-time bound for the complete public Praxis lifecycle.
    #[arg(long, value_parser = parse_duration, default_value = "120s")]
    pub(super) timeout: Duration,
    /// Reopen this run's exact Judy ledgers instead of creating new authority.
    #[arg(long, requires = "run_id")]
    pub(super) resume: bool,
}

/// One explicit Alpha behavior case.
#[derive(
    Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize, ValueEnum,
)]
#[serde(rename_all = "camelCase")]
pub enum PraxisS3Case {
    /// No response is intentionally lost.
    Clean,
    /// Judy loses the first committed `CreateBucket` response selected by scenario policy.
    #[default]
    LostResponse,
}

/// Run the self-contained orchestration from the synchronous CLI.
pub fn run(options: PraxisS3Args) -> Result<(), String> {
    let crash = crash::CrashProbe::from_environment()?;
    if let Some(inputs) = setup::published_reopen_inputs(&options)? {
        let proof = terminal::reopen_published(
            &inputs.proof,
            &terminal::ProofReopenExpectation {
                case: inputs.case,
                run_label: &inputs.run_label,
                account_alias: &inputs.account,
                deployment_key: &inputs.deployment,
                bucket_name: &inputs.bucket,
                aws_run_id: &inputs.aws_run_id,
                model_authority_digest: &inputs.model_authority_digest,
                run_ledger: &inputs.run_ledger,
                orchestration_checkpoint: &inputs.orchestration_checkpoint,
                aws_ledger: &inputs.aws_ledger,
                scenario_ledger: inputs.scenario_ledger.as_deref(),
            },
        )?;
        output::print(&proof);
        return Ok(());
    }
    let runtime = tokio::runtime::Runtime::new()
        .map_err(|error| format!("could not start Alpha verification runtime: {error}"))?;
    let proof = runtime.block_on(workflow::run(options))?;
    crash.reach(crash::CrashPoint::AfterTerminalProofPublication);
    output::print(&proof);
    Ok(())
}

/// Parse a small human duration without adding a permissive duration grammar.
fn parse_duration(value: &str) -> Result<Duration, String> {
    let (number, multiplier) = if let Some(seconds) = value.strip_suffix('s') {
        (seconds, 1)
    } else if let Some(minutes) = value.strip_suffix('m') {
        (minutes, 60)
    } else {
        return Err("duration must be an integer followed by s or m".to_owned());
    };
    let units = number.parse::<u64>().map_err(|_| "duration must be an integer".to_owned())?;
    if units == 0 {
        return Err("duration must be greater than zero".to_owned());
    }
    units
        .checked_mul(multiplier)
        .map(Duration::from_secs)
        .ok_or_else(|| "duration is too large".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_parser_keeps_the_public_bound_unambiguous() {
        assert_eq!(parse_duration("15s"), Ok(Duration::from_secs(15)));
        assert_eq!(parse_duration("2m"), Ok(Duration::from_mins(2)));
        assert!(parse_duration("0s").is_err());
        assert!(parse_duration("1.5s").is_err());
        assert!(parse_duration("forever").is_err());
    }
}
