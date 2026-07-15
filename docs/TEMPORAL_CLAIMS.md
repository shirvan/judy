# Bounded temporal claims

M4.4 lets a scenario judge ordered behavior, not just the final model. The
initial vocabulary is intentionally small: `always`, `eventually`, `precedes`,
and `quiescent`. Each declaration compiles to one bounded incremental automaton
in Janet and is checked against a separate, simple Rust batch interpreter in
tests.

Temporal policy uses logical time and accepted evidence position. It never uses
the wall clock. Claims about absence require an explicit source watermark; end
of file and silence are not proof that no more evidence exists.

## Operator meanings

| Operator | Meaning | Becomes satisfied | Becomes violated |
|---|---|---|---|
| `always P` | `P` holds initially and after every accepted event | At complete finalization, if never false | First post-state where `P` is false |
| `eventually P within D` | After optional activation, `P` becomes true by inclusive deadline `D` | First matching post-state, including activation event | A complete watermark closes the deadline while `P` is false |
| `A precedes B` | Every accepted `B` has a strictly earlier accepted `A` | Complete finalization with no orphan `B` | First `B` without an earlier `A` |
| `quiescent after A, no B for D` | After the first `A`, no later `B` occurs through the inclusive deadline | A complete watermark closes the quiet interval | First forbidden `B` inside the interval |

The first bounded form activates `eventually` and `quiescent` at most once.
Universal per-trigger obligations are a different state bound and require a
future explicit contract; Judy does not silently create an unbounded obligation
for every matching event.

## Logical order and watermarks

Equal logical times are legal. Accepted tape position breaks ties, so an event
cannot satisfy `precedes` for another event in the same record. An event exactly
at an inclusive deadline is still eligible. Judy needs a watermark at or beyond
that deadline before it can prove that no additional equal-time event will
arrive.

```mermaid
sequenceDiagram
    participant S as Gap-free source
    participant R as Rust authority
    participant J as Janet policy

    S->>R: event at logical time 7
    R->>J: scenario.event(position 12, time 7)
    J-->>R: eventually remains pending
    S->>R: cursor proves complete through time 10
    R->>J: scenario.watermark(time 10)
    J-->>R: deadline 10 closes<br/>violated with witnesses
```

Only Rust may dispatch a watermark, and only after the adapter has established
gap-free completeness through that logical time. Janet treats the watermark as
replayed typed input; it cannot manufacture one. A manual event tape may supply
a watermark for a standalone example, but the report must label that closure as
supplied input rather than independent observation.

## State transitions

```mermaid
stateDiagram-v2
    [*] --> Pending
    Pending --> Pending: relevant evidence, horizon open
    Pending --> Satisfied: success witness or complete safe horizon
    Pending --> Violated: first counterexample or expired complete horizon
    Pending --> Inconclusive: run ends without required completeness
    Satisfied --> Satisfied: sticky terminal claim state
    Violated --> Violated: sticky first counterexample
    Inconclusive --> [*]
    Satisfied --> [*]
    Violated --> [*]
```

An early finalization does not turn a pending deadline into failure. It produces
an inconclusive host outcome explaining which watermark was still required.
That distinction matters when a source stops or a test times out: unknown is
not evidence that the SUT violated the property.

## Counterexamples

Temporal failure output is bounded and evidence-linked. It contains the claim
ID, operator, smallest useful interval, stable cause, and a few evidence
positions rather than copying an arbitrary trace or model.

| Cause | Useful witnesses |
|---|---|
| `predicateFalse` | activation/initial state and first false post-state |
| `deadlineExpired` | activation and deadline-closing watermark |
| `missingPredecessor` | orphan `after` event and absence of an earlier match |
| `forbiddenEvent` | quiescence trigger and first forbidden event |

## Independent checking

The production evaluator is incremental and retains state proportional to the
number of declarations. The test oracle deliberately stores the full bounded
trace and evaluates it in a straightforward batch pass. Differential tests
compare status, activation/deadline, and counterexample after every prefix and
after recovery.

The boundary suite includes empty traces, equal timestamps, same-event eventual
success, same-record predecessor rejection, inclusive deadlines, deadline
watermarks, early finalization, repeated matches, overflow, gaps, long traces,
and checkpoint restore. Controlled mutants demonstrate rejection of common
off-by-one and “EOF means complete” mistakes.

## Limits

These operators judge the normalized evidence Judy accepted. They do not prove
that an upstream source omitted nothing unless its adapter supplied a valid
watermark. They are not a general temporal-logic language, do not nest, and do
not create unbounded per-event state. Wall-clock service-level objectives and
distributed clock synchronization remain outside this contract.
