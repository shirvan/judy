//! Domain-separated source and observation identities.

use judy_schema::NormalizedEvent;

use crate::{SourceManifest, SourceObservation, StoreError};

use super::{MAX_SOURCE_BUFFER_BYTES, MAX_SOURCE_BUFFER_ITEMS};

const SOURCE_IDENTITY_DOMAIN: &[u8] = b"judy-source-identity-v1\0";
const SOURCE_OBSERVATION_DOMAIN: &[u8] = b"judy-source-observation-v1\0";
const SOURCE_PREFIX_ROOT_DOMAIN: &[u8] = b"judy-source-prefix-root-v1\0";
const SOURCE_PREFIX_ENTRY_DOMAIN: &[u8] = b"judy-source-prefix-entry-v1\0";
const SOURCE_AUTHORITY_DOMAIN: &[u8] = b"judy-source-authority-v1\0";
const MAX_CURSOR_BYTES: usize = 1_024;
const MAX_OBSERVATION_BYTES: u64 = 8 * 1_024 * 1_024;

pub(super) fn validate_manifest(manifest: &SourceManifest) -> Result<(), StoreError> {
    for (name, value) in [
        ("adapterKind", manifest.adapter_kind.as_str()),
        ("instanceId", manifest.instance_id.as_str()),
        ("generation", manifest.generation.as_str()),
        ("eventSource", manifest.event_source.as_str()),
    ] {
        if value.is_empty() || value.len() > 128 || value.chars().any(char::is_control) {
            return Err(StoreError::InvalidSourceManifest(name));
        }
    }
    if manifest.protocol_version == 0 {
        return Err(StoreError::InvalidSourceManifest("protocolVersion"));
    }
    if !is_digest(&manifest.normalizer_digest) {
        return Err(StoreError::InvalidSourceManifest("normalizerDigest"));
    }
    if manifest.buffer_item_limit == 0 || manifest.buffer_item_limit > MAX_SOURCE_BUFFER_ITEMS {
        return Err(StoreError::InvalidSourceManifest("bufferItemLimit"));
    }
    if manifest.buffer_byte_limit == 0 || manifest.buffer_byte_limit > MAX_SOURCE_BUFFER_BYTES {
        return Err(StoreError::InvalidSourceManifest("bufferByteLimit"));
    }
    Ok(())
}

pub(super) fn source_identity_digest(manifest: &SourceManifest) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(SOURCE_IDENTITY_DOMAIN);
    hash_string(&mut hasher, &manifest.run_id);
    hash_string(&mut hasher, &manifest.adapter_kind);
    hasher.update(&manifest.protocol_version.to_be_bytes());
    hash_string(&mut hasher, &manifest.instance_id);
    hash_string(&mut hasher, &manifest.generation);
    hash_string(&mut hasher, &manifest.normalizer_digest);
    hash_string(&mut hasher, &manifest.event_source);
    hasher.update(&manifest.buffer_item_limit.to_be_bytes());
    hasher.update(&manifest.buffer_byte_limit.to_be_bytes());
    hasher.finalize().to_hex().to_string()
}

pub(super) fn validate_observation_shape(
    observation: &SourceObservation,
    expected_identity: &str,
    expected_event_source: &str,
    event: &NormalizedEvent,
) -> Result<Vec<u8>, StoreError> {
    if observation.source_identity_digest != expected_identity {
        return Err(StoreError::SourceIdentityChanged);
    }
    if observation.ordinal == 0 {
        return Err(StoreError::InvalidSourceObservation("ordinal must be one-based"));
    }
    if observation.cursor.is_empty()
        || observation.cursor.len() > MAX_CURSOR_BYTES
        || observation.cursor.chars().any(char::is_control)
    {
        return Err(StoreError::InvalidSourceObservation(
            "cursor is empty, oversized, or control text",
        ));
    }
    if event.source != expected_event_source {
        return Err(StoreError::InvalidSourceObservation(
            "event source differs from the registered cursor source",
        ));
    }
    serde_json::to_vec(event).map_err(StoreError::Encoding)
}

pub(super) fn observation_digest(
    source_identity_digest: &str,
    ordinal: u64,
    cursor: &str,
    event_payload: &[u8],
) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(SOURCE_OBSERVATION_DOMAIN);
    hash_string(&mut hasher, source_identity_digest);
    hasher.update(&ordinal.to_be_bytes());
    hash_string(&mut hasher, cursor);
    hash_bytes(&mut hasher, event_payload);
    hasher.finalize().to_hex().to_string()
}

/// Extend the accepted authority prefix with one exact cursor/observation pair.
///
/// Evidence and replay tapes bind normalized events, but cursor values do not
/// enter either tape. This separate chain prevents two source histories with the
/// same events and final cursor from sharing a proof after an earlier cursor was
/// substituted.
pub(super) fn next_source_authority_head(
    identity_digest: &str,
    previous_head: Option<&str>,
    ordinal: u64,
    cursor: &str,
    observation_digest: &str,
) -> String {
    let previous =
        previous_head.map_or_else(|| source_prefix_root(identity_digest), ToOwned::to_owned);
    let mut hasher = blake3::Hasher::new();
    hasher.update(SOURCE_PREFIX_ENTRY_DOMAIN);
    hash_string(&mut hasher, identity_digest);
    hash_string(&mut hasher, &previous);
    hasher.update(&ordinal.to_be_bytes());
    hash_string(&mut hasher, cursor);
    hash_string(&mut hasher, observation_digest);
    hasher.finalize().to_hex().to_string()
}

/// Bind complete source authority, excluding invocation-local arrival diagnostics.
pub(super) fn source_authority_digest(
    identity_digest: &str,
    acknowledged_ordinal: u64,
    acknowledged_cursor: Option<&str>,
    acknowledged_observation_digest: Option<&str>,
    acknowledged_authority_head: Option<&str>,
    final_ordinal: u64,
) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(SOURCE_AUTHORITY_DOMAIN);
    hash_string(&mut hasher, identity_digest);
    hasher.update(&acknowledged_ordinal.to_be_bytes());
    hash_string(&mut hasher, acknowledged_cursor.unwrap_or(""));
    hash_string(&mut hasher, acknowledged_observation_digest.unwrap_or(""));
    hash_string(
        &mut hasher,
        &acknowledged_authority_head
            .map_or_else(|| source_prefix_root(identity_digest), ToOwned::to_owned),
    );
    hasher.update(&final_ordinal.to_be_bytes());
    hasher.finalize().to_hex().to_string()
}

fn source_prefix_root(identity_digest: &str) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(SOURCE_PREFIX_ROOT_DOMAIN);
    hash_string(&mut hasher, identity_digest);
    hasher.finalize().to_hex().to_string()
}

pub(super) const fn max_observation_bytes() -> u64 {
    MAX_OBSERVATION_BYTES
}

fn is_digest(value: &str) -> bool {
    value.len() == 64
        && value.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn hash_string(hasher: &mut blake3::Hasher, value: &str) {
    hash_bytes(hasher, value.as_bytes());
}

fn hash_bytes(hasher: &mut blake3::Hasher, value: &[u8]) {
    hasher.update(&(value.len() as u64).to_be_bytes());
    hasher.update(value);
}
