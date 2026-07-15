# Janet Images and Recovery

Checked-in Janet source is Judy's canonical verifier definition. Today, Judy
boots it once, verifies it, and keeps an immutable in-memory baseline used to
start clean cases quickly.

```mermaid
flowchart LR
    S["Embedded Janet source"] --> E["Restricted environment"]
    E --> C["Semantic self-check"]
    C --> B["Immutable in-memory baseline"]
    B -->|restore| C1["Case A"]
    B -->|restore| C2["Case B"]
    C1 -->|reset/discard| B
    C2 -->|reset/discard| B
```

The baseline is an optimization and isolation mechanism, not evidence about an
external system.

## Current guarantees

| Capability | Status | Guarantee |
|---|---|---|
| Fresh source boot | Implemented | Embedded sources load only into the restricted Janet environment. |
| Semantic self-check | Implemented | Boot fails if the expected Judy runtime functions are absent or invalid. |
| Runtime identity | Implemented | Source, restriction policy, codec, platform ABI, and image format contribute to identity. |
| Baseline snapshot | Implemented | A verified opaque image is captured in memory after boot. |
| Per-case restore | Implemented | `start_case` restores the immutable baseline before installing case-local state. |
| Error reset | Implemented | Dispatch failure resets the VM and deactivates the case. |
| On-disk prebuilt image | Planned | No persistent image cache is trusted today. |
| Durable finite-case checkpoint | Implemented | `judy run --ledger PATH` saves the event/decision records and complete typed scenario state after every accepted decision. |
| In-memory proof tape and replay | Implemented | The standalone runner makes decisions tamper-evident and verifies exact replay through a fresh worker. |
| Durable finite-tape reconstruction | Implemented | A fresh worker repeats the saved decisions, compares complete state, validates the already consumed event prefix, and consumes the remaining events. |
| Durable identified-source cursor | Implemented | Source identity, ordinal/cursor authority, exact duplicate suppression, bounded future buffering, gaps, pressure, and joint checkpoint acknowledgement are exercised through the public runner. |
| Live collector supervision | Planned | The checked-in source is replayable input; automatic idle detection and collector lifecycle are not yet claimed. |

Images contain pure Janet state only. They must never contain credentials,
sockets, file handles, processes, timers, host pointers, or claims that a local
emulator effect succeeded.

## Why source remains authoritative

A prebuilt image can become stale, platform-dependent, or incompatible with a
changed restriction policy. When persistent caches are added, an image will be
accepted only when all of these identities match:

- Judy and Janet runtime format;
- target OS, architecture, pointer width, and endianness;
- exact embedded-source digest;
- restricted-binding policy digest;
- value-codec and host ABI identity;
- scenario/model projection identities where applicable.

Fresh-source boot will remain available as the reference path and parity oracle.

## Finite-run recovery now

Recovery deliberately does not persist or trust an active Janet image. The
durable unit is a composite of paired proof tapes and complete versioned
`ScenarioState`. State is an equality oracle; a fresh worker reconstructs it
from the acknowledged dispatch prefix before accepting more input.

```mermaid
sequenceDiagram
    participant A as Adapter/source
    participant H as Rust supervisor
    participant J as Janet case
    participant D as Durable store
    A->>H: finite normalized event
    H->>J: ordered scenario.event
    J-->>H: proposed decision
    H->>H: validate decision + paired tapes
    H->>J: request typed semantic state
    J-->>H: model + cursors + counters + failures
    H->>D: stage and publish one composite
    D-->>H: acknowledged publication
```

Finite-tape recovery does:

1. validate runtime, source, policy, codec, and checkpoint identities;
2. verify the evidence hash chain through the paired cursor;
3. boot a fresh Janet worker and replay every acknowledged dispatch;
4. compare exact decisions and complete typed semantic state;
5. require the finite source to reproduce its acknowledged prefix; and
6. consume the remaining tail without executing fault proposals during replay.

If any identity, cursor, hash, decision, state field, or source-prefix value
disagrees, recovery fails closed. The current store schema can select and report
a fully validated ancestor through authenticated parent links, but deliberately
does not rewind the publication pointer without a future audited repair
operation.

Identified-source recovery adds a stronger publication boundary: Judy stores
the accepted observation, Janet state, proof heads, ordinal, and opaque source
cursor together. Recovery can recompute an unacknowledged reduction, but only a
committed checkpoint/cursor pair is authoritative. M4.3 adds the durable S3
effect records and joins the selected scenario checkpoint, AWS authority, and
Praxis authority in Alpha's terminal proof. Its separate 14-row AWS and 16-row
joined process matrices cover the declared effect/orchestration boundaries.
