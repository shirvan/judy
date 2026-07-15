//! Exact private `SQLite` schema for the bounded S3 emulator.
//!
//! Keeping DDL separate makes the storage mechanics readable. Judy is
//! experimental and does not yet promise database migrations; incompatible
//! sidecars fail closed.

pub const APPLICATION_ID: i64 = 0x4A41_5753; // ASCII `JAWS`: Judy AWS.
pub const USER_VERSION: i64 = 1;

pub const SCHEMA: &str = r"
CREATE TABLE aws_runs (
    run_id TEXT PRIMARY KEY NOT NULL CHECK(length(run_id)=64),
    authority_digest TEXT NOT NULL CHECK(length(authority_digest)=64),
    account_id TEXT NOT NULL CHECK(length(account_id)=12),
    default_region TEXT NOT NULL,
    response_loss_fault_id TEXT,
    response_loss_occurrence INTEGER,
    next_sequence INTEGER NOT NULL DEFAULT 1 CHECK(next_sequence > 0),
    next_request_sequence INTEGER NOT NULL DEFAULT 1 CHECK(next_request_sequence > 0),
    next_commit_ordinal INTEGER NOT NULL DEFAULT 1 CHECK(next_commit_ordinal > 0)
) STRICT;

CREATE TABLE aws_request_allocations (
    run_id TEXT NOT NULL,
    sequence INTEGER NOT NULL CHECK(sequence > 0),
    request_id TEXT NOT NULL,
    PRIMARY KEY(run_id, sequence),
    UNIQUE(run_id, request_id),
    FOREIGN KEY(run_id) REFERENCES aws_runs(run_id) ON DELETE RESTRICT
) STRICT;

CREATE TABLE s3_buckets (
    resource_id TEXT PRIMARY KEY NOT NULL CHECK(length(resource_id)=64),
    run_id TEXT NOT NULL,
    name TEXT NOT NULL,
    region TEXT NOT NULL,
    owner_account TEXT NOT NULL,
    generation INTEGER NOT NULL CHECK(generation=1),
    versioning TEXT CHECK(versioning IS NULL OR versioning IN ('Enabled','Suspended')),
    tags_json TEXT NOT NULL DEFAULT '{}',
    encryption TEXT CHECK(encryption IS NULL OR encryption IN ('AES256','aws:kms')),
    UNIQUE(run_id, name),
    FOREIGN KEY(run_id) REFERENCES aws_runs(run_id) ON DELETE RESTRICT
) STRICT;

CREATE TABLE s3_configuration_transitions (
    transition_id TEXT PRIMARY KEY NOT NULL CHECK(length(transition_id)=64),
    run_id TEXT NOT NULL,
    sequence INTEGER NOT NULL CHECK(sequence > 0),
    request_id TEXT NOT NULL,
    operation TEXT NOT NULL CHECK(operation IN (
        'PutBucketVersioning','PutBucketTagging','DeleteBucketTagging','PutBucketEncryption'
    )),
    bucket TEXT NOT NULL,
    mutation_json TEXT NOT NULL,
    input_digest TEXT NOT NULL CHECK(length(input_digest)=64),
    outcome TEXT NOT NULL CHECK(outcome IN ('changed','unchanged')),
    state_digest TEXT NOT NULL CHECK(length(state_digest)=64),
    UNIQUE(run_id, sequence),
    UNIQUE(run_id, request_id),
    FOREIGN KEY(run_id) REFERENCES aws_runs(run_id) ON DELETE RESTRICT
) STRICT;

CREATE TABLE s3_delete_transitions (
    transition_id TEXT PRIMARY KEY NOT NULL CHECK(length(transition_id)=64),
    run_id TEXT NOT NULL,
    sequence INTEGER NOT NULL CHECK(sequence > 0),
    request_id TEXT NOT NULL,
    operation TEXT NOT NULL CHECK(operation='DeleteBucket'),
    bucket TEXT NOT NULL,
    input_digest TEXT NOT NULL CHECK(length(input_digest)=64),
    outcome TEXT NOT NULL CHECK(outcome IN ('deleted','notFound')),
    committed INTEGER NOT NULL CHECK(committed IN (0,1)),
    state_digest TEXT NOT NULL CHECK(length(state_digest)=64),
    UNIQUE(run_id, sequence),
    UNIQUE(run_id, request_id),
    FOREIGN KEY(run_id) REFERENCES aws_runs(run_id) ON DELETE RESTRICT
) STRICT;

CREATE TABLE aws_transitions (
    transition_id TEXT PRIMARY KEY NOT NULL CHECK(length(transition_id)=64),
    run_id TEXT NOT NULL,
    sequence INTEGER NOT NULL CHECK(sequence > 0),
    request_id TEXT NOT NULL,
    operation TEXT NOT NULL CHECK(operation='CreateBucket'),
    bucket TEXT NOT NULL,
    region TEXT NOT NULL,
    outcome TEXT NOT NULL CHECK(outcome IN ('created','alreadyOwned')),
    committed INTEGER NOT NULL CHECK(committed IN (0,1)),
    commit_ordinal INTEGER CHECK(commit_ordinal IS NULL OR commit_ordinal > 0),
    bucket_snapshot_json TEXT NOT NULL,
    state_digest TEXT NOT NULL CHECK(length(state_digest)=64),
    UNIQUE(run_id, sequence),
    UNIQUE(run_id, request_id),
    UNIQUE(run_id, commit_ordinal),
    CHECK((committed=1 AND commit_ordinal IS NOT NULL) OR
          (committed=0 AND commit_ordinal IS NULL)),
    FOREIGN KEY(run_id) REFERENCES aws_runs(run_id) ON DELETE RESTRICT
) STRICT;

CREATE TABLE effect_intents (
    effect_id TEXT PRIMARY KEY NOT NULL CHECK(length(effect_id)=64),
    run_id TEXT NOT NULL,
    fault_id TEXT NOT NULL,
    occurrence INTEGER NOT NULL CHECK(occurrence > 0),
    request_id TEXT NOT NULL,
    transition_id TEXT NOT NULL,
    state_digest TEXT NOT NULL CHECK(length(state_digest)=64),
    capability TEXT NOT NULL CHECK(capability='aws.s3.loseResponse'),
    phase TEXT NOT NULL CHECK(phase='afterCommit'),
    UNIQUE(run_id, fault_id, occurrence),
    FOREIGN KEY(run_id) REFERENCES aws_runs(run_id) ON DELETE RESTRICT,
    FOREIGN KEY(transition_id) REFERENCES aws_transitions(transition_id) ON DELETE RESTRICT
) STRICT;

CREATE TABLE effect_attempts (
    effect_id TEXT PRIMARY KEY NOT NULL,
    attempt_kind TEXT NOT NULL CHECK(attempt_kind='dropResponse'),
    FOREIGN KEY(effect_id) REFERENCES effect_intents(effect_id) ON DELETE RESTRICT
) STRICT;

CREATE TABLE effect_outcomes (
    effect_id TEXT PRIMARY KEY NOT NULL,
    outcome TEXT NOT NULL CHECK(outcome='connectionClosedBeforeResponse'),
    bytes_sent INTEGER NOT NULL CHECK(bytes_sent >= 0),
    outcome_digest TEXT NOT NULL CHECK(length(outcome_digest)=64),
    FOREIGN KEY(effect_id) REFERENCES effect_intents(effect_id) ON DELETE RESTRICT
) STRICT;

CREATE TABLE cleanup_records (
    run_id TEXT NOT NULL,
    ordinal INTEGER NOT NULL CHECK(ordinal > 0),
    removed INTEGER NOT NULL CHECK(removed >= 0),
    remaining INTEGER NOT NULL CHECK(remaining >= 0),
    state_digest TEXT NOT NULL CHECK(length(state_digest)=64),
    already_clean INTEGER NOT NULL CHECK(already_clean IN (0,1)),
    record_digest TEXT NOT NULL CHECK(length(record_digest)=64),
    PRIMARY KEY(run_id, ordinal),
    FOREIGN KEY(run_id) REFERENCES aws_runs(run_id) ON DELETE RESTRICT
) STRICT;
";
