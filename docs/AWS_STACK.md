# Judy's AWS stack

Judy is experimental. This guide describes implemented boundaries and the
direction for extending them; it does not grant unlisted AWS compatibility or
production-support guarantees.

Judy is an AWS verification, testing, and emulation engine. Its first job is to
present an AWS-compatible boundary, inject controlled AWS failures, and judge
how an infrastructure system recovers. Praxis is the first system under test;
Terraform, OpenTofu, Pulumi, or another IaC engine may later use the same
boundary through their own adapters.

The boundary is local and run-scoped. IaC clients point their AWS SDKs at Judy;
Judy does not proxy, forward, or fall through to an AWS account. “AWS state,”
“AWS observation,” and “AWS effect” in this guide mean Judy's emulated state,
the local boundary's evidence, and a local state/response/connection change.
External AWS calibration is a separate developer workflow described in
[where Judy runs](EXECUTION_BOUNDARY.md).

AWS is therefore a first-class part of Judy, not a plug-in hidden behind a
prematurely generic cloud interface. We keep the seams clean enough for another
cloud later, but we build and prove the AWS stack first.

## Build upward from common AWS mechanics

```mermaid
flowchart TD
    A["AWS identity and scalar types"] --> Q["Accepted request context"]
    M["Pinned Smithy models<br/>and AWS specifications"] --> E["Endpoint and auth projection"]
    M --> P["Shape and protocol projection"]
    A --> E
    A --> P
    E --> Q
    P --> Q
    Q --> D["AWS state and effect primitives"]
    D --> S["Service behavior such as S3"]
    S --> F["Fault surfaces and AWS observations"]
    F --> J["Rust-validated Janet scenario input"]
    I["IaC adapter observations"] --> J
```

Each AWS layer may depend only on the AWS layers below it. The IaC adapter sits
beside the AWS stack: it drives and observes the system under test, then supplies
bounded observations to the scenario. A service should compose shared mechanics
instead of inventing its own region parsing, request identity, error envelope,
state transition, or evidence format.

| Layer | Owns | Does not own |
|---|---|---|
| AWS identity and values | account, partition, region, ARN, tags, resource identity | HTTP or service behavior |
| Smithy and AWS authority | service shapes, traits, protocol/auth/endpoint rules | Judy runtime state |
| Endpoint and auth projection | endpoint resolution, credentials identity, signing context | service state transitions |
| Shape and protocol projection | modeled input/output, HTTP bindings, XML/JSON, modeled errors | undocumented service policy |
| Accepted request context | request ID, caller, service, operation, attempt, validated input | mutating service state |
| Emulated AWS state and effects | versioned records, resource lookup, commit boundary, delayed work, idempotency keys | S3-specific rules |
| Service behavior | operation semantics, validation, defaults, lifecycle, service errors | scenario verdicts |
| Fault and observation boundary | named semantic phases, bounded faults, normalized AWS events | deciding whether the IaC system is correct |
| Janet scenario | reference model, fault schedule, invariants, completion, explanation | sockets, credentials, persistence, or effect execution |
| IaC adapter | drive and observe Praxis or another client through public interfaces | AWS emulation or correctness policy |

The Smithy models and AWS specifications remain the source of truth for the
wire contract. Judy's implementation is never evidence that Judy is compatible.
See [AWS implementation and conformance](AWS.md) for the authority chain and confidence
levels.

## Small interfaces between bounded components

The names below describe responsibilities, not a requirement for one large Rust
trait. Prefer small data contracts and focused modules:

- **AWS request**: immutable operation name, endpoint identity, caller context,
  headers, and a validated modeled input.
- **AWS response**: modeled output or modeled error plus response metadata.
- **State transaction**: read the relevant resource versions, stage changes,
  then expose one explicit commit point.
- **Semantic phase**: a stable boundary such as **before-commit**,
  **after-commit**, or **before-response** where a declared fault may apply.
- **AWS observation**: normalized request, transition, response, or emulated
  state that a scenario can consume without parsing wire bytes.
- **Fault proposal**: a bounded request naming an allowed capability, phase,
  occurrence, and parameters. It is not authority to execute the fault.
- **System adapter event**: normalized evidence about the IaC client's desired
  state, progress, diagnostics, and final state.

A module should normally own one of these concepts. Split unrelated data
structures and state machines into smaller files before a file becomes a tour
through several subsystems. Comments should explain invariants, ordering, and
why a boundary exists; names and types should explain the routine mechanics.

## Rust and Janet ownership

Rust owns mechanisms whose failure could invalidate the experiment. Janet owns
the composable policy that describes an experiment.

| Rust | Janet |
|---|---|
| Parse and render AWS protocols | Compose service-level scenario steps |
| Validate Smithy-derived shapes and bounds | Maintain the reference model |
| Resolve endpoints and request context | Select a declared fault at a semantic phase |
| Persist resource state and durable evidence | Express invariants and completion conditions |
| Define and enforce transaction commit points | Explain why observed behavior passes or fails |
| Authorize and execute bounded faults | Reuse small matchers, transitions, and claims |
| Supervise timeouts, processes, and recovery | Transform only bounded typed data |

This boundary favors correctness and readability over micro-optimization. Judy
is predominantly I/O-bound, and its local endpoint avoids provider network
latency, but speed is not evidence of correctness. A direct, auditable state
transition is preferable to a clever one. Janet should be used
where composition makes scenarios smaller; Rust should not absorb scenario
policy merely to avoid crossing the VM boundary.

## One request through the stack

This is the implemented Alpha 1 path: Praxis creates a bucket and Judy loses the
response after the state commit. The important ambiguity belongs to Praxis, not
Judy.

```mermaid
sequenceDiagram
    participant A as Praxis adapter
    participant P as Praxis
    participant W as Judy AWS stack
    participant R as Rust supervisor
    participant J as Janet scenario

    A->>P: Submit desired bucket through Praxis API
    P->>W: CreateBucket request
    W->>W: Validate request, stage state, commit bucket
    W-->>R: Raw after-commit observation
    R->>J: Validated typed scenario event
    J-->>R: Propose lose-response fault
    R->>R: Validate declaration, budget, and occurrence
    R->>W: Execute authorized connection effect
    W--xP: Close without a response
    P->>W: Reconcile by observing or retrying
    W-->>P: Existing committed bucket
    A->>P: Observe public status and events
    P-->>A: Ready with stable resource identity
    A-->>R: Bounded Praxis observation
    R->>J: Validated typed scenario event
    J-->>R: Completion and invariant verdict
```

The durable record must distinguish intent, local commit, fault execution, client
observation, and verdict. A crash at any declared arrow must recover without silently
repeating an ambiguous effect or claiming success from incomplete evidence.

## Terminal AWS authority summary

`S3Emulator::inspect_authority()` is the read-only boundary a terminal proof can
trust. It does not summarize current bucket rows directly. It starts from an
empty model, validates and replays every durable create/configure/delete row,
then compares that replay with a fresh state inspection.

```mermaid
flowchart LR
    M["Immutable run manifest"] --> A["Fail-closed authority audit"]
    R["Dense request + transition journals"] --> A
    E["Intent → attempt → outcome"] --> A
    C["Cleanup records"] --> A
    A -->|all bindings valid| S["Typed counts + final state<br/>effect status + authority head"]
    A -->|gap, substitution, corruption| F["Error; no partial summary"]
```

The authority head is domain-separated and binds the canonical manifest,
allocation rows, every transition input/outcome/state, effect lifecycle,
cleanup observations, counters, and independently checked final state. The
current store records canonical configuration mutation input and individual
server request allocations because an opaque input digest or a counter alone
cannot prove that complete history. An ambiguous effect attempt remains
explicitly typed; the terminal policy decides whether that status is non-green.

## Room for another cloud later

Do not add generic-cloud traits before a second provider gives us real
requirements. We leave room by keeping AWS-specific structures out of the
provider-neutral proof primitives while binding opaque provider and
specification identities into every proof. Events, phases, and capabilities are
separate values: for Alpha 1, event `aws.operation.committed`, phase
`afterCommit`, and capability `aws.s3.loseResponse`. IaC adapters remain separate
from AWS service code.

If another cloud arrives, it should build its own first-class protocol and
service stack above the same narrow proof/runtime mechanisms. It should not
weaken AWS semantics into a least-common-denominator abstraction.

## Alpha 1 slice

Alpha 1 implements the path above for a narrow S3 surface: one AWS client path,
one durable bucket model, one post-commit response-loss fault, one Praxis
adapter, restart-safe evidence, independent final-state observation, and cleanup.
This slice is now the M5 control harness. Broader services may enter only by
passing that same bounded contract; broad S3 coverage, more adapters, and other
clouds are not implied by Alpha completion.
