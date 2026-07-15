# IaC system adapters

Judy owns the local AWS-compatible endpoint. An IaC adapter drives and observes the system being
judged. Praxis is the first system under test; Terraform, OpenTofu, or another
IaC engine could later supply a separate adapter without changing AWS semantics.

An adapter is deliberately smaller than a plug-in framework. It connects public
system surfaces to versioned Judy values; it does not become a second AWS
implementation or verification engine.

## Responsibility split

| Component | Owns | Must not own |
|---|---|---|
| Judy AWS stack | AWS wire protocols, emulated state, commit boundaries, fault execution, local-boundary observations | Praxis/Terraform policy |
| IaC adapter | Configure, submit intent, observe public status/events, identify owned cleanup scope | AWS behavior or fault execution |
| Rust supervisor | Ordering, validation, durable evidence, effect authorization, worker health, final verdict | Scenario-specific correctness policy |
| Janet scenario | Reference model, invariants, completion, and declared fault proposals | I/O, persistence, or external authority |

```mermaid
flowchart LR
    D["Desired infrastructure"] --> A["IaC adapter"] --> S["System under test"]
    S -->|AWS SDK traffic| W["Judy local AWS endpoint"]
    S -->|public status and events| A
    A --> N1["Typed SUT observation"]
    W --> N2["Typed AWS observation"]
    N1 --> R["Rust supervisor"]
    N2 --> R
    R --> J["Janet scenario"]
    J -->|fault proposal| R
    R -->|authorized local emulator effect| W
```

The adapter never reports emulated AWS truth. Judy's local state and wire
boundary do that independently. Likewise, the AWS implementation never declares Praxis `Ready`;
that fact comes from the Praxis adapter through a public Praxis surface.

## Current status

Today Judy runs finite tapes and replayable identified-source artifacts through
the same Janet runner. The identified-source path proves durable cursor
authority, gaps, pressure, worker replacement, and restart, but its checked-in
source is a fixture rather than a live collector. Alpha 1 includes one bounded
Praxis adapter implemented in `judy-praxis`: it configures and drives Praxis
through public HTTP, closes a contiguous public event prefix against Praxis
`Count`, observes Ready/reconcile/delete, and contributes a separate Praxis
authority summary to the terminal proof. The scenario-to-S3 gate and durable local
S3 response-loss lifecycle are joined for that exact envelope. This proves the
declared Praxis/S3 lifecycle, not a general adapter SDK or a generic live-log
collector.

## Adapter contract

An adapter has five bounded responsibilities:

1. **Configure** the IaC system to use an isolated Judy AWS endpoint and test
   namespace.
2. **Submit** desired infrastructure through the system's public interface.
3. **Observe** durable public status/events and retain the source cursor.
4. **Normalize** those records into typed SUT observations with source identity.
5. **Clean up** owned IaC objects and report independently observable completion.

The adapter emits `NormalizedEvent`, not raw logs or internal Go/Rust objects:

| Field | Adapter obligation |
|---|---|
| source `ordinal` and `cursor` | Stable contiguous authority order plus the source's opaque resume token; these live in the identified-source envelope, not inside the event. |
| `sequence` | Stable increasing scenario-event order within accepted source ordinal order. |
| `logicalTime` | Explicit nondecreasing scenario time; Janet never reads a clock. |
| `source` | Exact adapter and public source identity, such as a Praxis event stream. |
| `subject` | Stable IaC resource or workflow identity. |
| `name` | Namespaced SUT event, such as `praxis.resource.ready`. |
| `phase` | Only a boundary the public system surface establishes. |
| `attempt` | One-based reconciliation/request attempt when authoritatively known. |
| `data` | Minimum typed facts needed by the scenario; raw records stay in evidence. |

Normalization is deterministic and versioned. A collector gap is an explicit
record and can make the verdict non-green. Absence from logs never proves that
an event did not occur.

## AWS fault boundary

The Judy scenario proposes a declared semantic AWS fault. The Rust supervisor authorizes it,
records durable intent, and asks Judy's local emulator to perform it.

```mermaid
flowchart TD
    P["Judy scenario fault proposal"] --> D{"Exact declared capability,<br/>phase, occurrence, and budget?"}
    D -->|no| F["Fail closed"]
    D -->|yes| I["Rust commits effect intent"]
    I --> W["Judy local emulator executes<br/>the bounded connection/state effect"]
    W --> O["Emulator outcome independently observed"]
    O --> E["Outcome recorded as evidence"]
```

For Alpha 1 the capability is `aws.s3.loseResponse`, selected on event
`aws.operation.committed` at phase `afterCommit`. The Praxis adapter neither
authorizes nor executes it. Replay consumes the recorded outcome and never
repeats the local emulator effect.

Judy does not expose arbitrary shell commands, general network manipulation, or
user-supplied host functions. Future faults directed at the IaC process itself
would require a separate, equally narrow supervisor capability—not an expansion
of the AWS fault executor.

## Final verdict boundary

Janet can propose `pass` from its pure model. Rust may only accept that proposal
when all required host-side facts are green:

- AWS and SUT source identities and cursors are complete;
- every normalized event was durably recorded before dispatch;
- every effect followed the declared authorization lifecycle;
- worker restart reconstructed trusted state;
- independent emulator-state and SUT observations support the completion claim;
- cleanup was independently observed.

Any gap, ambiguous effect, source-health failure, or cleanup leak remains
non-green. The IaC system, its adapter, and Judy's local AWS emulator cannot certify
their own correctness in isolation.
