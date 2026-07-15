//! Exact normalized-event and fault-declaration contract for the S3 gate.
//!
//! Keeping these pure constructors beside one fail-closed declaration check
//! makes the Rust/Janet boundary reviewable independently from worker and
//! durable-session lifecycle. These functions create evidence only; they have
//! no socket, `SQLite`, or effect-execution authority.

use std::collections::BTreeMap;

use judy_aws::{AwsRequestContext, CommittedBucket, ResponseLossSelection};
use judy_schema::NormalizedEvent;
use serde_json::{Value, json};

pub(super) const EVENT_NAME: &str = "aws.operation.committed";
pub(super) const INTENT_EVENT_NAME: &str = "aws.effect.intentRecorded";
const EVENT_SOURCE: &str = "judy.aws";
const EVENT_PHASE: &str = "afterCommit";
const EFFECT_KIND: &str = "aws.s3.loseResponse";
const EFFECT_TARGET: &str = "currentAwsResponse";

/// Build the only committed-operation event shape this capability accepts.
pub(super) fn committed_event(
    context: &AwsRequestContext,
    committed: &CommittedBucket,
) -> Result<NormalizedEvent, String> {
    let bucket = committed.bucket();
    let sequence = committed
        .commit_ordinal()
        .checked_mul(2)
        .and_then(|value| value.checked_sub(1))
        .ok_or("AWS event sequence overflowed")?;
    Ok(NormalizedEvent {
        schema_version: 1,
        sequence,
        logical_time: committed.commit_ordinal(),
        source: EVENT_SOURCE.to_owned(),
        subject: format!("s3.bucket.{}", bucket.name),
        name: EVENT_NAME.to_owned(),
        phase: Some(EVENT_PHASE.to_owned()),
        attempt: Some(1),
        data: [
            ("service".to_owned(), json!("s3")),
            ("operation".to_owned(), json!("CreateBucket")),
            ("requestId".to_owned(), json!(context.request_id)),
            ("bucket".to_owned(), json!(bucket.name)),
            ("region".to_owned(), json!(bucket.region)),
            ("transitionId".to_owned(), json!(committed.transition_id())),
            ("stateDigest".to_owned(), json!(committed.state_digest())),
        ]
        .into(),
    })
}

/// Record cross-ledger intent identity as evidence, never as an executor call.
pub(super) fn intent_event(
    context: &AwsRequestContext,
    committed: &CommittedBucket,
    selection: &ResponseLossSelection,
    effect_id: &str,
) -> Result<NormalizedEvent, String> {
    let sequence =
        committed.commit_ordinal().checked_mul(2).ok_or("AWS event sequence overflowed")?;
    Ok(NormalizedEvent {
        schema_version: 1,
        sequence,
        logical_time: committed.commit_ordinal(),
        source: EVENT_SOURCE.to_owned(),
        subject: format!("s3.bucket.{}", committed.bucket().name),
        name: INTENT_EVENT_NAME.to_owned(),
        phase: Some(EVENT_PHASE.to_owned()),
        attempt: Some(1),
        data: [
            ("service".to_owned(), json!("s3")),
            ("operation".to_owned(), json!("CreateBucket")),
            ("requestId".to_owned(), json!(context.request_id)),
            ("commitOrdinal".to_owned(), json!(committed.commit_ordinal())),
            ("transitionId".to_owned(), json!(committed.transition_id())),
            ("stateDigest".to_owned(), json!(committed.state_digest())),
            ("faultId".to_owned(), json!(selection.fault_id)),
            ("occurrence".to_owned(), json!(selection.occurrence)),
            ("effectId".to_owned(), json!(effect_id)),
        ]
        .into(),
    })
}

/// Recover the dense provider ordinal from its odd commit-event sequence.
pub(super) fn commit_ordinal_from_sequence(sequence: u64) -> Result<u64, String> {
    if sequence == 0 || sequence.is_multiple_of(2) {
        return Err("AWS committed-operation event has an invalid authority sequence".to_owned());
    }
    Ok(sequence.div_ceil(2))
}

/// Reject scenarios that weaken or broaden the executable AWS capability.
pub(super) fn validate_aws_fault_contract(
    scenario: &judy_schema::GenericScenario,
) -> Result<(), String> {
    if !scenario.temporal_claims.is_empty() {
        return Err(
            "AWS response gate does not yet accept temporal claims without a provider watermark"
                .to_owned(),
        );
    }
    if scenario.faults.len() != 1 {
        return Err("AWS response gate requires exactly one bounded fault declaration".to_owned());
    }
    let fault = &scenario.faults[0];
    let expected_data: BTreeMap<String, Value> =
        [("operation".to_owned(), json!("CreateBucket")), ("service".to_owned(), json!("s3"))]
            .into();
    if fault.matcher.name != EVENT_NAME
        || fault.matcher.source.as_deref() != Some(EVENT_SOURCE)
        || fault.matcher.subject.is_some()
        || fault.matcher.phase.as_deref() != Some(EVENT_PHASE)
        || fault.matcher.attempt != Some(1)
        || fault.matcher.data_equals != expected_data
        || fault.effect.kind != EFFECT_KIND
        || fault.effect.target.as_deref() != Some(EFFECT_TARGET)
        || !fault.effect.data.is_empty()
    {
        return Err(
            "AWS response gate fault must exactly match judy.aws/aws.operation.committed/afterCommit attempt 1 with s3 CreateBucket data and aws.s3.loseResponse targeting currentAwsResponse"
                .to_owned(),
        );
    }
    Ok(())
}
