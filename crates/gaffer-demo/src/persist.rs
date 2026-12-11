//! Persist a played demo career into PostgreSQL.
//!
//! The demo uses short, human-readable ids (`club-01`, `p0001`, …) while the
//! database uses 26-column `CHAR(26)` identifiers. [`IdMap`] deterministically
//! converts one into the other, so foreign keys always line up without a
//! database round-trip.
//!
//! A whole career is written into a single world:
//!
//! 1. Clubs, players and their starting contracts are inserted once.
//! 2. Every season writes its own season row, fixtures, results, standings,
//!    transfers and availability.
//! 3. After each offseason the surviving players, contracts and club budgets
//!    are updated in place, and newly promoted youth or signed free agents are
//!    inserted. Identifiers are scoped by world and demo id, never by season,
//!    so a player keeps the same database id for the whole career.
//!
//! Persistence uses only the public `gaffer-db` repository methods. Nothing
//! here reaches into `gaffer-db` internals.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use chrono::{Duration, NaiveDate};
use gaffer_db::{
    Database, NewClub, NewContract, NewFixture, NewMatchResult, NewPlayer, NewPlayerAvailability,
    NewSeason, NewSeasonBracket, NewStanding, NewTransfer,
};
use gaffer_rules::{Legs, TeamId, round_robin};
use gaffer_sim::Position;

use crate::artifact::{
    AvailabilitySnapshot, CareerCapture, ClubSnapshot, PlayedMatch, PlayerSnapshot,
    SeasonArtifacts, TransferMove, WorldSnapshot,
};
use crate::error::DemoError;
use crate::model::{DemoConfig, SeasonReport};
use crate::rng::hash_str;

/// Demo budgets and wages are expressed in thousands; the database stores cents.
const THOUSANDS_TO_CENTS: i64 = 100_000;

/// First matchday of the fictional career.
const SEASON_START_YEAR: i32 = 2026;

/// Days between matchdays when a fixture date is materialised.
const DAYS_PER_ROUND: i64 = 7;

/// Characters of the Crockford base32 alphabet used to build identifiers.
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
/// Because the season is not part of the scope, a player or club keeps its
/// database id for the whole career. Only the demo id (and kind) distinguishes
/// rows.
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

/// Counts written for one persisted season.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeasonSummary {
    /// One-based season number.
    pub season: usize,
    /// Season row that groups fixtures, standings and transfers.
    pub season_id: String,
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
    /// Liguilla brackets written for the season (`0` or `1`).
    pub brackets: usize,
    /// New players inserted after the offseason.
    pub players_inserted: usize,
    /// New contracts inserted after the offseason.
    pub contracts_inserted: usize,
    /// Existing player abilities updated after the offseason.
    pub player_updates: usize,
    /// Existing contracts updated after the offseason.
    pub contract_updates: usize,
    /// Club budgets updated after the offseason.
    pub budget_updates: usize,
}

/// Counts of everything written for a persisted career.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistSummary {
    /// World the career was written into.
    pub world_id: String,
    /// Season row of the first persisted season.
    pub season_id: String,
    /// Clubs inserted.
    pub clubs: usize,
    /// Players inserted over the whole career.
    pub players: usize,
    /// Contract rows inserted over the whole career.
    pub contracts: usize,
    /// Fixtures inserted across every season.
    pub fixtures: usize,
    /// Match results inserted across every season.
    pub match_results: usize,
    /// Standings rows written across every season.
    pub standings: usize,
    /// Transfers recorded across every season.
    pub transfers: usize,
    /// Availability rows written across every season.
    pub availability: usize,
    /// Liguilla brackets written across every season.
    pub brackets: usize,
    /// AI seats created for the world's clubs.
    pub seats: usize,
    /// Seasons requested for the career.
    pub planned_seasons: usize,
    /// Seasons actually written to PostgreSQL.
    pub persisted_seasons: usize,
    /// Per-season breakdown, oldest first.
    pub seasons: Vec<SeasonSummary>,
}

impl PersistSummary {
    /// Renders the summary and the queries that verify it.
    #[must_use]
    pub fn render(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "persisted world {}", self.world_id);
        let _ = writeln!(
            out,
            "  seasons         {}/{}",
            self.persisted_seasons, self.planned_seasons
        );
        let _ = writeln!(out, "  clubs           {}", self.clubs);
        let _ = writeln!(out, "  players         {}", self.players);
        let _ = writeln!(out, "  contracts       {}", self.contracts);
        let _ = writeln!(out, "  seats           {}", self.seats);
        for season in &self.seasons {
            let _ = writeln!(out, "  season {} ({})", season.season, season.season_id);
            let _ = writeln!(out, "    fixtures        {}", season.fixtures);
            let _ = writeln!(out, "    match results   {}", season.match_results);
            let _ = writeln!(out, "    standings       {}", season.standings);
            let _ = writeln!(out, "    transfers       {}", season.transfers);
            let _ = writeln!(out, "    availability    {}", season.availability);
            let _ = writeln!(out, "    brackets        {}", season.brackets);
            let offseason = season.players_inserted
                + season.contracts_inserted
                + season.player_updates
                + season.contract_updates
                + season.budget_updates;
            if offseason > 0 {
                let _ = writeln!(
                    out,
                    "    offseason       +{} players, +{} contracts, {} ability updates, {} contract updates, {} budget updates",
                    season.players_inserted,
                    season.contracts_inserted,
                    season.player_updates,
                    season.contract_updates,
                    season.budget_updates
                );
            }
        }
        let _ = writeln!(
            out,
            "  totals          fixtures {}, results {}, standings {}, transfers {}, availability {}, brackets {}",
            self.fixtures,
            self.match_results,
            self.standings,
            self.transfers,
            self.availability,
            self.brackets
        );
        let _ = writeln!(out, "verify with:");
        let _ = writeln!(
            out,
            "  docker exec infra-postgres-1 psql -U admin -d opengaffer -c \"SELECT count(*) FROM world.seasons WHERE world_id = '{}'\"",
            self.world_id
        );
        let _ = writeln!(
            out,
            "  docker exec infra-postgres-1 psql -U admin -d opengaffer -c \"SELECT season_id, count(*) FROM world.fixtures WHERE world_id = '{}' GROUP BY season_id ORDER BY season_id\"",
            self.world_id
        );
        let _ = writeln!(
            out,
            "  docker exec infra-postgres-1 psql -U admin -d opengaffer -c \"SELECT position, club_id, points FROM world.standings WHERE world_id = '{}' ORDER BY season_id, position\"",
            self.world_id
        );
        out
    }
}

/// Counts of everything written for a freshly created, unplayed world.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateWorldSummary {
    /// World the schedule was written into.
    pub world_id: String,
    /// Season row that groups the unplayed fixtures.
    pub season_id: String,
    /// Clubs inserted.
    pub clubs: usize,
    /// Players inserted (squads plus free agents).
    pub players: usize,
    /// Active contract rows inserted.
    pub contracts: usize,
    /// Unplayed fixtures scheduled.
    pub fixtures: usize,
    /// AI seats created for the world's clubs.
    pub seats: usize,
}

impl CreateWorldSummary {
    /// Renders the summary and the queries that verify it.
    #[must_use]
    pub fn render(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "created unplayed world {}", self.world_id);
        let _ = writeln!(
            out,
            "  season          {} (Apertura {SEASON_START_YEAR})",
            self.season_id
        );
        let _ = writeln!(out, "  clubs           {}", self.clubs);
        let _ = writeln!(out, "  players         {}", self.players);
        let _ = writeln!(out, "  contracts       {}", self.contracts);
        let _ = writeln!(out, "  fixtures        {}", self.fixtures);
        let _ = writeln!(out, "  seats           {}", self.seats);
        let _ = writeln!(out, "verify with:");
        let _ = writeln!(
            out,
            "  docker exec infra-postgres-1 psql -U admin -d opengaffer -c \"SELECT count(*) FROM world.fixtures WHERE world_id = '{}'\"",
            self.world_id
        );
        let _ = writeln!(
            out,
            "  docker exec infra-postgres-1 psql -U admin -d opengaffer -c \"SELECT count(*) FROM world.match_results WHERE world_id = '{}'\"",
            self.world_id
        );
        out
    }
}

/// Creates a fresh, unplayed world that can be advanced from the TUI.
///
/// Clubs, players and their starting contracts are generated from the seed and
/// written once. One `Apertura` season is scheduled with a single round-robin
/// of fixtures and every club gets an AI seat. No transfer window runs and no
/// match is simulated, so every fixture starts unplayed and the standings are
/// empty.
///
/// # Errors
///
/// Returns [`DemoError`] when the club count is unsupported, the supplied world
/// id is invalid, the world already holds clubs, or a database write fails.
pub async fn create_world(
    db: &Database,
    config: DemoConfig,
    world_id: Option<String>,
) -> Result<CreateWorldSummary, DemoError> {
    crate::validate_clubs(config)?;

    let world_id = match world_id {
        Some(id) => {
            validate_world_id(&id)?;
            id
        }
        None => ulid::Ulid::new().to_string(),
    };

    // Idempotent: makes `--create-world` work against a fresh database too.
    db.migrate().await?;

    db.create_world_if_missing(
        &world_id,
        &format!("OpenGaffer demo (seed {})", config.seed),
    )
    .await?;

    let existing = db.list_clubs(&world_id).await?.len();
    if existing > 0 {
        return Err(DemoError::Persistence(format!(
            "world {world_id} already has {existing} clubs; pass a new --world-id"
        )));
    }

    let world = crate::world::World::generate(config.seed, config.clubs);
    let snapshot = world.persist_snapshot();

    let mut persister = Persister::new(db, &world_id, config.seed);
    persister.insert_clubs(&snapshot.clubs).await?;
    let seats = persister.ensure_seats().await?;
    persister.insert_players(&snapshot.players).await?;
    persister
        .insert_initial_contracts(&snapshot.players, SEASON_START_YEAR)
        .await?;

    let (season_id, fixtures) = persister
        .insert_unplayed_season(&snapshot.clubs, config.seed)
        .await?;

    Ok(CreateWorldSummary {
        world_id: persister.world_id.clone(),
        season_id,
        clubs: persister.club_ids.len(),
        players: persister.inserted_players.len(),
        contracts: persister.inserted_contracts.len(),
        fixtures,
        seats,
    })
}

/// Plays the career and persists every season into PostgreSQL.
///
/// `--seasons 1` keeps the original single-season behaviour: one played season
/// is written without applying an offseason. Longer careers write one season
/// row per played season and apply each offseason's roster, contract and budget
/// updates.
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

    if planned_seasons == 1 {
        persist_single_season(db, &world_id, config).await
    } else {
        persist_career(db, &world_id, config).await
    }
}

/// Persists a one-season demo exactly as in the original single-season mode.
async fn persist_single_season(
    db: &Database,
    world_id: &str,
    config: DemoConfig,
) -> Result<PersistSummary, DemoError> {
    let SeasonArtifacts {
        report,
        world,
        matches,
        transfers,
    } = crate::play(config)?;

    let snapshot = world.persist_snapshot();
    let availability = world.availability_snapshot();

    let mut persister = Persister::new(db, world_id, config.seed);
    persister.insert_clubs(&snapshot.clubs).await?;
    let seats = persister.ensure_seats().await?;
    persister.insert_players(&snapshot.players).await?;
    persister
        .insert_initial_contracts(&snapshot.players, SEASON_START_YEAR)
        .await?;

    let season = persister
        .write_season(&report, &matches, &transfers, &availability, 0)
        .await?;

    Ok(persister.summary(vec![season], 1, seats))
}

/// Persists every season of a multi-season career into one world.
async fn persist_career(
    db: &Database,
    world_id: &str,
    config: DemoConfig,
) -> Result<PersistSummary, DemoError> {
    let (career, CareerCapture { initial, seasons }) = crate::career::run_capturing(config)?;

    let mut persister = Persister::new(db, world_id, config.seed);
    persister.insert_clubs(&initial.clubs).await?;
    let seats = persister.ensure_seats().await?;
    persister.insert_players(&initial.players).await?;
    persister
        .insert_initial_contracts(&initial.players, SEASON_START_YEAR)
        .await?;

    let mut summaries = Vec::with_capacity(seasons.len());
    for (index, capture) in seasons.iter().enumerate() {
        let report = &career.seasons[index];
        let mut summary = persister
            .write_season(
                report,
                &capture.matches,
                &capture.transfers,
                &capture.availability,
                index,
            )
            .await?;

        let next_year = SEASON_START_YEAR + i32::try_from(index + 1).unwrap_or(0);
        let counts = persister.sync_world(&capture.after, next_year).await?;
        summary.players_inserted = counts.players_inserted;
        summary.contracts_inserted = counts.contracts_inserted;
        summary.player_updates = counts.player_updates;
        summary.contract_updates = counts.contract_updates;
        summary.budget_updates = counts.budget_updates;
        summaries.push(summary);
    }

    Ok(persister.summary(summaries, config.seasons, seats))
}

/// Number of rows written by [`Persister::sync_world`].
#[derive(Debug, Default)]
struct SyncCounts {
    players_inserted: usize,
    contracts_inserted: usize,
    player_updates: usize,
    contract_updates: usize,
    budget_updates: usize,
}

/// Stateful writer that keeps demo ids, database ids and inserted rows aligned
/// across every season.
struct Persister<'a> {
    db: &'a Database,
    world_id: String,
    ids: IdMap,
    club_ids: HashMap<String, String>,
    club_by_name: HashMap<String, String>,
    player_ids: HashMap<String, String>,
    contract_ids: HashMap<String, String>,
    contract_club: HashMap<String, String>,
    contract_signed: HashMap<String, NaiveDate>,
    inserted_players: HashSet<String>,
    inserted_contracts: HashSet<String>,
    known_availability: HashSet<(String, String)>,
}

impl<'a> Persister<'a> {
    fn new(db: &'a Database, world_id: &str, seed: u64) -> Self {
        Self {
            db,
            world_id: world_id.to_owned(),
            ids: IdMap::new(world_id, seed),
            club_ids: HashMap::new(),
            club_by_name: HashMap::new(),
            player_ids: HashMap::new(),
            contract_ids: HashMap::new(),
            contract_club: HashMap::new(),
            contract_signed: HashMap::new(),
            inserted_players: HashSet::new(),
            inserted_contracts: HashSet::new(),
            known_availability: HashSet::new(),
        }
    }

    fn map_club(&mut self, demo_id: &str) -> Result<String, DemoError> {
        if let Some(id) = self.club_ids.get(demo_id) {
            return Ok(id.clone());
        }
        let id = self.ids.map(EntityKind::Club, demo_id)?;
        self.club_ids.insert(demo_id.to_owned(), id.clone());
        Ok(id)
    }

    fn map_player(&mut self, demo_id: &str) -> Result<String, DemoError> {
        if let Some(id) = self.player_ids.get(demo_id) {
            return Ok(id.clone());
        }
        let id = self.ids.map(EntityKind::Player, demo_id)?;
        self.player_ids.insert(demo_id.to_owned(), id.clone());
        Ok(id)
    }

    fn map_contract(&mut self, player_demo_id: &str) -> Result<String, DemoError> {
        if let Some(id) = self.contract_ids.get(player_demo_id) {
            return Ok(id.clone());
        }
        let id = self.ids.map(EntityKind::Contract, player_demo_id)?;
        self.contract_ids
            .insert(player_demo_id.to_owned(), id.clone());
        Ok(id)
    }

    async fn insert_clubs(&mut self, clubs: &[ClubSnapshot]) -> Result<(), DemoError> {
        for club in clubs {
            let id = self.map_club(&club.id)?;
            self.db
                .insert_club(
                    &self.world_id,
                    &NewClub {
                        id,
                        name: club.name.clone(),
                        short_name: short_name(&club.name),
                        budget_cents: club.budget.saturating_mul(THOUSANDS_TO_CENTS),
                        wage_budget_cents: club.wage_budget.saturating_mul(THOUSANDS_TO_CENTS),
                        reputation: club.reputation,
                    },
                )
                .await?;
            self.club_by_name.insert(club.name.clone(), club.id.clone());
        }
        Ok(())
    }

    async fn insert_players(&mut self, players: &[PlayerSnapshot]) -> Result<(), DemoError> {
        for player in players {
            self.ensure_player(player).await?;
        }
        Ok(())
    }

    /// Creates an AI seat for every persisted club, without disturbing claims.
    async fn ensure_seats(&mut self) -> Result<usize, DemoError> {
        let inserted = self.db.ensure_seats_for_world(&self.world_id).await?;
        Ok(usize::try_from(inserted).unwrap_or(0))
    }

    async fn ensure_player(&mut self, player: &PlayerSnapshot) -> Result<bool, DemoError> {
        if self.inserted_players.contains(&player.id) {
            return Ok(false);
        }
        let id = self.map_player(&player.id)?;
        self.db
            .insert_player(
                &self.world_id,
                &NewPlayer {
                    id,
                    name: player.name.clone(),
                    birth_date: birth_date(&player.id),
                    position: position_name(player.position).to_owned(),
                    ability: i16::from(player.ability),
                    potential: i16::from(player.potential),
                },
            )
            .await?;
        self.inserted_players.insert(player.id.clone());
        Ok(true)
    }

    async fn insert_initial_contracts(
        &mut self,
        players: &[PlayerSnapshot],
        year: i32,
    ) -> Result<(), DemoError> {
        for player in players {
            if player.club.is_some() {
                self.insert_contract(player, year).await?;
            }
        }
        Ok(())
    }

    async fn insert_contract(
        &mut self,
        player: &PlayerSnapshot,
        year: i32,
    ) -> Result<(), DemoError> {
        let Some(demo_club) = &player.club else {
            return Ok(());
        };
        let club_id = self.map_club(demo_club)?;
        let player_id = self.map_player(&player.id)?;
        let contract_id = self.map_contract(&player.id)?;
        let signed_on = contract_signed_on(year);
        let expires_on = signed_on + Duration::days(i64::from(player.contract_years) * 365);

        self.db
            .insert_contract(
                &self.world_id,
                &NewContract {
                    id: contract_id.clone(),
                    player_id,
                    club_id: club_id.clone(),
                    wage_cents: player.wage.saturating_mul(THOUSANDS_TO_CENTS),
                    years_remaining: i16::from(player.contract_years),
                    signed_on,
                    expires_on,
                    active: true,
                },
            )
            .await?;

        self.contract_club.insert(player.id.clone(), club_id);
        self.contract_signed.insert(player.id.clone(), signed_on);
        self.inserted_contracts.insert(contract_id);
        Ok(())
    }

    /// Applies an offseason snapshot: new players, ability/contract changes and
    /// club budgets.
    async fn sync_world(
        &mut self,
        snapshot: &WorldSnapshot,
        next_year: i32,
    ) -> Result<SyncCounts, DemoError> {
        let mut counts = SyncCounts::default();

        for player in &snapshot.players {
            if !self.inserted_players.contains(&player.id) {
                self.ensure_player(player).await?;
                counts.players_inserted += 1;
                if player.club.is_some() {
                    self.insert_contract(player, next_year).await?;
                    counts.contracts_inserted += 1;
                }
                continue;
            }

            let player_id = self.map_player(&player.id)?;
            self.db
                .update_player_ability(
                    &self.world_id,
                    &player_id,
                    i16::from(player.ability),
                    i16::from(player.potential),
                )
                .await?;
            counts.player_updates += 1;

            match &player.club {
                Some(demo_club) => {
                    let club_id = self.map_club(demo_club)?;
                    let contract_id = self.map_contract(&player.id)?;
                    let signed_on = self
                        .contract_signed
                        .get(&player.id)
                        .copied()
                        .unwrap_or_else(|| contract_signed_on(next_year));
                    let expires_on =
                        signed_on + Duration::days(i64::from(player.contract_years) * 365);

                    if self.inserted_contracts.contains(&contract_id) {
                        self.db
                            .update_contract(
                                &self.world_id,
                                &contract_id,
                                &club_id,
                                player.wage.saturating_mul(THOUSANDS_TO_CENTS),
                                i16::from(player.contract_years),
                                true,
                                expires_on,
                            )
                            .await?;
                        counts.contract_updates += 1;
                    } else {
                        self.insert_contract(player, next_year).await?;
                        counts.contracts_inserted += 1;
                    }
                    self.contract_club.insert(player.id.clone(), club_id);
                }
                None => {
                    // A released player keeps the row, deactivated at the last club.
                    if let Some(club_id) = self.contract_club.get(&player.id).cloned() {
                        let contract_id = self.map_contract(&player.id)?;
                        let signed_on = self
                            .contract_signed
                            .get(&player.id)
                            .copied()
                            .unwrap_or_else(|| contract_signed_on(next_year));
                        self.db
                            .update_contract(
                                &self.world_id,
                                &contract_id,
                                &club_id,
                                player.wage.saturating_mul(THOUSANDS_TO_CENTS),
                                0,
                                false,
                                signed_on,
                            )
                            .await?;
                        counts.contract_updates += 1;
                    }
                }
            }
        }

        for club in &snapshot.clubs {
            let club_id = self.map_club(&club.id)?;
            self.db
                .update_club_budgets(
                    &self.world_id,
                    &club_id,
                    club.budget.saturating_mul(THOUSANDS_TO_CENTS),
                    club.wage_budget.saturating_mul(THOUSANDS_TO_CENTS),
                )
                .await?;
            counts.budget_updates += 1;
        }

        Ok(counts)
    }

    /// Writes a season with an unplayed round-robin schedule.
    ///
    /// No results or standings are written: the season stays `scheduled` so a
    /// host can advance it matchday by matchday. Fixture dates follow the same
    /// weekly cadence as a played season.
    async fn insert_unplayed_season(
        &mut self,
        clubs: &[ClubSnapshot],
        seed: u64,
    ) -> Result<(String, usize), DemoError> {
        let year = SEASON_START_YEAR;
        let start = season_start(year);
        let season_id = self.ids.map(EntityKind::Season, "season-1")?;
        let competition_id = self.ids.map(EntityKind::Competition, "liga-mx")?;

        self.db
            .create_season(
                &self.world_id,
                &NewSeason {
                    id: season_id.clone(),
                    competition_id,
                    edition_id: None,
                    name: format!("Apertura {year}"),
                    status: "scheduled".to_owned(),
                    seed: i64::try_from(seed).unwrap_or(i64::MAX),
                    starts_on: start,
                    ends_on: season_end(year),
                },
            )
            .await?;

        let teams: Vec<TeamId> = clubs
            .iter()
            .map(|club| TeamId::new(club.id.clone()))
            .collect();
        let schedule = round_robin(&teams, Legs::Single)?;
        let max_league_round = schedule
            .iter()
            .map(|fixture| i32::try_from(fixture.round).unwrap_or(i32::MAX))
            .max()
            .unwrap_or(0);

        let mut fixture_count = 0usize;
        for fixture in &schedule {
            let round = i32::try_from(fixture.round).unwrap_or(i32::MAX);
            let leg = i16::from(fixture.leg);
            let home_id = self.map_club(fixture.home.as_str())?;
            let away_id = self.map_club(fixture.away.as_str())?;
            let fixture_id = self.ids.map(
                EntityKind::Fixture,
                &fixture_key_parts(0, round, leg, fixture.home.as_str(), fixture.away.as_str()),
            )?;
            self.db
                .insert_fixture(
                    &self.world_id,
                    &NewFixture {
                        id: fixture_id,
                        season_id: season_id.clone(),
                        round,
                        leg,
                        home_club_id: home_id,
                        away_club_id: away_id,
                        match_date: fixture_date(start, round, max_league_round),
                        status: "scheduled".to_owned(),
                    },
                )
                .await?;
            fixture_count += 1;
        }

        Ok((season_id, fixture_count))
    }

    /// Writes one season row, its fixtures/results, standings, transfers and
    /// availability, then marks the season finished.
    async fn write_season(
        &mut self,
        report: &SeasonReport,
        matches: &[PlayedMatch],
        transfers: &[TransferMove],
        availability: &[AvailabilitySnapshot],
        season_index: usize,
    ) -> Result<SeasonSummary, DemoError> {
        let year = SEASON_START_YEAR + i32::try_from(season_index).unwrap_or(0);
        let start = season_start(year);
        let season_id = self
            .ids
            .map(EntityKind::Season, &format!("season-{}", season_index + 1))?;
        let competition_id = self.ids.map(EntityKind::Competition, "liga-mx")?;

        self.db
            .create_season(
                &self.world_id,
                &NewSeason {
                    id: season_id.clone(),
                    competition_id,
                    edition_id: None,
                    name: format!("Apertura {year}"),
                    status: "scheduled".to_owned(),
                    seed: i64::try_from(report.seed).unwrap_or(i64::MAX),
                    starts_on: start,
                    ends_on: season_end(year),
                },
            )
            .await?;

        let bracket_json = report.cup.to_bracket_json();
        let canonical = serde_json::to_string(&bracket_json).map_err(|error| {
            DemoError::Persistence(format!("cannot serialise season bracket: {error}"))
        })?;
        self.db
            .save_season_bracket(
                &self.world_id,
                &NewSeasonBracket {
                    season_id: season_id.clone(),
                    bracket_json,
                    digest: format!("{:016x}", hash_str(&canonical)),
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
        for matched in matches {
            let home_id = self.map_club(&matched.home_club)?;
            let away_id = self.map_club(&matched.away_club)?;
            let fixture_id = self
                .ids
                .map(EntityKind::Fixture, &fixture_key(season_index, matched))?;
            self.db
                .insert_fixture(
                    &self.world_id,
                    &NewFixture {
                        id: fixture_id.clone(),
                        season_id: season_id.clone(),
                        round: matched.round,
                        leg: matched.leg,
                        home_club_id: home_id,
                        away_club_id: away_id,
                        match_date: fixture_date(start, matched.round, max_league_round),
                        status: "played".to_owned(),
                    },
                )
                .await?;
            fixture_count += 1;

            let report_json = serde_json::to_value(&matched.report).map_err(|error| {
                DemoError::Persistence(format!("cannot serialise match report: {error}"))
            })?;
            self.db
                .record_match_result(
                    &self.world_id,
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

        let mut standing_count = 0usize;
        for row in &report.table {
            let demo_club_id = self
                .club_by_name
                .get(row.club.as_str())
                .cloned()
                .ok_or_else(|| {
                    DemoError::Persistence(format!(
                        "standings reference unknown club `{}`",
                        row.club
                    ))
                })?;
            let club_id = self.map_club(&demo_club_id)?;
            self.db
                .upsert_standing(
                    &self.world_id,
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
            let transfer_id = self.ids.map(
                EntityKind::Transfer,
                &format!(
                    "s{season_index}:{index}:{}:{}",
                    movement.player_id, movement.to_club_id
                ),
            )?;
            let player_id = self.map_player(&movement.player_id)?;
            let to_club_id = self.map_club(&movement.to_club_id)?;
            let from_club_id = match &movement.from_club_id {
                Some(from) => Some(self.map_club(from)?),
                None => None,
            };
            self.db
                .record_transfer(
                    &self.world_id,
                    &NewTransfer {
                        id: transfer_id,
                        season_id: season_id.clone(),
                        player_id,
                        from_club_id,
                        to_club_id,
                        fee_cents: movement.fee.saturating_mul(THOUSANDS_TO_CENTS),
                        wage_cents: movement.wage.saturating_mul(THOUSANDS_TO_CENTS),
                    },
                )
                .await?;
            transfer_count += 1;
        }

        let mut current_availability: HashSet<(String, String)> = HashSet::new();
        for entry in availability {
            let player_id = self.map_player(&entry.player_id)?;
            self.db
                .set_player_availability(
                    &self.world_id,
                    &NewPlayerAvailability {
                        player_id,
                        kind: entry.kind.to_owned(),
                        reason: entry.reason.clone(),
                        matches_remaining: entry.matches_remaining,
                    },
                )
                .await?;
            current_availability.insert((entry.player_id.clone(), entry.kind.to_owned()));
        }
        // Injuries and suspensions from an earlier season must not leak into
        // this one: zero out the entries that are no longer present.
        let stale: Vec<(String, String)> = self
            .known_availability
            .difference(&current_availability)
            .cloned()
            .collect();
        for (player_demo_id, kind) in stale {
            let player_id = self.map_player(&player_demo_id)?;
            self.db
                .set_player_availability(
                    &self.world_id,
                    &NewPlayerAvailability {
                        player_id,
                        kind,
                        reason: "Recovered".to_owned(),
                        matches_remaining: 0,
                    },
                )
                .await?;
        }
        self.known_availability = current_availability;

        self.db
            .update_season_status(&self.world_id, &season_id, "finished")
            .await?;

        Ok(SeasonSummary {
            season: season_index + 1,
            season_id,
            fixtures: fixture_count,
            match_results: result_count,
            standings: standing_count,
            transfers: transfer_count,
            availability: availability.len(),
            brackets: 1,
            players_inserted: 0,
            contracts_inserted: 0,
            player_updates: 0,
            contract_updates: 0,
            budget_updates: 0,
        })
    }

    fn summary(&self, seasons: Vec<SeasonSummary>, planned: usize, seats: usize) -> PersistSummary {
        let season_id = seasons
            .first()
            .map(|season| season.season_id.clone())
            .unwrap_or_default();
        PersistSummary {
            world_id: self.world_id.clone(),
            season_id,
            clubs: self.club_ids.len(),
            players: self.inserted_players.len(),
            contracts: self.inserted_contracts.len(),
            fixtures: seasons.iter().map(|season| season.fixtures).sum(),
            match_results: seasons.iter().map(|season| season.match_results).sum(),
            standings: seasons.iter().map(|season| season.standings).sum(),
            transfers: seasons.iter().map(|season| season.transfers).sum(),
            availability: seasons.iter().map(|season| season.availability).sum(),
            brackets: seasons.iter().map(|season| season.brackets).sum(),
            seats,
            planned_seasons: planned,
            persisted_seasons: seasons.len(),
            seasons,
        }
    }
}

/// Stable fixture key from the season, round, leg and club ids.
fn fixture_key(season_index: usize, matched: &PlayedMatch) -> String {
    fixture_key_parts(
        season_index,
        matched.round,
        matched.leg,
        &matched.home_club,
        &matched.away_club,
    )
}

/// Stable fixture key from its season, round, leg and club demo ids.
fn fixture_key_parts(
    season_index: usize,
    round: i32,
    leg: i16,
    home_club: &str,
    away_club: &str,
) -> String {
    format!("s{season_index}:{round}:{leg}:{home_club}:{away_club}")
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

/// Season start date for a given calendar year.
fn season_start(year: i32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, 1, 10).expect("valid season start")
}

/// Season end date for a given calendar year.
fn season_end(year: i32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, 5, 31).expect("valid season end")
}

/// Contract signing date for a given season year.
fn contract_signed_on(year: i32) -> NaiveDate {
    season_start(year) - Duration::days(30)
}

/// Materialises a match date from its matchday, keeping Liguilla rounds after
/// the league calendar.
fn fixture_date(season_start: NaiveDate, round: i32, max_league_round: i32) -> NaiveDate {
    let offset = if round >= 100 {
        max_league_round.saturating_add(round - 100)
    } else {
        (round - 1).max(0)
    };
    season_start + Duration::days(i64::from(offset) * DAYS_PER_ROUND)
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
