//! Mutation and durability tests for the Alpha terminal proof boundary.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use judy_aws::{
    AwsAuthorityEffect, AwsAuthoritySummary, EffectStatus, ResponseLossObservation,
    S3RunObservation,
};
use judy_praxis::{
    DeleteDeploymentResponse, DeploymentDetail, DeploymentResource, PraxisEvent, ReconcileResult,
    ResourceStatus,
};
use serde::Serialize;
use serde_json::json;

use super::{
    AlphaObservation, PraxisS3Case,
    authority::{PraxisEventCollector, PraxisTerminalFacts},
    terminal::{
        AuthorityExpectation, ProofReopenExpectation, reopen_published, validate_and_publish,
        validate_aws,
    },
    terminal_reopen::{derive_proof_id, persist_bytes},
};

static NEXT_PATH: AtomicU64 = AtomicU64::new(1);

fn test_path(label: &str) -> PathBuf {
    let id = NEXT_PATH.fetch_add(1, Ordering::Relaxed);
    let directory =
        std::env::temp_dir().join(format!("judy-alpha-proof-{label}-{}-{id}", std::process::id()));
    std::fs::create_dir(&directory).expect("proof test directory should create");
    directory.join("proof.json")
}

fn aws(case: PraxisS3Case) -> AwsAuthoritySummary {
    let fault = case == PraxisS3Case::LostResponse;
    AwsAuthoritySummary {
        authority_head: "a".repeat(64),
        run_id: "b".repeat(64),
        model_authority_digest: "c".repeat(64),
        allocated_request_count: 21,
        transition_count: if fault { 6 } else { 5 },
        create_count: if fault { 2 } else { 1 },
        configuration_count: 3,
        delete_count: 1,
        committed_create_count: 1,
        cleanup_count: 0,
        final_state: S3RunObservation { buckets: Vec::new(), state_digest: "d".repeat(64) },
        effects: fault
            .then(|| AwsAuthorityEffect {
                effect_id: "e".repeat(64),
                request_id: "judy-0000000000000002".to_owned(),
                status: EffectStatus::OutcomeRecorded {
                    observation: ResponseLossObservation::ConnectionClosedBeforeResponse {
                        bytes_sent: 0,
                    },
                },
            })
            .into_iter()
            .collect(),
    }
}

fn expected(case: PraxisS3Case) -> AuthorityExpectation<'static> {
    AuthorityExpectation {
        case,
        run_id: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        model_authority_digest: "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
        final_state_digest: "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd",
        create_count: if case == PraxisS3Case::LostResponse { 2 } else { 1 },
        committed_creates: 1,
        completed_faults: usize::from(case == PraxisS3Case::LostResponse),
        dropped_request_id: (case == PraxisS3Case::LostResponse).then_some("judy-0000000000000002"),
    }
}

fn deployment(status: &str, resource_status: &str) -> DeploymentDetail {
    DeploymentDetail {
        key: "judy-manual".to_owned(),
        status: status.to_owned(),
        workspace: String::new(),
        template_path: "inline://template.cue".to_owned(),
        resources: vec![DeploymentResource {
            name: "bucket".to_owned(),
            kind: "S3Bucket".to_owned(),
            key: "judy-manual-bucket".to_owned(),
            status: resource_status.to_owned(),
            outputs: BTreeMap::new(),
            error: String::new(),
            depends_on: Vec::new(),
            conditions: Vec::new(),
        }],
        error: String::new(),
        error_code: String::new(),
        resource_errors: BTreeMap::new(),
        created_at: "2026-01-01T00:00:00Z".to_owned(),
        updated_at: "2026-01-01T00:00:01Z".to_owned(),
    }
}

fn observation(directory: &std::path::Path) -> AlphaObservation {
    let terminal = PraxisTerminalFacts {
        ready_deployment: deployment("Complete", "Ready"),
        ready_resource: ResourceStatus {
            status: "Ready".to_owned(),
            mode: "Managed".to_owned(),
            generation: 1,
            error: String::new(),
        },
        reconcile: ReconcileResult {
            drift: false,
            correcting: false,
            error: String::new(),
            conditions: Vec::new(),
        },
        delete_acknowledgement: DeleteDeploymentResponse {
            deployment_key: "judy-manual".to_owned(),
            status: "Deleting".to_owned(),
        },
        deleted_deployment: deployment("Deleted", "Deleted"),
    };
    let mut collector = PraxisEventCollector::default();
    collector
        .append(&[PraxisEvent { sequence: 1, event: json!({"type":"deployment.deleted"}) }])
        .expect("terminal fixture event should append");
    let praxis_authority =
        collector.finish(1, terminal).expect("terminal fixture authority should close");
    AlphaObservation {
        run_label: "manual".to_owned(),
        case: PraxisS3Case::Clean,
        resumed: false,
        restored_phase: "initialized".to_owned(),
        orchestration_checkpoint: "9".repeat(64),
        run_ledger: directory.join("manual-run.sqlite"),
        account_alias: "judy-manual".to_owned(),
        deployment_key: "judy-manual".to_owned(),
        bucket_name: "judy-manual-bucket".to_owned(),
        aws_run_id: "b".repeat(64),
        model_authority_digest: "c".repeat(64),
        apply_status: "Complete".to_owned(),
        resource_status: "Ready".to_owned(),
        resource_generation: 1,
        event_count: 1,
        event_cursor: 1,
        praxis_authority,
        reconcile_drift: false,
        reconcile_correcting: false,
        aws_buckets_before_delete: 1,
        aws_state_before_delete: "8".repeat(64),
        committed_create_count: 1,
        already_owned_count: 0,
        dropped_create_count: 0,
        completed_fault_count: 0,
        dropped_create_request_ids: Vec::new(),
        scenario_checkpoint: None,
        accepted_commit_ordinal: None,
        unresolved_commit_ordinal: None,
        delete_status: "Deleted".to_owned(),
        aws_buckets_after_delete: 0,
        aws_state_after_delete: "d".repeat(64),
        server_joined: true,
        aws_ledger: directory.join("manual-aws.sqlite"),
        scenario_ledger: None,
    }
}

#[test]
fn control_and_fault_authorities_are_accepted() {
    assert!(validate_aws(&expected(PraxisS3Case::Clean), &aws(PraxisS3Case::Clean)).is_ok());
    assert!(
        validate_aws(&expected(PraxisS3Case::LostResponse), &aws(PraxisS3Case::LostResponse))
            .is_ok()
    );
}

#[test]
fn substitution_ambiguity_cleanup_or_final_state_is_rejected() {
    let expected = expected(PraxisS3Case::LostResponse);
    let mut substituted = aws(PraxisS3Case::LostResponse);
    substituted.run_id = "f".repeat(64);
    assert!(validate_aws(&expected, &substituted).is_err());
    let mut ambiguous = aws(PraxisS3Case::LostResponse);
    ambiguous.effects[0].status = EffectStatus::Ambiguous;
    assert!(validate_aws(&expected, &ambiguous).is_err());
    let mut rebound = aws(PraxisS3Case::LostResponse);
    rebound.effects[0].request_id = "judy-0000000000009999".to_owned();
    assert!(validate_aws(&expected, &rebound).is_err());
    let mut identity = aws(PraxisS3Case::LostResponse);
    identity.effects[0].effect_id = "short".to_owned();
    assert!(validate_aws(&expected, &identity).is_err());
    let mut cleaned = aws(PraxisS3Case::LostResponse);
    cleaned.cleanup_count = 1;
    assert!(validate_aws(&expected, &cleaned).is_err());
    let mut leaked = aws(PraxisS3Case::LostResponse);
    leaked.final_state.state_digest = "0".repeat(64);
    assert!(validate_aws(&expected, &leaked).is_err());
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProofIdentityMutant {
    artifact_schema_version: u8,
    verdict: &'static str,
}

#[test]
fn proof_identity_binds_artifact_schema_and_verdict() {
    let pass =
        derive_proof_id(&ProofIdentityMutant { artifact_schema_version: 1, verdict: "PASS" })
            .expect("control proof identity should derive");
    let failed =
        derive_proof_id(&ProofIdentityMutant { artifact_schema_version: 1, verdict: "FAIL" })
            .expect("verdict mutant identity should derive");
    let next_schema =
        derive_proof_id(&ProofIdentityMutant { artifact_schema_version: 2, verdict: "PASS" })
            .expect("schema mutant identity should derive");

    assert_ne!(pass, failed);
    assert_ne!(pass, next_schema);
}

#[test]
fn published_proof_reopens_without_rewriting_or_rerunning_authorities() {
    let path = test_path("reopen");
    let directory = path.parent().expect("proof fixture should have parent");
    let observation = observation(directory);
    let published = validate_and_publish(observation.clone(), aws(PraxisS3Case::Clean), directory)
        .expect("valid terminal facts should publish");
    let before = std::fs::read(&published.path).expect("published proof should read");
    let expected = ProofReopenExpectation {
        case: observation.case,
        run_label: &observation.run_label,
        account_alias: &observation.account_alias,
        deployment_key: &observation.deployment_key,
        bucket_name: &observation.bucket_name,
        aws_run_id: &observation.aws_run_id,
        model_authority_digest: &observation.model_authority_digest,
        run_ledger: &observation.run_ledger,
        orchestration_checkpoint: &observation.orchestration_checkpoint,
        aws_ledger: &observation.aws_ledger,
        scenario_ledger: observation.scenario_ledger.as_deref(),
    };

    let reopened =
        reopen_published(&published.path, &expected).expect("exact published proof should reopen");

    assert!(reopened.reopened);
    assert_eq!(reopened.proof_id, published.proof_id);
    assert_eq!(reopened.observation, observation);
    assert_eq!(
        std::fs::read(&published.path).expect("reopened proof should remain readable"),
        before
    );
    std::fs::remove_file(&published.path).expect("fixture proof should remove");
    std::fs::remove_dir(directory).expect("fixture directory should remove");
}

#[test]
fn published_proof_reopen_rejects_invocation_substitution() {
    let path = test_path("reopen-substitution");
    let directory = path.parent().expect("proof fixture should have parent");
    let observation = observation(directory);
    let published = validate_and_publish(observation.clone(), aws(PraxisS3Case::Clean), directory)
        .expect("valid terminal facts should publish");
    let expected = ProofReopenExpectation {
        case: observation.case,
        run_label: &observation.run_label,
        account_alias: &observation.account_alias,
        deployment_key: &observation.deployment_key,
        bucket_name: "judy-substituted-bucket",
        aws_run_id: &observation.aws_run_id,
        model_authority_digest: &observation.model_authority_digest,
        run_ledger: &observation.run_ledger,
        orchestration_checkpoint: &observation.orchestration_checkpoint,
        aws_ledger: &observation.aws_ledger,
        scenario_ledger: observation.scenario_ledger.as_deref(),
    };

    assert!(reopen_published(&published.path, &expected).is_err());
    std::fs::remove_file(&published.path).expect("fixture proof should remove");
    std::fs::remove_dir(directory).expect("fixture directory should remove");
}

#[test]
fn durable_publication_refuses_stale_temp_without_deleting_it() {
    let path = test_path("stale");
    let temporary = PathBuf::from(format!("{}.tmp", path.display()));
    std::fs::write(&temporary, b"stale evidence").expect("stale fixture should write");
    assert!(persist_bytes(&path, b"new proof").is_err());
    assert_eq!(std::fs::read(&temporary).expect("stale evidence should remain"), b"stale evidence");
    assert!(!path.exists());
    std::fs::remove_file(temporary).expect("fixture should remove");
    std::fs::remove_dir(path.parent().expect("path should have parent"))
        .expect("directory should remove");
}

#[test]
fn durable_publication_renames_and_removes_its_temp_name() {
    let path = test_path("success");
    persist_bytes(&path, b"proof\n").expect("proof should publish durably");
    assert_eq!(std::fs::read(&path).expect("proof should read"), b"proof\n");
    assert!(!PathBuf::from(format!("{}.tmp", path.display())).exists());
    std::fs::remove_file(&path).expect("fixture should remove");
    std::fs::remove_dir(path.parent().expect("path should have parent"))
        .expect("directory should remove");
}
