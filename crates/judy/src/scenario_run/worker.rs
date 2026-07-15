//! Supervisor-side client for one isolated Judy worker process.
//!
//! The worker is a replaceable fault-containment boundary around Janet. This
//! client enforces request IDs, protocol shape, and a hard evaluation deadline.
//! Timeout and drop both kill and reap the child, ensuring a hung or poisoned
//! machine cannot outlive the run that owned it.

use std::io::{BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::Duration;

use judy_schema::{GenericScenario, ScenarioState};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::protocol::{PROTOCOL_VERSION, ProtocolLine, read_protocol_line};

const WORKER_REQUEST_TIMEOUT: Duration = Duration::from_secs(3);

type WorkerLine = Result<ProtocolLine, String>;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WorkerResponse {
    version: u32,
    id: String,
    ok: bool,
    result: Option<Value>,
    error: Option<WorkerError>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WorkerError {
    code: String,
    message: String,
}

/// Runtime identities that must match between execution and fresh replay.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct WorkerIdentity {
    pub(super) runtime_identity_digest: String,
    pub(super) baseline_digest: String,
}

/// Owned child process plus its serialized request/response channels.
#[derive(Debug)]
pub(super) struct WorkerClient {
    child: Child,
    stdin: Option<ChildStdin>,
    responses: Receiver<WorkerLine>,
    reader: Option<JoinHandle<()>>,
    stopped: bool,
}

impl WorkerClient {
    /// Spawn the same executable in its hidden worker mode.
    pub(super) fn spawn(executable: &Path) -> Result<Self, String> {
        let mut child = Command::new(executable)
            .arg("worker")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|error| format!("could not start isolated Judy worker: {error}"))?;
        let stdin = child.stdin.take().ok_or("worker stdin was unavailable")?;
        let stdout = child.stdout.take().ok_or("worker stdout was unavailable")?;
        let (sender, responses) = mpsc::sync_channel(1);
        let reader = std::thread::Builder::new()
            .name("judy-worker-output".to_owned())
            .spawn(move || {
                let mut output = BufReader::new(stdout);
                loop {
                    let line = match read_protocol_line(&mut output) {
                        Ok(Some(line)) => Ok(line),
                        Ok(None) => Err("worker exited without a response".to_owned()),
                        Err(error) => Err(format!("could not read worker response: {error}")),
                    };
                    let finished = line.is_err();
                    if sender.send(line).is_err() || finished {
                        break;
                    }
                }
            })
            .map_err(|error| format!("could not start worker output reader: {error}"))?;
        Ok(Self { child, stdin: Some(stdin), responses, reader: Some(reader), stopped: false })
    }

    /// Send one bounded request and require its exact correlated response.
    pub(super) fn request<const N: usize>(
        &mut self,
        id: &str,
        command: &str,
        fields: [(&str, Value); N],
    ) -> Result<Value, String> {
        let mut request = Map::from_iter([
            ("version".to_owned(), Value::from(PROTOCOL_VERSION)),
            ("id".to_owned(), Value::String(id.to_owned())),
            ("command".to_owned(), Value::String(command.to_owned())),
        ]);
        request.extend(fields.into_iter().map(|(key, value)| (key.to_owned(), value)));
        let stdin = self.stdin.as_mut().ok_or("worker stdin is closed")?;
        serde_json::to_writer(&mut *stdin, &request).map_err(|error| error.to_string())?;
        stdin.write_all(b"\n").map_err(|error| error.to_string())?;
        stdin.flush().map_err(|error| error.to_string())?;

        let response_line = match self.responses.recv_timeout(WORKER_REQUEST_TIMEOUT) {
            Ok(Ok(Ok(line))) => line,
            Ok(Ok(Err("request_too_large"))) => {
                return Err("worker response exceeded the protocol limit".to_owned());
            }
            Ok(Ok(Err(_))) => return Err("worker response was not UTF-8".to_owned()),
            Ok(Err(error)) => return Err(error),
            Err(RecvTimeoutError::Disconnected) => {
                return Err("worker output channel disconnected".to_owned());
            }
            Err(RecvTimeoutError::Timeout) => {
                // A Janet evaluation cannot be interrupted safely in place.
                // Reap the process before reporting failure so no computation
                // continues after the supervisor has rejected its result.
                self.terminate();
                return Err(format!(
                    "worker request {id:?} exceeded the {} second evaluation deadline",
                    WORKER_REQUEST_TIMEOUT.as_secs()
                ));
            }
        };
        let response: WorkerResponse = serde_json::from_str(&response_line)
            .map_err(|error| format!("worker returned invalid JSON: {error}"))?;
        if response.version != PROTOCOL_VERSION {
            return Err(format!("worker returned protocol version {}", response.version));
        }
        if response.id != id {
            return Err(format!("worker response id {:?} did not match {id:?}", response.id));
        }
        if response.ok {
            response.result.ok_or_else(|| format!("worker response {id:?} omitted its result"))
        } else {
            let error = response.error.ok_or_else(|| {
                format!("worker response {id:?} failed without a structured error")
            })?;
            Err(format!("worker {}: {}", error.code, error.message))
        }
    }

    /// Read the worker identity used to bind execution and replay.
    pub(super) fn identity(&mut self, id: &str) -> Result<WorkerIdentity, String> {
        let value = self.request(id, "hello", [])?;
        let string = |field: &str| {
            value
                .get(field)
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned)
                .ok_or_else(|| format!("worker hello omitted non-empty {field}"))
        };
        Ok(WorkerIdentity {
            runtime_identity_digest: string("runtimeIdentityDigest")?,
            baseline_digest: string("baselineDigest")?,
        })
    }

    /// Read and validate complete semantic state through the fixed worker API.
    ///
    /// The declaration and explicit case inputs are sent again because they are
    /// the independent validation context for Janet's state projection. The
    /// returned value has no effect authority and is suitable only for recovery
    /// equality and durable checkpoint metadata.
    pub(super) fn scenario_state(
        &mut self,
        id: &str,
        scenario: &GenericScenario,
        case_id: &str,
        seed: &str,
    ) -> Result<ScenarioState, String> {
        let scenario = serde_json::to_value(scenario)
            .map_err(|error| format!("could not encode scenario state context: {error}"))?;
        let value = self.request(
            id,
            "scenario_state",
            [
                ("scenario", scenario),
                ("caseId", Value::String(case_id.to_owned())),
                ("seed", Value::String(seed.to_owned())),
            ],
        )?;
        serde_json::from_value(value)
            .map_err(|error| format!("worker scenario state is invalid: {error}"))
    }

    /// Ask for orderly shutdown, then reap and join every owned process resource.
    pub(super) fn shutdown(mut self) -> Result<(), String> {
        let result = self.request("shutdown", "shutdown", []);
        if self.stopped {
            return result.map(|_| ());
        }
        drop(self.stdin.take());
        let status =
            self.child.wait().map_err(|error| format!("could not reap worker: {error}"))?;
        self.stopped = true;
        self.join_reader();
        result?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("isolated Judy worker exited with {status}"))
        }
    }

    /// Force termination and join resources; safe to call more than once.
    fn terminate(&mut self) {
        if self.stopped {
            return;
        }
        drop(self.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.stopped = true;
        self.join_reader();
    }

    fn join_reader(&mut self) {
        if let Some(reader) = self.reader.take() {
            // Join only after stdin is closed and the child exited/killed. That
            // guarantees the reader cannot remain blocked on a live stdout pipe.
            let _ = reader.join();
        }
    }
}

impl Drop for WorkerClient {
    fn drop(&mut self) {
        if !self.stopped {
            self.terminate();
        }
    }
}
