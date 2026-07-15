//! `SQLite` identity, durability policy, and initial public schema.

/// `SQLite` `application_id` containing the ASCII bytes `JUDY`.
pub const APPLICATION_ID: i64 = 0x4A55_4459;
/// Only durable schema version understood by this crate.
///
/// Judy is experimental and has no database migration contract. Any other
/// value fails closed rather than being interpreted as an older compatible
/// layout.
pub const USER_VERSION: i64 = 1;
/// Current checkpoint-envelope format stored inside the current database schema.
///
/// This discriminator belongs to checkpoint payloads; it is not an older
/// database schema accepted by the connection boundary.
pub const CHECKPOINT_FORMAT_VERSION: i64 = 1;

/// Initial public schema.
///
/// `checkpoint_publications` is the sole recovery authority. Checkpoint rows are
/// immutable content and may remain unreferenced after a crash between staging
/// and publication. Composite foreign keys prevent a pointer or parent from
/// crossing run identities.
pub const CURRENT_SCHEMA: &str = r"
CREATE TABLE runs (
    run_id                  TEXT PRIMARY KEY NOT NULL CHECK (length(run_id) = 64),
    scenario_digest         TEXT NOT NULL CHECK (length(scenario_digest) = 64),
    scenario_payload        BLOB NOT NULL,
    case_id                 TEXT NOT NULL CHECK (length(case_id) > 0),
    seed                    TEXT NOT NULL CHECK (length(seed) > 0),
    runtime_identity_digest TEXT NOT NULL CHECK (length(runtime_identity_digest) = 64),
    baseline_digest         TEXT NOT NULL CHECK (length(baseline_digest) = 64)
) STRICT;

CREATE TABLE checkpoints (
    checkpoint_id   TEXT PRIMARY KEY NOT NULL CHECK (length(checkpoint_id) = 64),
    run_id          TEXT NOT NULL,
    parent_id       TEXT,
    lineage_digest  TEXT NOT NULL CHECK (length(lineage_digest) = 64),
    format_version  INTEGER NOT NULL CHECK (format_version = 1),
    evidence_cursor INTEGER NOT NULL CHECK (evidence_cursor >= 0),
    evidence_head   TEXT NOT NULL CHECK (length(evidence_head) = 64),
    replay_cursor   INTEGER NOT NULL CHECK (replay_cursor >= 0),
    replay_head     TEXT NOT NULL CHECK (length(replay_head) = 64),
    checkpoint_payload BLOB NOT NULL,
    state_digest    TEXT NOT NULL CHECK (length(state_digest) = 64),
    state_payload   BLOB NOT NULL,
    UNIQUE (checkpoint_id, run_id),
    FOREIGN KEY (run_id) REFERENCES runs(run_id) ON DELETE RESTRICT,
    FOREIGN KEY (parent_id, run_id)
        REFERENCES checkpoints(checkpoint_id, run_id) ON DELETE RESTRICT
) STRICT;

CREATE TABLE checkpoint_publications (
    run_id        TEXT PRIMARY KEY NOT NULL,
    checkpoint_id TEXT NOT NULL,
    FOREIGN KEY (run_id) REFERENCES runs(run_id) ON DELETE RESTRICT,
    FOREIGN KEY (checkpoint_id, run_id)
        REFERENCES checkpoints(checkpoint_id, run_id) ON DELETE RESTRICT
) STRICT;

CREATE TABLE terminal_proofs (
    run_id           TEXT PRIMARY KEY NOT NULL,
    checkpoint_id    TEXT NOT NULL,
    format_version   INTEGER NOT NULL CHECK (format_version = 1),
    evidence_cursor  INTEGER NOT NULL CHECK (evidence_cursor >= 0),
    evidence_head    TEXT NOT NULL CHECK (length(evidence_head) = 64),
    replay_cursor    INTEGER NOT NULL CHECK (replay_cursor >= 0),
    replay_head      TEXT NOT NULL CHECK (length(replay_head) = 64),
    state_digest     TEXT NOT NULL CHECK (length(state_digest) = 64),
    source_authority_digest TEXT CHECK (
        source_authority_digest IS NULL OR length(source_authority_digest) = 64
    ),
    proof_id         TEXT NOT NULL CHECK (length(proof_id) = 64),
    replay_verified  INTEGER NOT NULL CHECK (replay_verified = 1),
    outcome          TEXT NOT NULL CHECK (
        outcome IN ('pass', 'scenarioProposedFail', 'criteriaNonGreen', 'inconclusive')
    ),
    FOREIGN KEY (run_id) REFERENCES runs(run_id) ON DELETE RESTRICT,
    FOREIGN KEY (checkpoint_id, run_id)
        REFERENCES checkpoints(checkpoint_id, run_id) ON DELETE RESTRICT
) STRICT;

CREATE TABLE ingestion_sources (
    run_id                    TEXT PRIMARY KEY NOT NULL,
    identity_digest           TEXT NOT NULL CHECK (length(identity_digest) = 64),
    adapter_kind              TEXT NOT NULL CHECK (length(adapter_kind) BETWEEN 1 AND 128),
    protocol_version          INTEGER NOT NULL CHECK (protocol_version > 0),
    instance_id               TEXT NOT NULL CHECK (length(instance_id) BETWEEN 1 AND 128),
    generation                TEXT NOT NULL CHECK (length(generation) BETWEEN 1 AND 128),
    normalizer_digest         TEXT NOT NULL CHECK (length(normalizer_digest) = 64),
    event_source              TEXT NOT NULL CHECK (length(event_source) BETWEEN 1 AND 128),
    buffer_item_limit         INTEGER NOT NULL CHECK (buffer_item_limit BETWEEN 1 AND 4096),
    buffer_byte_limit         INTEGER NOT NULL CHECK (buffer_byte_limit BETWEEN 1 AND 67108864),
    acknowledged_ordinal      INTEGER NOT NULL DEFAULT 0 CHECK (acknowledged_ordinal >= 0),
    acknowledged_cursor       TEXT,
    acknowledged_digest       TEXT CHECK (
        acknowledged_digest IS NULL OR length(acknowledged_digest) = 64
    ),
    acknowledged_authority_head TEXT CHECK (
        acknowledged_authority_head IS NULL OR length(acknowledged_authority_head) = 64
    ),
    health                    TEXT NOT NULL DEFAULT 'active' CHECK (
        health IN ('active', 'complete', 'gap')
    ),
    declared_final_ordinal    INTEGER CHECK (declared_final_ordinal >= 0),
    gap_expected_ordinal      INTEGER CHECK (gap_expected_ordinal > 0),
    gap_first_buffered_ordinal INTEGER CHECK (gap_first_buffered_ordinal > 0),
    UNIQUE (run_id, identity_digest),
    FOREIGN KEY (run_id) REFERENCES runs(run_id) ON DELETE RESTRICT
) STRICT;

CREATE TABLE source_pending_observations (
    run_id          TEXT NOT NULL,
    ordinal         INTEGER NOT NULL CHECK (ordinal > 0),
    cursor           TEXT NOT NULL CHECK (length(cursor) BETWEEN 1 AND 1024),
    observation_digest TEXT NOT NULL CHECK (length(observation_digest) = 64),
    event_payload    BLOB NOT NULL,
    payload_bytes    INTEGER NOT NULL CHECK (payload_bytes > 0),
    PRIMARY KEY (run_id, ordinal),
    UNIQUE (run_id, cursor),
    FOREIGN KEY (run_id) REFERENCES ingestion_sources(run_id) ON DELETE RESTRICT
) STRICT;

CREATE TABLE source_observations (
    run_id          TEXT NOT NULL,
    ordinal         INTEGER NOT NULL CHECK (ordinal > 0),
    cursor           TEXT NOT NULL CHECK (length(cursor) BETWEEN 1 AND 1024),
    observation_digest TEXT NOT NULL CHECK (length(observation_digest) = 64),
    authority_head   TEXT NOT NULL CHECK (length(authority_head) = 64),
    event_payload    BLOB NOT NULL,
    checkpoint_id   TEXT NOT NULL,
    PRIMARY KEY (run_id, ordinal),
    UNIQUE (run_id, cursor),
    FOREIGN KEY (run_id) REFERENCES ingestion_sources(run_id) ON DELETE RESTRICT,
    FOREIGN KEY (checkpoint_id, run_id)
        REFERENCES checkpoints(checkpoint_id, run_id) ON DELETE RESTRICT
) STRICT;

CREATE TABLE source_heartbeats (
    run_id          TEXT PRIMARY KEY NOT NULL,
    heartbeat_sequence INTEGER NOT NULL CHECK (heartbeat_sequence > 0),
    observed_ordinal INTEGER NOT NULL CHECK (observed_ordinal >= 0),
    diagnostic      TEXT NOT NULL CHECK (length(diagnostic) <= 512),
    FOREIGN KEY (run_id) REFERENCES ingestion_sources(run_id) ON DELETE RESTRICT
) STRICT;
";
