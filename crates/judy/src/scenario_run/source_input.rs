//! Bounded parsing for one deterministic identified-source JSONL artifact.
//!
//! Parsing is intentionally separate from source reduction. This module checks
//! the complete file's JSON shape and resource bounds before worker creation.
//! Run-bound manifest semantics are checked later, after the scenario identity
//! exists but before Janet case start, presentation, or checkpoint publication.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use judy_schema::NormalizedEvent;
use judy_store::SourceManifest;
use serde::Deserialize;

use crate::protocol::read_protocol_line;

use super::events::MAX_EVENTS;

const SOURCE_SCHEMA_VERSION: u32 = 1;
const SOURCE_ADAPTER_KIND: &str = "judy.identified-jsonl";
const SOURCE_PROTOCOL_VERSION: u32 = 1;
const MAX_SOURCE_RECORDS: usize = MAX_EVENTS * 2 + 1;

/// One completely parsed, bounded source artifact.
#[derive(Debug)]
pub(super) struct IdentifiedSourceTape {
    pub(super) header: SourceHeader,
    pub(super) deliveries: Vec<Delivery>,
}

#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum SourceRecord {
    /// Immutable source identity and explicit authority horizon.
    Source {
        schema_version: u32,
        instance_id: String,
        generation: String,
        normalizer_digest: String,
        event_source: String,
        buffer_item_limit: u32,
        buffer_byte_limit: u64,
        final_ordinal: u64,
    },
    /// One delivery in arrival order; `ordinal` supplies authority order.
    Observation { ordinal: u64, cursor: String, event: NormalizedEvent },
}

/// Validated manifest fields needed by the runtime source reducer.
#[derive(Debug)]
pub(super) struct SourceHeader {
    pub(super) instance_id: String,
    pub(super) generation: String,
    normalizer_digest: String,
    event_source: String,
    buffer_item_limit: u32,
    buffer_byte_limit: u64,
    pub(super) final_ordinal: u64,
}

/// One immutable source delivery retained in arrival order.
#[derive(Debug)]
pub(super) struct Delivery {
    pub(super) ordinal: u64,
    pub(super) cursor: String,
    pub(super) event: NormalizedEvent,
}

impl IdentifiedSourceTape {
    /// Read one self-contained source file without accepting stdin as replayable authority.
    pub(super) fn read(path: &Path) -> Result<Self, String> {
        if path == Path::new("-") {
            return Err(
                "--source requires a replayable file path; standard input has no restart identity"
                    .to_owned(),
            );
        }
        let file = File::open(path).map_err(|error| {
            format!("could not open identified source {}: {error}", path.display())
        })?;
        let mut reader = BufReader::new(file);
        let first = read_source_line(&mut reader, 1)?
            .ok_or_else(|| format!("identified source {} is empty", path.display()))?;
        let SourceRecord::Source {
            schema_version,
            instance_id,
            generation,
            normalizer_digest,
            event_source,
            buffer_item_limit,
            buffer_byte_limit,
            final_ordinal,
        } = first
        else {
            return Err("identified source line 1 must be the source manifest".to_owned());
        };
        if schema_version != SOURCE_SCHEMA_VERSION {
            return Err(format!(
                "identified source schemaVersion {schema_version} is unsupported; expected {SOURCE_SCHEMA_VERSION}"
            ));
        }

        let mut deliveries = Vec::new();
        while let Some(record) = read_source_line(&mut reader, deliveries.len() + 2)? {
            if deliveries.len() == MAX_SOURCE_RECORDS {
                return Err(format!(
                    "identified source exceeds its {MAX_SOURCE_RECORDS} delivery-record limit"
                ));
            }
            match record {
                SourceRecord::Observation { ordinal, cursor, event } => {
                    deliveries.push(Delivery { ordinal, cursor, event });
                }
                SourceRecord::Source { .. } => {
                    return Err(format!(
                        "identified source line {} repeats the immutable manifest",
                        deliveries.len() + 2
                    ));
                }
            }
        }
        Ok(Self {
            header: SourceHeader {
                instance_id,
                generation,
                normalizer_digest,
                event_source,
                buffer_item_limit,
                buffer_byte_limit,
                final_ordinal,
            },
            deliveries,
        })
    }

    /// Bind the artifact's source identity to the already derived scenario run.
    pub(super) fn manifest(&self, run_id: &str) -> SourceManifest {
        SourceManifest {
            run_id: run_id.to_owned(),
            adapter_kind: SOURCE_ADAPTER_KIND.to_owned(),
            protocol_version: SOURCE_PROTOCOL_VERSION,
            instance_id: self.header.instance_id.clone(),
            generation: self.header.generation.clone(),
            normalizer_digest: self.header.normalizer_digest.clone(),
            event_source: self.header.event_source.clone(),
            buffer_item_limit: self.header.buffer_item_limit,
            buffer_byte_limit: self.header.buffer_byte_limit,
        }
    }
}

fn read_source_line(
    reader: &mut impl std::io::BufRead,
    line_number: usize,
) -> Result<Option<SourceRecord>, String> {
    let line = match read_protocol_line(reader)
        .map_err(|error| format!("could not read identified source line {line_number}: {error}"))?
    {
        None => return Ok(None),
        Some(Ok(line)) if line.trim().is_empty() => {
            return Err(format!("identified source line {line_number} is empty"));
        }
        Some(Ok(line)) => line,
        Some(Err("request_too_large")) => {
            return Err(format!("identified source line {line_number} exceeds the JSONL limit"));
        }
        Some(Err(_)) => {
            return Err(format!("identified source line {line_number} is not UTF-8"));
        }
    };
    serde_json::from_str(&line)
        .map(Some)
        .map_err(|error| format!("identified source line {line_number} is invalid: {error}"))
}
