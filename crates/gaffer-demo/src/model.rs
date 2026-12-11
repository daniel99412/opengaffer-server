//! Public data structures produced by the season demo.
//!
//! These types are plain data so tests, the CLI and any future consumer can
//! inspect the demo without touching the in-memory world.

/// Configuration for a demo run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DemoConfig {
    /// Master seed for fake data, transfers, matches and the digest.
    pub seed: u64,
    /// Number of clubs in the league (8..=20).
    pub clubs: usize,
}

impl Default for DemoConfig {
    fn default() -> Self {
        Self {
            seed: 42,
            clubs: 18,
        }
    }
}

/// A completed transfer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferRecord {
    /// Player display name.
    pub player: String,
    /// Selling club, or `Free agent`.
    pub from: String,
    /// Buying club.
    pub to: String,
    /// Fee in thousands (`0` for a free agent).
    pub fee: i64,
}

/// One row of the final league table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableLine {
    /// Final position, 1-based.
    pub position: usize,
    /// Club display name.
    pub club: String,
    /// Matches played.
    pub played: u32,
    /// Wins.
    pub won: u32,
    /// Draws.
    pub drawn: u32,
    /// Losses.
    pub lost: u32,
    /// Goals scored.
    pub goals_for: u32,
    /// Goals conceded.
    pub goals_against: u32,
    /// Goal difference.
    pub goal_difference: i32,
    /// Points.
    pub points: u32,
}

/// A top scorer across league and Liguilla.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScorerLine {
    /// Player display name.
    pub player: String,
    /// Club display name.
    pub club: String,
    /// Goals scored.
    pub goals: u32,
}

/// One two-legged Liguilla tie.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CupTieReport {
    /// Round label (`Quarter-finals`, `Semi-finals`, `Final`).
    pub round: String,
    /// First-leg host.
    pub home: String,
    /// First-leg visitor.
    pub away: String,
    /// Goals per leg, first-leg host first in both legs.
    pub legs: Vec<(u8, u8)>,
    /// Aggregate for the first-leg host and visitor.
    pub aggregate: (u16, u16),
    /// Shoot-out score from the first-leg host perspective, when used.
    pub penalties: Option<(u8, u8)>,
    /// Winning club.
    pub winner: String,
    /// How the tie was decided (`aggregate`, `penalties`, …).
    pub decided_by: String,
}

/// The completed Liguilla.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CupReport {
    /// Ties in bracket order, quarter-finals first.
    pub ties: Vec<CupTieReport>,
    /// Tournament winner.
    pub champion: Option<String>,
}

/// Post-window squad summary used to verify the minimums.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClubSummary {
    /// Club display name.
    pub club: String,
    /// Players under contract.
    pub players: usize,
    /// Goalkeepers under contract.
    pub goalkeepers: usize,
    /// Remaining transfer budget in thousands.
    pub budget: i64,
    /// Annual wage bill in thousands.
    pub wage_bill: i64,
}

/// Everything a demo run produces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeasonReport {
    /// Seed used for the run.
    pub seed: u64,
    /// Number of clubs.
    pub clubs: usize,
    /// Completed transfers.
    pub transfers: Vec<TransferRecord>,
    /// Final league standings, best first.
    pub table: Vec<TableLine>,
    /// Top ten scorers.
    pub top_scorers: Vec<ScorerLine>,
    /// Liguilla bracket and champion.
    pub cup: CupReport,
    /// Overall champion.
    pub champion: Option<String>,
    /// League fixtures played.
    pub league_matches: usize,
    /// Liguilla matches played.
    pub cup_matches: usize,
    /// Goals across league and Liguilla.
    pub goals: u32,
    /// Yellow cards across league and Liguilla.
    pub yellow_cards: u32,
    /// Red cards across league and Liguilla.
    pub red_cards: u32,
    /// Injuries across league and Liguilla.
    pub injuries: u32,
    /// Stable digest of the whole season.
    pub digest: String,
    /// Post-window squad summaries.
    pub club_summaries: Vec<ClubSummary>,
}
