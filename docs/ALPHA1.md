# Alpha 1 — AWS-first IaC verification

> **Experimental:** Alpha 1 is the name of Judy's first completed bounded
> behavior envelope. It is not a stable API release, a production certification,
> or a claim of general S3 or AWS compatibility.

## Acceptance statement

> Praxis creates one S3 bucket against Judy's AWS emulator. Judy loses the first
> successful `CreateBucket` response *after* committing the bucket. At every
> declared process-stop boundary, Judy recovers to either a validated PASS or a
> typed no-repeat non-green result. The green path observes Praxis recover
> without a duplicate, independently verifies Judy's emulated AWS state and
> public Praxis state, cleans up, and emits a replayable proof. Any gap,
> ambiguity, corruption, or cleanup failure is non-green.

Alpha 1 is one defensible vertical slice, not a small version of every future
Judy feature. AWS is the first-class provider; Praxis is the first system under
test (SUT). It is the first concrete instance of Judy's
[JIT AWS product boundary](JIT_AWS.md): a run-scoped environment with exactness
claimed only for the declared S3 behavior envelope.

## Build order

```mermaid
flowchart LR
    L["Three SQLite authorities<br/>restore + replay"] --> S["Durable supervisor"]
    B["AWS base<br/>request lifecycle"] --> C["S3 CreateBucket<br/>state + protocol"]
    S --> F["Journaled<br/>response-loss fault"]
    C --> F
    P["Praxis SUT adapter"] --> R["Long-running<br/>verification run"]
    F --> R
    R --> O["Human result<br/>JSON proof"]
    R --> X["Cleanup +<br/>crash matrix"]
```

Each box is a small boundary with its own tests. Later boxes may depend on
earlier ones; they must not reach through them.

Alpha 1 is implemented for this exact local envelope. `just alpha1` runs the
clean and faulted public cases. `just alpha-crash-matrix` exercises 16 joined
process boundaries and requires either recovered PASS or a typed no-repeat
non-green result. The checklist describes only that bounded claim; it is not a
claim of general S3 or AWS compatibility.

## Public prerequisites

The standalone Judy checks do not require Praxis. The two joined Alpha commands
do: start the [Praxis](https://github.com/shirvan/praxis) local stack using its
published setup instructions and confirm its Restate ingress is healthy at
`http://127.0.0.1:8080`. The Praxis containers must also be able to resolve
`host.docker.internal` to the host running Judy's process-scoped S3 endpoint.
This commonly exists on Docker Desktop; Linux container setups may need an
explicit host-gateway mapping.

Run the commands from the Judy repository root only after those prerequisites
are satisfied:

```sh
just alpha1
just alpha-crash-matrix
```

These recipes never use an AWS account. Failure to reach the independently
started Praxis stack is a missing SUT prerequisite, not a Judy verification
result.

## MVP checklist

### 1. Durable run ledger

- [x] Keep three purpose-specific SQLite authorities: AWS operations/effects,
  scenario decisions, and joined orchestration facts. The terminal proof joins
  them; no database reaches through another's private schema.
- [x] Use transactions, foreign keys where relationships exist, WAL/FULL sync,
  immutable manifests, and hash-chained checkpoints.
- [x] Bind run, scenario source, model authority, endpoint, resource, and prior
  checkpoint identities; reject unsupported schemas. Judy does not yet carry
  migrations for this unpublished format.
- [x] Reopen fresh Janet/AWS/Praxis adapter state without replaying consumed
  effects; ambiguous intent/attempt states remain non-green.
- [x] Export a bounded portable JSON proof; SQLite remains recovery machinery.

### 2. Reusable AWS base

- [x] Separate transport, protocol projection, operation state, fault boundaries, and normalization into bounded modules.
- [x] Give requests stable identities and explicit transition, commit, intent,
  attempt, connection-close, and outcome phases.
- [x] Retain bounded request allocation/transition evidence while exposing only typed semantic facts to Janet.
- [x] Keep sockets, HTTP/XML, credentials, connection effects, and commit mechanics in Rust.
- [x] Keep scenario matching and semantic fault selection in Janet; Janet has no I/O or execution authority.

The AWS base is shared across AWS services. Service modules supply Smithy-backed
shapes and operation semantics; they do not create new runners or proof systems.

### 3. Narrow S3 emulator

- [x] Implement the declared REST-XML `CreateBucket` success, committed state, already-owned retry, and relevant errors.
- [x] Add only the location/versioning/tagging/encryption and exact empty cleanup behavior Praxis needs.
- [x] Expose fresh Judy-owned inspection and complete journal replay.
- [x] Add Praxis's exact empty cleanup companion: empty version/current-object
  listings plus durable `DeleteBucket`, without claiming objects, pagination,
  `DeleteObjects`, or non-empty deletion behavior.

### 4. One semantic fault

- [x] Match the first declared `CreateBucket` `afterCommit` event in Janet.
- [x] Have Rust validate capability and occurrence, then record intent before losing the response.
- [x] Record committed transition, attempt, and an outcome only after Hyper observes a zero-byte close.
- [x] On restart, audit those records; consumed or ambiguous effects never mint another executor.

### 5. Praxis SUT adapter

- [x] Configure Praxis to use Judy's local AWS endpoint and submit one resource through public HTTP.
- [x] Capture one contiguous public event prefix closed by Praxis `Count`; logs are not authoritative.
- [x] Normalize strict Praxis DTOs without importing Praxis internals or putting SUT policy in Judy-AWS.
- [x] Keep the lifecycle narrow: configure, Apply, Ready, reconcile, normal delete, Deleted.

### 6. Supervised run and output

- [x] Supervise the bounded run through reconciliation and resume only acknowledged phases.
- [x] Default to a human result naming the tested lifecycle, recovery path, fault, cleanup, authorities, and proof.
- [x] Publish deterministic bounded JSON containing the retained AWS/Praxis facts, identities, hashes, and evidence paths.
- [x] Make timeouts, event gaps, ambiguous effects, corrupt authority, and incomplete cleanup non-green.

## Required Alpha 1 runs

| Run | Required result |
|---|---|
| Clean control | Praxis reaches `Ready`; exactly one bucket; no effect applied. |
| Lost response | One post-commit loss; Praxis recovers; exactly one bucket. |
| Praxis does not converge | Bounded non-green result with useful last evidence. |
| Corrupt/truncated ledger | Refuse restore before accepting new evidence. |
| Judy crash matrix | Restored state equals control, or ambiguity is explicit non-green. |
| Cleanup failure | Preserve evidence and return non-green. |

The exact orchestration and AWS rows are listed in the
[Alpha joined crash matrix](ALPHA_CRASH_MATRIX.md). Green rows must reopen
without changing proof bytes or durable counts. Non-green rows must repeat the
same typed explanation without repeating work or publishing a proof.

## Exit criteria

Alpha 1's declared envelope is complete only when `just alpha1` can run the
clean and faulted cases from a fresh Judy checkout against an independently
started compatible Praxis stack, and automated tests demonstrate all of the
following:

1. Judy-AWS component recovery equals uninterrupted authority, while every
   joined green row satisfies the same complete Alpha terminal validators;
2. the response-loss effect occurs at most once across every named crash-matrix point;
3. raw AWS input, normalized events, scenario decisions, effect records, independent
   observations, cleanup, and the final verdict form one inspectable proof;
4. the human result explains a failure without reading JSON, while JSON remains
   deterministic and suitable for CI;
5. AWS protocol/semantic gaps and missing Praxis evidence fail closed;
6. each component has focused module documentation, `why` comments at subtle
   correctness boundaries, and a small direct test or example.

## Explicitly deferred

- AWS service breadth beyond the minimum S3 slice.
- External AWS-account calibration, IAM, networking, and multi-account
  emulation.
- Terraform/OpenTofu, Pulumi, CloudFormation, and other SUT adapters.
- Azure, Google Cloud, and a speculative cross-cloud `CloudProvider` trait.
- General adapter SDKs, distributed workers, and dashboards.
- Broad temporal operators, performance tuning, and prebuilt on-disk Janet images.

Provider names, authority identities, event namespaces, and the SUT boundary
leave room for future clouds and IaC tools. Alpha 1 does not implement abstractions
for systems Judy has not learned from yet.
