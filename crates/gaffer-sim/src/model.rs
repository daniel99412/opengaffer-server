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

/// The tactical mentality a side brings into a segment.
///
/// Mentality modestly shifts the attack and defence ratings used to derive
/// expected goals: attacking sides create more and concede more, defensive
/// sides the opposite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mentality {
    /// Sit deeper and protect the lead.
    Defensive,
    /// The neutral default.
    #[default]
    Balanced,
    /// Push forward and accept more risk.
    Attacking,
}

impl Mentality {
    /// Parses the protocol spelling (`defensive`, `balanced`, `attacking`).
    pub fn from_label(label: &str) -> Option<Self> {
        match label {
            "defensive" => Some(Self::Defensive),
            "balanced" => Some(Self::Balanced),
            "attacking" => Some(Self::Attacking),
            _ => None,
        }
    }

    /// Returns the protocol spelling.
    pub fn label(self) -> &'static str {
        match self {
            Self::Defensive => "defensive",
            Self::Balanced => "balanced",
            Self::Attacking => "attacking",
        }
    }

    /// Multipliers applied to `(attack, defence)`.
    pub fn modifiers(self) -> (f64, f64) {
        match self {
            Self::Defensive => (0.85, 1.15),
            Self::Balanced => (1.0, 1.0),
            Self::Attacking => (1.15, 0.85),
        }
    }
}

/// The tactical formation a side lines up in.
///
/// The formation applies a modest role-balance modifier on top of mentality.
/// The engine does not reshuffle the supplied eleven between segments; the
/// caller decides the players, while the formation nudges the attack/defence
/// ratings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Formation {
    /// Flat four at the back, two strikers.
    #[default]
    #[serde(rename = "4-4-2")]
    F442,
    /// Three forwards.
    #[serde(rename = "4-3-3")]
    F433,
    /// Three at the back, five in midfield.
    #[serde(rename = "3-5-2")]
    F352,
    /// A lone striker with a number ten.
    #[serde(rename = "4-2-3-1")]
    F4231,
    /// Five at the back.
    #[serde(rename = "5-3-2")]
    F532,
}

impl Formation {
    /// Parses the protocol spelling (for example `4-4-2`).
    pub fn from_label(label: &str) -> Option<Self> {
        match label {
            "4-4-2" => Some(Self::F442),
            "4-3-3" => Some(Self::F433),
            "3-5-2" => Some(Self::F352),
            "4-2-3-1" => Some(Self::F4231),
            "5-3-2" => Some(Self::F532),
            _ => None,
        }
    }

    /// Returns the protocol spelling.
    pub fn label(self) -> &'static str {
        match self {
            Self::F442 => "4-4-2",
            Self::F433 => "4-3-3",
            Self::F352 => "3-5-2",
            Self::F4231 => "4-2-3-1",
            Self::F532 => "5-3-2",
        }
    }

    /// Multipliers applied to `(attack, defence)`.
    pub fn modifiers(self) -> (f64, f64) {
        match self {
            Self::F442 => (1.00, 1.00),
            Self::F433 => (1.06, 0.97),
            Self::F352 => (1.04, 0.95),
            Self::F4231 => (1.02, 1.03),
            Self::F532 => (0.94, 1.08),
        }
    }
}

/// Mentality and formation for one side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SideTactics {
    /// Side mentality.
    #[serde(default)]
    pub mentality: Mentality,
    /// Side formation.
    #[serde(default)]
    pub formation: Formation,
}

impl SideTactics {
    /// Builds a side's tactics.
    pub fn new(mentality: Mentality, formation: Formation) -> Self {
        Self {
            mentality,
            formation,
        }
    }
}

/// How each side sets up for a segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MatchTactics {
    /// Home side tactics.
    #[serde(default)]
    pub home: SideTactics,
    /// Away side tactics.
    #[serde(default)]
    pub away: SideTactics,
}

impl MatchTactics {
    /// Applies the same mentality and formation to both sides.
    pub fn symmetric(mentality: Mentality, formation: Formation) -> Self {
        Self {
            home: SideTactics::new(mentality, formation),
            away: SideTactics::new(mentality, formation),
        }
    }
}

/// Cumulative match state between segments.
///
/// Score and discipline carry across segments. `booked` holds players carrying
/// a first yellow, `sent_off` the players already dismissed and `injured` the
/// players who cannot continue. Lists hold player IDs; IDs no longer in the
/// eleven are simply ignored.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MatchState {
    /// Home goals scored so far.
    #[serde(default)]
    pub home_goals: u8,
    /// Away goals scored so far.
    #[serde(default)]
    pub away_goals: u8,
    /// Players carrying a booking.
    #[serde(default)]
    pub booked: Vec<String>,
    /// Players already sent off.
    #[serde(default)]
    pub sent_off: Vec<String>,
    /// Players ruled out injured.
    #[serde(default)]
    pub injured: Vec<String>,
}

/// Everything the engine needs to simulate one segment.
///
/// A segment covers the minutes strictly after `start_minute` up to and
/// including `end_minute`. Kick-off is `start_minute = 0`; a 5-minute chunk
/// from kick-off is `0..=5`. Expected goals are prorated to the segment length.
///
/// The supplied [`TeamSnapshot::players`] are used verbatim as the eleven: the
/// engine never re-selects a best XI, so substitutions and formation changes
/// are honoured.
///
/// When [`SegmentInput::pause_on_key_event`] is set, the engine stops at the
/// first goal, penalty, own goal, red card or injury and reports the actual end
/// minute, letting an interactive client react mid-segment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SegmentInput {
    /// Teams with the explicit eleven to field this segment.
    pub input: MatchInput,
    /// Cumulative state the segment starts from.
    pub state: MatchState,
    /// Tactics for both sides in this segment.
    pub tactics: MatchTactics,
    /// Minute the segment starts from (events are strictly after it).
    pub start_minute: u8,
    /// Minute the segment ends on, inclusive.
    pub end_minute: u8,
    /// Stop at the first goal, red card or injury in the segment.
    #[serde(default)]
    pub pause_on_key_event: bool,
}

/// The deterministic result of one segment.
///
/// Goals and incidents cover only this segment; [`SegmentReport::state`] carries
/// the resulting cumulative score and discipline for the next segment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SegmentReport {
    /// Minute the segment started from.
    pub start_minute: u8,
    /// Actual minute the segment ended on (earlier than requested on a pause).
    pub end_minute: u8,
    /// Goals the home side scored in this segment.
    pub home_goals: u8,
    /// Goals the away side scored in this segment.
    pub away_goals: u8,
    /// Chronological incidents, including any half-time or full-time whistle.
    pub events: Vec<MatchEvent>,
    /// Home scorers in this segment.
    pub home_scorers: Vec<Scorer>,
    /// Away scorers in this segment.
    pub away_scorers: Vec<Scorer>,
    /// Injuries in this segment.
    pub injuries: Vec<Injury>,
    /// Cards in this segment.
    pub cards: Vec<Card>,
    /// Cumulative state after the segment.
    pub state: MatchState,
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
