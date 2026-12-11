//! Data types exchanged with the match engine.
//!
//! Every type is plain data: no handles, no clocks, no database identities
//! beyond the opaque ids supplied by the caller.

use serde::{Deserialize, Serialize};

/// The four outfield roles used by the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Position {
    /// Goalkeeper.
    Goalkeeper,
    /// Defender.
    Defender,
    /// Midfielder.
    Midfielder,
    /// Forward.
    Forward,
}

/// The side of a match an event belongs to.
///
/// [`TeamSide::Neutral`] is reserved for match-level events such as the final
/// whistle; it never identifies a player or a scorer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamSide {
    /// The home team.
    Home,
    /// The away team.
    Away,
    /// Neither side (match-level events).
    Neutral,
}

/// Alias kept for callers that prefer the `TeamId` wording from the spec.
pub type TeamId = TeamSide;

impl TeamSide {
    /// Returns the opposing side.
    ///
    /// [`TeamSide::Neutral`] maps to itself.
    pub fn other(self) -> Self {
        match self {
            Self::Home => Self::Away,
            Self::Away => Self::Home,
            Self::Neutral => Self::Neutral,
        }
    }
}

/// A player as supplied to the engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerSnapshot {
    /// Opaque player id, unique within the team.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Preferred role.
    pub position: Position,
    /// Overall ability in `1..=100`.
    pub ability: u8,
}

/// A team as supplied to the engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamSnapshot {
    /// Opaque team id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Squad; the engine selects the best eleven from it.
    pub players: Vec<PlayerSnapshot>,
}

/// Everything the engine needs to play one match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchInput {
    /// Home team.
    pub home: TeamSnapshot,
    /// Away team.
    pub away: TeamSnapshot,
    /// Seed for the deterministic random stream.
    pub seed: u64,
}

/// The kind of incident recorded in a [`MatchEvent`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    /// A goal from open play.
    Goal,
    /// A goal from the penalty spot.
    Penalty,
    /// A goal scored into the wrong net.
    OwnGoal,
    /// A booking.
    YellowCard,
    /// A sending-off.
    RedCard,
    /// An injury that removes a player for the rest of the match.
    Injury,
    /// The half-time whistle.
    HalfTime,
    /// The final whistle.
    FullTime,
}

/// A single incident in chronological order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchEvent {
    /// Match minute in `1..=90`.
    pub minute: u8,
    /// What happened.
    pub kind: EventKind,
    /// Side the event is credited to.
    ///
    /// For [`EventKind::OwnGoal`] this is the side that benefits from the goal,
    /// while `player` belongs to the opposing side.
    pub team: TeamSide,
    /// Player id involved, when the event concerns one player.
    pub player: Option<String>,
    /// Player display name, when the event concerns one player.
    ///
    /// Defaults to `None` so reports stored before the field existed still
    /// deserialize.
    #[serde(default)]
    pub player_name: Option<String>,
    /// Human-readable description.
    pub detail: String,
}

/// A goal credited to a player.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scorer {
    /// Player id.
    pub player_id: String,
    /// Player display name.
    pub player_name: String,
    /// Minute of the goal.
    pub minute: u8,
    /// Whether the goal came from a penalty.
    pub penalty: bool,
}

/// A player ruled out for the rest of the match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Injury {
    /// Player id.
    pub player_id: String,
    /// Player display name.
    pub player_name: String,
    /// Side the player belongs to.
    pub team: TeamSide,
    /// Minute the injury happened.
    pub minute: u8,
}

/// The colour of a disciplinary card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CardKind {
    /// A yellow card.
    Yellow,
    /// A red card.
    Red,
}

/// A disciplinary card shown during the match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    /// Player id.
    pub player_id: String,
    /// Player display name.
    pub player_name: String,
    /// Side the player belongs to.
    pub team: TeamSide,
    /// Minute the card was shown.
    pub minute: u8,
    /// Card colour.
    pub kind: CardKind,
}

/// The assist credited for an open-play goal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Assist {
    /// Player id.
    pub player_id: String,
    /// Player display name.
    pub player_name: String,
    /// Side the player belongs to.
    pub team: TeamSide,
    /// Minute of the goal.
    pub minute: u8,
}

/// One side's match statistics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TeamStats {
    /// Share of possession in `0..=100`.
    pub possession: u8,
    /// Total shots, including those off target.
    pub shots: u16,
    /// Shots on target.
    pub shots_on_target: u16,
    /// Corners won.
    pub corners: u16,
    /// Fouls committed.
    pub fouls: u16,
}

/// Deterministic match statistics for both sides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MatchStats {
    /// Home side statistics.
    #[serde(default)]
    pub home: TeamStats,
    /// Away side statistics.
    #[serde(default)]
    pub away: TeamStats,
}

/// The complete, deterministic result of a simulated match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchReport {
    /// Goals scored by the home side (including own goals by the away side).
    pub home_goals: u8,
    /// Goals scored by the away side (including own goals by the home side).
    pub away_goals: u8,
    /// Chronological incidents.
    pub events: Vec<MatchEvent>,
    /// Home players who scored for the home side.
    pub home_scorers: Vec<Scorer>,
    /// Away players who scored for the away side.
    pub away_scorers: Vec<Scorer>,
    /// Players injured during the match.
    pub injuries: Vec<Injury>,
    /// Cards shown during the match.
    pub cards: Vec<Card>,
    /// Deterministic match statistics.
    ///
    /// Defaults to empty statistics so reports stored before the field existed
    /// still deserialize.
    #[serde(default)]
    pub stats: MatchStats,
    /// Assists credited during the match, at most one per open-play goal.
    ///
    /// Defaults to empty so reports stored before the field existed still
    /// deserialize.
    #[serde(default)]
    pub assists: Vec<Assist>,
    /// Stable hex fingerprint of the report contents.
    pub trace_hash: String,
}
