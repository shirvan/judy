//! Scenario compilation, deterministic identity, and durable run registration.
//!
//! Preparation crosses the untrusted Janet-source boundary once, validates the
//! closed declaration in Rust, and derives every identity before case mutation.

use std::path::PathBuf;

use judy_core::{derive_run_id, scenario_digest};
use judy_schema::{GenericScenario, ScenarioBudgets};
use serde_json::Value;

use super::RunOptions;
use super::crash::CrashProbe;
use super::decision::{ScenarioExpectations, format_validation};
use super::durability::DurableRun;
use super::events::read_bounded_source;
use super::worker::{WorkerClient, WorkerIdentity};

/// Validated identities and owned mechanisms needed to start one case.
#[derive(Debug)]
pub(super) struct PreparedRun {
    pub(super) executable: PathBuf,
    pub(super) worker: WorkerClient,
    pub(super) worker_identity: WorkerIdentity,
    pub(super) scenario: GenericScenario,
    pub(super) scenario_digest: String,
    pub(super) run_id: String,
    pub(super) budgets: ScenarioBudgets,
    pub(super) expectations: ScenarioExpectations,
    pub(super) durable: Option<DurableRun>,
    pub(super) crash: CrashProbe,
}

/// Compile, validate, identify, and register one run before case mutation.
pub(super) fn prepare_run(options: &RunOptions<'_>) -> Result<PreparedRun, String> {
    // Matrix controls are validated before worker creation, scenario mutation,
    // durable registration, or presentation. A misspelling must never turn a
    // requested crash experiment into a normal green run.
    let crash = CrashProbe::from_environment(options.ledger_path.is_some())?;
    let scenario_source = read_bounded_source(options.scenario_path)?;
    let executable = std::env::current_exe()
        .map_err(|error| format!("could not locate Judy executable: {error}"))?;
    let mut worker = WorkerClient::spawn(&executable)?;
    let worker_identity = worker.identity("identity")?;

    // Scenario source crosses two independent boundaries: the restricted VM
    // evaluates only `judy/scenario`, then Rust decodes and validates the closed
    // declaration before it can influence identity, budgets, or output.
    let scenario_value =
        worker.request("load", "load_scenario", [("source", Value::String(scenario_source))])?;
    let scenario: GenericScenario = serde_json::from_value(scenario_value)
        .map_err(|error| format!("scenario does not match schema version 1: {error}"))?;
    scenario.validate().map_err(|error| format_validation(&error))?;
    let scenario_digest = scenario_digest(&scenario)
        .map_err(|error| format!("could not derive scenario identity: {error}"))?;
    let run_id = derive_run_id(
        &scenario,
        options.case_id,
        options.seed,
        &worker_identity.runtime_identity_digest,
        &worker_identity.baseline_digest,
    )
    .map_err(|error| format!("could not derive proof run identity: {error}"))?;
    let budgets = scenario.budgets.clone();
    let expectations = ScenarioExpectations::from_scenario(&scenario);
    let durable = options
        .ledger_path
        .map(|path| {
            DurableRun::open(
                path,
                &run_id,
                &scenario,
                options.case_id,
                options.seed,
                &worker_identity.runtime_identity_digest,
                &worker_identity.baseline_digest,
            )
        })
        .transpose()?;
    Ok(PreparedRun {
        executable,
        worker,
        worker_identity,
        scenario,
        scenario_digest,
        run_id,
        budgets,
        expectations,
        durable,
        crash,
    })
}
