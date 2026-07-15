# M5 portfolio entry gate

Judy remains experimental throughout M5. “Advertised envelope” below means a
precisely scoped capability backed by the listed local evidence; it does not
mean a stable public API, production support, or AWS-wide compatibility.

M5 begins by freezing the proof harness and selecting representative AWS
behavior envelopes. It does **not** begin by counting parsed operations. A
service enters Judy's advertised verification portfolio only after one narrow
client-visible lifecycle passes the same request, state, fault, recovery,
inspection, cleanup, and conformance contract already required of S3.

Alpha 1, M4's temporal differential gate, and the S3 control harness are green
for their declared local test envelopes. M5 is therefore at its first review
checkpoint: freeze the shared harness and its evidence vocabulary before adding
the narrow IAM Query-protocol slice. No IAM behavior is implemented or
advertised yet.

## Why these services

The portfolio samples protocol and lifecycle shapes that exercise materially
different Praxis engine behavior. More operations inside one familiar service
would add breadth without giving comparable evidence about the engine.

| Order | Envelope | New correctness pressure | Deliberately outside the first envelope |
|---:|---|---|---|
| Control | S3 `CreateBucket` | REST-XML, globally named state, post-commit response loss, idempotent reconciliation | Objects, policies, ACLs, virtual-host routing, complete S3 |
| 1 | IAM `CreateRole` + `GetRole` + run cleanup | AWS Query form encoding, XML result/error envelopes, global service endpoint, eventual observation | Policy evaluation, STS, trust-policy authorization, full IAM |
| 2 | EC2 `CreateVpc` + `DescribeVpcs` + `DeleteVpc` | AWS Query lists, region-scoped identity, asynchronous lifecycle, dependency-aware cleanup | Packet forwarding, every VPC option, a complete EC2 emulator |
| 3 | DynamoDB `CreateTable` + `DescribeTable` + `DeleteTable` | AWS JSON 1.0, modeled headers/errors, explicit `CREATING -> ACTIVE` lifecycle | Data-plane items, capacity simulation, streams, complete DynamoDB |

IAM is first because it proves a second wire protocol without yet combining the
larger dependency graph of networking. EC2 networking follows because it is a
high-value Praxis correctness surface. DynamoDB then proves a JSON protocol and
an asynchronous resource state machine. The order can change only when a
documented engine risk is more valuable than the missing proof shape.

```mermaid
flowchart LR
    H["Shared M5<br/>proof harness"] --> S3["S3 control<br/>REST-XML + response loss"]
    S3 --> IAM["IAM first<br/>Query + global lifecycle"]
    IAM --> EC2["EC2 networking<br/>Query + dependencies"]
    EC2 --> DDB["DynamoDB<br/>JSON + async lifecycle"]
    X["More operation names"] -.->|does not advance the gate| H
```

## Shared AWS lifecycle harness

Every advertised envelope supplies service-specific Smithy shapes and semantic
rules to one AWS-first lifecycle. A service must not create a parallel runner,
effect journal, proof format, or cleanup convention.

```mermaid
flowchart TB
    A["Pinned Smithy model<br/>+ protocol vectors"] --> P["Parse and validate<br/>one client request"]
    P --> R["Durable request identity<br/>and accepted input"]
    R --> C["Explicit state<br/>commit boundary"]
    C --> F["Declared semantic<br/>fault boundary"]
    F --> O["Response or recorded<br/>connection outcome"]
    O --> I["Independent state +<br/>SUT inspection"]
    I --> X["Idempotent cleanup<br/>and fresh inspection"]
    X --> V{"All evidence bound<br/>and replay green?"}
    V -->|yes| G["Advertised envelope"]
    V -->|no or unknown| N["Non-green / not advertised"]
```

The harness contract is:

1. pin and checksum the exact Smithy service model and client oracle;
2. reject wire input outside the declared capability instead of guessing;
3. assign a stable run, request, attempt, operation, resource, and authority
   identity before state mutation;
4. journal the accepted input and expose one explicit commit point;
5. let Janet propose only a declared semantic fault and let Rust authorize,
   journal, execute, and observe it;
6. replay decisions and effect records without repeating an external action;
7. inspect emulator state and SUT public state through independent read paths;
8. clean up the run namespace idempotently and freshly observe zero remaining
   run-owned resources;
9. bind model authority, source cursors, state/effect heads, inspections,
   cleanup, temporal claims, and terminal outcome into the exported proof;
10. render the same typed facts for a person and for deterministic JSON.

## What passing the harness means

Passing establishes that Judy implemented and exercised the declared local AWS
behavior envelope, that the chosen SUT reacted as stated, and that Judy can
replay how it reached the verdict. It does not establish complete service
compatibility, real-AWS hidden implementation behavior, IAM authorization
correctness beyond the modeled operation, or physical storage survival.

Operation projection alone is `protocol-only`. A state model without an
independent inspector is `modeled`. A local lifecycle without the effect,
recovery, cleanup, and proof gates is `experimental`. Only the complete bounded
contract is an `advertised verification envelope`.

## Current M5 checkpoint

The start-of-M5 review contains no advertised IAM envelope. Reviewers should
first confirm:

- Does the S3 control pass the exact shared harness without a service-specific
  exception?
- Are Alpha 1's real Praxis observations distinct from the reference SUT used
  to prove adapter machinery?
- Can an evidence gap, ambiguous effect, unresolved temporal obligation, or
  incomplete cleanup ever render green?
- Does each authority label say exactly which Smithy model, SDK oracle, and
  local behavior envelope it covers?
- Is `CreateRole` the smallest IAM slice that teaches the harness something new?

These are now the acceptance questions for the first M5 change. The next bounded
implementation is the IAM model lock plus generated Query-protocol vectors; it
must reuse the Alpha request/effect/recovery/proof harness before it can add an
advertised lifecycle.
