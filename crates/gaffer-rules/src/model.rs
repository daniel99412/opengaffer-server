//! Data model for competition definitions and their results.
//!
//! Definitions are plain data: they can be serialized to JSON, stored and
//! compared. The algorithms live in the sibling modules ([`crate::schedule`],
//! [`crate::table`], [`crate::aggregate`], [`crate::qualify`]).

use serde::{Deserialize, Serialize};

use crate::error::RuleError;
use crate::ids::{CompetitionId, PhaseId, TeamId};
use crate::trace::RuleTrace;

/// Points awarded for a win, a draw and a loss.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Points {
    /// Points awarded for a win.
    pub win: u8,
    /// Points awarded for a draw.
    pub draw: u8,
    /// Points awarded for a loss (usually zero).
    pub loss: u8,
}

impl Default for Points {
    fn default() -> Self {
        Self {
            win: 3,
            draw: 1,
            loss: 0,
        }
    }
}

/// How many times each pair of teams meets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Legs {
    /// Every pair meets once.
    Single,
    /// Every pair meets twice, with the venue reversed.
    Double,
}

impl Legs {
    /// Number of legs (one or two).
    pub fn count(self) -> u8 {
        match self {
            Self::Single => 1,
            Self::Double => 2,
        }
    }
}

/// Whether two-legged ties are decided by the aggregate score.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Aggregate {
    /// No aggregate is used (single-leg ties only).
    #[default]
    None,
    /// The aggregate of both legs decides the tie.
    Total,
}

/// How a knockout bracket is seeded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Seeding {
    /// Standard seeding: 1 vs N, 2 vs N-1, and so on.
    #[default]
    Standard,
    /// Keep the supplied team order and pair adjacent slots.
    None,
}

/// The nature of a phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhaseKind {
    /// A single league table.
    League,
    /// A group stage made of several small leagues.
    GroupStage,
    /// A single-elimination bracket.
    Knockout,
}

/// A criterion used to separate teams that share the same points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tiebreaker {
    /// Higher goal difference ranks first.
    GoalDifference,
    /// More goals scored ranks first.
    GoalsFor,
    /// Results only among the tied teams decide the order.
    HeadToHead,
    /// Higher fair-play score ranks first (points, not deductions).
    FairPlay,
    /// A deterministic draw derived from a supplied seed.
    SeededDraw,
}

/// Where the teams of a phase come from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EntrantSource {
    /// Every team registered in the competition.
    AllTeams,
    /// A contiguous rank range from an earlier phase.
    FromPhase {
        /// Phase whose final ranking is read.
        phase: PhaseId,
        /// Inclusive range of positions (1-based).
        ranks: RankRange,
    },
    /// The winner of every group of an earlier group stage.
    GroupWinners {
        /// Group-stage phase.
        phase: PhaseId,
    },
    /// The best `count` teams of an earlier phase ranking.
    BestRanked {
        /// Phase whose final ranking is read.
        phase: PhaseId,
        /// How many teams advance.
        count: u8,
    },
}

/// Where qualified teams for a later phase come from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum QualificationSource {
    /// A contiguous rank range from an earlier phase.
    PhaseRanks {
        /// Phase whose final ranking is read.
        phase: PhaseId,
        /// Inclusive range of positions (1-based).
        ranks: RankRange,
    },
    /// The winner of every group of an earlier group stage.
    GroupWinners {
        /// Group-stage phase.
        phase: PhaseId,
    },
    /// The best `count` teams of an earlier phase ranking.
    BestRanked {
        /// Phase whose final ranking is read.
        phase: PhaseId,
        /// How many teams advance.
        count: u8,
    },
    /// The overall winner of an earlier knockout phase.
    Winner {
        /// Knockout phase.
        phase: PhaseId,
    },
}

/// A rule that sends some teams of one phase into a later phase.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QualificationRule {
    /// Phase that receives the teams.
    pub to: PhaseId,
    /// Where inside the source phase the teams come from.
    pub source: QualificationSource,
}

/// The format of a phase.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PhaseFormat {
    /// A single league table.
    League {
        /// Number of times each pair meets.
        legs: Legs,
        /// Points awarded per result.
        #[serde(default)]
        points: Points,
        /// Ordered tiebreaker list.
        #[serde(default)]
        tiebreakers: Vec<Tiebreaker>,
    },
    /// Several parallel groups.
    Groups {
        /// Number of groups.
        groups: u8,
        /// Teams in every group.
        teams_per_group: u8,
        /// Number of times each pair meets.
        legs: Legs,
        /// Teams that qualify from each group.
        qualifiers_per_group: u8,
        /// Extra slots filled by the best non-qualifying teams.
        #[serde(default)]
        best_thirds: u8,
    },
    /// A single-elimination bracket.
    Knockout {
        /// Number of legs per tie.
        legs: Legs,
        /// Aggregate mode.
        #[serde(default)]
        aggregate: Aggregate,
        /// Whether away goals break a level aggregate.
        #[serde(default)]
        away_goals: bool,
        /// Whether extra time is played.
        #[serde(default)]
        extra_time: bool,
        /// Whether a penalty shoot-out is available.
        #[serde(default)]
        penalties: bool,
        /// Seeding policy.
        #[serde(default)]
        seeding: Seeding,
    },
}

impl PhaseFormat {
    /// Returns the phase kind implied by the format.
    pub fn kind(&self) -> PhaseKind {
        match self {
            Self::League { .. } => PhaseKind::League,
            Self::Groups { .. } => PhaseKind::GroupStage,
            Self::Knockout { .. } => PhaseKind::Knockout,
        }
    }
}

/// Inclusive, 1-based range of positions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RankRange {
    /// First position, 1-based.
    pub from: u16,
    /// Last position, inclusive.
    pub to: u16,
}

impl RankRange {
    /// Builds a range.
    pub fn new(from: u16, to: u16) -> Self {
        Self { from, to }
    }

    /// Number of positions in the range.
    pub fn len(self) -> u16 {
        self.to.saturating_sub(self.from).saturating_add(1)
    }

    /// Whether the range is empty (only possible for malformed input).
    pub fn is_empty(self) -> bool {
        self.from == 0 || self.to < self.from
    }

    /// Ensures the range is 1-based and non-inverted.
    pub fn validate(self) -> Result<(), RuleError> {
        if self.is_empty() {
            return Err(RuleError::InvalidRankRange {
                from: self.from,
                to: self.to,
            });
        }
        Ok(())
    }
}

/// One phase of a competition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhaseDefinition {
    /// Unique identifier inside the competition.
    pub id: PhaseId,
    /// Human-readable name.
    pub name: String,
    /// Nature of the phase; must match [`Self::format`].
    pub kind: PhaseKind,
    /// Where the teams come from.
    pub entrants: EntrantSource,
    /// How the phase is played.
    pub format: PhaseFormat,
    /// Rules that send teams into later phases.
    #[serde(default)]
    pub qualification: Vec<QualificationRule>,
}

/// A complete competition definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompetitionDefinition {
    /// Unique identifier.
    pub id: CompetitionId,
    /// Human-readable name.
    pub name: String,
    /// Definition version, bumped whenever the shape changes.
    #[serde(default)]
    pub version: u32,
    /// Phases in execution order.
    pub phases: Vec<PhaseDefinition>,
}

impl CompetitionDefinition {
    /// Finds a phase by id.
    pub fn phase(&self, id: &PhaseId) -> Option<&PhaseDefinition> {
        self.phases.iter().find(|phase| &phase.id == id)
    }

    /// Index of a phase by id.
    pub fn phase_index(&self, id: &PhaseId) -> Option<usize> {
        self.phases.iter().position(|phase| &phase.id == id)
    }
}

/// How a match was decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecidedBy {
    /// Decided inside normal time.
    #[default]
    Normal,
    /// Decided during extra time.
    ExtraTime,
    /// Decided by a penalty shoot-out.
    Penalties,
}

/// The recorded result of a single match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchResult {
    /// Home team.
    pub home: TeamId,
    /// Away team.
    pub away: TeamId,
    /// Goals scored by the home team, including extra time when applicable.
    pub home_goals: u8,
    /// Goals scored by the away team, including extra time when applicable.
    pub away_goals: u8,
    /// How the match was decided.
    #[serde(default)]
    pub decided_by: DecidedBy,
    /// Penalty shoot-out score, home first, when [`DecidedBy::Penalties`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub penalties: Option<(u8, u8)>,
}

impl MatchResult {
    /// Returns the winning team, if there is one.
    pub fn winner(&self) -> Option<&TeamId> {
        match self.home_goals.cmp(&self.away_goals) {
            std::cmp::Ordering::Greater => Some(&self.home),
            std::cmp::Ordering::Less => Some(&self.away),
            std::cmp::Ordering::Equal => match self.penalties {
                Some((home, away)) if home > away => Some(&self.home),
                Some((home, away)) if away > home => Some(&self.away),
                _ => None,
            },
        }
    }

    /// Checks internal consistency of the recorded result.
    pub fn validate(&self) -> Result<(), RuleError> {
        if self.home == self.away {
            return Err(RuleError::InconsistentResult {
                reason: "a team cannot play itself".to_owned(),
            });
        }

        match (self.decided_by, self.penalties) {
            (DecidedBy::Penalties, None) => return Err(RuleError::MissingPenalties),
            (DecidedBy::Normal | DecidedBy::ExtraTime, Some(_)) => {
                return Err(RuleError::InconsistentResult {
                    reason: "penalty scores require decided_by = penalties".to_owned(),
                });
            }
            _ => {}
        }

        if let Some((home, away)) = self.penalties
            && home == away
        {
            return Err(RuleError::InconsistentResult {
                reason: "a penalty shoot-out cannot end level".to_owned(),
            });
        }

        if self.decided_by == DecidedBy::ExtraTime && self.home_goals == self.away_goals {
            return Err(RuleError::InconsistentResult {
                reason: "extra time must produce a winner or go to penalties".to_owned(),
            });
        }

        Ok(())
    }
}

/// One row of a league table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableRow {
    /// Team described by the row.
    pub team: TeamId,
    /// Matches played.
    pub played: u32,
    /// Matches won.
    pub won: u32,
    /// Matches drawn.
    pub drawn: u32,
    /// Matches lost.
    pub lost: u32,
    /// Goals scored.
    pub goals_for: u32,
    /// Goals conceded.
    pub goals_against: u32,
    /// Points accumulated.
    pub points: u32,
    /// Fair-play score; a higher value is better.
    #[serde(default)]
    pub fair_play: u32,
    /// Final position, 1-based. Zero until ranked.
    pub position: usize,
}

impl TableRow {
    /// Goal difference (`goals_for - goals_against`).
    pub fn goal_difference(&self) -> i32 {
        self.goals_for as i32 - self.goals_against as i32
    }

    /// Builds a row by folding every match that involves `team`.
    pub fn from_results(team: &TeamId, results: &[MatchResult], points: Points) -> Self {
        let mut row = Self {
            team: team.clone(),
            played: 0,
            won: 0,
            drawn: 0,
            lost: 0,
            goals_for: 0,
            goals_against: 0,
            points: 0,
            fair_play: 0,
            position: 0,
        };

        for result in results {
            let (scored, conceded) = if result.home == *team {
                (result.home_goals, result.away_goals)
            } else if result.away == *team {
                (result.away_goals, result.home_goals)
            } else {
                continue;
            };

            row.played += 1;
            row.goals_for += u32::from(scored);
            row.goals_against += u32::from(conceded);

            match scored.cmp(&conceded) {
                std::cmp::Ordering::Greater => {
                    row.won += 1;
                    row.points += u32::from(points.win);
                }
                std::cmp::Ordering::Equal => {
                    row.drawn += 1;
                    row.points += u32::from(points.draw);
                }
                std::cmp::Ordering::Less => {
                    row.lost += 1;
                    row.points += u32::from(points.loss);
                }
            }
        }

        row
    }
}

/// A ranked league table plus the trace of the decisions taken.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Table {
    /// Rows in final order.
    pub rows: Vec<TableRow>,
    /// Explanation of how positions were decided.
    #[serde(default)]
    pub trace: RuleTrace,
}

impl Table {
    /// Builds an unranked table from match results.
    pub fn from_results(teams: &[TeamId], results: &[MatchResult], points: Points) -> Self {
        Self {
            rows: teams
                .iter()
                .map(|team| TableRow::from_results(team, results, points))
                .collect(),
            trace: RuleTrace::default(),
        }
    }

    /// Finds the row of a team.
    pub fn row(&self, team: &TeamId) -> Option<&TableRow> {
        self.rows.iter().find(|row| &row.team == team)
    }

    /// The team at a 1-based position.
    pub fn team_at(&self, position: usize) -> Option<&TeamId> {
        self.rows
            .iter()
            .find(|row| row.position == position)
            .map(|row| &row.team)
    }

    /// The top team, if the table is not empty.
    pub fn winner(&self) -> Option<&TeamId> {
        self.team_at(1)
    }
}

/// A single scheduled match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fixture {
    /// Matchday, 1-based.
    pub round: u32,
    /// Leg number, 1 or 2.
    pub leg: u8,
    /// Home team.
    pub home: TeamId,
    /// Away team.
    pub away: TeamId,
}

/// A group inside a group stage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    /// Zero-based group index.
    pub index: u8,
    /// Teams assigned to the group, in seeding order.
    pub teams: Vec<TeamId>,
    /// Fixtures of the group.
    pub fixtures: Vec<Fixture>,
}

/// The result of splitting teams into groups and scheduling them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupStage {
    /// Groups in index order.
    pub groups: Vec<Group>,
}

impl GroupStage {
    /// Total number of fixtures across every group.
    pub fn fixture_count(&self) -> usize {
        self.groups.iter().map(|group| group.fixtures.len()).sum()
    }

    /// All fixtures across every group.
    pub fn fixtures(&self) -> impl Iterator<Item = &Fixture> {
        self.groups.iter().flat_map(|group| group.fixtures.iter())
    }
}

/// One side of a bracket tie.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BracketSide {
    /// A directly seeded team.
    Seed {
        /// Seed number, 1-based.
        seed: usize,
        /// Seeded team.
        team: TeamId,
    },
    /// An empty slot that automatically advances the other side.
    Bye,
    /// The winner of an earlier tie.
    WinnerOf {
        /// Global index of the earlier tie.
        tie: usize,
    },
}

impl BracketSide {
    /// Returns the team if this side is a known seed.
    pub fn team(&self) -> Option<&TeamId> {
        match self {
            Self::Seed { team, .. } => Some(team),
            Self::Bye | Self::WinnerOf { .. } => None,
        }
    }

    /// Whether this side is a bye.
    pub fn is_bye(&self) -> bool {
        matches!(self, Self::Bye)
    }
}

/// One tie (match-up) in a bracket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BracketTie {
    /// Global index across every round, in generation order.
    pub index: usize,
    /// Round number, 1-based.
    pub round: u32,
    /// First side.
    pub home: BracketSide,
    /// Second side.
    pub away: BracketSide,
}

impl BracketTie {
    /// A tie is playable only when neither side is a bye.
    pub fn is_playable(&self) -> bool {
        !self.home.is_bye() && !self.away.is_bye()
    }
}

/// One round of a bracket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BracketRound {
    /// Round number, 1-based.
    pub round: u32,
    /// Ties in bracket order.
    pub ties: Vec<BracketTie>,
}

/// A deterministic single-elimination bracket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bracket {
    /// Number of slots in the bracket (a power of two).
    pub slots: usize,
    /// Legs per tie.
    pub legs: Legs,
    /// Teams that received a bye in the first round.
    pub byes: Vec<TeamId>,
    /// Rounds in order.
    pub rounds: Vec<BracketRound>,
}

impl Bracket {
    /// Number of ties across every round, including byes.
    pub fn tie_count(&self) -> usize {
        self.rounds.iter().map(|round| round.ties.len()).sum()
    }

    /// Number of ties that actually produce fixtures.
    pub fn playable_tie_count(&self) -> usize {
        self.rounds
            .iter()
            .flat_map(|round| round.ties.iter())
            .filter(|tie| tie.is_playable())
            .count()
    }

    /// Number of scheduled fixtures (`playable ties * legs`).
    pub fn fixture_count(&self) -> usize {
        self.playable_tie_count() * usize::from(self.legs.count())
    }

    /// The final tie, if any.
    pub fn final_tie(&self) -> Option<&BracketTie> {
        self.rounds.last().and_then(|round| round.ties.first())
    }

    /// Finds a tie by its global index.
    pub fn tie(&self, index: usize) -> Option<&BracketTie> {
        self.rounds
            .iter()
            .flat_map(|round| round.ties.iter())
            .find(|tie| tie.index == index)
    }
}

/// The final ranking of one group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupOutcome {
    /// Zero-based group index.
    pub group: u8,
    /// Teams in final order.
    pub ranking: Vec<TeamId>,
}

/// The completed outcome of a phase.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhaseOutcome {
    /// Phase this outcome belongs to.
    pub phase: PhaseId,
    /// Overall ranking for league and knockout phases.
    #[serde(default)]
    pub ranking: Vec<TeamId>,
    /// Per-group rankings for group stages.
    #[serde(default)]
    pub groups: Vec<GroupOutcome>,
    /// Overall winner, for knockout phases.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub winner: Option<TeamId>,
}

impl PhaseOutcome {
    /// Builds an outcome from an ordered ranking.
    pub fn from_ranking(phase: PhaseId, ranking: Vec<TeamId>) -> Self {
        Self {
            phase,
            ranking,
            groups: Vec::new(),
            winner: None,
        }
    }

    /// Builds an outcome from group rankings.
    pub fn from_groups(phase: PhaseId, groups: Vec<GroupOutcome>) -> Self {
        let ranking = groups
            .iter()
            .flat_map(|group| group.ranking.iter().cloned())
            .collect();
        Self {
            phase,
            ranking,
            groups,
            winner: None,
        }
    }

    /// Builds a knockout outcome with a winner and a runner-up.
    pub fn from_knockout(phase: PhaseId, winner: TeamId, runner_up: TeamId) -> Self {
        Self {
            phase,
            ranking: vec![winner.clone(), runner_up],
            groups: Vec::new(),
            winner: Some(winner),
        }
    }
}

/// A team that qualified for a later phase.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QualifiedEntrant {
    /// Qualified team.
    pub team: TeamId,
    /// Phase the team advances to.
    pub to: PhaseId,
}

/// Options used to resolve a two-legged knockout tie.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AggregateRules {
    /// Whether away goals break a level aggregate.
    pub away_goals: bool,
    /// Whether extra time may be recorded in the second leg.
    pub extra_time: bool,
    /// Whether a penalty shoot-out may decide the tie.
    pub penalties: bool,
}

/// How a two-legged tie was decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AggregateDecision {
    /// The aggregate score was different.
    Aggregate,
    /// The aggregate was level but away goals broke the tie.
    AwayGoals,
    /// Extra time in the second leg broke the tie.
    ExtraTime,
    /// A penalty shoot-out broke the tie.
    Penalties,
}

/// The winner and scores of a two-legged tie.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AggregateOutcome {
    /// Team that hosted the first leg.
    pub home: TeamId,
    /// Team that visited in the first leg.
    pub away: TeamId,
    /// Aggregate goals for the first-leg host.
    pub home_aggregate: u16,
    /// Aggregate goals for the first-leg visitor.
    pub away_aggregate: u16,
    /// Team that advances.
    pub winner: TeamId,
    /// How the tie was decided.
    pub decided_by: AggregateDecision,
}
