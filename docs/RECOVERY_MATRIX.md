# M4.1 recovery matrix

M4.1 is complete for Judy's declared local failure model. The review command is:

```sh
just recovery-matrix
```

A green command means a finite supplied-tape run preserves checkpoint and
terminal-proof authority across every named C01–C14 and P01–P04 boundary. A
fresh process reproduces every decision and authoritative proof field of an
uninterrupted control, or stops non-green at the first boundary it cannot prove.

It does not claim physical power-loss survival, hostile-database authenticity,
real filesystem exhaustion, long-running ingestion, or executed-effect safety.
Those are separately scoped work.

## What the matrix compares

```mermaid
flowchart TB
    I["Same scenario, case, seed,<br/>and supplied event tape"]
    I --> C["Uninterrupted control"]
    I --> S["Stop at one named<br/>durability boundary"]
    S --> L["Reopen SQLite"]
    L --> R["Fresh Judy process<br/>validates + replays"]
    C --> E{"All decisions, outcome,<br/>heads, state, proof equal?"}
    R --> E
    E -->|yes| P["Row PASS"]
    E -->|no| F["Non-green counterexample"]
```

“Both runs printed PASS” is not the oracle. Runner tests compare every JSON
decision record, then the complete terminal record after removing only
invocation-local recovery diagnostics. They explicitly compare `proofId`,
`stateDigest`, `evidenceHash`, and `replayHash`. A stopped process must not have
emitted a terminal result.

## Checkpoint rows C01–C14

| Rows | Mechanism | What is established |
|---|---|---|
| C01–C07 | Deterministic SQLite probes inspect integrity, immutable rows, orphans, and the CAS publication pointer after reopen. | Recovery observes exactly complete old or complete new authority; stale publication cannot move the pointer backward. |
| C03, C05, C06 | Child store processes exit 86 after stage, inside publication before commit, and after publication commit. | Reopen does not depend on Rust destructors and never exposes a partial checkpoint. |
| C06 | The runner exits after an event checkpoint, then resumes and consumes the finite tail once. | Every recovered decision and proof field equals control; the fault proposal is not duplicated. |
| C08 | A replacement runner exits during acknowledged replay; another fresh process retries. | Replay adds no authoritative history or effect. |
| C09 | VM mutants change a recorded decision or hidden semantic state. | Fresh replay fails closed at divergence. |
| C10–C11 | Store mutants rewrite payload bytes and duplicated SQL metadata. | Corruption is rejected before worker dispatch or tail acceptance. |
| C12 | A valid checkpoint from run A is substituted into run B with database constraints deliberately bypassed by the test. | Run and authenticated parent lineage cannot be crossed. |
| C13 | A probe returns SQLite's `SQLITE_FULL` result before stage commit. | The old publication remains authoritative; no partial candidate is loadable. |
| C14 | Probes lose the publication acknowledgement immediately before or after commit. | Reopen selects exactly complete old or complete new state; the call result is never trusted alone. |

The current checkpoint format includes a domain-separated lineage digest that
binds each checkpoint ID to its run and captured parent.
`load_recovery_checkpoint` follows only that
authenticated parent path, validates every candidate completely, bounds
traversal, detects cycles, and reports rejected IDs. Selection is intentionally
read-only: Judy does not silently rewind an acknowledged corrupt publication.
Until an audited pointer-repair operation exists, the runner reports the safe
fallback and stays non-green before accepting a tail or presenting a verdict.

## Terminal rows P01–P04

```mermaid
flowchart TB
    C["Terminal checkpoint"] --> P1(["stop P01"])
    P1 --> V["Fresh replay verified"]
    V --> P2(["stop P02"])
    P2 --> W["Write proof row inside transaction"]
    W --> P3(["stop P03"])
    P3 --> T["Commit terminal proof"]
    T --> P4(["stop P04"])
    P4 --> O["Human / JSON / HTML result"]
```

| Row | Stop boundary | Required state after reopen |
|---|---|---|
| P01 | Terminal checkpoint committed; fresh verification not started. | No terminal proof or result; restart verifies again. |
| P02 | Fresh verification passed; proof publication not started. | No terminal proof or result; restart verifies again. |
| P03 | Terminal-proof row written inside an uncommitted transaction. | Reopen sees no row; after commit or lost acknowledgement it sees one complete validated row. |
| P04 | Terminal proof committed; output not written. | Complete proof remains; restart still performs fresh replay, rederives it, and regenerates output. |

The immutable terminal row binds the current checkpoint, both tape cursors and
heads, semantic-state digest, proof ID, replay boundary, and bounded host
outcome. It also freezes checkpoint publication for that run. A persisted
`replayVerified=1` is not trusted as permission to skip replay: every restart
still reconstructs the checkpoint in a fresh restricted Janet worker and
compares the derived proof before green output.

Both PASS and FAIL terminal outcomes are persisted and reverified. A recovered
FAIL remains nonzero and cannot become green merely because its proof is valid.

## Real, simulated, and out of scope

```mermaid
flowchart LR
    D["Deterministic transaction probes"] --> A["C01-C07, C13-C14, P03"]
    X["Child exits 86<br/>without unwinding"] --> B["C03, C05-C06,<br/>C08, P01-P02, P04"]
    N["Not claimed by M4.1"] --> O["Power cut · hostile storage · physical disk full<br/>external SIGKILL timing · live source · executed effects"]
```

C13/C14 exercise the exact SQLite outcomes Judy must handle, not their physical
causes. Exit 86 is a real process replacement that skips Rust destructors, but
not an externally timed `SIGKILL`. Those stronger deployment experiments can
calibrate SQLite/filesystem assumptions without changing the deterministic
milestone oracle.

## How a human checks the milestone

`just recovery-matrix` runs the full store suite, the C09 VM mutant, the named
runner process matrix, durable FAIL recovery, corrupt-tip fallback diagnostics,
and hook fail-closed tests. It then runs a visible P04 demonstration.

Look for:

```text
PASS  M4.1 checkpoint matrix C01-C14
PASS  M4.1 terminal-proof matrix P01-P04
PASS  recovered authoritative transcripts equal uninterrupted controls
observed process exit 86
no terminal PASS was emitted before restart
proofId equal
stateDigest equal
Run      RECOVERED / DURABLE
```

Any failed assertion, unexpected exit, premature result, missing/partial proof,
changed decision, changed identity, or unauthorized fallback makes the command
exit nonzero.

For transaction ordering and the full failure contract, read
[M4.1 crash-consistent recovery](M4_1_RECOVERY.md).
