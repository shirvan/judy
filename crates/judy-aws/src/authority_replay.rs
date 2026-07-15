//! Pure replay of validated provider transitions into an independent state.
//!
//! Current bucket rows are evidence to compare after replay, never the source
//! used to decide whether historical outcomes were correct.

use std::collections::{BTreeMap, btree_map::Entry};

use crate::{
    AwsRunManifest, BucketConfigurationMutation, BucketSnapshot, EmulatorError,
    authority_model::{AuditTransition, ConfigurationAudit, CreateAudit, DeleteAudit},
    bucket_create::{validate_bucket_name, validate_request_id},
    bucket_delete::{delete_input_digest, delete_transition_id},
    configuration::{configuration_transition_id, input_digest_from_json, validate_mutation},
    emulator_store::{resource_id, state_digest, transition_id, validate_region},
};

pub struct ReplayResult {
    pub buckets: Vec<BucketSnapshot>,
    pub committed_creates: u64,
}

pub fn replay(
    manifest: &AwsRunManifest,
    transitions: &[AuditTransition],
) -> Result<ReplayResult, EmulatorError> {
    let mut buckets = BTreeMap::<String, BucketSnapshot>::new();
    let mut next_commit_ordinal = 1_u64;
    for transition in transitions {
        match transition {
            AuditTransition::Create(row) => {
                replay_create(manifest, row, &mut buckets, &mut next_commit_ordinal)?;
            }
            AuditTransition::Configuration(row) => replay_configuration(row, &mut buckets)?,
            AuditTransition::Delete(row) => replay_delete(row, &mut buckets)?,
        }
        require_state_digest(&buckets, transition_state_digest(transition))?;
    }
    let buckets = buckets.into_values().collect::<Vec<_>>();
    Ok(ReplayResult { buckets, committed_creates: next_commit_ordinal - 1 })
}

fn replay_create(
    manifest: &AwsRunManifest,
    row: &CreateAudit,
    buckets: &mut BTreeMap<String, BucketSnapshot>,
    next_commit_ordinal: &mut u64,
) -> Result<(), EmulatorError> {
    validate_request_id(&row.request_id)?;
    validate_bucket_name(&row.bucket)?;
    validate_region(&row.region)?;
    let expected_id = transition_id(
        &manifest.run_id,
        row.sequence,
        &row.request_id,
        &row.bucket,
        &row.region,
        &row.outcome,
        &row.state_digest,
    );
    let snapshot: BucketSnapshot = serde_json::from_str(&row.bucket_snapshot_json)
        .map_err(|_| EmulatorError::InvalidState("authority create snapshot is invalid"))?;
    let canonical = serde_json::to_string(&snapshot)
        .map_err(|_| EmulatorError::InvalidState("authority create snapshot is invalid"))?;
    validate_snapshot(manifest, &snapshot)?;
    if expected_id != row.transition_id
        || canonical != row.bucket_snapshot_json
        || snapshot.name != row.bucket
        || snapshot.region != row.region
    {
        return Err(EmulatorError::InvalidState("authority create binding mismatch"));
    }
    match row.outcome.as_str() {
        "created" => {
            if !row.committed
                || row.commit_ordinal != Some(*next_commit_ordinal)
                || snapshot.versioning.is_some()
                || !snapshot.tags.is_empty()
                || snapshot.encryption.is_some()
            {
                return Err(EmulatorError::InvalidState("authority create outcome mismatch"));
            }
            match buckets.entry(row.bucket.clone()) {
                Entry::Vacant(entry) => {
                    entry.insert(snapshot);
                }
                Entry::Occupied(_) => {
                    return Err(EmulatorError::InvalidState("authority create duplicated bucket"));
                }
            }
            *next_commit_ordinal += 1;
        }
        "alreadyOwned" => {
            if row.committed || row.commit_ordinal.is_some() {
                return Err(EmulatorError::InvalidState("authority create outcome mismatch"));
            }
            if buckets.get(&row.bucket) != Some(&snapshot) {
                return Err(EmulatorError::InvalidState("authority historical snapshot mismatch"));
            }
        }
        _ => return Err(EmulatorError::InvalidState("authority create outcome mismatch")),
    }
    Ok(())
}

fn replay_configuration(
    row: &ConfigurationAudit,
    buckets: &mut BTreeMap<String, BucketSnapshot>,
) -> Result<(), EmulatorError> {
    validate_request_id(&row.request_id)?;
    validate_bucket_name(&row.bucket)?;
    let mutation: BucketConfigurationMutation = serde_json::from_str(&row.mutation_json)
        .map_err(|_| EmulatorError::InvalidState("authority configuration input is invalid"))?;
    validate_mutation(&mutation)?;
    let canonical = serde_json::to_string(&mutation)
        .map_err(|_| EmulatorError::InvalidState("authority configuration input is invalid"))?;
    let expected_input = input_digest_from_json(&row.bucket, &canonical);
    let bucket = buckets
        .get_mut(&row.bucket)
        .ok_or(EmulatorError::InvalidState("authority configuration bucket is missing"))?;
    let changed = apply_mutation(bucket, &mutation);
    if canonical != row.mutation_json
        || expected_input != row.input_digest
        || row.operation != mutation.operation_name()
        || row.outcome != if changed { "changed" } else { "unchanged" }
    {
        return Err(EmulatorError::InvalidState("authority configuration binding mismatch"));
    }
    Ok(())
}

fn replay_delete(
    row: &DeleteAudit,
    buckets: &mut BTreeMap<String, BucketSnapshot>,
) -> Result<(), EmulatorError> {
    validate_request_id(&row.request_id)?;
    validate_bucket_name(&row.bucket)?;
    let existed = buckets.remove(&row.bucket).is_some();
    if row.input_digest != delete_input_digest(&row.bucket)
        || row.committed != existed
        || row.outcome != if existed { "deleted" } else { "notFound" }
    {
        return Err(EmulatorError::InvalidState("authority delete binding mismatch"));
    }
    Ok(())
}

pub fn validate_transition_identity(
    run_id: &str,
    transition: &AuditTransition,
) -> Result<(), EmulatorError> {
    let valid = match transition {
        AuditTransition::Create(_) => true,
        AuditTransition::Configuration(row) => {
            row.transition_id
                == configuration_transition_id(
                    run_id,
                    row.sequence,
                    &row.request_id,
                    &row.operation,
                    &row.bucket,
                    &row.input_digest,
                    &row.outcome,
                    &row.state_digest,
                )
        }
        AuditTransition::Delete(row) => {
            row.transition_id
                == delete_transition_id(
                    run_id,
                    row.sequence,
                    &row.request_id,
                    &row.bucket,
                    &row.input_digest,
                    &row.outcome,
                    &row.state_digest,
                )
        }
    };
    if valid {
        Ok(())
    } else {
        Err(EmulatorError::InvalidState("authority transition identity mismatch"))
    }
}

fn apply_mutation(bucket: &mut BucketSnapshot, mutation: &BucketConfigurationMutation) -> bool {
    match mutation {
        BucketConfigurationMutation::PutVersioning { status } => {
            let changed = bucket.versioning != Some(*status);
            bucket.versioning = Some(*status);
            changed
        }
        BucketConfigurationMutation::PutTagging { tags } => {
            let changed = bucket.tags != *tags;
            bucket.tags.clone_from(tags);
            changed
        }
        BucketConfigurationMutation::DeleteTagging => {
            let changed = !bucket.tags.is_empty();
            bucket.tags.clear();
            changed
        }
        BucketConfigurationMutation::PutEncryption { algorithm } => {
            let changed = bucket.encryption != Some(*algorithm);
            bucket.encryption = Some(*algorithm);
            changed
        }
    }
}

fn validate_snapshot(
    manifest: &AwsRunManifest,
    snapshot: &BucketSnapshot,
) -> Result<(), EmulatorError> {
    if snapshot.owner_account != manifest.account_id
        || snapshot.generation != 1
        || snapshot.resource_id
            != resource_id(
                &manifest.run_id,
                &snapshot.owner_account,
                &snapshot.name,
                &snapshot.region,
            )
    {
        return Err(EmulatorError::InvalidState("authority bucket identity mismatch"));
    }
    Ok(())
}

fn require_state_digest(
    buckets: &BTreeMap<String, BucketSnapshot>,
    expected: &str,
) -> Result<(), EmulatorError> {
    let ordered = buckets.values().cloned().collect::<Vec<_>>();
    if state_digest(&ordered)? != expected {
        return Err(EmulatorError::InvalidState("authority transition state mismatch"));
    }
    Ok(())
}

fn transition_state_digest(transition: &AuditTransition) -> &str {
    match transition {
        AuditTransition::Create(row) => &row.state_digest,
        AuditTransition::Configuration(row) => &row.state_digest,
        AuditTransition::Delete(row) => &row.state_digest,
    }
}
