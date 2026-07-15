# Judy — Agent Guide

Judy is an experimental, standalone AWS verification, testing, and emulation
engine for IaC systems. Its repository, ordinary scenario runner, local AWS
components, documentation, and quality gates must work without a Praxis
checkout. The bounded Praxis adapter is an optional integration and must depend
only on pinned public interfaces.

## Entry Points

| Need | Start here |
|---|---|
| Understand Judy | `docs/INDEX.md` |
| Current product target | `docs/ALPHA1.md` |
| Architecture and trust boundaries | `docs/ARCHITECTURE.md` |
| AWS component layers | `docs/AWS_STACK.md` |
| Runtime/provider boundary | `docs/EXECUTION_BOUNDARY.md` |
| Concrete scenario data flows | `docs/SCENARIO_FLOWS.md` |
| Human and machine output | `docs/OUTPUT.md` |
| Worker protocol | `docs/PROTOCOL.md` |
| Janet runtime and images | `docs/IMAGES.md` |
| Testing requirements | `docs/TESTING.md` |
| Review and reproduce a change | `docs/VERIFY.md` |
| Code, module, and commenting standard | `docs/DEVELOPMENT.md` |
| Security and disclosure policy | `SECURITY.md` |

## Working Agreements

- `just ci` is the required local gate before handoff.
- Every handoff follows `docs/VERIFY.md`: report targeted code gates, the full
  gate, documentation/link/diagram checks, and a copy-paste functional command
  with the observations that prove it worked.
- Public documentation and examples use repository-relative paths and declared
  prerequisites. Never depend on a contributor's home directory, sibling
  checkout layout, local credentials, or workstation-specific configuration.
- Optimize first for client correctness, then developer clarity, then measured
  performance. Judy is expected to be I/O-bound.
- New modules should own one bounded context. A production file over 400 lines
  is a review trigger; over 600 lines requires a split plan before substantial
  new concerns are added.
- Comment modules, interfaces, invariants, authority boundaries, crash ordering,
  and non-obvious AWS rules so the code reads coherently from top to bottom.
- Every Rust crate root uses `#![deny(missing_docs)]`; private helpers still need
  `why` comments when they encode correctness or compatibility behavior.
- Checked-in Janet source is authoritative. Images and checkpoints are derived
  caches and never the sole evidence for a verdict.
- Janet is loaded only from `core`, `scenario_rules`, `scenario_temporal`,
  `scenario_lifecycle`, then `bootstrap`; each file and non-obvious policy phase
  uses `#` comments to state responsibility, authority limits, rollback,
  ordering, and proposal semantics.
- `judy-vm` is the only crate allowed to depend on Janet.
- Janet code has no ambient filesystem, network, process, clock, randomness,
  FFI, module-loading, or standard-stream authority.
- Rust owns effects, evidence, cleanup, resource limits, and final verdicts.
- Core decisions use logical sequence and explicit inputs, never wall-clock
  reads, sleeps, filesystem order, or ambient randomness.
- Worker messages and errors are bounded and structured.
- Public CLI output is human-first. Versioned JSONL is an explicit `-o json`
  view of the same facts, never a separate verdict path.
- HTML may diagram the current evidence-backed supplied-input test flow.
  Infrastructure topology requires typed AWS/SUT nodes and supported edges;
  renderers must omit it rather than infer infrastructure from strings.
- Do not expose arbitrary Janet evaluation through the worker protocol.
- Every bug fix requires a regression test.
- Protocol and evidence changes require an explicit compatibility decision.
- No AWL runtime, machine state, or home directory may be required.
- AWS behavior is first-class. IaC tools are systems under test connected by
  adapters. Do not introduce a generic cloud abstraction until another cloud
  provides concrete requirements.
- Ordinary verification never connects to an AWS account. AWS SDK traffic from
  a system under test terminates at Judy's local AWS-compatible endpoint. Only
  separately invoked developer conformance calibration may use provider
  credentials; it must never be an implicit fallback or ordinary run mode.

## Repository Boundary

Judy may provide adapters for Praxis and other systems, but Judy must not import
Praxis Go packages or rely on Praxis internals. Integration occurs through
versioned protocols and public system surfaces.
