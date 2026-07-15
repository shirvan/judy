//! Public-process regression for human AWS fault authority wording.

use std::process::Command;

#[test]
fn aws_fault_demo_names_judy_as_authorizer_and_renders_plain_authority_values() {
    let scenario = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../janet/scenarios/s3_response_loss.janet");
    let output = Command::new(env!("CARGO_BIN_EXE_judy"))
        .arg("aws-fault-demo")
        .arg(scenario)
        .output()
        .expect("public Judy process should start");
    assert!(output.status.success(), "demo failed: {}", String::from_utf8_lossy(&output.stderr));
    let stdout = String::from_utf8(output.stdout).expect("human output must be UTF-8");
    assert!(
        stdout
            .contains("PASS — Judy authorized one scenario-selected post-commit S3 response loss")
    );
    assert!(stdout.contains(
        "Policy   checked-in scenario selected lose-first-create-response occurrence 1; Judy validated and authorized it"
    ));
    assert!(stdout.contains("AWS commit ordinal 1 · unresolved none"));
    assert!(!stdout.contains("Janet authorized"));
    assert!(!stdout.contains("Some("));
}
