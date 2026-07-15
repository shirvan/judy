use std::collections::BTreeSet;

use judy_aws::S3_OPERATION_NAMES;
use serde::Deserialize;

const S3_CONFORMANCE_SOURCE: &str = include_str!("../../../conformance/aws/s3-initial-v1.json");

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Manifest {
    schema_version: String,
    reviewed_at: String,
    service: Service,
    model: Model,
    client_oracles: Vec<ClientOracle>,
    specifications: Vec<String>,
    corroborating_sources: Vec<CorroboratingSource>,
    coverage_detail: String,
    operations: Vec<Operation>,
    global_omissions: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Service {
    sdk_id: String,
    #[serde(rename = "serviceVersion")]
    api_version: String,
    smithy_language_version: String,
    protocol: String,
    scope: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Model {
    repository: String,
    commit: String,
    path: String,
    sha256: String,
    url: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ClientOracle {
    name: String,
    version: String,
    source_commit: Option<String>,
    checksum: String,
    role: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CorroboratingSource {
    name: String,
    url: String,
    role: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Operation {
    name: String,
    shape_id: String,
    method: String,
    path_style_target: String,
    modeled_success_code: u16,
    state: String,
    api_reference: String,
    known_gaps: Vec<String>,
}

#[test]
fn initial_s3_snapshot_is_pinned_and_matches_the_aws_surface() {
    let manifest: Manifest = serde_json::from_str(S3_CONFORMANCE_SOURCE)
        .expect("S3 authority manifest must be valid JSON");

    assert_eq!(manifest.schema_version, "judy.aws.conformance.v1");
    assert_eq!(manifest.reviewed_at, "2026-07-14");
    assert_eq!(manifest.service.sdk_id, "S3");
    assert_eq!(manifest.service.api_version, "2006-03-01");
    assert_eq!(manifest.service.smithy_language_version, "2.0");
    assert_eq!(manifest.service.protocol, "aws.protocols#restXml");
    assert!(!manifest.service.scope.is_empty());

    assert_eq!(manifest.model.repository, "https://github.com/aws/api-models-aws");
    assert_eq!(manifest.model.commit.len(), 40, "model commit must be a full Git SHA");
    assert!(manifest.model.commit.bytes().all(|value| value.is_ascii_hexdigit()));
    assert_eq!(manifest.model.sha256.len(), 64, "model digest must be SHA-256");
    assert!(manifest.model.sha256.bytes().all(|value| value.is_ascii_hexdigit()));
    assert!(manifest.model.path.ends_with("s3-2006-03-01.json"));
    assert!(manifest.model.url.contains(&manifest.model.commit));
    assert!(!manifest.model.url.contains("/main/"), "model URL must not float on main");

    let expected = S3_OPERATION_NAMES.into_iter().collect::<BTreeSet<_>>();
    let actual = manifest
        .operations
        .iter()
        .map(|operation| operation.name.as_str())
        .collect::<BTreeSet<_>>();
    assert_eq!(actual, expected, "AWS surface and authority manifest operation sets drifted");
    assert_eq!(manifest.operations.len(), expected.len(), "manifest contains duplicate operations");

    for operation in &manifest.operations {
        assert_eq!(operation.shape_id, format!("com.amazonaws.s3#{}", operation.name));
        assert!(matches!(operation.method.as_str(), "GET" | "PUT" | "HEAD" | "DELETE"));
        assert!(operation.path_style_target.starts_with('/'));
        assert!(matches!(operation.modeled_success_code, 200 | 204));
        assert!(matches!(
            operation.state.as_str(),
            "modeled"
                | "sdk-verified"
                | "live-verified"
                | "partial"
                | "known-divergence"
                | "unsupported"
        ));
        assert!(operation.api_reference.starts_with("https://docs.aws.amazon.com/"));
        if operation.state == "known-divergence" {
            assert!(!operation.known_gaps.is_empty());
        }
    }

    assert_eq!(success_code(&manifest, "DeleteBucket"), 204);
    assert_eq!(success_code(&manifest, "DeleteBucketTagging"), 204);
    assert!(manifest.specifications.iter().all(|source| source.starts_with("https://")));
    assert!(manifest.client_oracles.iter().all(|oracle| {
        !oracle.name.is_empty()
            && oracle.version.starts_with('v')
            && !oracle.checksum.is_empty()
            && !oracle.role.is_empty()
            && oracle.source_commit.as_ref().is_none_or(|commit| commit.len() == 40)
    }));
    assert!(manifest.corroborating_sources.iter().all(|source| {
        !source.name.is_empty() && source.url.starts_with("https://") && !source.role.is_empty()
    }));
    assert!(manifest.coverage_detail.contains("not-yet-generated"));
    assert!(manifest.global_omissions.iter().any(|omission| omission == "signature-validation"));
}

fn success_code(manifest: &Manifest, name: &str) -> u16 {
    manifest
        .operations
        .iter()
        .find(|operation| operation.name == name)
        .map(|operation| operation.modeled_success_code)
        .expect("operation must exist")
}
