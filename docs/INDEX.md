# Judy documentation

Judy is experimental. Completed milestone names describe bounded, tested
behavior envelopes; they do not promise a stable API, production support, or
general AWS compatibility.

You do not need to read everything. Start with the overview, then follow only
the path matching the work you are doing. Reference documents preserve full
context without making the introductory path long.

## Start here

| Time | Read | You will understand |
|---:|---|---|
| 2 min | [README](../README.md) | What Judy is and how to run standalone or Alpha checks |
| 5 min | [JIT AWS product boundary](JIT_AWS.md) | What Judy will verify, and what it deliberately will not become |
| 3 min | [Execution boundary](EXECUTION_BOUNDARY.md) | Why normal verification never connects to an AWS account |
| 10 min | [Overview](OVERVIEW.md) | The complete mental model, trust boundary, and current status |
| As needed | One task path below | The contract relevant to your change |

## Choose a task

| I want to… | Primary guide | Optional detail |
|---|---|---|
| Write or run a general verification | [Scenarios](SCENARIOS.md) | [Testing](TESTING.md) |
| Follow concrete AWS scenario data flows | [Scenario flows](SCENARIO_FLOWS.md) | [Human output](OUTPUT.md) |
| Change the Rust/Janet runtime | [Architecture](ARCHITECTURE.md) | [Images](IMAGES.md), [Protocol](PROTOCOL.md) |
| Understand evidence and pass criteria | [M4 soundness](M4_SOUNDNESS.md) | [Architecture](ARCHITECTURE.md), [Testing](TESTING.md) |
| Run or review crash recovery | [Recovery matrix](RECOVERY_MATRIX.md) | [M4.1 recovery](M4_1_RECOVERY.md), [M4 soundness](M4_SOUNDNESS.md) |
| Build or review Judy's AWS stack | [AWS stack](AWS_STACK.md) | [AWS overview](AWS.md), [model authority](AWS_MODEL_AUTHORITY.md) |
| Review Judy-AWS process durability | [AWS crash matrix](AWS_CRASH_MATRIX.md) | [AWS stack](AWS_STACK.md), [testing](TESTING.md) |
| Run or review the completed Alpha envelope | [Alpha 1](ALPHA1.md) | [Alpha crash matrix](ALPHA_CRASH_MATRIX.md), [verification handoff](VERIFY.md) |
| Change code or add a module | [Development standard](DEVELOPMENT.md) | [Architecture](ARCHITECTURE.md) |
| Review or reproduce a change | [Verification handoff](VERIFY.md) | [Testing](TESTING.md) |
| Contribute a change | [Development standard](DEVELOPMENT.md) | [Verification handoff](VERIFY.md), [security policy](../SECURITY.md) |
| Understand Judy's human and machine output | [Human output](OUTPUT.md) | [Protocol](PROTOCOL.md) |
| See what exists and what comes next | [Roadmap](ROADMAP.md) | [M4 soundness](M4_SOUNDNESS.md) |
| Review durable source ordering | [Durable ingestion](INGESTION.md) | [M4 soundness](M4_SOUNDNESS.md) |
| Write or review temporal policy | [Temporal claims](TEMPORAL_CLAIMS.md) | [Scenarios](SCENARIOS.md) |
| Review the M5 entry boundary | [M5 portfolio gate](M5_PORTFOLIO.md) | [AWS stack](AWS_STACK.md), [Roadmap](ROADMAP.md) |
| Understand the first bounded envelope | [Alpha 1](ALPHA1.md) | [Scenario flows](SCENARIO_FLOWS.md) |
| Evaluate whether a feature belongs in Judy | [JIT AWS product boundary](JIT_AWS.md) | [AWS overview](AWS.md), [Roadmap](ROADMAP.md) |
| Tell local emulation from external calibration | [Execution boundary](EXECUTION_BOUNDARY.md) | [AWS conformance design](AWS_CONFORMANCE_DESIGN.md) |
| Review Praxis or build another SUT adapter | [Adapters](ADAPTERS.md) | [Protocol](PROTOCOL.md) |

## Reference shelf

- [Protocol](PROTOCOL.md) — exact versioned worker messages.
- [Images](IMAGES.md) — source boot, baseline identity, reset, and recovery.
- [Testing](TESTING.md) — required gates and what each layer can prove.
- [Verification handoff](VERIFY.md) — the code, documentation, and functional
  evidence every completed change must give its reviewer.
- [Development standard](DEVELOPMENT.md) — bounded modules, comments,
  data-first interfaces, and Rust/Janet ownership.
- [Scenario flows](SCENARIO_FLOWS.md) — concrete AWS and Praxis examples from
  raw request through verdict.
- [Human output](OUTPUT.md) — compact terminal verdicts, self-contained HTML,
  deterministic JSONL, and precise fault language.
- [Adapters](ADAPTERS.md) — the implemented bounded Praxis adapter and the
  observation, effect, and verdict boundary for another SUT.
- [M4 soundness plan](M4_SOUNDNESS.md) — failure model, proof gates, and
  adversarial verification matrix.
- [M4.1 crash-consistent recovery](M4_1_RECOVERY.md) — exact persistence
  boundaries, recovery algorithm, crash matrix, and current blockers.
- [Recovery matrix](RECOVERY_MATRIX.md) — short, executable map of implemented
  rows, equality checks, simulations, and remaining gaps.
- [Durable ingestion](INGESTION.md) — identified source cursors, duplicate and
  gap behavior, bounded pressure, and atomic checkpoint acknowledgement.
- [Temporal claims](TEMPORAL_CLAIMS.md) — bounded logical-time operators,
  source watermarks, counterexamples, and the independent test oracle.
- [AWS overview](AWS.md) — compact source hierarchy, status, and adapter flow.
- [AWS stack](AWS_STACK.md) — base AWS mechanics, service composition, faults,
  and IaC adapter boundary.
- [AWS model authority](AWS_MODEL_AUTHORITY.md) — source hierarchy, conflict
  resolution, capability labels, and current S3 findings.
- [AWS conformance design](AWS_CONFORMANCE_DESIGN.md) — model locks, generated
  projections, protocol vectors, SDK harnesses, and live differential tests.
- [JIT AWS product boundary](JIT_AWS.md) — run-scoped emulation, declared
  exactness, assurance, non-goals, and Moto's limited role.
- [Execution boundary](EXECUTION_BOUNDARY.md) — supplied tapes, local
  emulation, and the separate external-calibration maintenance workflow.
- [Roadmap](ROADMAP.md) — staged development plan.
- [Alpha 1](ALPHA1.md) — the bounded AWS/Praxis MVP, exit gates, and explicit
  deferrals.
- [Alpha joined crash matrix](ALPHA_CRASH_MATRIX.md) — sixteen real-process
  boundaries, safe resume rows, typed no-repeat ambiguity, and proof reopen.
- [M5 portfolio gate](M5_PORTFOLIO.md) — the shared lifecycle harness and the
  representative service envelopes selected before breadth work begins.
- [Security policy](../SECURITY.md) — trust boundaries, supported versions, and
  private vulnerability reporting.
- [Third-party notices](../THIRD_PARTY_NOTICES.md) — bundled native Janet
  components and redistribution notices.

When documents and code disagree, the checked-in schemas and tests describe the
implemented behavior. Treat discrepancies as bugs and update both together.
