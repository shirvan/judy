//! Named debug-only process stops for the recovery correctness matrix.
//!
//! These hooks are deliberately process exits, not returned errors. Exit code
//! 86 skips Rust destructors and therefore forces the next Judy invocation to
//! trust only bytes that reached the durable ledger. Production builds never
//! read the test environment variable and cannot activate this mechanism.

/// Exit status reserved for an intentional recovery-matrix process stop.
pub(super) const TEST_CRASH_EXIT_CODE: i32 = 86;

/// Stable runner boundaries exercised by real-process recovery tests.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum CrashPoint {
    /// One event checkpoint is authoritative and the remaining tape is unread.
    AfterEventCheckpointPublication,
    /// The terminal checkpoint is authoritative, but replay has not started.
    AfterFinalCheckpointPublication,
    /// A replacement worker is reconstructing an acknowledged publication.
    DuringRecoveryReplay,
    /// Independent replay passed, but no terminal proof has been published.
    AfterReplayVerificationBeforeProofPublication,
    /// The terminal proof is durable, but no terminal result has been presented.
    AfterTerminalProofPublicationBeforeOutput,
}

impl CrashPoint {
    #[cfg(debug_assertions)]
    const AFTER_EVENT_CHECKPOINT_PUBLICATION: &'static str = "after-event-checkpoint-publication";
    #[cfg(debug_assertions)]
    const AFTER_FINAL_CHECKPOINT_PUBLICATION: &'static str = "after-final-checkpoint-publication";
    #[cfg(debug_assertions)]
    const DURING_RECOVERY_REPLAY: &'static str = "during-recovery-replay";
    #[cfg(debug_assertions)]
    const AFTER_REPLAY_VERIFICATION_BEFORE_PROOF_PUBLICATION: &'static str =
        "after-replay-verification-before-proof-publication";
    #[cfg(debug_assertions)]
    const AFTER_TERMINAL_PROOF_PUBLICATION_BEFORE_OUTPUT: &'static str =
        "after-terminal-proof-publication-before-output";

    #[cfg(debug_assertions)]
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            Self::AFTER_EVENT_CHECKPOINT_PUBLICATION => Ok(Self::AfterEventCheckpointPublication),
            Self::AFTER_FINAL_CHECKPOINT_PUBLICATION => Ok(Self::AfterFinalCheckpointPublication),
            Self::DURING_RECOVERY_REPLAY => Ok(Self::DuringRecoveryReplay),
            Self::AFTER_REPLAY_VERIFICATION_BEFORE_PROOF_PUBLICATION => {
                Ok(Self::AfterReplayVerificationBeforeProofPublication)
            }
            Self::AFTER_TERMINAL_PROOF_PUBLICATION_BEFORE_OUTPUT => {
                Ok(Self::AfterTerminalProofPublicationBeforeOutput)
            }
            _ => Err(format!(
                "JUDY_TEST_CRASH_POINT must be one of: {}, {}, {}, {}, {}",
                Self::AFTER_EVENT_CHECKPOINT_PUBLICATION,
                Self::AFTER_FINAL_CHECKPOINT_PUBLICATION,
                Self::DURING_RECOVERY_REPLAY,
                Self::AFTER_REPLAY_VERIFICATION_BEFORE_PROOF_PUBLICATION,
                Self::AFTER_TERMINAL_PROOF_PUBLICATION_BEFORE_OUTPUT,
            )),
        }
    }
}

/// One optional, invocation-scoped process stop selected before case mutation.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct CrashProbe {
    point: Option<CrashPoint>,
}

impl CrashProbe {
    /// Parse the exact hook name in debug builds; release builds stay inert.
    #[cfg(debug_assertions)]
    pub(super) fn from_environment(has_ledger: bool) -> Result<Self, String> {
        let point = match std::env::var("JUDY_TEST_CRASH_POINT") {
            Ok(value) => Some(CrashPoint::parse(&value)?),
            Err(std::env::VarError::NotPresent) => None,
            Err(std::env::VarError::NotUnicode(_)) => {
                return Err("JUDY_TEST_CRASH_POINT must be valid UTF-8".to_owned());
            }
        };
        if point.is_some() && !has_ledger {
            return Err(
                "JUDY_TEST_CRASH_POINT requires --ledger so the stopped run can recover".to_owned()
            );
        }
        Ok(Self { point })
    }

    /// Do not inspect ambient test controls in production executables.
    #[cfg(not(debug_assertions))]
    pub(super) const fn from_environment(_has_ledger: bool) -> Result<Self, String> {
        Ok(Self { point: None })
    }

    /// Stop immediately when the runner reaches the configured boundary.
    pub(super) fn reach(self, point: CrashPoint) {
        if self.point == Some(point) {
            std::process::exit(TEST_CRASH_EXIT_CODE);
        }
    }

    /// Reject a recovery-only hook before consuming or presenting a fresh tape.
    pub(super) fn require_recovery_publication(self, has_publication: bool) -> Result<(), String> {
        if self.point == Some(CrashPoint::DuringRecoveryReplay) && !has_publication {
            return Err(
                "during-recovery-replay requires an already published checkpoint in --ledger"
                    .to_owned(),
            );
        }
        Ok(())
    }

    /// Reject P01 when the loaded checkpoint is already terminal and no final
    /// publication will occur during this invocation.
    pub(super) fn require_final_publication(self, will_publish: bool) -> Result<(), String> {
        if self.point == Some(CrashPoint::AfterFinalCheckpointPublication) && !will_publish {
            return Err("after-final-checkpoint-publication requires a run that has not finalized"
                .to_owned());
        }
        Ok(())
    }

    /// A configured post-publication hook must never be silently skipped. If
    /// execution reaches this check, neither publication hook actually fired.
    pub(super) fn reject_missed_publication_hook(self) -> Result<(), String> {
        match self.point {
            Some(CrashPoint::AfterEventCheckpointPublication) => {
                Err("after-event-checkpoint-publication was not reached by the supplied tape"
                    .to_owned())
            }
            Some(CrashPoint::AfterFinalCheckpointPublication) => {
                Err("after-final-checkpoint-publication was not reached by this invocation"
                    .to_owned())
            }
            _ => Ok(()),
        }
    }
}
