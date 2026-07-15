# Review and verification handoff

Judy is experimental. A green command supports only the scope stated beside it;
it is not a stable-release, production-readiness, or general AWS claim.

A Judy change is not ready for review until another person can reproduce what
changed and recognize success or failure without reading the implementation.
Every handoff must include the three kinds of evidence below. Report the exact
commands that actually ran and their outcomes; do not substitute a broader
claim such as “tests pass.”

## Required evidence

| Evidence | What the handoff must provide |
|---|---|
| Code | The narrow regression or package test for the behavior, followed by `just ci` before final handoff. Name any gate that could not run and why. |
| Documentation and context | Links to the changed guides and the section each change affects. Run `just docs-check` and `just docs-diagrams`. Inspect changed diagrams rather than trusting only their source text. |
| Functionality | One copy-paste command, run from the Judy repository root, plus the exact observations that distinguish success from a plausible failure. Prefer public CLI behavior over an internal test helper. |

The functional command is change-specific. For example, a recovery change
should demonstrate a real process exit and restart, while an output change
should point to the exact terminal lines and report sections the reviewer must
inspect. A generated artifact must include its repository-relative output path.

## Handoff shape

Keep the final review note small and concrete:

```text
Changed
- <code or contract change, with file links>

Code checks
- <exact command> — <pass/fail and useful count>
- just ci — <pass/fail>

Docs/context checks
- <links checked and diagrams rendered>

Functional check
- <copy-paste command>
- Expect: <observable result 1>; <observable result 2>

Not proved
- <known limitation, skipped gate, or remaining work>
```

If a command depends on Docker, an AWS account, or another repository, say so
before the command. Never present a mock, supplied event tape, proposed fault,
or replay equality as proof that the local AWS endpoint or system under test
ran. Ordinary verification sends no request to an external cloud service; separately invoked
external conformance calibration must be labeled as such and must name its
account/region/time scope.

## Recovery demonstration

The finite recovery slice has a self-cleaning matrix command:

```sh
just recovery-matrix
```

It runs checkpoint rows C01-C14 and terminal-proof rows P01-P04, including
authenticated fallback, process replacement, durable FAIL, and corruption
mutants, before invoking the public demonstration below. Its exact coverage and limitations are in the
[short recovery matrix guide](RECOVERY_MATRIX.md).

To inspect only one public stop/resume path:

```sh
just recovery-demo
```

It builds Judy, runs an uninterrupted JSON control, forces a second Judy
process to exit with code 86 after committing the terminal proof but before
emitting a result, resumes from the same SQLite ledger, and compares the
recovered `proofId` and `stateDigest` with the control. It then reopens the
completed ledger to print the same run in the human view.

Success has four independently visible signs:

1. the injected process exit is reported as exactly 86;
2. the stopped process is reported to have emitted no terminal PASS;
3. both full proof and scenario-state fingerprints are reported as equal;
4. the final human result says `RECOVERED / DURABLE`, names how many saved
   decisions were restored from the last complete checkpoint, and still passes.

The recipe removes its temporary directory on every normal or error exit. It
starts neither Judy's local AWS endpoint nor Praxis, uses no Docker, and sends
no request to an external service. It therefore proves only the declared standalone
finite-tape recovery behavior.

## Documentation check

Run `just docs-check` after changing navigation or terminology. It resolves every
repository-local Markdown target from the file containing the link and fails
with the source/target pair when a file is absent. Remote URLs and same-page
anchors are intentionally outside that filesystem check. The same gate rejects
ambiguous phrases that make Judy's local emulator sound like a connection to
AWS.

Run `just docs-diagrams` with Mermaid CLI 11.12.0 installed. It parses and
renders every checked-in Mermaid block in an isolated temporary directory, so a
syntax error fails CI without adding generated SVG files to the repository.
Rendering proves syntax, not communication quality: inspect changed images for
clipped labels, crossing edges, and unintended direction changes.

## Empty S3 cleanup companion

Run the focused durable/HTTP suite from the Judy repository root:

```sh
cargo test --locked -p judy-aws cleanup_companion_tests::
```

Then run the independent generated-client oracle explicitly (it is ignored by
the ordinary package suite because it requires Go and builds a second tool):

```sh
cargo test --locked -p judy-aws \
  cleanup_companion_tests::generated_go_sdk_v1_96_4_accepts_the_cleanup_companion \
  -- --ignored --exact --nocapture
```

Success means the pinned Go S3 v1.96.4 client decoded both empty list results,
accepted `DeleteBucket`, and fresh Judy inspection found no bucket. The focused
Rust suite separately proves rollback on injected transaction failure, exact
request replay, request substitution rejection, reopen survival, pagination
fail-closed behavior, and a new delete of an absent bucket returning
`404 NoSuchBucket`. It does not prove object/version storage, delete markers,
pagination, `DeleteObjects`, or deletion of a non-empty bucket.

## Scenario-selected local AWS fault

This self-cleaning command needs neither Praxis nor an external AWS endpoint:

```sh
just aws-janet-fault
```

Success begins with `PASS — Judy authorized one scenario-selected post-commit
S3 response loss` and must also report all of these facts:

- the checked-in Judy scenario, evaluated in Janet, selected occurrence 1 and
  Rust authorized it;
- one durable response-loss record and a zero-byte first client response;
- retry returned `409 BucketAlreadyOwnedByYou`, proving the original commit;
- the scenario checkpoint is bound to AWS commit ordinal 1 with no unresolved
  ordinal; and
- cleanup removed one bucket and left zero.

This proves the Janet/AWS gate without Praxis. It is a useful focused diagnostic,
not a substitute for the joined Alpha command below.

## Alpha 1 acceptance

Prerequisite: start the [Praxis](https://github.com/shirvan/praxis) local stack
using its published instructions and confirm its Restate ingress is healthy at
`http://127.0.0.1:8080`. Its containers must resolve `host.docker.internal` to
the host running Judy; a Linux setup may need an explicit host-gateway mapping.
No external AWS endpoint or account is used; Praxis's AWS SDK is pointed at
Judy's process-scoped local endpoint.

```sh
just alpha1
```

Success has observable evidence for both cases:

1. the clean case says Praxis managed and normally deleted one S3 bucket with
   zero response losses;
2. the faulted case says Judy scenario policy selected one post-commit loss,
   records one dropped response and durable zero-byte outcome, and Praxis still
   reaches the normal deleted state;
3. both cases report zero Judy buckets remaining and a joined server;
4. both print the AWS and Praxis authority heads, proof ID, and retained proof
   path under `target/judy-alpha1/`.

Then exercise joined recovery:

```sh
just alpha-crash-matrix
```

The final summary must say `16/16`, green proof reopen, and non-green no-repeat
checks. The matrix deliberately includes typed non-green rows where an intent or
attempt cannot be disambiguated; turning every crash into PASS would be a test
failure. Exact rows and exclusions are in the
[Alpha joined crash matrix](ALPHA_CRASH_MATRIX.md).

If the Praxis ingress or container-to-host route is unavailable, report the
integration gate as not run. Do not present a prerequisite failure as a Judy
verdict, and do not substitute the standalone reference SUT for the joined
Praxis claim.

## M5 entry review

M5 starts with a harness review, not an IAM operation count. Before accepting
the first IAM model lock or Query vector, run the existing Alpha gates above and
review the [M5 portfolio checkpoint](M5_PORTFOLIO.md). A handoff must say which
local service envelope ran and must not present generated protocol projection as
proof of an IAM lifecycle that Judy has not yet implemented.
