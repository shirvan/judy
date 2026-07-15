# Security Policy

Judy is experimental local verification infrastructure. Security defects can
invalidate evidence, expose test data, repeat effects, or allow programmable
policy to exceed its intended authority.

## Supported versions

Judy has no stable release line yet. Security fixes are applied to the current
`main` branch only. Experimental artifact and database formats have no
compatibility or migration guarantee.

## Reporting a vulnerability

Do not open a public issue for a suspected vulnerability.

Use GitHub's private vulnerability reporting for the
[`shirvan/judy`](https://github.com/shirvan/judy) repository. Include:

- the affected revision and platform;
- the smallest reproduction available;
- the expected and observed authority boundary;
- whether credentials, files, network access, evidence integrity, or effect
  execution may be exposed;
- any temporary mitigation already identified.

If private vulnerability reporting is unavailable, avoid publishing exploit
details and use the repository owner's private contact channel shown on the
GitHub profile. A report will be acknowledged when it is reviewed; because Judy
is experimental, no fixed response or release timeline is promised.

## Current isolation boundary

Judy restricts the Janet *language environment*. The API presented to Janet does
not expose filesystem, network, process, clock, randomness, FFI, module-loading,
or standard-stream operations. Rust validates all typed messages and owns local
emulator effects and the final verdict.

This is not yet an operating-system security sandbox. The Janet worker is a
separate process for lifecycle, timeout, and crash containment, but it currently
inherits the invoking user's operating-system identity and environment. Judy
does not establish a seccomp profile, container boundary, restricted user,
filesystem namespace, or network namespace for that worker. A native Janet or
binding compromise could therefore obtain the caller's ambient OS authority.

Until OS sandboxing is implemented:

- run only reviewed scenario source;
- do not run Judy from a directory containing production credentials or
  sensitive provider captures;
- do not treat the Janet process boundary as protection from hostile native
  code;
- use a separate container or restricted operating-system account when testing
  untrusted inputs.

## AWS and credential safety

Ordinary Judy verification is designed to use only a run-scoped local emulator.
It must not discover cloud credentials or forward unsupported operations to an
external provider. The local emulator has no authentication and is intended for
isolated tests only; never expose its listener to an untrusted network.

Separately invoked conformance calibration may compare Judy with a dedicated
AWS account. That workflow is not an ordinary verification mode, is never
entered implicitly, and must keep provider credentials outside the Janet
worker. Calibration evidence must be sanitized before it is added to the
repository.

## Evidence integrity

Judy fails closed on incompatible identities, malformed messages, corrupt
images, missing source events, missed required faults, incomplete cleanup, and
replay nondeterminism.

Judy's hashes and linked records detect deletion, insertion, substitution,
reordering, or truncation relative to an independently retained proof head.
They are not signatures or remote attestations. An attacker who controls all
stored evidence and proof heads can rewrite and re-hash them. Protect exported
evidence with ordinary filesystem access controls or an external signing and
retention system when stronger provenance is required.
