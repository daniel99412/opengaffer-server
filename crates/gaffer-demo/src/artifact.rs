//! Structured artifacts captured while a season is played.
//!
//! The public [`SeasonReport`](crate::SeasonReport) is built for display and
//! only carries names. Persistence needs the underlying demo ids and match
//! reports, so the pipeline keeps them here before they are written to
//! PostgreSQL.

use gaffer_sim::{MatchReport, Position};

use crate::model::{CupReport, ScorerLine, SeasonReport, TableLine, TransferRecord};
use crate::world::World;

/// A simulated match together with the fixture metadata needed to persist it.
pub(crate) struct PlayedMatch {
    /// Matchday / round number (`100 + bracket round` for Liguilla fixtures).
    pub(crate) round: i32,
    /// Leg number within the fixture (1 for the league, 1 or 2 for ties).
    pub(crate) leg: i16,
    /// Home club demo id, e.g. `club-01`.
    pub(crate) home_club: String,
    /// Away club demo id, e.g. `club-02`.
    pub(crate) away_club: String,
    /// Full engine report, including goals, cards, injuries and trace hash.
    pub(crate) report: MatchReport,
}

/// A completed transfer captured with stable demo ids instead of display names.
pub(crate) struct TransferMove {
    /// Player demo id, e.g. `p0007`.
    pub(crate) player_id: String,
    /// Club the player left (`None` for a free agent).
    pub(crate) from_club_id: Option<String>,
    /// Club the player joined.
    pub(crate) to_club_id: String,
    /// Fee in thousands, as used by the demo market.
    pub(crate) fee: i64,
    /// Wage in thousands per year after the move.
    pub(crate) wage: i64,
}

/// The competitive core of a season, before the offseason rewrites the world.
pub(crate) struct SeasonCore {
    /// Completed transfers in chronological order.
    pub(crate) transfers: Vec<TransferRecord>,
    /// Transfers with demo ids, aligned with [`Self::transfers`].
    pub(crate) transfer_moves: Vec<TransferMove>,
    /// Final league table.
    pub(crate) table: Vec<TableLine>,
    /// Top scorers.
    pub(crate) top_scorers: Vec<ScorerLine>,
    /// Liguilla bracket.
    pub(crate) cup: CupReport,
    /// Overall champion.
    pub(crate) champion: Option<String>,
    /// League fixtures played.
    pub(crate) league_matches: usize,
    /// Liguilla matches played.
    pub(crate) cup_matches: usize,
    /// Goals scored.
    pub(crate) goals: u32,
    /// Yellow cards.
    pub(crate) yellow_cards: u32,
    /// Red cards.
    pub(crate) red_cards: u32,
    /// Injuries.
    pub(crate) injuries: u32,
    /// Every league and Liguilla match, in playing order.
    pub(crate) matches: Vec<PlayedMatch>,
    /// Per-player goal tally for the season.
    pub(crate) tally: Vec<u32>,
}

/// Everything a played season produces before it is rendered or persisted.
pub(crate) struct SeasonArtifacts {
    /// Display-oriented report handed to callers and tests.
    pub(crate) report: SeasonReport,
    /// Final in-memory world (post transfers, post season).
    pub(crate) world: World,
    /// Every league and Liguilla match, in playing order.
    pub(crate) matches: Vec<PlayedMatch>,
    /// Every completed transfer, in execution order.
    pub(crate) transfers: Vec<TransferMove>,
}

/// A club's persisted state at one point in the career.
pub(crate) struct ClubSnapshot {
    /// Demo club id, e.g. `club-01`.
    pub(crate) id: String,
    /// Club display name.
    pub(crate) name: String,
    /// Transfer budget in thousands.
    pub(crate) budget: i64,
    /// Wage budget in thousands.
    pub(crate) wage_budget: i64,
    /// Sporting reputation derived from squad ability.
    pub(crate) reputation: i32,
}

/// A player's persisted state at one point in the career.
pub(crate) struct PlayerSnapshot {
    /// Demo player id, e.g. `p0042`.
    pub(crate) id: String,
    /// Player display name.
    pub(crate) name: String,
    /// Playing position.
    pub(crate) position: Position,
    /// Current ability, 1..=100.
    pub(crate) ability: u8,
    /// Potential ability, 1..=100.
    pub(crate) potential: u8,
    /// Current club demo id, or `None` for a free agent.
    pub(crate) club: Option<String>,
    /// Wage in thousands per year.
    pub(crate) wage: i64,
    /// Remaining contract length in years (`0` for free agents).
    pub(crate) contract_years: u8,
}

/// The persistent slice of a whole world at one point in the career.
pub(crate) struct WorldSnapshot {
    /// Every club, in generation order.
    pub(crate) clubs: Vec<ClubSnapshot>,
    /// Every player, including free agents.
    pub(crate) players: Vec<PlayerSnapshot>,
}

/// An injury or suspension active when a season finished.
pub(crate) struct AvailabilitySnapshot {
    /// Demo player id.
    pub(crate) player_id: String,
    /// `injury` or `suspension`.
    pub(crate) kind: &'static str,
    /// Human-readable reason.
    pub(crate) reason: String,
    /// Matches the player is expected to miss.
    pub(crate) matches_remaining: i16,
}

/// One season's worth of persistence artifacts.
pub(crate) struct SeasonCapture {
    /// Every league and Liguilla match, in playing order.
    pub(crate) matches: Vec<PlayedMatch>,
    /// Every completed transfer, in execution order.
    pub(crate) transfers: Vec<TransferMove>,
    /// Injuries and suspensions active at the final whistle.
    pub(crate) availability: Vec<AvailabilitySnapshot>,
    /// World state after that season's offseason ran.
    pub(crate) after: WorldSnapshot,
}

/// Everything a career produces for persistence.
pub(crate) struct CareerCapture {
    /// World state before the first transfer window.
    pub(crate) initial: WorldSnapshot,
    /// Per-season artifacts, oldest first.
    pub(crate) seasons: Vec<SeasonCapture>,
}
