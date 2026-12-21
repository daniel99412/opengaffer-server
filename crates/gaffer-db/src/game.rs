//! Persistent game-state repository for the playable world.
//!
//! Every row is scoped to a `world_id`. The methods here cover clubs, players,
//! contracts, seasons, fixtures, match results, transfers, standings and player
//! availability. Queries are runtime (`sqlx::query` / `query_as`) rather than
//! compile-time macros so the crate does not need `SQLX_OFFLINE` data.

use chrono::{DateTime, NaiveDate, Utc};
use serde_json::{Value, json};

use crate::{Database, DbError};

/// A club in `world.clubs`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Club {
    /// Owning world.
    pub world_id: String,
    /// Club ULID (scoped to the world).
    pub id: String,
    /// Full club name.
    pub name: String,
    /// Short display name, e.g. `AME`.
    pub short_name: String,
    /// Transfer budget, in cents.
    pub budget_cents: i64,
    /// Wage budget, in cents.
    pub wage_budget_cents: i64,
    /// Sporting reputation (free-form integer scale).
    pub reputation: i32,
    /// Creation timestamp.
    pub created_at: DateTime<Utc>,
}

/// A player in `world.players`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Player {
    /// Owning world.
    pub world_id: String,
    /// Player ULID (scoped to the world).
    pub id: String,
    /// Player name.
    pub name: String,
    /// Date of birth.
    pub birth_date: NaiveDate,
    /// Playing position: `goalkeeper`, `defender`, `midfielder` or `forward`.
    pub position: String,
    /// Current ability, 1..=100.
    pub ability: i16,
    /// Potential ability, 1..=100.
    pub potential: i16,
    /// Creation timestamp.
    pub created_at: DateTime<Utc>,
}

/// A player contract in `world.contracts`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Contract {
    /// Owning world.
    pub world_id: String,
    /// Contract ULID (scoped to the world).
    pub id: String,
    /// Player the contract belongs to.
    pub player_id: String,
    /// Club the player is contracted to.
    pub club_id: String,
    /// Wage per period, in cents.
    pub wage_cents: i64,
    /// Remaining contract length in years.
    pub years_remaining: i16,
    /// Signing date.
    pub signed_on: NaiveDate,
    /// Expiry date.
    pub expires_on: NaiveDate,
    /// Whether the contract is currently active.
    pub active: bool,
}

/// A season in `world.seasons`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Season {
    /// Owning world.
    pub world_id: String,
    /// Season ULID (scoped to the world).
    pub id: String,
    /// Competition the season belongs to.
    pub competition_id: String,
    /// Optional competition edition the season is based on.
    pub edition_id: Option<String>,
    /// Display name, e.g. `Apertura 2026`.
    pub name: String,
    /// Lifecycle status.
    pub status: String,
    /// Deterministic simulation seed.
    pub seed: i64,
    /// Start date.
    pub starts_on: NaiveDate,
    /// End date.
    pub ends_on: NaiveDate,
}

/// A fixture in `world.fixtures`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Fixture {
    /// Owning world.
    pub world_id: String,
    /// Fixture ULID (scoped to the world).
    pub id: String,
    /// Season the fixture belongs to.
    pub season_id: String,
    /// Matchday / round number.
    pub round: i32,
    /// Leg number (1- or 2-legged ties).
    pub leg: i16,
    /// Home club.
    pub home_club_id: String,
    /// Away club.
    pub away_club_id: String,
    /// Scheduled match date.
    pub match_date: NaiveDate,
    /// Fixture status.
    pub status: String,
}

/// A simulated match result in `world.match_results`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct MatchResult {
    /// Owning world.
    pub world_id: String,
    /// Fixture the result belongs to.
    pub fixture_id: String,
    /// Home goals.
    pub home_goals: i16,
    /// Away goals.
    pub away_goals: i16,
    /// Structured match report.
    pub report_json: Value,
    /// Content digest of the report.
    pub digest: String,
    /// Creation / last-update timestamp.
    pub created_at: DateTime<Utc>,
}

/// A played fixture joined with its result, used to rebuild standings.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct SeasonResult {
    /// Fixture the result belongs to.
    pub fixture_id: String,
    /// Matchday / round number.
    pub round: i32,
    /// Home club.
    pub home_club_id: String,
    /// Away club.
    pub away_club_id: String,
    /// Home goals.
    pub home_goals: i16,
    /// Away goals.
    pub away_goals: i16,
}

/// A transfer in `world.transfers`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Transfer {
    /// Owning world.
    pub world_id: String,
    /// Transfer ULID (scoped to the world).
    pub id: String,
    /// Season the transfer happened in.
    pub season_id: String,
    /// Player that moved.
    pub player_id: String,
    /// Club the player left; `None` for free agents.
    pub from_club_id: Option<String>,
    /// Club the player joined.
    pub to_club_id: String,
    /// Transfer fee, in cents.
    pub fee_cents: i64,
    /// New wage, in cents.
    pub wage_cents: i64,
    /// Creation timestamp.
    pub created_at: DateTime<Utc>,
}

/// A standings row in `world.standings`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Standing {
    /// Owning world.
    pub world_id: String,
    /// Season the standings belong to.
    pub season_id: String,
    /// Club the row describes.
    pub club_id: String,
    /// Matches played.
    pub played: i32,
    /// Matches won.
    pub won: i32,
    /// Matches drawn.
    pub drawn: i32,
    /// Matches lost.
    pub lost: i32,
    /// Goals scored.
    pub goals_for: i32,
    /// Goals conceded.
    pub goals_against: i32,
    /// Points earned.
    pub points: i32,
    /// Table position (1-based).
    pub position: i32,
}

/// A player availability entry in `world.player_availability`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct PlayerAvailability {
    /// Owning world.
    pub world_id: String,
    /// Availability ULID (scoped to the world).
    pub id: String,
    /// Unavailable player.
    pub player_id: String,
    /// `injury` or `suspension`.
    pub kind: String,
    /// Human-readable reason.
    pub reason: String,
    /// Matches the player is expected to miss.
    pub matches_remaining: i16,
    /// Creation timestamp.
    pub created_at: DateTime<Utc>,
}

/// An unavailable player joined with the player's name.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct UnavailablePlayer {
    /// Owning world.
    pub world_id: String,
    /// Unavailable player.
    pub player_id: String,
    /// Player name.
    pub player_name: String,
    /// `injury` or `suspension`.
    pub kind: String,
    /// Human-readable reason.
    pub reason: String,
    /// Matches the player is expected to miss.
    pub matches_remaining: i16,
}

/// A player's accumulated card tally in `world.player_card_totals`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct PlayerCardTotals {
    /// Owning world.
    pub world_id: String,
    /// Season the tally belongs to.
    pub season_id: String,
    /// Player the tally belongs to.
    pub player_id: String,
    /// Yellow cards collected this season.
    pub yellows: i32,
    /// Red cards collected this season.
    pub reds: i32,
    /// Last update timestamp.
    pub updated_at: DateTime<Utc>,
}

/// A player's remaining suspension in `world.player_bans`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct PlayerBan {
    /// Owning world.
    pub world_id: String,
    /// Season the ban belongs to.
    pub season_id: String,
    /// Banned player.
    pub player_id: String,
    /// Matches the player must still miss (`> 0`).
    pub matches_remaining: i32,
    /// Human-readable reason, e.g. `red card` or `3 yellow cards`.
    pub reason: String,
    /// Creation timestamp.
    pub created_at: DateTime<Utc>,
}

/// Card counts a player picked up in one round, read from the stored reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoundCardTally {
    /// Player who was booked or sent off.
    pub player_id: String,
    /// Yellow cards in the round.
    pub yellows: i32,
    /// Red cards in the round.
    pub reds: i32,
}

/// One starter in a club's saved lineup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineupPlayer {
    /// Player id (scoped to the world).
    pub player_id: String,
    /// Display name captured when the lineup was saved.
    pub player_name: String,
    /// Playing position captured when the lineup was saved.
    pub position: String,
}

/// A club's saved tactics in `world.club_tactics`.
#[derive(Debug, Clone)]
pub struct ClubTactics {
    /// Owning world.
    pub world_id: String,
    /// Club the lineup belongs to.
    pub club_id: String,
    /// Formation label, e.g. `4-4-2`.
    pub formation: String,
    /// Ordered starters; the display order is preserved.
    pub lineup: Vec<LineupPlayer>,
    /// Last save timestamp.
    pub updated_at: DateTime<Utc>,
}

/// Input for [`Database::insert_club`].
#[derive(Debug, Clone)]
pub struct NewClub {
    /// Club ULID.
    pub id: String,
    /// Full club name.
    pub name: String,
    /// Short display name.
    pub short_name: String,
    /// Transfer budget, in cents.
    pub budget_cents: i64,
    /// Wage budget, in cents.
    pub wage_budget_cents: i64,
    /// Sporting reputation.
    pub reputation: i32,
}

/// Input for [`Database::insert_player`].
#[derive(Debug, Clone)]
pub struct NewPlayer {
    /// Player ULID.
    pub id: String,
    /// Player name.
    pub name: String,
    /// Date of birth.
    pub birth_date: NaiveDate,
    /// Playing position.
    pub position: String,
    /// Current ability, 1..=100.
    pub ability: i16,
    /// Potential ability, 1..=100.
    pub potential: i16,
}

/// Input for [`Database::insert_contract`].
#[derive(Debug, Clone)]
pub struct NewContract {
    /// Contract ULID.
    pub id: String,
    /// Player the contract belongs to.
    pub player_id: String,
    /// Club the player is contracted to.
    pub club_id: String,
    /// Wage per period, in cents.
    pub wage_cents: i64,
    /// Remaining contract length in years.
    pub years_remaining: i16,
    /// Signing date.
    pub signed_on: NaiveDate,
    /// Expiry date.
    pub expires_on: NaiveDate,
    /// Whether the contract is currently active.
    pub active: bool,
}

/// One contract mutation applied by [`Database::apply_contract_changes`].
#[derive(Debug, Clone)]
pub enum ContractChange {
    /// Extend a contract: new wage, new term, new expiry and `active = TRUE`.
    Renew {
        /// Contract ULID.
        contract_id: String,
        /// New wage per period, in cents.
        wage_cents: i64,
        /// New remaining contract length in years.
        years_remaining: i16,
        /// New expiry date.
        expires_on: NaiveDate,
    },
    /// Deactivate a contract, leaving the player unattached.
    Release {
        /// Contract ULID.
        contract_id: String,
    },
}

/// Input for [`Database::create_season`].
#[derive(Debug, Clone)]
pub struct NewSeason {
    /// Season ULID.
    pub id: String,
    /// Competition the season belongs to.
    pub competition_id: String,
    /// Optional competition edition.
    pub edition_id: Option<String>,
    /// Display name.
    pub name: String,
    /// Lifecycle status.
    pub status: String,
    /// Deterministic simulation seed.
    pub seed: i64,
    /// Start date.
    pub starts_on: NaiveDate,
    /// End date.
    pub ends_on: NaiveDate,
}

/// Input for [`Database::insert_fixture`].
#[derive(Debug, Clone)]
pub struct NewFixture {
    /// Fixture ULID.
    pub id: String,
    /// Season the fixture belongs to.
    pub season_id: String,
    /// Matchday / round number.
    pub round: i32,
    /// Leg number.
    pub leg: i16,
    /// Home club.
    pub home_club_id: String,
    /// Away club.
    pub away_club_id: String,
    /// Scheduled match date.
    pub match_date: NaiveDate,
    /// Fixture status.
    pub status: String,
}

/// Input for [`Database::record_match_result`].
#[derive(Debug, Clone)]
pub struct NewMatchResult {
    /// Fixture the result belongs to.
    pub fixture_id: String,
    /// Home goals.
    pub home_goals: i16,
    /// Away goals.
    pub away_goals: i16,
    /// Structured match report.
    pub report_json: Value,
    /// Content digest of the report.
    pub digest: String,
}

/// A season's Liguilla bracket in `world.season_brackets`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct SeasonBracket {
    /// Owning world.
    pub world_id: String,
    /// Season the bracket belongs to.
    pub season_id: String,
    /// Complete bracket document (rounds, ties, legs, scores, winners).
    pub bracket_json: Value,
    /// Content digest of the bracket document.
    pub digest: String,
    /// Creation / last-update timestamp.
    pub created_at: DateTime<Utc>,
}

/// Input for [`Database::save_season_bracket`].
#[derive(Debug, Clone)]
pub struct NewSeasonBracket {
    /// Season the bracket belongs to.
    pub season_id: String,
    /// Complete bracket document.
    pub bracket_json: Value,
    /// Content digest of the bracket document.
    pub digest: String,
}

/// Input for [`Database::record_transfer`].
#[derive(Debug, Clone)]
pub struct NewTransfer {
    /// Transfer ULID.
    pub id: String,
    /// Season the transfer happened in.
    pub season_id: String,
    /// Player that moved.
    pub player_id: String,
    /// Club the player left; `None` for free agents.
    pub from_club_id: Option<String>,
    /// Club the player joined.
    pub to_club_id: String,
    /// Transfer fee, in cents.
    pub fee_cents: i64,
    /// New wage, in cents.
    pub wage_cents: i64,
}

/// Input for [`Database::upsert_standing`].
#[derive(Debug, Clone)]
pub struct NewStanding {
    /// Season the standings belong to.
    pub season_id: String,
    /// Club the row describes.
    pub club_id: String,
    /// Matches played.
    pub played: i32,
    /// Matches won.
    pub won: i32,
    /// Matches drawn.
    pub drawn: i32,
    /// Matches lost.
    pub lost: i32,
    /// Goals scored.
    pub goals_for: i32,
    /// Goals conceded.
    pub goals_against: i32,
    /// Points earned.
    pub points: i32,
    /// Table position (1-based).
    pub position: i32,
}

/// Input for [`Database::set_player_availability`].
#[derive(Debug, Clone)]
pub struct NewPlayerAvailability {
    /// Player that is unavailable.
    pub player_id: String,
    /// `injury` or `suspension`.
    pub kind: String,
    /// Human-readable reason.
    pub reason: String,
    /// Matches the player is expected to miss.
    pub matches_remaining: i16,
}

const CLUB_COLUMNS: &str = "world_id, id, name, short_name, budget_cents, \
     wage_budget_cents, reputation, created_at";

const PLAYER_COLUMNS: &str = "world_id, id, name, birth_date, \"position\", ability, \
     potential, created_at";

const CONTRACT_COLUMNS: &str = "world_id, id, player_id, club_id, wage_cents, \
     years_remaining, signed_on, expires_on, active";

const SEASON_COLUMNS: &str = "world_id, id, competition_id, edition_id, name, status, \
     seed, starts_on, ends_on";

const FIXTURE_COLUMNS: &str = "world_id, id, season_id, \"round\", leg, home_club_id, \
     away_club_id, match_date, status";

const MATCH_RESULT_COLUMNS: &str = "world_id, fixture_id, home_goals, away_goals, \
     report_json, digest, created_at";

const TRANSFER_COLUMNS: &str = "world_id, id, season_id, player_id, from_club_id, \
     to_club_id, fee_cents, wage_cents, created_at";

const STANDING_COLUMNS: &str = "world_id, season_id, club_id, played, won, drawn, lost, \
     goals_for, goals_against, points, \"position\"";

const AVAILABILITY_COLUMNS: &str = "world_id, id, player_id, kind, reason, \
     matches_remaining, created_at";

const SEASON_BRACKET_COLUMNS: &str = "world_id, season_id, bracket_json, digest, created_at";

const TACTICS_COLUMNS: &str = "world_id, club_id, formation, lineup_json, updated_at";

/// Raw `world.club_tactics` row; `lineup_json` is parsed by [`parse_lineup`].
#[derive(Debug, sqlx::FromRow)]
struct ClubTacticsRow {
    world_id: String,
    club_id: String,
    formation: String,
    lineup_json: Value,
    updated_at: DateTime<Utc>,
}

/// Parses a stored `lineup_json` document, dropping malformed entries.
fn parse_lineup(value: &Value) -> Vec<LineupPlayer> {
    let Some(entries) = value.as_array() else {
        return Vec::new();
    };

    entries
        .iter()
        .filter_map(|entry| {
            Some(LineupPlayer {
                player_id: entry.get("player_id")?.as_str()?.to_owned(),
                player_name: entry.get("player_name")?.as_str()?.to_owned(),
                position: entry.get("position")?.as_str()?.to_owned(),
            })
        })
        .collect()
}

/// Serialises a lineup into the stored JSON array shape.
fn lineup_json(lineup: &[LineupPlayer]) -> Value {
    Value::Array(
        lineup
            .iter()
            .map(|player| {
                json!({
                    "player_id": &player.player_id,
                    "player_name": &player.player_name,
                    "position": &player.position,
                })
            })
            .collect(),
    )
}

/// Duration in matches for a newly recorded injury, in `1..=4`.
///
/// The value is a pure function of the world, season, round and player, so a
/// replay of the same round always yields the same recovery time and never
/// depends on the wall clock.
fn injury_duration(world_id: &str, season_id: &str, round: i32, player_id: &str) -> i16 {
    let key = format!("{world_id}|{season_id}|{round}|{player_id}");
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in key.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }

    i16::try_from(hash % 4).unwrap_or(0) + 1
}

impl Database {
    // ── clubs ──────────────────────────────────────────────────────────────

    /// Inserts a club into `world.clubs`.
    pub async fn insert_club(&self, world_id: &str, new: &NewClub) -> Result<Club, DbError> {
        let sql = format!(
            "INSERT INTO world.clubs
             (world_id, id, name, short_name, budget_cents, wage_budget_cents, reputation)
             VALUES ($1, $2, $3, $4, $5, $6, $7)
             RETURNING {CLUB_COLUMNS}"
        );

        let club = sqlx::query_as::<_, Club>(&sql)
            .bind(world_id)
            .bind(&new.id)
            .bind(&new.name)
            .bind(&new.short_name)
            .bind(new.budget_cents)
            .bind(new.wage_budget_cents)
            .bind(new.reputation)
            .fetch_one(self.pool())
            .await?;

        Ok(club)
    }

    /// Loads a single club.
    pub async fn load_club(&self, world_id: &str, club_id: &str) -> Result<Option<Club>, DbError> {
        let sql = format!("SELECT {CLUB_COLUMNS} FROM world.clubs WHERE world_id = $1 AND id = $2");

        let club = sqlx::query_as::<_, Club>(&sql)
            .bind(world_id)
            .bind(club_id)
            .fetch_optional(self.pool())
            .await?;

        Ok(club)
    }

    /// Lists every club in a world, ordered by name.
    pub async fn list_clubs(&self, world_id: &str) -> Result<Vec<Club>, DbError> {
        let sql =
            format!("SELECT {CLUB_COLUMNS} FROM world.clubs WHERE world_id = $1 ORDER BY name, id");

        let clubs = sqlx::query_as::<_, Club>(&sql)
            .bind(world_id)
            .fetch_all(self.pool())
            .await?;

        Ok(clubs)
    }

    /// Updates a club's transfer and wage budgets.
    ///
    /// Returns [`DbError::NotFound`] when the club is missing.
    pub async fn update_club_budgets(
        &self,
        world_id: &str,
        club_id: &str,
        budget_cents: i64,
        wage_budget_cents: i64,
    ) -> Result<Club, DbError> {
        let sql = format!(
            "UPDATE world.clubs
             SET budget_cents = $3, wage_budget_cents = $4
             WHERE world_id = $1 AND id = $2
             RETURNING {CLUB_COLUMNS}"
        );

        sqlx::query_as::<_, Club>(&sql)
            .bind(world_id)
            .bind(club_id)
            .bind(budget_cents)
            .bind(wage_budget_cents)
            .fetch_optional(self.pool())
            .await?
            .ok_or_else(|| DbError::NotFound {
                entity: "club",
                id: club_id.to_owned(),
            })
    }

    // ── players ────────────────────────────────────────────────────────────

    /// Inserts a player into `world.players`.
    pub async fn insert_player(&self, world_id: &str, new: &NewPlayer) -> Result<Player, DbError> {
        let sql = format!(
            "INSERT INTO world.players
             (world_id, id, name, birth_date, \"position\", ability, potential)
             VALUES ($1, $2, $3, $4, $5, $6, $7)
             RETURNING {PLAYER_COLUMNS}"
        );

        let player = sqlx::query_as::<_, Player>(&sql)
            .bind(world_id)
            .bind(&new.id)
            .bind(&new.name)
            .bind(new.birth_date)
            .bind(&new.position)
            .bind(new.ability)
            .bind(new.potential)
            .fetch_one(self.pool())
            .await?;

        Ok(player)
    }

    /// Loads a single player.
    pub async fn load_player(
        &self,
        world_id: &str,
        player_id: &str,
    ) -> Result<Option<Player>, DbError> {
        let sql =
            format!("SELECT {PLAYER_COLUMNS} FROM world.players WHERE world_id = $1 AND id = $2");

        let player = sqlx::query_as::<_, Player>(&sql)
            .bind(world_id)
            .bind(player_id)
            .fetch_optional(self.pool())
            .await?;

        Ok(player)
    }

    /// Lists the players with an active contract at a club, ordered by name.
    pub async fn list_players(
        &self,
        world_id: &str,
        club_id: &str,
    ) -> Result<Vec<Player>, DbError> {
        let sql = "SELECT DISTINCT player.world_id, player.id, player.name, player.birth_date, \
                    player.\"position\", player.ability, player.potential, player.created_at
             FROM world.players player
             JOIN world.contracts contract
               ON contract.world_id = player.world_id
              AND contract.player_id = player.id
             WHERE player.world_id = $1 AND contract.club_id = $2 AND contract.active
             ORDER BY player.name, player.id";

        let players = sqlx::query_as::<_, Player>(sql)
            .bind(world_id)
            .bind(club_id)
            .fetch_all(self.pool())
            .await?;

        Ok(players)
    }

    /// Updates a player's current ability and potential.
    ///
    /// Returns [`DbError::NotFound`] when the player is missing.
    pub async fn update_player_ability(
        &self,
        world_id: &str,
        player_id: &str,
        ability: i16,
        potential: i16,
    ) -> Result<Player, DbError> {
        let sql = format!(
            "UPDATE world.players
             SET ability = $3, potential = $4
             WHERE world_id = $1 AND id = $2
             RETURNING {PLAYER_COLUMNS}"
        );

        sqlx::query_as::<_, Player>(&sql)
            .bind(world_id)
            .bind(player_id)
            .bind(ability)
            .bind(potential)
            .fetch_optional(self.pool())
            .await?
            .ok_or_else(|| DbError::NotFound {
                entity: "player",
                id: player_id.to_owned(),
            })
    }

    // ── contracts ──────────────────────────────────────────────────────────

    /// Inserts a contract into `world.contracts`.
    pub async fn insert_contract(
        &self,
        world_id: &str,
        new: &NewContract,
    ) -> Result<Contract, DbError> {
        let sql = format!(
            "INSERT INTO world.contracts
             (world_id, id, player_id, club_id, wage_cents, years_remaining,
              signed_on, expires_on, active)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
             RETURNING {CONTRACT_COLUMNS}"
        );

        let contract = sqlx::query_as::<_, Contract>(&sql)
            .bind(world_id)
            .bind(&new.id)
            .bind(&new.player_id)
            .bind(&new.club_id)
            .bind(new.wage_cents)
            .bind(new.years_remaining)
            .bind(new.signed_on)
            .bind(new.expires_on)
            .bind(new.active)
            .fetch_one(self.pool())
            .await?;

        Ok(contract)
    }

    /// Lists the contracts at a club, ordered by expiry date.
    pub async fn list_contracts(
        &self,
        world_id: &str,
        club_id: &str,
    ) -> Result<Vec<Contract>, DbError> {
        let sql = format!(
            "SELECT {CONTRACT_COLUMNS} FROM world.contracts
             WHERE world_id = $1 AND club_id = $2
             ORDER BY expires_on, id"
        );

        let contracts = sqlx::query_as::<_, Contract>(&sql)
            .bind(world_id)
            .bind(club_id)
            .fetch_all(self.pool())
            .await?;

        Ok(contracts)
    }

    /// Applies a batch of contract changes atomically.
    ///
    /// Every renewal and release in `changes` is written inside a single
    /// transaction, so either the whole AI contract pass lands or none of it
    /// does. The signing date is left untouched; a renewal rewrites the wage,
    /// the remaining years, the expiry date and keeps the contract active.
    pub async fn apply_contract_changes(
        &self,
        world_id: &str,
        changes: &[ContractChange],
    ) -> Result<(), DbError> {
        if changes.is_empty() {
            return Ok(());
        }

        let mut tx = self.pool().begin().await?;

        for change in changes {
            match change {
                ContractChange::Renew {
                    contract_id,
                    wage_cents,
                    years_remaining,
                    expires_on,
                } => {
                    sqlx::query(
                        "UPDATE world.contracts
                         SET wage_cents = $3, years_remaining = $4,
                             expires_on = $5, active = TRUE
                         WHERE world_id = $1 AND id = $2",
                    )
                    .bind(world_id)
                    .bind(contract_id)
                    .bind(wage_cents)
                    .bind(years_remaining)
                    .bind(expires_on)
                    .execute(&mut *tx)
                    .await?;
                }
                ContractChange::Release { contract_id } => {
                    sqlx::query(
                        "UPDATE world.contracts
                         SET active = FALSE
                         WHERE world_id = $1 AND id = $2",
                    )
                    .bind(world_id)
                    .bind(contract_id)
                    .execute(&mut *tx)
                    .await?;
                }
            }
        }

        tx.commit().await?;
        Ok(())
    }

    /// Updates a contract's club, wage, remaining years, activity and expiry.
    ///
    /// The signing date is left untouched so a contract keeps its original
    /// start while a career ages it. Returns [`DbError::NotFound`] when the
    /// contract is missing.
    #[allow(clippy::too_many_arguments)]
    pub async fn update_contract(
        &self,
        world_id: &str,
        contract_id: &str,
        club_id: &str,
        wage_cents: i64,
        years_remaining: i16,
        active: bool,
        expires_on: NaiveDate,
    ) -> Result<Contract, DbError> {
        let sql = format!(
            "UPDATE world.contracts
             SET club_id = $3, wage_cents = $4, years_remaining = $5,
                 active = $6, expires_on = $7
             WHERE world_id = $1 AND id = $2
             RETURNING {CONTRACT_COLUMNS}"
        );

        sqlx::query_as::<_, Contract>(&sql)
            .bind(world_id)
            .bind(contract_id)
            .bind(club_id)
            .bind(wage_cents)
            .bind(years_remaining)
            .bind(active)
            .bind(expires_on)
            .fetch_optional(self.pool())
            .await?
            .ok_or_else(|| DbError::NotFound {
                entity: "contract",
                id: contract_id.to_owned(),
            })
    }

    // ── seasons ────────────────────────────────────────────────────────────

    /// Creates a season in `world.seasons`.
    pub async fn create_season(&self, world_id: &str, new: &NewSeason) -> Result<Season, DbError> {
        let sql = format!(
            "INSERT INTO world.seasons
             (world_id, id, competition_id, edition_id, name, status, seed, starts_on, ends_on)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
             RETURNING {SEASON_COLUMNS}"
        );

        let season = sqlx::query_as::<_, Season>(&sql)
            .bind(world_id)
            .bind(&new.id)
            .bind(&new.competition_id)
            .bind(new.edition_id.as_deref())
            .bind(&new.name)
            .bind(&new.status)
            .bind(new.seed)
            .bind(new.starts_on)
            .bind(new.ends_on)
            .fetch_one(self.pool())
            .await?;

        Ok(season)
    }

    /// Loads a single season.
    pub async fn load_season(
        &self,
        world_id: &str,
        season_id: &str,
    ) -> Result<Option<Season>, DbError> {
        let sql =
            format!("SELECT {SEASON_COLUMNS} FROM world.seasons WHERE world_id = $1 AND id = $2");

        let season = sqlx::query_as::<_, Season>(&sql)
            .bind(world_id)
            .bind(season_id)
            .fetch_optional(self.pool())
            .await?;

        Ok(season)
    }

    /// Updates a season's lifecycle status.
    ///
    /// Returns [`DbError::NotFound`] when the season is missing.
    pub async fn update_season_status(
        &self,
        world_id: &str,
        season_id: &str,
        status: &str,
    ) -> Result<Season, DbError> {
        let sql = format!(
            "UPDATE world.seasons
             SET status = $3
             WHERE world_id = $1 AND id = $2
             RETURNING {SEASON_COLUMNS}"
        );

        sqlx::query_as::<_, Season>(&sql)
            .bind(world_id)
            .bind(season_id)
            .bind(status)
            .fetch_optional(self.pool())
            .await?
            .ok_or_else(|| DbError::NotFound {
                entity: "season",
                id: season_id.to_owned(),
            })
    }

    // ── brackets ───────────────────────────────────────────────────────────

    /// Inserts or replaces a season's Liguilla bracket.
    pub async fn save_season_bracket(
        &self,
        world_id: &str,
        new: &NewSeasonBracket,
    ) -> Result<SeasonBracket, DbError> {
        let sql = format!(
            "INSERT INTO world.season_brackets
             (world_id, season_id, bracket_json, digest)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (world_id, season_id) DO UPDATE
             SET bracket_json = EXCLUDED.bracket_json,
                 digest = EXCLUDED.digest,
                 created_at = now()
             RETURNING {SEASON_BRACKET_COLUMNS}"
        );

        let bracket = sqlx::query_as::<_, SeasonBracket>(&sql)
            .bind(world_id)
            .bind(&new.season_id)
            .bind(&new.bracket_json)
            .bind(&new.digest)
            .fetch_one(self.pool())
            .await?;

        Ok(bracket)
    }

    /// Loads a season's stored Liguilla bracket.
    pub async fn load_season_bracket(
        &self,
        world_id: &str,
        season_id: &str,
    ) -> Result<Option<SeasonBracket>, DbError> {
        let sql = format!(
            "SELECT {SEASON_BRACKET_COLUMNS} FROM world.season_brackets
             WHERE world_id = $1 AND season_id = $2"
        );

        let bracket = sqlx::query_as::<_, SeasonBracket>(&sql)
            .bind(world_id)
            .bind(season_id)
            .fetch_optional(self.pool())
            .await?;

        Ok(bracket)
    }

    // ── fixtures ───────────────────────────────────────────────────────────

    /// Inserts a fixture into `world.fixtures`.
    pub async fn insert_fixture(
        &self,
        world_id: &str,
        new: &NewFixture,
    ) -> Result<Fixture, DbError> {
        let sql = format!(
            "INSERT INTO world.fixtures
             (world_id, id, season_id, \"round\", leg, home_club_id, away_club_id,
              match_date, status)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
             RETURNING {FIXTURE_COLUMNS}"
        );

        let fixture = sqlx::query_as::<_, Fixture>(&sql)
            .bind(world_id)
            .bind(&new.id)
            .bind(&new.season_id)
            .bind(new.round)
            .bind(new.leg)
            .bind(&new.home_club_id)
            .bind(&new.away_club_id)
            .bind(new.match_date)
            .bind(&new.status)
            .fetch_one(self.pool())
            .await?;

        Ok(fixture)
    }

    /// Lists a season's fixtures, ordered by round, leg and date.
    pub async fn list_fixtures(
        &self,
        world_id: &str,
        season_id: &str,
    ) -> Result<Vec<Fixture>, DbError> {
        let sql = format!(
            "SELECT {FIXTURE_COLUMNS} FROM world.fixtures
             WHERE world_id = $1 AND season_id = $2
             ORDER BY \"round\", leg, match_date, id"
        );

        let fixtures = sqlx::query_as::<_, Fixture>(&sql)
            .bind(world_id)
            .bind(season_id)
            .fetch_all(self.pool())
            .await?;

        Ok(fixtures)
    }

    /// Loads one fixture by id.
    pub async fn load_fixture(
        &self,
        world_id: &str,
        fixture_id: &str,
    ) -> Result<Option<Fixture>, DbError> {
        let sql = format!(
            "SELECT {FIXTURE_COLUMNS} FROM world.fixtures
             WHERE world_id = $1 AND id = $2"
        );

        let fixture = sqlx::query_as::<_, Fixture>(&sql)
            .bind(world_id)
            .bind(fixture_id)
            .fetch_optional(self.pool())
            .await?;

        Ok(fixture)
    }

    /// Lists a season's fixtures that still have no recorded result, ordered by
    /// round, leg and date.
    ///
    /// A fixture counts as played as soon as it has a `world.match_results`
    /// row; its `status` column is not consulted.
    pub async fn list_unplayed_fixtures(
        &self,
        world_id: &str,
        season_id: &str,
    ) -> Result<Vec<Fixture>, DbError> {
        let sql = format!(
            "SELECT {FIXTURE_COLUMNS} FROM world.fixtures fixture
             WHERE fixture.world_id = $1 AND fixture.season_id = $2
               AND NOT EXISTS (
                   SELECT 1 FROM world.match_results result
                   WHERE result.world_id = fixture.world_id
                     AND result.fixture_id = fixture.id
               )
             ORDER BY fixture.\"round\", fixture.leg, fixture.match_date, fixture.id"
        );

        let fixtures = sqlx::query_as::<_, Fixture>(&sql)
            .bind(world_id)
            .bind(season_id)
            .fetch_all(self.pool())
            .await?;

        Ok(fixtures)
    }

    // ── match results ──────────────────────────────────────────────────────

    /// Records (or replaces) the result of a fixture.
    pub async fn record_match_result(
        &self,
        world_id: &str,
        new: &NewMatchResult,
    ) -> Result<MatchResult, DbError> {
        let sql = format!(
            "INSERT INTO world.match_results
             (world_id, fixture_id, home_goals, away_goals, report_json, digest)
             VALUES ($1, $2, $3, $4, $5, $6)
             ON CONFLICT (world_id, fixture_id) DO UPDATE
             SET home_goals = EXCLUDED.home_goals,
                 away_goals = EXCLUDED.away_goals,
                 report_json = EXCLUDED.report_json,
                 digest = EXCLUDED.digest,
                 created_at = now()
             RETURNING {MATCH_RESULT_COLUMNS}"
        );

        let result = sqlx::query_as::<_, MatchResult>(&sql)
            .bind(world_id)
            .bind(&new.fixture_id)
            .bind(new.home_goals)
            .bind(new.away_goals)
            .bind(&new.report_json)
            .bind(&new.digest)
            .fetch_one(self.pool())
            .await?;

        Ok(result)
    }

    /// Loads the stored result for a fixture.
    pub async fn load_match_result(
        &self,
        world_id: &str,
        fixture_id: &str,
    ) -> Result<Option<MatchResult>, DbError> {
        let sql = format!(
            "SELECT {MATCH_RESULT_COLUMNS} FROM world.match_results
             WHERE world_id = $1 AND fixture_id = $2"
        );

        let result = sqlx::query_as::<_, MatchResult>(&sql)
            .bind(world_id)
            .bind(fixture_id)
            .fetch_optional(self.pool())
            .await?;

        Ok(result)
    }

    /// Lists every result of a season joined with the fixture it belongs to.
    ///
    /// Rows carry the home and away clubs so callers can rebuild a table
    /// without a second query.
    pub async fn list_season_results(
        &self,
        world_id: &str,
        season_id: &str,
    ) -> Result<Vec<SeasonResult>, DbError> {
        let results = sqlx::query_as::<_, SeasonResult>(
            "SELECT result.fixture_id AS fixture_id,
                    fixture.\"round\" AS \"round\",
                    fixture.home_club_id AS home_club_id,
                    fixture.away_club_id AS away_club_id,
                    result.home_goals AS home_goals,
                    result.away_goals AS away_goals
             FROM world.match_results result
             JOIN world.fixtures fixture
               ON fixture.world_id = result.world_id
              AND fixture.id = result.fixture_id
             WHERE result.world_id = $1 AND fixture.season_id = $2
             ORDER BY fixture.\"round\", fixture.leg, fixture.match_date, fixture.id",
        )
        .bind(world_id)
        .bind(season_id)
        .fetch_all(self.pool())
        .await?;

        Ok(results)
    }

    // ── transfers ──────────────────────────────────────────────────────────

    /// Records a transfer into `world.transfers`.
    pub async fn record_transfer(
        &self,
        world_id: &str,
        new: &NewTransfer,
    ) -> Result<Transfer, DbError> {
        let sql = format!(
            "INSERT INTO world.transfers
             (world_id, id, season_id, player_id, from_club_id, to_club_id,
              fee_cents, wage_cents)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
             RETURNING {TRANSFER_COLUMNS}"
        );

        let transfer = sqlx::query_as::<_, Transfer>(&sql)
            .bind(world_id)
            .bind(&new.id)
            .bind(&new.season_id)
            .bind(&new.player_id)
            .bind(new.from_club_id.as_deref())
            .bind(&new.to_club_id)
            .bind(new.fee_cents)
            .bind(new.wage_cents)
            .fetch_one(self.pool())
            .await?;

        Ok(transfer)
    }

    /// Lists a season's transfers, oldest first.
    pub async fn list_transfers(
        &self,
        world_id: &str,
        season_id: &str,
    ) -> Result<Vec<Transfer>, DbError> {
        let sql = format!(
            "SELECT {TRANSFER_COLUMNS} FROM world.transfers
             WHERE world_id = $1 AND season_id = $2
             ORDER BY created_at, id"
        );

        let transfers = sqlx::query_as::<_, Transfer>(&sql)
            .bind(world_id)
            .bind(season_id)
            .fetch_all(self.pool())
            .await?;

        Ok(transfers)
    }

    // ── standings ──────────────────────────────────────────────────────────

    /// Inserts or updates a club's standings row.
    pub async fn upsert_standing(
        &self,
        world_id: &str,
        new: &NewStanding,
    ) -> Result<Standing, DbError> {
        let sql = format!(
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
                 \"position\" = EXCLUDED.\"position\"
             RETURNING {STANDING_COLUMNS}"
        );

        let standing = sqlx::query_as::<_, Standing>(&sql)
            .bind(world_id)
            .bind(&new.season_id)
            .bind(&new.club_id)
            .bind(new.played)
            .bind(new.won)
            .bind(new.drawn)
            .bind(new.lost)
            .bind(new.goals_for)
            .bind(new.goals_against)
            .bind(new.points)
            .bind(new.position)
            .fetch_one(self.pool())
            .await?;

        Ok(standing)
    }

    /// Lists a season's standings, ordered by table position.
    pub async fn list_standings(
        &self,
        world_id: &str,
        season_id: &str,
    ) -> Result<Vec<Standing>, DbError> {
        let sql = format!(
            "SELECT {STANDING_COLUMNS} FROM world.standings
             WHERE world_id = $1 AND season_id = $2
             ORDER BY \"position\", club_id"
        );

        let standings = sqlx::query_as::<_, Standing>(&sql)
            .bind(world_id)
            .bind(season_id)
            .fetch_all(self.pool())
            .await?;

        Ok(standings)
    }

    // ── player availability ────────────────────────────────────────────────

    /// Inserts or updates a player's availability entry of a given kind.
    pub async fn set_player_availability(
        &self,
        world_id: &str,
        new: &NewPlayerAvailability,
    ) -> Result<PlayerAvailability, DbError> {
        let id = ulid::Ulid::new().to_string();

        let sql = format!(
            "INSERT INTO world.player_availability
             (world_id, id, player_id, kind, reason, matches_remaining)
             VALUES ($1, $2, $3, $4, $5, $6)
             ON CONFLICT (world_id, player_id, kind) DO UPDATE
             SET reason = EXCLUDED.reason,
                 matches_remaining = EXCLUDED.matches_remaining
             RETURNING {AVAILABILITY_COLUMNS}"
        );

        let availability = sqlx::query_as::<_, PlayerAvailability>(&sql)
            .bind(world_id)
            .bind(&id)
            .bind(&new.player_id)
            .bind(&new.kind)
            .bind(&new.reason)
            .bind(new.matches_remaining)
            .fetch_one(self.pool())
            .await?;

        Ok(availability)
    }

    /// Lists players at a club who still have matches left on an injury or suspension.
    pub async fn list_unavailable_players(
        &self,
        world_id: &str,
        club_id: &str,
    ) -> Result<Vec<UnavailablePlayer>, DbError> {
        let unavailable = sqlx::query_as::<_, UnavailablePlayer>(
            "SELECT DISTINCT availability.world_id, availability.player_id,
                    player.name AS player_name, availability.kind, availability.reason,
                    availability.matches_remaining
             FROM world.player_availability availability
             JOIN world.players player
               ON player.world_id = availability.world_id
              AND player.id = availability.player_id
             JOIN world.contracts contract
               ON contract.world_id = availability.world_id
              AND contract.player_id = availability.player_id
             WHERE availability.world_id = $1
               AND contract.club_id = $2
               AND contract.active
               AND availability.matches_remaining > 0
             ORDER BY player.name, availability.kind",
        )
        .bind(world_id)
        .bind(club_id)
        .fetch_all(self.pool())
        .await?;

        Ok(unavailable)
    }

    // ── discipline ─────────────────────────────────────────────────────────

    /// Reads a round's card totals from the stored match reports.
    ///
    /// Every fixture of the season/round that already has a
    /// `world.match_results` row is scanned. Only `player_id` and `kind`
    /// (`yellow` / `red`) are read, so card totals stay a pure function of the
    /// reports and never depend on the wall clock.
    pub async fn round_card_tallies(
        &self,
        world_id: &str,
        season_id: &str,
        round: i32,
    ) -> Result<Vec<RoundCardTally>, DbError> {
        let rows = sqlx::query_as::<_, (String, i64, i64)>(
            "SELECT card ->> 'player_id' AS player_id,
                    count(*) FILTER (WHERE card ->> 'kind' = 'yellow')::bigint AS yellows,
                    count(*) FILTER (WHERE card ->> 'kind' = 'red')::bigint AS reds
             FROM world.match_results result
             JOIN world.fixtures fixture
               ON fixture.world_id = result.world_id
              AND fixture.id = result.fixture_id
             CROSS JOIN LATERAL jsonb_array_elements(
                 COALESCE(result.report_json -> 'cards', '[]'::jsonb)
             ) AS card
             WHERE result.world_id = $1
               AND fixture.season_id = $2
               AND fixture.\"round\" = $3
             GROUP BY card ->> 'player_id'
             ORDER BY player_id",
        )
        .bind(world_id)
        .bind(season_id)
        .bind(round)
        .fetch_all(self.pool())
        .await?;

        Ok(rows
            .into_iter()
            .map(|(player_id, yellows, reds)| RoundCardTally {
                player_id,
                yellows: i32::try_from(yellows).unwrap_or(i32::MAX),
                reds: i32::try_from(reds).unwrap_or(i32::MAX),
            })
            .collect())
    }

    /// Applies one round's discipline atomically.
    ///
    /// Existing bans for players contracted to `playing_club_ids` are
    /// decremented first (those clubs just played, so the banned players served
    /// one match); a ban on its last match is deleted. Then the round's cards
    /// are folded into `world.player_card_totals`, and bans are inserted:
    ///
    /// * every red card adds one match;
    /// * every yellow-card threshold crossed (`3`, `6`, `9`, ...) adds one
    ///   match;
    /// * a ban that already exists is extended, never overwritten.
    ///
    /// `cards` is expected in deterministic player-id order. Everything runs in
    /// one transaction, so a round can never record cards without bans or
    /// decrement bans without recording the round.
    pub async fn apply_round_discipline(
        &self,
        world_id: &str,
        season_id: &str,
        playing_club_ids: &[String],
        cards: &[RoundCardTally],
    ) -> Result<(), DbError> {
        if playing_club_ids.is_empty() && cards.is_empty() {
            return Ok(());
        }

        let mut tx = self.pool().begin().await?;

        // Serving a ban happens before new cards land, so a player booked in
        // this very round can still extend a ban that already existed. Rows on
        // their last match are deleted instead of decremented to zero, because
        // the table only stores live bans (`matches_remaining > 0`).
        for club_id in playing_club_ids {
            sqlx::query(
                "DELETE FROM world.player_bans ban
                 WHERE ban.world_id = $1
                   AND ban.season_id = $2
                   AND ban.matches_remaining = 1
                   AND ban.player_id IN (
                       SELECT contract.player_id
                       FROM world.contracts contract
                       WHERE contract.world_id = $1
                         AND contract.club_id = $3
                         AND contract.active
                   )",
            )
            .bind(world_id)
            .bind(season_id)
            .bind(club_id)
            .execute(&mut *tx)
            .await?;

            sqlx::query(
                "UPDATE world.player_bans ban
                 SET matches_remaining = ban.matches_remaining - 1
                 WHERE ban.world_id = $1
                   AND ban.season_id = $2
                   AND ban.matches_remaining > 1
                   AND ban.player_id IN (
                       SELECT contract.player_id
                       FROM world.contracts contract
                       WHERE contract.world_id = $1
                         AND contract.club_id = $3
                         AND contract.active
                   )",
            )
            .bind(world_id)
            .bind(season_id)
            .bind(club_id)
            .execute(&mut *tx)
            .await?;
        }

        sqlx::query(
            "DELETE FROM world.player_bans
             WHERE world_id = $1 AND season_id = $2 AND matches_remaining <= 0",
        )
        .bind(world_id)
        .bind(season_id)
        .execute(&mut *tx)
        .await?;

        for tally in cards {
            if tally.yellows == 0 && tally.reds == 0 {
                continue;
            }

            let (yellows, _reds): (i32, i32) = sqlx::query_as(
                "INSERT INTO world.player_card_totals
                 (world_id, season_id, player_id, yellows, reds)
                 VALUES ($1, $2, $3, $4, $5)
                 ON CONFLICT (world_id, season_id, player_id) DO UPDATE
                 SET yellows = world.player_card_totals.yellows + EXCLUDED.yellows,
                     reds = world.player_card_totals.reds + EXCLUDED.reds,
                     updated_at = now()
                 RETURNING yellows, reds",
            )
            .bind(world_id)
            .bind(season_id)
            .bind(&tally.player_id)
            .bind(tally.yellows)
            .bind(tally.reds)
            .fetch_one(&mut *tx)
            .await?;

            let previous_yellows = yellows - tally.yellows;
            let thresholds_crossed = yellows / 3 - previous_yellows / 3;
            let matches = tally.reds + thresholds_crossed;
            if matches <= 0 {
                continue;
            }

            let reason = if tally.reds > 0 {
                "red card".to_owned()
            } else {
                format!("{} yellow cards", (yellows / 3) * 3)
            };

            sqlx::query(
                "INSERT INTO world.player_bans
                 (world_id, season_id, player_id, matches_remaining, reason)
                 VALUES ($1, $2, $3, $4, $5)
                 ON CONFLICT (world_id, season_id, player_id) DO UPDATE
                 SET matches_remaining = world.player_bans.matches_remaining
                         + EXCLUDED.matches_remaining,
                     reason = EXCLUDED.reason",
            )
            .bind(world_id)
            .bind(season_id)
            .bind(&tally.player_id)
            .bind(matches)
            .bind(&reason)
            .execute(&mut *tx)
            .await?;
        }

        tx.commit().await?;
        Ok(())
    }

    /// Settles injuries for one completed round.
    ///
    /// Existing injuries at every club that played the round tick down by one
    /// match (the player sat out), and rows that reach zero are deleted before
    /// the round's new injuries land. New injuries are read from the stored
    /// match reports and upserted by `(world_id, player_id, kind)`: an already
    /// injured player gets `max(existing, new)` matches so a fresh knock never
    /// shortens an ongoing recovery. The whole update runs in one transaction.
    pub async fn apply_round_injuries(
        &self,
        world_id: &str,
        season_id: &str,
        playing_club_ids: &[String],
        round: i32,
    ) -> Result<(), DbError> {
        let mut tx = self.pool().begin().await?;

        // Serving an injury happens before new injuries land, so a player hurt
        // in this round starts missing matches from the next one.
        for club_id in playing_club_ids {
            sqlx::query(
                "DELETE FROM world.player_availability availability
                 WHERE availability.world_id = $1
                   AND availability.kind = 'injury'
                   AND availability.matches_remaining = 1
                   AND availability.player_id IN (
                       SELECT contract.player_id
                       FROM world.contracts contract
                       WHERE contract.world_id = $1
                         AND contract.club_id = $2
                         AND contract.active
                   )",
            )
            .bind(world_id)
            .bind(club_id)
            .execute(&mut *tx)
            .await?;

            sqlx::query(
                "UPDATE world.player_availability availability
                 SET matches_remaining = availability.matches_remaining - 1
                 WHERE availability.world_id = $1
                   AND availability.kind = 'injury'
                   AND availability.matches_remaining > 1
                   AND availability.player_id IN (
                       SELECT contract.player_id
                       FROM world.contracts contract
                       WHERE contract.world_id = $1
                         AND contract.club_id = $2
                         AND contract.active
                   )",
            )
            .bind(world_id)
            .bind(club_id)
            .execute(&mut *tx)
            .await?;
        }

        // Only the `injuries` array of this round's stored reports feeds the
        // write, so the result stays a pure function of persisted data.
        let injured: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT injury ->> 'player_id' AS player_id
             FROM world.match_results result
             JOIN world.fixtures fixture
               ON fixture.world_id = result.world_id
              AND fixture.id = result.fixture_id
             CROSS JOIN LATERAL jsonb_array_elements(
                 COALESCE(result.report_json -> 'injuries', '[]'::jsonb)
             ) AS injury
             WHERE result.world_id = $1
               AND fixture.season_id = $2
               AND fixture.\"round\" = $3
             ORDER BY player_id",
        )
        .bind(world_id)
        .bind(season_id)
        .bind(round)
        .fetch_all(&mut *tx)
        .await?;

        for player_id in injured {
            let matches_remaining = injury_duration(world_id, season_id, round, &player_id);
            let reason = format!("injury (round {round})");

            sqlx::query(
                "INSERT INTO world.player_availability
                 (world_id, id, player_id, kind, reason, matches_remaining)
                 VALUES ($1, $2, $3, 'injury', $4, $5)
                 ON CONFLICT (world_id, player_id, kind) DO UPDATE
                 SET matches_remaining = GREATEST(
                         world.player_availability.matches_remaining,
                         EXCLUDED.matches_remaining
                     ),
                     reason = EXCLUDED.reason",
            )
            .bind(world_id)
            .bind(ulid::Ulid::new().to_string())
            .bind(&player_id)
            .bind(&reason)
            .bind(matches_remaining)
            .execute(&mut *tx)
            .await?;
        }

        tx.commit().await?;
        Ok(())
    }

    /// Lists the bans of players with an active contract at a club.
    pub async fn list_player_bans(
        &self,
        world_id: &str,
        season_id: &str,
        club_id: &str,
    ) -> Result<Vec<PlayerBan>, DbError> {
        let bans = sqlx::query_as::<_, PlayerBan>(
            "SELECT DISTINCT ban.world_id, ban.season_id, ban.player_id,
                    ban.matches_remaining, ban.reason, ban.created_at
             FROM world.player_bans ban
             JOIN world.contracts contract
               ON contract.world_id = ban.world_id
              AND contract.player_id = ban.player_id
             WHERE ban.world_id = $1
               AND ban.season_id = $2
               AND contract.club_id = $3
               AND contract.active
             ORDER BY ban.player_id",
        )
        .bind(world_id)
        .bind(season_id)
        .bind(club_id)
        .fetch_all(self.pool())
        .await?;

        Ok(bans)
    }

    // ── tactics ────────────────────────────────────────────────────────────

    /// Loads a club's saved tactics, if it has ever saved any.
    pub async fn load_club_tactics(
        &self,
        world_id: &str,
        club_id: &str,
    ) -> Result<Option<ClubTactics>, DbError> {
        let sql = format!(
            "SELECT {TACTICS_COLUMNS} FROM world.club_tactics
             WHERE world_id = $1 AND club_id = $2"
        );

        let row = sqlx::query_as::<_, ClubTacticsRow>(&sql)
            .bind(world_id)
            .bind(club_id)
            .fetch_optional(self.pool())
            .await?;

        Ok(row.map(|row| ClubTactics {
            world_id: row.world_id,
            club_id: row.club_id,
            formation: row.formation,
            lineup: parse_lineup(&row.lineup_json),
            updated_at: row.updated_at,
        }))
    }

    /// Inserts or replaces a club's saved tactics.
    pub async fn save_club_tactics(
        &self,
        world_id: &str,
        club_id: &str,
        formation: &str,
        lineup: &[LineupPlayer],
    ) -> Result<ClubTactics, DbError> {
        let sql = format!(
            "INSERT INTO world.club_tactics
             (world_id, club_id, formation, lineup_json)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (world_id, club_id) DO UPDATE
             SET formation = EXCLUDED.formation,
                 lineup_json = EXCLUDED.lineup_json,
                 updated_at = now()
             RETURNING {TACTICS_COLUMNS}"
        );

        let row = sqlx::query_as::<_, ClubTacticsRow>(&sql)
            .bind(world_id)
            .bind(club_id)
            .bind(formation)
            .bind(lineup_json(lineup))
            .fetch_one(self.pool())
            .await?;

        Ok(ClubTactics {
            world_id: row.world_id,
            club_id: row.club_id,
            formation: row.formation,
            lineup: parse_lineup(&row.lineup_json),
            updated_at: row.updated_at,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::PgPool;

    const WORLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
    const COMPETITION: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AD";
    const CLUB_A: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0C1";
    const CLUB_B: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0C2";
    const PLAYER_A: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0D1";
    const PLAYER_B: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0D2";
    const PLAYER_C: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0D3";
    const SEASON: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0E1";
    const SEASON_B: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0E2";
    const FIXTURE_A: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0F1";
    const FIXTURE_B: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0F2";
    const CONTRACT_A: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0G1";
    const CONTRACT_B: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0G2";
    const TRANSFER_A: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0H1";
    const TRANSFER_B: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0H2";

    fn date(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 1, day).unwrap()
    }

    async fn seed_world(db: &Database) {
        db.create_world_if_missing(WORLD, "Liga MX").await.unwrap();
    }

    fn new_club(id: &str, name: &str) -> NewClub {
        NewClub {
            id: id.to_owned(),
            name: name.to_owned(),
            short_name: name[..3].to_owned(),
            budget_cents: 10_000_000,
            wage_budget_cents: 5_000_000,
            reputation: 50,
        }
    }

    fn new_player(id: &str, name: &str, position: &str) -> NewPlayer {
        NewPlayer {
            id: id.to_owned(),
            name: name.to_owned(),
            birth_date: NaiveDate::from_ymd_opt(2000, 6, 15).unwrap(),
            position: position.to_owned(),
            ability: 70,
            potential: 85,
        }
    }

    fn new_contract(
        id: &str,
        player_id: &str,
        club_id: &str,
        expires_on: NaiveDate,
        active: bool,
    ) -> NewContract {
        NewContract {
            id: id.to_owned(),
            player_id: player_id.to_owned(),
            club_id: club_id.to_owned(),
            wage_cents: 1_000_000,
            years_remaining: 2,
            signed_on: date(1),
            expires_on,
            active,
        }
    }

    async fn seed_clubs(db: &Database, world: &str) {
        db.insert_club(world, &new_club(CLUB_A, "Aguilas"))
            .await
            .unwrap();
        db.insert_club(world, &new_club(CLUB_B, "Zorros"))
            .await
            .unwrap();
    }

    async fn seed_season(db: &Database, world: &str) {
        db.create_season(
            world,
            &NewSeason {
                id: SEASON.to_owned(),
                competition_id: COMPETITION.to_owned(),
                edition_id: None,
                name: "Apertura 2026".to_owned(),
                status: "scheduled".to_owned(),
                seed: 42,
                starts_on: date(1),
                ends_on: NaiveDate::from_ymd_opt(2026, 5, 31).unwrap(),
            },
        )
        .await
        .unwrap();
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn insert_club_and_load_roundtrips(pool: PgPool) {
        let db = Database::from_pool(pool);
        seed_world(&db).await;

        let club = db
            .insert_club(WORLD, &new_club(CLUB_A, "Aguilas"))
            .await
            .unwrap();
        assert_eq!(club.world_id, WORLD);
        assert_eq!(club.id, CLUB_A);
        assert_eq!(club.name, "Aguilas");
        assert_eq!(club.short_name, "Agu");
        assert_eq!(club.budget_cents, 10_000_000);
        assert_eq!(club.wage_budget_cents, 5_000_000);
        assert_eq!(club.reputation, 50);

        let loaded = db.load_club(WORLD, CLUB_A).await.unwrap().unwrap();
        assert_eq!(loaded.name, "Aguilas");

        assert!(db.load_club(WORLD, CLUB_B).await.unwrap().is_none());
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn list_clubs_orders_by_name(pool: PgPool) {
        let db = Database::from_pool(pool);
        seed_world(&db).await;

        db.insert_club(WORLD, &new_club(CLUB_B, "Zorros"))
            .await
            .unwrap();
        db.insert_club(WORLD, &new_club(CLUB_A, "Aguilas"))
            .await
            .unwrap();

        let clubs = db.list_clubs(WORLD).await.unwrap();
        let names: Vec<&str> = clubs.iter().map(|club| club.name.as_str()).collect();
        assert_eq!(names, ["Aguilas", "Zorros"]);
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn insert_player_and_load_roundtrips(pool: PgPool) {
        let db = Database::from_pool(pool);
        seed_world(&db).await;

        let player = db
            .insert_player(WORLD, &new_player(PLAYER_A, "Memo Ochoa", "goalkeeper"))
            .await
            .unwrap();
        assert_eq!(player.id, PLAYER_A);
        assert_eq!(player.position, "goalkeeper");
        assert_eq!(player.ability, 70);
        assert_eq!(player.potential, 85);
        assert_eq!(
            player.birth_date,
            NaiveDate::from_ymd_opt(2000, 6, 15).unwrap()
        );

        let loaded = db.load_player(WORLD, PLAYER_A).await.unwrap().unwrap();
        assert_eq!(loaded.name, "Memo Ochoa");

        assert!(db.load_player(WORLD, PLAYER_B).await.unwrap().is_none());
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn list_players_returns_only_active_contracts_at_club(pool: PgPool) {
        let db = Database::from_pool(pool);
        seed_world(&db).await;
        seed_clubs(&db, WORLD).await;

        db.insert_player(WORLD, &new_player(PLAYER_A, "Ana", "forward"))
            .await
            .unwrap();
        db.insert_player(WORLD, &new_player(PLAYER_B, "Beto", "midfielder"))
            .await
            .unwrap();
        db.insert_player(WORLD, &new_player(PLAYER_C, "Carla", "defender"))
            .await
            .unwrap();

        db.insert_contract(
            WORLD,
            &new_contract(CONTRACT_A, PLAYER_A, CLUB_A, date(20), true),
        )
        .await
        .unwrap();
        db.insert_contract(
            WORLD,
            &new_contract(CONTRACT_B, PLAYER_B, CLUB_A, date(21), false),
        )
        .await
        .unwrap();
        db.insert_contract(
            WORLD,
            &new_contract(
                "01JB7Y6Q3M8ZC4R5T9V2K1X0G3",
                PLAYER_C,
                CLUB_B,
                date(22),
                true,
            ),
        )
        .await
        .unwrap();

        let players = db.list_players(WORLD, CLUB_A).await.unwrap();
        assert_eq!(players.len(), 1);
        assert_eq!(players[0].id, PLAYER_A);
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn insert_contract_and_list_orders_by_expiry(pool: PgPool) {
        let db = Database::from_pool(pool);
        seed_world(&db).await;
        seed_clubs(&db, WORLD).await;

        db.insert_player(WORLD, &new_player(PLAYER_A, "Ana", "forward"))
            .await
            .unwrap();
        db.insert_player(WORLD, &new_player(PLAYER_B, "Beto", "midfielder"))
            .await
            .unwrap();

        let later = db
            .insert_contract(
                WORLD,
                &new_contract(CONTRACT_B, PLAYER_B, CLUB_A, date(30), true),
            )
            .await
            .unwrap();
        assert_eq!(later.club_id, CLUB_A);
        assert!(later.active);

        db.insert_contract(
            WORLD,
            &new_contract(CONTRACT_A, PLAYER_A, CLUB_A, date(10), true),
        )
        .await
        .unwrap();

        let contracts = db.list_contracts(WORLD, CLUB_A).await.unwrap();
        let ids: Vec<&str> = contracts.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, [CONTRACT_A, CONTRACT_B]);
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn create_season_and_load_roundtrips(pool: PgPool) {
        let db = Database::from_pool(pool);
        seed_world(&db).await;

        let season = db
            .create_season(
                WORLD,
                &NewSeason {
                    id: SEASON.to_owned(),
                    competition_id: COMPETITION.to_owned(),
                    edition_id: None,
                    name: "Apertura 2026".to_owned(),
                    status: "scheduled".to_owned(),
                    seed: 7,
                    starts_on: date(1),
                    ends_on: date(31),
                },
            )
            .await
            .unwrap();
        assert_eq!(season.id, SEASON);
        assert_eq!(season.seed, 7);
        assert!(season.edition_id.is_none());

        let loaded = db.load_season(WORLD, SEASON).await.unwrap().unwrap();
        assert_eq!(loaded.name, "Apertura 2026");
        assert_eq!(loaded.starts_on, date(1));

        assert!(db.load_season(WORLD, FIXTURE_A).await.unwrap().is_none());
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn list_fixtures_orders_by_round_and_leg(pool: PgPool) {
        let db = Database::from_pool(pool);
        seed_world(&db).await;
        seed_clubs(&db, WORLD).await;
        seed_season(&db, WORLD).await;

        let fixture = |id: &str, round: i32, leg: i16, match_date: NaiveDate| NewFixture {
            id: id.to_owned(),
            season_id: SEASON.to_owned(),
            round,
            leg,
            home_club_id: CLUB_A.to_owned(),
            away_club_id: CLUB_B.to_owned(),
            match_date,
            status: "scheduled".to_owned(),
        };

        db.insert_fixture(WORLD, &fixture(FIXTURE_B, 2, 1, date(20)))
            .await
            .unwrap();
        db.insert_fixture(WORLD, &fixture(FIXTURE_A, 1, 1, date(10)))
            .await
            .unwrap();

        let fixtures = db.list_fixtures(WORLD, SEASON).await.unwrap();
        let ids: Vec<&str> = fixtures.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(ids, [FIXTURE_A, FIXTURE_B]);
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn record_match_result_upserts(pool: PgPool) {
        let db = Database::from_pool(pool);
        seed_world(&db).await;
        seed_clubs(&db, WORLD).await;
        seed_season(&db, WORLD).await;

        db.insert_fixture(
            WORLD,
            &NewFixture {
                id: FIXTURE_A.to_owned(),
                season_id: SEASON.to_owned(),
                round: 1,
                leg: 1,
                home_club_id: CLUB_A.to_owned(),
                away_club_id: CLUB_B.to_owned(),
                match_date: date(10),
                status: "scheduled".to_owned(),
            },
        )
        .await
        .unwrap();

        let first = db
            .record_match_result(
                WORLD,
                &NewMatchResult {
                    fixture_id: FIXTURE_A.to_owned(),
                    home_goals: 1,
                    away_goals: 0,
                    report_json: serde_json::json!({ "events": [] }),
                    digest: "digest-1".to_owned(),
                },
            )
            .await
            .unwrap();
        assert_eq!(first.home_goals, 1);
        assert_eq!(first.digest, "digest-1");

        db.record_match_result(
            WORLD,
            &NewMatchResult {
                fixture_id: FIXTURE_A.to_owned(),
                home_goals: 2,
                away_goals: 2,
                report_json: serde_json::json!({ "events": ["goal"] }),
                digest: "digest-2".to_owned(),
            },
        )
        .await
        .unwrap();

        let loaded = db
            .load_match_result(WORLD, FIXTURE_A)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(loaded.home_goals, 2);
        assert_eq!(loaded.away_goals, 2);
        assert_eq!(loaded.digest, "digest-2");
        assert_eq!(loaded.report_json["events"][0].as_str(), Some("goal"));

        assert!(
            db.load_match_result(WORLD, FIXTURE_B)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn list_transfers_orders_by_creation(pool: PgPool) {
        let db = Database::from_pool(pool);
        seed_world(&db).await;
        seed_clubs(&db, WORLD).await;
        seed_season(&db, WORLD).await;

        db.insert_player(WORLD, &new_player(PLAYER_A, "Ana", "forward"))
            .await
            .unwrap();

        let transfer = |id: &str| NewTransfer {
            id: id.to_owned(),
            season_id: SEASON.to_owned(),
            player_id: PLAYER_A.to_owned(),
            from_club_id: None,
            to_club_id: CLUB_A.to_owned(),
            fee_cents: 0,
            wage_cents: 750_000,
        };

        db.record_transfer(WORLD, &transfer(TRANSFER_A))
            .await
            .unwrap();
        db.record_transfer(WORLD, &transfer(TRANSFER_B))
            .await
            .unwrap();

        let transfers = db.list_transfers(WORLD, SEASON).await.unwrap();
        let ids: Vec<&str> = transfers.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, [TRANSFER_A, TRANSFER_B]);
        assert!(transfers[0].from_club_id.is_none());
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn upsert_standing_updates_and_orders_by_position(pool: PgPool) {
        let db = Database::from_pool(pool);
        seed_world(&db).await;
        seed_clubs(&db, WORLD).await;
        seed_season(&db, WORLD).await;

        let standing = |club: &str, position: i32, points: i32| NewStanding {
            season_id: SEASON.to_owned(),
            club_id: club.to_owned(),
            played: 1,
            won: points / 3,
            drawn: 0,
            lost: 0,
            goals_for: points,
            goals_against: 0,
            points,
            position,
        };

        db.upsert_standing(WORLD, &standing(CLUB_A, 3, 0))
            .await
            .unwrap();
        db.upsert_standing(WORLD, &standing(CLUB_B, 2, 3))
            .await
            .unwrap();

        let updated = db
            .upsert_standing(WORLD, &standing(CLUB_A, 1, 3))
            .await
            .unwrap();
        assert_eq!(updated.points, 3);
        assert_eq!(updated.position, 1);

        let standings = db.list_standings(WORLD, SEASON).await.unwrap();
        assert_eq!(standings.len(), 2);
        assert_eq!(standings[0].club_id, CLUB_A);
        assert_eq!(standings[0].points, 3);
        assert_eq!(standings[1].club_id, CLUB_B);
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn set_player_availability_upserts_and_lists_unavailable(pool: PgPool) {
        let db = Database::from_pool(pool);
        seed_world(&db).await;
        seed_clubs(&db, WORLD).await;

        db.insert_player(WORLD, &new_player(PLAYER_A, "Ana", "forward"))
            .await
            .unwrap();
        db.insert_contract(
            WORLD,
            &new_contract(CONTRACT_A, PLAYER_A, CLUB_A, date(20), true),
        )
        .await
        .unwrap();

        let injury = db
            .set_player_availability(
                WORLD,
                &NewPlayerAvailability {
                    player_id: PLAYER_A.to_owned(),
                    kind: "injury".to_owned(),
                    reason: "hamstring".to_owned(),
                    matches_remaining: 3,
                },
            )
            .await
            .unwrap();
        assert_eq!(injury.kind, "injury");
        assert_eq!(injury.matches_remaining, 3);

        let unavailable = db.list_unavailable_players(WORLD, CLUB_A).await.unwrap();
        assert_eq!(unavailable.len(), 1);
        assert_eq!(unavailable[0].player_name, "Ana");
        assert_eq!(unavailable[0].reason, "hamstring");

        let recovered = db
            .set_player_availability(
                WORLD,
                &NewPlayerAvailability {
                    player_id: PLAYER_A.to_owned(),
                    kind: "injury".to_owned(),
                    reason: "recovered early".to_owned(),
                    matches_remaining: 0,
                },
            )
            .await
            .unwrap();
        assert_eq!(recovered.matches_remaining, 0);
        assert_eq!(recovered.id, injury.id);
        assert!(
            db.list_unavailable_players(WORLD, CLUB_A)
                .await
                .unwrap()
                .is_empty()
        );

        let suspension = db
            .set_player_availability(
                WORLD,
                &NewPlayerAvailability {
                    player_id: PLAYER_A.to_owned(),
                    kind: "suspension".to_owned(),
                    reason: "red card".to_owned(),
                    matches_remaining: 1,
                },
            )
            .await
            .unwrap();
        assert_eq!(suspension.kind, "suspension");
        assert_eq!(suspension.matches_remaining, 1);

        let unavailable = db.list_unavailable_players(WORLD, CLUB_A).await.unwrap();
        assert_eq!(unavailable.len(), 1);
        assert_eq!(unavailable[0].kind, "suspension");
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn update_player_ability_changes_stats_and_reports_missing(pool: PgPool) {
        let db = Database::from_pool(pool);
        seed_world(&db).await;
        db.insert_player(WORLD, &new_player(PLAYER_A, "Ana", "forward"))
            .await
            .unwrap();

        let updated = db
            .update_player_ability(WORLD, PLAYER_A, 88, 92)
            .await
            .unwrap();
        assert_eq!(updated.id, PLAYER_A);
        assert_eq!(updated.ability, 88);
        assert_eq!(updated.potential, 92);

        let loaded = db.load_player(WORLD, PLAYER_A).await.unwrap().unwrap();
        assert_eq!(loaded.ability, 88);
        assert_eq!(loaded.potential, 92);

        let err = db
            .update_player_ability(WORLD, PLAYER_B, 60, 70)
            .await
            .unwrap_err();
        assert!(matches!(err, DbError::NotFound { .. }));
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn update_contract_moves_club_and_can_deactivate(pool: PgPool) {
        let db = Database::from_pool(pool);
        seed_world(&db).await;
        seed_clubs(&db, WORLD).await;
        db.insert_player(WORLD, &new_player(PLAYER_A, "Ana", "forward"))
            .await
            .unwrap();
        db.insert_contract(
            WORLD,
            &new_contract(CONTRACT_A, PLAYER_A, CLUB_A, date(20), true),
        )
        .await
        .unwrap();

        let expiry = date(28);
        let updated = db
            .update_contract(WORLD, CONTRACT_A, CLUB_B, 2_500_000, 3, false, expiry)
            .await
            .unwrap();
        assert_eq!(updated.club_id, CLUB_B);
        assert_eq!(updated.wage_cents, 2_500_000);
        assert_eq!(updated.years_remaining, 3);
        assert!(!updated.active);
        assert_eq!(updated.expires_on, expiry);
        // The original signing date survives the update.
        assert_eq!(updated.signed_on, date(1));

        let err = db
            .update_contract(WORLD, CONTRACT_B, CLUB_A, 1, 1, true, date(5))
            .await
            .unwrap_err();
        assert!(matches!(err, DbError::NotFound { .. }));
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn update_club_budgets_changes_both_values(pool: PgPool) {
        let db = Database::from_pool(pool);
        seed_world(&db).await;
        seed_clubs(&db, WORLD).await;

        let updated = db
            .update_club_budgets(WORLD, CLUB_A, 123, 456)
            .await
            .unwrap();
        assert_eq!(updated.budget_cents, 123);
        assert_eq!(updated.wage_budget_cents, 456);

        let loaded = db.load_club(WORLD, CLUB_A).await.unwrap().unwrap();
        assert_eq!(loaded.budget_cents, 123);
        assert_eq!(loaded.wage_budget_cents, 456);

        let err = db
            .update_club_budgets(WORLD, "01JB7Y6Q3M8ZC4R5T9V2K1X0C9", 1, 1)
            .await
            .unwrap_err();
        assert!(matches!(err, DbError::NotFound { .. }));
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn update_season_status_changes_status_and_reports_missing(pool: PgPool) {
        let db = Database::from_pool(pool);
        seed_world(&db).await;
        seed_season(&db, WORLD).await;

        let updated = db
            .update_season_status(WORLD, SEASON, "finished")
            .await
            .unwrap();
        assert_eq!(updated.status, "finished");

        let loaded = db.load_season(WORLD, SEASON).await.unwrap().unwrap();
        assert_eq!(loaded.status, "finished");

        let err = db
            .update_season_status(WORLD, SEASON_B, "finished")
            .await
            .unwrap_err();
        assert!(matches!(err, DbError::NotFound { .. }));
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn two_seasons_keep_their_own_fixtures_and_standings(pool: PgPool) {
        let db = Database::from_pool(pool);
        seed_world(&db).await;
        seed_clubs(&db, WORLD).await;
        seed_season(&db, WORLD).await;

        db.create_season(
            WORLD,
            &NewSeason {
                id: SEASON_B.to_owned(),
                competition_id: COMPETITION.to_owned(),
                edition_id: None,
                name: "Apertura 2027".to_owned(),
                status: "finished".to_owned(),
                seed: 99,
                starts_on: NaiveDate::from_ymd_opt(2027, 1, 10).unwrap(),
                ends_on: NaiveDate::from_ymd_opt(2027, 5, 31).unwrap(),
            },
        )
        .await
        .unwrap();

        for (season_id, round, fixture_id) in [
            (SEASON, 1, FIXTURE_A),
            (SEASON, 2, FIXTURE_B),
            (SEASON_B, 1, "01JB7Y6Q3M8ZC4R5T9V2K1X0F3"),
            (SEASON_B, 2, "01JB7Y6Q3M8ZC4R5T9V2K1X0F4"),
        ] {
            db.insert_fixture(
                WORLD,
                &NewFixture {
                    id: fixture_id.to_owned(),
                    season_id: season_id.to_owned(),
                    round,
                    leg: 1,
                    home_club_id: CLUB_A.to_owned(),
                    away_club_id: CLUB_B.to_owned(),
                    match_date: date(10),
                    status: "played".to_owned(),
                },
            )
            .await
            .unwrap();
        }

        for (season_id, position) in [(SEASON, 1), (SEASON_B, 2)] {
            db.upsert_standing(
                WORLD,
                &NewStanding {
                    season_id: season_id.to_owned(),
                    club_id: CLUB_A.to_owned(),
                    played: 1,
                    won: 1,
                    drawn: 0,
                    lost: 0,
                    goals_for: 2,
                    goals_against: 0,
                    points: 3,
                    position,
                },
            )
            .await
            .unwrap();
        }

        assert_eq!(db.list_fixtures(WORLD, SEASON).await.unwrap().len(), 2);
        assert_eq!(db.list_fixtures(WORLD, SEASON_B).await.unwrap().len(), 2);
        assert_eq!(db.list_standings(WORLD, SEASON).await.unwrap().len(), 1);
        assert_eq!(db.list_standings(WORLD, SEASON_B).await.unwrap().len(), 1);
        assert_eq!(
            db.list_standings(WORLD, SEASON_B).await.unwrap()[0].position,
            2
        );

        let seasons: i64 =
            sqlx::query_scalar("SELECT count(*) FROM world.seasons WHERE world_id = $1")
                .bind(WORLD)
                .fetch_one(db.pool())
                .await
                .unwrap();
        assert_eq!(seasons, 2);
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn foreign_keys_and_checks_are_enforced(pool: PgPool) {
        let db = Database::from_pool(pool);
        seed_world(&db).await;

        // Unknown world violates the FK to control.worlds.
        let missing_world = "01JB7Y6Q3M8ZC4R5T9V2K1X0ZZ";
        assert!(
            db.insert_club(missing_world, &new_club(CLUB_A, "Aguilas"))
                .await
                .is_err()
        );

        // Ability outside 1..=100 is rejected by the CHECK.
        let mut bad_player = new_player(PLAYER_A, "Ana", "forward");
        bad_player.ability = 0;
        assert!(db.insert_player(WORLD, &bad_player).await.is_err());

        // Unknown position is rejected by the CHECK.
        let bad_position = new_player(PLAYER_B, "Beto", "striker");
        assert!(db.insert_player(WORLD, &bad_position).await.is_err());

        // A fixture cannot have the same club home and away.
        seed_clubs(&db, WORLD).await;
        seed_season(&db, WORLD).await;
        let err = db
            .insert_fixture(
                WORLD,
                &NewFixture {
                    id: FIXTURE_A.to_owned(),
                    season_id: SEASON.to_owned(),
                    round: 1,
                    leg: 1,
                    home_club_id: CLUB_A.to_owned(),
                    away_club_id: CLUB_A.to_owned(),
                    match_date: date(10),
                    status: "scheduled".to_owned(),
                },
            )
            .await;
        assert!(err.is_err());
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn list_unplayed_fixtures_skips_recorded_rounds(pool: PgPool) {
        let db = Database::from_pool(pool);
        seed_world(&db).await;
        seed_clubs(&db, WORLD).await;
        seed_season(&db, WORLD).await;

        let fixture = |id: &str, round: i32, match_date: NaiveDate| NewFixture {
            id: id.to_owned(),
            season_id: SEASON.to_owned(),
            round,
            leg: 1,
            home_club_id: CLUB_A.to_owned(),
            away_club_id: CLUB_B.to_owned(),
            match_date,
            status: "scheduled".to_owned(),
        };

        db.insert_fixture(WORLD, &fixture(FIXTURE_A, 1, date(10)))
            .await
            .unwrap();
        db.insert_fixture(WORLD, &fixture(FIXTURE_B, 2, date(17)))
            .await
            .unwrap();

        db.record_match_result(
            WORLD,
            &NewMatchResult {
                fixture_id: FIXTURE_A.to_owned(),
                home_goals: 2,
                away_goals: 1,
                report_json: serde_json::json!({ "events": [] }),
                digest: "digest-a".to_owned(),
            },
        )
        .await
        .unwrap();

        let unplayed = db.list_unplayed_fixtures(WORLD, SEASON).await.unwrap();
        let ids: Vec<&str> = unplayed.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(ids, [FIXTURE_B]);

        // A season without fixtures has nothing left to play.
        assert!(
            db.list_unplayed_fixtures(WORLD, SEASON_B)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn list_season_results_joins_fixture_clubs(pool: PgPool) {
        let db = Database::from_pool(pool);
        seed_world(&db).await;
        seed_clubs(&db, WORLD).await;
        seed_season(&db, WORLD).await;

        db.insert_fixture(
            WORLD,
            &NewFixture {
                id: FIXTURE_A.to_owned(),
                season_id: SEASON.to_owned(),
                round: 1,
                leg: 1,
                home_club_id: CLUB_A.to_owned(),
                away_club_id: CLUB_B.to_owned(),
                match_date: date(10),
                status: "played".to_owned(),
            },
        )
        .await
        .unwrap();
        db.record_match_result(
            WORLD,
            &NewMatchResult {
                fixture_id: FIXTURE_A.to_owned(),
                home_goals: 3,
                away_goals: 0,
                report_json: serde_json::json!({ "events": [] }),
                digest: "digest-a".to_owned(),
            },
        )
        .await
        .unwrap();

        let results = db.list_season_results(WORLD, SEASON).await.unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].fixture_id, FIXTURE_A);
        assert_eq!(results[0].round, 1);
        assert_eq!(results[0].home_club_id, CLUB_A);
        assert_eq!(results[0].away_club_id, CLUB_B);
        assert_eq!(results[0].home_goals, 3);
        assert_eq!(results[0].away_goals, 0);

        assert!(
            db.list_season_results(WORLD, SEASON_B)
                .await
                .unwrap()
                .is_empty()
        );
    }
}
