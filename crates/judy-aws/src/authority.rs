//! Complete read-only validation of the local AWS authority journal.
//!
//! Terminal proof callers receive no partial facts: manifest, allocation,
//! transition, effect, cleanup, replay, and current-state checks must all pass
//! before a summary and authority head are constructed.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    AwsAuthoritySummary, CleanupObservation, EmulatorError, S3Emulator,
    authority_effect::validate_effects,
    authority_model::{AuditTransition, ConfigurationAudit, CreateAudit, DeleteAudit},
    authority_replay::{replay, validate_transition_identity},
    cleanup::{cleanup_digest, validate_cleanup_records},
    emulator_store::{
        RequestIdentity, classify_request_identity, digest_components, inspect_run, open,
        state_digest,
    },
};

const AUTHORITY_DOMAIN: &[u8] = b"judy-local-aws-authority-head-v1\0";

impl S3Emulator {
    /// Validate and summarize every durable fact relied on by terminal proof.
    ///
    /// # Errors
    ///
    /// Returns an error before exposing a summary when any identity, sequence,
    /// input, outcome, state, effect, cleanup, or counter binding is missing,
    /// gapped, substituted, ambiguous in storage shape, or corrupt.
    pub fn inspect_authority(&self) -> Result<AwsAuthoritySummary, EmulatorError> {
        let connection = open(self.path())?;
        validate_foreign_keys(&connection)?;
        let counters = validate_manifest_row(&connection, self)?;
        let loaded = load_transitions(&connection, self)?;
        let transitions = loaded.transitions;
        let mut facts = loaded.facts;
        validate_dense_transitions(&transitions, counters.transition)?;
        let allocations =
            validate_allocations(&connection, self, &transitions, counters.request, &mut facts)?;
        let replayed = replay(self.manifest(), &transitions)?;
        if counters.commit != replayed.committed_creates + 1 {
            return Err(EmulatorError::InvalidState("authority commit ordinal counter mismatch"));
        }
        let (cleanup_count, replayed_final) =
            validate_cleanups(&connection, self, replayed.buckets, &mut facts)?;
        let current = inspect_run(&connection, self.manifest())?;
        if current.buckets != replayed_final
            || current.state_digest != state_digest(&replayed_final)?
        {
            return Err(EmulatorError::InvalidState("authority replay differs from current state"));
        }
        let effects = validate_effects(&connection, self, &mut facts)?;
        let final_state_fact = serde_json::to_string(&current)
            .map_err(|_| EmulatorError::InvalidState("authority final state encoding failed"))?;
        facts.push(format!("finalState:{final_state_fact}"));
        facts.insert(
            0,
            serde_json::to_string(self.manifest())
                .map_err(|_| EmulatorError::InvalidState("authority manifest encoding failed"))?,
        );
        facts.push(format!(
            "counters:{}:{}:{}",
            counters.transition, counters.request, counters.commit
        ));
        let components = facts.iter().map(String::as_str).collect::<Vec<_>>();
        let authority_head = digest_components(AUTHORITY_DOMAIN, &components);
        Ok(AwsAuthoritySummary {
            authority_head,
            run_id: self.manifest().run_id.clone(),
            model_authority_digest: self.manifest().authority_digest.clone(),
            allocated_request_count: allocations,
            transition_count: u64::try_from(transitions.len())
                .map_err(|_| EmulatorError::InvalidState("authority count overflow"))?,
            create_count: loaded.create_count,
            configuration_count: loaded.configuration_count,
            delete_count: loaded.delete_count,
            committed_create_count: replayed.committed_creates,
            cleanup_count,
            final_state: current,
            effects,
        })
    }
}

struct Counters {
    transition: u64,
    request: u64,
    commit: u64,
}

struct LoadedTransitions {
    transitions: Vec<AuditTransition>,
    facts: Vec<String>,
    create_count: u64,
    configuration_count: u64,
    delete_count: u64,
}

fn validate_manifest_row(
    connection: &rusqlite::Connection,
    emulator: &S3Emulator,
) -> Result<Counters, EmulatorError> {
    let row = connection.query_row(
        "SELECT authority_digest,account_id,default_region,response_loss_fault_id,
                response_loss_occurrence,next_sequence,next_request_sequence,next_commit_ordinal
         FROM aws_runs WHERE run_id=?1",
        [&emulator.manifest().run_id],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<u64>>(4)?,
                row.get::<_, u64>(5)?,
                row.get::<_, u64>(6)?,
                row.get::<_, u64>(7)?,
            ))
        },
    )?;
    let manifest = emulator.manifest();
    let declared_fault = manifest.response_loss.as_ref().map(|policy| policy.fault_id.clone());
    let declared_occurrence = manifest.response_loss.as_ref().map(|policy| policy.occurrence);
    if (row.0, row.1, row.2, row.3, row.4)
        != (
            manifest.authority_digest.clone(),
            manifest.account_id.clone(),
            manifest.default_region.clone(),
            declared_fault,
            declared_occurrence,
        )
    {
        return Err(EmulatorError::InvalidState("authority manifest row mismatch"));
    }
    Ok(Counters { transition: row.5, request: row.6, commit: row.7 })
}

fn load_transitions(
    connection: &rusqlite::Connection,
    emulator: &S3Emulator,
) -> Result<LoadedTransitions, EmulatorError> {
    let mut ordered = BTreeMap::new();
    let mut facts = Vec::new();
    let run = &emulator.manifest().run_id;
    let mut statement = connection.prepare(
        "SELECT transition_id,sequence,request_id,bucket,region,outcome,committed,
                commit_ordinal,bucket_snapshot_json,state_digest
         FROM aws_transitions WHERE run_id=?1 ORDER BY sequence",
    )?;
    let rows = statement.query_map([run], |row| {
        Ok(CreateAudit {
            transition_id: row.get(0)?,
            sequence: row.get(1)?,
            request_id: row.get(2)?,
            bucket: row.get(3)?,
            region: row.get(4)?,
            outcome: row.get(5)?,
            committed: row.get(6)?,
            commit_ordinal: row.get(7)?,
            bucket_snapshot_json: row.get(8)?,
            state_digest: row.get(9)?,
        })
    })?;
    let mut create_count = 0;
    for row in rows {
        let row = row?;
        let transition = AuditTransition::Create(row);
        facts.push(transition_fact(&transition)?);
        insert_transition(&mut ordered, transition)?;
        create_count += 1;
    }
    drop(statement);
    let mut statement = connection.prepare(
        "SELECT transition_id,sequence,request_id,operation,bucket,mutation_json,input_digest,
                outcome,state_digest FROM s3_configuration_transitions
         WHERE run_id=?1 ORDER BY sequence",
    )?;
    let rows = statement.query_map([run], |row| {
        Ok(ConfigurationAudit {
            transition_id: row.get(0)?,
            sequence: row.get(1)?,
            request_id: row.get(2)?,
            operation: row.get(3)?,
            bucket: row.get(4)?,
            mutation_json: row.get(5)?,
            input_digest: row.get(6)?,
            outcome: row.get(7)?,
            state_digest: row.get(8)?,
        })
    })?;
    let mut configuration_count = 0;
    for row in rows {
        let row = row?;
        let transition = AuditTransition::Configuration(row);
        facts.push(transition_fact(&transition)?);
        insert_transition(&mut ordered, transition)?;
        configuration_count += 1;
    }
    drop(statement);
    let mut statement = connection.prepare(
        "SELECT transition_id,sequence,request_id,bucket,input_digest,outcome,committed,state_digest
         FROM s3_delete_transitions WHERE run_id=?1 ORDER BY sequence",
    )?;
    let rows = statement.query_map([run], |row| {
        Ok(DeleteAudit {
            transition_id: row.get(0)?,
            sequence: row.get(1)?,
            request_id: row.get(2)?,
            bucket: row.get(3)?,
            input_digest: row.get(4)?,
            outcome: row.get(5)?,
            committed: row.get(6)?,
            state_digest: row.get(7)?,
        })
    })?;
    let mut delete_count = 0;
    for row in rows {
        let row = row?;
        let transition = AuditTransition::Delete(row);
        facts.push(transition_fact(&transition)?);
        insert_transition(&mut ordered, transition)?;
        delete_count += 1;
    }
    let transitions = ordered.into_values().collect::<Vec<_>>();
    for transition in &transitions {
        validate_transition_identity(run, transition)?;
    }
    Ok(LoadedTransitions { transitions, facts, create_count, configuration_count, delete_count })
}

fn transition_fact(transition: &AuditTransition) -> Result<String, EmulatorError> {
    serde_json::to_string(transition)
        .map_err(|_| EmulatorError::InvalidState("authority transition encoding failed"))
}

fn insert_transition(
    ordered: &mut BTreeMap<u64, AuditTransition>,
    transition: AuditTransition,
) -> Result<(), EmulatorError> {
    if ordered.insert(transition.sequence(), transition).is_some() {
        return Err(EmulatorError::InvalidState("authority transition sequence duplicated"));
    }
    Ok(())
}

fn validate_dense_transitions(
    transitions: &[AuditTransition],
    next_sequence: u64,
) -> Result<(), EmulatorError> {
    let mut request_ids = BTreeSet::new();
    for (index, transition) in transitions.iter().enumerate() {
        if transition.sequence() != u64::try_from(index + 1).unwrap_or(u64::MAX) {
            return Err(EmulatorError::InvalidState("authority transition sequence gap"));
        }
        if !request_ids.insert(transition_request_id(transition)) {
            return Err(EmulatorError::InvalidState("authority transition request duplicated"));
        }
    }
    if next_sequence != u64::try_from(transitions.len()).unwrap_or(u64::MAX) + 1 {
        return Err(EmulatorError::InvalidState("authority transition counter mismatch"));
    }
    Ok(())
}

fn validate_foreign_keys(connection: &rusqlite::Connection) -> Result<(), EmulatorError> {
    let violations: u64 =
        connection
            .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| row.get(0))?;
    if violations == 0 {
        Ok(())
    } else {
        Err(EmulatorError::InvalidState("authority foreign-key binding mismatch"))
    }
}

fn validate_allocations(
    connection: &rusqlite::Connection,
    emulator: &S3Emulator,
    transitions: &[AuditTransition],
    next_request: u64,
    facts: &mut Vec<String>,
) -> Result<u64, EmulatorError> {
    let mut allocations = BTreeMap::new();
    let mut statement = connection.prepare(
        "SELECT sequence,request_id FROM aws_request_allocations WHERE run_id=?1 ORDER BY sequence",
    )?;
    let rows = statement.query_map([&emulator.manifest().run_id], |row| {
        Ok((row.get::<_, u64>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (sequence, request_id) = row?;
        if request_id != format!("judy-{sequence:016x}")
            || allocations.insert(sequence, request_id.clone()).is_some()
        {
            return Err(EmulatorError::InvalidState("authority request allocation mismatch"));
        }
        facts.push(format!("request:{sequence}:{request_id}"));
    }
    for sequence in 1..next_request {
        let expected = format!("judy-{sequence:016x}");
        if allocations.get(&sequence).map(String::as_str) != Some(expected.as_str()) {
            return Err(EmulatorError::InvalidState("authority request allocation gap"));
        }
    }
    if allocations.keys().any(|sequence| *sequence >= next_request) {
        return Err(EmulatorError::InvalidState("authority request counter mismatch"));
    }
    for transition in transitions {
        match classify_request_identity(transition_request_id(transition)) {
            RequestIdentity::Custom => {}
            RequestIdentity::Reserved(sequence)
                if allocations.get(&sequence).map(String::as_str)
                    == Some(transition_request_id(transition)) => {}
            RequestIdentity::Reserved(_) => {
                return Err(EmulatorError::InvalidState(
                    "authority transition lacks its request allocation",
                ));
            }
            RequestIdentity::MalformedReserved => {
                return Err(EmulatorError::InvalidState(
                    "authority transition has malformed reserved request identity",
                ));
            }
        }
    }
    u64::try_from(allocations.len())
        .map_err(|_| EmulatorError::InvalidState("authority count overflow"))
}

fn transition_request_id(transition: &AuditTransition) -> &str {
    match transition {
        AuditTransition::Create(row) => &row.request_id,
        AuditTransition::Configuration(row) => &row.request_id,
        AuditTransition::Delete(row) => &row.request_id,
    }
}

fn validate_cleanups(
    connection: &rusqlite::Connection,
    emulator: &S3Emulator,
    mut replayed: Vec<crate::BucketSnapshot>,
    facts: &mut Vec<String>,
) -> Result<(u64, Vec<crate::BucketSnapshot>), EmulatorError> {
    validate_cleanup_records(connection, &emulator.manifest().run_id)?;
    let mut statement = connection.prepare(
        "SELECT ordinal,removed,remaining,state_digest,already_clean,record_digest
         FROM cleanup_records WHERE run_id=?1 ORDER BY ordinal",
    )?;
    let rows = statement.query_map([&emulator.manifest().run_id], |row| {
        Ok((
            row.get::<_, u64>(0)?,
            CleanupObservation {
                removed: row.get(1)?,
                remaining: row.get(2)?,
                state_digest: row.get(3)?,
                already_clean: row.get(4)?,
            },
            row.get::<_, String>(5)?,
        ))
    })?;
    let mut count = 0;
    for row in rows {
        let (ordinal, observation, digest) = row?;
        count += 1;
        let expected_removed = if ordinal == 1 {
            u64::try_from(replayed.len())
                .map_err(|_| EmulatorError::InvalidState("authority count overflow"))?
        } else {
            0
        };
        replayed.clear();
        if ordinal != count
            || observation.removed != expected_removed
            || observation.remaining != 0
            || observation.already_clean != (ordinal > 1)
            || observation.state_digest != state_digest(&replayed)?
            || digest != cleanup_digest(&emulator.manifest().run_id, ordinal, &observation)
        {
            return Err(EmulatorError::InvalidState("authority cleanup binding mismatch"));
        }
        let observation_json = serde_json::to_string(&observation)
            .map_err(|_| EmulatorError::InvalidState("authority cleanup encoding failed"))?;
        facts.push(format!("cleanup:{ordinal}:{observation_json}:{digest}"));
    }
    Ok((count, replayed))
}
