//! Private long-lived worker server around one restricted Janet machine.
//!
//! The public CLI starts this mode only as an isolated child process. Requests
//! are closed, bounded JSONL messages; responses always carry the same request
//! ID. A failed dispatch or scenario compilation resets and deactivates the
//! machine so poisoned Janet state cannot leak into another case.

use std::io::{self, Write};

use judy_schema::GenericScenario;
use judy_vm::Machine;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::protocol::{PROTOCOL_VERSION, read_protocol_line};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Request {
    version: u32,
    id: String,
    command: RequestCommand,
    #[serde(default)]
    case_id: Option<String>,
    #[serde(default)]
    seed: Option<String>,
    #[serde(default)]
    input: Option<Value>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    scenario: Option<GenericScenario>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RequestCommand {
    Hello,
    StartCase,
    Dispatch,
    LoadScenario,
    ScenarioState,
    Reset,
    Shutdown,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Response {
    version: u32,
    id: String,
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<ProtocolError>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProtocolError {
    code: &'static str,
    message: String,
}

/// Serve worker requests until EOF or an explicit shutdown request.
pub fn run() -> Result<(), String> {
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    let mut machine = Machine::boot().map_err(|error| error.to_string())?;
    let mut case_active = false;
    let mut input = stdin.lock();

    loop {
        let line = match read_protocol_line(&mut input)
            .map_err(|error| format!("worker input failed: {error}"))?
        {
            None => break,
            Some(Ok(line)) => line,
            Some(Err("request_too_large")) => {
                write_response(
                    &mut stdout,
                    &Response::error("", "request_too_large", "request exceeds worker limit"),
                )?;
                continue;
            }
            Some(Err(_)) => {
                write_response(
                    &mut stdout,
                    &Response::error("", "invalid_json", "request is not valid UTF-8"),
                )?;
                continue;
            }
        };
        if line.is_empty() {
            write_response(&mut stdout, &Response::error("", "invalid_json", "request is empty"))?;
            continue;
        }
        let request: Request = match serde_json::from_str(&line) {
            Ok(request) => request,
            Err(error) => {
                write_response(
                    &mut stdout,
                    &Response::error("", "invalid_json", &error.to_string()),
                )?;
                continue;
            }
        };
        let shutdown = matches!(request.command, RequestCommand::Shutdown);
        let response = handle_request(&mut machine, &mut case_active, request);
        write_response(&mut stdout, &response)?;
        if shutdown {
            break;
        }
    }
    drop(input);
    Ok(())
}

/// Apply one typed request while preserving the active-case state machine.
fn handle_request(machine: &mut Machine, case_active: &mut bool, request: Request) -> Response {
    if request.version != PROTOCOL_VERSION {
        return Response::error(
            &request.id,
            "unsupported_protocol",
            &format!("expected protocol version {PROTOCOL_VERSION}"),
        );
    }
    match request.command {
        RequestCommand::Hello => Response::success(
            &request.id,
            serde_json::json!({
                "judyVersion": env!("CARGO_PKG_VERSION"),
                "protocolVersion": PROTOCOL_VERSION,
                "runtimeIdentity": machine.identity(),
                "runtimeIdentityDigest": machine.identity().digest(),
                "baselineDigest": machine.baseline_digest(),
                "capabilities": [
                    "source_boot",
                    "baseline_reset",
                    "typed_dispatch",
                    "scenario_load",
                    "scenario_state"
                ],
            }),
        ),
        RequestCommand::StartCase => start_case(machine, case_active, request),
        RequestCommand::Dispatch => dispatch(machine, case_active, request),
        RequestCommand::LoadScenario => {
            load_scenario(machine, case_active, &request.id, request.source)
        }
        RequestCommand::ScenarioState => scenario_state(machine, *case_active, request),
        RequestCommand::Reset => match machine.reset() {
            Ok(()) => {
                *case_active = false;
                Response::success(&request.id, serde_json::json!({"reset": true}))
            }
            Err(error) => Response::error(&request.id, "reset_failed", &error.to_string()),
        },
        RequestCommand::Shutdown => {
            *case_active = false;
            Response::success(&request.id, serde_json::json!({"shutdown": true}))
        }
    }
}

/// Start one isolated case and update the server's active-case gate.
fn start_case(machine: &mut Machine, case_active: &mut bool, request: Request) -> Response {
    let Some(case_id) = request.case_id else {
        return Response::error(&request.id, "missing_case_id", "start_case requires caseId");
    };
    let Some(seed) = request.seed else {
        return Response::error(&request.id, "missing_seed", "start_case requires seed");
    };
    match machine.start_case(&case_id, &seed) {
        Ok(result) => {
            *case_active = true;
            Response::success(&request.id, result)
        }
        Err(error) => {
            *case_active = false;
            Response::error(&request.id, "case_start_failed", &error.to_string())
        }
    }
}

/// Dispatch one request and deactivate any machine whose evaluation failed.
fn dispatch(machine: &mut Machine, case_active: &mut bool, request: Request) -> Response {
    if !*case_active {
        return Response::error(&request.id, "case_not_active", "dispatch requires an active case");
    }
    let Some(input) = request.input else {
        return Response::error(&request.id, "missing_input", "dispatch requires input");
    };
    match machine.dispatch(&input) {
        Ok(result) => Response::success(&request.id, result),
        Err(error) => {
            // Preserve dispatch failure as the primary diagnostic. A poisoned
            // machine may not accept another request even if reset also fails.
            let _ = machine.reset();
            *case_active = false;
            Response::error(&request.id, "dispatch_failed", &error.to_string())
        }
    }
}

/// Project complete semantic state only for an already active case.
fn scenario_state(machine: &mut Machine, case_active: bool, request: Request) -> Response {
    if !case_active {
        return Response::error(
            &request.id,
            "case_not_active",
            "scenario_state requires an active case",
        );
    }
    let Some(scenario) = request.scenario else {
        return Response::error(
            &request.id,
            "missing_scenario",
            "scenario_state requires scenario",
        );
    };
    let Some(case_id) = request.case_id else {
        return Response::error(&request.id, "missing_case_id", "scenario_state requires caseId");
    };
    let Some(seed) = request.seed else {
        return Response::error(&request.id, "missing_seed", "scenario_state requires seed");
    };
    match machine.scenario_state(&scenario, &case_id, &seed) {
        Ok(state) => match serde_json::to_value(state) {
            Ok(value) => Response::success(&request.id, value),
            Err(error) => Response::error(&request.id, "state_encoding_failed", &error.to_string()),
        },
        Err(error) => Response::error(&request.id, "scenario_state_failed", &error.to_string()),
    }
}

/// Compile only the fixed `judy/scenario` entry point and deactivate old state.
fn load_scenario(
    machine: &mut Machine,
    case_active: &mut bool,
    request_id: &str,
    source: Option<String>,
) -> Response {
    let Some(source) = source else {
        return Response::error(request_id, "missing_source", "load_scenario requires source");
    };
    match machine.compile_scenario(&source) {
        Ok(result) => {
            *case_active = false;
            Response::success(request_id, result)
        }
        Err(error) => {
            // `compile_scenario` resets before evaluation. A second best-effort
            // reset limits residue; future stateful operations also reset first.
            let _ = machine.reset();
            *case_active = false;
            Response::error(request_id, "scenario_load_failed", &error.to_string())
        }
    }
}

/// Write and flush exactly one response so request/response ordering is visible.
fn write_response(writer: &mut impl Write, response: &Response) -> Result<(), String> {
    serde_json::to_writer(&mut *writer, response).map_err(|error| error.to_string())?;
    writer.write_all(b"\n").map_err(|error| error.to_string())?;
    writer.flush().map_err(|error| error.to_string())
}

impl Response {
    /// Construct the only successful protocol envelope shape.
    fn success(id: &str, result: Value) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            id: id.to_owned(),
            ok: true,
            result: Some(result),
            error: None,
        }
    }

    /// Construct a structured failure without leaking an untyped error payload.
    fn error(id: &str, code: &'static str, message: &str) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            id: id.to_owned(),
            ok: false,
            result: None,
            error: Some(ProtocolError { code, message: message.to_owned() }),
        }
    }
}

#[cfg(test)]
mod tests {
    use judy_vm::Machine;

    use super::{Request, Response, handle_request};

    fn request(source: &str) -> Request {
        serde_json::from_str(source).expect("test request should decode")
    }

    #[test]
    fn dispatch_requires_an_active_case() {
        let mut machine = Machine::boot().expect("machine should boot");
        let mut active = false;
        let response = handle_request(
            &mut machine,
            &mut active,
            request(r#"{"version":1,"id":"1","command":"dispatch","input":{}}"#),
        );
        assert!(!response.ok);
        assert_eq!(response.error.map(|error| error.code), Some("case_not_active"));
    }

    #[test]
    fn start_dispatch_and_reset_are_ordered() {
        let mut machine = Machine::boot().expect("machine should boot");
        let mut active = false;
        let started = handle_request(
            &mut machine,
            &mut active,
            request(
                r#"{"version":1,"id":"1","command":"start_case","caseId":"case","seed":"seed"}"#,
            ),
        );
        assert!(started.ok);
        let dispatched = handle_request(
            &mut machine,
            &mut active,
            request(
                r#"{"version":1,"id":"2","command":"dispatch","input":{"kind":"probe.increment","amount":2}}"#,
            ),
        );
        assert!(dispatched.ok);
        let reset = handle_request(
            &mut machine,
            &mut active,
            request(r#"{"version":1,"id":"3","command":"reset"}"#),
        );
        assert!(reset.ok);
        assert!(!active);
    }

    #[test]
    fn response_shape_is_structured() {
        let response = Response::success("request", serde_json::json!({"ready": true}));
        let encoded = serde_json::to_value(response).expect("response should encode");
        assert_eq!(encoded["id"], "request");
        assert_eq!(encoded["ok"], true);
    }
}
