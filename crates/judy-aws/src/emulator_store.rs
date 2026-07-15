//! Dedicated `SQLite` storage and integrity helpers for the local S3 vertical.
//!
//! The AWS sidecar is deliberately separate from Judy's scenario-recovery
//! ledger for this first bounded slice. Cross-ledger execution proofs remain an
//! orchestrator responsibility; this crate never implies a combined commit.

use std::{path::Path, time::Duration};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::{
    AwsRunManifest, BucketSnapshot, EmulatorError, EncryptionAlgorithm, ResponseLossPolicy,
    S3RunObservation, VersioningStatus,
    emulator_schema::{APPLICATION_ID, SCHEMA, USER_VERSION},
};

const STATE_DOMAIN: &[u8] = b"judy-local-s3-state-v1\0";
const RESOURCE_DOMAIN: &[u8] = b"judy-local-s3-resource-v1\0";
const TRANSITION_DOMAIN: &[u8] = b"judy-local-s3-transition-v1\0";

/// Open an existing sidecar or install its exact schema into an empty file.
pub fn open(path: &Path) -> Result<Connection, EmulatorError> {
    let mut connection = Connection::open(path)?;
    connection.busy_timeout(Duration::from_secs(5))?;
    connection.pragma_update(None, "foreign_keys", true)?;
    let application_id = pragma(&connection, "application_id")?;
    let user_version = pragma(&connection, "user_version")?;
    match (application_id, user_version) {
        (0, 0) if !has_user_tables(&connection)? => {
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Exclusive)?;
            transaction.execute_batch(SCHEMA)?;
            transaction.pragma_update(None, "application_id", APPLICATION_ID)?;
            transaction.pragma_update(None, "user_version", USER_VERSION)?;
            transaction.commit()?;
        }
        (APPLICATION_ID, USER_VERSION) => {}
        _ => return Err(EmulatorError::IncompatibleDatabase { application_id, user_version }),
    }
    let mode: String = connection.query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(EmulatorError::InvalidState("WAL journal mode unavailable"));
    }
    connection.pragma_update(None, "synchronous", "FULL")?;
    if pragma(&connection, "synchronous")? != 2 || pragma(&connection, "foreign_keys")? != 1 {
        return Err(EmulatorError::InvalidState("required SQLite durability mode unavailable"));
    }
    Ok(connection)
}

/// Register or require exact immutable run inputs.
pub fn register_run(
    connection: &mut Connection,
    manifest: &AwsRunManifest,
) -> Result<(), EmulatorError> {
    validate_manifest(manifest)?;
    let (fault_id, occurrence) = manifest
        .response_loss
        .as_ref()
        .map_or((None, None), |policy| (Some(policy.fault_id.as_str()), Some(policy.occurrence)));
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    transaction.execute(
        "INSERT OR IGNORE INTO aws_runs (
            run_id, authority_digest, account_id, default_region,
            response_loss_fault_id, response_loss_occurrence
         ) VALUES (?1,?2,?3,?4,?5,?6)",
        params![
            manifest.run_id,
            manifest.authority_digest,
            manifest.account_id,
            manifest.default_region,
            fault_id,
            occurrence
        ],
    )?;
    let stored = transaction.query_row(
        "SELECT authority_digest, account_id, default_region,
                response_loss_fault_id, response_loss_occurrence
         FROM aws_runs WHERE run_id=?1",
        [&manifest.run_id],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<u64>>(4)?,
            ))
        },
    )?;
    if stored
        != (
            manifest.authority_digest.clone(),
            manifest.account_id.clone(),
            manifest.default_region.clone(),
            fault_id.map(ToOwned::to_owned),
            occurrence,
        )
    {
        return Err(EmulatorError::RunIdentityConflict);
    }
    transaction.commit()?;
    Ok(())
}

/// Load all bucket rows, validate their identities, and derive complete state.
pub fn inspect_run(
    connection: &Connection,
    manifest: &AwsRunManifest,
) -> Result<S3RunObservation, EmulatorError> {
    require_registered(connection, manifest)?;
    let mut statement = connection.prepare(
        "SELECT resource_id,name,region,owner_account,generation,versioning,tags_json,encryption
         FROM s3_buckets WHERE run_id=?1 ORDER BY name",
    )?;
    let rows = statement.query_map([&manifest.run_id], decode_bucket_row)?;
    let mut buckets = Vec::new();
    for row in rows {
        let bucket = row?;
        if bucket.resource_id
            != resource_id(&manifest.run_id, &bucket.owner_account, &bucket.name, &bucket.region)
            || bucket.owner_account != manifest.account_id
            || bucket.generation != 1
        {
            return Err(EmulatorError::InvalidState("bucket identity mismatch"));
        }
        buckets.push(bucket);
    }
    let state_digest = state_digest(&buckets)?;
    Ok(S3RunObservation { buckets, state_digest })
}

/// Decode the one canonical SQL projection used by every independent read.
pub fn decode_bucket_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<BucketSnapshot> {
    let versioning = match row.get::<_, Option<String>>(5)?.as_deref() {
        None => None,
        Some("Enabled") => Some(VersioningStatus::Enabled),
        Some("Suspended") => Some(VersioningStatus::Suspended),
        Some(_) => return Err(rusqlite::Error::InvalidQuery),
    };
    let tags_json = row.get::<_, String>(6)?;
    let tags = serde_json::from_str(&tags_json).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(6, rusqlite::types::Type::Text, Box::new(error))
    })?;
    let canonical_tags = serde_json::to_string(&tags).map_err(|_| rusqlite::Error::InvalidQuery)?;
    if canonical_tags != tags_json {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let encryption = match row.get::<_, Option<String>>(7)?.as_deref() {
        None => None,
        Some("AES256") => Some(EncryptionAlgorithm::Aes256),
        Some("aws:kms") => Some(EncryptionAlgorithm::AwsKms),
        Some(_) => return Err(rusqlite::Error::InvalidQuery),
    };
    Ok(BucketSnapshot {
        resource_id: row.get(0)?,
        name: row.get(1)?,
        region: row.get(2)?,
        owner_account: row.get(3)?,
        generation: row.get(4)?,
        versioning,
        tags,
        encryption,
    })
}

/// Inspect state through an existing transaction during one atomic mutation.
pub fn inspect_transaction(
    transaction: &Transaction<'_>,
    manifest: &AwsRunManifest,
) -> Result<S3RunObservation, EmulatorError> {
    inspect_run(transaction, manifest)
}

/// Return and advance the run-owned durable transition sequence.
pub fn next_sequence(transaction: &Transaction<'_>, run_id: &str) -> Result<u64, EmulatorError> {
    let sequence: u64 = transaction.query_row(
        "SELECT next_sequence FROM aws_runs WHERE run_id=?1",
        [run_id],
        |row| row.get(0),
    )?;
    transaction
        .execute("UPDATE aws_runs SET next_sequence=next_sequence+1 WHERE run_id=?1", [run_id])?;
    Ok(sequence)
}

/// Bind a server-shaped identity to its dense durable allocation row.
///
/// HTTP allocates before parsing. Direct semantic tests may use the reserved
/// identity shape; their provider transaction then reserves exactly the next
/// identity rather than leaving unverifiable counter gaps.
pub fn bind_request_identity(
    transaction: &Transaction<'_>,
    run_id: &str,
    request_id: &str,
) -> Result<(), EmulatorError> {
    let sequence = match classify_request_identity(request_id) {
        RequestIdentity::Custom => return Ok(()),
        RequestIdentity::Reserved(sequence) => sequence,
        RequestIdentity::MalformedReserved => {
            return Err(EmulatorError::InvalidInput(
                "requestId uses Judy's reserved namespace incorrectly",
            ));
        }
    };
    let existing = transaction
        .query_row(
            "SELECT request_id FROM aws_request_allocations WHERE run_id=?1 AND sequence=?2",
            params![run_id, sequence],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    if let Some(existing) = existing {
        return if existing == request_id {
            Ok(())
        } else {
            Err(EmulatorError::InvalidState("server request allocation is substituted"))
        };
    }
    let next: u64 = transaction.query_row(
        "SELECT next_request_sequence FROM aws_runs WHERE run_id=?1",
        [run_id],
        |row| row.get(0),
    )?;
    if sequence != next {
        return Err(EmulatorError::InvalidState("server request allocation is gapped"));
    }
    transaction.execute(
        "INSERT INTO aws_request_allocations(run_id,sequence,request_id) VALUES (?1,?2,?3)",
        params![run_id, sequence, request_id],
    )?;
    transaction.execute(
        "UPDATE aws_runs SET next_request_sequence=next_request_sequence+1 WHERE run_id=?1",
        [run_id],
    )?;
    Ok(())
}

/// Classify the exact request namespace owned by Judy's HTTP allocator.
///
/// Any `judy-` prefix is reserved. Only sixteen lowercase hexadecimal digits
/// encoding a nonzero sequence are valid; malformed lookalikes cannot escape
/// allocation checks by being treated as custom semantic identities.
pub fn classify_request_identity(request_id: &str) -> RequestIdentity {
    let Some(encoded) = request_id.strip_prefix("judy-") else {
        return RequestIdentity::Custom;
    };
    if encoded.len() != 16
        || !encoded.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return RequestIdentity::MalformedReserved;
    }
    match u64::from_str_radix(encoded, 16) {
        Ok(sequence) if sequence > 0 && request_id == format!("judy-{sequence:016x}") => {
            RequestIdentity::Reserved(sequence)
        }
        _ => RequestIdentity::MalformedReserved,
    }
}

/// Classification of one request ID against Judy's reserved HTTP namespace.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RequestIdentity {
    /// A caller-owned semantic identity outside the `judy-` namespace.
    Custom,
    /// An exact server-owned identity with its decoded dense sequence.
    Reserved(u64),
    /// A reserved-prefix lookalike that must fail closed.
    MalformedReserved,
}

/// Allocate dense authority order only for transitions that actually commit.
///
/// Non-mutating retries and service errors never consume this counter, so a
/// scenario can resume at ordinal N+1 without mistaking an expected retry for
/// missing provider evidence.
pub fn next_commit_ordinal(
    transaction: &Transaction<'_>,
    run_id: &str,
) -> Result<u64, EmulatorError> {
    let ordinal: u64 = transaction.query_row(
        "SELECT next_commit_ordinal FROM aws_runs WHERE run_id=?1",
        [run_id],
        |row| row.get(0),
    )?;
    transaction.execute(
        "UPDATE aws_runs SET next_commit_ordinal=next_commit_ordinal+1 WHERE run_id=?1",
        [run_id],
    )?;
    Ok(ordinal)
}

/// Derive a stable resource identity from immutable modeled facts.
pub fn resource_id(run_id: &str, account: &str, name: &str, region: &str) -> String {
    digest_components(RESOURCE_DOMAIN, &[run_id, account, name, region])
}

/// Derive one immutable transition identity after the resulting state is known.
pub fn transition_id(
    run_id: &str,
    sequence: u64,
    request_id: &str,
    bucket: &str,
    region: &str,
    outcome: &str,
    state_digest: &str,
) -> String {
    digest_components(
        TRANSITION_DOMAIN,
        &[run_id, &sequence.to_string(), request_id, bucket, region, outcome, state_digest],
    )
}

/// Domain-separated digest for arbitrary bounded string components.
pub fn digest_components(domain: &[u8], components: &[&str]) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(domain);
    for component in components {
        hasher.update(&(component.len() as u64).to_be_bytes());
        hasher.update(component.as_bytes());
    }
    hasher.finalize().to_hex().to_string()
}

pub fn state_digest(buckets: &[BucketSnapshot]) -> Result<String, EmulatorError> {
    let encoded = serde_json::to_vec(buckets)
        .map_err(|_| EmulatorError::InvalidState("bucket state could not be encoded"))?;
    let mut hasher = blake3::Hasher::new();
    hasher.update(STATE_DOMAIN);
    hasher.update(&encoded);
    Ok(hasher.finalize().to_hex().to_string())
}

fn validate_manifest(manifest: &AwsRunManifest) -> Result<(), EmulatorError> {
    for (name, value) in [
        ("runId", manifest.run_id.as_str()),
        ("authorityDigest", manifest.authority_digest.as_str()),
    ] {
        if !is_digest(value) {
            return Err(EmulatorError::InvalidManifest(name));
        }
    }
    if manifest.account_id.len() != 12
        || !manifest.account_id.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(EmulatorError::InvalidManifest("accountId"));
    }
    validate_region(&manifest.default_region)
        .map_err(|_| EmulatorError::InvalidManifest("defaultRegion"))?;
    if let Some(ResponseLossPolicy { fault_id, occurrence }) = &manifest.response_loss
        && (fault_id.is_empty() || fault_id.len() > 128 || *occurrence == 0)
    {
        return Err(EmulatorError::InvalidManifest("responseLoss"));
    }
    Ok(())
}

pub fn validate_region(region: &str) -> Result<(), EmulatorError> {
    if region.len() < 3
        || region.len() > 32
        || !region
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        return Err(EmulatorError::InvalidInput("region is outside the declared envelope"));
    }
    Ok(())
}

pub fn require_registered(
    connection: &Connection,
    manifest: &AwsRunManifest,
) -> Result<(), EmulatorError> {
    let found = connection
        .query_row("SELECT 1 FROM aws_runs WHERE run_id=?1", [&manifest.run_id], |_| Ok(()))
        .optional()?;
    if found.is_none() {
        return Err(EmulatorError::InvalidState("run is not registered"));
    }
    Ok(())
}

fn is_digest(value: &str) -> bool {
    value.len() == 64
        && value.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn pragma(connection: &Connection, name: &str) -> Result<i64, rusqlite::Error> {
    connection.pragma_query_value(None, name, |row| row.get(0))
}

fn has_user_tables(connection: &Connection) -> Result<bool, rusqlite::Error> {
    let count: i64 = connection.query_row(
        "SELECT count(*) FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%'",
        [],
        |row| row.get(0),
    )?;
    Ok(count != 0)
}
