## What changed

Describe the bounded behavior or contract changed. Link the issue or design context when one exists.

## Correctness claim

State exactly what this change proves and what remains outside its scope.

## Verification

- [ ] I ran the narrow regression or package test and recorded the command below.
- [ ] I ran `just ci`.
- [ ] I ran `just docs-check` when documentation or navigation changed.
- [ ] I rendered and inspected every changed Mermaid diagram.
- [ ] I included one public, copy-paste functional check with expected observations.
- [ ] I added a regression test for every bug fixed.

```text
Targeted check:
Full gate:
Functional check:
Expected observations:
```

## Documentation and compatibility

List changed public contracts, evidence formats, diagrams, or guides. Judy is experimental, so prefer a clear breaking change over an undocumented compatibility shim.

## Not proved

Name skipped gates, unsupported AWS behavior, external prerequisites, and remaining risks. Do not broaden a local emulator result into an AWS-wide claim.
