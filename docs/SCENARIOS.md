# Standalone Scenarios

A Judy scenario is a small state machine written as declarative Janet data. The
mechanism is provider-neutral so Judy can model reusable behavior, while Judy's
product focus is AWS and the IaC systems that consume it. Run the checked-in
standalone teaching scenario without Praxis, AWS, or an adapter:

```sh
just scenario
```

The equivalent explicit command is:

```sh
cargo run --locked -p judy -- run janet/scenarios/counter.janet \
  --events janet/scenarios/counter.events.jsonl
```

Use `--events -` to read JSONL from standard input. `--case-id` and `--seed`
provide explicit deterministic case identity; neither is read from ambient state.

## Execution model

```mermaid
flowchart LR
    S["Scenario source<br/>judy/scenario"] -->|restricted evaluation| IR["Validated<br/>GenericScenario"]
    IR --> INIT["Fresh Janet case<br/>scenario.init"]
    E["Ordered JSONL<br/>NormalizedEvent"] --> STEP["scenario.event"]
    INIT --> STEP
    STEP --> D["ScenarioDecision<br/>per event"]
    D --> STEP
    STEP --> FIN["scenario.finalize"]
    FIN --> R["Final proposal<br/>pass or fail"]
```

Rust reads files, bounds input, validates schemas, checks event ordering, owns the
worker, and checks every decision. Janet owns pure model transitions, predicates,
completion, and semantic fault matching. The Janet API available to scenario
source does not expose files, network, processes, clocks, randomness, FFI,
modules, or standard streams. The worker's operating-system limits are described
in the [security policy](../SECURITY.md).

All matching transitions run in declaration order. Actions within a transition
also run in order. Invariants run after every accepted event and are sticky: a
failure cannot be erased by a later passing event. Completion is evaluated from
the final model when the tape ends.

## Normalized events

One JSON object is supplied per line:

```json
{"schemaVersion": 1,"sequence":1,"logicalTime":1,"source":"scheduler","subject":"job/demo","name":"job.accepted","data":{"owner":"alice"}}
```

| Field | Required | Meaning |
|---|---:|---|
| `schemaVersion` | yes | Must be `1`; unsupported versions are rejected. |
| `sequence` | yes | Unsigned semantic ordering key; must strictly increase. It need not be contiguous. |
| `logicalTime` | yes | Explicit scenario time; may stay equal but cannot decrease. |
| `source` | yes | Stable producer or evidence-source identity. |
| `subject` | yes | Stable logical object being observed. |
| `name` | yes | Provider-neutral semantic event name. |
| `phase` | no | Semantic boundary such as `afterCommit`. |
| `attempt` | no | One-based attempt number. |
| `data` | yes | Bounded JSON object carrying event-specific facts. |

Unknown fields, malformed JSON, blank lines, invalid UTF-8, oversized lines,
backward ordering, and budget violations fail closed.

## Scenario reference

`judy/scenario` returns a `GenericScenario` object:

The Rust and Janet domain APIs use one current, unversioned name for each
concept. Versioning belongs to serialized scenarios, events, decisions, state,
evidence, and replay artifacts. Their initial schema version is `1`.
Unsupported versions fail closed; Judy does not yet carry migration or
compatibility machinery for unpublished formats.

| Field | Purpose |
|---|---|
| `schemaVersion`, `id` | Version and stable scenario identity. |
| `presentation` | Bounded human explanation of the test, setup, stimulus, and limitations. |
| `budgets` | Hard limits for events, rules, actions, effects, model nodes, and logical time. |
| `initialModel` | Initial JSON object for the pure reference model. |
| `transitions` | Ordered event matchers and model actions. |
| `invariants` | Assertions evaluated after every event. |
| `completion` | Final model predicate; it cannot reference an event. |
| `temporalClaims` | Bounded `always`, `eventually`, `precedes`, and `quiescent` obligations. |
| `faults` | Semantic matchers that may emit opaque effect proposals. |

### Human presentation

Every scenario declares enough context for a person to understand what is being
exercised before reading the event timeline:

```janet
:presentation
  {:title "Complete one accepted job"
   :purpose "Demonstrate deterministic scenario and fault-proposal machinery."
   :given
     ["A fresh in-memory job model starts with zero attempts."]
   :when
     ["Three checked-in observations are applied in order."]
   :limitations
     ["The supplied tape is synthetic rather than captured from an IaC client."
      "A later success event is supplied, so client recovery is not established."]}
```

`title` is at most 120 bytes and `purpose` at most 800 bytes. Each list contains
between 1 and 12 items; every item is at most 300 bytes. Text is non-empty,
single-line, and cannot contain control characters. Missing and unknown fields
fail validation.

There is intentionally no `passCriteria` presentation field. Judy renders
actual pass criteria from `invariants` and `completion`, which are executable and
validated. Human prose therefore cannot silently disagree with the test that ran.

Every transition and fault has a `matcher`. `name` is required; the other
constraints are optional:

| Matcher field | Match rule |
|---|---|
| `name` | Exact event-name equality. |
| `source`, `subject`, `phase` | Exact equality when present. |
| `attempt` | Exact one-based attempt when present. |
| `dataEquals` | Recursive subset equality against event `data`. Extra event data is allowed. |

Paths are non-empty arrays of object keys, for example `["job", "status"]`.
Values used by actions and predicates are typed references:

| Value reference | Shape | Result |
|---|---|---|
| Literal | `{"kind":"literal","value":...}` | The embedded JSON value. |
| Model | `{"kind":"model","path":[...]}` | Current reference-model value. |
| Event | `{"kind":"event","path":[...]}` | Current normalized-event value. |

### Model actions

| `op` | Fields | Semantics |
|---|---|---|
| `set` | `path`, `value` | Resolve `value` and replace the model value. |
| `copy` | `path`, `from` | Resolve `from`, copy it, and report a `copy` update. |
| `increment` | `path`, `by` | Add a resolved non-negative integer to a non-negative integer model value. |
| `remove` | `path` | Remove the member when present; its parent must exist. |

A missing source value, invalid path, wrong numeric type, or action failure rejects
the entire event and restores the pre-event model and counters.

### Predicates

| `op` | Fields | Semantics |
|---|---|---|
| `all`, `any` | `predicates` | Non-empty Boolean conjunction or disjunction. |
| `not` | `predicate` | Boolean negation. |
| `exists` | `value` | The model or event reference resolves at the declared path. |
| `eq`, `ne` | `left`, `right` | JSON equality or inequality. |
| `lt`, `le`, `gt`, `ge` | `left`, `right` | Integer comparison; non-integers fail evaluation. |

An invariant or completion claim has `id`, `message`, and `predicate`. IDs are
unique across transitions, invariants, completion, and faults.

### Semantic faults

A fault contains `id`, `matcher`, a one-based `occurrence`, and an effect:

```janet
{:id "lose-first-response"
 :matcher {:source "judy.aws" :name "aws.operation.committed"
           :phase "afterCommit" :attempt 1
           :dataEquals {:service "s3" :operation "CreateBucket"}}
 :occurrence 1
 :effect {:kind "aws.s3.loseResponse" :target "currentAwsResponse" :data {}}}
```

The match emits at most one proposal. An effect is only data—`kind`, optional
`target`, and `data`. The standalone runner prints it but never executes it. The
Rust supervisor must independently authorize the exact declaration before
Judy's local AWS emulator can execute it.

## Decisions and results

Each event produces a `ScenarioDecision` containing:

| Field | Meaning |
|---|---|
| `eventSequence` | The triggering sequence, or `null` for init/finalization. |
| `model` | Complete post-decision model snapshot. |
| `modelUpdates` | Ordered `set`, `copy`, `increment`, or `remove` records. |
| `obligations` | Completion status: `pending`, `satisfied`, or `violated`. |
| `effects` | Opaque proposals paired with their declared fault IDs. |
| `assertions` | Invariant IDs, pass states, and messages. |
| `verdict` | `null` until finalization; then a non-authoritative `pass` or `fail`. |

Standard output leads with the host-owned verdict, counts, standalone scope, and
execution integrity. Use `--report PATH` for the full test contract, accessible
causal flow, final criterion statuses, limitations, and proof identities. Use
`--verbose` for those mechanics in the terminal. Use `-o json` for deterministic
JSONL: one `decision` per event, then one `result` with evidence/replay counts,
full hash heads, and `replayVerified`. JSON may be combined with `--report`, but
not `--verbose`. A failing result is printed and a requested report is written
before Judy exits nonzero. Identical inputs and runtime identity produce
byte-identical JSONL and HTML.
