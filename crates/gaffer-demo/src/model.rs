//! Public data structures produced by the season demo.
//!
//! These types are plain data so tests, the CLI and any future consumer can
//! inspect the demo without touching the in-memory world.

use serde_json::{Value, json};

/// Configuration for a demo run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DemoConfig {
    /// Master seed for fake data, transfers, matches and the digest.
    pub seed: u64,
    /// Number of clubs in the league (8..=20).
    pub clubs: usize,
    /// Number of seasons in the career (1..=10).
    pub seasons: usize,
}

impl Default for DemoConfig {
    fn default() -> Self {
        Self {
            seed: 42,
            clubs: 18,
            seasons: 3,
        }
    }
}

/// A completed transfer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferRecord {
    /// One-based season in which the move happened.
    pub season: usize,
    /// Stable demo player id, e.g. `p0042`.
    pub player_id: String,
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

impl CupReport {
    /// Serialises the bracket into the JSON document persisted in
    /// `world.season_brackets` and served by `liguilla.bracket`.
    ///
    /// Ties are grouped into rounds without reordering them: `Quarter-finals`,
    /// `Semi-finals` and `Final` keep the bracket order produced by the engine.
    #[must_use]
    pub fn to_bracket_json(&self) -> Value {
        let mut rounds: Vec<(String, Vec<Value>)> = Vec::new();

        for tie in &self.ties {
            let legs: Vec<Value> = tie
                .legs
                .iter()
                .map(|(home, away)| {
                    json!({
                        "home_goals": home,
                        "away_goals": away,
                    })
                })
                .collect();

            let tie_json = json!({
                "home": &tie.home,
                "away": &tie.away,
                "legs": legs,
                "aggregate": {
                    "home": tie.aggregate.0,
                    "away": tie.aggregate.1,
                },
                "penalties": tie.penalties.map(|(home, away)| json!({
                    "home": home,
                    "away": away,
                })),
                "winner": &tie.winner,
                "decided_by": &tie.decided_by,
            });

            match rounds.last_mut() {
                Some((name, ties)) if *name == tie.round => ties.push(tie_json),
                _ => rounds.push((tie.round.clone(), vec![tie_json])),
            }
        }

        let rounds: Vec<Value> = rounds
            .into_iter()
            .map(|(name, ties)| {
                json!({
                    "name": name,
                    "ties": ties,
                })
            })
            .collect();

        json!({
            "champion": &self.champion,
            "rounds": rounds,
        })
    }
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

/// Revenue and costs for one club after a completed season.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClubFinance {
    /// Club display name.
    pub club: String,
    /// Final league position.
    pub position: usize,
    /// Matchday revenue in thousands.
    pub matchday: i64,
    /// Prize money in thousands, based on the final position.
    pub prize: i64,
    /// Sponsorship revenue in thousands.
    pub sponsorship: i64,
    /// Annual wage bill in thousands.
    pub wages: i64,
    /// Fees paid during the transfer window, in thousands.
    pub transfers: i64,
    /// Net result before the transfer budget already paid out.
    pub net: i64,
    /// Transfer budget after the season, in thousands.
    pub budget: i64,
}

/// How the board reacted to a club's final position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardUpdate {
    /// Club display name.
    pub club: String,
    /// Target position set before the season.
    pub target: usize,
    /// Final league position.
    pub position: usize,
    /// Change applied to the confidence score this season.
    pub delta: i16,
    /// Confidence after the change (0..=100).
    pub confidence: i16,
}

/// One player promoted from a club's youth academy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YouthSigning {
    /// Club display name.
    pub club: String,
    /// Player display name.
    pub player: String,
    /// Age at intake.
    pub age: u8,
    /// Current ability.
    pub ability: u8,
    /// Potential ability.
    pub potential: u8,
}

/// What happened to a player's contract during the offseason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContractKind {
    /// The club extended the player's contract.
    Renewed,
    /// The contract expired and the player became a free agent.
    Released,
    /// The club signed a free agent to fill a squad gap.
    Signed,
}

impl ContractKind {
    /// Lower-case label used by the report.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Renewed => "renewed",
            Self::Released => "released",
            Self::Signed => "signed",
        }
    }
}

/// One contract movement during the offseason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContractEvent {
    /// Club display name.
    pub club: String,
    /// Player display name.
    pub player: String,
    /// What happened.
    pub kind: ContractKind,
}

/// One player whose ability changed during the offseason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DevelopmentEvent {
    /// Club display name, or `Free agent`.
    pub club: String,
    /// Player display name.
    pub player: String,
    /// Age during the offseason.
    pub age: u8,
    /// Ability before development.
    pub from: u8,
    /// Ability after development.
    pub to: u8,
}

/// Best signing of the career, by goals in the season after arriving.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BestSigning {
    /// Player display name.
    pub player: String,
    /// Selling club, or `Free agent`.
    pub from: String,
    /// Buying club.
    pub to: String,
    /// Fee in thousands.
    pub fee: i64,
    /// One-based season of the move.
    pub season: usize,
    /// Goals scored in that same season.
    pub goals: u32,
}

/// Liguilla titles won by one club across the career.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClubTitles {
    /// Club display name.
    pub club: String,
    /// Number of titles.
    pub titles: usize,
}

/// Everything a single season produces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeasonReport {
    /// One-based season number.
    pub season: usize,
    /// Seed used for the career run.
    pub seed: u64,
    /// Number of clubs.
    pub clubs: usize,
    /// Completed transfers in this season's window.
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
    /// Revenue and costs after the season.
    pub finances: Vec<ClubFinance>,
    /// Board confidence after the season.
    pub board: Vec<BoardUpdate>,
    /// Youth players promoted during the offseason.
    pub youth: Vec<YouthSigning>,
    /// Contract movements during the offseason.
    pub contracts: Vec<ContractEvent>,
    /// Ability changes during the offseason.
    pub development: Vec<DevelopmentEvent>,
}

/// Everything a full career produces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CareerReport {
    /// Master seed.
    pub seed: u64,
    /// Number of clubs.
    pub clubs: usize,
    /// Per-season reports, oldest first.
    pub seasons: Vec<SeasonReport>,
    /// Total fees paid across the career, in thousands.
    pub total_spend: i64,
    /// Total league and Liguilla matches played.
    pub total_matches: usize,
    /// Liguilla titles per club.
    pub titles: Vec<ClubTitles>,
    /// Best signing of the career, when a transfer scored.
    pub best_signing: Option<BestSigning>,
    /// Stable digest of the whole career.
    pub digest: String,
}

impl CareerReport {
    /// Sum of every league and Liguilla match in the career.
    #[must_use]
    pub fn match_count(&self) -> usize {
        self.seasons
            .iter()
            .map(|season| season.league_matches + season.cup_matches)
            .sum()
    }
}
