use std::{
    io::Write,
    process::{Command, Stdio},
};

use serde_json::Value;

fn run_worker(input: &str) -> Vec<Value> {
    run_worker_with_diagnostics(input, false)
}

fn run_worker_with_diagnostics(input: &str, allow_diagnostics: bool) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_judy"))
        .arg("worker")
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("worker should start");
    child
        .stdin
        .take()
        .expect("worker stdin should exist")
        .write_all(input.as_bytes())
        .expect("worker input should write");
    let output = child.wait_with_output().expect("worker should exit");
    assert!(output.status.success(), "worker failed: {}", String::from_utf8_lossy(&output.stderr));
    if !allow_diagnostics {
        assert!(
            output.stderr.is_empty(),
            "successful worker wrote diagnostics: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    String::from_utf8(output.stdout)
        .expect("worker stdout should be UTF-8")
        .lines()
        .map(|line| serde_json::from_str(line).expect("worker line should be JSON"))
        .collect()
}

#[test]
fn long_lived_worker_resets_between_cases() {
    let responses = run_worker(concat!(
        "{\"version\":1,\"id\":\"hello\",\"command\":\"hello\"}\n",
        "{\"version\":1,\"id\":\"start-1\",\"command\":\"start_case\",\"caseId\":\"one\",\"seed\":\"seed-1\"}\n",
        "{\"version\":1,\"id\":\"increment\",\"command\":\"dispatch\",\"input\":{\"kind\":\"probe.increment\",\"amount\":9}}\n",
        "{\"version\":1,\"id\":\"start-2\",\"command\":\"start_case\",\"caseId\":\"two\",\"seed\":\"seed-2\"}\n",
        "{\"version\":1,\"id\":\"state\",\"command\":\"dispatch\",\"input\":{\"kind\":\"probe.state\"}}\n",
        "{\"version\":1,\"id\":\"stop\",\"command\":\"shutdown\"}\n",
    ));
    assert_eq!(responses.len(), 6);
    assert!(responses.iter().all(|response| response["ok"] == true));
    assert_eq!(responses[2]["result"]["counter"], 9.0);
    assert_eq!(responses[4]["result"]["counter"], 0.0);
    assert_eq!(responses[4]["result"]["seed"], "seed-2");
}

#[test]
fn malformed_input_is_a_structured_error_and_worker_continues() {
    let responses = run_worker(concat!(
        "not-json\n",
        "{\"version\":1,\"id\":\"hello\",\"command\":\"hello\"}\n",
        "{\"version\":1,\"id\":\"stop\",\"command\":\"shutdown\"}\n",
    ));
    assert_eq!(responses.len(), 3);
    assert_eq!(responses[0]["error"]["code"], "invalid_json");
    assert_eq!(responses[1]["id"], "hello");
    assert_eq!(responses[1]["ok"], true);
    assert_eq!(responses[2]["id"], "stop");
}

#[test]
fn janet_failure_poisoning_is_cleared_before_next_case() {
    let responses = run_worker_with_diagnostics(
        concat!(
            "{\"version\":1,\"id\":\"start-1\",\"command\":\"start_case\",\"caseId\":\"one\",\"seed\":\"seed-1\"}\n",
            "{\"version\":1,\"id\":\"fail\",\"command\":\"dispatch\",\"input\":{\"kind\":\"probe.mutate-error\"}}\n",
            "{\"version\":1,\"id\":\"start-2\",\"command\":\"start_case\",\"caseId\":\"two\",\"seed\":\"seed-2\"}\n",
            "{\"version\":1,\"id\":\"state\",\"command\":\"dispatch\",\"input\":{\"kind\":\"probe.state\"}}\n",
            "{\"version\":1,\"id\":\"stop\",\"command\":\"shutdown\"}\n",
        ),
        true,
    );
    assert_eq!(responses[1]["ok"], false);
    assert_eq!(responses[1]["error"]["code"], "dispatch_failed");
    assert_eq!(responses[2]["ok"], true);
    assert_eq!(responses[3]["result"]["counter"], 0.0);
    assert_eq!(responses[3]["result"]["seed"], "seed-2");
}

#[test]
fn scenario_compilation_uses_a_fixed_entry_point_and_does_not_leak_into_the_case() {
    let responses = run_worker(concat!(
        r#"{"version":1,"id":"load","command":"load_scenario","source":"(defn judy/scenario [] @{:schemaVersion 1 :id \"generic\"})"}"#,
        "\n",
        "{\"version\":1,\"id\":\"start\",\"command\":\"start_case\",\"caseId\":\"clean\",\"seed\":\"seed\"}\n",
        "{\"version\":1,\"id\":\"state\",\"command\":\"dispatch\",\"input\":{\"kind\":\"probe.state\"}}\n",
        "{\"version\":1,\"id\":\"stop\",\"command\":\"shutdown\"}\n",
    ));
    assert_eq!(responses.len(), 4);
    assert_eq!(responses[0]["result"]["schemaVersion"], 1.0);
    assert_eq!(responses[0]["result"]["id"], "generic");
    assert_eq!(responses[1]["ok"], true);
    assert_eq!(responses[2]["result"]["counter"], 0.0);
}
