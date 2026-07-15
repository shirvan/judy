//! Crash-safe orchestration facts that AWS and Praxis cannot reconstruct alone.
//!
//! Judy's AWS journal proves provider transitions, while Praxis's public API
//! proves current deployment state. Neither retains the exact Ready snapshot or
//! delete acknowledgement needed by Alpha's terminal proof. This append-only
//! ledger stores only those typed cross-system observations. It never grants an
//! effect or turns an uncertain SUT command into permission to repeat it.

use std::path::{Path, PathBuf};

use judy_aws::S3RunObservation;
use judy_praxis::{DeleteDeploymentResponse, DeploymentDetail, ReconcileResult, ResourceStatus};
use rusqlite::{Connection, OptionalExtension as _, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use super::PraxisS3Case;

// `JALP` is distinct from the general Judy store (`JUDY`) and Judy-AWS.
const APPLICATION_ID: i64 = 0x4a41_4c50;
const SCHEMA: i64 = 1;
const MANIFEST_DOMAIN: &[u8] = b"judy-alpha-orchestration-manifest-v1\0";
const CHECKPOINT_DOMAIN: &[u8] = b"judy-alpha-orchestration-checkpoint-v1\0";

/// Immutable inputs that an explicit `--resume` must reproduce exactly.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ResumeManifest {
    pub(super) run_label: String,
    pub(super) case: PraxisS3Case,
    pub(super) account: String,
    pub(super) deployment: String,
    pub(super) bucket: String,
    pub(super) praxis_endpoint: String,
    pub(super) aws_bind: String,
    pub(super) aws_endpoint: String,
    pub(super) aws_run_id: String,
    pub(super) model_authority_digest: String,
    pub(super) scenario_path: Option<String>,
    pub(super) scenario_digest: Option<String>,
}

/// Exact public and provider facts captured before normal deletion.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ReadyFacts {
    pub(super) deployment: DeploymentDetail,
    pub(super) resource: ResourceStatus,
    pub(super) aws: S3RunObservation,
}

/// Ready facts paired with the exact explicit reconciliation result.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ReconciledFacts {
    pub(super) ready: ReadyFacts,
    pub(super) reconcile: ReconcileResult,
}

/// Monotonic orchestration state; a variant exists only after its facts commit.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(tag = "phase", rename_all = "camelCase", deny_unknown_fields)]
#[allow(
    clippy::large_enum_variant,
    reason = "the exact typed checkpoint is short-lived and boxing would obscure its persisted data shape"
)]
pub(super) enum ResumeState {
    Initialized,
    ApplyIntent,
    Applied,
    Ready {
        facts: ReadyFacts,
    },
    Reconciled {
        facts: ReconciledFacts,
    },
    DeleteIntent {
        facts: ReconciledFacts,
    },
    DeleteAcknowledged {
        facts: ReconciledFacts,
        acknowledgement: DeleteDeploymentResponse,
    },
    Deleted {
        facts: ReconciledFacts,
        acknowledgement: DeleteDeploymentResponse,
        deployment: DeploymentDetail,
    },
}

impl ResumeState {
    const fn phase(&self) -> u64 {
        match self {
            Self::Initialized => 0,
            Self::ApplyIntent => 1,
            Self::Applied => 2,
            Self::Ready { .. } => 3,
            Self::Reconciled { .. } => 4,
            Self::DeleteIntent { .. } => 5,
            Self::DeleteAcknowledged { .. } => 6,
            Self::Deleted { .. } => 7,
        }
    }

    const fn name(&self) -> &'static str {
        match self {
            Self::Initialized => "initialized",
            Self::ApplyIntent => "applyIntent",
            Self::Applied => "applied",
            Self::Ready { .. } => "ready",
            Self::Reconciled { .. } => "reconciled",
            Self::DeleteIntent { .. } => "deleteIntent",
            Self::DeleteAcknowledged { .. } => "deleteAcknowledged",
            Self::Deleted { .. } => "deleted",
        }
    }
}

/// Validated handle to one append-only Alpha orchestration journal.
#[derive(Debug)]
pub(super) struct ResumeLedger {
    path: PathBuf,
    connection: Connection,
    manifest_digest: String,
    state: ResumeState,
    head: String,
    resumed: bool,
    restored_phase: String,
}

impl ResumeLedger {
    /// Create new authority or reopen only when the caller explicitly resumes.
    pub(super) fn open(
        path: &Path,
        manifest: &ResumeManifest,
        resume: bool,
    ) -> Result<Self, String> {
        if resume && !path.exists() {
            return Err(format!("resume ledger {} does not exist", path.display()));
        }
        if !resume && path.exists() {
            return Err(format!(
                "resume ledger {} already exists; choose a fresh --run-id or pass --resume",
                path.display()
            ));
        }
        let connection = Connection::open(path)
            .map_err(|error| format!("could not open Alpha resume ledger: {error}"))?;
        configure(&connection)?;
        if resume {
            validate_schema(&connection)?;
        } else {
            initialize_schema(&connection)?;
        }
        let manifest_json = serde_json::to_string(manifest)
            .map_err(|error| format!("could not encode Alpha resume manifest: {error}"))?;
        let manifest_digest = digest(MANIFEST_DOMAIN, &[manifest_json.as_bytes()]);
        if resume {
            let stored: Option<(String, String)> = connection
                .query_row(
                    "SELECT manifest_json,manifest_digest FROM alpha_run WHERE singleton=1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(|error| format!("could not read Alpha resume manifest: {error}"))?;
            if stored != Some((manifest_json, manifest_digest.clone())) {
                return Err("resume inputs differ from the immutable Alpha run manifest".to_owned());
            }
        } else {
            connection
                .execute(
                    "INSERT INTO alpha_run(singleton,manifest_json,manifest_digest) VALUES(1,?1,?2)",
                    params![manifest_json, manifest_digest],
                )
                .map_err(|error| format!("could not write Alpha resume manifest: {error}"))?;
            append(&connection, &manifest_digest, "", &ResumeState::Initialized)?;
        }
        let (state, head) = validate_chain(&connection, &manifest_digest)?;
        let restored_phase = state.name().to_owned();
        Ok(Self {
            path: path.to_owned(),
            connection,
            manifest_digest,
            state,
            head,
            resumed: resume,
            restored_phase,
        })
    }

    pub(super) const fn state(&self) -> &ResumeState {
        &self.state
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) const fn resumed(&self) -> bool {
        self.resumed
    }

    pub(super) fn restored_phase(&self) -> &str {
        &self.restored_phase
    }

    pub(super) fn head(&self) -> &str {
        &self.head
    }

    /// Publish exactly the next phase under one `SQLite` FULL-sync transaction.
    pub(super) fn publish(&mut self, next: ResumeState) -> Result<(), String> {
        if next.phase() != self.state.phase() + 1 {
            return Err(format!(
                "Alpha resume phase did not advance exactly once: {} -> {}",
                self.state.phase(),
                next.phase()
            ));
        }
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|error| format!("could not begin Alpha checkpoint transaction: {error}"))?;
        let head = append(&transaction, &self.manifest_digest, &self.head, &next)?;
        transaction
            .commit()
            .map_err(|error| format!("could not commit Alpha checkpoint: {error}"))?;
        self.state = next;
        self.head = head;
        Ok(())
    }
}

fn configure(connection: &Connection) -> Result<(), String> {
    connection
        .pragma_update(None, "foreign_keys", true)
        .and_then(|()| connection.pragma_update(None, "journal_mode", "WAL"))
        .and_then(|()| connection.pragma_update(None, "synchronous", "FULL"))
        .map_err(|error| format!("could not configure Alpha resume durability: {error}"))
}

fn initialize_schema(connection: &Connection) -> Result<(), String> {
    connection
        .pragma_update(None, "application_id", APPLICATION_ID)
        .and_then(|()| connection.pragma_update(None, "user_version", SCHEMA))
        .and_then(|()| {
            connection.execute_batch(
                "CREATE TABLE alpha_run(
                singleton INTEGER PRIMARY KEY CHECK(singleton=1),
                manifest_json TEXT NOT NULL,
                manifest_digest TEXT NOT NULL
             );
             CREATE TABLE alpha_checkpoints(
                sequence INTEGER PRIMARY KEY,
                state_json TEXT NOT NULL,
                previous_digest TEXT NOT NULL,
                checkpoint_digest TEXT NOT NULL UNIQUE
             );",
            )
        })
        .map_err(|error| format!("could not initialize Alpha resume schema: {error}"))
}

fn validate_schema(connection: &Connection) -> Result<(), String> {
    let application: i64 = connection
        .pragma_query_value(None, "application_id", |row| row.get(0))
        .map_err(|error| format!("could not read Alpha ledger application ID: {error}"))?;
    let schema: i64 = connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(|error| format!("could not read Alpha ledger schema: {error}"))?;
    // This exact discriminator rejects unsupported artifacts. Judy does not yet
    // carry migrations for its unpublished Alpha resume format.
    if (application, schema) != (APPLICATION_ID, SCHEMA) {
        return Err("Alpha resume ledger has an incompatible artifact schema".to_owned());
    }
    Ok(())
}

fn append(
    connection: &Connection,
    manifest: &str,
    previous: &str,
    state: &ResumeState,
) -> Result<String, String> {
    let sequence = state.phase();
    let state_json = serde_json::to_string(state)
        .map_err(|error| format!("could not encode Alpha checkpoint: {error}"))?;
    let checkpoint = checkpoint_digest(manifest, sequence, previous, &state_json);
    connection
        .execute(
            "INSERT INTO alpha_checkpoints(sequence,state_json,previous_digest,checkpoint_digest)
             VALUES(?1,?2,?3,?4)",
            params![sequence, state_json, previous, checkpoint],
        )
        .map_err(|error| format!("could not append Alpha checkpoint: {error}"))?;
    Ok(checkpoint)
}

fn validate_chain(
    connection: &Connection,
    manifest: &str,
) -> Result<(ResumeState, String), String> {
    let mut statement = connection
        .prepare("SELECT sequence,state_json,previous_digest,checkpoint_digest FROM alpha_checkpoints ORDER BY sequence")
        .map_err(|error| format!("could not inspect Alpha checkpoints: {error}"))?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, u64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })
        .map_err(|error| format!("could not read Alpha checkpoints: {error}"))?;
    let mut head = String::new();
    let mut current = None;
    for (expected, row) in rows.enumerate() {
        let (sequence, state_json, previous, recorded) =
            row.map_err(|error| format!("could not decode Alpha checkpoint row: {error}"))?;
        let state: ResumeState = serde_json::from_str(&state_json)
            .map_err(|error| format!("invalid Alpha checkpoint JSON: {error}"))?;
        let expected = u64::try_from(expected).map_err(|_| "Alpha checkpoint count overflow")?;
        if sequence != expected
            || state.phase() != sequence
            || previous != head
            || recorded != checkpoint_digest(manifest, sequence, &previous, &state_json)
        {
            return Err("Alpha resume checkpoint chain is gapped, reordered, or corrupt".to_owned());
        }
        head = recorded;
        current = Some(state);
    }
    Ok((current.ok_or("Alpha resume ledger contains no initial checkpoint")?, head))
}

fn checkpoint_digest(manifest: &str, sequence: u64, previous: &str, state: &str) -> String {
    digest(
        CHECKPOINT_DOMAIN,
        &[
            manifest.as_bytes(),
            sequence.to_string().as_bytes(),
            previous.as_bytes(),
            state.as_bytes(),
        ],
    )
}

fn digest(domain: &[u8], components: &[&[u8]]) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(domain);
    for component in components {
        hasher.update(blake3::hash(component).as_bytes());
    }
    hasher.finalize().to_hex().to_string()
}
