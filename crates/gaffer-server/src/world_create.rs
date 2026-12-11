//! `world.create`: starts a new game from the catalog seed.
//!
//! The endpoint is the write side of the data pack: it reads `catalog/seed/`
//! (or `OPENGAFFER_CATALOG_DIR`), selects the tier-1 Liga MX clubs with their
//! senior squads, and writes a complete unplayed world: clubs, players, active
//! contracts, one scheduled `Apertura 2026` season, its single round-robin
//! calendar generated with `gaffer-rules`, one AI seat per club and the host
//! lease for the creating session. No match is simulated and no standings row
//! is written, so the world is immediately playable through `world.advance`.
//!
//! Creation is deterministic for the same catalog and seed: entity ids are the
//! catalog ULIDs and the season/fixture ids are derived from the world id with
//! SHA-256. Each call still gets a fresh world id, so two creates never share a
//! world.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{Duration, NaiveDate};
use gaffer_catalog::{
    AgeGroup, CatalogError, Club, CompetitionKind, ContractSeed, DataPack, Person, PersonKind,
    Position as CatalogPosition, Team,
};
use gaffer_db::{Club as DbClub, Database, NewClub, NewContract, NewFixture, NewPlayer, NewSeason};
use gaffer_rules::{Fixture as ScheduledFixture, Legs, PhaseFormat, TeamId, round_robin};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use ulid::Ulid;

use crate::service::RequestError;

/// Request methods served by this module.
pub const METHODS: &[&str] = &["world.create"];

/// Environment variable that overrides the data pack location.
pub const CATALOG_DIR_ENV: &str = "OPENGAFFER_CATALOG_DIR";

/// Default data pack location, relative to the workspace root.
const DEFAULT_CATALOG_DIR: &str = "catalog/seed";

/// Competition slug of the league the first world is built from.
const LIGA_MX_SLUG: &str = "liga_mx";

/// Name and calendar of the first season.
const SEASON_NAME: &str = "Apertura 2026";
const SEASON_STARTS_ON: &str = "2026-07-01";
const SEASON_ENDS_ON: &str = "2026-12-31";
const DAYS_PER_ROUND: i64 = 7;

/// Players the engine needs per side, mirrored from `world.advance`.
const MIN_SQUAD: usize = 11;

/// Free agents inserted next to the contracted senior squads.
///
/// They come from catalog players outside every senior squad (u21/u19 people),
/// so `players.search` with `free_agents = true` always has candidates and a
/// human club can sign immediately on a fresh world.
const FREE_AGENT_TARGET: usize = 24;

/// Lease lifetime granted to the creating session.
const HOST_LEASE_TTL_SECONDS: i64 = 300;

/// Timestamp (2026-07-01T00:00:00Z) encoded in derived ULIDs.
///
/// Using a fixed instant keeps `derived_id` deterministic while producing
/// ULIDs that sort with the season instead of at the Unix epoch.
const DERIVED_ID_TIMESTAMP_MS: u64 = 1_782_864_000_000;

/// How many cents make one Mexican peso.
const PESOS_TO_CENTS: u64 = 100;

/// Wage headroom enforced over the initial senior wage bill.
///
/// `125` keeps a 25% cushion so every pack, even one with stale budgets, is
/// playable through `transfers.sign` and `world.ai_market`.
const WAGE_HEADROOM_PERCENT: i64 = 125;

/// Returns whether `name` is a world-creation request method.
pub fn is_method(name: &str) -> bool {
    METHODS.contains(&name)
}

/// Answers a world-creation request.
pub async fn handle(db: &Database, name: &str, args: &Value) -> Result<Value, RequestError> {
    match name {
        "world.create" => world_create(db, args).await,
        other => Err(RequestError::Internal(format!(
            "request method not routed: {other}"
        ))),
    }
}

/// Creates a new, unplayed world for the authenticated session.
async fn world_create(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let (session, _account) = crate::session::authenticate(db, required_token(args)?).await?;

    let name = name_arg(args)?;
    let seed = seed_arg(args)?;

    let catalog_dir = resolve_catalog_dir();
    let pack = gaffer_catalog::load_data_pack(&catalog_dir).map_err(catalog_error)?;
    let seed = seed.unwrap_or(pack.manifest.seed);

    // Build and validate every row before touching PostgreSQL, so a bad pack
    // never leaves a half-created world behind.
    let plan = build_plan(&pack, seed)?;

    let world_id = Ulid::new().to_string();
    db.create_world_if_missing(&world_id, &name).await?;

    let outcome = async {
        sqlx::query("UPDATE control.worlds SET status = 'running' WHERE id = $1")
            .bind(&world_id)
            .execute(db.pool())
            .await?;

        persist_world(db, &world_id, &plan, &session.id).await
    }
    .await;

    match outcome {
        Ok(created) => {
            crate::events::emit(
                db,
                &world_id,
                "world.created",
                json!({
                    "name": name,
                    "seed": seed,
                    "season_id": &created.season_id,
                    "clubs": created.clubs,
                    "players": created.players,
                    "fixtures": created.fixtures,
                }),
            )
            .await;

            Ok(json!({
                "world_id": world_id,
                "season_id": created.season_id,
                "name": name,
                "clubs": created.clubs,
                "players": created.players,
                "free_agents": created.free_agents,
                "fixtures": created.fixtures,
                "seats": created.seats,
                "host_epoch": created.host_epoch,
                "objectives": created.objectives,
            }))
        }
        Err(error) => {
            // All world tables cascade from control.worlds.
            let _ = sqlx::query("DELETE FROM control.worlds WHERE id = $1")
                .bind(&world_id)
                .execute(db.pool())
                .await;
            Err(error)
        }
    }
}

/// Resolves the data pack directory.
///
/// Order: `OPENGAFFER_CATALOG_DIR`, `catalog/seed` from the current directory,
/// then the workspace copy next to this crate (useful for `cargo test`).
fn resolve_catalog_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os(CATALOG_DIR_ENV) {
        return PathBuf::from(dir);
    }

    let cwd = PathBuf::from(DEFAULT_CATALOG_DIR);
    if cwd.is_dir() {
        return cwd;
    }

    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../catalog/seed");
    if workspace.is_dir() {
        return workspace;
    }

    cwd
}

/// Maps a loader failure to the protocol error codes.
fn catalog_error(error: CatalogError) -> RequestError {
    match &error {
        CatalogError::MissingFile { .. } => RequestError::catalog_missing(error.to_string()),
        CatalogError::Io { source, .. } if source.kind() == io::ErrorKind::NotFound => {
            RequestError::catalog_missing(error.to_string())
        }
        _ => RequestError::catalog_invalid(error.to_string()),
    }
}

// ── planning ───────────────────────────────────────────────────────────────

/// Everything needed to persist a world, built without database access.
struct WorldPlan {
    competition_id: String,
    seed: i64,
    starts_on: NaiveDate,
    ends_on: NaiveDate,
    clubs: Vec<PlannedClub>,
    free_agents: Vec<PlannedPlayer>,
    fixtures: Vec<PlannedFixture>,
}

struct PlannedClub {
    id: String,
    name: String,
    short_name: String,
    budget_cents: i64,
    wage_budget_cents: i64,
    reputation: i32,
    players: Vec<PlannedPlayer>,
}

struct PlannedPlayer {
    id: String,
    name: String,
    birth_date: NaiveDate,
    position: &'static str,
    ability: i16,
    potential: i16,
    /// Active contract; `None` for a free agent.
    contract: Option<PlannedContract>,
}

struct PlannedContract {
    id: String,
    wage_cents: i64,
    years_remaining: i16,
    signed_on: NaiveDate,
    expires_on: NaiveDate,
}

struct PlannedFixture {
    round: i32,
    leg: i16,
    home: String,
    away: String,
    match_date: NaiveDate,
}

fn build_plan(pack: &DataPack, seed: u64) -> Result<WorldPlan, RequestError> {
    let seed = i64::try_from(seed)
        .map_err(|_| RequestError::invalid_args("`seed` must fit in a signed 64-bit integer"))?;

    let liga = pack
        .competitions
        .iter()
        .find(|competition| {
            competition.slug == LIGA_MX_SLUG
                && competition.tier == 1
                && competition.kind == CompetitionKind::League
        })
        .ok_or_else(|| {
            RequestError::catalog_invalid("catalog has no tier-1 Liga MX league competition")
        })?;

    let legs = league_legs(liga)?;

    let clubs = selected_clubs(pack, liga)?;
    if clubs.len() < 2 {
        return Err(RequestError::catalog_invalid(format!(
            "Liga MX needs at least two tier-1 clubs, the catalog has {}",
            clubs.len()
        )));
    }

    let mut planned_clubs = Vec::with_capacity(clubs.len());
    for (club, team) in &clubs {
        planned_clubs.push(plan_club(pack, club, team)?);
    }

    let free_agents = plan_free_agents(pack, seed)?;

    let starts_on = parse_date(SEASON_STARTS_ON, "season start")?;
    let ends_on = parse_date(SEASON_ENDS_ON, "season end")?;

    let teams: Vec<TeamId> = clubs
        .iter()
        .map(|(club, _team)| TeamId::new(club.id.clone()))
        .collect();
    let schedule = round_robin(&teams, legs).map_err(|error| {
        RequestError::catalog_invalid(format!("cannot schedule Liga MX fixtures: {error}"))
    })?;
    let fixtures = schedule
        .into_iter()
        .map(|fixture| plan_fixture(fixture, starts_on))
        .collect();

    Ok(WorldPlan {
        competition_id: liga.id.clone(),
        seed,
        starts_on,
        ends_on,
        clubs: planned_clubs,
        free_agents,
        fixtures,
    })
}

/// Picks deterministic free agents from players outside every senior squad.
///
/// Ordering by `SHA-256(seed | person_id)` makes the selection stable for a
/// catalog and seed without touching the catalog checksum; ids stay the
/// catalog person ULIDs.
fn plan_free_agents(pack: &DataPack, seed: i64) -> Result<Vec<PlannedPlayer>, RequestError> {
    let senior_teams: HashSet<&str> = pack
        .teams
        .iter()
        .filter(|team| team.age_group == AgeGroup::Senior)
        .map(|team| team.id.as_str())
        .collect();

    let used: HashSet<&str> = pack
        .contracts
        .iter()
        .filter(|contract| senior_teams.contains(contract.team_id.as_str()))
        .map(|contract| contract.person_id.as_str())
        .collect();

    let mut candidates: Vec<&Person> = pack
        .people
        .iter()
        .filter(|person| person.kind == PersonKind::Player)
        .filter(|person| !used.contains(person.id.as_str()))
        .collect();

    candidates.sort_by(|left, right| {
        free_agent_rank(seed, &left.id)
            .cmp(&free_agent_rank(seed, &right.id))
            .then_with(|| left.id.cmp(&right.id))
    });
    candidates.truncate(FREE_AGENT_TARGET);

    candidates.into_iter().map(plan_free_agent).collect()
}

/// Deterministic selection rank for one free-agent candidate.
fn free_agent_rank(seed: i64, person_id: &str) -> [u8; 16] {
    let digest = Sha256::digest(format!("{seed}|free-agent|{person_id}").as_bytes());
    let mut rank = [0u8; 16];
    rank.copy_from_slice(&digest[..16]);
    rank
}

/// Reads the legs of the Liga MX regular phase.
fn league_legs(liga: &gaffer_catalog::Competition) -> Result<Legs, RequestError> {
    let phase = liga
        .definition
        .phases
        .iter()
        .find(|phase| phase.id.as_str() == "regular")
        .or_else(|| {
            liga.definition
                .phases
                .iter()
                .find(|phase| matches!(phase.format, PhaseFormat::League { .. }))
        })
        .ok_or_else(|| {
            RequestError::catalog_invalid("the Liga MX definition has no league phase")
        })?;

    match &phase.format {
        PhaseFormat::League { legs, .. } => Ok(*legs),
        other => Err(RequestError::catalog_invalid(format!(
            "the Liga MX regular phase is not a league: {other:?}"
        ))),
    }
}

/// Picks the senior Liga MX team of every tier-1 club, in pack order.
fn selected_clubs<'a>(
    pack: &'a DataPack,
    liga: &gaffer_catalog::Competition,
) -> Result<Vec<(&'a Club, &'a Team)>, RequestError> {
    let mut selected: Vec<(&Club, &Team)> = Vec::new();

    for team in &pack.teams {
        if team.age_group != AgeGroup::Senior
            || !team.active
            || !team.competition_ids.iter().any(|id| id == &liga.id)
        {
            continue;
        }

        let club = pack
            .clubs
            .iter()
            .find(|club| club.id == team.club_id)
            .ok_or_else(|| {
                RequestError::catalog_invalid(format!(
                    "team `{}` references unknown club `{}`",
                    team.id, team.club_id
                ))
            })?;

        if club.tier != 1 {
            continue;
        }
        if selected.iter().any(|(known, _)| known.id == club.id) {
            continue;
        }

        selected.push((club, team));
    }

    Ok(selected)
}

/// Builds a club and its senior squad from the pack.
fn plan_club(pack: &DataPack, club: &Club, team: &Team) -> Result<PlannedClub, RequestError> {
    let contracts: Vec<&ContractSeed> = pack
        .contracts
        .iter()
        .filter(|contract| contract.team_id == team.id)
        .collect();

    let mut players = Vec::with_capacity(contracts.len());
    for contract in contracts {
        if contract.club_id != club.id {
            return Err(RequestError::catalog_invalid(format!(
                "contract `{}` places a player of team `{}` at club `{}`, not `{}`",
                contract.id, team.id, contract.club_id, club.id
            )));
        }

        let person = pack
            .people
            .iter()
            .find(|person| person.id == contract.person_id)
            .ok_or_else(|| {
                RequestError::catalog_invalid(format!(
                    "contract `{}` references unknown person `{}`",
                    contract.id, contract.person_id
                ))
            })?;

        if person.kind != PersonKind::Player {
            return Err(RequestError::catalog_invalid(format!(
                "person `{}` is not a player",
                person.id
            )));
        }

        players.push(plan_player(person, contract)?);
    }

    if players.len() < MIN_SQUAD {
        return Err(RequestError::catalog_invalid(format!(
            "club `{}` has {} senior players, at least {MIN_SQUAD} are required",
            club.id,
            players.len()
        )));
    }

    // Hardening: a stale pack may ship a ceiling below the squad it also
    // ships. The active senior wage bill is the ground truth, so the created
    // world never starts over its ceiling.
    let initial_wages = players.iter().fold(0i64, |total, player| {
        let wage = player
            .contract
            .as_ref()
            .map_or(0, |contract| contract.wage_cents);
        total.saturating_add(wage)
    });
    let enforced_ceiling = initial_wages
        .saturating_mul(WAGE_HEADROOM_PERCENT)
        .saturating_div(100);
    let wage_budget_cents = pesos_to_cents(club.wage_budget)?.max(enforced_ceiling);

    Ok(PlannedClub {
        id: club.id.clone(),
        name: club.name.clone(),
        short_name: club.short_name.clone(),
        budget_cents: pesos_to_cents(club.transfer_budget)?,
        wage_budget_cents,
        reputation: i32::from(club.reputation),
        players,
    })
}

fn plan_player(person: &Person, contract: &ContractSeed) -> Result<PlannedPlayer, RequestError> {
    Ok(PlannedPlayer {
        id: person.id.clone(),
        name: format!("{} {}", person.first_name, person.last_name),
        birth_date: parse_date(&person.birth_date, "birth date")?,
        position: db_position(person.position),
        ability: i16::from(person.ability),
        potential: i16::from(person.potential),
        contract: Some(PlannedContract {
            id: contract.id.clone(),
            wage_cents: pesos_to_cents(contract.wage)?,
            years_remaining: i16::from(contract.years),
            signed_on: parse_date(&contract.start_date, "contract start")?,
            expires_on: parse_date(&contract.end_date, "contract end")?,
        }),
    })
}

fn plan_free_agent(person: &Person) -> Result<PlannedPlayer, RequestError> {
    Ok(PlannedPlayer {
        id: person.id.clone(),
        name: format!("{} {}", person.first_name, person.last_name),
        birth_date: parse_date(&person.birth_date, "birth date")?,
        position: db_position(person.position),
        ability: i16::from(person.ability),
        potential: i16::from(person.potential),
        contract: None,
    })
}

/// Maps a detail position to the four values stored in `world.players`.
fn db_position(position: CatalogPosition) -> &'static str {
    match position {
        CatalogPosition::Gk => "goalkeeper",
        CatalogPosition::Cb | CatalogPosition::Lb | CatalogPosition::Rb => "defender",
        CatalogPosition::Dm | CatalogPosition::Cm | CatalogPosition::Am => "midfielder",
        CatalogPosition::Lw | CatalogPosition::Rw | CatalogPosition::St => "forward",
    }
}

/// Spreads the regular phase over weekly matchdays starting at the season start.
fn plan_fixture(fixture: ScheduledFixture, starts_on: NaiveDate) -> PlannedFixture {
    let offset = i64::from(fixture.round.saturating_sub(1)) * DAYS_PER_ROUND;

    PlannedFixture {
        round: i32::try_from(fixture.round).unwrap_or(i32::MAX),
        leg: i16::from(fixture.leg),
        home: fixture.home.into_string(),
        away: fixture.away.into_string(),
        match_date: starts_on + Duration::days(offset),
    }
}

// ── persistence ────────────────────────────────────────────────────────────

struct CreatedWorld {
    season_id: String,
    clubs: usize,
    players: usize,
    free_agents: usize,
    fixtures: usize,
    seats: usize,
    host_epoch: i64,
    objectives: usize,
}

async fn persist_world(
    db: &Database,
    world_id: &str,
    plan: &WorldPlan,
    session_id: &str,
) -> Result<CreatedWorld, RequestError> {
    let mut players = 0usize;
    let mut inserted_clubs: Vec<DbClub> = Vec::with_capacity(plan.clubs.len());

    for club in &plan.clubs {
        inserted_clubs.push(
            db.insert_club(
                world_id,
                &NewClub {
                    id: club.id.clone(),
                    name: club.name.clone(),
                    short_name: club.short_name.clone(),
                    budget_cents: club.budget_cents,
                    wage_budget_cents: club.wage_budget_cents,
                    reputation: club.reputation,
                },
            )
            .await?,
        );

        for player in &club.players {
            db.insert_player(
                world_id,
                &NewPlayer {
                    id: player.id.clone(),
                    name: player.name.clone(),
                    birth_date: player.birth_date,
                    position: player.position.to_owned(),
                    ability: player.ability,
                    potential: player.potential,
                },
            )
            .await?;

            if let Some(contract) = &player.contract {
                db.insert_contract(
                    world_id,
                    &NewContract {
                        id: contract.id.clone(),
                        player_id: player.id.clone(),
                        club_id: club.id.clone(),
                        wage_cents: contract.wage_cents,
                        years_remaining: contract.years_remaining,
                        signed_on: contract.signed_on,
                        expires_on: contract.expires_on,
                        active: true,
                    },
                )
                .await?;

                players += 1;
            }
        }
    }

    let mut free_agents = 0usize;
    for player in &plan.free_agents {
        db.insert_player(
            world_id,
            &NewPlayer {
                id: player.id.clone(),
                name: player.name.clone(),
                birth_date: player.birth_date,
                position: player.position.to_owned(),
                ability: player.ability,
                potential: player.potential,
            },
        )
        .await?;

        free_agents += 1;
    }

    let season_id = derived_id(&format!("{world_id}|season|{SEASON_NAME}"));
    db.create_season(
        world_id,
        &NewSeason {
            id: season_id.clone(),
            competition_id: plan.competition_id.clone(),
            edition_id: None,
            name: SEASON_NAME.to_owned(),
            status: "scheduled".to_owned(),
            seed: plan.seed,
            starts_on: plan.starts_on,
            ends_on: plan.ends_on,
        },
    )
    .await?;

    let objectives =
        crate::board::create_season_objectives(db, world_id, &season_id, &inserted_clubs).await?;

    for fixture in &plan.fixtures {
        let id = derived_id(&format!(
            "{world_id}|{season_id}|fixture|{}|{}|{}|{}",
            fixture.round, fixture.leg, fixture.home, fixture.away
        ));

        db.insert_fixture(
            world_id,
            &NewFixture {
                id,
                season_id: season_id.clone(),
                round: fixture.round,
                leg: fixture.leg,
                home_club_id: fixture.home.clone(),
                away_club_id: fixture.away.clone(),
                match_date: fixture.match_date,
                status: "scheduled".to_owned(),
            },
        )
        .await?;
    }

    let seats = usize::try_from(db.ensure_seats_for_world(world_id).await?).unwrap_or(0);
    let lease = db
        .acquire_lease(
            world_id,
            session_id,
            Duration::seconds(HOST_LEASE_TTL_SECONDS),
        )
        .await?;

    Ok(CreatedWorld {
        season_id,
        clubs: plan.clubs.len(),
        players,
        free_agents,
        fixtures: plan.fixtures.len(),
        seats,
        host_epoch: lease.epoch,
        objectives,
    })
}

// ── helpers ────────────────────────────────────────────────────────────────

/// Builds a deterministic ULID from arbitrary content.
///
/// The timestamp is fixed at [`DERIVED_ID_TIMESTAMP_MS`] and the 128 random
/// bits are the first 16 bytes of the SHA-256 digest, so the same key always
/// yields the same ULID.
fn derived_id(key: &str) -> String {
    let digest = Sha256::digest(key.as_bytes());
    let mut random = [0u8; 16];
    random.copy_from_slice(&digest[..16]);
    Ulid::from_parts(DERIVED_ID_TIMESTAMP_MS, u128::from_be_bytes(random)).to_string()
}

fn pesos_to_cents(pesos: u64) -> Result<i64, RequestError> {
    pesos
        .checked_mul(PESOS_TO_CENTS)
        .and_then(|cents| i64::try_from(cents).ok())
        .ok_or_else(|| {
            RequestError::catalog_invalid(format!("amount {pesos} pesos does not fit in cents"))
        })
}

fn parse_date(value: &str, what: &str) -> Result<NaiveDate, RequestError> {
    NaiveDate::parse_from_str(value, "%Y-%m-%d").map_err(|error| {
        RequestError::catalog_invalid(format!("invalid {what} `{value}`: {error}"))
    })
}

fn name_arg(args: &Value) -> Result<String, RequestError> {
    match args.get("name").and_then(Value::as_str).map(str::trim) {
        Some(name) if !name.is_empty() && name.chars().count() <= 80 => Ok(name.to_owned()),
        _ => Err(RequestError::invalid_args(
            "`name` must be a non-empty string of at most 80 characters",
        )),
    }
}

fn seed_arg(args: &Value) -> Result<Option<u64>, RequestError> {
    match args.get("seed") {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .map(Some)
            .ok_or_else(|| RequestError::invalid_args("`seed` must be a non-negative integer")),
    }
}

fn required_token(args: &Value) -> Result<&str, RequestError> {
    match args.get("token").and_then(Value::as_str) {
        Some(token) if !token.trim().is_empty() => Ok(token),
        _ => Err(RequestError::unauthorized("a session token is required")),
    }
}
