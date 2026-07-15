# AWS conformance subsystem design

For the compact mental model and current status, read
[AWS implementation and conformance](AWS.md). This document is the detailed subsystem
design.

This document turns Judy's AWS authority policy into a standalone subsystem.
Its goal is to make every emulated AWS behavior and every system-correctness
verdict traceable, reproducible, and appropriately narrow. Judy emulates AWS;
it does not invent the AWS contract.

This subsystem has an intentionally separate external calibration tier. Normal
Judy scenarios and CI never connect to an AWS account: clients connect to
Judy's local AWS-compatible endpoint. Only an explicit developer conformance
command may use provider credentials, and its sanitized output becomes reviewed
input rather than a runtime dependency. See the [execution boundary](EXECUTION_BOUNDARY.md).

The source policy is defined in
[`AWS_MODEL_AUTHORITY.md`](AWS_MODEL_AUTHORITY.md). This document covers the
mechanics Judy should build around it.

## Correctness claims are separate

```mermaid
flowchart LR
    M["Model-conformant<br/>shape and traits"] --> P["Protocol-conformant<br/>wire bytes"]
    P --> S["SDK-conformant<br/>real client projection"]
    S --> A["AWS-observed<br/>bounded live comparison"]
    A --> X["System-correct<br/>durable decision and recovery"]
```

The arrows are required evidence dependencies, not implication shortcuts. A
system scenario can pass while Judy still has an unrelated S3 protocol defect.
Likewise, a perfectly encoded AWS response does not prove that the system under
test made the right durable decision. Evidence and verdicts must name the layer
they cover.

Judy should expose these claim labels:

- `model-conformant`;
- `protocol-conformant`;
- `sdk-conformant`;
- `aws-observed`;
- `system-correct`.

“AWS-compatible” without a capability, source revision, and claim layer is too
broad to be a valid verdict.

## Inputs and independence

Judy triangulates views that catch different mistakes:

```text
              pinned AWS Smithy model
                    /        \
                   v          v
        normalized surface   protocol vectors
                   |          /        \
                   v         v          v
             Judy boundary Go SDK   second projection
                   \         |          /
                    \        v         /
                     +-- differential --+
                              |
                              v
              selected external calibration cases
```

The generated SDKs are not independent service authorities; they generally
derive from the same AWS model. They are independent *implementations of the
projection*, which is still useful for finding Judy serializer, endpoint, and
generator-specific mistakes. An explicitly run AWS-account comparison is the
deployed-behavior oracle, but its scope must be bounded by account, region,
partition, date, and policy. It is not part of ordinary verification.

## Proposed standalone layout

```text
conformance/
├── README.md
├── schemas/
│   ├── source-lock-v1.schema.json
│   ├── manifest-v1.schema.json
│   ├── vector-v1.schema.json
│   ├── divergence-v1.schema.json
│   └── live-evidence-v1.schema.json
├── sources.lock.json
├── sources/
│   ├── aws-api-models/
│   │   ├── s3-2006-03-01.json
│   │   ├── LICENSE
│   │   └── NOTICE
│   └── smithy-protocol-tests/
├── aws/s3/
│   ├── manifest.json
│   ├── surface.lock.json
│   ├── vectors/
│   ├── divergences/
│   └── live/
└── sdk/go/
    ├── go.mod
    ├── go.sum
    ├── harness_test.go
    └── generated_s3_contract_test.go

crates/judy-conformance/
└── src/
    ├── manifest.rs
    ├── provenance.rs
    ├── projection.rs
    ├── vectors.rs
    ├── drift.rs
    └── lib.rs
```

Judy owns these artifacts and toolchain pins. A SUT adapter may report the
client SDK version used by its system, but that dependency file is not Judy's
source lock.

## Source lock and offline reproducibility

Ordinary CI must not depend on mutable remote content. Judy should vendor the
selected AWS model and protocol fixtures under their source licenses, then lock:

- repository URL;
- full commit SHA;
- upstream path and Git blob identity where available;
- content SHA-256;
- vendored path;
- license and notice provenance;
- Smithy language and toolchain versions;
- each generated SDK module/runtime version and package checksum.

The initial S3 snapshot pins the upstream model URL and digest but does not
yet vendor or parse the model. Its test protects the declared AWS-boundary operation
surface and rejects a floating model URL. Full byte verification is the next
gate; the current record must not be described as an offline model proof.

## Complete surface classification

The service model contains more operations than Judy intends to implement.
Ignoring them entirely would make new AWS APIs invisible. A generated
`surface.lock.json` should classify every operation in the pinned service model:

- `modeled` — wire and semantic behavior implemented;
- `wire-only` — correctly encoded/decoded but no provider state model;
- `explicitly-unsupported` — intentionally outside scope;
- `unreviewed` — new or changed and always a failing state.

For each implemented operation the fingerprint includes:

- HTTP method, URI, query, header, label, and payload bindings;
- complete request and response shape closure;
- required members, constraints, enums, and defaults;
- XML names, namespaces, flattening, and wrapping;
- success status, modeled errors, and error status codes;
- checksum, authentication, endpoint, and service customization traits.

This is why operation-name coverage alone is insufficient. An operation can
remain present while a new required member or checksum trait changes its
contract.

## Canonical protocol vectors

Vectors are generated from the pinned projection and reviewed into the repo.
Each vector records:

- source ID and relevant Smithy shape IDs;
- typed SDK input;
- canonical HTTP method/path/query/headers/body;
- response status/headers/body or modeled error;
- normalized Judy request and semantic transition;
- comparison rules for declared nondeterminism;
- the manifest, source, generator, and SDK digests that produced it.

XML is compared as a namespace-aware infoset, not as an arbitrary string.
Header names are case-insensitive and query order is normalized, but modeled
content is never ignored merely to make a golden file pass.

Every implemented operation ultimately requires:

1. generated-SDK request serialization;
2. generated-SDK response/error deserialization;
3. Judy request parsing;
4. Judy response/error rendering;
5. semantic state transition where applicable;
6. malformed, bounded-input, and checksum-negative cases;
7. all modeled errors that a declared consumer relies on for classification.

## Exact SDK harness

Judy should own a tiny Go module pinned to the same S3 SDK version as the
declared consumer oracle. A custom `http.RoundTripper` captures the request and
returns a vector response without network access:

```text
typed Go SDK input
        |
        v
SDK serializer -> capturing transport -> compare request vector
                                      -> return response vector
                                      -> SDK deserializer
                                      -> compare typed output/error
```

Use fixed dummy credentials, a fixed region, path-style routing, disabled SDK
retries for single-exchange vectors, and explicit normalization of signing
timestamps/request IDs. A separate SDK-to-Judy test proves that Judy's local endpoint
accepts that projection. Keeping the two tests separate distinguishes an SDK
projection error from a Judy server error.

## External AWS calibration tier

An explicitly invoked developer command runs selected cases through the same
SDK against Judy and a dedicated AWS account. This is the only planned provider
connection; ordinary `judy run`, local emulation, and CI cannot select it.
Compare semantics rather than unstable byte-for-byte responses:

- SDK success/error type and Smithy error code;
- relevant HTTP status and response members;
- independently read provider state;
- CloudTrail or another durable event where commit evidence matters;
- convergence timing within a declared bound;
- cleanup and final leak scan.

Only declared nondeterminism is normalized: request IDs, timestamps, generated
bucket suffixes, owner IDs, and response ordering where the contract does not
define order. A semantic difference becomes a versioned, expiring divergence
record with risk, evidence digest, and tracking issue. It is never hidden in a
normalizer.

External calibration must require a dedicated account/role, account and region
allowlists, unique ownership tags, request/resource/duration budgets,
sanitized evidence, cleanup after failure, and an independent leak scan.
`Leaked` remains non-green.

## Model update workflow

The only networked update path should be explicit:

```text
judy conformance update aws-s3 --revision <full-sha>
        |
        +-- fetch and verify licenses/provenance
        +-- normalize complete surface
        +-- diff operations/shapes/members/traits/endpoints
        +-- regenerate vectors and SDK contracts
        +-- write review report
        `-- never auto-accept
```

CI re-runs generation into a temporary directory and byte-compares it with the
checked-in output. A changed implemented shape fails. A changed unsupported
shape still requires acknowledgement. New or unclassified content is
`unreviewed` and fails.

## Planned gates

```text
just conformance-source-check
just conformance-generate-check
just conformance-vectors
just conformance-sdk-go
just conformance-offline
just conformance-live-s3       # manual/scheduled, credentialed
just conformance-update-s3 REV=<full-sha>
```

`just ci` should eventually include the complete provider-disconnected gate.
External AWS calibration remains manual or scheduled and must not make
credentials a prerequisite for ordinary pull-request validation or local
verification.

## Delivery stages

| Stage | Deliverable | Claim enabled |
|---|---|---|
| C0 — present | Pinned S3 source metadata, declared operation/gap manifest, manifest-to-code test | Source and current limitations are reviewable; no full model-conformance claim |
| C1 | Vendored source/license/notice, JSON Schemas, byte/digest validation | Offline provenance is reproducible |
| C2 | Smithy projection loader, complete surface lock, change classifier | Model-shape and binding drift is mechanically detected |
| C3 | Canonical REST-XML vectors and Judy parser/renderer parity | Scoped protocol-conformance claims |
| C4 | Judy-owned pinned Go SDK harness plus second projection checks | Scoped SDK-conformance claims |
| C5 | Separately invoked S3/IAM/network AWS calibration and expiring divergence registry | Bounded AWS-observed claims |
| C6 | Evidence identity in readiness, checkpoints, replay, and verdicts | System-correctness claims are cryptographically tied to the authority bundle |

## Immediate work before scoped S3 conformance

The source audit makes these corrections implementation work, not optional
polish:

1. return modeled 204 responses for both delete operations;
2. validate required request checksums on modeled configuration writes;
3. implement or deliberately avoid the `us-east-1` already-owned compatibility
   branch in an ambiguity scenario;
4. represent current default SSE-S3 behavior;
5. return the modeled `CreateBucket` `Location` header and validate the region
   shape/legacy aliases;
6. reject unsupported non-default members instead of silently dropping them;
7. replace invented `HeadBucket` error detail with tested SDK/live behavior;
8. move all observed configuration state into the deterministic world,
   checkpoint, and replay hash rather than an unauthenticated side map;
9. add a retry-disabled SDK case to distinguish client-internal retries from
   system retry behavior;
10. include model, manifest, vector, generator, and SDK identities in Judy
    readiness and evidence.

Until those are complete, the initial vertical slice remains a useful
engine/recovery experiment against a declared partial S3 boundary—not an AWS S3
conformance certification.
