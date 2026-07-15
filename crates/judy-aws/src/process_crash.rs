//! Closed process-stop probes for the joined Alpha recovery matrix.
//!
//! These hooks are inert unless a test process supplies the exact environment
//! variable. They sit beside the real durable operations so the matrix stops
//! the same Judy process while Praxis is actively awaiting its AWS response.

/// Environment variable selecting one real-process AWS fault boundary.
pub const TEST_PROCESS_CRASH_ENV: &str = "JUDY_AWS_TEST_CRASH_POINT";

const EXIT: i32 = 86;
const NAMES: [&str; 5] = [
    "after-effect-intent",
    "after-scenario-intent",
    "after-effect-attempt",
    "before-effect-outcome",
    "after-effect-outcome",
];

#[derive(Clone, Copy)]
pub enum Point {
    AfterEffectIntent,
    AfterScenarioIntent,
    AfterEffectAttempt,
    BeforeEffectOutcome,
    AfterEffectOutcome,
}

impl Point {
    const fn name(self) -> &'static str {
        match self {
            Self::AfterEffectIntent => NAMES[0],
            Self::AfterScenarioIntent => NAMES[1],
            Self::AfterEffectAttempt => NAMES[2],
            Self::BeforeEffectOutcome => NAMES[3],
            Self::AfterEffectOutcome => NAMES[4],
        }
    }
}

/// Reject an invalid crash experiment before a server accepts SUT traffic.
///
/// # Errors
///
/// Returns a bounded diagnostic when the variable is non-UTF-8 or not one of
/// the closed supported boundaries.
pub fn validate_test_process_crash_environment() -> Result<(), String> {
    match std::env::var(TEST_PROCESS_CRASH_ENV) {
        Ok(value) if NAMES.contains(&value.as_str()) => Ok(()),
        Ok(_) => Err(format!("{TEST_PROCESS_CRASH_ENV} must be one of: {}", NAMES.join(", "))),
        Err(std::env::VarError::NotPresent) => Ok(()),
        Err(std::env::VarError::NotUnicode(_)) => {
            Err(format!("{TEST_PROCESS_CRASH_ENV} must be valid UTF-8"))
        }
    }
}

pub fn reach(point: Point) {
    if std::env::var(TEST_PROCESS_CRASH_ENV).as_deref() == Ok(point.name()) {
        std::process::exit(EXIT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_names_cover_each_boundary_once() {
        let mut names = NAMES.to_vec();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), NAMES.len());
    }
}
