//! Serializable model of an OpenGaffer data pack.
//!
//! The types mirror the `catalog` schema described in `docs/02-modelo-datos.md`
//! but stay storage-agnostic: they are plain JSON-friendly structs with stable
//! ULID identifiers. Provenance is part of the model (`source`, `method`,
//! `confidence`) so a later PostgreSQL importer can persist it unchanged.

use gaffer_rules::CompetitionDefinition;
use serde::{Deserialize, Serialize};

use crate::error::CatalogError;
use crate::util::sha256_fingerprint;

/// Gender a competition or team is played in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Gender {
    /// Men's football.
    Male,
    /// Women's football.
    Female,
}

/// Age bracket of a competition or team.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgeGroup {
    /// First team.
    #[serde(rename = "senior")]
    Senior,
    /// Under-21 side.
    #[serde(rename = "u21")]
    U21,
    /// Under-19 side.
    #[serde(rename = "u19")]
    U19,
}

impl AgeGroup {
    /// Stable lowercase label used in generated names and reports.
    pub fn label(self) -> &'static str {
        match self {
            Self::Senior => "senior",
            Self::U21 => "u21",
            Self::U19 => "u19",
        }
    }
}

/// How a competition calendar relates to a parent competition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CalendarMode {
    /// The competition owns its own calendar.
    Independent,
    /// The calendar mirrors a parent competition (Sub-21/Sub-19 fixtures).
    Mirror,
}

/// Broad type of a competition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompetitionKind {
    /// A league or group-based championship.
    League,
    /// A cup or knockout tournament.
    Cup,
}

/// Where a generated fact comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// The value was supplied by the pack author.
    UserSupplied,
    /// The value was estimated by a model or a generator.
    Estimated,
    /// The value was imported from an open data source.
    Open,
}

/// Method used to derive a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    /// Measured from tracked events.
    Measured,
    /// Derived from other measured values.
    Derived,
    /// Estimated from priors or partial evidence.
    Estimated,
    /// Supplied directly by a user.
    UserSupplied,
}

/// Confidence attached to a derived value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    /// Strong evidence.
    High,
    /// Partial evidence.
    Medium,
    /// Weak or synthetic evidence.
    Low,
}

/// Full provenance record attached to a row derived from external data.
///
/// The older [`Source`]/[`Confidence`] pair on every row remains for backwards
/// compatibility with packs generated before real ingestion existed. This
/// richer record adds the concrete source identifier, the derivation method and
/// optional timing/evidence so a row can be audited without guessing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Provenance {
    /// Stable identifier of the source (`wikidata`, `openfootball` or a
    /// composite such as `wikidata+openfootball`).
    pub source_id: String,
    /// How the row was produced.
    pub method: Method,
    /// Confidence in the row.
    pub confidence: Confidence,
    /// Timestamp of the source snapshot that fed the row, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    /// Free-form evidence supporting the row (QIDs, match counts, metrics).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<String>,
}

/// Player position using OpenGaffer's own vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Position {
    /// Goalkeeper.
    #[serde(rename = "GK")]
    Gk,
    /// Centre-back.
    #[serde(rename = "CB")]
    Cb,
    /// Left-back.
    #[serde(rename = "LB")]
    Lb,
    /// Right-back.
    #[serde(rename = "RB")]
    Rb,
    /// Defensive midfielder.
    #[serde(rename = "DM")]
    Dm,
    /// Central midfielder.
    #[serde(rename = "CM")]
    Cm,
    /// Attacking midfielder.
    #[serde(rename = "AM")]
    Am,
    /// Left winger.
    #[serde(rename = "LW")]
    Lw,
    /// Right winger.
    #[serde(rename = "RW")]
    Rw,
    /// Striker.
    #[serde(rename = "ST")]
    St,
}

impl Position {
    /// Stable short code used in JSON and reports.
    pub fn code(self) -> &'static str {
        match self {
            Self::Gk => "GK",
            Self::Cb => "CB",
            Self::Lb => "LB",
            Self::Rb => "RB",
            Self::Dm => "DM",
            Self::Cm => "CM",
            Self::Am => "AM",
            Self::Lw => "LW",
            Self::Rw => "RW",
            Self::St => "ST",
        }
    }
}

/// Preferred foot of a player.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Foot {
    /// Left footed.
    Left,
    /// Right footed.
    Right,
    /// Comfortable with both feet.
    Both,
}

/// Role a player is expected to fill in a squad.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SquadRole {
    /// Marquee player.
    Star,
    /// Regular starter.
    FirstTeam,
    /// Rotation option.
    Rotation,
    /// Bench depth.
    Backup,
    /// Youth prospect.
    Prospect,
}

/// Kind of person stored in the catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PersonKind {
    /// A footballer.
    Player,
    /// A member of staff.
    Staff,
}

/// Country registered in the catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Nation {
    /// Stable ULID.
    pub id: String,
    /// Display name.
    pub name: String,
    /// ISO 3166-1 alpha-3 code.
    pub code: String,
    /// Confederation the nation belongs to.
    pub confederation: String,
    /// Full provenance of the nation record, when imported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<Provenance>,
}

/// Competition registered in the catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Competition {
    /// Stable ULID.
    pub id: String,
    /// Nation the competition belongs to.
    pub nation_id: String,
    /// Display name.
    pub name: String,
    /// Short name used in tables.
    pub short_name: String,
    /// Filesystem-safe slug (`liga_mx`, `copa_mx`).
    pub slug: String,
    /// Pyramid tier, 1 is the top division.
    pub tier: u8,
    /// League or cup.
    pub kind: CompetitionKind,
    /// Gender the competition is played in.
    pub gender: Gender,
    /// Age bracket of the competition.
    pub age_group: AgeGroup,
    /// Independent calendar or a mirror of a parent competition.
    pub calendar_mode: CalendarMode,
    /// Parent competition when [`CalendarMode::Mirror`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror_of: Option<String>,
    /// Versioned rule set consumed by [`gaffer_rules`].
    pub definition: CompetitionDefinition,
    /// Full provenance of the competition record, when imported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<Provenance>,
}

/// A club (the organisation, not a single team).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Club {
    /// Stable ULID.
    pub id: String,
    /// Nation the club belongs to.
    pub nation_id: String,
    /// Display name.
    pub name: String,
    /// Short name.
    pub short_name: String,
    /// Home city.
    pub city: String,
    /// Pyramid tier the club plays in.
    pub tier: u8,
    /// Sporting reputation, 0-100.
    pub reputation: u8,
    /// Transfer budget in Mexican pesos.
    pub transfer_budget: u64,
    /// Annual wage budget in Mexican pesos.
    pub wage_budget: u64,
    /// Provenance of the club record.
    pub source: Source,
    /// Confidence of the club record.
    pub confidence: Confidence,
    /// Full provenance of the club record, when imported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<Provenance>,
}

/// A team fielded by a club in one or more competitions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Team {
    /// Stable ULID.
    pub id: String,
    /// Club that owns the team.
    pub club_id: String,
    /// Competitions the team is registered in, primary first.
    pub competition_ids: Vec<String>,
    /// Display name.
    pub name: String,
    /// Gender of the team.
    pub gender: Gender,
    /// Age bracket of the team.
    pub age_group: AgeGroup,
    /// Pyramid tier the team plays in.
    pub tier: u8,
    /// Whether the team is currently active.
    pub active: bool,
    /// Provenance of the team record.
    pub source: Source,
    /// Confidence of the team record.
    pub confidence: Confidence,
    /// Full provenance of the team record, when imported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<Provenance>,
}

/// A person (player or staff member).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    /// Stable ULID.
    pub id: String,
    /// Player or staff.
    pub kind: PersonKind,
    /// Given name.
    pub first_name: String,
    /// Family name, including the second surname when used.
    pub last_name: String,
    /// Optional common name or nickname.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub common_name: Option<String>,
    /// Birth date in `YYYY-MM-DD` form.
    pub birth_date: String,
    /// Nation the person represents.
    pub nation_id: String,
    /// Primary position.
    pub position: Position,
    /// Current ability on OpenGaffer's 1-100 scale.
    pub ability: u8,
    /// Ceiling ability, never below [`Self::ability`].
    pub potential: u8,
    /// Height in centimetres.
    pub height_cm: u8,
    /// Preferred foot.
    pub foot: Foot,
    /// Provenance of the person record.
    pub source: Source,
    /// Confidence of the person record.
    pub confidence: Confidence,
    /// Full provenance of the person record, when imported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<Provenance>,
}

/// Contract seed linking a person to a club and team.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContractSeed {
    /// Stable ULID.
    pub id: String,
    /// Contracted person.
    pub person_id: String,
    /// Contracted club.
    pub club_id: String,
    /// Team inside the club.
    pub team_id: String,
    /// Annual salary in Mexican pesos.
    pub wage: u64,
    /// Contract length in years.
    pub years: u8,
    /// Start date in `YYYY-MM-DD` form.
    pub start_date: String,
    /// End date in `YYYY-MM-DD` form.
    pub end_date: String,
    /// Expected squad role.
    pub squad_role: SquadRole,
    /// Provenance of the contract seed.
    pub source: Source,
    /// Confidence of the contract seed.
    pub confidence: Confidence,
    /// Full provenance of the contract seed, when imported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<Provenance>,
}

/// Derived rating for a person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rating {
    /// Stable ULID.
    pub id: String,
    /// Rated person.
    pub person_id: String,
    /// Rating model identifier.
    pub model: String,
    /// Rated current ability.
    pub ability: u8,
    /// Rated potential.
    pub potential: u8,
    /// Provenance of the rating.
    pub source: Source,
    /// Method used to produce the rating.
    pub method: Method,
    /// Confidence of the rating.
    pub confidence: Confidence,
    /// Timestamp the rating was computed at.
    pub computed_at: String,
    /// Full provenance of the rating, when imported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<Provenance>,
}

/// Description of an input source recorded in the manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceInfo {
    /// Display name.
    pub name: String,
    /// URL or local reference.
    pub url: String,
    /// License or usage note.
    pub license: String,
    /// Timestamp of the source snapshot, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retrieved_at: Option<String>,
}

/// Number of rows in every file of the pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackCounts {
    /// Number of nations.
    pub nations: usize,
    /// Number of competitions.
    pub competitions: usize,
    /// Number of clubs.
    pub clubs: usize,
    /// Number of teams.
    pub teams: usize,
    /// Number of people.
    pub people: usize,
    /// Number of contract seeds.
    pub contracts: usize,
    /// Number of ratings.
    pub ratings: usize,
}

/// Pack manifest written as `manifest.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// Pack name.
    pub name: String,
    /// Schema version of the files in the pack.
    pub schema_version: u32,
    /// Deterministic creation timestamp.
    pub created_at: String,
    /// Seed the pack was generated from.
    pub seed: u64,
    /// Generator identifier.
    pub generator: String,
    /// Human-readable notes.
    pub notes: String,
    /// Input sources with their license.
    pub sources: Vec<SourceInfo>,
    /// `sha256:` fingerprint of the canonical content.
    pub checksum: String,
    /// Row counts per file.
    pub counts: PackCounts,
}

/// A complete, self-contained data pack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataPack {
    /// Pack metadata.
    pub manifest: Manifest,
    /// Nations.
    pub nations: Vec<Nation>,
    /// Competitions and their rule sets.
    pub competitions: Vec<Competition>,
    /// Clubs.
    pub clubs: Vec<Club>,
    /// Teams.
    pub teams: Vec<Team>,
    /// People.
    pub people: Vec<Person>,
    /// Contract seeds.
    pub contracts: Vec<ContractSeed>,
    /// Ratings.
    pub ratings: Vec<Rating>,
}

/// Canonical view used to fingerprint a pack, excluding the checksum itself.
#[derive(Serialize)]
struct ChecksumView<'a> {
    name: &'a str,
    schema_version: u32,
    created_at: &'a str,
    seed: u64,
    nations: &'a [Nation],
    competitions: &'a [Competition],
    clubs: &'a [Club],
    teams: &'a [Team],
    people: &'a [Person],
    contracts: &'a [ContractSeed],
    ratings: &'a [Rating],
}

impl DataPack {
    /// Computes the `sha256:<hex>` fingerprint of the canonical pack content.
    ///
    /// The manifest checksum, counts and sources are excluded; everything else
    /// is serialised in declaration order so the result is stable across runs
    /// and processes.
    pub fn compute_checksum(&self) -> String {
        let view = ChecksumView {
            name: &self.manifest.name,
            schema_version: self.manifest.schema_version,
            created_at: &self.manifest.created_at,
            seed: self.manifest.seed,
            nations: &self.nations,
            competitions: &self.competitions,
            clubs: &self.clubs,
            teams: &self.teams,
            people: &self.people,
            contracts: &self.contracts,
            ratings: &self.ratings,
        };

        let bytes = serde_json::to_vec(&view)
            .expect("a data pack with plain owned fields is always serialisable");

        sha256_fingerprint(&bytes)
    }

    /// Recomputes and stores [`Manifest::checksum`].
    pub fn refresh_checksum(&mut self) {
        self.manifest.checksum = self.compute_checksum();
    }

    /// Validates every competition rule set with [`gaffer_rules`].
    pub fn validate_rules(&self) -> Result<(), CatalogError> {
        for competition in &self.competitions {
            competition
                .definition
                .validate()
                .map_err(|source| CatalogError::InvalidRules {
                    competition: competition.slug.clone(),
                    source,
                })?;
        }

        Ok(())
    }

    /// Validates a loaded pack: manifest row counts, content checksum and rules.
    ///
    /// The checksum is recomputed from the in-memory rows and compared with
    /// [`Manifest::checksum`], so a hand-edited or truncated file is rejected
    /// instead of silently producing a different world.
    pub fn validate(&self) -> Result<(), CatalogError> {
        let counts = self.manifest.counts;
        let declared = [
            ("nations", counts.nations, self.nations.len()),
            ("competitions", counts.competitions, self.competitions.len()),
            ("clubs", counts.clubs, self.clubs.len()),
            ("teams", counts.teams, self.teams.len()),
            ("people", counts.people, self.people.len()),
            ("contracts", counts.contracts, self.contracts.len()),
            ("ratings", counts.ratings, self.ratings.len()),
        ];

        for (entity, declared, actual) in declared {
            if declared != actual {
                return Err(CatalogError::InvalidPack {
                    reason: format!(
                        "manifest declares {declared} {entity} but the pack holds {actual}"
                    ),
                });
            }
        }

        let checksum = self.compute_checksum();
        if checksum != self.manifest.checksum {
            return Err(CatalogError::InvalidPack {
                reason: format!(
                    "checksum mismatch: manifest is `{}` but the content hashes to `{checksum}`",
                    self.manifest.checksum
                ),
            });
        }

        self.validate_rules()
    }
}
