# M4.1 crash-consistent recovery

M4.1 answers one narrow question:

> If Judy stops at any declared persistence boundary, can a fresh process use
> only durable records to reach exactly the state an uninterrupted run reached?

The answer must be either **yes, with exact equality**, or **non-green with the
first boundary Judy cannot prove**. A passing final verdict by itself is not a
recovery proof.

This document describes the completed finite-run M4.1 recovery milestone and is
the executable design companion to the broader [M4 soundness plan](M4_SOUNDNESS.md).
M4.2 subsequently added the identified source cursor, and M4.3 added executed
effects inside Judy's local AWS emulator. Those later boundaries remain
specified here so their ordering cannot be improvised.

## Implemented scope

`judy run --ledger PATH` now:

- publishes a composite checkpoint after initialization, every accepted event,
  and finalization;
- reconstructs a published resumable or terminal prefix in a fresh worker;
- revalidates every decision, including Rust-owned cumulative fault and effect
  budgets;
- compares complete typed semantic state and its digest;
- requires a finite supplied event tape to reproduce the acknowledged prefix
  exactly before presenting it or consuming the tail;
- compares the complete terminal state again during independent fresh replay;
- derives the proof ID from both tape heads and the state digest;
- atomically publishes a terminal proof before emitting a terminal result;
- authenticates parent lineage and selects a fully validated safe ancestor when
  a corrupt publication permits fallback, without silently rewinding authority;
  and
- regenerates the full human or JSON history after recovery.

The store has transaction, stale-writer, corruption, metadata, and rollback
tests. Public integration tests cross store/VM boundaries, and a CLI process
test exits without unwinding after a published prefix, resumes in a new process,
and reaches the same proof/state identities as an uninterrupted control.
The concise executable coverage map is [Recovery matrix](RECOVERY_MATRIX.md).

## The recovery unit

Judy stores an immutable composite checkpoint containing a validated
`RunCheckpoint`, complete `ScenarioState`, and a domain-separated state
digest. The registered run retains the typed scenario and explicit case, seed,
runtime, and baseline identities needed to validate all three parts. Publishing
changes one authoritative pointer from the previous checkpoint to the new
checkpoint. Staging and publication are separate transactions so incomplete
data never becomes the restore target.

```mermaid
flowchart LR
    A["Acknowledged checkpoint A"] --> S["Stage immutable checkpoint B"]
    S --> O["Orphan B<br/>safe if Judy crashes"]
    S --> P{"CAS publication pointer<br/>A to B"}
    P -->|commit| B["Acknowledged checkpoint B"]
    P -->|rollback or crash| A
```

The publication pointer is the commit point. An immutable row that is present
but not published is an orphan cache entry, not accepted run history.

### Failure model

The executable M4.1 claim covers a Judy or worker process stopping at a named
boundary and SQLite recovery after reopening the same local filesystem. It also
requires disk-full and I/O errors to fail without publishing a partial result.

`PRAGMA synchronous=FULL`, WAL, transactions, and foreign keys are required
configuration, but a process-kill test does not prove behavior through sudden
power loss, a kernel/filesystem defect, dishonest storage hardware, or a network
filesystem. Those environments need their own destructive durability harness
before Judy advertises that stronger claim.

The paired tapes are one durable value, not two independently published files:

```mermaid
flowchart TB
    X["Validated exchange"] --> E["Evidence view"]
    X --> R["Replay view"]
    X --> S["Complete typed scenario state"]
    E --> C["RunCheckpoint cross-check"]
    R --> C
    C --> D["One composite payload + duplicated metadata"]
    S --> D
    D --> P["One publication pointer"]
```

The in-memory recorder builds event evidence, decision evidence, optional
verdict evidence, and the replay pair on private clones and commits both views
only after every append succeeds. A regression forces a late replay-budget
failure and proves the prior paired checkpoint remains byte-for-byte unchanged.
The durable seam independently accepts only a completed `RunCheckpoint`,
cross-checks both views, validates complete scenario state against the
registered run, and persists them in one transaction. It never publishes the
evidence head, replay head, or expected recovery state separately.

## One accepted reduction

For a durable run, “accepted” means more than Janet returned a valid decision.
The complete tapes and resulting semantic state must be published first:

```mermaid
flowchart LR
    O["Read supplied observation"] --> J["Janet evaluates"]
    J --> V["Rust validates decision"]
    V --> T["Build private paired tapes"]
    T --> S["Read complete typed state"]
    S --> D["Stage + publish composite"]
    D --> H["Present to human"]
    D --> A["Acknowledge source later in M4.2"]
```

If validation, tape construction, state inspection, staging, or publication
fails after Janet advanced, the live worker and private candidate tapes are
unacknowledged. The supervisor must discard them and reconstruct from the last
published checkpoint before retrying the observation. Continuing on the
advanced heap would make later decisions depend on state the ledger denies.

If presentation fails after publication, the opposite rule applies: the
checkpoint remains authoritative. Restart skips its acknowledged prefix and may
regenerate output. A report write or broken stdout cannot roll durable scenario
history backward.

## What is authoritative

| Data | Recovery role | Authority rule |
|---|---|---|
| Published checkpoint pointer | Selects the acknowledged restore point | Exactly one per run; compare-and-swap prevents stale publication |
| Authenticated parent lineage | Permits bounded safe-ancestor selection after candidate corruption | Every edge binds run, parent, and child ID; invalid edge, cycle, or exhaustion is non-green |
| Immutable composite checkpoint | Carries paired tapes plus complete expected scenario state | Payload/state digests, duplicated metadata, both tape chains, cross-tape facts, and typed state must validate before use |
| Replay dispatches | Reconstruct Janet state in a fresh worker | Re-evaluate in order; never invoke an external adapter |
| Typed `ScenarioState` | Complete recovery comparison value | Compare every field and its host digest, not only model or verdict |
| Immutable terminal proof | Records that checkpoint verification crossed the terminal commit boundary | Bind current checkpoint, both tape positions, state, proof ID, replay marker, and typed host outcome; freeze later checkpoint publication |
| Janet heap or image | Performance cache only | Never trusted after a process failure |
| Human output and logs | Presentation and diagnostics | Regenerate from accepted records; never use as restore input |

A checkpoint is an optimization and acknowledgement boundary. The ordered
records remain the source from which a fresh restricted machine is rebuilt.
SQLite protects local transaction atomicity; the hash chains and duplicated
metadata protect Judy's semantic invariants. Neither mechanism authenticates a
database against an attacker who can replace the database and every external
anchor.

## Recovery algorithm

```mermaid
sequenceDiagram
    participant H as Fresh Rust host
    participant L as Durable ledger
    participant J as Fresh Janet worker

    H->>L: Load published checkpoint for run
    L-->>H: Tapes, expected state, position, identities
    H->>H: Verify payload/state digests, metadata, tapes, typed state
    H->>J: Boot fixed Janet sources and verify runtime identity
    H->>J: Start exact case and seed
    loop acknowledged replay records
        H->>J: Dispatch recorded typed input
        J-->>H: Recomputed typed decision
        H->>H: Require exact decision equality
    end
    H->>J: Read complete ScenarioState
    J-->>H: Model, cursors, counters, failures, finalized state
    H->>H: Compare typed state and digest with published expectation
    H->>H: Compare finite source with acknowledged prefix
    H->>H: Only now present prefix and accept tail evidence
```

The recovery implementation must follow this order:

1. Open the ledger and select only the published checkpoint.
2. Recompute the immutable payload digest.
3. Reconstruct `RunCheckpoint` through its validating constructor; serde shape
   decoding alone is not integrity validation.
4. Recompute the domain-separated state digest and validate the stored
   `ScenarioState` against the registered scenario, case, and seed.
5. Compare the checkpoint's run, parent, format, cursor, head, and state-digest
   metadata with the duplicated SQL columns.
6. Boot a fresh worker and require the recorded runtime and baseline identity.
7. Start the exact case and seed, then replay the acknowledged dispatch prefix.
   A prefix may remain resumable or end in exactly one finalization record whose
   stored state is also terminal.
8. Require every recomputed decision to equal the recorded typed decision.
9. Read and validate complete `ScenarioState` and compute its host digest.
10. Compare it with the stored expected state and digest.
11. Require the finite supplied source to reproduce every acknowledged event.
12. Only then present the recovered prefix and accept tail input.

Any failure before step 12 is a restore failure and remains non-green. The
fallback loader may select only a fully validated ancestor reached through
authenticated links. It reports the corrupt publication, selected ancestor,
depth, and rejected IDs, but does not mutate the publication pointer. The runner
therefore stops before replay or tail acceptance until a separately audited
repair operation exists; silent rollback would erase acknowledged-history
evidence.

## Exact equality oracle

The control and recovered paths consume the same identified scenario, case,
seed, and ordered evidence. Equality covers:

- complete reference model;
- last event sequence and logical time;
- finalized state;
- fault occurrence counters;
- sticky invariant failures;
- event and proposed-effect counts;
- every assertion and obligation state represented by the machine;
- evidence cursor and head;
- replay cursor and head;
- run, scenario, runtime, baseline, policy, and schema identities;
- final host outcome and proof identity when the run is terminal.

Tests compare the typed state first and its independently computed digest
second. Digest-only equality is insufficient for a useful counterexample.

## M4.1 crash matrix

Each row runs an uninterrupted control and a crash/restart variant from the same
inputs. `old` and `new` mean the previous and candidate published checkpoint.

| ID | Stop point | Durable state after restart | Required recovery result | Primary assertion |
|---|---|---|---|---|
| C01 | Before staging begins | `old`; no candidate row | Resume from `old` | Recovered state equals control after tail replay |
| C02 | During checkpoint row insert, before stage commit | `old`; transaction rolled back | Resume from `old` | No partial row is loadable |
| C03 | Immediately after stage commit | `old`; unreferenced candidate may exist | Ignore orphan and resume from `old` | Loader returns `old`, not newest row |
| C04 | Before publication compare-and-swap | `old`; candidate staged | Resume from `old` | Candidate has no authority without pointer |
| C05 | During pointer update, before publish commit | `old` after rollback | Resume from `old` | Transaction atomicity preserves old pointer |
| C06 | Immediately after publish commit | `new` | Restore `new` | Exact typed state, state digest, and both heads equal control at `new` |
| C07 | Stale publisher races a newer publication | Newer pointer remains authoritative | Reject stale publish | CAS conflict; pointer never moves backward |
| C08 | Worker dies while replaying acknowledged prefix | Ledger unchanged | Replace worker and retry replay | No new durable record or effect appears |
| C09 | Worker returns a different decision during replay | Ledger unchanged | Non-green | First differing replay sequence is reported |
| C10 | Published payload byte is corrupted | Pointer exists but target fails validation | Earlier safe fallback or non-green | Reject before worker dispatch or tail acceptance |
| C11 | Duplicated SQL cursor/head/state metadata is corrupted | Payload may still decode | Earlier safe fallback or non-green | Metadata mismatch is detected |
| C12 | Valid checkpoint from another run is substituted | Wrong run/parent identity | Non-green | Run identity and parent chain cannot be crossed |
| C13 | Staging encounters disk-full or I/O failure | `old`; candidate transaction is incomplete | Non-green without publication | Reopen selects `old`; no partial candidate is loadable |
| C14 | Publication commit reports an ambiguous I/O failure | Never trust the call result alone | Reopen and inspect authoritative pointer | Loader observes exactly `old` or complete `new`, never partial state |

### Coverage today

| Evidence | What it currently demonstrates |
|---|---|
| Core recovery integration tests | Paired round trip preserves both anchors; every two-tape split fails closed; serde decoding alone is never treated as validation |
| Named store matrix | C01-C07 transaction authority, exact cross-run substitution rejection at C12, real process stops at C03/C05/C06, simulated `SQLITE_FULL` at C13, and both complete old/new lost-acknowledgement outcomes at C14 |
| Store adversarial tests | Required SQLite mode, immutable registration, cursor monotonicity, and payload/metadata/state corruption rejection for C10/C11 |
| VM recovery tests | Resumable and terminal prefix reconstruction, exact decision/state equality, finalization placement, and controlled decision/state divergence for C09 |
| Store/VM composition test | A composite checkpoint survives a real database reopen and restores hidden fault/effect counters in a fresh machine |
| Authenticated fallback tests | Corrupt tips select only a validated ancestor; rewritten links, cross-run substitution, cycles, exhaustion, and operational errors fail closed; the runner refuses silent pointer repair |
| Terminal proof tests | Immutable proof round trip, duplicated-field corruption, PASS/FAIL outcome derivation, publication freeze, idempotence, P03 rollback/commit outcomes, and a real process stop inside the proof transaction |
| Named runner matrix | Real child processes exit 86 without unwinding at C06, C08, P01, P02, and P04; fresh processes match every control decision and authoritative terminal proof field and never emit a premature result |

`just recovery-matrix` runs these rows and a public recovery demonstration.
C13 and C14 are controlled error-outcome simulations, not physical disk-full or
kernel-I/O experiments. Externally timed kills and destructive storage tests are
calibration outside this deterministic local milestone; the short guide keeps
those limits next to the command output.

### Proof-publication crash points

Checkpoint recovery and terminal proof publication are distinct. These rows are
required when the runner persists terminal status:

| ID | Stop point | Safe behavior |
|---|---|---|
| P01 | After checkpoint publication, before fresh replay verification | Run remains incomplete; restart repeats replay verification |
| P02 | After replay verification, before terminal proof commit | No PASS is published; restart may reverify and derive the same proof |
| P03 | During terminal proof commit | Transaction exposes either no terminal proof or the complete proof |
| P04 | After terminal proof commit, before output flush | Proof stays complete; human output may be regenerated without changing verdict |

The proof row or terminal run state must atomically bind the checkpoint ID,
evidence head, replay head, state digest, replay-verified flag, host outcome, and
proof ID. Persisting `PASS` before those fields is unsound.

**Implemented behavior:** after fresh replay Judy derives the bounded host
outcome from the terminal decision, atomically inserts one immutable proof row,
compares every stored field with the independently verified execution, and only
then emits output. P03 observes absent or complete after reopen; P04 regenerates
output from a committed proof. On every restart Judy still performs fresh replay
and rederives the proof—`replayVerified=1` is not a shortcut around semantics.
PASS and FAIL outcomes are both durable; a valid recovered FAIL remains nonzero.

### Executed-effect crash points added by M4.3

M4.1 itself does not execute effects. M4.3 implements these rows without
weakening the checkpoint matrix:

| ID | Stop point | Safe behavior |
|---|---|---|
| E01 | Before effect-intent commit | Adapter has not been called; no intent exists |
| E02 | After intent commit, before adapter call | Reconcile target state before retrying |
| E03 | During adapter call | Mark ambiguous and inspect independently; never blindly repeat |
| E04 | After adapter success, before outcome commit | Treat as ambiguous until reconciled |
| E05 | After outcome commit | Replay consumes recorded outcome and never calls adapter |

No test double may hide the E03/E04 ambiguity by making every call idempotent.
At least one controlled mutant must count duplicate invocations and fail the
matrix if recovery applies the same effect twice.

## Test harness shape

The matrix needs two complementary harnesses.

### Deterministic boundary harness

A test-only crash probe asks the ledger to stop immediately before or after one
named transaction boundary. It does not use sleeps. After reopening the same
database, the test asserts pointer, orphan, checkpoint, and metadata state.
This precisely covers C01-C07 and makes transaction regressions easy to locate.

### Process-exit harness

A child Judy process reaches an exact named hook and calls `process::exit(86)`.
That skips Rust destructors. The parent requires the exit code, retains output,
reopens the ledger in a fresh process, and compares recovery with control. This
covers real process replacement and SQLite reopen behavior that an in-process
returned error cannot prove. It is not an external `SIGKILL` or power-loss test.

```mermaid
flowchart TB
    F["Fixed scenario + tape"] --> A["Control run"]
    F --> B["Crash-hook child"]
    B --> K["Child exits 86<br/>without unwinding"]
    K --> R["Fresh recovery process"]
    A --> EA["Typed terminal state"]
    R --> EB["Typed terminal state"]
    EA --> Q{"all fields equal?"}
    EB --> Q
    Q -->|yes| G["matrix row passes"]
    Q -->|no| N["non-green counterexample"]
```

The process test must retain stdout, stderr, exit status, checkpoint IDs, and
typed state as diagnostics. It must not use log text as the equality oracle.

## Limits beyond M4.1

These do not weaken the finite local milestone because they belong to a
different authority or failure model. They must remain visible so M4.1 is not
mistaken for Alpha 1 or deployment certification:

1. **The recovery runner is finite and seekable-source only.** With `--ledger`
   it publishes after initialization, each accepted event, and finalization and
   can reconstruct that prefix. It is not yet long-running ingestion.
2. **External `SIGKILL` timing is not the deterministic oracle.** Named child
   exits cover C03, C05, C06, C08, P01, P02, P03, and P04 without unwinding.
   Parent-delivered signals and power cuts are destructive calibration for a
   concrete filesystem, not portable proof of transaction semantics.
3. **Fallback does not silently repair authority.** Judy selects and reports a
   safe authenticated ancestor, then stays non-green. A future pointer-repair
   operation must preserve the rejected publication as evidence and receive its
   own audit contract.
4. **Source acknowledgement has no durable source identity.** M4.1 compares the
   complete supplied prefix exactly and can replay a fixed finite tail;
   exact-once live ingestion and duplicate suppression belong to M4.2.
5. **Effect authorization/outcome records do not exist.** Current standalone
   faults remain proposals only. No recovery claim may imply a fault executed.
6. **Physical disk-full, power-loss, and external anchoring are deployment
   work.** C13/C14 deterministically exercise the relevant SQLite outcomes, not
   their physical causes. A valid local hash chain detects accidental
   corruption relative to retained heads, not filesystem/hardware failure or
   wholesale malicious replacement of the database and all anchors.

The two-tape and tape/state splits are contained by transactional in-memory
record construction plus one immutable durable composite. Future changes must
preserve both gates; publishing an individual tape or expected state separately
would reopen the defect.

## M4.1 exit checklist — complete

- [x] C01-C14 and P01-P04 pass in the recovery harness.
- [x] Representative pre/post-commit rows pass under real process termination
  without Rust unwinding.
- [x] Recovered typed state, decisions, outcome, and proof identities equal the
  uninterrupted control.
- [x] Corruption, cross-run substitution, replay divergence, and stale
  publication mutants fail closed.
- [x] Replay occurs in a fresh worker and performs no local-emulator effect.
- [x] No tail evidence or terminal result is accepted before restore validation.
- [x] Human and JSON results distinguish fresh/recovered execution and carry
  the exact checkpoint/proof identities in their detailed views.
- [x] `just recovery-matrix` and `just ci` are green in the standalone repository.

M4.1 is complete for the failure model declared in this document. That claim is
narrower than long-running ingestion (M4.2), executed-effect recovery (M4.3), or
filesystem/hardware durability certification.
