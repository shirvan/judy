//! Human-first explanation of one published Praxis/S3 Alpha proof.
//!
//! Rendering does not infer facts or recompute AWS/Praxis state. The first line
//! and every detail line use the same finalized typed value as the process exit.

use super::{PraxisS3Case, terminal::AlphaTerminalProof};

/// Print the bounded public result in review order rather than journal order.
pub(super) fn print(proof: &AlphaTerminalProof) {
    let observation = &proof.observation;
    if proof.reopened {
        println!("PASS — Judy revalidated the previously published Praxis/S3 proof");
        println!(
            "History  the retained proof records configure → apply → Ready → reconcile → normal delete"
        );
        println!("Current  no Praxis or AWS-emulator lifecycle was rerun by this process");
    } else {
        println!("PASS — Praxis managed and normally deleted one S3 bucket through Judy");
        println!(
            "Tested   configure isolated account → apply bucket → reach Ready → reconcile → normal delete"
        );
    }
    println!(
        "Praxis   deployment {} · resource {} generation {} · {} contiguous events",
        observation.apply_status,
        observation.resource_status,
        observation.resource_generation,
        observation.event_count
    );
    println!(
        "AWS      {} bucket before delete · {} committed create · {} already-owned retry",
        observation.aws_buckets_before_delete,
        observation.committed_create_count,
        observation.already_owned_count
    );
    println!(
        "Fault    {}",
        match observation.case {
            PraxisS3Case::Clean => format!(
                "clean control; {} response losses observed",
                observation.completed_fault_count
            ),
            PraxisS3Case::LostResponse => format!(
                "Judy scenario policy selected one post-commit loss; {} dropped response and {} durable zero-byte outcome",
                observation.dropped_create_count, observation.completed_fault_count
            ),
        }
    );
    println!(
        "Reconcile drift {} · correction {}",
        yes_no(observation.reconcile_drift),
        yes_no(observation.reconcile_correcting)
    );
    println!(
        "Cleanup  Praxis {} · {} Judy buckets remaining · server joined {}",
        observation.delete_status,
        observation.aws_buckets_after_delete,
        yes_no(observation.server_joined)
    );
    println!(
        "Recovery {} run · restored from {} · final checkpoint {}",
        if observation.resumed { "resumed" } else { "fresh" },
        observation.restored_phase,
        &observation.orchestration_checkpoint[..12]
    );
    println!("         run ledger {}", observation.run_ledger.display());
    println!(
        "Publish  {}",
        if proof.reopened {
            "validated the existing durable proof; did not rewrite it"
        } else {
            "atomically wrote and synced a new durable proof"
        }
    );
    println!(
        "Names    account {} · deployment {} · bucket {}",
        observation.account_alias, observation.deployment_key, observation.bucket_name
    );
    println!("Evidence AWS ledger {}", observation.aws_ledger.display());
    if let Some(path) = &observation.scenario_ledger {
        println!("         scenario ledger {}", path.display());
    }
    println!(
        "         Praxis events {} · terminal facts {}",
        &observation.praxis_authority.event_head[..12],
        &observation.praxis_authority.terminal_head[..12]
    );
    if let Some(checkpoint) = &observation.scenario_checkpoint {
        println!(
            "Binding  scenario checkpoint {} · AWS commit ordinal {} · unresolved {}",
            &checkpoint[..checkpoint.len().min(12)],
            observation
                .accepted_commit_ordinal
                .map_or_else(|| "none".to_owned(), |ordinal| ordinal.to_string()),
            observation
                .unresolved_commit_ordinal
                .map_or_else(|| "none".to_owned(), |ordinal| ordinal.to_string())
        );
    }
    println!("Proof    {} · {}", &proof.proof_id[..12], proof.path.display());
    println!(
        "Authority AWS {} · Praxis {}",
        &proof.aws.authority_head[..12],
        &observation.praxis_authority.terminal_head[..12]
    );
    println!("Scope    narrow S3 Alpha envelope · local Judy S3 endpoint + public Praxis HTTP");
}

const fn yes_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}
