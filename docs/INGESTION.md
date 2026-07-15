# Durable observation ingestion

M4.2 answers one question: after duplicates, delayed delivery, a Judy restart,
or bounded pressure, which source observations were durably acknowledged? Judy
publishes each accepted source ordinal once in authority order, even though
recovery and independent proof replay may recompute its deterministic reduction,
or records why it cannot make a complete claim.

This is source machinery, not an assertion that any particular Praxis or AWS
event source is complete. An adapter earns that claim only with a stable
identity, a cursorable replay contract, an explicit source-owned terminal
horizon, and contiguous delivery through that horizon. A reported gap is an
honest non-green result, not completeness.

## Implemented public slice

`judy run` accepts either a finite `--events` tape or one durable
`--source` artifact. Source mode is intentionally small: it reads a deterministic
JSONL fixture, but exercises the real Janet worker, decision validator, proof
recorder, SQLite source window, and atomic checkpoint/cursor transaction.

```sh
just ingestion-demo
just ingestion-matrix
```

The demo delivers ordinal 3 before ordinal 1, repeats ordinal 1 exactly, forces
a fresh Janet worker after ordinal 2, and finishes at the source-owned ordinal
3. The matrix additionally stops the Judy process after a joint acknowledgement,
and after terminal-proof publication, resumes it, compares proof identities with
an uninterrupted control, proves that an earlier cursor substitution changes the
portable proof, and proves that gaps and pressure exit nonzero.

The first JSONL record is the immutable manifest:

```json
{"kind":"source","schemaVersion":1,"instanceId":"checked-in-counter","generation":"generation-1","normalizerDigest":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","eventSource":"judy.fixture.counter","bufferItemLimit":2,"bufferByteLimit":8192,"finalOrdinal":3}
```

Every remaining record is one delivery. File position is arrival order;
`ordinal` is authority order:

```json
{"kind":"observation","ordinal":1,"cursor":"cursor-1","event":{"schemaVersion": 1,"sequence":1,"logicalTime":1,"source":"judy.fixture.counter","subject":"counter/demo","name":"counter.increment","data":{"amount":1}}}
```

`--source` requires `--ledger`. Standard input is rejected because it cannot be
reproduced after restart. `event.source` must equal the manifest's
`eventSource`; an adapter can retain a lower-level actor in typed event data.

## The small contract

One source registration binds:

- the Judy run;
- adapter kind and version;
- stable source instance and generation;
- normalizer digest;
- item and byte bounds for delayed observations.

Each delivery has a contiguous one-based ordinal, an opaque resume cursor, and
a typed normalized event. Judy canonically serializes and hashes that event
before storing it; insignificant JSONL whitespace and object-key order are not
part of the identity.
The ordinal establishes authority order; arrival order and wall time do not.

| Delivery | Judy action | Meaning |
|---|---|---|
| Next ordinal | Stage, reduce, checkpoint, then acknowledge atomically | One authoritative acknowledgement |
| Exact old ordinal and bytes | Suppress without dispatch | Harmless redelivery |
| Old ordinal with changed bytes/cursor | Fail closed | Source history changed |
| Future ordinal inside both bounds | Buffer durably | Earlier delivery may still arrive |
| Future ordinal beyond a bound | Apply backpressure and return non-green | Judy refuses unbounded memory/storage |
| Finalization with a missing ordinal | Record a gap and return non-green | Absence cannot be inferred |
| Changed source identity/generation | Reject before dispatch | Replacement is not continuation |

## One accepted observation

```mermaid
sequenceDiagram
    participant S as Cursor source
    participant I as Rust ingestion
    participant J as Janet worker
    participant D as SQLite ledger

    S->>I: delivery ordinal N + cursor + event
    I->>D: verify registration and immutable delivery
    I->>J: dispatch normalized event N
    J-->>I: typed policy decision
    I->>I: validate decision and build checkpoint
    I->>D: transaction: publish checkpoint + acknowledge N
    D-->>I: committed
    I-->>S: safe to advance source cursor
```

The final transaction is the acknowledgement boundary. A crash before its
commit exposes the old checkpoint and old source cursor. A crash after it
exposes the complete new pair. Judy never reports a cursor that outruns the
state needed to reproduce the corresponding decision.

## Delays, duplicates, and pressure

```mermaid
flowchart TD
    A["Delivery arrives"] --> I{"Identity matches?"}
    I -->|no| X["Non-green:<br/>source replacement"]
    I -->|yes| O{"Ordinal relative<br/>to acknowledged cursor"}
    O -->|older or equal| D{"Exact stored bytes?"}
    D -->|yes| S["Suppress duplicate"]
    D -->|no| M["Non-green:<br/>history mutation"]
    O -->|next| R["Reduce then atomically<br/>checkpoint + acknowledge"]
    O -->|future| B{"Inside item and<br/>byte bounds?"}
    B -->|yes| Q["Durably buffer;<br/>report open gap"]
    B -->|no| P["Backpressure;<br/>no poll advancement"]
    Q --> N{"Missing ordinal arrives?"}
    N -->|yes| R
    N -->|finalize first| G["Non-green:<br/>explicit gap"]
```

Backpressure is correctness behavior, not a performance optimization. Once the
buffer is full, a pull adapter must stop polling and a push adapter must receive
a bounded rejection. Dropping an old item to make room would silently turn
missing evidence into apparent completeness.

## Heartbeats and worker replacement

Heartbeats are bounded diagnostic health records. They may show that a
collector was recently alive, but they do not advance authority order and
cannot close a temporal obligation. Logs have the same diagnostic status.

Worker replacement restores the published checkpoint in a fresh restricted
Janet machine before Judy accepts the next source delivery. The source identity
does not change merely because the local worker process changed.

## What to inspect in a proof

A successful identified-source report currently shows:

1. each acknowledged ordinal, cursor, normalized event, and scenario decision;
2. the source identity digest, which binds the registered normalizer and bounds;
3. the final acknowledged ordinal and cursor against the explicit final ordinal;
4. the canonical source-authority digest, whose store-side derivation validates a
   chain over every accepted ordinal, cursor, and observation digest;
5. the semantic-state, replay, and proof digests;
6. the durable run state and final checkpoint;
7. duplicate, buffering, and worker-replacement counts for this invocation.

Gap and backpressure runs stop non-green before terminal proof publication; the
diagnostic explains the failed boundary. A later report extension should retain
those failed-source artifacts as durable, inspectable evidence rather than only
an execution diagnostic.

The terminal `proofId` binds a canonical source-authority digest alongside the
run, evidence, replay, and semantic-state digests. That authority digest binds
the registered source identity, the complete chained prefix of acknowledged
ordinals/cursors/observations, the final acknowledged tip, and the explicit
complete horizon. Changing an earlier opaque cursor therefore changes the proof
even when all normalized events, final cursor, and scenario state remain equal.
Invocation-local counters such as duplicates seen or workers replaced remain
useful diagnostics, but intentionally do not change the portable proof identity.

An exact invocation after terminal-proof publication is read-only with respect
to source authority: Judy revalidates the same registration and every supplied
delivery against the frozen accepted prefix, freshly replays Janet, and emits the
same authoritative proof. A changed registration, cursor, or observation fails
closed. This is what permits recovery after a process stop between durable proof
publication and terminal output without reopening the run for new evidence.

## Limits

M4.2 does not prove that an external source told the truth, that diagnostic logs
are complete, or that an adapter can reconstruct data its upstream system has
already discarded. It does not merge multiple authorities into one total order.
Local process-stop tests exercise SQLite transaction outcomes; they do not
claim survival of arbitrary hardware or filesystem failure.

`finalOrdinal` proves only cursor completeness. It is not a logical-time
watermark. This first public slice therefore rejects scenarios with temporal
claims instead of silently treating end-of-file as temporal closure. A later
bounded extension must add a source-owned final logical-time watermark and a
post-completion watermark publication rule before temporal source runs can be
green.

The checked-in source is a deterministic adapter fixture, not a live collector.
Heartbeat storage exists, while automatic idle detection and collector-driven
worker replacement remain open before Judy can claim multi-hour source
supervision. `--replace-worker-after` is a deterministic verification seam that
proves fresh-worker reconstruction at an exact acknowledged ordinal.
