# Worker Protocol

Most users should run `judy run`; the worker protocol is the internal, versioned
process boundary used by supervisors and tests. Version 1 is bounded JSONL over
standard input and output. Standard error is reserved for diagnostics.

## At a glance

```mermaid
sequenceDiagram
    participant H as Rust supervisor
    participant W as Judy worker
    H->>W: load_scenario(source)
    W-->>H: declarative scenario IR
    H->>H: schema and budget validation
    H->>W: start_case(caseId, seed)
    H->>W: dispatch(scenario.init)
    loop each normalized event
        H->>W: dispatch(scenario.event)
        W-->>H: typed decision
        H->>H: validate decision
    end
    H->>W: dispatch(scenario.finalize)
    W-->>H: verdict proposal
    H->>W: shutdown
```

The supervisor never evaluates Janet in its own process. Scenario source crosses
the boundary once, through the fixed `judy/scenario` entry point; an active case
receives only host-validated declarative data and normalized events.

## Framing

Every request is one JSON object followed by `\n`:

```json
{"version":1,"id":"request-1","command":"hello"}
```

| Field | Meaning |
|---|---|
| `version` | Must equal `1`. |
| `id` | Caller-selected correlation ID, echoed in the response. |
| `command` | One command from the table below. |
| Command fields | Optional at decoding, but required by the applicable command. |

Requests are limited to 8 MiB per line and must be UTF-8 JSON. Unknown envelope
fields fail closed. Empty lines are invalid requests.

Every response has the same correlation ID:

```json
{"version":1,"id":"request-1","ok":true,"result":{}}
```

Failure responses omit `result` and contain a structured error:

```json
{"version":1,"id":"request-1","ok":false,"error":{"code":"case_not_active","message":"dispatch requires an active case"}}
```

The worker flushes after every response.

## Commands

| Command | Additional fields | Active-case effect | Result |
|---|---|---|---|
| `hello` | none | none | Version, runtime identity, baseline digest, capabilities. |
| `load_scenario` | `source` | Resets and leaves no active case. | Value returned by fixed `judy/scenario`. |
| `start_case` | `caseId`, `seed` | Restores baseline, then activates a fresh case. | Case and seed receipt. |
| `dispatch` | `input` | Requires an active case. A dispatch error resets and deactivates it. | Typed Janet result. |
| `reset` | none | Restores baseline and deactivates the case. | `{"reset":true}`. |
| `shutdown` | none | Deactivates the case and exits after responding. | `{"shutdown":true}`. |

Arbitrary source paths, entry-point names, image bytes, functions, shell
commands, and host capabilities are not protocol fields.

### Scenario dispatch inputs

The public scenario lifecycle uses these strict tagged shapes:

```json
{"kind":"scenario.init","scenario":{"schemaVersion": 1}}
{"kind":"scenario.event","event":{"schemaVersion": 1,"sequence":1,"logicalTime":1,"source":"manual","subject":"job/1","name":"job.started","data":{}}}
{"kind":"scenario.watermark","logicalTime":1}
{"kind":"scenario.finalize","logicalTime":1}
```

The examples abbreviate the scenario body. Initialization returns a decision
with pending obligations. Each event returns a decision tied to its sequence. A
watermark is a replayed assertion from Rust that authoritative input is closed
through its logical time; Janet cannot create or authenticate one. Finalization
has no event sequence, cannot mutate the model or propose effects, and returns
the sole verdict proposal.

`probe.*` dispatch inputs exist only for VM/process self-tests and are not a
scenario or adapter API.

## Public runner output

`judy run SCENARIO --events EVENTS.jsonl` performs:

```text
load_scenario -> validate -> start_case -> scenario.init
              -> scenario.event* -> scenario.finalize -> shutdown
```

Human output is the default and is defined in [human-first output](OUTPUT.md).
With `-o json`, Judy writes one record per event and one terminal record:

```json
{"kind":"decision","eventIndex":0,"sequence":1,"decision":{}}
{"kind":"result","eventsProcessed":1,"result":{},"proof":{}}
```

The decision bodies are complete `ScenarioDecision` objects. The result's
`proof` contains `proofId`, `runId`, `scenarioDigest`, `runtimeIdentityDigest`,
`baselineDigest`, both record counts and externally capturable tape heads, and
`replayVerified`. Only this terminal record is a complete finite-run proof;
earlier decision lines may be a partial transcript if the process fails.

A failing scenario result is emitted before the command exits nonzero. The init
decision is host-validated and recorded for replay but is not printed as a
decision line. Every worker request currently has a fixed three-second
evaluation deadline; an unresponsive worker is killed and reaped.

Current scenario, decision, semantic-state, evidence, and replay artifacts carry
schema version `1`. Rust and Janet expose one unversioned current domain API.
Unsupported serialized versions fail closed; Judy does not yet carry migration
or compatibility machinery for unpublished formats.

## Error codes

| Code | Cause |
|---|---|
| `request_too_large` | A request exceeded the line limit. |
| `invalid_json` | Empty, invalid UTF-8, malformed JSON, or unknown envelope fields. |
| `unsupported_protocol` | `version` was not `1`. |
| `missing_case_id` | `start_case` omitted `caseId`. |
| `missing_seed` | `start_case` omitted `seed`. |
| `case_start_failed` | Baseline restore or Janet case initialization failed. |
| `case_not_active` | `dispatch` arrived outside an active case. |
| `missing_input` | `dispatch` omitted `input`. |
| `dispatch_failed` | Janet rejected or failed a dispatch; the worker resets the case. |
| `missing_source` | `load_scenario` omitted `source`. |
| `scenario_load_failed` | Restricted scenario evaluation failed. |
| `reset_failed` | Baseline restoration failed. |

The response message supplies details for humans; automation should branch on
the stable code and treat every unknown code as non-green.

## Versioning rules

The worker version covers framing, commands, and response envelopes. Scenario,
event, decision, evidence, and replay objects carry their own schema versions.
A new field cannot be silently added to a version-1 strict object; incompatible
changes require a new schema or protocol version.
