# Where Judy runs

Judy verifies AWS-facing infrastructure code without making the infrastructure
code talk to an AWS account. The word **AWS** usually describes the protocol and
behavior Judy emulates, not a request to an external cloud service.

## Two verification modes and one separate maintenance workflow

| Context | What runs | Where requests go | What it can prove |
|---|---|---|---|
| Supplied-tape evaluation | The scenario engine consumes checked-in or explicitly supplied events. | No AWS-compatible endpoint starts; Judy reads only the supplied file or stream. | Scenario transitions, claims, replay, reporting, and finite recovery for exactly that tape. |
| Local emulation | An IaC system's AWS SDK sends requests to Judy's run-scoped AWS-compatible endpoint. | Traffic terminates at Judy. Ordinary verification has no route to an AWS account. | Client behavior against Judy's declared service envelope, including controlled faults, drift, retries, and reconciliation. |
| External conformance calibration—not a verification mode | A separate developer maintenance tool compares selected Judy behavior with recorded observations from a dedicated AWS account. | Explicit credentials and provider access are required. | A narrow AWS-observed claim for the named operation, account class, region, and date. |

```mermaid
flowchart LR
    subgraph Verification["Ordinary Judy verification stays local"]
        SUT["IaC system<br/>AWS SDK"] -->|"AWS protocol over a local endpoint"| J["Judy AWS emulator"]
        J --> M["Scenario model,<br/>faults, and verdict"]
    end
```

An ordinary Judy run never falls through to AWS when an operation is
unsupported. It rejects the request or keeps the verdict non-green. The
separate calibration workflow may later update checked-in capability evidence;
it cannot receive or influence an ordinary run's requests.

## Reading reports

A report should name the active target rather than merely say “AWS was not
contacted”:

- **supplied event tape** means the local AWS endpoint was not started;
- **Judy local AWS emulator** means the client talked to Judy, not to AWS;
- **external conformance calibration** is never implied by a normal scenario
  result and must identify its explicit evidence scope.

“Fault executed” also means Judy changed its own emulated state, response, or
local connection. It does not mean Judy altered an AWS account.

## Source material is not a connection

Pinned Smithy models, AWS specifications, SDK protocol vectors, and sanitized
recorded observations are checked-in inputs. An offline test only reads those
local files; it sends no external request. Updating a pin or recording a new provider
observation is a separate, explicit maintenance workflow.
