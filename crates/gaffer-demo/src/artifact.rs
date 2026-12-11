//! Structured artifacts captured while a season is played.
//!
//! The public [`SeasonReport`](crate::SeasonReport) is built for display and
//! only carries names. Persistence needs the underlying demo ids and match
//! reports, so the pipeline keeps them here before they are written to
//! PostgreSQL.

use gaffer_sim::MatchReport;

use crate::model::SeasonReport;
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
