//! Scenario declarations and the typed Rust/Janet exchange boundary.
//!
//! Data flows in one direction through four bounded contexts:
//!
//! 1. [`GenericScenario`] declares pure policy and hard budgets.
//! 2. [`NormalizedEvent`] carries an ordered fact from an identified source.
//! 3. [`ScenarioDispatch`] gives checked-in Janet one fixed operation.
//! 4. [`ScenarioDecision`] returns model and policy proposals for Rust to
//!    validate before recording evidence or authorizing any effect.
//!
//! The schema is deliberately closed with `deny_unknown_fields`. Deserializing
//! a value establishes its shape; explicit `validate` methods then establish
//! semantic bounds and cross-field invariants. Neither step establishes that an
//! external fact is true or that a fault proposal may execute.

mod declaration;
mod exchange;
mod expression;
mod state;
mod temporal;
mod validation;

pub use declaration::*;
pub use exchange::*;
pub use expression::*;
pub use state::*;
pub use temporal::*;
pub use validation::ScenarioValidationError;

/// Scenario, normalized-event, dispatch, and decision schema version.
pub const SCENARIO_SCHEMA_VERSION: u32 = 1;

#[cfg(test)]
mod tests;
