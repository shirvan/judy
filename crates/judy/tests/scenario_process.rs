use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use judy_core::TerminalOutcome;
use judy_store::{Ledger, SourceHealth};
use rusqlite::Connection;
use serde_json::Value;

fn scenario_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../janet/scenarios").join(name)
}

fn run_counter(events: &str, stdin: Option<&str>, output: Option<&str>, verbose: bool) -> Output {
    run_counter_with_report(events, stdin, output, verbose, None)
}

fn run_counter_with_report(
    events: &str,
    stdin: Option<&str>,
    output: Option<&str>,
    verbose: bool,
    report: Option<&std::path::Path>,
) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_judy"));
    command
        .env_clear()
        .arg("run")
        .arg(scenario_path("counter.janet"))
        .arg("--events")
        .arg(events)
        .arg("--case-id")
        .arg("process-test")
        .arg("--seed")
        .arg("fixed-seed")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(output) = output {
        command.arg("-o").arg(output);
    }
    if verbose {
        command.arg("--verbose");
    }
    if let Some(report) = report {
        command.arg("--report").arg(report);
    }
    if stdin.is_some() {
        command.stdin(Stdio::piped());
    } else {
        command.stdin(Stdio::null());
    }
    let mut child = command.spawn().expect("scenario runner should start");
    if let Some(input) = stdin {
        child
            .stdin
            .take()
            .expect("runner stdin should exist")
            .write_all(input.as_bytes())
            .expect("event tape should write");
    }
    child.wait_with_output().expect("scenario runner should exit")
}

fn temporary_report(label: &str) -> PathBuf {
    std::env::temp_dir().join(format!("judy-{label}-{}.html", std::process::id()))
}

fn temporary_ledger(label: &str) -> PathBuf {
    std::env::temp_dir().join(format!("judy-{label}-{}.sqlite", std::process::id()))
}

fn run_durable_counter(
    ledger: &std::path::Path,
    events: &std::path::Path,
    crash_point: Option<&str>,
) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_judy"));
    command
        .env_clear()
        .arg("run")
        .arg(scenario_path("counter.janet"))
        .arg("--events")
        .arg(events)
        .arg("--case-id")
        .arg("process-test")
        .arg("--seed")
        .arg("fixed-seed")
        .arg("--ledger")
        .arg(ledger)
        .arg("-o")
        .arg("json")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(point) = crash_point {
        command.env("JUDY_TEST_CRASH_POINT", point);
    }
    command.output().expect("durable scenario runner should execute")
}

fn run_durable_counter_human(ledger: &std::path::Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_judy"))
        .env_clear()
        .arg("run")
        .arg(scenario_path("counter.janet"))
        .arg("--events")
        .arg(scenario_path("counter.events.jsonl"))
        .arg("--case-id")
        .arg("process-test")
        .arg("--seed")
        .arg("fixed-seed")
        .arg("--ledger")
        .arg(ledger)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("durable human scenario runner should execute")
}

fn run_identified_source(
    ledger: &std::path::Path,
    source: &std::path::Path,
    output: Option<&str>,
    crash_point: Option<&str>,
    replace_worker_after: Option<u64>,
) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_judy"));
    command
        .env_clear()
        .arg("run")
        .arg(scenario_path("identified-counter.janet"))
        .arg("--source")
        .arg(source)
        .arg("--ledger")
        .arg(ledger)
        .arg("--case-id")
        .arg("identified-process-test")
        .arg("--seed")
        .arg("fixed-seed")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(output) = output {
        command.arg("-o").arg(output);
    }
    if let Some(point) = crash_point {
        command.env("JUDY_TEST_CRASH_POINT", point);
    }
    if let Some(ordinal) = replace_worker_after {
        command.arg("--replace-worker-after").arg(ordinal.to_string());
    }
    command.output().expect("identified source runner should execute")
}

fn run_temporal(watermark: Option<u64>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_judy"));
    command
        .env_clear()
        .arg("run")
        .arg(scenario_path("temporal.janet"))
        .arg("--events")
        .arg(scenario_path("temporal.events.jsonl"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(watermark) = watermark {
        command.arg("--watermark").arg(watermark.to_string());
    }
    command.output().expect("temporal scenario runner should execute")
}

fn run_durable_temporal(ledger: &std::path::Path, watermark: Option<u64>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_judy"));
    command
        .env_clear()
        .arg("run")
        .arg(scenario_path("temporal.janet"))
        .arg("--events")
        .arg(scenario_path("temporal.events.jsonl"))
        .arg("--ledger")
        .arg(ledger)
        .arg("-o")
        .arg("json")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(watermark) = watermark {
        command.arg("--watermark").arg(watermark.to_string());
    }
    command.output().expect("durable temporal scenario runner should execute")
}

#[test]
fn temporal_horizon_requires_an_explicit_supplied_watermark() {
    let open = run_temporal(None);
    assert!(!open.status.success(), "an open horizon must remain non-green");
    let open_stdout = String::from_utf8(open.stdout).expect("human output should be UTF-8");
    assert!(open_stdout.starts_with("INCONCLUSIVE — Exercise bounded temporal claims"));
    assert!(open_stdout.contains("no authoritative watermark closed it"));
    assert!(open_stdout.contains("PENDING  Temporal ready-quiescent"));

    let closed = run_temporal(Some(4));
    assert!(closed.status.success(), "the explicit complete horizon should pass");
    let closed_stdout = String::from_utf8(closed.stdout).expect("human output should be UTF-8");
    assert!(closed_stdout.starts_with("PASS — Exercise bounded temporal claims"));
    assert!(closed_stdout.contains("Closure  SUPPLIED watermark through logical time 4"));
    assert!(closed_stdout.contains("PASS  Temporal ready-quiescent"));
}

#[test]
fn durable_open_horizon_stays_inconclusive_after_restart() {
    let ledger = LedgerGuard::new("temporal-inconclusive");
    let first = run_durable_temporal(&ledger.0, None);
    assert!(!first.status.success(), "an open horizon must remain non-green");
    let first = transcript(&first.stdout);
    let run_id = first
        .last()
        .and_then(|record| record["proof"]["runId"].as_str())
        .expect("inconclusive result must include run identity");

    // The store independently rederives the terminal outcome from the current
    // checkpoint. This guards against persistence accidentally translating an
    // unresolved horizon into either PASS or an ordinary scenario failure.
    let terminal = Ledger::open(&ledger.0)
        .expect("temporal ledger must reopen")
        .load_terminal_proof(run_id)
        .expect("temporal terminal proof must validate")
        .expect("temporal terminal proof must exist");
    assert_eq!(terminal.outcome(), TerminalOutcome::Inconclusive);

    let resumed = run_durable_temporal(&ledger.0, None);
    assert!(!resumed.status.success(), "restart must not close an unsupplied horizon");
    assert_authoritative_transcript_eq(&first, &transcript(&resumed.stdout));
}

fn remove_ledger(path: &std::path::Path) {
    for suffix in ["", "-wal", "-shm"] {
        let candidate = PathBuf::from(format!("{}{suffix}", path.display()));
        if candidate.exists() {
            std::fs::remove_file(candidate).expect("temporary ledger file should be removable");
        }
    }
}

#[derive(Debug)]
struct LedgerGuard(PathBuf);

impl LedgerGuard {
    fn new(label: &str) -> Self {
        Self(temporary_ledger(label))
    }
}

impl Drop for LedgerGuard {
    fn drop(&mut self) {
        remove_ledger(&self.0);
    }
}

fn transcript(output: &[u8]) -> Vec<Value> {
    String::from_utf8(output.to_vec())
        .expect("transcript should be UTF-8")
        .lines()
        .map(|line| serde_json::from_str(line).expect("transcript line should be JSON"))
        .collect()
}

fn assert_no_source_execution_publication(ledger: &std::path::Path) {
    let connection = Connection::open(ledger).expect("rejected source ledger must open");
    let (sources, publications, terminal_proofs): (u64, u64, u64) = connection
        .query_row(
            "SELECT (SELECT COUNT(*) FROM ingestion_sources),
                    (SELECT COUNT(*) FROM checkpoint_publications),
                    (SELECT COUNT(*) FROM terminal_proofs)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .expect("rejected source publication counts must read");
    assert_eq!(sources, 0, "invalid source semantics must not register authority");
    assert_eq!(publications, 0, "invalid source semantics must not publish a checkpoint");
    assert_eq!(terminal_proofs, 0, "invalid source semantics must not publish a result");
}

#[test]
fn public_identified_source_reduces_real_janet_and_reports_cursor_authority() {
    let source = scenario_path("identified-counter.source.jsonl");
    let human_ledger = LedgerGuard::new("identified-human");
    let human = run_identified_source(&human_ledger.0, &source, None, None, Some(2));
    assert!(
        human.status.success(),
        "identified run failed: {}",
        String::from_utf8_lossy(&human.stderr)
    );
    let human = String::from_utf8(human.stdout).expect("human source output must be UTF-8");
    for expected in [
        "PASS — Reduce one identified source in authority order",
        "Tested   identified-counter with 3 acknowledged events",
        "Authority #1 cursor-1 counter.increment → #2 cursor-2 counter.increment → #3 cursor-3 counter.increment",
        "Source   COMPLETE  checked-in-counter generation generation-1 · ordinal 3/3 · cursor cursor-3",
        "1 duplicate(s) suppressed · 1 delivery(s) buffered · 1 worker replacement(s)",
        "Mode     DURABLE IDENTIFIED-SOURCE SCENARIO",
        "Proof    PASS — a fresh Judy worker repeated all 5 decisions",
    ] {
        assert!(human.contains(expected), "missing {expected:?} in:\n{human}");
    }

    let json_ledger = LedgerGuard::new("identified-json");
    let json = run_identified_source(&json_ledger.0, &source, Some("json"), None, Some(2));
    assert!(json.status.success(), "JSON source run failed");
    let records = transcript(&json.stdout);
    assert_eq!(records.len(), 4, "three decisions plus one result must be emitted");
    for (index, record) in records[..3].iter().enumerate() {
        let ordinal = u64::try_from(index + 1).expect("fixture ordinal must fit u64");
        assert_eq!(record["sourceOrdinal"], ordinal);
        assert_eq!(record["sourceCursor"], format!("cursor-{ordinal}"));
    }
    let source = &records.last().expect("terminal result")["proof"]["source"];
    assert_eq!(source["instanceId"], "checked-in-counter");
    assert_eq!(source["acknowledgedOrdinal"], 3);
    assert_eq!(source["finalOrdinal"], 3);
    assert_eq!(source["acknowledgedCursor"], "cursor-3");
    assert_eq!(source["duplicatesSuppressed"], 1);
    assert_eq!(source["deliveriesBuffered"], 1);
    assert_eq!(source["workerReplacements"], 1);
    assert_eq!(
        source["authorityDigest"].as_str().map(str::len),
        Some(64),
        "portable proof must expose its bound source authority"
    );

    let run_id = records
        .last()
        .and_then(|record| record["proof"]["runId"].as_str())
        .expect("source result must name its run");
    let connection = Connection::open(&json_ledger.0).expect("source ledger must open for mutant");
    connection
        .execute(
            "UPDATE ingestion_sources SET acknowledged_cursor = 'substituted-cursor' WHERE run_id = ?1",
            [run_id],
        )
        .expect("controlled cursor substitution must write");
    drop(connection);
    assert!(
        Ledger::open(&json_ledger.0)
            .expect("mutated source ledger must reopen")
            .load_terminal_proof(run_id)
            .is_err(),
        "terminal proof must reject a substituted acknowledged source cursor"
    );
}

#[test]
fn identified_source_html_separates_authority_from_invocation_mechanics() {
    let source = scenario_path("identified-counter.source.jsonl");
    let ledger = LedgerGuard::new("identified-html");
    let report_path = temporary_report("identified-source");
    let output = Command::new(env!("CARGO_BIN_EXE_judy"))
        .env_clear()
        .arg("run")
        .arg(scenario_path("identified-counter.janet"))
        .arg("--source")
        .arg(&source)
        .arg("--ledger")
        .arg(&ledger.0)
        .arg("--report")
        .arg(&report_path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("identified HTML run should execute");
    assert!(output.status.success(), "identified HTML run must pass");

    let report = std::fs::read_to_string(&report_path).expect("identified HTML report must exist");
    std::fs::remove_file(&report_path).expect("identified HTML report must be removable");
    for expected in [
        "AUTHORITY ORDINAL 1 · CURSOR cursor-1 · ACKNOWLEDGED INPUT",
        "Acknowledged source events in ordinal authority order",
        "This invocation's source mechanics",
        "These diagnostic counts are not part of the canonical source authority",
    ] {
        assert!(report.contains(expected), "missing {expected:?} in identified HTML report");
    }
    assert!(
        !report.contains("The standalone runner evaluated a user-supplied event tape"),
        "identified-source HTML must not describe its input as a finite tape"
    );
}

#[test]
fn identified_source_process_stop_restores_joint_cursor_and_checkpoint() {
    let source = scenario_path("identified-counter.source.jsonl");
    let control_ledger = LedgerGuard::new("identified-control");
    let control = run_identified_source(&control_ledger.0, &source, Some("json"), None, None);
    assert!(control.status.success(), "control source run must pass");
    let control = transcript(&control.stdout);

    let recovery_ledger = LedgerGuard::new("identified-recovery");
    let stopped = run_identified_source(
        &recovery_ledger.0,
        &source,
        Some("json"),
        Some("after-event-checkpoint-publication"),
        None,
    );
    assert_eq!(stopped.status.code(), Some(86));
    assert!(
        transcript(&stopped.stdout).iter().all(|record| record["kind"] != "result"),
        "a stopped source run must not claim a terminal result"
    );

    let recovered = run_identified_source(&recovery_ledger.0, &source, Some("json"), None, None);
    assert!(
        recovered.status.success(),
        "source recovery failed: {}",
        String::from_utf8_lossy(&recovered.stderr)
    );
    let recovered = transcript(&recovered.stdout);
    assert_eq!(&recovered[..3], &control[..3], "Janet decisions must be reconstructed exactly");
    for field in ["proofId", "stateDigest", "evidenceHash", "replayHash"] {
        assert_eq!(
            recovered.last().expect("recovered result")["proof"][field],
            control.last().expect("control result")["proof"][field],
            "recovered {field} must equal uninterrupted control"
        );
    }
    assert_eq!(
        recovered.last().expect("recovered result")["proof"]["source"]["acknowledgedOrdinal"],
        3
    );
    let run_id = recovered
        .last()
        .and_then(|record| record["proof"]["runId"].as_str())
        .expect("recovered source result must name its run");
    let progress = Ledger::open(&recovery_ledger.0)
        .expect("recovered source ledger must reopen")
        .load_source_progress(run_id)
        .expect("source progress must validate")
        .expect("source progress must exist");
    assert_eq!(progress.acknowledged_ordinal(), 3);
    assert_eq!(progress.acknowledged_cursor(), Some("cursor-3"));
    assert_eq!(progress.health(), &SourceHealth::Complete { final_ordinal: 3 });
}

#[test]
fn identified_source_terminal_proof_restart_replays_without_mutating_frozen_authority() {
    let source = scenario_path("identified-counter.source.jsonl");
    let control_ledger = LedgerGuard::new("identified-terminal-control");
    let control = run_identified_source(&control_ledger.0, &source, Some("json"), None, None);
    assert!(control.status.success(), "control source run must pass");
    let control = transcript(&control.stdout);

    let recovery_ledger = LedgerGuard::new("identified-terminal-recovery");
    let stopped = run_identified_source(
        &recovery_ledger.0,
        &source,
        Some("json"),
        Some("after-terminal-proof-publication-before-output"),
        None,
    );
    assert_eq!(stopped.status.code(), Some(86));
    assert!(
        transcript(&stopped.stdout).iter().all(|record| record["kind"] != "result"),
        "a source run stopped after proof publication must not emit its terminal result"
    );

    let recovered = run_identified_source(&recovery_ledger.0, &source, Some("json"), None, None);
    assert!(
        recovered.status.success(),
        "terminal source recovery failed: {}",
        String::from_utf8_lossy(&recovered.stderr)
    );
    let recovered = transcript(&recovered.stdout);
    assert_eq!(
        &recovered[..recovered.len() - 1],
        &control[..control.len() - 1],
        "terminal recovery must reproduce every acknowledged Janet decision"
    );
    for field in ["proofId", "stateDigest", "evidenceHash", "replayHash"] {
        assert_eq!(
            recovered.last().expect("recovered result")["proof"][field],
            control.last().expect("control result")["proof"][field],
            "terminal source recovery changed {field}"
        );
    }
    assert_eq!(
        recovered.last().expect("recovered result")["proof"]["source"]["authorityDigest"],
        control.last().expect("control result")["proof"]["source"]["authorityDigest"],
        "terminal source recovery changed its complete cursor authority"
    );
}

#[test]
fn identified_source_proof_binds_every_acknowledged_cursor_not_only_the_tip() {
    let original_path = scenario_path("identified-counter.source.jsonl");
    let original = std::fs::read_to_string(&original_path).expect("source fixture must read");
    let changed_path = std::env::temp_dir()
        .join(format!("judy-identified-prefix-substitution-{}.jsonl", std::process::id()));
    std::fs::write(
        &changed_path,
        original.replace("\"cursor\":\"cursor-1\"", "\"cursor\":\"cursor-one-substituted\""),
    )
    .expect("substituted source fixture must write");

    let first_ledger = LedgerGuard::new("identified-prefix-original");
    let first = run_identified_source(&first_ledger.0, &original_path, Some("json"), None, None);
    assert!(first.status.success(), "original source run must pass");
    let first = transcript(&first.stdout);

    let second_ledger = LedgerGuard::new("identified-prefix-substituted");
    let second = run_identified_source(&second_ledger.0, &changed_path, Some("json"), None, None);
    std::fs::remove_file(&changed_path).expect("substituted source fixture must be removable");
    assert!(
        second.status.success(),
        "substituted-but-self-consistent source run failed: {}",
        String::from_utf8_lossy(&second.stderr)
    );
    let second = transcript(&second.stdout);
    let first_proof = &first.last().expect("first result")["proof"];
    let second_proof = &second.last().expect("second result")["proof"];
    assert_eq!(
        first_proof["stateDigest"], second_proof["stateDigest"],
        "the scenario state should remain equal when only an opaque cursor changes"
    );
    assert_ne!(
        first_proof["source"]["authorityDigest"], second_proof["source"]["authorityDigest"],
        "complete source authority must bind an earlier cursor substitution"
    );
    assert_ne!(
        first_proof["proofId"], second_proof["proofId"],
        "portable proof identity must bind the complete cursor prefix"
    );
}

#[test]
fn identified_source_recovery_rejects_any_substituted_acknowledged_delivery_before_output() {
    let original_path = scenario_path("identified-counter.source.jsonl");
    let original = std::fs::read_to_string(&original_path).expect("source fixture must read");
    let ledger = LedgerGuard::new("identified-recovered-substitution");

    let stopped = run_identified_source(
        &ledger.0,
        &original_path,
        Some("json"),
        Some("after-event-checkpoint-publication"),
        None,
    );
    assert_eq!(stopped.status.code(), Some(86));

    // Change only the later duplicate of acknowledged ordinal 1. A prefix scan
    // that checked merely the first representative would miss this mutation.
    let needle = "\"cursor\":\"cursor-1\"";
    let last = original.rfind(needle).expect("fixture must repeat cursor 1");
    let mut substituted = original;
    substituted
        .replace_range(last..last + needle.len(), "\"cursor\":\"substituted-acknowledged-cursor\"");
    let substituted_path = std::env::temp_dir()
        .join(format!("judy-identified-recovered-substitution-{}.jsonl", std::process::id()));
    std::fs::write(&substituted_path, substituted).expect("substituted source must write");

    let resumed = run_identified_source(&ledger.0, &substituted_path, Some("json"), None, None);
    std::fs::remove_file(&substituted_path).expect("substituted source must be removable");
    assert!(!resumed.status.success(), "substituted durable authority must fail closed");
    assert!(
        resumed.stdout.is_empty(),
        "no recovered decision or terminal prefix may precede authority rejection: {}",
        String::from_utf8_lossy(&resumed.stdout)
    );
    assert!(
        String::from_utf8_lossy(&resumed.stderr)
            .contains("redelivered an ordinal or cursor with different content"),
        "unexpected substitution diagnostic: {}",
        String::from_utf8_lossy(&resumed.stderr)
    );
}

#[test]
fn invalid_identified_source_manifest_fails_before_presentation_or_publication() {
    let original = std::fs::read_to_string(scenario_path("identified-counter.source.jsonl"))
        .expect("source fixture must read");
    let invalid_path = std::env::temp_dir()
        .join(format!("judy-invalid-source-manifest-{}.jsonl", std::process::id()));
    std::fs::write(
        &invalid_path,
        original.replace("\"instanceId\":\"checked-in-counter\"", "\"instanceId\":\"\""),
    )
    .expect("invalid source fixture must write");
    let ledger = LedgerGuard::new("invalid-source-manifest");
    let output = run_identified_source(&ledger.0, &invalid_path, None, None, None);
    std::fs::remove_file(&invalid_path).expect("invalid source fixture must be removable");

    assert!(!output.status.success(), "invalid manifest semantics must fail closed");
    assert!(
        output.stdout.is_empty(),
        "invalid source semantics must fail before human presentation: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("invalid cursor source manifest field: instanceId"),
        "unexpected invalid-manifest diagnostic: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_no_source_execution_publication(&ledger.0);
}

#[test]
fn identified_source_gap_and_backpressure_are_non_green() {
    let original = std::fs::read_to_string(scenario_path("identified-counter.source.jsonl"))
        .expect("source fixture must read");

    let gap_path =
        std::env::temp_dir().join(format!("judy-identified-gap-{}.jsonl", std::process::id()));
    std::fs::write(&gap_path, original.replacen("\"finalOrdinal\":3", "\"finalOrdinal\":4", 1))
        .expect("gap fixture must write");
    let gap_ledger = LedgerGuard::new("identified-gap");
    let gap = run_identified_source(&gap_ledger.0, &gap_path, None, None, None);
    std::fs::remove_file(&gap_path).expect("gap fixture must be removable");
    assert!(!gap.status.success(), "missing final source position must not be green");
    assert!(
        String::from_utf8_lossy(&gap.stderr).contains("gap at 4"),
        "unexpected gap diagnostic: {}",
        String::from_utf8_lossy(&gap.stderr)
    );

    let pressure_path =
        std::env::temp_dir().join(format!("judy-identified-pressure-{}.jsonl", std::process::id()));
    let mut lines = original.lines();
    let header = lines
        .next()
        .expect("source header")
        .replace("\"bufferItemLimit\":2", "\"bufferItemLimit\":1");
    let third = lines.next().expect("third delivery");
    let fourth = "{\"kind\":\"observation\",\"ordinal\":4,\"cursor\":\"cursor-4\",\"event\":{\"schemaVersion\":1,\"sequence\":4,\"logicalTime\":4,\"source\":\"judy.fixture.counter\",\"subject\":\"counter/demo\",\"name\":\"counter.increment\",\"data\":{\"amount\":1}}}";
    let pressure_source = std::iter::once(header.as_str())
        .chain(std::iter::once(third))
        .chain(std::iter::once(fourth))
        .chain(lines)
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(&pressure_path, format!("{pressure_source}\n"))
        .expect("pressure fixture must write");
    let pressure_ledger = LedgerGuard::new("identified-pressure");
    let pressure = run_identified_source(&pressure_ledger.0, &pressure_path, None, None, None);
    std::fs::remove_file(&pressure_path).expect("pressure fixture must be removable");
    assert!(!pressure.status.success(), "bounded pressure must not be green");
    assert!(
        String::from_utf8_lossy(&pressure.stderr).contains("bounded future window"),
        "unexpected pressure diagnostic: {}",
        String::from_utf8_lossy(&pressure.stderr)
    );
}

#[test]
fn identified_source_rejects_temporal_claims_without_a_source_watermark() {
    let ledger = LedgerGuard::new("identified-temporal-rejection");
    let output = Command::new(env!("CARGO_BIN_EXE_judy"))
        .env_clear()
        .arg("run")
        .arg(scenario_path("temporal.janet"))
        .arg("--source")
        .arg(scenario_path("identified-counter.source.jsonl"))
        .arg("--ledger")
        .arg(&ledger.0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("temporal source rejection should execute");

    assert!(!output.status.success(), "a cursor-only horizon must not close temporal claims");
    assert!(
        output.stdout.is_empty(),
        "unsupported source semantics must fail before human presentation: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    let diagnostic = String::from_utf8(output.stderr).expect("diagnostic should be UTF-8");
    assert!(
        diagnostic.contains(
            "finalOrdinal proves cursor completeness but does not supply a logical-time watermark"
        ),
        "unexpected temporal-source diagnostic: {diagnostic}"
    );
    assert_no_source_execution_publication(&ledger.0);
}

/// Compare every deterministic decision and terminal field while excluding
/// only invocation-local recovery diagnostics such as ledger paths and counts.
fn assert_authoritative_transcript_eq(control: &[Value], recovered: &[Value]) {
    assert_eq!(recovered.len(), control.len(), "recovery must regenerate the complete transcript");
    assert_eq!(
        &recovered[..recovered.len() - 1],
        &control[..control.len() - 1],
        "every presented scenario decision must equal the uninterrupted control"
    );

    let mut control_terminal = control.last().expect("control must have a terminal result").clone();
    let mut recovered_terminal =
        recovered.last().expect("recovery must have a terminal result").clone();
    control_terminal["proof"]
        .as_object_mut()
        .expect("control proof must be an object")
        .remove("recovery");
    recovered_terminal["proof"]
        .as_object_mut()
        .expect("recovered proof must be an object")
        .remove("recovery");
    assert_eq!(
        recovered_terminal, control_terminal,
        "result, outcome, and all authoritative proof fields must equal the control"
    );
    for field in ["proofId", "stateDigest", "evidenceHash", "replayHash"] {
        assert_eq!(
            recovered.last().expect("recovered terminal")["proof"][field],
            control.last().expect("control terminal")["proof"][field],
            "authoritative proof field {field} must equal the uninterrupted control"
        );
    }
}

#[derive(Clone, Copy, Debug)]
struct CrashRow {
    id: &'static str,
    point: &'static str,
    seed_terminal_publication: bool,
    recovered_decisions: u64,
    resumed_publications: u64,
    terminal_proof_after_stop: bool,
}

fn run_crash_row(row: CrashRow, events: &std::path::Path, control: &[Value]) {
    let ledger = LedgerGuard::new(&format!("named-crash-{}", row.id));
    if row.seed_terminal_publication {
        let seeded = run_durable_counter(&ledger.0, events, None);
        assert!(
            seeded.status.success(),
            "{} setup failed: {}",
            row.id,
            String::from_utf8_lossy(&seeded.stderr)
        );
    }

    let stopped = run_durable_counter(&ledger.0, events, Some(row.point));
    assert_eq!(
        stopped.status.code(),
        Some(86),
        "{} ({}) must stop without unwinding; stderr: {}",
        row.id,
        row.point,
        String::from_utf8_lossy(&stopped.stderr)
    );
    assert!(stopped.stderr.is_empty(), "{} crash hook should be silent", row.id);
    let stopped_records = transcript(&stopped.stdout);
    assert!(
        stopped_records.iter().all(|record| record["kind"] != "result"),
        "{} must not publish a terminal result before restart",
        row.id
    );
    let run_id = control
        .last()
        .and_then(|record| record["proof"]["runId"].as_str())
        .expect("control terminal result must carry a run identity");
    let durable_terminal = Ledger::open(&ledger.0)
        .expect("stopped ledger must reopen")
        .load_terminal_proof(run_id)
        .expect("terminal proof lookup must validate");
    assert_eq!(
        durable_terminal.is_some(),
        row.terminal_proof_after_stop,
        "{} terminal-proof publication boundary",
        row.id
    );

    let resumed = run_durable_counter(&ledger.0, events, None);
    assert!(
        resumed.status.success(),
        "{} resume failed: {}",
        row.id,
        String::from_utf8_lossy(&resumed.stderr)
    );
    let recovered = transcript(&resumed.stdout);
    assert_authoritative_transcript_eq(control, &recovered);
    assert!(
        Ledger::open(&ledger.0)
            .expect("resumed ledger must reopen")
            .load_terminal_proof(run_id)
            .expect("resumed terminal proof must validate")
            .is_some(),
        "{} resume must finish with one durable terminal proof",
        row.id
    );
    let recovery = &recovered.last().expect("terminal result")["proof"]["recovery"];
    assert_eq!(recovery["mode"], "recoveredDurable", "{} recovery mode", row.id);
    assert_eq!(
        recovery["recoveredDecisions"], row.recovered_decisions,
        "{} recovered cursor",
        row.id
    );
    assert_eq!(
        recovery["checkpointsPublishedThisInvocation"], row.resumed_publications,
        "{} resumed publication count",
        row.id
    );
    assert_eq!(
        recovered
            .iter()
            .filter(|record| {
                record["decision"]["effects"].as_array().is_some_and(|effects| !effects.is_empty())
            })
            .count(),
        1,
        "{} must not duplicate the acknowledged fault proposal",
        row.id
    );
}

#[test]
fn json_counter_transcript_is_byte_identical_and_passes() {
    let events = scenario_path("counter.events.jsonl");
    let first = run_counter(
        events.to_str().expect("fixture path should be UTF-8"),
        None,
        Some("json"),
        false,
    );
    let second = run_counter(
        events.to_str().expect("fixture path should be UTF-8"),
        None,
        Some("json"),
        false,
    );

    assert!(first.status.success(), "runner failed: {}", String::from_utf8_lossy(&first.stderr));
    assert!(second.status.success(), "runner failed: {}", String::from_utf8_lossy(&second.stderr));
    assert!(first.stderr.is_empty());
    assert!(second.stderr.is_empty());
    assert_eq!(first.stdout, second.stdout, "fixed inputs must produce byte-identical output");

    let records = transcript(&first.stdout);
    assert_eq!(records.len(), 4);
    assert_eq!(records[0]["kind"], "decision");
    assert_eq!(records[0]["decision"]["model"]["status"], "running");
    assert_eq!(records[0]["decision"]["model"]["attempts"], 1);
    assert_eq!(records[0]["decision"]["assertions"].as_array().map(Vec::len), Some(1));
    assert_eq!(records[1]["decision"]["effects"][0]["faultId"], "lose-first-commit-response");
    assert_eq!(records[1]["decision"]["effects"][0]["effect"]["kind"], "aws.s3.loseResponse");
    assert_eq!(records[2]["decision"]["model"]["status"], "complete");
    assert_eq!(records[2]["decision"]["obligations"][0]["status"], "satisfied");
    assert_eq!(records[3]["kind"], "result");
    assert_eq!(records[3]["eventsProcessed"], 3);
    assert_eq!(records[3]["result"]["verdict"]["status"], "pass");
    assert_eq!(records[3]["proof"]["replayVerified"], true);
    assert_eq!(records[3]["proof"]["evidenceRecords"], 9);
    assert_eq!(records[3]["proof"]["replayRecords"], 5);
    for field in [
        "proofId",
        "runId",
        "scenarioDigest",
        "runtimeIdentityDigest",
        "baselineDigest",
        "evidenceHash",
        "replayHash",
    ] {
        assert_eq!(
            records[3]["proof"][field].as_str().map(str::len),
            Some(64),
            "proof field {field} must be a BLAKE3 hex digest"
        );
    }
    assert_eq!(
        records[3]["result"]["model"],
        serde_json::json!({
            "attempts": 1,
            "owner": "alice",
            "result": "ok",
            "status": "complete"
        })
    );
}

#[test]
fn human_output_is_a_compact_and_honest_default() {
    let events = scenario_path("counter.events.jsonl");
    let output =
        run_counter(events.to_str().expect("fixture path should be UTF-8"), None, None, false);

    assert!(output.status.success(), "runner failed: {}", String::from_utf8_lossy(&output.stderr));
    assert!(output.stderr.is_empty());
    let report = String::from_utf8(output.stdout).expect("human report must be UTF-8");
    for expected in [
        "PASS — Complete one accepted job",
        "Tested   counter-lifecycle with 3 supplied events",
        "job.accepted → aws.operation.committed → job.completed",
        "Criteria PASS  Invariant bounded-attempts — the job must not be accepted more than twice",
        "Exact: model.attempts <= 2",
        "PASS  Completion job-complete — the job must complete with an owner and result",
        "Exact: (model.status == \"complete\" AND exists(model.owner) AND exists(model.result))",
        "Fault    PROPOSED ONLY  lose-first-commit-response — aws.s3.loseResponse targeting currentAwsResponse",
        "aws.operation.committed matched the rule; Judy did not authorize or execute it.",
        "This proves a rule match only; it does not prove the fault occurred or recovery worked.",
        "Target   supplied event tape",
        "Mode     STANDALONE EVENT SCENARIO",
        "Scope    scenario rules and state transitions only",
        "Not run  Judy local AWS emulator · Praxis integration · fault execution",
        "Run      NEW / EPHEMERAL — not saved for restart",
        "Proof    PASS — a fresh Judy worker repeated all 5 decisions and the final scenario state",
        "9 tamper-evident records · proof",
    ] {
        assert!(report.contains(expected), "human report omitted {expected:?}:\n{report}");
    }
    let tested = report.find("Tested").expect("tested block must exist");
    let criteria = report.find("Criteria").expect("criteria block must exist");
    let fault = report.find("Fault").expect("fault block must exist");
    let target = report.find("Target").expect("target block must exist");
    let mode = report.find("Mode").expect("mode block must exist");
    let scope = report.find("Scope").expect("scope block must exist");
    let run = report.find("Run").expect("run block must exist");
    let proof = report.find("Proof").expect("proof block must exist");
    assert!(
        tested < criteria
            && criteria < fault
            && fault < target
            && target < mode
            && mode < scope
            && scope < run
            && run < proof
    );
    assert!(!report.contains("AWS not contacted"));
    assert!(!report.contains("live AWS"));
    assert!(!report.contains("authorized or executed fault"));
    assert!(!report.contains("Scenario declaration"));
    assert!(!report.contains("Supplied input mechanics"));
    assert!(!report.lines().any(|line| serde_json::from_str::<Value>(line).is_ok()));
}

#[test]
fn human_output_distinguishes_new_durable_run_from_actual_recovery() {
    let ledger = LedgerGuard::new("human-run-state");
    let fresh = run_durable_counter_human(&ledger.0);
    assert!(
        fresh.status.success(),
        "fresh durable run failed: {}",
        String::from_utf8_lossy(&fresh.stderr)
    );
    let fresh = String::from_utf8(fresh.stdout).expect("fresh report must be UTF-8");
    assert!(
        fresh.contains("Run      NEW / DURABLE — checkpoints saved; no earlier state was restored"),
        "{fresh}"
    );
    assert!(!fresh.contains("RECOVERED / DURABLE"));

    let recovered = run_durable_counter_human(&ledger.0);
    assert!(
        recovered.status.success(),
        "recovered durable run failed: {}",
        String::from_utf8_lossy(&recovered.stderr)
    );
    let recovered = String::from_utf8(recovered.stdout).expect("recovered report must be UTF-8");
    assert!(
        recovered.contains(
            "Run      RECOVERED / DURABLE — restored 5 saved decisions from the last complete checkpoint"
        ),
        "{recovered}"
    );
    assert!(!recovered.contains("Run      NEW / DURABLE"));
    assert!(!recovered.contains("Recovery  PASS"));
}

#[test]
fn named_process_crash_matrix_recovers_exactly_without_premature_green_output() {
    let events = scenario_path("counter.events.jsonl");
    let control = run_counter(
        events.to_str().expect("fixture path should be UTF-8"),
        None,
        Some("json"),
        false,
    );
    assert!(control.status.success());
    let control_records = transcript(&control.stdout);
    let rows = [
        CrashRow {
            id: "C06",
            point: "after-event-checkpoint-publication",
            seed_terminal_publication: false,
            recovered_decisions: 2,
            resumed_publications: 3,
            terminal_proof_after_stop: false,
        },
        CrashRow {
            id: "C08",
            point: "during-recovery-replay",
            seed_terminal_publication: true,
            recovered_decisions: 5,
            resumed_publications: 0,
            terminal_proof_after_stop: true,
        },
        CrashRow {
            id: "P01",
            point: "after-final-checkpoint-publication",
            seed_terminal_publication: false,
            recovered_decisions: 5,
            resumed_publications: 0,
            terminal_proof_after_stop: false,
        },
        CrashRow {
            id: "P02",
            point: "after-replay-verification-before-proof-publication",
            seed_terminal_publication: false,
            recovered_decisions: 5,
            resumed_publications: 0,
            terminal_proof_after_stop: false,
        },
        CrashRow {
            id: "P04",
            point: "after-terminal-proof-publication-before-output",
            seed_terminal_publication: false,
            recovered_decisions: 5,
            resumed_publications: 0,
            terminal_proof_after_stop: true,
        },
    ];

    for row in rows {
        run_crash_row(row, &events, &control_records);
    }
}

#[test]
fn durable_terminal_failure_is_published_and_reverified_without_becoming_green() {
    let ledger = LedgerGuard::new("terminal-failure");
    let events = std::env::temp_dir()
        .join(format!("judy-terminal-failure-events-{}.jsonl", std::process::id()));
    let input = concat!(
        r#"{"schemaVersion": 1,"sequence":1,"logicalTime":1,"source":"scheduler","subject":"job/demo","name":"job.accepted","data":{"owner":"alice"}}"#,
        "\n",
    );
    std::fs::write(&events, input).expect("incomplete tape must write");

    let control = run_counter("-", Some(input), Some("json"), false);
    assert!(!control.status.success(), "control must remain non-green");
    let control = transcript(&control.stdout);
    let run_id = control
        .last()
        .and_then(|record| record["proof"]["runId"].as_str())
        .expect("failing control must include run identity");

    let first = run_durable_counter(&ledger.0, &events, None);
    assert!(!first.status.success(), "durable failure must remain non-green");
    assert_authoritative_transcript_eq(&control, &transcript(&first.stdout));
    let terminal = Ledger::open(&ledger.0)
        .expect("failure ledger must reopen")
        .load_terminal_proof(run_id)
        .expect("failure terminal proof must validate")
        .expect("failure terminal proof must exist");
    assert_eq!(terminal.outcome(), TerminalOutcome::ScenarioProposedFail);

    let resumed = run_durable_counter(&ledger.0, &events, None);
    assert!(!resumed.status.success(), "recovered failure must remain non-green");
    assert_authoritative_transcript_eq(&control, &transcript(&resumed.stdout));
    std::fs::remove_file(events).expect("temporary incomplete tape must be removable");
}

#[test]
fn corrupt_published_tip_reports_verified_fallback_without_silent_rewind() {
    let ledger = LedgerGuard::new("fallback-diagnostic");
    let events = scenario_path("counter.events.jsonl");
    let completed = run_durable_counter(&ledger.0, &events, None);
    assert!(
        completed.status.success(),
        "fallback fixture failed: {}",
        String::from_utf8_lossy(&completed.stderr)
    );
    let completed = transcript(&completed.stdout);
    let checkpoint_id = completed
        .last()
        .and_then(|record| record["proof"]["recovery"]["finalCheckpointId"].as_str())
        .expect("durable result must name its final checkpoint");

    let connection = Connection::open(&ledger.0).expect("test ledger must open for mutation");
    connection
        .execute(
            "UPDATE checkpoints
             SET checkpoint_payload = zeroblob(length(checkpoint_payload))
             WHERE checkpoint_id = ?1",
            [checkpoint_id],
        )
        .expect("controlled terminal checkpoint corruption must apply");
    drop(connection);

    let recovered = run_durable_counter(&ledger.0, &events, None);
    assert!(!recovered.status.success(), "corrupt publication must never be green");
    assert!(recovered.stdout.is_empty(), "fallback must stop before presentation");
    let error = String::from_utf8(recovered.stderr).expect("fallback diagnostic must be UTF-8");
    assert!(error.contains("failed integrity; verified fallback"), "{error}");
    assert!(error.contains("automatic publication repair is not authorized"), "{error}");
    assert!(
        error.contains(checkpoint_id),
        "diagnostic must name the rejected publication: {error}"
    );
}

#[test]
fn crash_hook_names_fail_closed_before_output_or_durable_mutation() {
    let events = scenario_path("counter.events.jsonl");
    for (label, point) in [
        ("unknown", "after-something-vague"),
        ("renamed-p02", "after-replay-verification-before-output"),
    ] {
        let ledger = LedgerGuard::new(&format!("invalid-crash-hook-{label}"));
        let unknown = run_durable_counter(&ledger.0, &events, Some(point));
        assert!(!unknown.status.success());
        assert!(unknown.stdout.is_empty());
        let error = String::from_utf8(unknown.stderr).expect("diagnostic should be UTF-8");
        assert!(error.contains("JUDY_TEST_CRASH_POINT must be one of:"), "{error}");
        assert!(!ledger.0.exists(), "invalid hook must be rejected before opening the ledger");
    }

    let no_ledger = Command::new(env!("CARGO_BIN_EXE_judy"))
        .env_clear()
        .env("JUDY_TEST_CRASH_POINT", "after-final-checkpoint-publication")
        .arg("run")
        .arg(scenario_path("counter.janet"))
        .arg("--events")
        .arg(events)
        .arg("-o")
        .arg("json")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("no-ledger hook probe should execute");
    assert!(!no_ledger.status.success());
    assert!(no_ledger.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&no_ledger.stderr).contains("requires --ledger"),
        "{}",
        String::from_utf8_lossy(&no_ledger.stderr)
    );
}

#[test]
fn durable_resume_rejects_a_different_finite_source_before_presentation() {
    let events = scenario_path("counter.events.jsonl");
    let ledger = temporary_ledger("prefix-mismatch");
    let first = run_durable_counter(&ledger, &events, None);
    assert!(first.status.success());

    let changed = std::env::temp_dir()
        .join(format!("judy-prefix-mismatch-events-{}.jsonl", std::process::id()));
    let source = std::fs::read_to_string(&events).expect("counter tape should read");
    std::fs::write(&changed, source.replacen("\"alice\"", "\"mallory\"", 1))
        .expect("changed event tape should write");
    let resumed = run_durable_counter(&ledger, &changed, None);
    std::fs::remove_file(&changed).expect("changed event tape should be removable");
    remove_ledger(&ledger);

    assert!(!resumed.status.success());
    assert!(resumed.stdout.is_empty(), "unmatched source must not regenerate accepted output");
    assert!(
        String::from_utf8_lossy(&resumed.stderr)
            .contains("differs from the durable acknowledged prefix")
    );
}

#[test]
fn failing_completion_is_machine_readable_and_nonzero() {
    let output = run_counter(
        "-",
        Some(concat!(
            r#"{"schemaVersion": 1,"sequence":1,"logicalTime":1,"source":"scheduler","subject":"job/demo","name":"job.accepted","data":{"owner":"alice"}}"#,
            "\n",
        )),
        Some("json"),
        false,
    );
    assert!(!output.status.success(), "incomplete scenario must not be green");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("scenario proposed a failing verdict")
    );
    let records = transcript(&output.stdout);
    assert_eq!(records.len(), 2);
    assert_eq!(records[1]["kind"], "result");
    assert_eq!(records[1]["result"]["verdict"]["status"], "fail");
    assert_eq!(records[1]["result"]["obligations"][0]["status"], "violated");
    assert_eq!(records[1]["proof"]["replayVerified"], true);
}

#[test]
fn compact_human_failure_is_unambiguously_nonzero() {
    let output = run_counter(
        "-",
        Some(concat!(
            r#"{"schemaVersion": 1,"sequence":1,"logicalTime":1,"source":"scheduler","subject":"job/demo","name":"job.accepted","data":{"owner":"alice"}}"#,
            "\n",
        )),
        None,
        false,
    );

    assert!(!output.status.success(), "incomplete scenario must not be green");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("scenario proposed a failing verdict")
    );
    let report = String::from_utf8(output.stdout).expect("human report must be UTF-8");
    assert!(report.starts_with("FAIL — Complete one accepted job"), "{report}");
    assert!(report.contains("Judy scenario proposed FAIL:"), "{report}");
    assert!(report.contains("PASS  Invariant bounded-attempts"), "{report}");
    assert!(report.contains("FAIL  Completion job-complete"), "{report}");
    assert!(report.contains("Proof    PASS — a fresh Judy worker repeated"), "{report}");
}

#[test]
fn verbose_human_output_adds_mechanics_without_displacing_the_conclusion() {
    let events = scenario_path("counter.events.jsonl");
    let output =
        run_counter(events.to_str().expect("fixture path should be UTF-8"), None, None, true);

    assert!(output.status.success(), "runner failed: {}", String::from_utf8_lossy(&output.stderr));
    let report = String::from_utf8(output.stdout).expect("human report must be UTF-8");
    assert!(report.starts_with("PASS — Complete one accepted job"), "{report}");
    assert!(report.contains("Scenario declaration"), "{report}");
    assert!(report.contains("Given"), "{report}");
    assert!(report.contains("Scenario limitations"), "{report}");
    assert!(report.contains("Supplied input mechanics (--verbose)"), "{report}");
    assert!(report.contains("Model: set status = \"running\""), "{report}");
    assert!(report.contains("Check: PASS invariant bounded-attempts"), "{report}");
}

#[test]
fn verbose_is_rejected_for_already_complete_json_output() {
    let events = scenario_path("counter.events.jsonl");
    let output = run_counter(
        events.to_str().expect("fixture path should be UTF-8"),
        None,
        Some("json"),
        true,
    );

    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("--verbose applies only to human output")
    );
}

#[test]
fn html_report_is_complete_truthful_and_deterministic() {
    let events = scenario_path("counter.events.jsonl");
    let first_path = temporary_report("complete-first");
    let second_path = temporary_report("complete-second");
    let first = run_counter_with_report(
        events.to_str().expect("fixture path should be UTF-8"),
        None,
        None,
        false,
        Some(&first_path),
    );
    let second = run_counter_with_report(
        events.to_str().expect("fixture path should be UTF-8"),
        None,
        None,
        false,
        Some(&second_path),
    );
    assert!(first.status.success(), "runner failed: {}", String::from_utf8_lossy(&first.stderr));
    assert!(second.status.success(), "runner failed: {}", String::from_utf8_lossy(&second.stderr));
    let first_html = std::fs::read(&first_path).expect("first HTML report should exist");
    let second_html = std::fs::read(&second_path).expect("second HTML report should exist");
    std::fs::remove_file(&first_path).expect("first temporary report should be removable");
    std::fs::remove_file(&second_path).expect("second temporary report should be removable");
    assert_eq!(first_html, second_html, "fixed inputs must produce byte-identical HTML");
    let html = String::from_utf8(first_html).expect("HTML report must be UTF-8");
    for expected in [
        "<meta charset=\"utf-8\">",
        "Content-Security-Policy",
        "<span class=\"status\">PASS</span>",
        "What Judy tested",
        "Executable pass criteria",
        "model.attempts &lt;= 2",
        "Scenario input flow",
        "Step 1 · SUPPLIED INPUT",
        "Step 2 · SUPPLIED INPUT",
        "JUDY MATCHED FAULT RULE — PROPOSED, NOT AUTHORIZED OR EXECUTED",
        "Judy&#39;s local AWS emulator was not part of this test",
        "Praxis integration was not part of this test.",
        "Replay proves only that a fresh Judy scenario machine repeated Judy&#39;s decisions.",
        "Full proof identities",
    ] {
        assert!(html.contains(expected), "HTML report omitted {expected:?}");
    }
    let accepted = html.find("job.accepted").expect("accepted event should be present");
    let commit = html.find("aws.operation.committed").expect("commit event should be present");
    let completed = html.find("job.completed").expect("completed event should be present");
    assert!(accepted < commit && commit < completed, "events must remain in causal order");
    assert!(!html.contains("<script"));
    assert!(!html.contains("http://"));
    assert!(!html.contains("https://"));
    assert!(!html.contains(" src="));
    assert!(!html.contains("AWS not contacted"));
    assert!(!html.contains("live AWS"));
}

#[test]
fn html_report_does_not_change_json_stdout() {
    let events = scenario_path("counter.events.jsonl");
    let without = run_counter(
        events.to_str().expect("fixture path should be UTF-8"),
        None,
        Some("json"),
        false,
    );
    let report_path = temporary_report("json-alongside-report");
    let with = run_counter_with_report(
        events.to_str().expect("fixture path should be UTF-8"),
        None,
        Some("json"),
        false,
        Some(&report_path),
    );
    std::fs::remove_file(&report_path).expect("temporary report should be removable");
    assert!(without.status.success());
    assert!(with.status.success());
    assert_eq!(without.stdout, with.stdout, "HTML must not change deterministic JSONL");
    assert_eq!(without.stderr, with.stderr);
}

#[test]
fn failing_scenario_still_writes_a_fail_report() {
    let report_path = temporary_report("failed-run");
    let output = run_counter_with_report(
        "-",
        Some(concat!(
            r#"{"schemaVersion": 1,"sequence":1,"logicalTime":1,"source":"scheduler","subject":"job/demo","name":"job.accepted","data":{"owner":"alice"}}"#,
            "\n",
        )),
        None,
        false,
        Some(&report_path),
    );
    assert!(!output.status.success(), "incomplete scenario must not be green");
    let html = std::fs::read_to_string(&report_path).expect("failed run should write its report");
    std::fs::remove_file(&report_path).expect("temporary report should be removable");
    assert!(html.contains("<span class=\"status\">FAIL</span>"));
    assert!(html.contains("<strong>FAIL</strong><span>Completion · job-complete"));
    assert!(html.contains("Judy scenario proposed FAIL:"));
}

#[test]
fn report_write_error_is_an_execution_error_not_a_scenario_verdict() {
    let events = scenario_path("counter.events.jsonl");
    let missing_parent = std::env::temp_dir()
        .join(format!("judy-missing-parent-{}", std::process::id()))
        .join("report.html");
    let output = run_counter_with_report(
        events.to_str().expect("fixture path should be UTF-8"),
        None,
        None,
        false,
        Some(&missing_parent),
    );
    assert!(!output.status.success());
    assert!(output.stdout.is_empty(), "no human verdict should precede an artifact error");
    let error = String::from_utf8(output.stderr).expect("diagnostic must be UTF-8");
    assert!(error.contains("could not write HTML report"), "unexpected error: {error}");
    assert!(!error.contains("scenario proposed a failing verdict"));
}

#[test]
fn nonterminating_janet_evaluation_is_killed_at_the_supervisor_deadline() {
    let scenario = std::env::temp_dir()
        .join(format!("judy-nonterminating-scenario-{}.janet", std::process::id()));
    std::fs::write(&scenario, "(while true nil)\n")
        .expect("nonterminating scenario fixture should write");
    let started = Instant::now();
    let output = Command::new(env!("CARGO_BIN_EXE_judy"))
        .env_clear()
        .arg("run")
        .arg(&scenario)
        .arg("--events")
        .arg("-")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("scenario runner should execute");
    let elapsed = started.elapsed();
    std::fs::remove_file(&scenario).expect("temporary scenario should be removed");

    assert!(!output.status.success(), "nonterminating Janet must fail closed");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("evaluation deadline"),
        "unexpected diagnostic: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(elapsed < Duration::from_secs(10), "worker deadline took {elapsed:?}");
}
