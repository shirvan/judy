# Alpha joined crash matrix

This is an experimental integration gate for one declared Praxis/S3 envelope,
not a general crash-safety or AWS compatibility certification.

This is the executable recovery claim for Judy's first Praxis/S3 vertical.
Unlike the component-only [AWS crash matrix](AWS_CRASH_MATRIX.md), these rows
terminate the real Judy process while the already-running Praxis stack is using
Judy's local S3 endpoint.

## What the matrix decides

```mermaid
flowchart LR
    X["Judy exits 86 at a named boundary"] --> O["Reopen AWS, scenario,<br/>and orchestration ledgers"]
    O --> V{"Durable effect<br/>outcome known?"}
    V -->|"yes"| C["Continue only acknowledged<br/>Praxis lifecycle phases"]
    C --> A["Audit AWS + Praxis<br/>authorities"]
    A --> P["Publish or reopen<br/>terminal PASS"]
    V -->|"intent only"| I["NON-GREEN<br/>IntentRecorded"]
    V -->|"attempt, no outcome"| M["NON-GREEN<br/>Ambiguous"]
    I --> N["No repeated effect<br/>and no proof"]
    M --> N
```

Judy does not turn every restart into PASS. If durable state cannot prove
whether the declared local response-loss effect executed, the correct result is
non-green and the effect is never authorized again.

## The 16 joined rows

| Boundary after process exit | Resume result | Why |
|---|---|---|
| Apply intent | Non-green: Apply unknowable | The durable intent cannot prove the request was dispatched, so Judy will not repeat it. |
| Apply acknowledgement, before `Applied` checkpoint | PASS | Public Praxis state resolves the acknowledged deployment identity. |
| `Applied` checkpoint | PASS | Readiness observation is safe to repeat. |
| `Ready` checkpoint | PASS | The exact Ready/AWS snapshot was already durable. |
| `Reconciled` checkpoint | PASS | Normal deletion has not been requested yet. |
| Delete intent | Non-green: Delete unknowable | Judy cannot prove whether the request left the process and will not repeat it. |
| Delete acknowledgement, before checkpoint | Non-green: Delete unknowable | Praxis accepted the call, but Judy did not durably capture the acknowledgement. |
| Delete acknowledgement checkpoint | PASS | Judy waits for the public Deleted state without issuing another delete. |
| `Deleted` checkpoint | PASS | Terminal public events and authorities are safe to reconstruct. |
| Judy S3 server join | PASS | The lifecycle is complete; only authority audit and proof publication remain. |
| Proof publication, before output | Reopened PASS | Judy validates the exact run-ledger chain and internally consistent proof, prints it, and does not rerun Praxis or Judy-AWS. |
| AWS effect intent | Non-green: `IntentRecorded` | The one occurrence is consumed; no executor is minted after restart. |
| Scenario-to-effect intent binding | Non-green: `IntentRecorded` | Cross-ledger selection is known, execution is not. |
| AWS effect attempt | Non-green: `Ambiguous` | An attempt exists without a transport outcome. |
| Zero-byte outcome publication | Non-green: `Ambiguous` | The connection closed, but the durable outcome did not commit. |
| Durable zero-byte outcome | PASS | Praxis retries, observes the existing bucket, and completes normally. |

Every green row is reopened a second time. The proof bytes and durable database
counts must remain unchanged. Every non-green row is also reopened a second
time; its typed error and create/configure/delete/effect/checkpoint counts must
remain unchanged, and no proof may exist.

## Run it

Prerequisite: start the [Praxis](https://github.com/shirvan/praxis) local stack
using its published setup instructions and confirm its Restate ingress is
healthy at `http://127.0.0.1:8080`. Its containers must resolve
`host.docker.internal` to the host running Judy; Linux setups may need an
explicit host-gateway mapping. From the Judy repository root:

```sh
just alpha-crash-matrix
```

Success ends with the ignored integration test passing and the recipe's
`16/16` summary. The test chooses a process-derived local port block and uses
run-owned account, deployment, bucket, and ledger names. It contacts no
external AWS account.

A connection or name-resolution failure before a joined row begins means the
Praxis prerequisite is unavailable. It is not evidence for or against Judy's
recovery claim.

## What this does not prove

- physical power-loss or storage-controller behavior;
- arbitrary signal timing outside the named boundaries;
- an external AWS implementation;
- S3 behavior outside Judy's declared Alpha envelope;
- broad service, IAM, or networking coverage.

Those are separate conformance or later portfolio gates, not hidden extensions
of this result.
