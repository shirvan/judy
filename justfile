set dotenv-load := false

default:
    @just --list

fmt:
    cargo fmt --all

fmt-check:
    cargo fmt --all --check

check:
    cargo check --locked --workspace --all-targets --all-features

lint:
    cargo clippy --locked --workspace --all-targets --all-features -- -D warnings

test:
    cargo test --locked --workspace --all-features

doc:
    RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --no-deps

# Check every repository-local link in the human documentation entry points.
docs-check:
    cargo test --locked -p judy --test source_hygiene repository_

# Parse and render every Mermaid block with the pinned CLI installed by CI.
docs-diagrams:
    sh scripts/check-mermaid.sh

supply-chain:
    cargo deny --locked check advisories bans licenses sources

build:
    cargo build --locked --workspace

run:
    cargo run --locked -p judy -- worker

# Drive the provider-neutral reference scenario without Praxis or AWS.
scenario:
    cargo run --locked --quiet -p judy -- run janet/scenarios/counter.janet --events janet/scenarios/counter.events.jsonl

# Generate the standalone scenario's self-contained human review artifact.
report:
    mkdir -p target/judy-reports
    cargo run --locked --quiet -p judy -- run janet/scenarios/counter.janet --events janet/scenarios/counter.events.jsonl --report target/judy-reports/counter.html

# Prove store mechanics plus the public runner's source/restart/failure boundaries.
ingestion-matrix:
    cargo test --locked -p judy-store ingestion_tests:: -- --nocapture
    cargo test --locked -p judy --test scenario_process public_identified_source_reduces_real_janet_and_reports_cursor_authority -- --exact
    cargo test --locked -p judy --test scenario_process identified_source_html_separates_authority_from_invocation_mechanics -- --exact
    cargo test --locked -p judy --test scenario_process identified_source_process_stop_restores_joint_cursor_and_checkpoint -- --exact
    cargo test --locked -p judy --test scenario_process identified_source_terminal_proof_restart_replays_without_mutating_frozen_authority -- --exact
    cargo test --locked -p judy --test scenario_process identified_source_proof_binds_every_acknowledged_cursor_not_only_the_tip -- --exact
    cargo test --locked -p judy --test scenario_process identified_source_recovery_rejects_any_substituted_acknowledged_delivery_before_output -- --exact
    cargo test --locked -p judy --test scenario_process invalid_identified_source_manifest_fails_before_presentation_or_publication -- --exact
    cargo test --locked -p judy --test scenario_process identified_source_gap_and_backpressure_are_non_green -- --exact
    cargo test --locked -p judy --test scenario_process identified_source_rejects_temporal_claims_without_a_source_watermark -- --exact

# Run the real public CLI, Janet worker, cursor store, and forced worker replacement.
ingestion-demo:
    #!/bin/sh
    set -eu
    ledger="$(mktemp "${TMPDIR:-/tmp}/judy-ingestion-demo.XXXXXX.sqlite")"
    trap 'rm -f "$ledger" "$ledger-wal" "$ledger-shm"' EXIT HUP INT TERM
    cargo run --locked --quiet -p judy -- run \
        janet/scenarios/identified-counter.janet \
        --source janet/scenarios/identified-counter.source.jsonl \
        --ledger "$ledger" \
        --replace-worker-after 2

# Exercise all four logical-time operators with an explicit supplied watermark.
temporal:
    cargo run --locked --quiet -p judy -- run janet/scenarios/temporal.janet --events janet/scenarios/temporal.events.jsonl --watermark 4

# Compare the Janet temporal automata with the independent Rust batch oracle.
temporal-matrix:
    cargo test --locked -p judy-vm temporal_tests:: -- --nocapture
    cargo test --locked -p judy --test scenario_process temporal_horizon_requires_an_explicit_supplied_watermark -- --exact
    cargo test --locked -p judy --test scenario_process durable_open_horizon_stays_inconclusive_after_restart -- --exact
    just temporal

# Demonstrate the durable local S3/reference-SUT response-loss lifecycle.
aws-reference:
    cargo run --locked --quiet -p judy-aws --example m4_reference

# Exit a real Judy-AWS test process at every durable provider/effect boundary.
aws-crash-matrix:
    cargo test --locked -p judy-aws crash_matrix_tests::real_process_crash_matrix_recovers_exact_authority_or_typed_non_green_effect -- --exact --nocapture
    cargo test --locked -p judy-aws authority_tests:: -- --nocapture
    @echo "PASS  Judy-AWS process crash rows: 14/14"
    @echo "PASS  complete authority corruption matrix"
    @echo "NOTE  proves Judy-AWS durability only; Praxis orchestration is not joined here"

# Stop the real Judy process while Praxis is active, then reopen exact run ledgers.
alpha-crash-matrix:
    cargo test --locked -p judy --test alpha_joined_process joined_praxis_process_stops_resume_green_or_explicit_non_green -- --exact --ignored --nocapture --test-threads=1
    @echo "PASS  joined Praxis/Judy crash rows: 16/16"
    @echo "PASS  green proof reopens and non-green no-repeat checks"
    @echo "NOTE  local Praxis + Judy S3 endpoint"

# Run the two human-facing Alpha acceptance cases and retain their proof bundles.
alpha1:
    #!/bin/sh
    set -eu

    cargo build --locked --quiet -p judy
    stamp="$(date +%s)"
    suffix="$(printf '%x' "$$")"
    base=$((47000 + ($$ % 400) * 2))
    evidence="target/judy-alpha1/manual-$stamp-$suffix"
    clean="a1-$stamp-$suffix-c"
    fault="a1-$stamp-$suffix-f"
    mkdir -p "$evidence"

    echo "1/2  Clean control"
    target/debug/judy verify praxis-s3 \
        --case clean \
        --run-id "$clean" \
        --aws-bind "0.0.0.0:$base" \
        --aws-endpoint "http://host.docker.internal:$base" \
        --ledger-dir "$evidence" \
        --timeout 120s

    fault_port=$((base + 1))
    echo "2/2  One Judy-selected post-commit response loss"
    target/debug/judy verify praxis-s3 \
        --case lost-response \
        --run-id "$fault" \
        --aws-bind "0.0.0.0:$fault_port" \
        --aws-endpoint "http://host.docker.internal:$fault_port" \
        --ledger-dir "$evidence" \
        --timeout 120s

    echo "PASS  Alpha 1 clean + faulted acceptance cases"
    echo "Proofs $evidence"

# Run the named M4.1 recovery rows and one public stop/resume demonstration.
recovery-matrix:
    cargo test --locked -p judy-store --lib -- --nocapture
    cargo test --locked -p judy-vm vm_tests::recovery_rejects_a_changed_decision_and_changed_semantic_state -- --exact
    cargo test --locked -p judy --test scenario_process named_process_crash_matrix_recovers_exactly_without_premature_green_output -- --exact
    cargo test --locked -p judy --test scenario_process durable_terminal_failure_is_published_and_reverified_without_becoming_green -- --exact
    cargo test --locked -p judy --test scenario_process corrupt_published_tip_reports_verified_fallback_without_silent_rewind -- --exact
    cargo test --locked -p judy --test scenario_process crash_hook_names_fail_closed_before_output_or_durable_mutation -- --exact
    @echo "PASS  M4.1 checkpoint matrix C01-C14"
    @echo "PASS  M4.1 terminal-proof matrix P01-P04"
    @echo "PASS  recovered authoritative transcripts equal uninterrupted controls"
    @echo "NOTE  C13/C14 simulate SQLite outcomes; physical disk/power failures are outside this local milestone"
    just recovery-demo

# Prove one finite-tape process stop against an uninterrupted control run.
recovery-demo:
    #!/bin/sh
    set -eu

    cargo build --locked --quiet -p judy

    work="$(mktemp -d "${TMPDIR:-/tmp}/judy-recovery-demo.XXXXXX")"
    trap 'rm -rf "$work"' EXIT HUP INT TERM
    binary="target/debug/judy"
    scenario="janet/scenarios/counter.janet"
    events="janet/scenarios/counter.events.jsonl"
    ledger="$work/recovery.sqlite"
    control="$work/control.jsonl"
    stopped="$work/stopped.jsonl"
    recovered="$work/recovered.jsonl"

    echo "1/4  Run the uninterrupted control"
    "$binary" run "$scenario" --events "$events" -o json >"$control"

    echo "2/4  Stop after the terminal proof commits, before a result can be emitted"
    set +e
    JUDY_TEST_CRASH_POINT=after-terminal-proof-publication-before-output \
        "$binary" run "$scenario" --events "$events" --ledger "$ledger" -o json >"$stopped"
    stopped_status=$?
    set -e
    if [ "$stopped_status" -ne 86 ]; then
        echo "FAIL: injected process exited $stopped_status; expected 86" >&2
        exit 1
    fi
    echo "     observed process exit 86"
    if grep -q '"kind":"result"' "$stopped"; then
        echo "FAIL: stopped process emitted a terminal result" >&2
        exit 1
    fi
    echo "     no terminal PASS was emitted before restart"

    echo "3/4  Resume from the same ledger and compare with the control"
    "$binary" run "$scenario" --events "$events" --ledger "$ledger" -o json >"$recovered"

    control_proof="$(sed -n 's/.*"proofId":"\([^"]*\)".*/\1/p' "$control" | tail -n 1)"
    recovered_proof="$(sed -n 's/.*"proofId":"\([^"]*\)".*/\1/p' "$recovered" | tail -n 1)"
    control_state="$(sed -n 's/.*"stateDigest":"\([^"]*\)".*/\1/p' "$control" | tail -n 1)"
    recovered_state="$(sed -n 's/.*"stateDigest":"\([^"]*\)".*/\1/p' "$recovered" | tail -n 1)"

    if [ -z "$control_proof" ] || [ -z "$control_state" ]; then
        echo "FAIL: control result did not contain proofId and stateDigest" >&2
        exit 1
    fi
    if [ "$control_proof" != "$recovered_proof" ]; then
        echo "FAIL: recovered proofId differs from the control" >&2
        exit 1
    fi
    if [ "$control_state" != "$recovered_state" ]; then
        echo "FAIL: recovered stateDigest differs from the control" >&2
        exit 1
    fi
    echo "     proofId equal:     $control_proof"
    echo "     stateDigest equal: $control_state"

    echo "4/4  Reopen the completed ledger for the human recovery view"
    "$binary" run "$scenario" --events "$events" --ledger "$ledger"

ci: fmt-check check lint test doc
aws-janet-fault:
    cargo run --locked --quiet -p judy -- aws-fault-demo
