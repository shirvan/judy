# JIT AWS product boundary

Judy is an experimental, run-scoped AWS testing, verification, and expert
system for infrastructure as code. “Experimental” applies even to a completed
bounded envelope: public APIs may change, service coverage is narrow, and Judy
is not a production certification authority. Its product question is:

> Within a declared AWS behavior envelope, does this IaC produce the intended
> infrastructure, and does its engine behave correctly through faults, drift,
> retries, ambiguous outcomes, and reconciliation?

Judy creates only the AWS surface needed to answer that question. It is not a
persistent local cloud for application development, and breadth or uptime is
not a goal by itself.

“AWS surface” means a local AWS-compatible endpoint and emulated state owned by
Judy. The IaC system is configured to send its AWS SDK traffic there; ordinary
verification sends no request to an AWS account and never falls through to an AWS
account. Separately invoked developer calibration may compare selected behavior
with recorded AWS observations. That workflow supplies evidence to Judy but is
not part of a verification run. See [where Judy runs](EXECUTION_BOUNDARY.md).

## A just-in-time verification run

```mermaid
flowchart LR
    I["IaC + explicit claims<br/>and run policy"] --> E["Resolve required services,<br/>operations, and assurance"]
    E --> B["Boot run-scoped AWS namespace<br/>and Janet machines"]
    B --> X["Exercise the IaC engine<br/>with faults and drift"]
    X --> V["Reconcile observations<br/>against reference models"]
    V --> P["Verdict + replayable proof<br/>or explicit non-green result"]
    P --> T["Clean up and retire<br/>the run environment"]
```

A run starts from an IaC program, the system-under-test adapter, and explicit
claims about intended state and recovery. Judy determines the smallest declared
AWS surface the experiment needs, starts a fresh run-scoped namespace, exercises
the system, and retires the namespace after cleanup. The run ledger is durable
enough to survive a Judy restart; that is recovery machinery for the experiment,
not a durable developer account. The portable proof may outlive the run.

Judy cannot infer every human intention from IaC alone. Missing or conflicting
claims are ambiguity to report, not permission to invent a favorable meaning.
The expert-system layer should help formulate and test claims, while keeping the
accepted claims visible in the final evidence.

## Long-lived machines, ephemeral environment

During a run, Janet machines may remain alive for minutes or hours as
service-shaped reference models. They retain the logical context needed to
reason about attempts, delayed transitions, observed drift, sticky invariants,
and completion. They are long-lived relative to an API request, but ephemeral
relative to a development environment.

```mermaid
flowchart TB
    SUT["IaC system under test"] -->|"AWS SDK traffic"| R["Judy local AWS endpoint"]
    R -->|"bounded semantic events"| J1["Janet service/model machine"]
    R -->|"bounded system events"| J2["Janet orchestration/claim machine"]
    J1 -->|"transitions and fault proposals"| R
    J2 -->|"invariants and completion"| R
    R --> L["Durable run ledger"]
    L -.->|"restore into fresh machines"| J1
    L -.->|"restore into fresh machines"| J2
```

The diagram shows logical roles, not a requirement for one operating-system
process per AWS service. Judy may partition or combine machines as measurements
justify, provided their state, identities, and evidence remain isolated.

The Rust/Janet boundary is deliberate:

- Rust owns HTTP and AWS protocol projection, sockets, credential parsing,
  durable event/snapshot storage, commit points, ordering, budgets, effect
  authorization, cleanup, worker replacement, and the final pass gate.
- Janet owns the bounded, run-scoped AWS service state machines and their
  semantic transitions, plus scenario composition, invariants, completion
  rules, and selection of already-declared semantic faults.

Janet is the programmable specification layer, not an AWS-facing server with
ambient language authority. A crashed or replaced machine is restored from
authoritative evidence into a fresh restricted runtime; its heap is never the
proof. The language restriction and process replacement model are not a claim
of operating-system sandboxing; see the [security policy](../SECURITY.md) for the
current trust boundary.

## Exactness is declared, not implied

Judy should behave exactly like AWS where it claims exactness, but only inside a
reviewed **behavior envelope**. An envelope identifies at least the service and
operation, supported shapes and members, protocol/model revisions, relevant
region or account assumptions, lifecycle semantics, observable alternatives,
and available fault phases.

Inside that envelope, protocol and semantic differences are defects. Outside
it, Judy must fail loudly: reject the request, mark the capability unsupported
or divergent, or make the run non-green. It must not accept an unfamiliar
member, fabricate a plausible transition, or silently turn a fallback result
into an AWS correctness claim.

This scoped exactness is what makes depth useful. A small portfolio can
confidently test create/update/delete behavior, dependency ordering, retries,
post-commit ambiguity, eventual convergence, externally introduced drift, and
cleanup without pretending to implement every API of every service.

## Assurance attaches to each claim

Judy does not have one global “AWS compatible” badge. Every relied-on capability
carries the states defined by the
[AWS authority policy](AWS_MODEL_AUTHORITY.md):

| Assurance state | What a verdict may say |
|---|---|
| `modeled` | The behavior is projected from pinned public models/specifications; this alone is not execution evidence. |
| `sdk-verified` | A pinned generated AWS SDK exercised the declared wire behavior with exact assertions. |
| `live-verified` | The capability was also compared with recorded AWS behavior in the stated account/region/time scope. |
| `partial` | Only the named subset is usable; the remainder must be rejected or excluded from a green claim. |
| `known-divergence` | Judy differs from its authority; a dependent run cannot be green. |
| `unsupported` | The behavior is outside Judy's envelope and cannot support a verdict. |

A run verdict then adds a separate system claim: the IaC engine satisfied the
declared invariants under the exercised clean, fault, drift, retry, or recovery
schedule. Passing an IaC scenario does not upgrade the underlying AWS assurance
state, and AWS conformance does not by itself prove the IaC system correct.

## Moto's role

Moto remains useful as a fast comparator and a temporary fallback while Judy's
service portfolio grows. Differential runs can reveal useful questions, and a
fallback can keep a non-verifying development or plumbing test moving.

Moto is never a source of AWS truth or proof for a Judy verdict. If an explicitly
non-verifying plumbing test routes a request to Moto because Judy does not
implement it, every claim that depends on that request is unverified and cannot
be green. An ordinary Judy verification never uses Moto as an implicit
fallback. Moto and Judy
agreeing only shows that two implementations agree; it does not establish what
AWS does. Pinned AWS models and specifications, official SDK projections, and
bounded recorded AWS observations remain the authority chain. Recording a new
provider observation is separate developer conformance work, not verification
traffic.

Judy may therefore replace Moto for selected Praxis integration tests as those
service envelopes become deep enough. It need not replace Moto wholesale, and
it should not chase broad mock coverage merely to do so.

## Product test

A proposed feature belongs in Judy when it materially improves the answer to
the run question: stronger AWS fidelity within a declared envelope, better
observations, sharper claims, controlled fault or drift experiments, recovery
soundness, clearer counterexamples, or more trustworthy proof.

Persistent user accounts, general application hosting, broad console parity,
and a persistent local-cloud compatibility race are outside the product boundary.
Durability, long-running workers, and emulation exist only to make bounded
verification experiments trustworthy.
