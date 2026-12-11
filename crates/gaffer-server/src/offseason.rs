//! Host-only offseason command: `world.offseason`.
//!
//! Closes a finished season and rolls the world into the next one. The caller
//! must present a live session token and own the world's host lease, exactly
//! like [`crate::advance::is_method`]'s `world.advance`.
//!
//! The offseason is deterministic for the same world, season and seed:
//!
//! 1. The final table and champion are rebuilt from the season's results.
//! 2. Active contracts lose one year; expired contracts are deactivated and
//!    their players become free agents. Clubs then re-sign their best expiring
//!    players with fresh contracts until they reach a workable squad floor or
//!    run out of wage budget.
//! 3. Players develop: youngsters improve toward their potential and veterans
//!    decline. Ability stays in `1..=100` and potential never falls below it.
//! 4. Every club promotes two to four 16-18 year olds on three-year contracts.
//! 5. Prize money is added by final position and wage ceilings are topped up so
//!    budgets never go negative.
//! 6. A new scheduled season is created with a round-robin fixture list built by
//!    [`gaffer_rules::round_robin`] using the same clubs.
//!
//! Every write happens inside one transaction, so a failure cannot leave a
//! season without its fixtures or a half-applied offseason behind.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;

use chrono::{Datelike, NaiveDate};
use gaffer_db::{
    Club, Contract, Database, Fixture, NewLedgerEntry, Player, SeasonResult, ledger_entry_id,
};
use gaffer_rules::{Legs, TeamId, round_robin};
use serde_json::{Value, json};
use ulid::Ulid;

use crate::service::RequestError;

/// Request methods served by this module.
pub const METHODS: &[&str] = &["world.offseason"];

/// First round reserved for knockout (Liguilla) fixtures. League matchdays use
/// rounds `< 100`; a knockout-only season counts every result.
const KNOCKOUT_ROUND_START: i32 = 100;

/// Workable squad floor after expiries and youth intake.
const SQUAD_FLOOR: usize = 16;
/// Goalkeeper floor after expiries and youth intake.
const GOALKEEPER_FLOOR: usize = 2;

/// Prize money awarded per position, in cents. The champion earns
/// `clubs * PRIZE_PER_POSITION_CENTS`.
const PRIZE_PER_POSITION_CENTS: i64 = 250_000;

/// Youth intake contract length in years.
const YOUTH_CONTRACT_YEARS: i32 = 3;
/// Weekly youth wage in cents.
const YOUTH_WAGE_CENTS: i64 = 40_000;
/// Renewal contract length in years.
const RENEWAL_CONTRACT_YEARS: i32 = 2;

/// Positions in canonical order, used by the youth intake.
const POSITIONS: [&str; 4] = ["goalkeeper", "defender", "midfielder", "forward"];

/// Returns whether `name` is an offseason request method.
pub fn is_method(name: &str) -> bool {
    METHODS.contains(&name)
}

/// Answers an offseason request.
pub async fn handle(db: &Database, name: &str, args: &Value) -> Result<Value, RequestError> {
    match name {
        "world.offseason" => world_offseason(db, args).await,
        other => Err(RequestError::Internal(format!(
            "request method not routed: {other}"
        ))),
    }
}

async fn world_offseason(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_str(args, "world_id")?;
    let season_id = required_str(args, "season_id")?;

    let (session, _account) = crate::session::authenticate(db, required_token(args)?).await?;

    let world_exists: Option<String> =
        sqlx::query_scalar("SELECT id FROM control.worlds WHERE id = $1")
            .bind(world_id)
            .fetch_optional(db.pool())
            .await?;
    if world_exists.is_none() {
        return Err(RequestError::not_found(format!(
            "world not found: {world_id}"
        )));
    }

    let season = db
        .load_season(world_id, season_id)
        .await?
        .ok_or_else(|| RequestError::not_found(format!("season not found: {season_id}")))?;

    // Same host lease gate as `world.advance`.
    crate::session::ensure_host_lease(db, world_id, &session.id).await?;

    let unplayed = db.list_unplayed_fixtures(world_id, season_id).await?;
    if !unplayed.is_empty() {
        return Err(RequestError::season_not_finished(format!(
            "season has {} unplayed fixtures: {season_id}",
            unplayed.len()
        )));
    }

    if season.status == "finished" {
        return Err(RequestError::invalid_args(format!(
            "season is already finished: {season_id}"
        )));
    }

    let clubs = db.list_clubs(world_id).await?;
    if clubs.len() < 2 {
        return Err(RequestError::Internal(format!(
            "world {world_id} needs at least two clubs to schedule a season"
        )));
    }

    let fixtures = db.list_fixtures(world_id, season_id).await?;
    let results = db.list_season_results(world_id, season_id).await?;
    let table = compute_table(&fixtures, &results);
    let closing_positions: HashMap<String, i32> = table
        .iter()
        .map(|row| (row.club_id.clone(), row.position))
        .collect();
    let closed_objectives = db.list_board_objectives(world_id, season_id).await?;
    let players = load_players(db, world_id).await?;
    let contracts = load_active_contracts(db, world_id).await?;

    let next_year = season.starts_on.year() + 1;
    let next_name = next_season_name(&season.name, next_year);
    let next_starts = add_years(season.starts_on, 1);
    let mut next_ends = add_years(season.ends_on, 1).max(next_starts);
    let next_seed = next_season_seed(season.seed, next_year);
    let next_id = stable_id(
        &format!("next-season|{world_id}|{season_id}"),
        date_timestamp_ms(next_starts),
    );

    let players_by_id: HashMap<String, &Player> = players
        .iter()
        .map(|player| (player.id.clone(), player))
        .collect();
    let club_names: HashMap<String, String> = clubs
        .iter()
        .map(|club| (club.id.clone(), club.name.clone()))
        .collect();

    let youth = plan_youth(&clubs, world_id, season_id, season.seed, next_starts);
    let contracts = plan_contracts(
        &clubs,
        &contracts,
        &players_by_id,
        &youth,
        world_id,
        season_id,
        next_starts,
    );
    let development = plan_development(&players, &contracts, season.ends_on);
    let finances = plan_finances(&clubs, &table, &contracts, &youth);

    let mut teams: Vec<TeamId> = clubs
        .iter()
        .map(|club| TeamId::new(club.id.clone()))
        .collect();
    teams.sort_by(|left, right| left.as_str().cmp(right.as_str()));
    let schedule = round_robin(&teams, Legs::Single)
        .map_err(|error| RequestError::Internal(format!("fixture generation failed: {error}")))?;

    let next_fixtures = plan_fixtures(&schedule, &next_id, next_starts, world_id, season_id);
    if let Some(last) = next_fixtures.iter().map(|fixture| fixture.match_date).max() {
        next_ends = next_ends.max(last);
    }

    let digest = offseason_digest(
        &season,
        &table,
        &contracts,
        &youth,
        &development,
        &finances,
        &next_name,
        next_seed,
        next_fixtures.len(),
    );

    let mut tx = db.pool().begin().await?;

    sqlx::query("UPDATE world.seasons SET status = 'finished' WHERE world_id = $1 AND id = $2")
        .bind(world_id)
        .bind(season_id)
        .execute(&mut *tx)
        .await?;

    for row in &table {
        sqlx::query(
            "INSERT INTO world.standings
             (world_id, season_id, club_id, played, won, drawn, lost,
              goals_for, goals_against, points, \"position\")
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
             ON CONFLICT (world_id, season_id, club_id) DO UPDATE
             SET played = EXCLUDED.played,
                 won = EXCLUDED.won,
                 drawn = EXCLUDED.drawn,
                 lost = EXCLUDED.lost,
                 goals_for = EXCLUDED.goals_for,
                 goals_against = EXCLUDED.goals_against,
                 points = EXCLUDED.points,
                 \"position\" = EXCLUDED.\"position\"",
        )
        .bind(world_id)
        .bind(season_id)
        .bind(&row.club_id)
        .bind(row.played)
        .bind(row.won)
        .bind(row.drawn)
        .bind(row.lost)
        .bind(row.goals_for)
        .bind(row.goals_against)
        .bind(row.points)
        .bind(row.position)
        .execute(&mut *tx)
        .await?;
    }

    for change in &development.changes {
        sqlx::query(
            "UPDATE world.players SET ability = $3, potential = $4
             WHERE world_id = $1 AND id = $2",
        )
        .bind(world_id)
        .bind(&change.player_id)
        .bind(change.to)
        .bind(change.potential_to)
        .execute(&mut *tx)
        .await?;
    }

    for contract in &contracts.updates {
        sqlx::query(
            "UPDATE world.contracts SET years_remaining = $3, active = $4
             WHERE world_id = $1 AND id = $2",
        )
        .bind(world_id)
        .bind(&contract.id)
        .bind(contract.years_remaining)
        .bind(contract.active)
        .execute(&mut *tx)
        .await?;
    }

    for renewal in &contracts.renewals {
        sqlx::query(
            "INSERT INTO world.contracts
             (world_id, id, player_id, club_id, wage_cents, years_remaining,
              signed_on, expires_on, active)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, TRUE)",
        )
        .bind(world_id)
        .bind(&renewal.id)
        .bind(&renewal.player_id)
        .bind(&renewal.club_id)
        .bind(renewal.wage_cents)
        .bind(renewal.years_remaining)
        .bind(renewal.signed_on)
        .bind(renewal.expires_on)
        .execute(&mut *tx)
        .await?;
    }

    for signing in &youth {
        sqlx::query(
            "INSERT INTO world.players
             (world_id, id, name, birth_date, \"position\", ability, potential)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(world_id)
        .bind(&signing.player_id)
        .bind(&signing.name)
        .bind(signing.birth_date)
        .bind(&signing.position)
        .bind(signing.ability)
        .bind(signing.potential)
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            "INSERT INTO world.contracts
             (world_id, id, player_id, club_id, wage_cents, years_remaining,
              signed_on, expires_on, active)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, TRUE)",
        )
        .bind(world_id)
        .bind(&signing.contract_id)
        .bind(&signing.player_id)
        .bind(&signing.club_id)
        .bind(YOUTH_WAGE_CENTS)
        .bind(i16::try_from(YOUTH_CONTRACT_YEARS).unwrap_or(i16::MAX))
        .bind(next_starts)
        .bind(add_years(next_starts, YOUTH_CONTRACT_YEARS))
        .execute(&mut *tx)
        .await?;
    }

    for finance in &finances {
        sqlx::query(
            "UPDATE world.clubs SET budget_cents = $3, wage_budget_cents = $4
             WHERE world_id = $1 AND id = $2",
        )
        .bind(world_id)
        .bind(&finance.club_id)
        .bind(finance.budget_cents)
        .bind(finance.wage_budget_cents)
        .execute(&mut *tx)
        .await?;

        // Record the prize as a ledger row for the season that earned it. The
        // budget update above already includes it; the row explains the move.
        if finance.prize_cents > 0 {
            let entry = NewLedgerEntry {
                id: ledger_entry_id(&format!(
                    "prize|{world_id}|{season_id}|{}|{}",
                    finance.club_id, finance.prize_cents
                )),
                club_id: finance.club_id.clone(),
                season_id: season_id.to_owned(),
                entry_kind: "prize".to_owned(),
                amount_cents: finance.prize_cents,
                fixture_id: None,
                description: format!("Prize money for position {}", finance.position),
            };
            sqlx::query(
                "INSERT INTO world.club_ledger
                 (world_id, id, club_id, season_id, entry_kind, amount_cents,
                  fixture_id, description)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            )
            .bind(world_id)
            .bind(&entry.id)
            .bind(&entry.club_id)
            .bind(&entry.season_id)
            .bind(&entry.entry_kind)
            .bind(entry.amount_cents)
            .bind(entry.fixture_id.as_deref())
            .bind(&entry.description)
            .execute(&mut *tx)
            .await?;
        }
    }

    sqlx::query(
        "INSERT INTO world.seasons
         (world_id, id, competition_id, edition_id, name, status, seed, starts_on, ends_on)
         VALUES ($1, $2, $3, $4, $5, 'scheduled', $6, $7, $8)",
    )
    .bind(world_id)
    .bind(&next_id)
    .bind(&season.competition_id)
    .bind(season.edition_id.as_deref())
    .bind(&next_name)
    .bind(next_seed)
    .bind(next_starts)
    .bind(next_ends)
    .execute(&mut *tx)
    .await?;

    let objectives = crate::board::roll_season_objectives(
        &mut tx,
        world_id,
        season_id,
        &next_id,
        &clubs,
        &closing_positions,
        &closed_objectives,
    )
    .await?;

    for fixture in &next_fixtures {
        sqlx::query(
            "INSERT INTO world.fixtures
             (world_id, id, season_id, \"round\", leg, home_club_id, away_club_id,
              match_date, status)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 'scheduled')",
        )
        .bind(world_id)
        .bind(&fixture.id)
        .bind(&next_id)
        .bind(fixture.round)
        .bind(fixture.leg)
        .bind(&fixture.home_club_id)
        .bind(&fixture.away_club_id)
        .bind(fixture.match_date)
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;

    crate::events::emit(
        db,
        world_id,
        "season.closed",
        json!({ "season_id": season_id, "next_season_id": &next_id }),
    )
    .await;
    crate::events::emit(
        db,
        world_id,
        "season.created",
        json!({
            "season_id": &next_id,
            "name": &next_name,
            "starts_on": next_starts,
            "ends_on": next_ends,
            "fixtures": next_fixtures.len(),
        }),
    )
    .await;

    Ok(json!({
        "world_id": world_id,
        "season_id": season_id,
        "finished": true,
        "champion": champion_value(&table, &club_names),
        "standings": table.iter().map(|row| standing_value(row, &club_names)).collect::<Vec<_>>(),
        "contracts": {
            "expired": contracts.expired.iter().map(|expired| json!({
                "contract_id": &expired.contract_id,
                "player_id": &expired.player_id,
                "player_name": &expired.player_name,
                "club_id": &expired.club_id,
                "club_name": club_names.get(&expired.club_id),
                "wage_cents": expired.wage_cents,
            })).collect::<Vec<_>>(),
            "renewed": contracts.renewals.iter().map(|renewal| json!({
                "contract_id": &renewal.id,
                "player_id": &renewal.player_id,
                "player_name": renewal.player_name,
                "club_id": &renewal.club_id,
                "club_name": club_names.get(&renewal.club_id),
                "years": renewal.years_remaining,
            })).collect::<Vec<_>>(),
        },
        "youth": youth.iter().map(|signing| json!({
            "player_id": &signing.player_id,
            "name": &signing.name,
            "club_id": &signing.club_id,
            "club_name": club_names.get(&signing.club_id),
            "age": signing.age,
            "position": &signing.position,
            "ability": signing.ability,
            "potential": signing.potential,
        })).collect::<Vec<_>>(),
        "development": {
            "best_improver": development.best.as_ref().map(|best| json!({
                "player_id": &best.player_id,
                "player_name": best.player_name,
                "club_id": best.club_id,
                "from": best.from,
                "to": best.to,
                "delta": best.to - best.from,
            })),
            "changes": development.changes.iter().map(|change| json!({
                "player_id": &change.player_id,
                "player_name": &change.player_name,
                "club_id": change.club_id,
                "from": change.from,
                "to": change.to,
                "delta": change.to - change.from,
            })).collect::<Vec<_>>(),
        },
        "finances": finances.iter().map(|finance| json!({
            "club_id": &finance.club_id,
            "club_name": club_names.get(&finance.club_id),
            "position": finance.position,
            "prize_cents": finance.prize_cents,
            "budget_cents": finance.budget_cents,
            "wage_budget_cents": finance.wage_budget_cents,
        })).collect::<Vec<_>>(),
        "next_season": {
            "id": &next_id,
            "name": &next_name,
            "status": "scheduled",
            "seed": next_seed,
            "starts_on": next_starts,
            "ends_on": next_ends,
            "fixtures": next_fixtures.len(),
        },
        "fixtures_created": next_fixtures.len(),
        "digest": digest,
        "objectives": objectives,
    }))
}

// ── table ──────────────────────────────────────────────────────────────────

/// Per-club standings accumulator.
#[derive(Debug, Default)]
struct Stats {
    played: i32,
    won: i32,
    drawn: i32,
    lost: i32,
    goals_for: i32,
    goals_against: i32,
    points: i32,
}

impl Stats {
    fn goal_difference(&self) -> i32 {
        self.goals_for - self.goals_against
    }
}

/// A final table row.
#[derive(Debug, Clone)]
struct TableRow {
    position: i32,
    club_id: String,
    played: i32,
    won: i32,
    drawn: i32,
    lost: i32,
    goals_for: i32,
    goals_against: i32,
    points: i32,
}

/// Rebuilds the final table from every result of the league phase.
fn compute_table(fixtures: &[Fixture], results: &[SeasonResult]) -> Vec<TableRow> {
    let has_league_rounds = fixtures
        .iter()
        .any(|fixture| fixture.round < KNOCKOUT_ROUND_START);
    let counts_for_table = |round: i32| !has_league_rounds || round < KNOCKOUT_ROUND_START;

    let mut table: BTreeMap<String, Stats> = BTreeMap::new();
    for fixture in fixtures {
        if !counts_for_table(fixture.round) {
            continue;
        }
        table.entry(fixture.home_club_id.clone()).or_default();
        table.entry(fixture.away_club_id.clone()).or_default();
    }
    for result in results {
        if !counts_for_table(result.round) {
            continue;
        }
        apply_result(
            &mut table,
            &result.home_club_id,
            &result.away_club_id,
            result.home_goals,
            result.away_goals,
        );
    }

    let mut rows: Vec<(String, Stats)> = table.into_iter().collect();
    rows.sort_by(|(left_club, left), (right_club, right)| {
        right
            .points
            .cmp(&left.points)
            .then_with(|| right.goal_difference().cmp(&left.goal_difference()))
            .then_with(|| right.goals_for.cmp(&left.goals_for))
            .then_with(|| left_club.cmp(right_club))
    });

    rows.into_iter()
        .enumerate()
        .map(|(index, (club_id, stats))| TableRow {
            position: i32::try_from(index + 1).unwrap_or(i32::MAX),
            club_id,
            played: stats.played,
            won: stats.won,
            drawn: stats.drawn,
            lost: stats.lost,
            goals_for: stats.goals_for,
            goals_against: stats.goals_against,
            points: stats.points,
        })
        .collect()
}

fn apply_result(
    table: &mut BTreeMap<String, Stats>,
    home_club_id: &str,
    away_club_id: &str,
    home_goals: i16,
    away_goals: i16,
) {
    let home_goals = i32::from(home_goals);
    let away_goals = i32::from(away_goals);

    let home = table.entry(home_club_id.to_owned()).or_default();
    home.played += 1;
    home.goals_for += home_goals;
    home.goals_against += away_goals;
    match home_goals.cmp(&away_goals) {
        std::cmp::Ordering::Greater => {
            home.won += 1;
            home.points += 3;
        }
        std::cmp::Ordering::Equal => {
            home.drawn += 1;
            home.points += 1;
        }
        std::cmp::Ordering::Less => home.lost += 1,
    }

    let away = table.entry(away_club_id.to_owned()).or_default();
    away.played += 1;
    away.goals_for += away_goals;
    away.goals_against += home_goals;
    match away_goals.cmp(&home_goals) {
        std::cmp::Ordering::Greater => {
            away.won += 1;
            away.points += 3;
        }
        std::cmp::Ordering::Equal => {
            away.drawn += 1;
            away.points += 1;
        }
        std::cmp::Ordering::Less => away.lost += 1,
    }
}

fn champion_value(table: &[TableRow], club_names: &HashMap<String, String>) -> Value {
    match table.first() {
        Some(row) => standing_value(row, club_names),
        None => Value::Null,
    }
}

fn standing_value(row: &TableRow, club_names: &HashMap<String, String>) -> Value {
    json!({
        "position": row.position,
        "club_id": &row.club_id,
        "club_name": club_names.get(&row.club_id),
        "played": row.played,
        "won": row.won,
        "drawn": row.drawn,
        "lost": row.lost,
        "goals_for": row.goals_for,
        "goals_against": row.goals_against,
        "goal_difference": row.goals_for - row.goals_against,
        "points": row.points,
    })
}

// ── contracts ──────────────────────────────────────────────────────────────

/// A contract row update (ageing or expiry).
#[derive(Debug, Clone)]
struct ContractUpdate {
    id: String,
    player_id: String,
    years_remaining: i16,
    active: bool,
    club_id: String,
    wage_cents: i64,
}

/// An expiring contract that was deactivated.
#[derive(Debug, Clone)]
struct ExpiredContract {
    contract_id: String,
    player_id: String,
    player_name: String,
    club_id: String,
    wage_cents: i64,
}

/// A new contract that re-signs an expiring player.
#[derive(Debug, Clone)]
struct Renewal {
    id: String,
    player_id: String,
    player_name: String,
    club_id: String,
    wage_cents: i64,
    years_remaining: i16,
    signed_on: NaiveDate,
    expires_on: NaiveDate,
}

/// Everything the offseason does to contracts.
#[derive(Debug, Default)]
struct ContractPlan {
    updates: Vec<ContractUpdate>,
    renewals: Vec<Renewal>,
    expired: Vec<ExpiredContract>,
}

/// Ages every active contract, deactivates the expiring ones and re-signs the
/// best expiring players until each club reaches a workable squad floor.
fn plan_contracts(
    clubs: &[Club],
    contracts: &[Contract],
    players: &HashMap<String, &Player>,
    youth: &[YouthSigning],
    world_id: &str,
    season_id: &str,
    next_starts: NaiveDate,
) -> ContractPlan {
    let mut plan = ContractPlan::default();
    let mut expiring: HashMap<String, Vec<ExpiringPlayer>> = HashMap::new();

    for contract in contracts {
        if contract.years_remaining > 1 {
            plan.updates.push(ContractUpdate {
                id: contract.id.clone(),
                player_id: contract.player_id.clone(),
                years_remaining: contract.years_remaining - 1,
                active: true,
                club_id: contract.club_id.clone(),
                wage_cents: contract.wage_cents,
            });
            continue;
        }

        plan.updates.push(ContractUpdate {
            id: contract.id.clone(),
            player_id: contract.player_id.clone(),
            years_remaining: 0,
            active: false,
            club_id: contract.club_id.clone(),
            wage_cents: contract.wage_cents,
        });

        let player_name = players
            .get(&contract.player_id)
            .map_or_else(|| contract.player_id.clone(), |player| player.name.clone());
        plan.expired.push(ExpiredContract {
            contract_id: contract.id.clone(),
            player_id: contract.player_id.clone(),
            player_name: player_name.clone(),
            club_id: contract.club_id.clone(),
            wage_cents: contract.wage_cents,
        });

        let (ability, position) = players
            .get(&contract.player_id)
            .map_or((0, ""), |player| (player.ability, player.position.as_str()));
        expiring
            .entry(contract.club_id.clone())
            .or_default()
            .push(ExpiringPlayer {
                player_id: contract.player_id.clone(),
                player_name,
                ability,
                position: position.to_owned(),
                wage_cents: contract.wage_cents,
            });
    }

    for list in expiring.values_mut() {
        list.sort_by(|left, right| {
            right
                .ability
                .cmp(&left.ability)
                .then_with(|| left.player_id.cmp(&right.player_id))
        });
    }

    let youth_counts = youth_counts_by_club(youth);
    let mut club_ids: Vec<&str> = clubs.iter().map(|club| club.id.as_str()).collect();
    club_ids.sort_unstable();

    for club_id in club_ids {
        let mut count = plan
            .updates
            .iter()
            .filter(|update| update.club_id == club_id && update.active)
            .count();
        let mut goalkeepers = count_goalkeepers(&plan.updates, players, club_id);
        let mut wages: i64 = plan
            .updates
            .iter()
            .filter(|update| update.club_id == club_id && update.active)
            .map(|update| update.wage_cents)
            .fold(0i64, i64::saturating_add);
        let (youth_count, youth_goalkeepers, youth_wages) =
            youth_counts.get(club_id).copied().unwrap_or((0, 0, 0));
        count += youth_count;
        goalkeepers += youth_goalkeepers;
        wages = wages.saturating_add(youth_wages);

        let Some(candidates) = expiring.get(club_id) else {
            continue;
        };

        let wage_budget = clubs
            .iter()
            .find(|club| club.id == club_id)
            .map_or(0, |club| club.wage_budget_cents);

        // Goalkeepers first so the next season can field a legal side.
        let mut used: HashSet<String> = HashSet::new();
        if goalkeepers < GOALKEEPER_FLOOR {
            for candidate in candidates
                .iter()
                .filter(|candidate| candidate.position == "goalkeeper")
            {
                if goalkeepers >= GOALKEEPER_FLOOR {
                    break;
                }
                if sign_renewal(
                    candidate,
                    club_id,
                    &mut wages,
                    wage_budget,
                    next_starts,
                    world_id,
                    season_id,
                    &mut plan.renewals,
                ) {
                    used.insert(candidate.player_id.clone());
                    count += 1;
                    goalkeepers += 1;
                }
            }
        }

        // Then fill the squad up to the floor with the best remaining players.
        for candidate in candidates {
            if count >= SQUAD_FLOOR {
                break;
            }
            if used.contains(candidate.player_id.as_str()) {
                continue;
            }
            if sign_renewal(
                candidate,
                club_id,
                &mut wages,
                wage_budget,
                next_starts,
                world_id,
                season_id,
                &mut plan.renewals,
            ) {
                count += 1;
                if candidate.position == "goalkeeper" {
                    goalkeepers += 1;
                }
            }
        }
    }

    plan.expired.sort_by(|left, right| {
        left.club_id
            .cmp(&right.club_id)
            .then_with(|| left.player_id.cmp(&right.player_id))
    });
    plan.renewals.sort_by(|left, right| {
        left.club_id
            .cmp(&right.club_id)
            .then_with(|| left.player_id.cmp(&right.player_id))
    });

    plan
}

/// An expiring player eligible for a new contract.
#[derive(Debug)]
struct ExpiringPlayer {
    player_id: String,
    player_name: String,
    ability: i16,
    position: String,
    wage_cents: i64,
}

#[allow(clippy::too_many_arguments)]
fn sign_renewal(
    candidate: &ExpiringPlayer,
    club_id: &str,
    wages: &mut i64,
    wage_budget: i64,
    next_starts: NaiveDate,
    world_id: &str,
    season_id: &str,
    renewals: &mut Vec<Renewal>,
) -> bool {
    let new_wages = wages.saturating_add(candidate.wage_cents);
    if candidate.wage_cents > 0 && new_wages > wage_budget {
        return false;
    }

    *wages = new_wages;
    let key = format!(
        "renewal|{world_id}|{season_id}|{club_id}|{player}",
        player = candidate.player_id
    );
    renewals.push(Renewal {
        id: stable_id(&key, date_timestamp_ms(next_starts)),
        player_id: candidate.player_id.clone(),
        player_name: candidate.player_name.clone(),
        club_id: club_id.to_owned(),
        wage_cents: candidate.wage_cents,
        years_remaining: i16::try_from(RENEWAL_CONTRACT_YEARS).unwrap_or(i16::MAX),
        signed_on: next_starts,
        expires_on: add_years(next_starts, RENEWAL_CONTRACT_YEARS),
    });

    true
}

fn count_goalkeepers(
    updates: &[ContractUpdate],
    players: &HashMap<String, &Player>,
    club_id: &str,
) -> usize {
    updates
        .iter()
        .filter(|update| update.club_id == club_id && update.active)
        .filter(|update| {
            players
                .get(&update.player_id)
                .is_some_and(|player| player.position == "goalkeeper")
        })
        .count()
}

fn youth_counts_by_club(youth: &[YouthSigning]) -> HashMap<String, (usize, usize, i64)> {
    let mut map: HashMap<String, (usize, usize, i64)> = HashMap::new();
    for signing in youth {
        let entry = map.entry(signing.club_id.clone()).or_default();
        entry.0 += 1;
        if signing.position == "goalkeeper" {
            entry.1 += 1;
        }
        entry.2 = entry.2.saturating_add(YOUTH_WAGE_CENTS);
    }
    map
}

// ── development ────────────────────────────────────────────────────────────

/// One player's development over the offseason.
#[derive(Debug, Clone)]
struct DevelopmentChange {
    player_id: String,
    player_name: String,
    club_id: Option<String>,
    from: i16,
    to: i16,
    potential_to: i16,
}

/// The full development plan.
#[derive(Debug, Default)]
struct DevelopmentPlan {
    changes: Vec<DevelopmentChange>,
    best: Option<DevelopmentChange>,
}

fn plan_development(
    players: &[Player],
    contracts: &ContractPlan,
    season_ends: NaiveDate,
) -> DevelopmentPlan {
    let mut club_by_player: HashMap<&str, &str> = contracts
        .updates
        .iter()
        .filter(|update| update.active)
        .map(|update| (update.player_id.as_str(), update.club_id.as_str()))
        .collect();
    for renewal in &contracts.renewals {
        club_by_player.insert(renewal.player_id.as_str(), renewal.club_id.as_str());
    }

    let mut plan = DevelopmentPlan::default();
    let mut sorted: Vec<&Player> = players.iter().collect();
    sorted.sort_by(|left, right| left.id.cmp(&right.id));

    for player in sorted {
        let age = age_on(player.birth_date, season_ends);
        let delta = development_delta(age, player.ability, player.potential);
        let mut ability = i32::from(player.ability) + i32::from(delta);
        if delta > 0 {
            ability = ability.min(i32::from(player.potential));
        }
        let ability = ability.clamp(1, 100) as i16;
        let potential = player.potential.max(ability).clamp(1, 100);
        if ability == player.ability && potential == player.potential {
            continue;
        }

        let change = DevelopmentChange {
            player_id: player.id.clone(),
            player_name: player.name.clone(),
            club_id: club_by_player
                .get(player.id.as_str())
                .map(|club_id| (*club_id).to_owned()),
            from: player.ability,
            to: ability,
            potential_to: potential,
        };

        if change.to > change.from
            && plan
                .best
                .as_ref()
                .is_none_or(|best| change.to - change.from > best.to - best.from)
        {
            plan.best = Some(change.clone());
        }
        plan.changes.push(change);
    }

    plan
}

fn development_delta(age: i32, ability: i16, potential: i16) -> i16 {
    if age >= 31 {
        let decline = 1 + (age - 31) / 2;
        return -i16::try_from(decline).unwrap_or(i16::MAX);
    }
    if ability >= potential {
        return 0;
    }
    if age <= 21 {
        2
    } else if age <= 28 {
        if age <= 24 || potential - ability >= 8 {
            1
        } else {
            0
        }
    } else {
        0
    }
}

/// Age of a player on a given date.
fn age_on(birth_date: NaiveDate, date: NaiveDate) -> i32 {
    let mut age = date.year() - birth_date.year();
    if (date.month(), date.day()) < (birth_date.month(), birth_date.day()) {
        age -= 1;
    }
    age.max(0)
}

// ── youth intake ───────────────────────────────────────────────────────────

/// A player promoted by the youth intake.
#[derive(Debug, Clone)]
struct YouthSigning {
    player_id: String,
    contract_id: String,
    club_id: String,
    name: String,
    birth_date: NaiveDate,
    position: String,
    age: i32,
    ability: i16,
    potential: i16,
}

/// Promotes two to four 16-18 year olds at every club.
fn plan_youth(
    clubs: &[Club],
    world_id: &str,
    season_id: &str,
    season_seed: i64,
    next_starts: NaiveDate,
) -> Vec<YouthSigning> {
    let mut club_ids: Vec<&Club> = clubs.iter().collect();
    club_ids.sort_by(|left, right| left.id.cmp(&right.id));

    let mut intake = Vec::new();
    for club in club_ids {
        let attrs = format!("youth|{season_seed}|{}", club.id);
        let ids = format!("youth|{world_id}|{season_id}|{}", club.id);
        let count = 2 + (hash64(&format!("{attrs}|count")) % 3) as usize;
        for index in 0..count {
            let key = format!("{attrs}|{index}");
            let h = hash64(&key);
            let age = 16 + (h % 3) as i32;
            let position = POSITIONS[((h >> 8) % 4) as usize].to_owned();
            let ability = 30 + ((h >> 16) % 12) as i16;
            let potential = (ability + 25 + ((h >> 24) % 30) as i16).min(100);
            let birth_date = next_starts
                .with_year(next_starts.year() - age)
                .unwrap_or(next_starts);
            let name = format!("{short} Youth {}", index + 1, short = club.short_name);
            let id_key = format!("{ids}|{index}");

            intake.push(YouthSigning {
                player_id: stable_id(&format!("{id_key}|player"), date_timestamp_ms(next_starts)),
                contract_id: stable_id(
                    &format!("{id_key}|contract"),
                    date_timestamp_ms(next_starts),
                ),
                club_id: club.id.clone(),
                name,
                birth_date,
                position,
                age,
                ability,
                potential,
            });
        }
    }

    intake
}

// ── finances ───────────────────────────────────────────────────────────────

/// Final finances for a club.
#[derive(Debug, Clone)]
struct FinancePlan {
    club_id: String,
    position: i32,
    prize_cents: i64,
    budget_cents: i64,
    wage_budget_cents: i64,
}

fn plan_finances(
    clubs: &[Club],
    table: &[TableRow],
    contracts: &ContractPlan,
    youth: &[YouthSigning],
) -> Vec<FinancePlan> {
    let positions: HashMap<&str, i32> = table
        .iter()
        .map(|row| (row.club_id.as_str(), row.position))
        .collect();
    let club_count = i32::try_from(clubs.len()).unwrap_or(i32::MAX);

    let mut club_ids: Vec<&Club> = clubs.iter().collect();
    club_ids.sort_by(|left, right| left.id.cmp(&right.id));

    let mut finances = Vec::with_capacity(club_ids.len());
    for club in club_ids {
        let position = positions
            .get(club.id.as_str())
            .copied()
            .unwrap_or(club_count);
        let prize_cents =
            i64::from((club_count - position + 1).max(1)).saturating_mul(PRIZE_PER_POSITION_CENTS);

        let mut wages: i64 = contracts
            .updates
            .iter()
            .filter(|update| update.club_id == club.id && update.active)
            .map(|update| update.wage_cents)
            .fold(0i64, i64::saturating_add);
        wages = wages.saturating_add(
            contracts
                .renewals
                .iter()
                .filter(|renewal| renewal.club_id == club.id)
                .map(|renewal| renewal.wage_cents)
                .fold(0i64, i64::saturating_add),
        );
        let youth_count = youth
            .iter()
            .filter(|signing| signing.club_id == club.id)
            .count();
        wages = wages.saturating_add(
            i64::try_from(youth_count)
                .unwrap_or(i64::MAX)
                .saturating_mul(YOUTH_WAGE_CENTS),
        );

        let wage_budget_cents = club.wage_budget_cents.max(wages.saturating_add(wages / 5));
        let budget_cents = club.budget_cents.saturating_add(prize_cents).max(0);

        finances.push(FinancePlan {
            club_id: club.id.clone(),
            position,
            prize_cents,
            budget_cents,
            wage_budget_cents,
        });
    }

    finances
}

// ── fixtures ───────────────────────────────────────────────────────────────

/// A fixture the next season will start with.
#[derive(Debug, Clone)]
struct FixturePlan {
    id: String,
    round: i32,
    leg: i16,
    home_club_id: String,
    away_club_id: String,
    match_date: NaiveDate,
}

fn plan_fixtures(
    schedule: &[gaffer_rules::Fixture],
    next_season_id: &str,
    next_starts: NaiveDate,
    world_id: &str,
    season_id: &str,
) -> Vec<FixturePlan> {
    let mut fixtures = Vec::with_capacity(schedule.len());
    for fixture in schedule {
        let home = fixture.home.as_str();
        let away = fixture.away.as_str();
        let key = format!(
            "fixture|{world_id}|{season_id}|{next_season_id}|{}|{}|{home}|{away}",
            fixture.round, fixture.leg
        );
        let round = i32::try_from(fixture.round).unwrap_or(i32::MAX);
        let match_date = next_starts
            .checked_add_days(chrono::Days::new(
                u64::try_from(round.saturating_sub(1)).unwrap_or(0) * 7,
            ))
            .unwrap_or(next_starts);
        fixtures.push(FixturePlan {
            id: stable_id(&key, date_timestamp_ms(next_starts)),
            round,
            leg: i16::from(fixture.leg),
            home_club_id: home.to_owned(),
            away_club_id: away.to_owned(),
            match_date,
        });
    }

    fixtures.sort_by(|left, right| {
        left.round
            .cmp(&right.round)
            .then_with(|| left.leg.cmp(&right.leg))
            .then_with(|| left.home_club_id.cmp(&right.home_club_id))
            .then_with(|| left.away_club_id.cmp(&right.away_club_id))
    });
    fixtures
}

// ── helpers ────────────────────────────────────────────────────────────────

async fn load_players(db: &Database, world_id: &str) -> Result<Vec<Player>, RequestError> {
    let players = sqlx::query_as::<_, Player>(
        "SELECT world_id, id, name, birth_date, \"position\", ability, potential, created_at
         FROM world.players
         WHERE world_id = $1
         ORDER BY id",
    )
    .bind(world_id)
    .fetch_all(db.pool())
    .await?;

    Ok(players)
}

async fn load_active_contracts(
    db: &Database,
    world_id: &str,
) -> Result<Vec<Contract>, RequestError> {
    let contracts = sqlx::query_as::<_, Contract>(
        "SELECT world_id, id, player_id, club_id, wage_cents, years_remaining,
                signed_on, expires_on, active
         FROM world.contracts
         WHERE world_id = $1 AND active
         ORDER BY club_id, player_id, id",
    )
    .bind(world_id)
    .fetch_all(db.pool())
    .await?;

    Ok(contracts)
}

fn next_season_name(name: &str, fallback_year: i32) -> String {
    let trimmed = name.trim_end();
    if let Some((prefix, year)) = split_trailing_year(trimmed) {
        return format!("{prefix}{}", year + 1);
    }
    format!("{trimmed} {fallback_year}")
}

fn split_trailing_year(name: &str) -> Option<(&str, i32)> {
    let index = name.rfind(|character: char| !character.is_ascii_digit())?;
    let (prefix, digits) = name.split_at(index + 1);
    if digits.len() == 4 {
        digits.parse::<i32>().ok().map(|year| (prefix, year))
    } else {
        None
    }
}

fn next_season_seed(seed: i64, year: i32) -> i64 {
    let hash = hash64(&format!("{seed}|{year}|offseason"));
    (hash & 0x7fff_ffff_ffff_ffff) as i64
}

fn add_years(date: NaiveDate, years: i32) -> NaiveDate {
    date.with_year(date.year() + years).unwrap_or(date)
}

fn date_timestamp_ms(date: NaiveDate) -> u64 {
    date.and_hms_opt(0, 0, 0)
        .map(|datetime| u64::try_from(datetime.and_utc().timestamp_millis()).unwrap_or(0))
        .unwrap_or(0)
}

/// A deterministic ULID-shaped id derived from `key`.
fn stable_id(key: &str, timestamp_ms: u64) -> String {
    let high = hash64(&format!("{key}|high"));
    let low = hash64(&format!("{key}|low"));
    let random = (u128::from(high) << 64) | u128::from(low);
    Ulid::from_parts(timestamp_ms, random).to_string()
}

/// FNV-1a 64-bit hash.
fn hash64(value: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in value.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Stable digest of the offseason outcome.
///
/// Generated ids are deliberately left out so the digest only depends on the
/// season content and the season seed, which makes it reproducible.
#[allow(clippy::too_many_arguments)]
fn offseason_digest(
    season: &gaffer_db::Season,
    table: &[TableRow],
    contracts: &ContractPlan,
    youth: &[YouthSigning],
    development: &DevelopmentPlan,
    finances: &[FinancePlan],
    next_name: &str,
    next_seed: i64,
    fixture_count: usize,
) -> String {
    let mut canonical = String::new();
    let champion = table.first().map_or("", |row| row.club_id.as_str());
    let _ = writeln!(
        canonical,
        "offseason|{}|{}|{}|{}|{}",
        season.name, season.seed, champion, next_name, next_seed
    );
    let _ = writeln!(canonical, "fixtures|{fixture_count}");

    for expired in &contracts.expired {
        let _ = writeln!(
            canonical,
            "expired|{}|{}|{}",
            expired.club_id, expired.player_id, expired.wage_cents
        );
    }
    for renewal in &contracts.renewals {
        let _ = writeln!(
            canonical,
            "renewed|{}|{}|{}",
            renewal.club_id, renewal.player_id, renewal.wage_cents
        );
    }
    for signing in youth {
        let _ = writeln!(
            canonical,
            "youth|{}|{}|{}|{}|{}",
            signing.club_id, signing.position, signing.age, signing.ability, signing.potential
        );
    }
    for change in &development.changes {
        let _ = writeln!(
            canonical,
            "develop|{}|{}|{}|{}",
            change.player_id,
            change.club_id.as_deref().unwrap_or(""),
            change.from,
            change.to
        );
    }
    for finance in finances {
        let _ = writeln!(
            canonical,
            "finance|{}|{}|{}|{}|{}",
            finance.club_id,
            finance.position,
            finance.prize_cents,
            finance.budget_cents,
            finance.wage_budget_cents
        );
    }

    format!("{:016x}", hash64(&canonical))
}

fn required_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, RequestError> {
    match args.get(key).and_then(Value::as_str) {
        Some(value) if !value.trim().is_empty() => Ok(value),
        _ => Err(RequestError::invalid_args(format!(
            "`{key}` must be a non-empty string"
        ))),
    }
}

fn required_token(args: &Value) -> Result<&str, RequestError> {
    match args.get("token").and_then(Value::as_str) {
        Some(token) if !token.trim().is_empty() => Ok(token),
        _ => Err(RequestError::unauthorized("a session token is required")),
    }
}
