//! Persist a played demo season into PostgreSQL.
//!
//! The demo uses short, human-readable ids (`club-01`, `p0001`, …) while the
//! database uses 26-column `CHAR(26)` identifiers. [`IdMap`] deterministically
//! converts one into the other, so foreign keys always line up without a
//! database round-trip.
//!
//! Persistence writes a single world through the public `gaffer-db` repository
//! methods. Nothing here reaches into `gaffer-db` internals.

use std::collections::HashMap;
use std::fmt::Write as _;

use chrono::{Duration, NaiveDate};
use gaffer_db::{
    Database, NewClub, NewContract, NewFixture, NewMatchResult, NewPlayer, NewPlayerAvailability,
    NewSeason, NewStanding, NewTransfer,
};
use gaffer_sim::Position;

use crate::artifact::{PlayedMatch, SeasonArtifacts, TransferMove};
use crate::error::DemoError;
use crate::model::DemoConfig;
use crate::rng::hash_str;
use crate::world::World;

/// Demo budgets and wages are expressed in thousands; the database stores cents.
const THOUSANDS_TO_CENTS: i64 = 100_000;

/// First matchday of the fictional season.
const SEASON_START_YEAR: i32 = 2026;

/// Days between matchdays when a fixture date is materialised.
const DAYS_PER_ROUND: i64 = 7;

/// Prefix applied to each generated identifier, one per entity kind.
const BASE32: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Kinds of rows that need a deterministic database identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum EntityKind {
    /// Competition id referenced by a season.
    Competition,
    /// A club.
    Club,
    /// A player.
    Player,
    /// A player contract.
    Contract,
    /// A season.
    Season,
    /// A fixture.
    Fixture,
    /// A transfer.
    Transfer,
}

impl EntityKind {
    /// One-character prefix that tags a generated id with its entity kind.
    fn prefix(self) -> char {
        match self {
            Self::Competition => 'L',
            Self::Club => 'C',
            Self::Player => 'P',
            Self::Contract => 'K',
            Self::Season => 'S',
            Self::Fixture => 'F',
            Self::Transfer => 'T',
        }
    }

    /// Human-readable label used in collision errors.
    fn label(self) -> &'static str {
        match self {
            Self::Competition => "competition",
            Self::Club => "club",
            Self::Player => "player",
            Self::Contract => "contract",
            Self::Season => "season",
            Self::Fixture => "fixture",
            Self::Transfer => "transfer",
        }
    }
}

/// Deterministic demo-id → database-id mapper with collision detection.
///
/// The mapping is a pure function of `(scope, kind, demo_id)`, where `scope` is
/// the world id plus the demo seed. It hashes the key with two FNV-1a passes
/// into a 128-bit value, base32-encodes the low 125 bits into 25 characters and
/// prepends a one-character kind prefix, producing a 26-character id that fits
/// `CHAR(26)`.
///
/// Because only 125 of the 128 hash bits are encoded, a collision is
/// theoretically possible. It is never truncated silently: [`IdMap::map`]
/// tracks every generated id and returns [`DemoError::Persistence`] if two
/// different entity ids ever collapse onto the same database id.
pub(crate) struct IdMap {
    scope: String,
    registered: HashMap<String, (EntityKind, String)>,
}

impl IdMap {
    /// Builds a mapper scoped to one world and demo seed.
    pub(crate) fn new(world_id: &str, seed: u64) -> Self {
        Self {
            scope: format!("{world_id}:{seed}"),
            registered: HashMap::new(),
        }
    }

    /// Maps a demo identifier to a 26-character database identifier.
    ///
    /// # Errors
    ///
    /// Returns [`DemoError::Persistence`] when the generated id collides with a
    /// different entity already mapped in this run.
    pub(crate) fn map(&mut self, kind: EntityKind, demo_id: &str) -> Result<String, DemoError> {
        let db_id = derive_id(&self.scope, kind, demo_id);
        self.register(kind, demo_id, db_id.clone())?;
        Ok(db_id)
    }

    /// Records an id and rejects a collision with a different entity.
    fn register(
        &mut self,
        kind: EntityKind,
        demo_id: &str,
        db_id: String,
    ) -> Result<(), DemoError> {
        if let Some((existing_kind, existing_demo)) = self.registered.get(&db_id) {
            if *existing_kind == kind && existing_demo == demo_id {
                return Ok(());
            }
            return Err(DemoError::Persistence(format!(
                "id collision: {} `{demo_id}` and {} `{existing_demo}` both map to `{db_id}`",
                kind.label(),
                existing_kind.label(),
            )));
        }
        self.registered.insert(db_id, (kind, demo_id.to_owned()));
        Ok(())
    }
}

/// Generates a 26-character, kind-prefixed id for `demo_id`.
fn derive_id(scope: &str, kind: EntityKind, demo_id: &str) -> String {
    let key = format!("{}|{scope}|{demo_id}", kind.label());
    let (low, high) = fnv_pair(key.as_bytes());
    let value = (u128::from(high) << 64) | u128::from(low);

    let mut id = String::with_capacity(26);
    id.push(kind.prefix());
    id.push_str(&base32_25(value));
    id
}

/// Encodes the low 125 bits of a value as exactly 25 base32 characters.
fn base32_25(mut value: u128) -> String {
    let mut chars = [b'0'; 25];
    for slot in chars.iter_mut().rev() {
        *slot = BASE32[(value & 0x1f) as usize];
        value >>= 5;
    }
    String::from_utf8(chars.to_vec()).expect("base32 alphabet is ASCII")
}

/// Two independent FNV-1a passes over the same bytes.
fn fnv_pair(bytes: &[u8]) -> (u64, u64) {
    let mut low = 0xcbf2_9ce4_8422_2325u64;
    let mut high = 0x8422_2325_cbf2_9ce4u64;
    for &byte in bytes {
        low ^= u64::from(byte);
        low = low.wrapping_mul(0x0000_0100_0000_01b3);

        high ^= u64::from(byte);
        high = high.wrapping_mul(0x0000_0100_0000_01b3);
        high = high.rotate_left(7) ^ (high >> 31);
    }
    (low, high)
}

/// Validates a caller-supplied world id before it reaches `CHAR(26)`.
///
/// # Errors
///
/// Returns [`DemoError::InvalidConfig`] unless the id is exactly 26 ASCII
/// alphanumeric characters.
pub(crate) fn validate_world_id(world_id: &str) -> Result<(), DemoError> {
    if world_id.len() == 26 && world_id.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        Ok(())
    } else {
        Err(DemoError::InvalidConfig(format!(
            "world id must be 26 alphanumeric characters, got `{world_id}`"
        )))
    }
}

/// Counts of everything written for one persisted season.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistSummary {
    /// World the season was written into.
    pub world_id: String,
    /// Season row that groups fixtures, standings and transfers.
    pub season_id: String,
    /// Clubs inserted.
    pub clubs: usize,
    /// Players inserted.
    pub players: usize,
    /// Contracts inserted.
    pub contracts: usize,
    /// Fixtures inserted.
    pub fixtures: usize,
    /// Match results inserted.
    pub match_results: usize,
    /// Standings rows written.
    pub standings: usize,
    /// Transfers recorded.
    pub transfers: usize,
    /// Availability rows written (injuries plus suspensions).
    pub availability: usize,
    /// Seasons requested for the career.
    pub planned_seasons: usize,
    /// Seasons actually written to PostgreSQL.
    pub persisted_seasons: usize,
}

impl PersistSummary {
    /// Renders the summary and the queries that verify it.
    #[must_use]
    pub fn render(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "persisted world {}", self.world_id);
        let _ = writeln!(out, "  season          {}", self.season_id);
        let _ = writeln!(out, "  clubs           {}", self.clubs);
        let _ = writeln!(out, "  players         {}", self.players);
        let _ = writeln!(out, "  contracts       {}", self.contracts);
        let _ = writeln!(out, "  fixtures        {}", self.fixtures);
        let _ = writeln!(out, "  match results   {}", self.match_results);
        let _ = writeln!(out, "  standings       {}", self.standings);
        let _ = writeln!(out, "  transfers       {}", self.transfers);
        let _ = writeln!(out, "  availability    {}", self.availability);
        if self.planned_seasons > self.persisted_seasons {
            let _ = writeln!(
                out,
                "note: the career requested {} seasons but gaffer-db persistence is single-season; only season {} was written",
                self.planned_seasons, self.persisted_seasons
            );
        }
        let _ = writeln!(out, "verify with:");
        let _ = writeln!(
            out,
            "  docker exec infra-postgres-1 psql -U admin -d opengaffer -c \"SELECT count(*) FROM world.clubs WHERE world_id = '{}'\"",
            self.world_id
        );
        let _ = writeln!(
            out,
            "  docker exec infra-postgres-1 psql -U admin -d opengaffer -c \"SELECT position, club_id, points FROM world.standings WHERE world_id = '{}' ORDER BY position\"",
            self.world_id
        );
        out
    }
}

/// Plays the demo and persists the completed season into PostgreSQL.
///
/// # Errors
///
/// Returns [`DemoError`] when the demo cannot run, the supplied world id is
/// invalid, or a database write fails.
pub async fn persist_season(
    db: &Database,
    config: DemoConfig,
    world_id: Option<String>,
) -> Result<PersistSummary, DemoError> {
    let planned_seasons = config.seasons.clamp(1, 10);
    let artifacts = crate::play(config)?;

    let world_id = match world_id {
        Some(id) => {
            validate_world_id(&id)?;
            id
        }
        None => ulid::Ulid::new().to_string(),
    };

    // Idempotent: makes `--persist` work against a fresh database too.
    db.migrate().await?;

    db.create_world_if_missing(
        &world_id,
        &format!("OpenGaffer demo (seed {})", config.seed),
    )
    .await?;

    let mut summary = write_season(db, &world_id, config, artifacts).await?;
    summary.planned_seasons = planned_seasons;
    summary.persisted_seasons = 1;
    Ok(summary)
}

async fn write_season(
    db: &Database,
    world_id: &str,
    config: DemoConfig,
    artifacts: SeasonArtifacts,
) -> Result<PersistSummary, DemoError> {
    let SeasonArtifacts {
        report,
        world,
        matches,
        transfers,
    } = artifacts;

    let mut ids = IdMap::new(world_id, config.seed);

    // Map every entity up front so foreign keys are consistent by construction.
    let club_ids: HashMap<String, String> = world
        .clubs
        .iter()
        .map(|club| Ok((club.id.clone(), ids.map(EntityKind::Club, &club.id)?)))
        .collect::<Result<_, DemoError>>()?;
    let player_ids: Vec<String> = world
        .players
        .iter()
        .map(|player| ids.map(EntityKind::Player, &player.id))
        .collect::<Result<_, DemoError>>()?;
    let competition_id = ids.map(EntityKind::Competition, "liga-mx")?;
    let season_id = ids.map(EntityKind::Season, "season")?;

    let mut club_count = 0usize;
    for (index, club) in world.clubs.iter().enumerate() {
        let club_id = club_ids
            .get(&club.id)
            .expect("club id was mapped above")
            .clone();
        db.insert_club(
            world_id,
            &NewClub {
                id: club_id,
                name: club.name.clone(),
                short_name: short_name(&club.name),
                budget_cents: club.budget.saturating_mul(THOUSANDS_TO_CENTS),
                wage_budget_cents: club.wage_budget.saturating_mul(THOUSANDS_TO_CENTS),
                reputation: reputation(&world, index),
            },
        )
        .await?;
        club_count += 1;
    }

    let mut player_count = 0usize;
    for (player, player_id) in world.players.iter().zip(&player_ids) {
        db.insert_player(
            world_id,
            &NewPlayer {
                id: player_id.clone(),
                name: player.name.clone(),
                birth_date: birth_date(&player.id),
                position: position_name(player.position).to_owned(),
                ability: i16::from(player.ability),
                potential: i16::from(player.potential),
            },
        )
        .await?;
        player_count += 1;
    }

    let mut contract_count = 0usize;
    for (player, player_id) in world.players.iter().zip(&player_ids) {
        let Some(club_index) = player.club else {
            continue;
        };
        let club_id = club_ids
            .get(&world.clubs[club_index].id)
            .expect("club id was mapped above")
            .clone();
        let contract_id = ids.map(
            EntityKind::Contract,
            &format!("{}-{}", world.clubs[club_index].id, player.id),
        )?;
        let (signed_on, expires_on) = contract_dates(player.contract_years);
        db.insert_contract(
            world_id,
            &NewContract {
                id: contract_id,
                player_id: player_id.clone(),
                club_id,
                wage_cents: player.wage.saturating_mul(THOUSANDS_TO_CENTS),
                years_remaining: i16::from(player.contract_years),
                signed_on,
                expires_on,
                active: true,
            },
        )
        .await?;
        contract_count += 1;
    }

    let season_start = season_start();
    let season_end = season_end();
    db.create_season(
        world_id,
        &NewSeason {
            id: season_id.clone(),
            competition_id,
            edition_id: None,
            name: format!("Apertura {SEASON_START_YEAR}"),
            status: "finished".to_owned(),
            seed: i64::try_from(config.seed).unwrap_or(i64::MAX),
            starts_on: season_start,
            ends_on: season_end,
        },
    )
    .await?;

    let max_league_round = matches
        .iter()
        .filter(|matched| matched.round < 100)
        .map(|matched| matched.round)
        .max()
        .unwrap_or(0);

    let mut fixture_count = 0usize;
    let mut result_count = 0usize;
    for matched in &matches {
        let home_id = club_ids
            .get(&matched.home_club)
            .ok_or_else(|| {
                DemoError::Persistence(format!(
                    "fixture references unknown home club `{}`",
                    matched.home_club
                ))
            })?
            .clone();
        let away_id = club_ids
            .get(&matched.away_club)
            .ok_or_else(|| {
                DemoError::Persistence(format!(
                    "fixture references unknown away club `{}`",
                    matched.away_club
                ))
            })?
            .clone();

        let fixture_id = ids.map(EntityKind::Fixture, &fixture_key(matched))?;
        db.insert_fixture(
            world_id,
            &NewFixture {
                id: fixture_id.clone(),
                season_id: season_id.clone(),
                round: matched.round,
                leg: matched.leg,
                home_club_id: home_id,
                away_club_id: away_id,
                match_date: fixture_date(matched.round, max_league_round),
                status: "played".to_owned(),
            },
        )
        .await?;
        fixture_count += 1;

        let report_json = serde_json::to_value(&matched.report).map_err(|error| {
            DemoError::Persistence(format!("cannot serialise match report: {error}"))
        })?;
        db.record_match_result(
            world_id,
            &NewMatchResult {
                fixture_id,
                home_goals: i16::from(matched.report.home_goals),
                away_goals: i16::from(matched.report.away_goals),
                report_json,
                digest: matched.report.trace_hash.clone(),
            },
        )
        .await?;
        result_count += 1;
    }

    // The final league table is the standings snapshot for the season.
    let mut club_id_by_name: HashMap<&str, &str> = HashMap::new();
    for club in &world.clubs {
        club_id_by_name.insert(club.name.as_str(), club.id.as_str());
    }
    let mut standing_count = 0usize;
    for row in &report.table {
        let demo_club_id = club_id_by_name.get(row.club.as_str()).ok_or_else(|| {
            DemoError::Persistence(format!("standings reference unknown club `{}`", row.club))
        })?;
        let club_id = club_ids
            .get(*demo_club_id)
            .expect("club id was mapped above")
            .clone();
        db.upsert_standing(
            world_id,
            &NewStanding {
                season_id: season_id.clone(),
                club_id,
                played: i32::try_from(row.played).unwrap_or(i32::MAX),
                won: i32::try_from(row.won).unwrap_or(i32::MAX),
                drawn: i32::try_from(row.drawn).unwrap_or(i32::MAX),
                lost: i32::try_from(row.lost).unwrap_or(i32::MAX),
                goals_for: i32::try_from(row.goals_for).unwrap_or(i32::MAX),
                goals_against: i32::try_from(row.goals_against).unwrap_or(i32::MAX),
                points: i32::try_from(row.points).unwrap_or(i32::MAX),
                position: i32::try_from(row.position).unwrap_or(i32::MAX),
            },
        )
        .await?;
        standing_count += 1;
    }

    let mut transfer_count = 0usize;
    for (index, movement) in transfers.iter().enumerate() {
        let transfer_id = ids.map(
            EntityKind::Transfer,
            &format!("{index}-{}-{}", movement.player_id, movement.to_club_id),
        )?;
        let to_club_id = club_ids
            .get(&movement.to_club_id)
            .ok_or_else(|| {
                DemoError::Persistence(format!(
                    "transfer references unknown destination club `{}`",
                    movement.to_club_id
                ))
            })?
            .clone();
        let from_club_id = match &movement.from_club_id {
            Some(from) => Some(
                club_ids
                    .get(from)
                    .ok_or_else(|| {
                        DemoError::Persistence(format!(
                            "transfer references unknown source club `{from}`"
                        ))
                    })?
                    .clone(),
            ),
            None => None,
        };
        db.record_transfer(
            world_id,
            &NewTransfer {
                id: transfer_id,
                season_id: season_id.clone(),
                player_id: transfer_player_id(&player_ids, &world, movement)?,
                from_club_id,
                to_club_id,
                fee_cents: movement.fee.saturating_mul(THOUSANDS_TO_CENTS),
                wage_cents: movement.wage.saturating_mul(THOUSANDS_TO_CENTS),
            },
        )
        .await?;
        transfer_count += 1;
    }

    let mut availability_count = 0usize;
    for (player, player_id) in world.players.iter().zip(&player_ids) {
        if player.injured > 0 {
            db.set_player_availability(
                world_id,
                &NewPlayerAvailability {
                    player_id: player_id.clone(),
                    kind: "injury".to_owned(),
                    reason: format!("Out for {} match(es)", player.injured),
                    matches_remaining: i16::from(player.injured),
                },
            )
            .await?;
            availability_count += 1;
        }
        if player.suspended > 0 {
            db.set_player_availability(
                world_id,
                &NewPlayerAvailability {
                    player_id: player_id.clone(),
                    kind: "suspension".to_owned(),
                    reason: "Suspended after a red card".to_owned(),
                    matches_remaining: i16::from(player.suspended),
                },
            )
            .await?;
            availability_count += 1;
        }
    }

    Ok(PersistSummary {
        world_id: world_id.to_owned(),
        season_id,
        clubs: club_count,
        players: player_count,
        contracts: contract_count,
        fixtures: fixture_count,
        match_results: result_count,
        standings: standing_count,
        transfers: transfer_count,
        availability: availability_count,
        planned_seasons: 1,
        persisted_seasons: 1,
    })
}

/// Resolves the database player id for a transfer via the player's demo id.
fn transfer_player_id(
    player_ids: &[String],
    world: &World,
    movement: &TransferMove,
) -> Result<String, DemoError> {
    world
        .players
        .iter()
        .position(|player| player.id == movement.player_id)
        .and_then(|index| player_ids.get(index).cloned())
        .ok_or_else(|| {
            DemoError::Persistence(format!(
                "transfer references unknown player `{}`",
                movement.player_id
            ))
        })
}

/// Stable fixture key from the demo's round, leg and club ids.
fn fixture_key(matched: &PlayedMatch) -> String {
    format!(
        "{}:{}:{}:{}",
        matched.round, matched.leg, matched.home_club, matched.away_club
    )
}

/// Maps a playing position to the database enum spelling.
fn position_name(position: Position) -> &'static str {
    match position {
        Position::Goalkeeper => "goalkeeper",
        Position::Defender => "defender",
        Position::Midfielder => "midfielder",
        Position::Forward => "forward",
    }
}

/// Derives a compact club short name (up to three initials).
fn short_name(name: &str) -> String {
    let initials: String = name
        .split_whitespace()
        .filter_map(|word| word.chars().next())
        .take(3)
        .map(|letter| letter.to_ascii_uppercase())
        .collect();
    if initials.is_empty() {
        name.chars().take(3).collect::<String>().to_uppercase()
    } else {
        initials
    }
}

/// Sporting reputation from the final squad's average ability.
fn reputation(world: &World, club: usize) -> i32 {
    let squad = &world.clubs[club].squad;
    if squad.is_empty() {
        return 0;
    }
    let total: i64 = squad
        .iter()
        .map(|&player| i64::from(world.players[player].ability))
        .sum();
    i32::try_from(total / squad.len() as i64).unwrap_or(0)
}

/// Deterministic, valid birth date derived from the player's demo id.
fn birth_date(player_id: &str) -> NaiveDate {
    let hash = hash_str(player_id);
    let year = 1990 + (hash % 19) as i32;
    let month = 1 + ((hash >> 8) % 12) as u32;
    let day = 1 + ((hash >> 16) % 28) as u32;
    NaiveDate::from_ymd_opt(year, month, day).expect("generated birth date is valid")
}

/// Potential: current ability plus a deterministic, capped headroom.
#[cfg(test)]
fn potential(ability: u8, player_id: &str) -> i16 {
    let headroom = (hash_str(player_id) % 9) as i16;
    (i16::from(ability) + headroom).min(100)
}

/// Season start date used for contracts and fixture scheduling.
fn season_start() -> NaiveDate {
    NaiveDate::from_ymd_opt(SEASON_START_YEAR, 1, 10).expect("valid season start")
}

/// Season end date.
fn season_end() -> NaiveDate {
    NaiveDate::from_ymd_opt(SEASON_START_YEAR, 5, 31).expect("valid season end")
}

/// Contract signing and expiry dates for a given remaining term.
fn contract_dates(years: u8) -> (NaiveDate, NaiveDate) {
    let signed_on = season_start() - Duration::days(30);
    let expires_on = signed_on + Duration::days(i64::from(years) * 365);
    (signed_on, expires_on)
}

/// Materialises a match date from its matchday, keeping Liguilla rounds after
/// the league calendar.
fn fixture_date(round: i32, max_league_round: i32) -> NaiveDate {
    let offset = if round >= 100 {
        max_league_round.saturating_add(round - 100)
    } else {
        (round - 1).max(0)
    };
    season_start() + Duration::days(i64::from(offset) * DAYS_PER_ROUND)
}

/// Deduplicates a list of ids, returning an error on the first repeat.
#[cfg(test)]
fn assert_unique(ids: &[String]) {
    use std::collections::HashSet;

    let unique: HashSet<&String> = ids.iter().collect();
    assert_eq!(unique.len(), ids.len(), "duplicate generated ids: {ids:?}");
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";

    #[test]
    fn mapping_is_deterministic_for_the_same_scope_and_demo_id() {
        let mut first = IdMap::new(WORLD, 42);
        let mut second = IdMap::new(WORLD, 42);

        for demo_id in ["club-01", "club-02", "p0001", "p0020"] {
            let left = first.map(EntityKind::Club, demo_id).unwrap();
            let right = second.map(EntityKind::Club, demo_id).unwrap();
            assert_eq!(left, right);
            assert_eq!(left.len(), 26);
            assert!(left.starts_with('C'));
            assert!(
                left.bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() && !byte.is_ascii_lowercase())
            );
        }
    }

    #[test]
    fn mapping_is_stable_golden_value() {
        // Locks the algorithm: changing the hash or encoding must update this.
        let mut ids = IdMap::new(WORLD, 42);
        assert_eq!(
            ids.map(EntityKind::Club, "club-01").unwrap(),
            "CYAF2YTVWPS7H5C85R6GJVMB5Q"
        );
    }

    #[test]
    fn prefixes_distinguish_entity_kinds() {
        let mut ids = IdMap::new(WORLD, 42);
        let club = ids.map(EntityKind::Club, "shared-id").unwrap();
        let player = ids.map(EntityKind::Player, "shared-id").unwrap();
        let fixture = ids.map(EntityKind::Fixture, "shared-id").unwrap();
        assert!(club.starts_with('C'));
        assert!(player.starts_with('P'));
        assert!(fixture.starts_with('F'));
        assert_ne!(club, player);
        assert_ne!(player, fixture);
    }

    #[test]
    fn different_demo_ids_produce_distinct_ids() {
        let mut ids = IdMap::new(WORLD, 42);
        let mapped = ["club-01", "club-02", "p0001", "p0002", "p0003"]
            .iter()
            .map(|demo_id| ids.map(EntityKind::Club, demo_id).unwrap())
            .collect::<Vec<_>>();
        assert_unique(&mapped);
    }

    #[test]
    fn scope_changes_produce_new_ids() {
        let mut one = IdMap::new(WORLD, 1);
        let mut two = IdMap::new(WORLD, 2);
        assert_ne!(
            one.map(EntityKind::Club, "club-01").unwrap(),
            two.map(EntityKind::Club, "club-01").unwrap()
        );
    }

    #[test]
    fn colliding_ids_are_rejected() {
        let mut ids = IdMap::new(WORLD, 42);
        let db_id = derive_id(&ids.scope, EntityKind::Club, "club-01");
        ids.register(EntityKind::Club, "club-01", db_id.clone())
            .unwrap();

        let error = ids
            .register(EntityKind::Club, "club-02", db_id)
            .expect_err("a collision must be reported");
        match error {
            DemoError::Persistence(message) => {
                assert!(message.contains("id collision"), "{message}");
            }
            other => panic!("unexpected error variant: {other:?}"),
        }
    }

    #[test]
    fn invalid_world_ids_are_rejected() {
        assert!(validate_world_id(WORLD).is_ok());
        assert!(validate_world_id("too-short").is_err());
        assert!(validate_world_id("01JB7Y6Q3M8ZC4R5T9V2K1X0A!").is_err());
    }

    #[test]
    fn birth_dates_and_potential_are_stable() {
        assert_eq!(birth_date("p0001"), birth_date("p0001"));
        assert!(potential(90, "p0001") <= 100);
        assert!(potential(90, "p0001") >= 90);
    }
}
