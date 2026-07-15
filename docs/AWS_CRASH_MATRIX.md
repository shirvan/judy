# Judy-AWS process crash matrix

`just aws-crash-matrix` exits a real `judy-aws` test process with status 86 at
each available durable boundary. A fresh parent process reopens SQLite and
requires the complete audited authority to equal an uninterrupted control.

| Boundary | Before durable commit | After durable commit |
|---|---|---|
| `CreateBucket` | Empty control authority | Exact created-bucket authority |
| Bucket configuration | Exact create-only authority | Exact configured authority |
| Empty `DeleteBucket` | Exact create-only authority | Exact absent-bucket authority |
| Response-loss intent | No effect | `IntentRecorded` — explicitly non-green |
| Response-loss attempt | `IntentRecorded` — explicitly non-green | `Ambiguous` — explicitly non-green |
| Response-loss outcome | `Ambiguous` — explicitly non-green | Exact zero-byte `OutcomeRecorded` |
| Internal cleanup | Exact create-only authority | Exact clean authority and cleanup record |

The child terminates inside the existing test-only pre-commit probes or
immediately after the public durable operation returns. The matrix also proves
that reopening cannot mint a new executor for an existing effect intent. Its
second command runs the authority corruption suite, so partial, gapped,
substituted, or malformed rows cannot count as recovered evidence.

This is the AWS half of M4.3 crash durability. It does **not** start Praxis,
exercise the Praxis adapter, or prove a joined Praxis/Judy terminal result.
