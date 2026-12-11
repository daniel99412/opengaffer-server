//! Errors returned by the match engine.
//!
//! Invalid input is always reported through a [`SimError`]; the engine never
//! panics.

use crate::model::TeamSide;

/// Everything that can go wrong while validating or simulating a match.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SimError {
    /// A team brought no players at all.
    #[error("{team:?} team has no players")]
    EmptyTeam {
        /// Offending side.
        team: TeamSide,
    },

    /// A team brought fewer than eleven players.
    #[error("{team:?} team has {players} players; at least 11 are required")]
    NotEnoughPlayers {
        /// Offending side.
        team: TeamSide,
        /// Number of players supplied.
        players: usize,
    },

    /// Two players of the same team share an id.
    #[error("{team:?} team has duplicate player id `{player_id}`")]
    DuplicatePlayerId {
        /// Offending side.
        team: TeamSide,
        /// Repeated id.
        player_id: String,
    },

    /// An ability value falls outside `1..=100`.
    #[error("player `{player_id}` of the {team:?} team has ability {ability}; expected 1..=100")]
    AbilityOutOfRange {
        /// Offending side.
        team: TeamSide,
        /// Player id.
        player_id: String,
        /// Invalid ability.
        ability: u8,
    },

    /// Both snapshots describe the same team.
    #[error("home and away teams share the same id `{0}`")]
    DuplicateTeamId(String),

    /// The report could not be serialised for fingerprinting.
    #[error("could not serialise report: {0}")]
    Serialization(String),
}
