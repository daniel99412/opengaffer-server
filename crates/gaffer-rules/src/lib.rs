//! Pure competition-rules engine for OpenGaffer.
//!
//! The crate is deliberately dependency-light and side-effect free: no
//! database, network, clock or file access. Given the same definitions and
//! results it always produces the same fixtures, tables and qualifiers.
//!
//! # Building blocks
//!
//! - [`CompetitionDefinition`] describes phases, entrants, formats and
//!   qualification rules. [`CompetitionDefinition::validate`] checks it.
//! - [`round_robin`], [`group_stage`] and [`knockout_bracket`] generate
//!   deterministic schedules.
//! - [`rank_table`] ranks a table using ordered tiebreakers and records a
//!   [`RuleTrace`].
//! - [`resolve_aggregate`] resolves two-legged knockout ties.
//! - [`resolve_entrants`] and [`resolve_qualification`] move teams between
//!   phases.
//!
//! # Example
//!
//! ```
//! use gaffer_rules::{Legs, TeamId, round_robin};
//!
//! let teams: Vec<TeamId> = (1..=4).map(|n| TeamId::new(format!("t{n}"))).collect();
//! let fixtures = round_robin(&teams, Legs::Single).expect("valid input");
//!
//! assert_eq!(fixtures.len(), 6);
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod aggregate;
pub mod error;
pub mod ids;
pub mod model;
pub mod qualify;
pub mod schedule;
pub mod table;
pub mod trace;

mod validate;

pub use aggregate::{resolve_aggregate, resolve_single_leg};
pub use error::RuleError;
pub use ids::{CompetitionId, PhaseId, TeamId};
pub use model::*;
pub use qualify::{group_qualifiers, resolve_entrants, resolve_qualification};
pub use schedule::{group_stage, knockout_bracket, round_robin};
pub use table::rank_table;
pub use trace::{RuleTrace, TraceDecision, TraceEntry};
