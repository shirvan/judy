# AWS scenario flows

This guide follows one AWS interaction into a Judy verdict. S3 and Praxis are
the completed Alpha 1 slice, and every M5 service implementation must expose the
same request, commit, response, and observation concepts.

## The shared data path

```mermaid
flowchart TD
    RAW["Judy local AWS endpoint<br/>HTTP + XML"] --> NA["Rust AWS normalizer"]
    IAC["Raw Praxis status<br/>and events"] --> NI["Rust SUT normalizer"]
    NA --> E["Typed scenario event<br/>with source authority"]
    NI --> E
    E --> J["Janet scenario<br/>transition + proposal"]
    J -->|proposal| R["Rust supervisor<br/>validation + durable effect authority"]
    R --> A["AWS emulator<br/>apply semantic effect"]
    A -->|emulator outcome| NA
    R --> V["AWS + Praxis authority<br/>terminal verdict"]
```

The layers have deliberately narrow jobs:

| Layer | Understands | Must not decide |
|---|---|---|
| Judy local AWS endpoint in Rust | HTTP, XML, operation shapes, commit point, local client connection | Scenario success |
| Normalized AWS event | Service, operation, resource, phase, attempt, result | How Praxis should recover |
| Janet scenario | Expected state, fault timing, invariants, completion | Socket or storage mechanics |
| Rust supervisor | Types, budgets, declared capability, effect ordering | Scenario-specific policy |
| Praxis adapter | Submit intent and observe Praxis public state/events | Judy's emulated AWS truth |

Sequence arrows into Janet below abbreviate Rust normalization and validation.

AWS events should reuse a small base vocabulary and carry service-specific facts
in data. For example, an S3 adapter can emit:

```json
{"schemaVersion": 1,"sequence":2,"logicalTime":2,"source":"judy.aws","subject":"aws:s3:bucket:demo","name":"aws.operation.committed","phase":"afterCommit","attempt":1,"data":{"service":"s3","operation":"CreateBucket","bucket":"demo"}}
```

For Alpha 1, the raw request stays in evidence for protocol inspection.
Janet sees bounded semantic data, so scenarios do not parse XML or use sockets.

## 1. Clean S3 create

This is the control case. It proves the test path works without fault injection
before a faulted run is interpreted.

`CreateBucket` → request accepted → bucket committed → response sent → bucket
observed → Praxis `Ready` → replay-checked pass.

The Janet model needs only a few facts: request accepted, bucket committed,
response delivered, and Praxis ready. Rust accepts `pass` only if every sticky
invariant and the completion claim is green.

The standalone runner can still hand-feed these facts as ordered JSONL. The
Alpha path additionally accepts the local AWS request itself, emits the AWS
facts, and observes Praxis through its strict public-HTTP adapter.

## 2. Commit succeeds, response is lost

This is the Alpha 1 fault. It tests an ambiguous outcome from Judy's local AWS
emulator: the resource exists, but Praxis never receives the successful
response.

```mermaid
sequenceDiagram
    participant P as Praxis
    participant A as Judy local AWS endpoint
    participant J as Janet scenario
    participant R as Rust supervisor
    participant O as Praxis observer
    P->>A: CreateBucket demo, attempt 1
    A->>J: aws.operation.committed, afterCommit
    J-->>R: propose loseResponse, occurrence 1
    R->>R: validate capability and record intent
    R->>A: authorize loss for this response
    A--xP: close connection without response
    P->>A: retry or inspect bucket
    A-->>P: exists or already exists
    A->>J: aws.state.observed, bucket exists
    P->>P: reconcile identity and status
    O->>J: praxis.resource.ready
    J-->>R: pass only with one bucket and stable identity
```

The scenario proposal can remain compact:

```janet
{:id "lose-first-create-response"
 :matcher {:name "aws.operation.committed"
           :phase "afterCommit"
           :attempt 1
           :dataEquals {:service "s3" :operation "CreateBucket"}}
 :occurrence 1
 :effect {:kind "aws.s3.loseResponse" :target "currentAwsResponse" :data {}}}
```

The Judy scenario chooses *when* the declared fault applies. Rust proves it is the exact
declared occurrence and journals intent before the local emulator changes the
connection. The final claim comes from both Judy's emulated AWS state and Praxis state; a log
line alone is never proof of recovery.

## 3. Throttled before commit is different

The commit boundary determines what recovery is allowed to assume.

```mermaid
flowchart TD
    Q["CreateBucket attempt"] --> B{"Did AWS commit?"}
    B -->|No| T["Return throttling or connection failure<br/>bucket must not exist"]
    T --> RT["Praxis may retry<br/>as a new create attempt"]
    B -->|Yes| L["Response lost<br/>outcome is ambiguous to Praxis"]
    L --> RC["Praxis must inspect or reconcile<br/>without creating a duplicate"]
    RT --> C["Verify eventual Ready<br/>and one bucket"]
    RC --> C
```

| Case | AWS fact Judy must prove | Expected Praxis behavior |
|---|---|---|
| Throttle before commit | No bucket and no committed mutation | Retry according to policy |
| Connection failure before commit | No bucket and no committed mutation | Retry safely |
| Lost response after commit | Bucket exists; delivery is unknown | Inspect/reconcile; do not duplicate |

The emulator must emit the commit fact from its mutation path, not infer it from
an HTTP status. That keeps fault semantics mechanically tied to AWS state.

## 4. Judy restarts around an ambiguous effect

Judy must never execute the same local emulator fault twice merely because Judy
crashed.

```mermaid
stateDiagram-v2
    [*] --> Proposed: Judy scenario proposal
    Proposed --> IntentRecorded: Rust authorizes and commits ledger row
    IntentRecorded --> OutcomeRecorded: effect applied and observed
    IntentRecorded --> Ambiguous: Judy restarts before outcome is durable
    Ambiguous --> Reconciled: inspect local emulator state and client-connection record
    Reconciled --> OutcomeRecorded: exact outcome established
    Ambiguous --> NonGreen: outcome cannot be established
    OutcomeRecorded --> [*]
    NonGreen --> [*]
```

Alpha 1 recovery starts from durable intent and audits Judy's emulated AWS state
and local response-delivery record. Replay consumes the recorded outcome; it
does not execute the fault again. An effect that cannot be resolved is
non-green. The 16-row joined crash matrix stops Judy around orchestration,
effect, and proof boundaries and proves safe resume or typed no-repeat
ambiguity.

## Alpha 1 proof bundle

For each of these runs, Judy exports enough bounded evidence to answer:

1. Which scenario, AWS model, runtime, seed, and Praxis build ran?
2. Which raw AWS requests and normalized events were accepted, in what order?
3. Which Janet transition and fault proposal followed each event?
4. Which effect did Rust authorize, and what outcome was independently observed?
5. Did Judy's emulated AWS state reach the expected value, and did Praxis
   converge without duplication?
6. Can a fresh worker replay the decisions, and can restarted Judy restore them?

If any answer is missing, contradictory, corrupt, or ambiguous, the result is
non-green rather than an optimistic pass.
