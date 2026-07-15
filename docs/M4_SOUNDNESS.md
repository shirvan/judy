# M4 soundness plan

M4's purpose is not merely to keep Judy running for longer. It is to make a
long-running verdict defensible after crashes, duplicate observations, missing
data, corrupted storage, and fault ambiguity. Soundness comes before operator,
adapter, and service completeness.

## The claim

Given the same identified scenario and the same authoritative ordered evidence,
Judy must derive the same decisions, model state, claims, and verdict. If Judy
cannot establish that premise, it must return non-green rather than guess.

```mermaid
flowchart LR
    E["Authoritative<br/>evidence"] --> J["Hash-chained<br/>journal"]
    J --> R["Deterministic<br/>reduction"]
    R --> C["Claims + model<br/>digest"]
    R --> F["Authorized fault<br/>intent ledger"]
    C --> V["Verdict"]
    F --> V
    G["Gap, corruption,<br/>or ambiguity"] --> X["Non-green"]
    J --> X
```

This does not mean Judy can prove a cloud provider's hidden implementation. It
means Judy can prove what it observed and how it reduced those observations.
Once adapters exist, the record will also distinguish proposed, authorized, and
observed effects and show whether recovery preserved those semantics.

## Current status

M4.0 is implemented. A finite run records exact init, event, and finalize
dispatch/decision pairs; cross-checks evidence and replay tapes; binds scenario,
case, seed, runtime, and baseline identities; and replays through a fresh worker.
The terminal `proofId` binds both externally capturable heads and complete
semantic-state digest. A three-second per-request deadline kills and reaps
nonterminating Janet evaluation.

The optional SQLite path publishes paired tapes plus complete semantic state
after each acknowledged finite-run reduction and reconstructs them through a
fresh worker. M4.1 is complete for its declared local failure model: C01-C14,
authenticated fallback selection, P01-P04 terminal-proof publication, durable
PASS/FAIL, and control/recovery equality are executable through
`just recovery-matrix`. M4.2 durable identified-source ingestion and M4.4
bounded temporal evaluation are complete for their declared local contracts.
The durable S3 Provision companion is joined to one exact checked-in Judy fault
declaration evaluated in Janet. Judy validates matcher occurrence, publishes the scenario decision
before authorization, binds the durable AWS effect intent back into scenario
evidence, and records a zero-byte outcome only after the connection task
observes Hyper's intentional close. M4.3 joins that path to a strict public
Praxis adapter, an authenticated orchestration ledger, normal cleanup, and a
terminal proof binding complete AWS and Praxis authority summaries. The
[Alpha crash matrix](ALPHA_CRASH_MATRIX.md) exercises 16 live process-stop
boundaries and requires recovered PASS or typed no-repeat non-green. M4 is
complete for this declared local failure model. Memory exhaustion, arbitrary
signal timing, and physical storage failure remain explicitly outside it.

## Threat boundary

The hash chain detects corruption or substitution only relative to a trusted
head retained outside the tape being checked. A self-contained, unkeyed tape can
be rewritten and rehashed by an attacker who controls all storage. M4.0 must
therefore emit a compact proof summary whose heads can be captured by the caller.
Authenticating that summary with signing, transparency storage, or an external
witness is a later deployment concern; Judy must not call an unanchored chain
cryptographically authentic.

## Trusted and independently checked

| Layer | Primary mechanism | Independent check |
|---|---|---|
| Scenario policy | Restricted Janet reduction | Rust validates every declaration and proposal |
| Record integrity | Hash-chained evidence/replay | Corruption, ordering, and truncation probes |
| Determinism | Exact dispatch/decision replay | Fresh worker must reproduce every decision |
| Recovery | Checkpoint plus tape tail | Compare with uninterrupted execution |
| Ingestion | Durable cursor and source identity | Generated duplicate/gap/restart streams |
| Temporal logic | Bounded incremental evaluator | Small reference interpreter |
| Fault execution | Journaled capability state machine | Crash-point and ambiguity matrix |
| Final verdict | Rust fail-closed gate | Mutant decisions and incomplete claims |

No component is allowed to certify itself solely by repeating its own code path.
For example, serializing and deserializing a checkpoint proves round-tripping;
it does not prove that recovery is equivalent to uninterrupted execution.

## The recovery invariant

For any accepted evidence sequence `E = prefix ++ tail`:

```text
reduce(fresh, E)
  ==
reduce(restore(checkpoint(reduce(fresh, prefix))), tail)
```

Equality covers more than the verdict:

- reference-model digest;
- every invariant and completion state;
- fault occurrence counters and budgets;
- effect intent/outcome ledger;
- evidence and replay heads;
- scenario, runtime, policy, schema, and source identities.

If any value differs, recovery failed even when both executions happen to say
`pass`.

```mermaid
flowchart TB
    E["Same evidence E"] --> A["Uninterrupted run"]
    E --> P["Prefix"]
    P --> CP["Checkpoint"]
    CP --> NW["Fresh worker restore"]
    T["Tail"] --> NW
    A --> DA["Complete state digest"]
    NW --> DB["Complete state digest"]
    DA --> EQ{"exactly equal?"}
    DB --> EQ
    EQ -->|yes| OK["recovery proof passes"]
    EQ -->|no| FAIL["non-green + counterexample"]
```

## Records and ordering

M4 uses separate concepts so derived policy cannot overwrite observed fact:

| Record | Meaning | May replay execute it? |
|---|---|---|
| Observation | Normalized fact from an identified source | Yes, as Janet input |
| Decision | Exact Janet response to a dispatch | Recomputed and compared |
| Effect intent | Rust-authorized request to change behavior | No |
| Effect outcome | Observed success, failure, or ambiguity | Yes, as evidence |
| Checkpoint | Optimization bound to a precise record head | Restore only after validation |

Sequence is semantic. Wall-clock arrival time is diagnostic. A source cursor may
establish authority ordering; if it skips or changes identity, Judy records a gap
and cannot make claims that require the missing interval.

## Effect state machine

Long-running fault injection is where replay can accidentally repeat a real
side effect. Effects therefore need an explicit Rust-owned lifecycle.

```mermaid
stateDiagram-v2
    [*] --> Proposed
    Proposed --> Rejected: declaration or budget mismatch
    Proposed --> Authorized: exact capability match
    Authorized --> IntentRecorded: durable append
    IntentRecorded --> Applied: adapter proves outcome
    IntentRecorded --> Ambiguous: crash or lost response
    Applied --> OutcomeRecorded
    Ambiguous --> Reconciled: independent inspection
    Reconciled --> OutcomeRecorded
    Ambiguous --> NonGreen: cannot disambiguate
    OutcomeRecorded --> [*]
    Rejected --> [*]
```

Replay consumes the recorded intent and outcome. It never calls the adapter.
After a crash at `IntentRecorded`, recovery must inspect the target system before
deciding whether the effect is safe to retry.

## Required adversarial tests

### Record integrity

- flip a payload byte while retaining the published head;
- replace a dispatch while retaining its position;
- replace a decision with another schema-valid decision;
- delete, duplicate, reorder, or splice records;
- truncate at every record boundary and within a final record;
- pair a checkpoint with the wrong scenario, runtime, source, or tape head.

Every case must be detected before new evidence is accepted when the expected
head or trusted checkpoint is available. A wholly replaced, self-consistent tape
without an external anchor is outside this integrity claim.

### Determinism and isolation

- replay each recorded dispatch through a newly booted worker;
- perturb map insertion order while retaining semantic equality;
- run equal cases before and after unrelated cases in one worker;
- crash during Janet evaluation, then replace the worker;
- run an intentional infinite loop and prove the supervisor deadline kills and
  reaps the worker;
- feed malformed, oversized, and unknown-field messages;
- deliberately mutate a decision in a test-only verifier.

The fresh worker comparison is exact at the typed contract, not a comparison of
only the final `pass` field.

### Checkpoint and crash matrix

The concrete durable states, named crash rows, recovery algorithm, proof
publication boundary, and implementation gaps are maintained in
[M4.1 crash-consistent recovery](M4_1_RECOVERY.md). This section defines the
cross-milestone minimum; the focused document is the M4.1 executable plan.

Inject a process stop immediately before and after:

1. observation append;
2. decision append;
3. checkpoint data write;
4. checkpoint publication;
5. effect intent append;
6. adapter invocation;
7. effect outcome append;
8. source cursor acknowledgement.

For each point, restart from durable state and compare the full state digest with
an uninterrupted control run. An ambiguous local emulator effect may end non-green;
it must never be silently repeated.

### Ingestion

Generate streams containing duplicates, late delivery, legal equal logical
times, regressing times, cursor gaps, source replacement, bursts beyond buffer
limits, and long idle periods. The expected result is either one authoritative
accepted reduction per ordinal in authority order or an explicit bounded
failure. Evaluation may be recomputed after a crash before acknowledgement;
the checkpoint-and-cursor transaction decides which reduction is authoritative.

### Temporal logic

Test empty traces, equal timestamps, deadline boundaries, unresolved obligations
at finalization, repeated matches, and very long traces. Compare the incremental
implementation with a deliberately small and obvious reference evaluator.

## M4 gate order

| Gate | Implementation result | Required proof before continuing |
|---|---|---|
| M4.0 — complete | Generic run journal and fresh-worker replay | Corruption, identity, deadline, and decision-divergence suite |
| M4.1 — complete | Checkpoint restore, authenticated fallback, and terminal proof publication | C01-C14/P01-P04 uninterrupted/recovered equivalence matrix |
| M4.2 — complete | Cursorable identified source, bounded queue, and joint checkpoint/cursor authority | Public duplicate/gap/pressure/restart/proof-binding matrix |
| M4.3 — complete | Durable S3 companion, exact Judy-selected fault, strict Praxis adapter, normal cleanup, and dual-authority proof | 14-row AWS component matrix plus 16-row joined capability/ambiguity/cleanup matrix |
| Alpha 1 — complete | One human-reviewable S3/Praxis vertical proof | `just alpha1` clean/fault acceptance and `just alpha-crash-matrix` |
| M4.4 — complete | Four bounded temporal operators with explicit watermark closure | Reference-interpreter differential, boundary, and durable inconclusive suite |

Breadth work is explicitly deferred. M4.0 does not need temporal operators;
M4.1 does not need AWS; M4.2 does not need every log source; M4.3 needs one
representative S3/Praxis slice, not every AWS service or IaC system.

## What Judy verifies about itself

Judy cannot eliminate its trusted computing base, but it can make failures hard
to hide:

- Rust and Janet schema fixtures must agree in both directions.
- A fresh process verifies replay rather than trusting live VM memory.
- Persistence tests use raw corruption, not only public constructors.
- Property tests generate sequences humans are unlikely to enumerate.
- Reference evaluators prioritize obviousness over performance.
- Process tests assert exit status, stdout protocol, stderr diagnostics, and
  behavior after forced termination.
- CI runs format, lint, unit, process, documentation, and dependency-policy
  gates from the standalone Judy repository.

Where practical, tests should introduce a controlled mutant and demonstrate
that the verifier rejects it. A test that has never been seen to fail for the
targeted defect is weaker evidence than one with a known counterexample.

## Exit from M4

M4 is complete when a finite or long-running case can be interrupted at any
declared persistence boundary, restored on a fresh worker, and shown equivalent
to uninterrupted execution—or can explain exactly why equivalence is
unknowable and return non-green. Only then should Judy advertise broad adapter
or service coverage.
