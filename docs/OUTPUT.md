# Human-first output

Judy gives each audience a bounded view of the same finalized run. The terminal
answers **did it pass and what was in scope?** in a few lines. A self-contained
HTML report explains exactly what was tested, the causal input flow, every
criterion, the limitations, and execution integrity. JSONL remains the explicit
machine view.

> **Status:** the standalone runner provides compact terminal, deterministic
> JSONL, and self-contained HTML views; standalone proposals are never executed.
> The completed Alpha path has its own compact Praxis/S3 terminal result and a
> retained deterministic proof bundle that joins AWS and Praxis authority.

From the Judy repository root, these commands work now:

```sh
target/debug/judy run \
  janet/scenarios/counter.janet \
  --events janet/scenarios/counter.events.jsonl

target/debug/judy run \
  janet/scenarios/counter.janet \
  --events janet/scenarios/counter.events.jsonl \
  -o json

# Full human review artifact; the parent directory must already exist.
mkdir -p target/judy-reports
target/debug/judy run \
  janet/scenarios/counter.janet \
  --events janet/scenarios/counter.events.jsonl \
  --report target/judy-reports/counter.html

# Human debugging details; intentionally incompatible with -o json.
target/debug/judy run \
  janet/scenarios/counter.janet \
  --events janet/scenarios/counter.events.jsonl \
  --verbose

# Persist and resume finite-run checkpoints across Judy process failure.
target/debug/judy run \
  janet/scenarios/counter.janet \
  --events janet/scenarios/counter.events.jsonl \
  --ledger target/judy-counter.sqlite

# Consume a replayable identified source with joint checkpoint/cursor authority.
target/debug/judy run \
  janet/scenarios/identified-counter.janet \
  --source janet/scenarios/identified-counter.source.jsonl \
  --ledger target/judy-identified-counter.sqlite

# Close bounded temporal claims with an explicit supplied logical-time watermark.
target/debug/judy run \
  janet/scenarios/temporal.janet \
  --events janet/scenarios/temporal.events.jsonl \
  --watermark 4
```

`just report` performs the directory creation and checked-in example command.
`just ingestion-demo` and `just temporal` provide human-checkable source and
logical-time examples. `just aws-reference` demonstrates the durable local S3
component, and `just aws-janet-fault` adds exact scenario selection and durable
effect binding without Praxis. `just alpha1` runs the completed clean and
faulted Praxis/S3 envelopes and retains their proof bundles. These modes share
typed evidence rules, but Alpha does not pretend to be the standalone HTML
renderer.

## One record, several views

```mermaid
flowchart LR
    AWS["AWS requests, state,<br/>and fault outcomes"] --> L["Durable run records"]
    IAC["IaC progress and<br/>final observations"] --> L
    SCENARIO["Scenario decisions,<br/>claims, and proposals"] --> L
    L --> T["Default terminal<br/>compact conclusion"]
    L --> J["Explicit -o json<br/>versioned JSONL"]
    L --> H["Self-contained HTML<br/>full human report"]
```

Renderers must not invent facts or recalculate a verdict differently. For the
standalone runner, terminal, JSONL, and HTML select the same versioned report.
For Alpha, terminal and the portable JSON proof select the same finalized
dual-authority value. A proof identifier binds records, not colored text or
layout.

## Default terminal structure

The default is a compact test report, not a row of counters. Without
`--verbose`, a developer must still be able to answer:

1. What scenario and supplied inputs were tested?
2. Which exact executable criteria passed or failed?
3. Did a fault merely match, or was it authorized and executed?
4. Which local target and mode ran, and which components did not run?
5. Was this a new ephemeral run, a new durable run, or an actual recovery?
6. Did a fresh Judy worker repeat every decision and the final scenario state?

The stable order is outcome, **Tested**, **Criteria**, **Fault**, **Target**,
**Mode**, **Scope**, **Not run**, **Run**, then **Proof**. A criterion includes its declaration ID, human message,
and mechanically rendered typed predicate. A fault includes the matched event,
proposal ID, capability kind, target, and explicit authority limit. The run line
uses a state, never the ambiguous label `Recovery PASS`:

- `NEW / EPHEMERAL` — not saved for restart;
- `NEW / DURABLE` — checkpoints saved; no earlier state was restored;
- `RECOVERED / DURABLE` — restored the named number of saved decisions from the
  last complete checkpoint.

When `--report` is present, the final line names the artifact. `--verbose`
appends setup declarations, model updates, intermediate checks, all limitations,
and full proof identities. `-o json` already contains the exact transcript and
therefore rejects `--verbose`.

Color and symbols may aid scanning, but every state must also be written as text.
The renderers select validated data; they never evaluate predicates or invent a
friendlier verdict. Terminal and HTML consume the same finalized Rust-owned
report value, so HTML is not another correctness engine.

## Current standalone example

The checked-in counter verifies only the scenario engine. It does not start
Judy's local AWS API emulator or Praxis. It demonstrates the scenario and
reporting mechanics honestly:

```text
PASS — Complete one accepted job

Tested   counter-lifecycle with 3 supplied events
         job.accepted → aws.operation.committed → job.completed
Criteria PASS  Invariant bounded-attempts — the job must not be accepted more than twice
               Exact: model.attempts <= 2
         PASS  Completion job-complete — the job must complete with an owner and result
               Exact: (model.status == "complete" AND exists(model.owner) AND exists(model.result))
Fault    PROPOSED ONLY  lose-first-commit-response — aws.s3.loseResponse targeting currentAwsResponse
         aws.operation.committed matched the rule; Judy did not authorize or execute it.
         This proves a rule match only; it does not prove the fault occurred or recovery worked.
Target   supplied event tape
Mode     STANDALONE EVENT SCENARIO
Scope    scenario rules and state transitions only
Not run  Judy local AWS emulator · Praxis integration · fault execution
Run      NEW / EPHEMERAL — not saved for restart
Proof    PASS — a fresh Judy worker repeated all 5 decisions and the final scenario state
         9 tamper-evident records · proof 23f1bc9e246e
```

The headline means only that the declared invariant and completion predicate
passed for the supplied tape and that Rust accepted the final decision. It does
not prove that response loss occurred or that any real client recovered. The
**Not run** line identifies omitted components directly. In this mode Judy did
not start its local AWS endpoint and sends no request to an external service.

## HTML report structure

The portable HTML artifact is the primary human review view:

1. outcome, title, fixed host reason, scenario, case, and seed;
2. purpose plus bounded `Given` and `When` declarations;
3. declared invariant/completion messages and mechanically rendered rules;
4. an accessible ordered causal flow labeled **SUPPLIED INPUT**;
5. explicit criterion statuses and overall result;
6. scenario limitations plus immutable standalone limitations; and
7. full proof and runtime identities under **Execution integrity**.

The vertical flow is semantic HTML (`ol`, headings, and definition lists) with
CSS decoration, so it remains understandable without color or styles. A fault
callout says
`JUDY MATCHED FAULT RULE — PROPOSED, NOT AUTHORIZED OR EXECUTED`; standalone
HTML never upgrades a proposal to an injection or observation.

The file has inline CSS, a restrictive content-security policy, no JavaScript,
no network resources, and no wall-clock timestamp. Every dynamic value is HTML
escaped. Repeated runs with identical inputs and runtime identity produce
byte-identical HTML.

### Diagrams: evidence now, topology later

The report currently draws the **test flow**: supplied inputs in accepted order,
their normalized source and subject, model changes, checks, and matched fault
proposals. That is evidence Judy has now, so the diagram can remain a truthful
view of the finalized run.

Alpha now joins typed S3 and Praxis authority, but its narrow one-bucket proof
does not yet render an **infrastructure topology**. Drawing networks, roles, or
dependency arrows from labels alone would turn a plausible layout into an
asserted fact. A later M5 report may add topology only when each node has typed
AWS/SUT authority and each edge names supporting evidence or a declared
dependency. A run without that evidence keeps only its accepted-input flow.

## Current Alpha output: clean S3 lifecycle

```text
PASS — Praxis managed and normally deleted one S3 bucket through Judy
Tested   configure isolated account → apply bucket → reach Ready → reconcile → normal delete
Praxis   deployment Applied · resource Ready generation 1 · <N> contiguous events
AWS      1 bucket before delete · 1 committed create · 0 already-owned retry
Fault    clean control; 0 response losses observed
Cleanup  Praxis Deleted · 0 Judy buckets remaining · server joined yes
Recovery fresh run · restored from Initialized · final checkpoint <digest>
Proof    <proof ID> · target/judy-alpha1/<run>-proof.json
Authority AWS <head> · Praxis <head>
Scope    narrow S3 Alpha envelope · local Judy S3 endpoint + public Praxis HTTP
```

## Current Alpha output: post-commit response loss

```text
PASS — Praxis managed and normally deleted one S3 bucket through Judy
Tested   configure isolated account → apply bucket → reach Ready → reconcile → normal delete
Praxis   deployment Applied · resource Ready generation 1 · <N> contiguous events
AWS      1 bucket before delete · 1 committed create · 1 already-owned retry
Fault    Judy scenario policy selected one post-commit loss; 1 dropped response and 1 durable zero-byte outcome
Cleanup  Praxis Deleted · 0 Judy buckets remaining · server joined yes
Binding  scenario checkpoint <digest> · AWS commit ordinal 1 · unresolved none
Proof    <proof ID> · target/judy-alpha1/<run>-proof.json
Authority AWS <head> · Praxis <head>
Scope    narrow S3 Alpha envelope · local Judy S3 endpoint + public Praxis HTTP
```

The angle-bracketed values are run-specific. The stable facts a reviewer should
check are the lifecycle status, create/retry counts, fault outcome, cleanup,
binding, authority heads, and proof path—not illustrative timing values.

## Fault language is evidence language

These words are not interchangeable:

| State | Exact meaning |
|---|---|
| `PROPOSED` | Judy matched a declared fault rule. No authority or state/connection change. |
| `AUTHORIZED` | Rust validated it and durably recorded intent. Not yet executed. |
| `EXECUTED` | The bounded adapter attempted the authorized action. Not proof of its outcome. |
| `OBSERVED` | An independent boundary recorded the externally visible outcome. |
| `RECOVERED` | Declared post-fault obligations were satisfied by later evidence. |

The durable ledger uses implementation states; the renderer translates them
without changing their meaning:

| Ledger state | Human state |
|---|---|
| `Proposed` | `PROPOSED` |
| `IntentRecorded` | `AUTHORIZED` |
| `EffectAttempted` | `EXECUTED` |
| `OutcomeRecorded` | `OBSERVED` |
| `Reconciled` plus satisfied obligations | `RECOVERED` |
| `Ambiguous` | `OUTCOME AMBIGUOUS` |

If the outcome cannot be independently established, show `OUTCOME AMBIGUOUS` and
return `INCONCLUSIVE`; never upgrade an attempted effect to an observed one.
Standalone scenario runs today may show `PROPOSED` only and must say `not
executed`. The separate S3 reference demonstration can show its Rust-gated
authorized/attempted/observed lifecycle, but it cannot label that selection as
scenario policy or Praxis recovery. The explicit `aws-janet-fault` command may
show a scenario-selected lifecycle because Rust independently validates the
exact declaration and proposal before authorization; it still cannot claim
Praxis recovery or an Alpha terminal proof by itself. `just alpha1` is the
joined command that can make that final bounded claim.

## Outcomes and failure presentation

| Outcome | Use when | Exit |
|---|---|---:|
| `PASS` | All required evidence, checks, recovery, replay, and cleanup are green. | 0 |
| `FAIL` | Evidence contradicts an invariant or completion obligation. | nonzero |
| `INCONCLUSIVE` | Evidence is missing, gapped, ambiguous, or cannot prove cleanup. | nonzero |
| `ERROR` | Judy itself could not complete or validate the run. | nonzero |

A non-pass view should put the primary reason first, show the smallest relevant
timeline window, name missing or contradictory evidence, and offer one concrete
next inspection command. Raw logs are diagnostic attachments, never proof by
themselves.

## Machine and report views

`-o json` emits versioned JSONL suitable for agents, tests, and pipelines. It
retains full identifiers and the exact lifecycle state of every fault. It must
remain streamable; no consumer should wait for one enormous JSON document.

`--report PATH` writes one portable HTML file after host validation and exact
replay. It may be combined with the default terminal view or `-o json`; adding a
report does not change JSON stdout. The parent directory must exist, and a write
failure exits nonzero as an execution error rather than relabeling the scenario
as failed. The report is a view and navigation aid—not a second source of truth.
