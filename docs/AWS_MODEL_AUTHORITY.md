# AWS API authority and conformance

For the compact mental model, read [AWS implementation and conformance](AWS.md). This
document is the detailed source, conflict-resolution, and capability policy.

Judy must not decide what AWS means by comparing a system under test with a second
hand-written implementation. That would only prove that two implementations
share an assumption. Every AWS claim instead traces to a pinned public AWS
Smithy model, the specifications that define how that model is interpreted,
documented service semantics, and—where the published contract is ambiguous or
deployment-sensitive—recorded observations from separately invoked AWS-account
calibration.

These observations are checked-in source evidence. Ordinary Judy verification
does not contact an AWS account; the explicit calibration workflow is described
in the [execution boundary](EXECUTION_BOUNDARY.md).

This policy applies to request parsing, response encoding, errors, endpoints,
authentication, authorization, state transitions, and fault injection.

## The authority chain

```mermaid
flowchart TD
    A["Pinned AWS service Smithy JSON AST<br/>shapes, members, operations, traits"]
    B["Smithy and AWS specifications<br/>HTTP bindings, protocol, auth, endpoints"]
    C["AWS service documentation<br/>semantic and regional exceptions"]
    D["Generated SDK projection<br/>executable client oracle"]
    E["Recorded AWS observations<br/>separate calibration"]
    F["Judy normalized capability manifest"]
    G["Generated/parity tests and scenarios"]
    H["Scoped correctness verdict"]

    A --> F
    B --> F
    C --> F
    D --> G
    E --> G
    F --> G
    G --> H
```

No box is a substitute for all the others:

- the service model defines the public API contract but cannot describe every
  distributed-system observation or legacy regional exception;
- Smithy AWS Core defines shared traits, not the operations of an AWS service;
- an SDK demonstrates one generator's interpretation of the model, not an
  independent AWS contract;
- documentation supplies service semantics but is not a complete
  machine-readable wire model;
- external AWS calibration proves an observed behavior in a particular account,
  region, and time, not every allowed behavior;
- Judy's own model is an implementation under test and is never its own oracle.

## Normative and corroborating sources

| Source | Role | Pinning rule | What it establishes | What it does not establish |
|---|---|---|---|---|
| [`aws/api-models-aws`](https://github.com/aws/api-models-aws) | **Primary API contract** | Git commit plus file SHA-256 | Service, operations, shapes, members, constraints, errors, HTTP bindings, protocol/auth/checksum traits | Undocumented deployed quirks, account policy, timing, or distributed convergence |
| [Smithy 2.0 specification](https://smithy.io/2.0/spec/) | **Normative model semantics** | Published major specification and exact referenced page | Shape/trait meaning, validation, HTTP binding and JSON AST interpretation | AWS service-specific behavior |
| [AWS Smithy specifications](https://smithy.io/2.0/aws/) | **Normative AWS protocol semantics** | Exact protocol/customization pages | AWS Core, REST-XML, SigV4, endpoint, IAM and S3 customization behavior | The service's operation inventory |
| [AWS API Reference](https://docs.aws.amazon.com/AmazonS3/latest/API/Welcome.html) and User Guide | **Normative service semantics** | URL plus observation/review date | Documented status codes, regional exceptions, defaults, constraints, and error meaning | A stable machine-readable snapshot of the complete contract |
| [AWS Service Authorization Reference](https://docs.aws.amazon.com/service-authorization/latest/reference/list_amazons3.html) | **Normative IAM vocabulary** | URL plus review date | Actions, resource types, dependent actions, and condition keys | Evaluation of a particular account's complete policy graph |
| Pinned generated AWS SDK | **Executable projection** | Module/package version, dependency checksum, and release date | Serialization/deserialization and endpoint behavior a real client will exercise | An independent source; official SDKs are generated from AWS models |
| A second official SDK/model projection | **Differential corroboration** | Exact release/model revision | Generator-specific discrepancies and broader protocol fixtures | Independent semantics when it derives from the same AWS model |
| Recorded external AWS exchange | **Deployment oracle** | Account class, region, date, request identity, model/SDK revision, sanitized evidence | What a separate calibration observed AWS accept, return, emit, and converge to in that scope | Runtime verification traffic or universal behavior across time, regions, partitions, or account policies |

Mocks such as Moto and LocalStack, hand-written HTTP, blog posts, and memory are
useful comparison inputs but are not authorities for a Judy verdict.

## Why `aws-core.html` was not enough

[`aws-core.html`](https://smithy.io/2.0/aws/aws-core.html) defines shared traits
such as `aws.api#service`, ARN metadata, and request checksum behavior. It does
not enumerate S3 operations or their input/output shapes. Since June 2025, AWS
has published definitive Smithy JSON ASTs for all public services daily in
[`aws/api-models-aws`](https://github.com/aws/api-models-aws). Judy therefore
uses the public service model directly as its first authority, rather than
reverse-engineering a model from an SDK.

## Conflict resolution

Sources can disagree because they were released at different times, describe
different layers, or document a deliberate compatibility exception. Resolve a
conflict in this order:

1. Confirm that the service model commit, SDK release, documentation review,
   and live observation describe the same time window.
2. Use the pinned service model for shapes, bindings, traits, and modeled
   errors.
3. Apply the selected Smithy protocol and AWS customization specifications.
4. Apply explicit service documentation for semantic, regional, or legacy
   exceptions. Record the exception beside the affected capability.
5. Use generated SDK protocol tests or client exchanges to check Judy's wire
   interpretation.
6. Use a controlled, separately invoked AWS-account calibration to resolve
   remaining ambiguity. Keep
   the sanitized request/response and provider evidence; do not silently edit
   the Judy behavior from an anecdotal observation.
7. If the conflict remains unresolved, the capability is `inconclusive` or
   `unsupported`. Judy must not produce a passing verdict for it.

## AWS capability conformance record

Each Judy AWS service surface has a machine-readable manifest under
`conformance/aws/`.
The manifest records:

- the AWS service model repository, commit, path, SHA-256, service version, and
  selected protocol;
- the specification and service-documentation sources used to interpret it;
- generated SDK versions used as executable client oracles;
- every claimed operation and its HTTP binding and modeled success code;
- support at the **shape, member, error, and trait** level—not merely an
  operation-name checkbox;
- unsupported members that are rejected and any members still silently
  ignored;
- known divergences, deliberate omissions, and the tests/live observations
  supporting the claim.

An operation is not “supported” merely because Judy recognizes its URI. For
example, `PutBucketEncryption` includes multiple modeled members and checksum
requirements. Parsing one encryption algorithm while discarding the remaining
members is partial support and must be labeled that way.

Positive wire tests must use a generated AWS SDK or an official Smithy protocol
fixture. Hand-assembled HTTP remains valuable for malformed, adversarial, and
faulted requests, but cannot be the only positive conformance proof.

## Capability states

| State | Meaning |
|---|---|
| `modeled` | Normalized from the pinned model/specification, but not yet executed |
| `sdk-verified` | Exercised through the pinned generated SDK with exact wire assertions |
| `live-verified` | Also compared by external calibration with a recorded AWS observation in the declared scope; this is historical evidence, not a runtime connection |
| `partial` | Judy implements a declared subset; unsupported input fails closed where possible |
| `known-divergence` | Judy behavior differs from the authority and cannot support a passing claim |
| `unsupported` | Outside the local emulator's declared capability; scenarios cannot claim it |

“Known divergence” is not a waiver. It is a visible failing capability that
prevents false confidence while implementation catches up.

## Initial S3 conformance snapshot

| Item | Pinned value |
|---|---|
| Service | Amazon S3, bucket lifecycle subset |
| Public model | `aws/api-models-aws` commit `56c1055a791ddd2c85cf079ce0d3efafbba642e0` |
| Model path | `models/s3/service/2006-03-01/s3-2006-03-01.json` |
| Model SHA-256 | `41b2ec5934cd473302a20b1ab16bb1ff6c965886bb39642c6ef81c0e9f458109` |
| Service version | `2006-03-01` (this is not an immutable model revision) |
| Protocol | `aws.protocols#restXml` over HTTP/1.1 |
| S3 customization | path-style routing for Judy's loopback endpoint; unwrapped XML output where modeled |
| Initial Go client oracle | `github.com/aws/aws-sdk-go-v2/service/s3` v1.96.4, module checksum `h1:4ExZyubQ6LQQVuF2Qp9OsfEvsTdAWh5Gfwf6PgIdLdk=` |
| Smithy runtime | `github.com/aws/smithy-go` v1.27.1, module checksum `h1:4T340VFndXtADGF52gYa1POyL7s9E4Z1OeZ1hCscIw8=` |
| Scope | Create/Head/Delete bucket; exact empty `ListObjectVersions`/`ListObjectsV2`; location, versioning, tagging, and encryption configuration (`ListBuckets` remains unsupported) |

The normalized initial record is
[`../conformance/aws/s3-initial-v1.json`](../conformance/aws/s3-initial-v1.json).

## Known initial-snapshot gaps

The existing generated-SDK vertical slice proves that one client and Judy can
complete one recovery scenario. It does **not** make Judy's local emulator generally S3
conformant. The authority audit found these declared gaps:

| Priority | Gap | Consequence |
|---|---|---|
| P0 | required checksums on the three modeled `PutBucket*` configuration calls are not validated | Judy can accept corrupted input, undermining transport fault tests |
| P0 | recreate of an already-owned bucket always returns 409, while `us-east-1` has a documented legacy 200/reset behavior | An ambiguity scenario would exercise a Judy-specific branch in that region |
| P0 | Judy models a newly created bucket as having no encryption, while current S3 reports default SSE-S3 (`AES256`) | Emulated state and reconciliation behavior can diverge from the recorded AWS behavior |
| P1 | `CreateBucket` only partially validates `LocationConstraint` | Regional input semantics remain incomplete |
| P1 | the pinned Go SDK oracle exercises only the two exact empty listings and `DeleteBucket`; other Provision calls still use hand-built loopback tests | The cleanup triplet has client-projection evidence, but the broader companion does not yet have a generated-SDK conformance claim |
| P1 | object and version storage, delete markers, `DeleteObjects`, and pagination are absent | The two cleanup listings prove only Judy's closed empty-bucket model; they are not general object APIs |
| P2 | authentication enforcement, full endpoint rules, virtual-host addressing, IAM evaluation, account/global namespace behavior, pagination, bucket naming, and tag limits are absent | Campaigns must not make claims about these capabilities yet |

The durable Provision companion now fails closed on unsupported expected-owner,
MFA, query, pagination, and REST-XML members. It returns exact empty cleanup
listings and a journaled 204 bucket deletion only because Judy's declared state
model contains no object, version, or delete-marker rows; the list calls expose
that modeled fact but are not durable deletion preconditions. It also returns
modeled 204 for tag deletion and a `Location` header for create. Remaining affected entries stay `partial`,
`known-divergence`, or `unsupported`, and Judy does not promote them to a broad
AWS-conformance claim.

## Model drift gate

Model upgrades are explicit reviewed changes, never a floating `main` fetch.
The intended gate is:

```text
pinned model + SHA-256
        |
        v
normalize selected operations/members/traits
        |
        v
diff checked-in conformance manifest
        |
        +-- no diff --> run protocol and scenario tests
        |
        +-- diff ----> fail; classify additions/removals/trait changes
```

A model update must flag changes to operations, required members, errors, HTTP
bindings, status codes, checksum/auth/endpoint traits, enum values, and
constraints. Updating the checksum without reviewing the normalized diff is
not sufficient.

## Primary references

- [AWS API Models repository](https://github.com/aws/api-models-aws)
- [AWS announcement of public definitive API models](https://aws.amazon.com/blogs/aws/introducing-aws-api-models-and-publicly-available-resources-for-aws-api-definitions/)
- [Smithy JSON AST](https://smithy.io/2.0/spec/json-ast.html)
- [Smithy HTTP bindings](https://smithy.io/2.0/spec/http-bindings.html)
- [AWS Core](https://smithy.io/2.0/aws/aws-core.html)
- [AWS REST-XML protocol](https://smithy.io/2.0/aws/protocols/aws-restxml-protocol.html)
- [S3 protocol customizations](https://smithy.io/2.0/aws/customizations/s3-customizations.html)
- [AWS authentication traits](https://smithy.io/2.0/aws/aws-auth.html)
- [AWS endpoint traits](https://smithy.io/2.0/aws/aws-endpoints-region.html)
- [AWS IAM traits](https://smithy.io/2.0/aws/aws-iam.html)
- [Amazon S3 API Reference](https://docs.aws.amazon.com/AmazonS3/latest/API/Welcome.html)
- [Amazon S3 service-authorization reference](https://docs.aws.amazon.com/service-authorization/latest/reference/list_amazons3.html)
