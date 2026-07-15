//! Durable checkpoint publication for one scenario run.
//!
//! This module is deliberately a thin orchestration boundary around
//! `judy-store`. The store owns `SQLite` transactions and integrity validation;
//! the runner owns when a Janet decision has been host-validated and when its
//! complete semantic state may be acknowledged. Keeping that distinction here
//! prevents storage success from being mistaken for scenario correctness.

use std::path::{Path, PathBuf};

use judy_core::RunCheckpoint;
use judy_schema::{GenericScenario, ScenarioState};
use judy_store::{
    Ledger, PublishedTerminalProof, RecoveryCheckpoint, RunManifest, SourceAcknowledgement,
    SourceHealth, SourceManifest, SourceObservation, SourceOffer, SourceProgress,
};

/// One registered durable run and its authoritative publication pointer.
#[derive(Debug)]
pub(super) struct DurableRun {
    ledger: Ledger,
    run_id: String,
    ledger_path: PathBuf,
    current_checkpoint_id: Option<String>,
    publications_this_invocation: u64,
}

impl DurableRun {
    /// Open the `SQLite` ledger and bind this run to all deterministic inputs.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn open(
        path: &Path,
        run_id: &str,
        scenario: &GenericScenario,
        case_id: &str,
        seed: &str,
        runtime_identity_digest: &str,
        baseline_digest: &str,
    ) -> Result<Self, String> {
        let mut ledger = Ledger::open(path)
            .map_err(|error| format!("could not open Judy ledger {}: {error}", path.display()))?;
        ledger
            .register_run(&RunManifest {
                run_id: run_id.to_owned(),
                scenario: scenario.clone(),
                case_id: case_id.to_owned(),
                seed: seed.to_owned(),
                runtime_identity_digest: runtime_identity_digest.to_owned(),
                baseline_digest: baseline_digest.to_owned(),
            })
            .map_err(|error| format!("could not register durable Judy run: {error}"))?;
        Ok(Self {
            ledger,
            run_id: run_id.to_owned(),
            ledger_path: path.to_path_buf(),
            current_checkpoint_id: None,
            publications_this_invocation: 0,
        })
    }

    /// Load only the fully revalidated checkpoint selected by publication.
    pub(super) fn load(&mut self) -> Result<Option<RecoveryCheckpoint>, String> {
        let recovered = self.ledger.load_recovery_checkpoint(&self.run_id).map_err(|error| {
            format!("could not select a safe Judy recovery checkpoint: {error}")
        })?;
        self.current_checkpoint_id =
            recovered.as_ref().map(|recovery| recovery.checkpoint().checkpoint_id().to_owned());
        Ok(recovered)
    }

    /// Stage all bytes, then publish their parent-checked pointer.
    ///
    /// A crash between these calls leaves an ignored staged row. Returning
    /// success means `SQLite` durably committed the complete proof/state pair as
    /// the only authoritative generation for recovery.
    pub(super) fn publish(
        &mut self,
        checkpoint: &RunCheckpoint,
        state: &ScenarioState,
    ) -> Result<(), String> {
        let staged = self
            .ledger
            .stage_checkpoint(checkpoint, state)
            .map_err(|error| format!("could not stage Judy checkpoint: {error}"))?;
        self.ledger
            .publish_checkpoint(&staged)
            .map_err(|error| format!("could not publish Judy checkpoint: {error}"))?;
        self.current_checkpoint_id = Some(staged.checkpoint_id().to_owned());
        self.publications_this_invocation += 1;

        Ok(())
    }

    /// Bind one immutable identified source to this registered run.
    pub(super) fn register_source(&mut self, manifest: &SourceManifest) -> Result<String, String> {
        self.ledger
            .register_source(manifest)
            .map_err(|error| format!("could not register Judy cursor source: {error}"))
    }

    /// Retain or classify one delivery without granting it reduction authority.
    pub(super) fn offer_source(
        &mut self,
        observation: &SourceObservation,
    ) -> Result<SourceOffer, String> {
        self.ledger
            .offer_source_observation(&self.run_id, observation)
            .map_err(|error| format!("could not offer Judy source observation: {error}"))
    }

    /// Return the exact next source delivery permitted to enter Janet.
    pub(super) fn next_ready_source(&self) -> Result<Option<SourceObservation>, String> {
        self.ledger
            .next_ready_source_observation(&self.run_id)
            .map_err(|error| format!("could not load Judy's next source observation: {error}"))
    }

    /// Stage one real Janet reduction, then publish it with its source cursor.
    pub(super) fn publish_source(
        &mut self,
        checkpoint: &RunCheckpoint,
        state: &ScenarioState,
        observation: &SourceObservation,
    ) -> Result<SourceAcknowledgement, String> {
        let staged = self
            .ledger
            .stage_checkpoint(checkpoint, state)
            .map_err(|error| format!("could not stage source-backed Judy checkpoint: {error}"))?;
        let acknowledgement = self
            .ledger
            .publish_checkpoint_and_ack_source(&staged, observation)
            .map_err(|error| {
            format!("could not atomically publish Judy checkpoint and source cursor: {error}")
        })?;
        self.current_checkpoint_id = Some(staged.checkpoint_id().to_owned());
        self.publications_this_invocation += 1;
        Ok(acknowledgement)
    }

    /// Seal the source using its explicit authoritative final ordinal.
    pub(super) fn finalize_source(&mut self, final_ordinal: u64) -> Result<SourceHealth, String> {
        self.ledger
            .finalize_source(&self.run_id, final_ordinal)
            .map_err(|error| format!("could not finalize Judy cursor source: {error}"))
    }

    /// Revalidate and expose durable source cursor and health facts.
    pub(super) fn source_progress(&self) -> Result<Option<SourceProgress>, String> {
        self.ledger
            .load_source_progress(&self.run_id)
            .map_err(|error| format!("could not load Judy cursor progress: {error}"))
    }

    /// Independently derive the complete source authority bound into proof ID.
    pub(super) fn source_authority_digest(&self) -> Result<Option<String>, String> {
        self.ledger
            .load_source_authority_digest(&self.run_id)
            .map_err(|error| format!("could not derive Judy source authority: {error}"))
    }

    /// Publish the terminal proof derived from the current checkpoint.
    ///
    /// The store derives all proof fields and the host outcome from validated
    /// durable data. The runner compares the returned value with its independent
    /// fresh replay before allowing either human or machine output.
    pub(super) fn publish_terminal_proof(&mut self) -> Result<PublishedTerminalProof, String> {
        let checkpoint_id = self.current_checkpoint_id()?.to_owned();
        self.ledger
            .publish_terminal_proof(&self.run_id, &checkpoint_id)
            .map_err(|error| format!("could not publish Judy terminal proof: {error}"))
    }

    /// Return the CLI spelling of the ledger path for diagnostics only.
    pub(super) fn ledger_path(&self) -> &Path {
        &self.ledger_path
    }

    /// Return the authoritative publication when this invocation completes.
    pub(super) fn current_checkpoint_id(&self) -> Result<&str, String> {
        self.current_checkpoint_id.as_deref().ok_or_else(|| {
            "durable run completed without an authoritative checkpoint publication".to_owned()
        })
    }

    /// Count publications made now, never the total lineage length.
    pub(super) const fn publications_this_invocation(&self) -> u64 {
        self.publications_this_invocation
    }
}
