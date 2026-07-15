# Roadmap

Judy advances through proof gates, not feature counts. A milestone is complete
only when its claimed behavior has an independent negative test. Adding more
operators, adapters, or services cannot compensate for an untrusted replay or
recovery path.

The roadmap serves the [JIT AWS product boundary](JIT_AWS.md). Service breadth
is valuable only when it improves IaC verification; it is not a path toward a
persistent local AWS development platform.

```mermaid
flowchart LR
    M1["M1<br/>isolated machine"] --> M2["M2<br/>generic specification"]
    M2 --> M3["M3<br/>standalone verdict"]
    M3 --> M40["M4.0<br/>trustworthy record"]
    M40 --> M41["M4.1<br/>recovery equivalence"]
    M41 --> M42["M4.2 complete<br/>durable ingestion"]
    M42 --> M43["M4.3 complete<br/>AWS + SUT slice"]
    M42 --> M44["M4.4 complete<br/>temporal claims"]
    M43 --> A1["Alpha 1 complete<br/>usable vertical proof"]
    M44 --> A1
    A1 --> M5["M5<br/>service portfolio"]
```

## M1 — isolated execution substrate (complete)

- Restricted Janet boot and fixed entry points.
- In-memory baseline image and reset.
- Long-lived, replaceable worker process.
- Typed, bounded worker protocol.
- Runtime, source, and policy identities.

Exit proof: restricted-language capability probes fail; resets erase case state; crashes do not
silently reuse poisoned state; malformed protocol messages fail closed.

## M2 — generic specification machine (complete)

- Provider-neutral scenario schema.
- Janet-owned model transitions, invariants, completion, and fault rules.
- Rust-owned schema validation, budgets, ordering, and effect authorization.
- Transactional Janet event evaluation.

Exit proof: invalid declarations and invented decisions are rejected; failed
events roll back all mutable state; equal inputs produce equal decisions.

## M3 — standalone end-to-end verification (complete)

- One public scenario path: `judy run`.
- Ordered JSONL input, compact terminal output, deterministic `-o json`, and a
  self-contained deterministic HTML review artifact.
- General scenario runnable by hand without Praxis, AWS, Docker, or Restate.
- Non-green or incomplete claims produce a nonzero process result.
- Provider-neutral evidence, replay, and checkpoint primitives exist in Rust.

Exit proof: the checked-in counter case passes from both CLI and process tests;
negative tapes fail for the expected reason; the removed provider prototype is
not accepted as a second public API.

M3 proves a finite standalone run. It does **not** yet prove that its transcript
can survive corruption, restart, or a long-running observation source. Those are
M4 claims.

## M4 — long-running correctness

M4.0 through M4.2 form the ordered durable substrate. M4.3 then joins AWS and a
system under test, while M4.4 adds bounded temporal policy on the same substrate;
both branches are complete for Alpha's declared local envelope. M5 now extends
that proven harness to representative services without broadening Alpha's S3
claim retroactively.

### M4.0 — trustworthy run record (complete)

- Journal every validated dispatch and exact scenario decision.
- Bind evidence, replay, checkpoint, scenario, runtime, and policy identities.
- Detect record deletion, insertion, reordering, substitution, and truncation
  relative to a separately retained proof head.
- Replay the record through a fresh worker and require the same decisions.
- Bound each worker request and kill/reap an unresponsive Janet process.

Exit proof: adversarial corruption and decision-divergence tests fail closed;
fresh-worker replay of the example case is exact; an intentional infinite loop
is terminated within the declared supervisor bound without leaking a worker.

### M4.1 — checkpoint and recovery equivalence (complete)

- Checkpoint only at an acknowledged tape cursor.
- Restore into a fresh worker and replay the tail without repeating local
  emulator effects.
- Prove uninterrupted execution equals crash-and-restore execution.
- Define crash points around journal append, checkpoint write, and effect intent.

Exit proof: a crash matrix exercises every named persistence boundary and compares the
terminal model digest, claims, effect ledger, and verdict.

Exit evidence: the [M4.1 recovery matrix](RECOVERY_MATRIX.md) covers C01-C14,
P01-P04, authenticated fallback selection, durable PASS/FAIL terminal proofs,
and uninterrupted/recovered transcript equality. External signal timing,
physical storage failure, long-running cursors, and executed effects remain
outside this finite local milestone.

### M4.2 — durable bounded ingestion (complete for the declared source contract)

- Cursorable sources with explicit source identity.
- Duplicate suppression, gap detection, bounded buffering, and backpressure.
- Diagnostic heartbeat records and deterministic fresh-worker replacement.
- Diagnostic logs are labeled as non-authoritative and carry collection gaps.

Exit proof: generated streams with duplicates, delays, gaps, restarts, and
pressure either publish one authoritative accepted reduction per ordinal in
authority order or end non-green. An unacknowledged reduction may be recomputed
after process loss; it does not become a second accepted state transition.

Exit evidence: `just ingestion-matrix` exercises the public Janet runner and
SQLite store, including out-of-order delivery, exact duplicate suppression,
cursor-prefix proof binding, gaps, bounded pressure, worker replacement, and
process stops around joint acknowledgement and terminal publication. The
checked-in adapter is a replayable source fixture; automatic live-collector
supervision is explicitly outside this completed bounded contract.

### M4.3 — AWS emulation, SUT adapters, and fault execution (complete)

- Structured system, provider, and orchestration observations.
- Narrow semantic fault capabilities with journaled intent and outcome.
- Idempotent cleanup and independent post-condition inspection.
- Local model and public SUT observations share one terminal proof boundary.

Exit proof: adapter contract suites prove normalization, authorization,
ambiguity handling, cleanup, and evidence gaps before any service is advertised.

Component evidence: `just aws-reference` runs the durable local S3
Provision companion over loopback HTTP and `SQLite`. `just aws-janet-fault`
adds restricted scenario selection evaluated in Janet, independent Rust matcher/occurrence validation,
durable cross-ledger effect-intent binding, a transport-observed zero-byte close,
retry, inspection, and cleanup. `just alpha1` adds the strict Praxis adapter,
normal lifecycle cleanup, complete AWS/Praxis authority audit, and portable
proof. `just alpha-crash-matrix` covers 16 joined process boundaries, including
typed intent/ambiguity and proof-publication recovery. Infrastructure topology
rendering and external-AWS calibration remain later presentation/conformance
tracks; they are not silently included in this local M4.3 claim.

See [M4 soundness plan](M4_SOUNDNESS.md) for the failure model and test matrix.

### M4.4 — temporal claims (complete for the bounded operator contract)

- Logical-time `eventually`, `precedes`, `always`, and `quiescent` obligations.
- Explicit horizons, unresolved-at-end behavior, and bounded retained state.
- Counterexample traces that identify the smallest useful failing interval.

Exit proof: a small reference interpreter and property tests agree with the
optimized evaluator across generated traces and boundary cases.

Exit evidence: `just temporal-matrix` exercises all four operators, explicit
watermark closure, open-horizon `INCONCLUSIVE`, durable restart, and comparison
with the independent Rust batch oracle. Source-file EOF and `finalOrdinal` are
not treated as logical-time closure.

## Alpha 1 release gate (complete)

Alpha 1 is the first narrow product release across these milestones, not a new
parallel architecture. It requires:

- M4.1 durable restore equivalence;
- the completed M4.2 source substrate plus a narrow live Praxis collector and
  long-running supervision;
- one M4.3 AWS/SUT integration and journaled effect lifecycle;
- the minimum S3 `CreateBucket` protocol and state slice;
- human-first output, cleanup, proof export, and the Alpha 1 crash matrix.

`just alpha1` runs the clean and faulted acceptance cases;
`just alpha-crash-matrix` runs the joined recovery gate. The exact claim and
deferrals are in [Alpha 1](ALPHA1.md).

## M5 — representative AWS service portfolio

Alpha 1's shared machinery is now sound enough to begin this gate:

- S3 as the first REST-XML correctness slice.
- IAM and EC2 networking as the highest-value Query slices.
- DynamoDB as a JSON asynchronous-lifecycle slice.
- Praxis engine reconciliation, drift, and recovery scenarios over those drivers.

Service count is not a milestone. The target is strong engine evidence from a
small, representative set of protocols and lifecycle shapes. Moto may remain a
comparator or non-verifying fallback, but it is not an AWS authority and cannot
raise the assurance of a Judy verdict.

## AWS conformance track

This track supports Judy's AWS implementation; it is not an alternative
verification engine.

1. Pin and checksum public AWS Smithy models and required notices.
2. Generate operation, shape, member, trait, and protocol surface locks.
3. Generate protocol vectors and parser/renderer parity tests.
4. Own an exact AWS SDK oracle for differential projection tests.
5. Use separately invoked external calibration to compare selected S3, IAM, and
   networking behavior with bounded AWS-account observations.
6. Bind every authority identity into Judy evidence and verdicts.

The authority policy is defined in [AWS model authority](AWS_MODEL_AUTHORITY.md).
