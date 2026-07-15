# Judy overview

Judy is an AWS verification, testing, and emulation engine for IaC systems. It
consumes ordered AWS and system observations, advances a reference model, tests
claims, and identifies faults at explicit AWS semantic boundaries. A run is
useful only when its inputs, decisions, and limitations can be replayed and
inspected.

Today Judy can run a standalone typed scenario from a finite tape or a durable
identified source, and it can evaluate four bounded temporal operators. Those
runs need no Praxis process, Docker, AWS account, local AWS endpoint, or Restate
process. A separate durable local S3 component implements the narrow Provision
companion. Its executable gate accepts an exact scenario-selected fault while
Rust retains authorization and transport authority. Alpha 1 now joins that AWS
authority to public Praxis lifecycle facts, crash-safe orchestration
checkpoints, normal cleanup, and one terminal proof. See the
[execution boundary](EXECUTION_BOUNDARY.md) for the exact modes.

## The whole system

```mermaid
flowchart TB
    SRC["Checked-in<br/>Janet scenario"] --> VM["Restricted Janet<br/>specification machine"]
    TAPE["Finite JSONL tape<br/>+ optional watermark"] --> SUP["Rust supervisor"]
    SOURCE["Identified JSONL source<br/>+ SQLite cursor"] --> SUP
    SUP -->|validated events| VM
    VM -->|decision proposals| SUP
    SUP --> OUT["Human result<br/>or explicit JSONL"]

    AWS["Durable local S3<br/>Provision companion"] --> DEMO["Scenario-selected<br/>fault demonstration"]
    SUT["Praxis"] --> AD["Public HTTP adapter"]
    AD --> SUP
    SUT -->|AWS SDK traffic| AWS
    SUP -->|validated fault selection| AWS
    SUP --> PROOF["Joined AWS + Praxis<br/>Alpha proof"]
```

The standalone and joined paths deliberately remain separate. The ordinary
runner reports proposals but performs none; the Alpha path gives Rust one
declared local response-loss capability, drives Praxis through public HTTP, and
binds both authorities only after normal deletion and server shutdown.

## Why two languages?

Rust and Janet solve different correctness problems:

| Rust: trusted mechanism | Janet: programmable policy |
|---|---|
| Owns processes and the operating system | Owns the pure reference model |
| Validates schemas, bounds, and ordering | Matches normalized semantic events |
| Restricts and resets the Janet machine | Applies declared state transitions |
| Authorizes and journals local emulator effects | Proposes faults from declared rules |
| Makes the final fail-closed decision | Evaluates invariants and completion |
| Parses untrusted wire protocols in Judy's AWS stack | Explains scenario-specific outcomes |

Janet earns its place by making verification logic concise and reloadable. Rust
keeps that logic behind a narrow, typed language boundary. Moving every scenario into Rust
would require recompiling a growing enum-and-matcher hierarchy; giving Janet
operating-system access would make the oracle too powerful to trust.

## One scenario lifecycle

```mermaid
sequenceDiagram
    participant U as User or test
    participant R as Rust supervisor
    participant W as Primary worker
    participant J as Janet machine
    participant V as Fresh replay worker

    U->>R: scenario file and accepted input source
    R->>W: start process and load scenario
    W->>J: evaluate fixed scenario entry point
    J-->>W: declarative scenario IR
    W-->>R: typed scenario IR
    R->>R: validate IR and derive proof identity
    R->>W: start case and dispatch init
    W->>J: initialize model and claims
    J-->>W: init decision
    W-->>R: typed decision
    R->>R: validate and journal
    loop each event
        R->>R: validate order and logical time
        R->>W: dispatch typed event
        W->>J: transition model and evaluate claims
        J-->>W: decision proposal
        W-->>R: typed decision
        R->>R: validate and journal
        R-->>U: deterministic decision record
    end
    R->>W: dispatch finalize
    W->>J: evaluate completion
    J-->>W: verdict proposal
    W-->>R: typed final decision
    R->>W: shutdown
    R->>R: close and verify proof tapes
    R->>V: replay every recorded dispatch
    V-->>R: exact replay decisions
    R->>R: require byte-for-byte equality
    R-->>U: final result, nonzero unless green
```

Event execution in Janet is transactional. If an event fails evaluation, the
model, cursors, budgets, fault occurrences, and sticky invariant state roll back.
Rust independently rejects malformed output, invented effects, duplicate
one-shot faults, claim mismatches, and passing results with non-green claims.

## What a scenario declares

A scenario contains:

- an initial reference-model value;
- event matchers and ordered model actions;
- invariants checked as events are processed;
- a completion obligation checked at finalization;
- fault rules with exact semantic phases and bounded effects;
- explicit budgets for events, model size, and proposals.

Accepted events supply monotonically increasing sequence numbers and
non-regressing logical time. A finite tape uses file order; an identified source
uses contiguous source ordinal as authority order and preserves its cursor
separately. Arrival time and ambient wall time do not decide semantics. The
included counter example records a job owner and result, bounds attempts,
proposes losing one post-commit response, and requires completion.

## Trust boundary

```mermaid
flowchart TB
    subgraph Untrusted_or_programmable["Programmable / observed"]
        JS["Scenario source"]
        EV["External observations"]
        JP["Judy scenario proposals<br/>evaluated in Janet"]
    end

    subgraph Trusted_Rust["Trusted Rust boundary"]
        VAL["Typed validation + limits"]
        ISO["VM isolation + reset"]
        AUTH["Effect authorization"]
        PASS["Final pass gate"]
    end

    JS --> VAL --> ISO --> JP --> VAL
    EV --> VAL
    VAL --> AUTH --> PASS
```

The language API exposed to Janet has no filesystem, network, process, clock,
randomness, FFI, module-loading, or standard-stream operations. It can only
transform bounded data through that API. The worker is not an operating-system
security sandbox; the exact limitation is documented in the
[security policy](../SECURITY.md). In the executable AWS fault path, Judy's local
AWS emulator may execute an effect only after Rust confirms that the scenario
declared the exact capability, occurrence, matcher, phase, and budget. The Judy
scenario proposes the selection; Judy is the authorizer and records the effect
identity before transport action.

## Components at a glance

| Component | Current responsibility |
|---|---|
| `judy` | CLI, worker supervision, finite-tape and identified-source runner, final exit status |
| `judy-schema` | Versioned Rust/Janet contracts and structural limits |
| `judy-vm` | Restricted Janet VM, baseline image, reset, typed value bridge |
| `janet/core.janet` | Pure data, paths, matching, and safety helpers |
| `janet/scenario_rules.janet` | Declarations, predicates, transitions, checks, and fault matching |
| `janet/scenario_temporal.janet` | Bounded temporal automata and counterexample state |
| `janet/scenario_lifecycle.janet` | Per-case reducer, rollback, event ingestion, and verdict proposal |
| `janet/bootstrap.janet` | Fixed dispatch entry points used by the worker |
| `judy-core` | Provider-neutral evidence, checkpoint, replay, and proof identities |
| `judy-store` | Crash-safe checkpoints, source cursor authority, bounded buffering, and immutable terminal proofs |
| `judy-aws` | Durable local S3 Provision companion, HTTP/XML boundary, configuration state, response-loss journal, inspection, and cleanup |
| `judy-praxis` | Strict bounded public-HTTP adapter for account, deployment, event, status, reconcile, and normal-delete operations |
| Alpha orchestration | Independent AWS/scenario/run ledgers, safe phase resume, dual-authority proof, and human recovery output |

The generic runner journals through `judy-core`, publishes finite checkpoints
or joint identified-source checkpoint/cursor acknowledgements through
`judy-store`, and verifies decisions plus complete semantic state with a fresh
worker. `judy-aws` remains a separate mechanism component for a thin adapter,
not another scenario system or a source of scenario verdicts.

## Extension path

```mermaid
flowchart LR
    A["General Janet<br/>scenario"] --> B["Evidence, checkpoint,<br/>cursor, replay"]
    B --> C["Bounded temporal<br/>claims"]
    B --> D["Local S3 companion<br/>component"]
    C --> E["Scenario-selected AWS fault gate<br/>(implemented)"]
    D --> E
    P["Praxis adapter + dual authority<br/>(implemented)"] --> F
    E --> F["Alpha 1 vertical<br/>verification"]
    F --> M5["M5 representative<br/>service portfolio"]
```

SUT adapters remain thin: drive and observe an IaC system through public
interfaces, normalize its evidence, and clean up owned objects. Judy's
[AWS stack](AWS_STACK.md) separately owns AWS protocols, state, and fault
surfaces, pinned to the [AWS authority chain](AWS.md). Neither side duplicates
scenario policy.

## What Judy proves today

For the included scenarios, Judy proves deterministic compilation,
isolated execution, ordered transition handling, invariant/completion checking,
bounded effect proposals, tamper-evident recording, exact fresh-worker replay,
finite process recovery, durable identified-source authority, and bounded
temporal evaluation with explicit closure. The recovery slice has a completed
executable [M4.1 recovery matrix](RECOVERY_MATRIX.md); M4.2 and M4.4 have focused
public matrices for their declared local models. Alpha 1 additionally proves a
narrow Praxis/S3 clean lifecycle, one recovered zero-byte response loss, normal
cleanup, dual-authority publication, and the declared 16-row joined crash
matrix. Judy still does not prove broad AWS service behavior, physical storage
failure, external AWS conformance, or a general long-running logs platform.
Every verification must state those limits explicitly.

Next: use [Scenarios](SCENARIOS.md) to author a case, [Architecture](ARCHITECTURE.md)
for implementation details, or [Testing](TESTING.md) to understand the gates.
