//! OpenFootball adapter.
//!
//! The adapter accepts a local JSON file shaped like the OpenFootball
//! `football.json` league files, extended with a `competition` block and a
//! `clubs` array so a complete pack can be built without another source for
//! identity. Matches use the upstream `team1`/`team2`/`score` keys.

use std::collections::HashSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::CatalogError;
use crate::model::{CompetitionKind, SourceInfo};
use crate::source::{Ingested, SourceAdapter, is_iso_date, is_qid, read_source_json};

/// File name read by [`OpenFootballAdapter`].
pub const OPENFOOTBALL_FILE: &str = "openfootball.json";

/// Adapter for a local OpenFootball fixture.
#[derive(Debug, Clone, Copy, Default)]
pub struct OpenFootballAdapter;

impl SourceAdapter for OpenFootballAdapter {
    fn id(&self) -> &'static str {
        "openfootball"
    }

    fn info(&self) -> SourceInfo {
        SourceInfo {
            name: "OpenFootball".to_owned(),
            url: "https://github.com/openfootball".to_owned(),
            license: "Upstream OpenFootball dataset license (check each repository); \
                      sample fixture authored for OpenGaffer as CC0-1.0"
                .to_owned(),
            retrieved_at: None,
        }
    }

    fn ingest(&self, dir: &Path) -> Result<Ingested, CatalogError> {
        let path = dir.join(OPENFOOTBALL_FILE);
        let data: OpenFootballData = read_source_json(self.id(), &path)?;
        data.validate()
            .map_err(|reason| CatalogError::InvalidSource {
                adapter: self.id(),
                path,
                reason,
            })?;
        Ok(Ingested::OpenFootball(data))
    }
}

/// Competition metadata carried by the fixture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenFootballCompetition {
    /// Display name.
    pub name: String,
    /// Short name used in tables.
    pub short_name: String,
    /// Filesystem-safe slug.
    pub slug: String,
    /// Pyramid tier.
    pub tier: u8,
    /// League or cup.
    pub kind: CompetitionKind,
}

/// Club row carried by the fixture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenFootballClub {
    /// Name as used by `matches[].team1` and `matches[].team2`.
    pub name: String,
    /// Short display name.
    pub short_name: String,
    /// Home city, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub city: Option<String>,
    /// Wikidata QID used for entity resolution.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wikidata: Option<String>,
    /// Stadium, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stadium: Option<String>,
    /// Tier override, when the club plays outside the competition tier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<u8>,
}

/// Match row carried by the fixture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenFootballMatch {
    /// Round or matchday label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub round: Option<String>,
    /// Match date in `YYYY-MM-DD` form.
    pub date: String,
    /// Home team name.
    pub team1: String,
    /// Away team name.
    pub team2: String,
    /// Score, when the match has been played.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub score: Option<OpenFootballScore>,
}

/// Half-time and full-time score.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenFootballScore {
    /// Half-time score as `[home, away]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ht: Option<[u16; 2]>,
    /// Full-time score as `[home, away]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ft: Option<[u16; 2]>,
}

impl OpenFootballScore {
    /// Returns the full-time score as a `(home, away)` tuple.
    pub fn full_time(&self) -> Option<(u16, u16)> {
        self.ft.map(|score| (score[0], score[1]))
    }
}

/// Complete OpenFootball payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenFootballData {
    /// Dataset name (`Liga MX 2024/25`).
    pub name: String,
    /// Season label, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub season: Option<String>,
    /// Timestamp of the snapshot used for provenance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retrieved_at: Option<String>,
    /// Competition metadata.
    pub competition: OpenFootballCompetition,
    /// Clubs participating in the competition.
    #[serde(default)]
    pub clubs: Vec<OpenFootballClub>,
    /// Match results.
    #[serde(default)]
    pub matches: Vec<OpenFootballMatch>,
}

impl OpenFootballData {
    /// Looks up a club by its match name.
    pub fn club(&self, name: &str) -> Option<&OpenFootballClub> {
        self.clubs.iter().find(|club| club.name == name)
    }

    /// Counts played matches and league points for `club` in this fixture.
    ///
    /// Only matches with a full-time score count. Points follow the standard
    /// 3-1-0 league rule; the adapter does not claim to know other formats.
    pub fn points_for(&self, club: &str) -> (usize, usize) {
        let mut matches = 0;
        let mut points = 0;

        for game in &self.matches {
            let Some(score) = game.score.as_ref().and_then(OpenFootballScore::full_time) else {
                continue;
            };
            if game.team1 == club {
                matches += 1;
                points += match score.0.cmp(&score.1) {
                    std::cmp::Ordering::Greater => 3,
                    std::cmp::Ordering::Equal => 1,
                    std::cmp::Ordering::Less => 0,
                };
            } else if game.team2 == club {
                matches += 1;
                points += match score.1.cmp(&score.0) {
                    std::cmp::Ordering::Greater => 3,
                    std::cmp::Ordering::Equal => 1,
                    std::cmp::Ordering::Less => 0,
                };
            }
        }

        (matches, points)
    }

    /// Validates the fixture shape before normalization.
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("`name` must not be empty".to_owned());
        }
        if self.competition.name.trim().is_empty() {
            return Err("`competition.name` must not be empty".to_owned());
        }
        if self.competition.slug.trim().is_empty() {
            return Err("`competition.slug` must not be empty".to_owned());
        }
        if self.competition.tier == 0 {
            return Err("`competition.tier` must be at least 1".to_owned());
        }
        if self.clubs.is_empty() {
            return Err("fixture must list at least one club".to_owned());
        }

        let mut names = HashSet::new();
        for club in &self.clubs {
            if club.name.trim().is_empty() {
                return Err("club names must not be empty".to_owned());
            }
            if !names.insert(club.name.as_str()) {
                return Err(format!("duplicate club `{}`", club.name));
            }
            if let Some(qid) = &club.wikidata
                && !is_qid(qid)
            {
                return Err(format!(
                    "club `{}` has invalid Wikidata id `{qid}`",
                    club.name
                ));
            }
        }

        if self.matches.is_empty() {
            return Err("fixture must list at least one match".to_owned());
        }

        for (index, game) in self.matches.iter().enumerate() {
            if !is_iso_date(&game.date) {
                return Err(format!(
                    "match {index} has invalid date `{}` (expected YYYY-MM-DD)",
                    game.date
                ));
            }
            if game.team1 == game.team2 {
                return Err(format!("match {index} cannot pair a team with itself"));
            }
            for team in [&game.team1, &game.team2] {
                if !names.contains(team.as_str()) {
                    return Err(format!("match {index} references unknown club `{team}`"));
                }
            }
            if let Some(score) = &game.score
                && score.ft.is_none()
                && score.ht.is_none()
            {
                return Err(format!("match {index} has an empty score object"));
            }
        }

        Ok(())
    }
}
