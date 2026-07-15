//! Test-only process stops at named joined-orchestration boundaries.
//!
//! Production runs have no crash point. Tests must opt in through one closed
//! environment value; unknown names fail before setup so a misspelling cannot
//! silently turn a recovery experiment into a green ordinary run.

const EXIT: i32 = 86;

/// Named durable boundaries available to the real-process matrix.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum CrashPoint {
    AfterApplyIntent,
    BeforeAppliedPublication,
    AfterAppliedPublication,
    AfterReadyPublication,
    AfterReconcilePublication,
    AfterDeleteIntent,
    BeforeDeleteAcknowledgementPublication,
    AfterDeleteAcknowledgementPublication,
    AfterDeletedPublication,
    AfterServerJoin,
    AfterTerminalProofPublication,
}

impl CrashPoint {
    const fn name(self) -> &'static str {
        match self {
            Self::AfterApplyIntent => "after-apply-intent",
            Self::BeforeAppliedPublication => "before-applied-publication",
            Self::AfterAppliedPublication => "after-applied-publication",
            Self::AfterReadyPublication => "after-ready-publication",
            Self::AfterReconcilePublication => "after-reconcile-publication",
            Self::AfterDeleteIntent => "after-delete-intent",
            Self::BeforeDeleteAcknowledgementPublication => {
                "before-delete-acknowledgement-publication"
            }
            Self::AfterDeleteAcknowledgementPublication => {
                "after-delete-acknowledgement-publication"
            }
            Self::AfterDeletedPublication => "after-deleted-publication",
            Self::AfterServerJoin => "after-server-join",
            Self::AfterTerminalProofPublication => "after-terminal-proof-publication",
        }
    }
}

/// Validated optional process-stop selection.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct CrashProbe(Option<CrashPoint>);

impl CrashProbe {
    pub(super) fn from_environment() -> Result<Self, String> {
        let value = match std::env::var("JUDY_ALPHA_TEST_CRASH_POINT") {
            Ok(value) => value,
            Err(std::env::VarError::NotPresent) => return Ok(Self(None)),
            Err(std::env::VarError::NotUnicode(_)) => {
                return Err("JUDY_ALPHA_TEST_CRASH_POINT must be valid UTF-8".to_owned());
            }
        };
        let point = ALL.iter().copied().find(|point| point.name() == value).ok_or_else(|| {
            format!(
                "JUDY_ALPHA_TEST_CRASH_POINT must be one of: {}",
                ALL.map(CrashPoint::name).join(", ")
            )
        })?;
        Ok(Self(Some(point)))
    }

    pub(super) fn reach(self, point: CrashPoint) {
        if self.0 == Some(point) {
            std::process::exit(EXIT);
        }
    }
}

const ALL: [CrashPoint; 11] = [
    CrashPoint::AfterApplyIntent,
    CrashPoint::BeforeAppliedPublication,
    CrashPoint::AfterAppliedPublication,
    CrashPoint::AfterReadyPublication,
    CrashPoint::AfterReconcilePublication,
    CrashPoint::AfterDeleteIntent,
    CrashPoint::BeforeDeleteAcknowledgementPublication,
    CrashPoint::AfterDeleteAcknowledgementPublication,
    CrashPoint::AfterDeletedPublication,
    CrashPoint::AfterServerJoin,
    CrashPoint::AfterTerminalProofPublication,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_human_readable() {
        let mut names = ALL.map(CrashPoint::name).to_vec();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), ALL.len());
        assert!(names.iter().all(|name| name.contains('-')));
    }
}
