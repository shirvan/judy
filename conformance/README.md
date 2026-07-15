# Judy conformance records

This directory contains machine-readable authority, capability, protocol, and
recorded-observation artifacts used by Judy's local emulator. They are checked-in
offline inputs: ordinary verification runs read them locally and do not contact
an AWS account. Start with the human overview in
[`../docs/AWS.md`](../docs/AWS.md). Detailed policy lives in
[`../docs/AWS_MODEL_AUTHORITY.md`](../docs/AWS_MODEL_AUTHORITY.md); the planned
offline subsystem is described in
[`../docs/AWS_CONFORMANCE_DESIGN.md`](../docs/AWS_CONFORMANCE_DESIGN.md).

The initial S3 snapshot is a C0 declaration: it pins the public AWS model and
lists the adapter's operations and known gaps. It is checked against the Rust
adapter operation surface, but Judy does not yet vendor or parse the model.
Consequently it is not a complete model-conformance proof. Its neutral name
identifies the service and initial record format without making a broader
conformance claim.

Rules for records in this directory:

- remote model references use a full commit and content digest, never a mutable
  branch;
- executable SDK projections use exact versions and package checksums;
- every supported capability names its narrower omissions and divergences;
- an unresolved or newly discovered capability is non-green;
- generated records must eventually be reproducible offline from vendored,
  attributed sources.
