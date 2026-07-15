//! Judy command-line entry point and public command selection.
//!
//! This module owns argument parsing, incompatible-option checks, and process
//! exit behavior. Scenario orchestration and the private worker server live in
//! focused modules so the public CLI remains a short map of Judy's surfaces.

#![allow(clippy::multiple_crate_versions)]
#![deny(missing_docs)]

use clap::{Parser, Subcommand};
use judy_vm::Machine;

mod alpha_praxis;
mod aws_fault_demo;
mod protocol;
mod scenario_html;
mod scenario_output;
mod scenario_report;
mod scenario_run;
mod worker_server;

use protocol::PROTOCOL_VERSION;

#[derive(Debug, Parser)]
#[command(name = "judy", version, about = "AWS verification, testing, and emulation for IaC")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
#[allow(
    clippy::large_enum_variant,
    reason = "the CLI is parsed once; boxing one command would add ownership noise without reducing retained memory"
)]
enum Command {
    /// Run the long-lived Janet worker protocol on standard input/output.
    #[command(hide = true)]
    Worker,
    /// Demonstrate one Judy-authorized local S3 response loss and cleanup.
    AwsFaultDemo {
        /// Checked-in Janet scenario declaring the exact executable AWS fault.
        #[arg(default_value = "janet/scenarios/s3_response_loss.janet")]
        scenario: std::path::PathBuf,
    },
    /// Verify a system under test against Judy's local AWS boundary.
    Verify {
        #[command(subcommand)]
        command: VerifyCommand,
    },
    /// Run a Janet scenario against an ordered JSONL event tape.
    Run {
        /// Janet scenario source compiled through the fixed `judy/scenario` entry point.
        scenario: std::path::PathBuf,
        /// Ordered JSONL event tape, or `-` to read standard input.
        #[arg(long, required_unless_present = "source", conflicts_with = "source")]
        events: Option<std::path::PathBuf>,
        /// Identified cursor-source JSONL with a manifest, deliveries, and explicit end.
        #[arg(long, required_unless_present = "events", conflicts_with = "events")]
        source: Option<std::path::PathBuf>,
        /// Deterministic case identity reported to the Janet machine.
        #[arg(long, default_value = "manual")]
        case_id: String,
        /// Explicit deterministic seed; Judy never reads ambient randomness.
        #[arg(long, default_value = "0")]
        seed: String,
        /// Output for a person by default; use `-o json` for deterministic JSONL.
        #[arg(short = 'o', long = "output", value_enum, default_value_t)]
        output: scenario_output::OutputFormat,
        /// Include model updates and intermediate checks in human output.
        #[arg(long)]
        verbose: bool,
        /// Write a self-contained deterministic HTML report to an existing directory.
        #[arg(long, value_name = "PATH")]
        report: Option<std::path::PathBuf>,
        /// Persist crash-recoverable checkpoints in this Judy `SQLite` ledger.
        #[arg(long, value_name = "PATH")]
        ledger: Option<std::path::PathBuf>,
        /// Caller-supplied source completeness through this logical time.
        #[arg(long, value_name = "LOGICAL_TIME")]
        watermark: Option<u64>,
        /// Deterministically replace Janet after acknowledging this source ordinal.
        #[arg(long, value_name = "ORDINAL", requires = "source")]
        replace_worker_after: Option<u64>,
    },
    /// Print build and runtime identity as JSON.
    Version,
}

#[derive(Debug, Subcommand)]
enum VerifyCommand {
    /// Exercise one Praxis-managed S3 bucket through public HTTP interfaces.
    PraxisS3(alpha_praxis::PraxisS3Args),
}

fn main() {
    let exit = match Cli::parse().command {
        Command::Worker => worker_server::run(),
        Command::AwsFaultDemo { scenario } => aws_fault_demo::run(&scenario),
        Command::Verify { command: VerifyCommand::PraxisS3(options) } => alpha_praxis::run(options),
        Command::Run {
            scenario,
            events,
            source,
            case_id,
            seed,
            output,
            verbose,
            report,
            ledger,
            watermark,
            replace_worker_after,
        } => {
            if verbose && output == scenario_output::OutputFormat::Json {
                Err("--verbose applies only to human output; -o json is already complete"
                    .to_owned())
            } else if report.as_deref() == Some(std::path::Path::new("-")) {
                Err("--report requires a file path; use -o json for machine output".to_owned())
            } else if source.is_some() && ledger.is_none() {
                Err("--source requires --ledger for atomic source cursor acknowledgement"
                    .to_owned())
            } else if source.is_some() && watermark.is_some() {
                Err("--watermark is not accepted with --source; the identified source supplies its explicit end marker".to_owned())
            } else {
                match (events.as_deref(), source.as_deref()) {
                    (Some(path), None) | (None, Some(path)) => {
                        let input = if events.is_some() {
                            scenario_run::RunInput::Events(path)
                        } else {
                            scenario_run::RunInput::Source(path)
                        };
                        scenario_run::run(scenario_run::RunOptions {
                            scenario_path: &scenario,
                            input,
                            case_id: &case_id,
                            seed: &seed,
                            output_format: output,
                            verbose,
                            report_path: report.as_deref(),
                            ledger_path: ledger.as_deref(),
                            watermark,
                            replace_worker_after,
                        })
                    }
                    _ => Err("exactly one of --events or --source is required".to_owned()),
                }
            }
        }
        Command::Version => print_version(),
    };
    if let Err(error) = exit {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

/// Boot a pristine restricted machine so version output binds runtime policy too.
fn print_version() -> Result<(), String> {
    let machine = Machine::boot().map_err(|error| error.to_string())?;
    let value = serde_json::json!({
        "judyVersion": env!("CARGO_PKG_VERSION"),
        "workerProtocolVersion": PROTOCOL_VERSION,
        "runtimeIdentity": machine.identity(),
        "runtimeIdentityDigest": machine.identity().digest(),
        "baselineDigest": machine.baseline_digest(),
    });
    println!("{}", serde_json::to_string(&value).map_err(|error| error.to_string())?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr};

    use super::*;

    #[test]
    fn praxis_verification_defaults_to_a_loopback_listener() {
        let cli = Cli::try_parse_from(["judy", "verify", "praxis-s3"])
            .expect("the public verification command should parse");
        let Command::Verify { command: VerifyCommand::PraxisS3(options) } = cli.command else {
            panic!("expected the Praxis S3 verification command");
        };
        assert_eq!(options.aws_bind.ip(), IpAddr::V4(Ipv4Addr::LOCALHOST));
        assert_eq!(options.aws_bind.port(), 4567);
    }
}
