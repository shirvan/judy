//! Resume-aware Praxis lifecycle driven solely through documented public HTTP.
//!
//! Mutating SUT calls are surrounded by durable intent/acknowledgement states.
//! A read may be repeated after restart. An Apply or `DeleteDeployment` with only
//! an intent is never repeated: Judy either observes its public consequence or
//! returns an explicit non-green ambiguity.

use std::time::{Duration, Instant};

use judy_aws::{EncryptionAlgorithm, S3Emulator, VersioningStatus};
use judy_praxis::{AccountConfiguration, ApplyRequest, LocalHttpEndpoint, PraxisClient};

use super::{
    authority::{PraxisAuthoritySummary, PraxisEventCollector, PraxisTerminalFacts},
    crash::{CrashPoint, CrashProbe},
    resume::{ReadyFacts, ReconciledFacts, ResumeLedger, ResumeState},
    setup::RunNames,
};

const REGION: &str = "us-west-2";
const POLL_INTERVAL: Duration = Duration::from_millis(250);
const INTENT_DISCOVERY: Duration = Duration::from_secs(3);

/// Exact facts needed by the final dual-authority validator.
#[derive(Debug)]
pub(super) struct LifecycleObservation {
    pub(super) apply_status: String,
    pub(super) resource_status: String,
    pub(super) resource_generation: i64,
    pub(super) praxis_authority: PraxisAuthoritySummary,
    pub(super) reconcile_drift: bool,
    pub(super) reconcile_correcting: bool,
    pub(super) aws_buckets_before_delete: usize,
    pub(super) aws_state_before_delete: String,
    pub(super) delete_status: String,
    pub(super) aws_buckets_after_delete: usize,
    pub(super) aws_state_after_delete: String,
}

/// Advance from the last authenticated checkpoint through normal deletion.
pub(super) async fn execute(
    client: &PraxisClient,
    emulator: &S3Emulator,
    advertised_aws: &LocalHttpEndpoint,
    names: &RunNames,
    ledger: &mut ResumeLedger,
    crash: CrashProbe,
) -> Result<LifecycleObservation, String> {
    // Reapplying this exact isolated account configuration is intentionally the
    // only repeated mutation: it is a complete replacement under a run-owned
    // alias and must precede any recovered Praxis retry reaching Judy.
    client
        .configure_account(
            &names.account,
            &AccountConfiguration {
                region: REGION.to_owned(),
                access_key_id: "JUDYALPHA1".to_owned(),
                secret_access_key: "judy-alpha1-local-only-secret".to_owned(),
                aws_endpoint: advertised_aws.clone(),
            },
        )
        .await
        .map_err(|error| format!("could not configure run-owned Praxis account: {error}"))?;

    match ledger.state() {
        ResumeState::Initialized => apply_fresh(client, names, ledger, crash).await?,
        ResumeState::ApplyIntent => recover_apply_intent(client, names, ledger).await?,
        _ => {}
    }
    if matches!(ledger.state(), ResumeState::Applied) {
        let ready = observe_ready(client, emulator, names).await?;
        ledger.publish(ResumeState::Ready { facts: ready })?;
        crash.reach(CrashPoint::AfterReadyPublication);
    }
    if let ResumeState::Ready { facts } = ledger.state().clone() {
        let reconcile = client
            .reconcile_s3(&names.bucket)
            .await
            .map_err(|error| format!("explicit S3 reconciliation failed: {error}"))?;
        if reconcile.drift || reconcile.correcting || !reconcile.error.is_empty() {
            return Err(format!(
                "explicit reconciliation was not drift-free: drift={}, correcting={}, error={}",
                reconcile.drift, reconcile.correcting, reconcile.error
            ));
        }
        ledger.publish(ResumeState::Reconciled {
            facts: ReconciledFacts { ready: facts, reconcile },
        })?;
        crash.reach(CrashPoint::AfterReconcilePublication);
    }
    if let ResumeState::Reconciled { facts } = ledger.state().clone() {
        ledger.publish(ResumeState::DeleteIntent { facts })?;
        crash.reach(CrashPoint::AfterDeleteIntent);
        let deletion = client
            .delete_deployment(&names.deployment, false)
            .await
            .map_err(|error| format!("Praxis did not queue normal deployment deletion: {error}"))?;
        validate_delete_ack(&deletion, names)?;
        crash.reach(CrashPoint::BeforeDeleteAcknowledgementPublication);
        let ResumeState::DeleteIntent { facts } = ledger.state().clone() else {
            return Err("Alpha delete intent changed before acknowledgement".to_owned());
        };
        ledger.publish(ResumeState::DeleteAcknowledged { facts, acknowledgement: deletion })?;
        crash.reach(CrashPoint::AfterDeleteAcknowledgementPublication);
    }
    if matches!(ledger.state(), ResumeState::DeleteIntent { .. }) {
        return Err(format!(
            "NON-GREEN — delete intent in {} has no durable Praxis acknowledgement; Judy will not repeat DeleteDeployment",
            ledger.path().display()
        ));
    }
    if let ResumeState::DeleteAcknowledged { facts, acknowledgement } = ledger.state().clone() {
        let deleted = poll_deployment(client, &names.deployment, "Deleted").await?;
        validate_deleted(&deleted, names)?;
        ledger.publish(ResumeState::Deleted { facts, acknowledgement, deployment: deleted })?;
        crash.reach(CrashPoint::AfterDeletedPublication);
    }
    finish(client, emulator, ledger.state()).await
}

async fn apply_fresh(
    client: &PraxisClient,
    names: &RunNames,
    ledger: &mut ResumeLedger,
    crash: CrashProbe,
) -> Result<(), String> {
    ledger.publish(ResumeState::ApplyIntent)?;
    crash.reach(CrashPoint::AfterApplyIntent);
    let accepted = client
        .apply(&ApplyRequest {
            template: bucket_template(&names.bucket),
            deployment_key: names.deployment.clone(),
            account: names.account.clone(),
        })
        .await
        .map_err(|error| format!("Praxis did not accept the S3 deployment: {error}"))?;
    if accepted.deployment_key != names.deployment {
        return Err("Praxis Apply returned a substituted deployment identity".to_owned());
    }
    crash.reach(CrashPoint::BeforeAppliedPublication);
    ledger.publish(ResumeState::Applied)?;
    crash.reach(CrashPoint::AfterAppliedPublication);
    Ok(())
}

async fn recover_apply_intent(
    client: &PraxisClient,
    names: &RunNames,
    ledger: &mut ResumeLedger,
) -> Result<(), String> {
    let deadline = Instant::now() + INTENT_DISCOVERY;
    loop {
        match client.find_deployment(&names.deployment).await {
            Ok(Some(detail)) if detail.key == names.deployment => {
                ledger.publish(ResumeState::Applied)?;
                return Ok(());
            }
            Ok(Some(_)) => {
                return Err("Praxis returned a substituted deployment identity".to_owned());
            }
            Ok(None) if Instant::now() < deadline => {
                tokio::time::sleep(POLL_INTERVAL).await;
            }
            Ok(None) => {
                return Err(format!(
                    "NON-GREEN — Apply intent in {} has no observable deployment; Judy will not repeat Apply",
                    ledger.path().display()
                ));
            }
            Err(error) => return Err(format!("could not resolve durable Apply intent: {error}")),
        }
    }
}

async fn observe_ready(
    client: &PraxisClient,
    emulator: &S3Emulator,
    names: &RunNames,
) -> Result<ReadyFacts, String> {
    let deployment = poll_deployment(client, &names.deployment, "Complete").await?;
    let [resource] = deployment.resources.as_slice() else {
        return Err("Praxis Complete deployment did not contain exactly one resource".to_owned());
    };
    if resource.name != "bucket"
        || resource.kind != "S3Bucket"
        || resource.key != names.bucket
        || resource.status != "Ready"
    {
        return Err("Praxis Complete resource differed from the declared S3 bucket".to_owned());
    }
    let status = client
        .get_s3_status(&names.bucket)
        .await
        .map_err(|error| format!("could not read public S3 driver status: {error}"))?;
    if status.status != "Ready" || status.mode != "Managed" || status.generation != 1 {
        return Err("public S3 status was not Ready/Managed/generation 1".to_owned());
    }
    let aws = emulator
        .inspect_run()
        .map_err(|error| format!("could not independently inspect Judy AWS state: {error}"))?;
    validate_bucket_state(&aws, &names.bucket)?;
    Ok(ReadyFacts { deployment, resource: status, aws })
}

async fn finish(
    client: &PraxisClient,
    emulator: &S3Emulator,
    state: &ResumeState,
) -> Result<LifecycleObservation, String> {
    let ResumeState::Deleted { facts, acknowledgement, deployment } = state else {
        return Err("Alpha lifecycle did not reach a durably observed Deleted phase".to_owned());
    };
    let aws_after = emulator
        .inspect_run()
        .map_err(|error| format!("could not inspect Judy AWS state after deletion: {error}"))?;
    if !aws_after.buckets.is_empty() {
        return Err("Praxis reported Deleted while Judy still retained a bucket".to_owned());
    }
    let (events, count) = collect_terminal_events(client, &deployment.key).await?;
    let praxis_authority = events.finish(
        count,
        PraxisTerminalFacts {
            ready_deployment: facts.ready.deployment.clone(),
            ready_resource: facts.ready.resource.clone(),
            reconcile: facts.reconcile.clone(),
            delete_acknowledgement: acknowledgement.clone(),
            deleted_deployment: deployment.clone(),
        },
    )?;
    Ok(LifecycleObservation {
        apply_status: facts.ready.deployment.status.clone(),
        resource_status: facts.ready.resource.status.clone(),
        resource_generation: facts.ready.resource.generation,
        praxis_authority,
        reconcile_drift: facts.reconcile.drift,
        reconcile_correcting: facts.reconcile.correcting,
        aws_buckets_before_delete: facts.ready.aws.buckets.len(),
        aws_state_before_delete: facts.ready.aws.state_digest.clone(),
        delete_status: deployment.status.clone(),
        aws_buckets_after_delete: aws_after.buckets.len(),
        aws_state_after_delete: aws_after.state_digest,
    })
}

async fn collect_terminal_events(
    client: &PraxisClient,
    deployment: &str,
) -> Result<(PraxisEventCollector, u64), String> {
    let mut cursor = 0;
    let mut events = PraxisEventCollector::default();
    let count = client
        .event_count(deployment)
        .await
        .map_err(|error| format!("could not read terminal Praxis event count: {error}"))?;
    while cursor < count {
        let batch = client
            .list_events_since(deployment, cursor)
            .await
            .map_err(|error| format!("could not read contiguous Praxis events: {error}"))?;
        if batch.next_cursor() <= cursor {
            return Err("Praxis event page made no progress before the Count horizon".to_owned());
        }
        events.append(batch.events())?;
        cursor = batch.next_cursor();
    }
    let final_count = client
        .event_count(deployment)
        .await
        .map_err(|error| format!("could not close terminal Praxis event horizon: {error}"))?;
    if cursor != count || final_count != count {
        return Err("Praxis event Count changed while closing the terminal prefix".to_owned());
    }
    Ok((events, count))
}

async fn poll_deployment(
    client: &PraxisClient,
    deployment: &str,
    expected: &str,
) -> Result<judy_praxis::DeploymentDetail, String> {
    loop {
        let detail = client
            .get_deployment(deployment)
            .await
            .map_err(|error| format!("could not read public Praxis deployment state: {error}"))?;
        if detail.status == expected {
            return Ok(detail);
        }
        if matches!(detail.status.as_str(), "Failed" | "Cancelled" | "AwaitingApproval") {
            return Err(format!(
                "Praxis reached terminal non-success status {}: {}",
                detail.status, detail.error
            ));
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

fn validate_delete_ack(
    value: &judy_praxis::DeleteDeploymentResponse,
    names: &RunNames,
) -> Result<(), String> {
    if value.deployment_key == names.deployment && value.status == "Deleting" {
        Ok(())
    } else {
        Err("Praxis returned an unexpected normal-delete acknowledgement".to_owned())
    }
}

fn validate_deleted(value: &judy_praxis::DeploymentDetail, names: &RunNames) -> Result<(), String> {
    let [resource] = value.resources.as_slice() else {
        return Err("Praxis Deleted deployment did not retain one resource tombstone".to_owned());
    };
    if value.key == names.deployment
        && value.status == "Deleted"
        && resource.name == "bucket"
        && resource.kind == "S3Bucket"
        && resource.key == names.bucket
        && resource.status == "Deleted"
    {
        Ok(())
    } else {
        Err("Praxis Deleted tombstone differed from the declared S3 bucket".to_owned())
    }
}

fn validate_bucket_state(value: &judy_aws::S3RunObservation, name: &str) -> Result<(), String> {
    let [bucket] = value.buckets.as_slice() else {
        return Err("Judy did not observe exactly one bucket".to_owned());
    };
    if bucket.name == name
        && bucket.region == REGION
        && bucket.generation == 1
        && bucket.versioning == Some(VersioningStatus::Enabled)
        && bucket.encryption == Some(EncryptionAlgorithm::Aes256)
        && bucket.tags.get("judy").map(String::as_str) == Some("alpha1")
    {
        Ok(())
    } else {
        Err("Judy's S3 state differed from the declared bucket configuration".to_owned())
    }
}

fn bucket_template(bucket: &str) -> String {
    format!(
        r#"resources: bucket: {{
    apiVersion: "praxis.io/v1"
    kind: "S3Bucket"
    metadata: name: "{bucket}"
    spec: {{
        region: "us-west-2"
        versioning: true
        acl: "private"
        encryption: {{enabled: true, algorithm: "AES256"}}
        tags: judy: "alpha1"
    }}
}}"#
    )
}
