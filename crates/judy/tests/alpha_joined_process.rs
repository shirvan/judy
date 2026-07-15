//! Real-process joined recovery matrix against an already-running Praxis stack.
//!
//! This test is ignored by ordinary `cargo test`: it deliberately terminates
//! Judy while Praxis is awaiting the run-owned local AWS endpoint. The public
//! `just alpha-crash-matrix` recipe is the review surface.

use std::{path::PathBuf, process::Command};

use rusqlite::Connection;

const ORCHESTRATION_ROWS: [(&str, &str); 10] = [
    ("after-apply-intent", "Apply"),
    ("before-applied-publication", "PASS"),
    ("after-applied-publication", "PASS"),
    ("after-ready-publication", "PASS"),
    ("after-reconcile-publication", "PASS"),
    ("after-delete-intent", "DeleteDeployment"),
    ("before-delete-acknowledgement-publication", "DeleteDeployment"),
    ("after-delete-acknowledgement-publication", "PASS"),
    ("after-deleted-publication", "PASS"),
    ("after-server-join", "PASS"),
];

const AWS_ROWS: [(&str, &str); 5] = [
    ("after-effect-intent", "IntentRecorded"),
    ("after-scenario-intent", "IntentRecorded"),
    ("after-effect-attempt", "Ambiguous"),
    ("before-effect-outcome", "Ambiguous"),
    ("after-effect-outcome", "PASS"),
];

#[test]
#[ignore = "requires `just up`; run through `just alpha-crash-matrix`"]
fn joined_praxis_process_stops_resume_green_or_explicit_non_green() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let binary = env!("CARGO_BIN_EXE_judy");
    let ledger_dir = root.join("target/judy-alpha-crash-matrix");
    std::fs::create_dir_all(&ledger_dir).expect("matrix ledger directory should exist");
    let pid = std::process::id();
    let mut ordinal = 0_u16;

    for (point, expected) in ORCHESTRATION_ROWS {
        ordinal += 1;
        let run = format!("jm-{pid:x}-{ordinal}");
        let port = port_for(pid, ordinal);
        let stopped = invoke(
            binary,
            &root,
            &ledger_dir,
            &run,
            port,
            Some(("JUDY_ALPHA_TEST_CRASH_POINT", point)),
            false,
        );
        assert_eq!(stopped.status.code(), Some(86), "{point} did not stop at its real boundary");
        assert!(stopped.stdout.is_empty(), "{point} emitted premature terminal output");
        let proof_path = ledger_dir.join(format!("{run}-proof.json"));
        assert!(!proof_path.exists(), "{point} published proof before its terminal boundary");
        let resumed = invoke(binary, &root, &ledger_dir, &run, port, None, true);
        let stdout = String::from_utf8_lossy(&resumed.stdout);
        let stderr = String::from_utf8_lossy(&resumed.stderr);
        if expected == "PASS" {
            assert!(resumed.status.success(), "{point} did not resume: {stderr}");
            assert!(stdout.starts_with("PASS"), "{point} did not publish PASS: {stdout}");
            assert!(stdout.contains("resumed"), "{point} did not explain recovery: {stdout}");
            assert_green_reopen_is_read_only(binary, &root, &ledger_dir, &run, port, point);
        } else {
            assert!(!resumed.status.success(), "{point} must remain non-green");
            assert!(
                stderr.contains("NON-GREEN")
                    && stderr.contains(&format!("will not repeat {expected}")),
                "{point}: {stderr}"
            );
            assert_non_green_is_stable(binary, &root, &ledger_dir, &run, port, &resumed, point);
        }
    }

    ordinal += 1;
    terminal_publication_row(binary, &root, &ledger_dir, pid, ordinal);

    for (point, expected) in AWS_ROWS {
        ordinal += 1;
        let run = format!("jm-{pid:x}-{ordinal}");
        let port = port_for(pid, ordinal);
        let stopped = invoke(
            binary,
            &root,
            &ledger_dir,
            &run,
            port,
            Some(("JUDY_AWS_TEST_CRASH_POINT", point)),
            false,
        );
        assert_eq!(
            stopped.status.code(),
            Some(86),
            "{point} did not stop inside the joined AWS fault path"
        );
        assert!(stopped.stdout.is_empty(), "{point} emitted premature terminal output");
        let resumed = invoke(binary, &root, &ledger_dir, &run, port, None, true);
        let stdout = String::from_utf8_lossy(&resumed.stdout);
        let stderr = String::from_utf8_lossy(&resumed.stderr);
        if expected == "PASS" {
            assert!(resumed.status.success(), "{point} did not resume: {stderr}");
            assert!(stdout.starts_with("PASS") && stdout.contains("resumed"), "{point}: {stdout}");
            assert_green_reopen_is_read_only(binary, &root, &ledger_dir, &run, port, point);
        } else {
            assert!(!resumed.status.success(), "{point} must remain non-green");
            assert!(
                stderr.contains("NON-GREEN")
                    && stderr.contains(expected)
                    && stderr.contains("will not repeat"),
                "{point}: {stderr}"
            );
            assert_non_green_is_stable(binary, &root, &ledger_dir, &run, port, &resumed, point);
        }
    }
}

/// Prove the terminal crash resumes from evidence rather than rerunning the SUT.
fn terminal_publication_row(
    binary: &str,
    root: &std::path::Path,
    ledger_dir: &std::path::Path,
    pid: u32,
    ordinal: u16,
) {
    let point = "after-terminal-proof-publication";
    let run = format!("jm-{pid:x}-{ordinal}");
    let port = port_for(pid, ordinal);
    let stopped = invoke(
        binary,
        root,
        ledger_dir,
        &run,
        port,
        Some(("JUDY_ALPHA_TEST_CRASH_POINT", point)),
        false,
    );
    assert_eq!(stopped.status.code(), Some(86), "{point} did not stop at its real boundary");
    assert!(stopped.stdout.is_empty(), "{point} emitted premature terminal output");
    let proof_path = ledger_dir.join(format!("{run}-proof.json"));
    let proof_before = std::fs::read(&proof_path).expect("terminal crash must retain its proof");
    let counts_before = durable_counts(ledger_dir, &run);
    let resumed = invoke(binary, root, ledger_dir, &run, port, None, true);
    let stdout = String::from_utf8_lossy(&resumed.stdout);
    let stderr = String::from_utf8_lossy(&resumed.stderr);
    assert!(resumed.status.success(), "{point} did not reopen: {stderr}");
    assert!(
        stdout.starts_with("PASS — Judy revalidated the previously published")
            && stdout.contains("no Praxis or AWS-emulator lifecycle was rerun")
            && stdout.contains("did not rewrite it"),
        "{point} did not explain historical validation: {stdout}"
    );
    assert_eq!(
        std::fs::read(&proof_path).expect("reopened proof should remain readable"),
        proof_before,
        "{point} rewrote the published proof"
    );
    assert_eq!(durable_counts(ledger_dir, &run), counts_before, "{point} changed authority");
    let second = invoke(binary, root, ledger_dir, &run, port, None, true);
    assert!(second.status.success(), "{point} did not reopen twice");
    assert_eq!(std::fs::read(&proof_path).expect("proof should remain"), proof_before);
    assert_eq!(durable_counts(ledger_dir, &run), counts_before, "{point} second reopen mutated");
}

#[derive(Debug, Eq, PartialEq)]
struct DurableCounts {
    create: u64,
    configuration: u64,
    delete: u64,
    intent: u64,
    attempt: u64,
    outcome: u64,
    alpha_checkpoint: u64,
}

fn assert_non_green_is_stable(
    binary: &str,
    root: &std::path::Path,
    ledger_dir: &std::path::Path,
    run: &str,
    port: u16,
    first: &std::process::Output,
    point: &str,
) {
    let before = durable_counts(ledger_dir, run);
    let second = invoke(binary, root, ledger_dir, run, port, None, true);
    assert!(!second.status.success(), "{point} became green on a second resume");
    assert_eq!(second.stderr, first.stderr, "{point} changed its typed non-green result");
    assert_eq!(durable_counts(ledger_dir, run), before, "{point} repeated durable work");
    assert!(!ledger_dir.join(format!("{run}-proof.json")).exists(), "{point} published proof");
}

fn assert_green_reopen_is_read_only(
    binary: &str,
    root: &std::path::Path,
    ledger_dir: &std::path::Path,
    run: &str,
    port: u16,
    point: &str,
) {
    let proof = ledger_dir.join(format!("{run}-proof.json"));
    let proof_before = std::fs::read(&proof).expect("green row proof should exist");
    let counts_before = durable_counts(ledger_dir, run);
    let reopened = invoke(binary, root, ledger_dir, run, port, None, true);
    assert!(reopened.status.success(), "{point} proof did not reopen");
    let stdout = String::from_utf8_lossy(&reopened.stdout);
    assert!(stdout.contains("validated the existing durable proof"), "{point}: {stdout}");
    assert_eq!(
        std::fs::read(&proof).expect("proof should remain"),
        proof_before,
        "{point} rewrote proof"
    );
    assert_eq!(durable_counts(ledger_dir, run), counts_before, "{point} mutated a terminal run");
}

fn durable_counts(directory: &std::path::Path, run: &str) -> DurableCounts {
    let aws = Connection::open(directory.join(format!("{run}-aws.sqlite")))
        .expect("AWS ledger should reopen");
    let alpha = Connection::open(directory.join(format!("{run}-run.sqlite")))
        .expect("Alpha ledger should reopen");
    DurableCounts {
        create: count(&aws, "aws_transitions"),
        configuration: count(&aws, "s3_configuration_transitions"),
        delete: count(&aws, "s3_delete_transitions"),
        intent: count(&aws, "effect_intents"),
        attempt: count(&aws, "effect_attempts"),
        outcome: count(&aws, "effect_outcomes"),
        alpha_checkpoint: count(&alpha, "alpha_checkpoints"),
    }
}

fn count(connection: &Connection, table: &str) -> u64 {
    connection
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| row.get(0))
        .expect("matrix table count should read")
}

fn invoke(
    binary: &str,
    root: &std::path::Path,
    ledger_dir: &std::path::Path,
    run: &str,
    port: u16,
    crash: Option<(&str, &str)>,
    resume: bool,
) -> std::process::Output {
    let mut command = Command::new(binary);
    command
        .current_dir(root)
        .args([
            "verify",
            "praxis-s3",
            "--case",
            "lost-response",
            "--run-id",
            run,
            "--aws-bind",
            &format!("0.0.0.0:{port}"),
            "--aws-endpoint",
            &format!("http://host.docker.internal:{port}"),
            "--ledger-dir",
        ])
        .arg(ledger_dir)
        .args(["--timeout", "120s"]);
    if resume {
        command.arg("--resume");
    }
    if let Some((name, value)) = crash {
        command.env(name, value);
    }
    command.output().expect("public Judy process should start")
}

/// Give concurrent reviewer processes separate twenty-port blocks.
fn port_for(pid: u32, ordinal: u16) -> u16 {
    let slot = u16::try_from(pid % 1_000).unwrap_or(0);
    40_000 + slot * 20 + ordinal
}
