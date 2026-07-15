# Testing Judy

The shortest useful check is the complete standalone scenario engine:

```sh
just scenario
just report
just ingestion-matrix
just temporal-matrix
just aws-reference
just aws-janet-fault
just alpha1
just alpha-crash-matrix
```

`just scenario` checks the compact console contract. `just report` writes the
full standalone review artifact to `target/judy-reports/counter.html`.
`just ingestion-matrix` and `just temporal-matrix` are the focused M4.2 and
M4.4 gates. `just aws-reference` is the fixed-Rust-gate component demonstration.
`just aws-janet-fault` joins the restricted scenario worker to the local S3
boundary; it still does not run Praxis or produce Alpha's terminal proof.

Before handing off any completed slice, also follow the
[review and verification contract](VERIFY.md). It requires the exact code gates
that ran, checks for changed documentation and diagrams, and a public functional command whose
expected observations let a human detect a false success.

The normal development gates are:

| Command | Checks |
|---|---|
| `just test` | Rust, Janet-runtime, worker-process, schema, and CLI tests. |
| `just ci` | Formatting, compilation, Clippy, all tests, and Rust documentation. |
| `just docs-check` | Every repository-local Markdown link resolves from its source guide. |
| `just docs-diagrams` | Every Mermaid block parses and renders with Mermaid CLI 11.12.0. |
| `just supply-chain` | Dependency advisories, bans, licenses, and sources. |
| `just recovery-matrix` | Named store and real-process recovery rows, followed by the human stop/resume demonstration. |
| `just recovery-demo` | One real exit-86 stop, durable restart, and equality fingerprints from an uninterrupted finite-tape control. |
| `just ingestion-matrix` | Public identified-source reduction, full cursor-prefix proof binding, duplicates, gaps, pressure, worker replacement, and process stops around joint acknowledgement and terminal publication. |
| `just temporal-matrix` | Four bounded temporal operators, explicit watermark closure, open-horizon restart, and the independent batch oracle. |
| `just aws-reference` | Durable local S3 Provision companion through create/retry, configuration, inspection, Rust-gated response loss, exact empty listings, and bucket deletion; no Janet or Praxis. |
| `just aws-janet-fault` | Exact scenario-selected `CreateBucket` post-commit response loss, durable scenario/AWS intent binding, observed close, retry, inspection, and cleanup; no Praxis. |
| `cargo test --locked -p judy-aws cleanup_companion_tests::generated_go_sdk_v1_96_4_accepts_the_cleanup_companion -- --ignored --exact --nocapture` | Pinned generated Go S3 v1.96.4 client decodes both exact empty listings and accepts durable bucket deletion over loopback. |
| `cargo test --locked -p judy-aws authority_tests:: -- --nocapture` | Complete AWS authority replay plus gap, substitution, corrupt-history, request-allocation, effect-shape, cleanup, and reopen-equality regressions. |
| `just aws-crash-matrix` | Fourteen real-process exit-86 rows around Judy-AWS provider/effect commits, followed by the authority corruption suite; no Praxis. See [AWS crash matrix](AWS_CRASH_MATRIX.md). |
| `just alpha1` | Human-facing clean and faulted Praxis/S3 acceptance runs with retained dual-authority proofs; local stack required. |
| `just alpha-crash-matrix` | Sixteen real-process stops while Praxis is active, including safe recovery, typed ambiguity, no-repeat checks, cleanup, and proof reopen. See [Alpha crash matrix](ALPHA_CRASH_MATRIX.md). |

`just docs-diagrams` requires the `mmdc` executable from
`@mermaid-js/mermaid-cli` 11.12.0. CI installs that exact release before running
the gate.

Only an accepted passing result is green. Invalid input, a failed assertion,
unsatisfied completion, an unvalidated decision, or an incomplete external proof
must remain non-green.

## Test layers

```mermaid
flowchart TB
    S["Strict schema tests"] --> J["Janet semantic tests"]
    J --> V["VM isolation and image tests"]
    V --> W["Worker protocol tests"]
    W --> C["judy run process tests"]
    C --> I["Identified source + temporal<br/>public matrices"]
    C --> A["Durable local S3<br/>component tests"]
    I --> G["Joined scenario/AWS<br/>fault gate"]
    A --> G
    G --> P["Praxis adapter + terminal<br/>dual-authority proof"]
    P --> L["Alpha 1 clean/fault +<br/>16-row crash matrix"]
    L --> M["M5 representative<br/>service portfolio"]
```

| Layer | What it must prove | Status |
|---|---|---|
| Schema | Versioning, bounds, unknown-field rejection, typed operators, cross-references. | Implemented |
| Janet engine | Ordered transitions, rollback on error, invariants, completion, fault occurrence, budgets. | Implemented |
| VM | Restricted authority, source boot, reset isolation, image integrity and compatibility. | Implemented |
| Worker | JSONL framing, lifecycle ordering, structured failures, crash/error containment. | Implemented |
| Standalone CLI | Source-to-IR validation, event ordering, decision validation, proof identity, fresh-worker replay, timeout, and exit status. | Implemented |
| Finite recovery | C01-C14 checkpoint authority, authenticated fallback, P01-P04 terminal-proof publication, fresh-machine equality, and durable PASS/FAIL outcomes. | M4.1 complete for declared local failure model |
| Identified source runner | Public JSONL source identity, complete cursor-prefix proof binding, durable ordering, duplicates, gaps, pressure, joint checkpoint/cursor acknowledgement, event- and terminal-publication restart, and deterministic worker replacement. | M4.2 complete for the declared replayable-source contract; live collector supervision remains open |
| Temporal evaluator | `always`, `eventually`, `precedes`, and `quiescent`; explicit logical-time watermark; bounded counterexamples; independent reference evaluation; durable open-horizon behavior. | M4.4 complete for the bounded operator contract |
| Praxis SUT adapter | Bounded public account/deployment/event/status/reconcile/delete operations, exact-null absence, strict DTOs, and no imports from Praxis internals. | Implemented for Alpha's narrow S3 lifecycle |
| Durable local S3 companion | Narrow Provision HTTP/XML behavior, durable commit/configuration/delete state, exact empty cleanup listings, Judy-selected response-loss lifecycle, and independent inspection. | Alpha envelope implemented; pinned Go SDK covers the empty cleanup triplet only; objects, pagination, and broader SDK fixtures remain open |
| Joined Alpha proof | Three authenticated ledgers, normal cleanup, AWS/Praxis authority audit, human recovery result, portable proof, and 16 process-stop rows. | Implemented for the declared local Praxis/S3 envelope |
| External calibration | Separately invoked differential checks against pinned SDKs, specifications, and a dedicated AWS account. Never part of ordinary verification or CI. | Planned per service capability |

## Required standalone cases

Every scenario-engine change should cover:

- a passing source and event tape;
- an incomplete or invariant-breaking tape that emits a result and exits nonzero;
- an unknown field or operator rejected before execution;
- an out-of-order sequence and regressing logical time;
- budget exhaustion;
- a transition failure proving the whole event rolls back;
- temporal boundary cases where an explicit watermark closes the horizon and
  where an unclosed horizon remains `INCONCLUSIVE`;
- an exact-occurrence fault that proposes once and is never executed standalone;
- identical transcripts from repeated identical runs;
- worker reset after a dispatch failure.

Prefer process tests for public behavior. They catch framing, buffering, standard
stream contamination, exit-code, and child-lifecycle bugs that in-process tests
cannot see.

Human output has its own correctness contract:

- the first line and process exit derive from the same Rust-owned outcome;
- the compact default names the accepted input flow, every exact criterion,
  fault authority, run state, scope, and integrity without implying AWS,
  Praxis, or effect execution;
- terminal `--verbose` and HTML take “what was tested” directly from required
  scenario presentation data;
- their pass criteria come directly from declared invariant and completion
  records, with exact predicate text generated from typed predicates;
- HTML finite-tape entries are labeled supplied inputs, not independent proof,
  and their DOM order matches accepted causal order;
- identified-source entries show their proof-bound ordinal and cursor, while
  duplicate, buffering, and worker-replacement counts are labeled as mechanics
  of this invocation rather than source authority;
- a matched fault selector is labeled proposed but not authorized or executed;
- every HTML dynamic value is escaped, while CSP, no JavaScript, and no network
  assets keep the report passive and self-contained;
- fixed inputs produce byte-identical HTML, and a report write failure is an
  execution error rather than a scenario verdict;
- `--verbose` expands mechanics without moving the conclusion from line one;
- `-o json` retains its deterministic JSONL shape and rejects `--verbose`.

Process tests assert these semantics rather than CSS decoration. A beautiful
report with a headline that disagrees with its exit status is a correctness
defect, not a cosmetic defect.

## Determinism rules

Correctness tests must not depend on:

- sleeps or ambient wall time;
- filesystem or hash-map iteration order;
- implicit randomness;
- provider network availability in the default suite;
- diagnostic log text as authoritative evidence.

Finite-tape ordering comes from file order and must agree with increasing event
`sequence`. Identified-source ordering comes from contiguous source `ordinal`;
event `sequence` must remain increasing within that accepted ordinal order. In
both modes semantic time comes from `logicalTime`, and random choices require an
explicit seed. Standard output is the selected human or `-o json` result, while
diagnostics go to standard error.

## Adapter proof obligations

An eventual adapter test must state the layer it proves. A successful scenario
does not automatically prove that collection was complete or that an external
effect was safe.

| Claim | Required evidence |
|---|---|
| Normalization | Raw source record and the exact normalized event. |
| Source completeness | Stable identity and generation, an explicit final ordinal, and contiguous durable acknowledgement through that horizon; any gap is non-green. |
| Effect safety | Declared proposal, Rust capability decision, pre-effect journal record, local AWS-boundary attempt, and observed result. |
| Recovery correctness | Ordered observations showing the required state transition within its bound. |
| Cleanup | Independent post-run observation showing no leaked test state. |
| Final pass | Green Janet claims **and** green host-side evidence, authorization, health, and cleanup checks. |

Property testing, fuzzing, and mutation testing are planned hardening layers.
Add them at parsers, reducers, image envelopes, and adapter boundaries where they
can demonstrate that known-bad behavior is rejected rather than merely executed.

The staged crash, corruption, replay, cursor, temporal, and effect test matrix is
defined in the [M4 soundness plan](M4_SOUNDNESS.md). The exact checkpoint
transaction boundaries and control-versus-recovery oracle are in the
[M4.1 recovery matrix](M4_1_RECOVERY.md).
For the human-sized command and exact implemented/open row map, use
[Recovery matrix](RECOVERY_MATRIX.md).
