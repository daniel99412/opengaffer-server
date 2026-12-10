//! Human- and machine-readable explanation of ranking and qualification
//! decisions.

use serde::{Deserialize, Serialize};

use crate::ids::{PhaseId, TeamId};
use crate::model::Tiebreaker;

/// The rule that produced a decision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TraceDecision {
    /// Teams were separated by their points.
    Points,
    /// A tiebreaker separated the teams.
    Tiebreaker {
        /// Tiebreaker that was applied.
        rule: Tiebreaker,
    },
    /// No rule separated the teams, so a stable order was used.
    StableOrder,
    /// A qualification rule selected the team.
    Qualification {
        /// Description of the source selector.
        rule: String,
    },
    /// An aggregate rule decided a knockout tie.
    Aggregate {
        /// Description of the deciding rule.
        rule: String,
    },
}

/// One decision recorded by the engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceEntry {
    /// Phase the decision belongs to, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<PhaseId>,
    /// Team affected by the decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<TeamId>,
    /// Final position, when the decision is about ranking.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<usize>,
    /// Rule that produced the decision.
    pub decision: TraceDecision,
    /// Free-form detail useful for debugging.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

/// Ordered log of the decisions taken by an algorithm.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleTrace {
    /// Decisions in the order they were made.
    #[serde(default)]
    pub entries: Vec<TraceEntry>,
}

impl RuleTrace {
    /// Appends a decision.
    pub fn push(&mut self, entry: TraceEntry) {
        self.entries.push(entry);
    }

    /// Whether the trace is empty.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Number of recorded decisions.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns every entry recorded for a team.
    pub fn for_team<'a>(&'a self, team: &'a TeamId) -> impl Iterator<Item = &'a TraceEntry> {
        self.entries
            .iter()
            .filter(move |entry| entry.team.as_ref() == Some(team))
    }

    /// Returns the last (most specific) decision recorded for a team.
    pub fn deciding(&self, team: &TeamId) -> Option<&TraceEntry> {
        self.entries
            .iter()
            .rev()
            .find(|entry| entry.team.as_ref() == Some(team))
    }
}
