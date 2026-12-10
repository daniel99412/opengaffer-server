//! Errors produced by definition validation and by the scheduling/ranking
//! algorithms.

use crate::ids::{PhaseId, TeamId};

/// Everything that can go wrong inside the rules engine.
///
/// The engine never panics on bad input: invalid definitions are rejected with
/// a [`RuleError`], and runtime helpers return one when the supplied data does
/// not fit the requested operation.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RuleError {
    /// A competition must declare at least one phase.
    #[error("a competition must declare at least one phase")]
    NoPhases,

    /// Two phases share the same [`PhaseId`].
    #[error("duplicate phase id `{0}`")]
    DuplicatePhase(PhaseId),

    /// A phase references a phase that does not exist.
    #[error("phase `{phase}` references unknown phase `{reference}`")]
    UnknownPhase {
        /// Phase that contains the bad reference.
        phase: PhaseId,
        /// Missing phase.
        reference: PhaseId,
    },

    /// A phase references itself.
    #[error("phase `{phase}` cannot reference itself")]
    SelfReference {
        /// Phase that references itself.
        phase: PhaseId,
    },

    /// A phase reads from or writes to a phase that is not declared later.
    #[error("phase `{phase}` references `{reference}`, which is not a later phase")]
    ForwardReference {
        /// Phase that contains the bad reference.
        phase: PhaseId,
        /// Phase that is not strictly later.
        reference: PhaseId,
    },

    /// An entrant source is not coherent with the phase it belongs to.
    #[error("phase `{phase}` has an invalid entrant source: {reason}")]
    InvalidEntrants {
        /// Phase with the invalid source.
        phase: PhaseId,
        /// Why the source is invalid.
        reason: String,
    },

    /// The declared [`crate::model::PhaseKind`] does not match the format.
    #[error("phase `{phase}` declares a kind that does not match its format")]
    PhaseKindMismatch {
        /// Phase with the mismatch.
        phase: PhaseId,
    },

    /// League/group phases need at least one tiebreaker.
    #[error("phase `{0}` must declare at least one tiebreaker")]
    EmptyTiebreakers(PhaseId),

    /// Group counts, sizes or qualifiers are inconsistent.
    #[error("phase `{phase}` has invalid group math: {reason}")]
    InvalidGroupMath {
        /// Phase with the invalid math.
        phase: PhaseId,
        /// Why the group math is invalid.
        reason: String,
    },

    /// Knockout legs, aggregate and away-goal settings are inconsistent.
    #[error("phase `{phase}` has an invalid knockout configuration: {reason}")]
    InvalidAggregate {
        /// Phase with the invalid configuration.
        phase: PhaseId,
        /// Why the configuration is invalid.
        reason: String,
    },

    /// A rank range is empty, zero-based or inverted.
    #[error("invalid rank range {from}..={to}")]
    InvalidRankRange {
        /// First position of the range.
        from: u16,
        /// Last position of the range.
        to: u16,
    },

    /// A qualification rule points at a phase that is not strictly later.
    #[error("qualification from phase `{phase}` targets `{to}`, which is not a later phase")]
    InvalidQualification {
        /// Phase that owns the rule.
        phase: PhaseId,
        /// Target that is not later.
        to: PhaseId,
    },

    /// A qualification rule source is not coherent with its phase.
    #[error("phase `{phase}` has an invalid qualification rule: {reason}")]
    InvalidQualificationSource {
        /// Phase that owns the rule.
        phase: PhaseId,
        /// Why the source is invalid.
        reason: String,
    },

    /// Scheduling requires at least two teams.
    #[error("at least two teams are required, got {0}")]
    NotEnoughTeams(usize),

    /// The same team appears twice in a list where each team must be unique.
    #[error("duplicate team `{0}`")]
    DuplicateTeam(TeamId),

    /// The team count does not fill the requested groups exactly.
    #[error(
        "cannot split {teams} teams into {groups} groups of {teams_per_group} (expected {expected})"
    )]
    GroupSizeMismatch {
        /// Teams supplied.
        teams: usize,
        /// Groups requested.
        groups: usize,
        /// Teams requested per group.
        teams_per_group: usize,
        /// Teams required by the group configuration.
        expected: usize,
    },

    /// A group-stage request is structurally invalid on its own.
    #[error("invalid group request: {reason}")]
    InvalidGroupRequest {
        /// Why the request is invalid.
        reason: String,
    },

    /// The bracket cannot be built from the supplied team and bye counts.
    #[error("cannot build a bracket from {teams} teams and {byes} byes")]
    InvalidBracket {
        /// Teams supplied.
        teams: usize,
        /// Byes requested.
        byes: usize,
    },

    /// The two legs do not describe the same tie.
    #[error("the two legs do not describe the same tie")]
    MismatchedLegs,

    /// A penalty shoot-out is required but no penalty score was supplied.
    #[error("a penalty shoot-out is required but no penalty score was supplied")]
    MissingPenalties,

    /// A match result contradicts the rules it is evaluated against.
    #[error("inconsistent match result: {reason}")]
    InconsistentResult {
        /// Why the result is inconsistent.
        reason: String,
    },

    /// The tie is level and no configured rule can break it.
    #[error("the tie is level and no configured rule can break it: {reason}")]
    UnresolvedTie {
        /// Why the tie could not be resolved.
        reason: String,
    },

    /// No [`crate::model::PhaseOutcome`] was supplied for a referenced phase.
    #[error("no outcome supplied for phase `{0}`")]
    UnknownPhaseOutcome(PhaseId),

    /// A group-based qualification needs group rankings, but none were supplied.
    #[error("phase `{0}` has no group rankings")]
    MissingGroupOutcome(PhaseId),

    /// A phase ranking is shorter than the requested position.
    #[error("phase `{phase}` has no ranked team at position {rank}")]
    MissingRank {
        /// Phase whose ranking is too short.
        phase: PhaseId,
        /// Requested position.
        rank: u16,
    },

    /// A knockout outcome has no recorded winner.
    #[error("phase `{0}` has no recorded winner")]
    MissingWinner(PhaseId),

    /// The same team was selected twice while resolving qualification.
    #[error("team `{0}` qualified more than once")]
    DuplicateQualifier(TeamId),
}
