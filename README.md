# Judy

[![CI](https://github.com/shirvan/judy/actions/workflows/ci.yml/badge.svg)](https://github.com/shirvan/judy/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

Judy is an experimental AWS verification, testing, and emulation engine for
infrastructure-as-code systems. It runs bounded AWS behavior models, injects
faults at declared semantic boundaries, checks recovery invariants, and produces
evidence a person can inspect and replay.

[Praxis](https://github.com/shirvan/praxis) is the first system under test, but
Judy is a standalone project and does not import Praxis code.

> [!WARNING]
> Judy is experimental. Its command line, scenario schema, proof format, and
> storage schema may change without migration support. The implemented S3
> envelope is intentionally narrow. A Judy PASS is scoped verification evidence,
> not AWS certification, a security attestation, or approval for production use.

## Why Judy exists

Unit tests and general-purpose AWS mocks are useful, but they usually answer
“did this code call the expected method?” Judy is aimed at harder questions:

- Did the IaC engine recover after an AWS operation committed but its response
  was lost?
- Did reconciliation detect or correct the modeled drift?
- Did a retry repeat an effect that should occur only once?
- Is the final verdict backed by ordered observations, cleanup evidence, and a
  replayable decision record?
- Is an unsupported or ambiguous behavior reported as non-green instead of
  being guessed?

Judy is a just-in-time test environment, not a persistent local AWS development
platform or a broad AWS clone. Unsupported behavior fails closed.

## Current capabilities

| Area | Experimental capability | Important limit |
|---|---|---|
| Scenario engine | Restricted Janet models, invariants, completion rules, and fault selection | Standalone scenarios propose effects but do not execute them |
| Durable execution | SQLite checkpoints, exact replay, identified-source cursors, and immutable terminal records | Hash chains detect inconsistent evidence; they are not protection from an attacker controlling all storage |
| Temporal verification | Bounded `always`, `eventually`, `precedes`, and `quiescent` claims using explicit logical time | Open horizons remain `INCONCLUSIVE` |
| AWS emulation | Run-scoped S3 bucket lifecycle subset with an exact post-commit response-loss fault | Not a generally compatible S3 implementation; objects, IAM evaluation, and many protocol features are absent |
| IaC integration | Public-HTTP adapter and joined lifecycle proof for Praxis | One narrow S3 lifecycle; no broad Praxis or Terraform certification |
| Conformance | Pinned AWS Smithy model and generated Go SDK oracle for the declared cleanup subset | Ordinary verification never contacts an AWS account |

The exact implemented and unsupported S3 behavior is recorded in
[AWS API authority and conformance](docs/AWS_MODEL_AUTHORITY.md). The next
planned envelopes are described in the [roadmap](docs/ROADMAP.md).

## Quick start

### Requirements

- Git
- Rust 1.96.1, selected automatically by `rust-toolchain.toml`
- Clang and libclang, required to build the embedded Janet runtime
- [`just`](https://github.com/casey/just) 1.40 or newer

The first Cargo build downloads Rust dependencies. No Docker, AWS credentials,
AWS account, Praxis process, or local AWS endpoint is needed for the standalone
example.

CI tests Linux. macOS is supported on a best-effort basis through the same
source workflow. Windows is not currently supported or tested because Judy
embeds a native Janet runtime and relies on Unix process behavior.

```sh
git clone https://github.com/shirvan/judy.git
cd judy

just scenario
just report
just ci
```

`just scenario` should begin with:

```text
PASS — Complete one accepted job
All declared criteria passed.
```

`just report` writes a self-contained human review artifact to
`target/judy-reports/counter.html`. The report explains the supplied setup,
accepted events, exact pass criteria, proposed fault, limitations, and proof
identities without requiring JavaScript or network assets.

To run the same scenario directly:

```sh
cargo run --locked -p judy -- run \
  janet/scenarios/counter.janet \
  --events janet/scenarios/counter.events.jsonl \
  --case-id example \
  --seed fixed
```

Use `--report PATH` for HTML, `--verbose` for terminal mechanics, or `-o json`
for deterministic JSONL. A failed, incomplete, or inconclusive scenario exits
nonzero. Run `cargo run --locked -p judy -- --help` for the complete command
surface.

## How it works

```mermaid
flowchart LR
    S["Scenario source<br/>and declared claims"] --> J["Restricted Janet<br/>specification machine"]
    O["Ordered observations<br/>or identified source"] --> R["Rust supervisor"]
    R --> J
    J -->|"transitions, checks,<br/>fault proposals"| R
    R --> E["Authorized local<br/>emulator effects"]
    R --> P["Replayable evidence<br/>and scoped verdict"]
    I["IaC system under test"] -->|"AWS protocol"| E
    R -->|"public adapter"| I
```

Rust owns trusted mechanism: schemas, limits, process isolation, ordering,
durable storage, AWS wire behavior, effect authorization, cleanup, and the final
verdict. Janet owns programmable policy: reference-model transitions,
invariants, completion rules, temporal claims, and bounded fault selection.

The language API exposed to Janet provides no filesystem, network, process,
clock, randomness, FFI, module-loading, or standard-stream operations. The
worker process is not yet an operating-system security sandbox; run only
reviewed scenarios or add an external container/account boundary. See the
[security policy](SECURITY.md) and
[architecture reference](docs/ARCHITECTURE.md) for the complete trust boundary.

## Verification modes

| Mode | Dependencies | Purpose |
|---|---|---|
| Supplied scenario | Judy only | Evaluate a finite event tape or identified source with deterministic replay |
| Local AWS emulation | Judy plus an AWS client or IaC system | Exercise a declared local service envelope and controlled faults |
| External conformance calibration | Explicit maintenance tooling and a dedicated AWS account | Record narrowly scoped observations for comparison; never an implicit verification mode |

Normal Judy verification does not load cloud credentials or forward unsupported
requests to AWS. Read [where Judy runs](docs/EXECUTION_BOUNDARY.md) before adding
an adapter or conformance workflow.

## Advanced checks

These remain standalone and do not require Praxis or an AWS account:

```sh
just ingestion-demo
just temporal
just recovery-demo
just aws-reference
just aws-janet-fault
```

The full matrices are documented in [Testing Judy](docs/TESTING.md). Supply-chain
checking additionally requires `cargo-deny` 0.19.9:

```sh
just supply-chain
```

### Praxis integration example

`just alpha1` and `just alpha-crash-matrix` are optional integration gates. They
require a compatible Praxis stack already listening on the endpoint
documented in [Alpha 1](docs/ALPHA1.md). Judy starts an unauthenticated,
process-scoped AWS-compatible endpoint for that test; do not expose it to an
untrusted network. Neither command contacts an AWS account.

## Documentation

- [Documentation index](docs/INDEX.md) — task-oriented map of every guide
- [Ten-minute overview](docs/OVERVIEW.md) — system model and current status
- [Scenario guide](docs/SCENARIOS.md) — author and run a verification
- [Human output](docs/OUTPUT.md) — terminal, HTML, and JSON contracts
- [AWS model authority](docs/AWS_MODEL_AUTHORITY.md) — sources of truth and exact capability claims
- [Testing](docs/TESTING.md) — quality gates and what each one proves
- [Security policy](SECURITY.md) — trust boundaries and private reporting
- [Development standard](docs/DEVELOPMENT.md) — implementation and review requirements

Historical milestone documents remain available through the documentation
index because they explain the reasoning and failure models behind the current
implementation. A reader does not need them to run the quick start.

## Contributing

Judy welcomes focused bug reports, reproducible AWS protocol findings, scenario
examples, and narrowly scoped implementation changes. Read the
[development standard](docs/DEVELOPMENT.md) and
[verification checklist](docs/VERIFY.md) before opening a pull request. Security
issues should follow [SECURITY.md](SECURITY.md), not a public issue.

## License

Judy is licensed under the [Apache License 2.0](LICENSE). Embedded and linked
third-party components are summarized in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md); exact dependency versions and
checksums are recorded in `Cargo.lock`.
