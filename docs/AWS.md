# AWS implementation and conformance

Judy must not define AWS behavior from memory or from its own implementation.
Every AWS capability traces to public AWS models and specifications, then gains
confidence from generated clients and bounded recorded provider observations.
Those observations come from a separately invoked developer conformance
workflow; ordinary Judy verification never connects to an AWS account. This page is
the short mental model; the detailed policy and subsystem design remain in
[model authority](AWS_MODEL_AUTHORITY.md) and
[conformance design](AWS_CONFORMANCE_DESIGN.md).

## The authority bundle

There is no single file that proves every AWS behavior. The sources answer
different questions and meet in one reviewed capability record.

```mermaid
flowchart TD
    M["Pinned AWS Smithy service model<br/>operations, shapes, traits"]
    P["Smithy + AWS protocol specs<br/>HTTP, REST-XML, auth, endpoints"]
    A["AWS API and authorization docs<br/>semantics, defaults, exceptions"]
    S["Pinned generated SDK<br/>executable wire projection"]
    L["Selected recorded AWS observations<br/>separate developer calibration"]

    M --> C["Judy capability manifest"]
    P --> C
    A --> C
    C --> T["Generated and parity tests"]
    S --> T
    L --> T
    T --> V["Narrow, evidence-backed claim"]
```

| Source | What it tells Judy | Its limit |
|---|---|---|
| Pinned AWS service model | Operations, complete shapes, errors, bindings, and traits | Not every deployed quirk or convergence behavior |
| Smithy/AWS specifications | How those shapes become HTTP, XML, signing, and endpoints | No service operation inventory by themselves |
| AWS API/IAM documentation | Defaults, regional exceptions, permissions, and service semantics | Not a complete immutable machine model |
| Generated AWS SDK | What a real client serializes and can decode | Usually derives from the same model; not an independent contract |
| Recorded AWS evidence | What a separate calibration observed in one account, region, and date | Not runtime verification traffic; not universal across policies, partitions, regions, or time |

Judy's own AWS implementation is never an authority. A passing system scenario also cannot
erase an unrelated protocol divergence. Claims stay separate: model, protocol,
SDK, AWS-observed, and system correctness.

## What exists now

The initial S3 snapshot is intentionally C0:

- the public `aws/api-models-aws` model is pinned by full commit and SHA-256;
- Smithy REST-XML, HTTP, S3 customization, auth, endpoint, and IAM sources are
  named;
- the initial Go SDK and Smithy runtime are pinned by version and checksum;
- twelve bucket-lifecycle operations list bindings, status codes, support state,
  and known gaps;
- a Rust test keeps that operation list synchronized with Judy's current local emulator surface.

The record is
[`../conformance/aws/s3-initial-v1.json`](../conformance/aws/s3-initial-v1.json).
Its name is a snapshot identifier, not a public API or Judy milestone.

This does **not** yet establish model or S3 conformance. The source model is not
vendored or mechanically projected, complete shape/member/trait coverage is not
generated, protocol vectors do not exist, and the known implementation divergences are
still non-green. The current code is foundation material for the layered AWS
stack, not an alternate scenario system.

## What comes next

| Stage | Mechanical addition | New claim it permits |
|---|---|---|
| C1 | Vendor attributed model/spec fixtures and validate bytes offline | Reproducible source provenance |
| C2 | Generate complete operation/shape/member/trait surface and drift report | Scoped model-conformance |
| C3 | Generate REST-XML requests, responses, errors, and negative vectors | Scoped protocol-conformance |
| C4 | Run a Judy-owned pinned SDK harness plus a second projection | Scoped SDK-conformance |
| C5 | Separately calibrate selected S3, IAM, and networking cases against an AWS account | Bounded AWS-observed behavior |
| C6 | Bind all source identities into evidence, replay, and verdicts | Auditable system-correctness claims |

Ordinary verification and CI remain provider-disconnected. Model updates are
explicit reviewed changes; CI must never float on a branch or silently accept a
changed checksum. The separate external calibration commands are credentialed,
budgeted, sanitized, and fail non-green on cleanup leaks.

## How Judy's AWS stack uses this

The conformance subsystem defines the wire boundary. Janet still owns the
scenario-specific reference model and correctness policy.

```mermaid
flowchart LR
    SDK["System's AWS SDK"] --> W["Judy local AWS endpoint<br/>generated/parity-checked wire"]
    W --> E["Normalized semantic event"]
    E --> J["Janet scenario<br/>model + claims"]
    J --> F["Bounded effect proposal"]
    F --> R["Rust authorization"]
    R --> W
    W --> O["Wire response / connection effect"]

    C["Pinned authority bundle"] -.-> W
    C -.-> E
```

Judy's local AWS endpoint should do only four things:

1. parse and render the declared AWS protocol exactly;
2. normalize each accepted request and provider observation into typed events;
3. expose narrow semantic fault surfaces such as losing a response after commit;
4. execute only effects that Rust validates against the scenario declaration.

Raw HTTP/XML, credentials, sockets, and connection faults remain in Rust. Janet
receives bounded semantic data such as operation, resource, phase, attempt, and
observed outcome. It decides expected transitions and assertions without gaining
network authority or duplicating SDK protocol logic.

When a capability is partial, divergent, or unreviewed, the local endpoint fails closed
or the verdict remains non-green. Unsupported input must not be silently treated
as verified behavior.

## Where to go deeper

- [AWS model authority](AWS_MODEL_AUTHORITY.md) — exact source priority,
  conflict resolution, capability states, current pins, and discovered gaps.
- [AWS conformance design](AWS_CONFORMANCE_DESIGN.md) — planned repository
  layout, source locks, projection generation, vectors, SDK harness, live tier,
  and update workflow.
- [Conformance records](../conformance/README.md) — rules for machine-readable
  locks and manifests.
