# Development standard

Judy optimizes for three things, in this order:

1. correctness as observed by AWS clients and the IaC system under test;
2. code a developer can read from top to bottom and explain;
3. performance where measurements show it matters.

Judy is mostly an I/O-bound state machine. A clearer extra allocation is usually
better than a clever abstraction. Hard bounds, deterministic behavior, and
honest failure are never traded for convenience.

## Tell one story per module

A module should answer one bounded question. Prefer several plainly named files
over a large `lib.rs` containing unrelated phases.

```text
aws/
├── request_context.rs    identify one accepted AWS request
├── protocol/             parse and render AWS wire protocols
├── state/                reusable AWS resource-state primitives
├── faults/               semantic AWS fault capabilities
└── services/s3/          S3-specific behavior built from those layers
```

These are review triggers rather than formatting laws:

| Size | Expected action |
|---:|---|
| Under 300 lines | Usually a comfortable bounded context. |
| 300–400 lines | Check whether the file still tells one story. |
| Over 400 lines | New behavior should normally begin in a focused module. |
| Over 600 lines | Record a split plan before adding another substantial concern. |

Functions should usually fit on one screen. Split by named domain operation, not
by arbitrary line count. Keep a transition together when splitting it would
hide its atomicity or failure behavior.

## Comment for top-to-bottom reading

Comments are part of Judy's design, not cleanup work after implementation.

Every production module should begin with `//!` documentation explaining:

- what bounded responsibility the module owns;
- why that responsibility lives here;
- trusted and untrusted inputs;
- invariants it preserves;
- failure and recovery behavior;
- the next component called in the data flow.

Public types and operations use `///` documentation. State transitions, crash
boundaries, protocol exceptions, and non-obvious AWS rules receive nearby
comments explaining **why** the code is shaped that way. A reader should not
need Git history to understand a safety decision.

Every Rust crate root enables `#![deny(missing_docs)]`. That compiler guardrail
is the floor, not the goal: a sentence that repeats a type name may satisfy the
lint while still failing a human reader. Private correctness helpers also need
short `why` comments when they encode ordering, authority, compatibility, or
failure semantics. Tests may be terser, but their names and setup should make
the defect they guard recognizable.

Do not narrate syntax such as “increment the counter.” Explain facts such as
“advance the cursor only in the transaction that records the observation, so a
restart cannot acknowledge unrecorded evidence.”

## Data-first interfaces

Interfaces should pass small, versioned values rather than expose the internals
of another component.

- Prefer concrete structs and enums to stringly typed maps in Rust.
- Prefer small pure Janet tables and functions for composable policy.
- Reject unknown fields at trust boundaries.
- Include identity, sequence, and authority with data that needs them.
- Keep raw observations separate from normalized events and derived decisions.
- Introduce a trait after a real second implementation demonstrates the seam;
  do not design a generic cloud interface from imagined requirements.

AWS behavior is first-class Judy functionality. Praxis, Terraform, and future
IaC tools are systems under test connected through adapters.

## Rust and Janet ownership

| Rust owns trusted mechanism | Janet owns composable policy |
|---|---|
| Files, sockets, HTTP, XML/JSON, credentials | Reference-model values and transitions |
| Smithy-derived structural validation | Scenario-specific semantic matching |
| Durable transactions and source cursors | Invariants and completion predicates |
| Effect authorization and execution | Bounded fault proposals |
| Resource limits and worker lifecycle | Pure explanation of decisions |
| Final verdict and proof construction | Reusable pure scenario helpers |

Put logic in Janet when it is pure, deterministic, bounded, and easier to
compose as data. Keep it in Rust when it crosses an authority boundary, parses
untrusted wire data, persists state, executes an effect, or can make the final
result green.

Do not implement the same policy twice. Rust validates that a Judy scenario proposal was
declared and bounded; it should not carry a second hand-written version of the
scenario model.

### Janet source and comments

`judy-vm` loads a fixed, identity-bound source sequence. Janet cannot choose or
load another module at runtime:

| Source | One bounded responsibility |
|---|---|
| `core.janet` | Pure JSON-compatible data, path, copy, and matching helpers |
| `scenario_rules.janet` | Scenario declarations, predicates, transitions, checks, and fault matching |
| `scenario_lifecycle.janet` | Per-case mutable reducer, rollback, event ingestion, and finalization |
| `bootstrap.janet` | Fixed Rust-callable entry points and semantic self-check |

Janet files begin with `#` comments naming that responsibility and its authority
limits. Comment public helpers and each non-obvious reducer phase, especially
copy/alias prevention, rollback, ordering, budgets, and proposal-versus-effect
boundaries. Explain why; do not translate each expression into English. A
scenario file should explain the behavior it verifies and any intentionally
unmodeled behavior through its presentation and nearby policy comments.

## Current bounded module map

The large pre-standard files have been split. Extend the owning module rather
than rebuilding these boundaries in a new runner or provider abstraction.

| Area | Current modules and ownership |
|---|---|
| `judy-core` | `identity`, `tape`, `checkpoint`, `error`; root only documents and re-exports |
| `judy-schema/scenario` | `declaration`, `expression`, `exchange`, `state`, `validation`; tests beside the boundary |
| `judy-vm` | machine/image lifecycle in the root, `recovery`, restricted `environment`, bounded `value_codec` |
| `judy-store` | connection policy, schema, record validation, authenticated fallback, terminal proof publication, small API values, and checkpoint ledger |
| `judy-aws` | typed `model`, diagnostic `ledger`, request projection, response rendering, server lifecycle |
| `judy` CLI/worker | short `main`, bounded line `protocol`, private `worker_server` |
| `judy` scenario path | orchestration plus `decision`, `durability`, `events`, `proof`, `recovery`, `terminal`, and worker-client contexts |
| Human result | finalized `scenario_report`, terminal/JSON `scenario_output`, deterministic `scenario_html` |

Split a file when the next feature naturally belongs to a new bounded context.
Preserve behavior with characterization tests before moving code.

## Review questions

- Can a new reader state this module's one responsibility?
- Does every authority or crash boundary explain its ordering?
- Is AWS client-visible behavior backed by a source and a negative test?
- Could this policy be a smaller pure Janet composition?
- Could this Rust interface be a smaller concrete value?
- Does failure remain non-green and leave enough evidence to diagnose?
- Is an optimization solving a measured problem rather than anticipating one?

## Make the change reproducible

Implementation is only one part of a completed change. Every handoff must let a
reviewer check the code, its documented meaning, and its public behavior. Follow
the short [verification handoff contract](VERIFY.md): give exact targeted and
full-gate commands, validate changed links and diagrams, and include one
copy-paste functional command with explicit expected observations.

A test name alone is not a functional demonstration, and a passing command is
not enough unless the reviewer knows which output distinguishes the intended
behavior from a false positive. State limits as carefully as successes.

## Human output is the default

Judy's primary result is read by the person judging an IaC system. Public
commands default to a compact outcome, scope, counts, and proof summary. A
self-contained HTML artifact carries the causal flow and full review context.
Versioned JSONL remains explicit with `-o json` for agents, tests, and pipelines.

Presentation is a view of finalized records. The terminal and HTML renderers
must not infer new facts, change lifecycle terminology, or independently compute
a verdict. See [human-first output](OUTPUT.md).
