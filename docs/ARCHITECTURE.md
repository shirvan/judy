# Architecture reference

Read the [overview](OVERVIEW.md) first. This document records the deeper
invariants maintainers must preserve while the generic runner grows into a
long-running verification engine.

## Ownership rule

Judy separates pure verification policy from effectful mechanism.

```mermaid
flowchart LR
    E["Evidence"] --> R["Rust validation"] --> J["Janet policy"]
    J --> P["Proposed decisions"] --> R
    R --> T["Human or JSON result"]
```

Janet owns scenario-specific model state, transitions, predicates, sticky
invariants, completion obligations, and fault selection. Rust owns untrusted
input decoding, ordering, resource bounds, worker health, persistence, effect
authorization, cleanup, and the final verdict. Protocol parsing belongs in Rust
components; raw HTTP, XML, logs, and provider objects should not enter Janet.

## Process and VM boundary

The `judy run` supervisor starts the same executable in its hidden worker mode.
The worker owns one single-threaded Janet VM and accepts versioned JSONL commands
over standard input/output. The supervisor invokes only fixed entry points; a
scenario cannot select an arbitrary Janet function.

At boot, `judy-vm` loads checked-in Janet modules in a fixed order, restricts the
available bindings, computes source and policy identities, performs a semantic
self-check, and captures an in-memory baseline image. Starting a case restores
that baseline before installing the case identity and explicit seed. Evaluation
failures poison the active state; callers reset or replace the machine.

The runtime currently transports bounded JSON-compatible values. Schema types
use unknown-field rejection so accidental contract expansion fails closed.

## Scenario transaction

For each accepted event:

1. Rust checks input shape, sequence, logical time, and tape budgets.
2. Janet snapshots all mutable scenario state.
3. Matching transitions apply their declared model actions.
4. Invariants and completion state are recomputed.
5. Matching fault rules propose bounded effects.
6. Janet returns its model changes, assertions, obligations, and verdict.
7. On evaluation failure, Janet restores the complete pre-event state.
8. Rust checks the proposal against the original validated declaration.

The Rust check is intentionally redundant. A bug or compromised scenario cannot
invent a fault ID, change its effect, exceed budgets, hide a declared claim, or
turn a non-green claim into a passing process result.

## Ordering and determinism

Semantic ordering is explicit:

- `sequence` must strictly increase;
- `logicalTime` may stay equal or increase, but never regress;
- case identity and seed are caller supplied;
- Janet receives no ambient clock or randomness;
- maps and output records use deterministic serialization;
- identical inputs and runtime identity must produce identical stdout.

Wall time is suitable only for supervisor deadlines and observation metadata.
It must never silently determine the reference-model result. Replay supplies
recorded observations rather than repeating local emulator effects.

## Effects

An effect is a request, not authority. In the standalone runner a proposal is
validated and printed, but never executed. The durable S3 companion already
implements a local response-loss intent/attempt/outcome lifecycle. The explicit
AWS fault command lets a checked-in Janet scenario select the occurrence, then
keeps validation, authorization, journaling, and transport action in Rust. It
is now joined to Praxis for the exact Alpha S3 lifecycle. That path:

1. declare supported effect kinds and semantic phases;
2. correlate an observation with an exact system operation;
3. ask Rust to validate the proposed effect and occurrence budget;
4. journal intent before changing local emulator behavior;
5. execute once, then record outcome or ambiguity;
6. guarantee bounded cleanup or return a non-green result.

Janet must never receive a generic shell, network, provider, or filesystem
effect. Adapter capabilities should be narrow values such as losing one response
after a provider commit.

## Evidence, checkpoint, and replay seam

`judy-core` contains provider-neutral append-only evidence hashing, checkpoints,
replay hashes, and proof identities. The finite generic runner records every
dispatch/decision pair and verifies it through a fresh worker. It retains the
scenario decision as derived evidence while keeping the original normalized
observation authoritative. With a finite `--events` tape, `judy-store`
publishes each proof/state checkpoint through a parent-checked SQLite pointer.
A fresh worker reproduces that prefix and complete semantic state before the
runner accepts its tail. The completed finite transaction, fallback, process,
and terminal-proof boundaries are listed in the
[M4.1 recovery matrix](RECOVERY_MATRIX.md).

With `--source`, the implemented M4.2 path additionally binds source identity,
ordinal, opaque cursor, and every acknowledged normalized observation. It
durably buffers bounded future ordinals and publishes the Janet checkpoint and
source acknowledgement in one transaction. Exact duplicates are suppressed;
gaps, history mutation, source replacement, and pressure fail non-green. A
reduction can be recomputed after a crash before acknowledgement, but only one
jointly published reduction is authoritative for each ordinal.

```mermaid
flowchart LR
    O["Normalized observation"] --> T["Append-only evidence tape"]
    T --> J["Janet reduction"] --> D["Derived decision"]
    D --> T
    T --> C["Checkpoint<br/>model + cursor + identity"]
    C --> X["Restore"] --> TAIL["Replay tape tail"] --> J
```

A checkpoint is valid only when paired with the exact tape cursor, runtime and
scenario identities, schema versions, and model digest. Restoring must replay
the tail and reach the same state before new evidence is accepted. External
effects are not replayed.

## Long-running workers

The process and image design permits a worker to remain alive. The public runner
now proves durable source cursors, bounded backpressure, explicit gaps, atomic
checkpoint acknowledgement, and deterministic fresh-worker replacement from a
replayable source artifact. Heartbeats are stored as diagnostics and cannot
advance authority or close time.

The checked-in generic source remains a deterministic adapter fixture. Alpha
adds a bounded public Praxis source: it polls lifecycle state, closes one
contiguous event prefix against Praxis `Count`, and can reconstruct that prefix
after restart. Automatic log collection, idle detection, and multi-hour
collector supervision remain later work; Alpha does not claim them.

Push notifications can wake ingestion, but cursorable durable streams are the
authority. Logs are diagnostic evidence: missing logs cannot prove that an event
did not happen, and every log source must report collection gaps.

## AWS and SUT boundaries

These are separate components:

- Judy's AWS stack owns AWS HTTP/XML/JSON, modeled operations, state transitions,
  commit phases, semantic AWS faults, and independent AWS observations.
- A SUT adapter configures and drives Praxis or another IaC system through public
  interfaces, normalizes its public status/events, and reports cleanup.

Praxis remains an adapter rather than a Judy dependency. It neither implements
AWS behavior nor executes AWS faults. The AWS stack starts with the
[AWS component layers](AWS_STACK.md) and follows the detailed
[model authority](AWS_MODEL_AUTHORITY.md) policy. Each authority source makes a
different claim; none may be silently substituted for another.

## Current seams

The provider-specific scenario prototype and its public commands have been
removed. There is one programmable policy path, one first-class AWS stack, and
one implemented thin Praxis adapter. Greenfield development must now:

- preserve the completed M4 and Alpha matrices while entering M5;
- translate AWS and SUT activity into separately identified normalized events;
- reuse the exact scenario-to-effect gate instead of adding service-specific fault authority;
- keep HTTP/XML decoding and authorized effects in Rust;
- keep scenario-specific AWS recovery policy in composable Janet scenarios;
- reject any new parallel scenario engine or provider-specific proof abstraction.

## Review checklist

A change preserves the architecture only if it answers yes to these questions:

- Is scenario policy pure, deterministic, bounded, and Janet-owned?
- Is effectful or untrusted work isolated and Rust-owned?
- Can Rust validate every Judy scenario proposal against prior declarations?
- Are original observations retained separately from derived decisions?
- Can replay avoid re-executing local emulator effects?
- Are AWS authority, SUT adapter, cleanup, and proof limits explicit?
- Does the change extend the one scenario/proof path instead of creating another engine?
