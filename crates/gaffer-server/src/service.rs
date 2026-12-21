//! Read-only game-data requests backed by PostgreSQL.
//!
//! The transport calls [`handle`] for every request it does not answer itself.
//! All queries are runtime `sqlx` queries against the pool exposed by
//! [`gaffer_db::Database`], so responses stay read-only and stable.

use chrono::{DateTime, Datelike, NaiveDate, Utc};
use gaffer_db::{Club, Contract, Database, Fixture, Player, Season};
use serde_json::{Value, json};
use std::collections::HashMap;

/// Request methods served by this module.
pub const METHODS: &[&str] = &[
    "world.list",
    "world.create",
    "season.list",
    "league.table",
    "clubs.squad",
    "players.search",
    "transfers.list",
    "season.summary",
    "liguilla.bracket",
    "matches.report",
    "fixtures.list",
];

/// Returns whether `name` is a database-backed request method.
pub fn is_method(name: &str) -> bool {
    METHODS.contains(&name)
        || crate::world_create::is_method(name)
        || crate::session::is_method(name)
        || crate::advance::is_method(name)
        || crate::live::is_method(name)
        || crate::offseason::is_method(name)
        || crate::transfers::is_method(name)
        || crate::contracts::is_method(name)
        || crate::tactics::is_method(name)
        || crate::ai_market::is_method(name)
        || crate::ai_contracts::is_method(name)
        || crate::training::is_method(name)
        || crate::finances::is_method(name)
        || crate::board::is_method(name)
        || crate::events::is_method(name)
}

/// An error produced while answering a request.
#[derive(Debug, Clone, PartialEq)]
pub enum RequestError {
    /// The arguments are missing or malformed.
    InvalidArgs(String),
    /// The requested world, season, club or invite does not exist.
    NotFound(String),
    /// The session token is missing, invalid, expired or revoked.
    Unauthorized(String),
    /// An optimistic concurrency conflict.
    Conflict {
        /// Human-readable message.
        message: String,
        /// Structured details such as the current version.
        details: Value,
    },
    /// The invite code exists but has expired.
    InviteExpired(String),
    /// The invite code exists but has no uses left.
    InviteExhausted(String),
    /// The world lease is held by another session.
    LeaseHeld {
        /// Human-readable message.
        message: String,
        /// Structured details such as the current epoch and owner.
        details: Value,
    },
    /// The season has no fixtures left to play.
    SeasonComplete(String),
    /// The season still has fixtures without a result.
    SeasonNotFinished(String),
    /// The session is not allowed to act for the requested club.
    NotYourClub(String),
    /// The session neither owns the club seat nor a live host lease.
    LeaseRequired(String),
    /// A transfer or wage budget cannot absorb the move.
    BudgetExceeded(String),
    /// The move would break the squad size or goalkeeper minimum.
    SquadLimit(String),
    /// The selling club and buying club are the same.
    SameClub(String),
    /// The declared free-agent/contract state does not match the database.
    FreeAgentMismatch(String),
    /// The catalog seed directory or one of its files is missing.
    CatalogMissing(String),
    /// The catalog seed is malformed or fails validation.
    CatalogInvalid(String),
    /// No database is configured, or the query failed.
    DatabaseUnavailable(String),
    /// An unexpected server-side failure.
    Internal(String),
}

impl RequestError {
    /// Stable machine-readable code sent in the response envelope.
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidArgs(_) => "invalid_args",
            Self::NotFound(_) => "not_found",
            Self::Unauthorized(_) => "unauthorized",
            Self::Conflict { .. } => "conflict",
            Self::InviteExpired(_) => "invite_expired",
            Self::InviteExhausted(_) => "invite_exhausted",
            Self::LeaseHeld { .. } => "lease_held",
            Self::SeasonComplete(_) => "season_complete",
            Self::SeasonNotFinished(_) => "season_not_finished",
            Self::NotYourClub(_) => "not_your_club",
            Self::LeaseRequired(_) => "lease_required",
            Self::BudgetExceeded(_) => "budget_exceeded",
            Self::SquadLimit(_) => "squad_limit",
            Self::SameClub(_) => "same_club",
            Self::FreeAgentMismatch(_) => "free_agent_mismatch",
            Self::CatalogMissing(_) => "catalog_missing",
            Self::CatalogInvalid(_) => "catalog_invalid",
            Self::DatabaseUnavailable(_) => "database_unavailable",
            Self::Internal(_) => "internal",
        }
    }

    /// Human-readable message sent in the response envelope.
    pub fn message(&self) -> &str {
        match self {
            Self::InvalidArgs(message)
            | Self::NotFound(message)
            | Self::Unauthorized(message)
            | Self::InviteExpired(message)
            | Self::InviteExhausted(message)
            | Self::SeasonComplete(message)
            | Self::SeasonNotFinished(message)
            | Self::NotYourClub(message)
            | Self::LeaseRequired(message)
            | Self::BudgetExceeded(message)
            | Self::SquadLimit(message)
            | Self::SameClub(message)
            | Self::FreeAgentMismatch(message)
            | Self::CatalogMissing(message)
            | Self::CatalogInvalid(message)
            | Self::DatabaseUnavailable(message)
            | Self::Internal(message) => message,
            Self::Conflict { message, .. } | Self::LeaseHeld { message, .. } => message,
        }
    }

    /// Structured details sent in the response envelope, when present.
    pub fn details(&self) -> Option<&Value> {
        match self {
            Self::Conflict { details, .. } | Self::LeaseHeld { details, .. } => Some(details),
            _ => None,
        }
    }

    pub(crate) fn invalid_args(message: impl Into<String>) -> Self {
        Self::InvalidArgs(message.into())
    }

    pub(crate) fn not_found(message: impl Into<String>) -> Self {
        Self::NotFound(message.into())
    }

    pub(crate) fn unauthorized(message: impl Into<String>) -> Self {
        Self::Unauthorized(message.into())
    }

    pub(crate) fn conflict(message: impl Into<String>, details: Value) -> Self {
        Self::Conflict {
            message: message.into(),
            details,
        }
    }

    pub(crate) fn invite_expired(message: impl Into<String>) -> Self {
        Self::InviteExpired(message.into())
    }

    pub(crate) fn invite_exhausted(message: impl Into<String>) -> Self {
        Self::InviteExhausted(message.into())
    }

    pub(crate) fn lease_held(message: impl Into<String>, details: Value) -> Self {
        Self::LeaseHeld {
            message: message.into(),
            details,
        }
    }

    pub(crate) fn season_complete(message: impl Into<String>) -> Self {
        Self::SeasonComplete(message.into())
    }

    pub(crate) fn season_not_finished(message: impl Into<String>) -> Self {
        Self::SeasonNotFinished(message.into())
    }

    pub(crate) fn not_your_club(message: impl Into<String>) -> Self {
        Self::NotYourClub(message.into())
    }

    pub(crate) fn lease_required(message: impl Into<String>) -> Self {
        Self::LeaseRequired(message.into())
    }

    pub(crate) fn budget_exceeded(message: impl Into<String>) -> Self {
        Self::BudgetExceeded(message.into())
    }

    pub(crate) fn squad_limit(message: impl Into<String>) -> Self {
        Self::SquadLimit(message.into())
    }

    pub(crate) fn same_club(message: impl Into<String>) -> Self {
        Self::SameClub(message.into())
    }

    pub(crate) fn free_agent_mismatch(message: impl Into<String>) -> Self {
        Self::FreeAgentMismatch(message.into())
    }

    pub(crate) fn catalog_missing(message: impl Into<String>) -> Self {
        Self::CatalogMissing(message.into())
    }

    pub(crate) fn catalog_invalid(message: impl Into<String>) -> Self {
        Self::CatalogInvalid(message.into())
    }

    fn unavailable(message: impl Into<String>) -> Self {
        Self::DatabaseUnavailable(message.into())
    }
}

impl From<sqlx::Error> for RequestError {
    fn from(error: sqlx::Error) -> Self {
        Self::unavailable(format!("database query failed: {error}"))
    }
}

impl From<gaffer_db::DbError> for RequestError {
    fn from(error: gaffer_db::DbError) -> Self {
        Self::unavailable(format!("database query failed: {error}"))
    }
}

/// Answers a database-backed request.
///
/// `db` is `None` when the server started without a usable database; every
/// method then fails with [`RequestError::DatabaseUnavailable`].
pub async fn handle(
    db: Option<&Database>,
    name: &str,
    args: &Value,
) -> Result<Value, RequestError> {
    let db = db.ok_or_else(|| {
        RequestError::unavailable(format!("{name} requires a database connection"))
    })?;

    if crate::world_create::is_method(name) {
        return crate::world_create::handle(db, name, args).await;
    }

    if crate::session::is_method(name) {
        return crate::session::handle(db, name, args).await;
    }

    if crate::advance::is_method(name) {
        return crate::advance::handle(db, name, args).await;
    }

    if crate::live::is_method(name) {
        return crate::live::handle(db, name, args).await;
    }

    if crate::offseason::is_method(name) {
        return crate::offseason::handle(db, name, args).await;
    }

    if crate::transfers::is_method(name) {
        return crate::transfers::handle(db, name, args).await;
    }

    if crate::contracts::is_method(name) {
        return crate::contracts::handle(db, name, args).await;
    }

    if crate::tactics::is_method(name) {
        return crate::tactics::handle(db, name, args).await;
    }

    if crate::ai_market::is_method(name) {
        return crate::ai_market::handle(db, name, args).await;
    }

    if crate::ai_contracts::is_method(name) {
        return crate::ai_contracts::handle(db, name, args).await;
    }

    if crate::training::is_method(name) {
        return crate::training::handle(db, name, args).await;
    }

    if crate::finances::is_method(name) {
        return crate::finances::handle(db, name, args).await;
    }

    if crate::board::is_method(name) {
        return crate::board::handle(db, name, args).await;
    }

    if crate::events::is_method(name) {
        return crate::events::handle(db, name, args).await;
    }

    match name {
        "world.list" => world_list(db, args).await,
        "season.list" => season_list(db, args).await,
        "league.table" => league_table(db, args).await,
        "clubs.squad" => clubs_squad(db, args).await,
        "players.search" => players_search(db, args).await,
        "transfers.list" => transfers_list(db, args).await,
        "season.summary" => season_summary(db, args).await,
        "liguilla.bracket" => liguilla_bracket(db, args).await,
        "matches.report" => match_report(db, args).await,
        "fixtures.list" => fixtures_list(db, args).await,
        other => Err(RequestError::Internal(format!(
            "request method not routed: {other}"
        ))),
    }
}

// ── handlers ───────────────────────────────────────────────────────────────

async fn world_list(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let worlds = sqlx::query_as::<_, WorldRow>(
        "SELECT id, name, status, created_at
         FROM control.worlds
         ORDER BY created_at, id",
    )
    .fetch_all(db.pool())
    .await?;

    // `token` is optional: an invalid, expired or revoked token simply yields
    // empty `your_clubs` lists instead of failing the request.
    let mut owned_by_world: HashMap<String, Vec<Value>> = HashMap::new();
    let token = args
        .get("token")
        .and_then(Value::as_str)
        .filter(|token| !token.trim().is_empty());
    if let Some(token) = token
        && let Ok((_session, account)) = crate::session::authenticate(db, token).await
    {
        for owned in db.list_clubs_owned_by_account(&account.id).await? {
            owned_by_world
                .entry(owned.world_id)
                .or_default()
                .push(json!({
                    "club_id": owned.club_id,
                    "club_name": owned.club_name,
                    "club_short_name": owned.club_short_name,
                }));
        }
    }

    let worlds: Vec<Value> = worlds
        .iter()
        .map(|world| {
            json!({
                "id": &world.id,
                "name": &world.name,
                "status": &world.status,
                "created_at": world.created_at,
                "your_clubs": owned_by_world.get(&world.id).cloned().unwrap_or_default(),
            })
        })
        .collect();

    Ok(json!({ "worlds": worlds }))
}

async fn season_list(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_id(args, "world_id")?;
    ensure_world(db, &world_id).await?;

    let seasons = sqlx::query_as::<_, Season>(
        "SELECT world_id, id, competition_id, edition_id, name, status, seed,
                starts_on, ends_on
         FROM world.seasons
         WHERE world_id = $1
         ORDER BY starts_on, id",
    )
    .bind(&world_id)
    .fetch_all(db.pool())
    .await?;

    let seasons: Vec<Value> = seasons.iter().map(season_value).collect();

    Ok(json!({ "seasons": seasons }))
}

async fn league_table(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_id(args, "world_id")?;
    let season_id = required_id(args, "season_id")?;
    ensure_world(db, &world_id).await?;
    ensure_season(db, &world_id, &season_id).await?;

    let rows = sqlx::query_as::<_, LeagueRow>(
        "SELECT standing.\"position\" AS position,
                standing.club_id AS club_id,
                club.name AS club_name,
                standing.played AS played,
                standing.won AS won,
                standing.drawn AS drawn,
                standing.lost AS lost,
                standing.goals_for AS goals_for,
                standing.goals_against AS goals_against,
                standing.points AS points
         FROM world.standings standing
         JOIN world.clubs club
           ON club.world_id = standing.world_id
          AND club.id = standing.club_id
         WHERE standing.world_id = $1 AND standing.season_id = $2
         ORDER BY standing.\"position\", standing.club_id",
    )
    .bind(&world_id)
    .bind(&season_id)
    .fetch_all(db.pool())
    .await?;

    let rows: Vec<Value> = rows.iter().map(league_row_value).collect();

    Ok(json!({
        "world_id": world_id,
        "season_id": season_id,
        "rows": rows,
    }))
}

async fn clubs_squad(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_id(args, "world_id")?;
    let club_id = required_id(args, "club_id")?;
    ensure_world(db, &world_id).await?;

    let club = db
        .load_club(&world_id, &club_id)
        .await?
        .ok_or_else(|| RequestError::not_found(format!("club not found: {club_id}")))?;

    let players = db.list_players(&world_id, &club_id).await?;
    let contracts: Vec<Contract> = db
        .list_contracts(&world_id, &club_id)
        .await?
        .into_iter()
        .filter(|contract| contract.active)
        .collect();

    // Bans live inside a season; expose the newest season's bans. Without a
    // season yet, every player is reported as free (`banned_matches = 0`).
    let newest_season: Option<(String, NaiveDate)> = sqlx::query_as(
        "SELECT id, starts_on FROM world.seasons
         WHERE world_id = $1
         ORDER BY starts_on DESC, id DESC
         LIMIT 1",
    )
    .bind(&world_id)
    .fetch_optional(db.pool())
    .await?;

    let season_id = newest_season.as_ref().map(|(id, _)| id.clone());
    let reference_date = newest_season.as_ref().map(|(_, date)| *date);

    let banned: HashMap<String, i32> = match season_id {
        Some(season_id) => db
            .list_player_bans(&world_id, &season_id, &club_id)
            .await?
            .into_iter()
            .map(|ban| (ban.player_id, ban.matches_remaining))
            .collect(),
        None => HashMap::new(),
    };

    // Injuries are not season-scoped, so every live injury row for the club is
    // exposed. `0` means the player is fit.
    let injured: HashMap<String, i16> = db
        .list_unavailable_players(&world_id, &club_id)
        .await?
        .into_iter()
        .filter(|entry| entry.kind == "injury")
        .map(|entry| (entry.player_id, entry.matches_remaining))
        .collect();

    let contract_by_player: HashMap<&str, &Contract> = contracts
        .iter()
        .map(|contract| (contract.player_id.as_str(), contract))
        .collect();

    Ok(json!({
        "club": club_value(&club),
        "players": players
            .iter()
            .map(|player| {
                let banned_matches = banned.get(&player.id).copied().unwrap_or(0);
                let injured_matches = injured.get(&player.id).copied().unwrap_or(0);
                let age = reference_date.map(|on| age_on(player.birth_date, on));
                let contract = contract_by_player.get(player.id.as_str()).copied();
                player_value(player, banned_matches, injured_matches, age, contract)
            })
            .collect::<Vec<_>>(),
        "contracts": contracts.iter().map(contract_value).collect::<Vec<_>>(),
    }))
}

/// Whole years between two calendar dates.
fn age_on(birth: NaiveDate, on: NaiveDate) -> i32 {
    let mut age = on.year() - birth.year();
    if (on.month(), on.day()) < (birth.month(), birth.day()) {
        age -= 1;
    }
    age
}

async fn players_search(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_id(args, "world_id")?;
    ensure_world(db, &world_id).await?;

    let query = optional_text(args, "query")?.filter(|text| !text.is_empty());

    let club_id = optional_id(args, "club_id")?;
    if let Some(club_id) = club_id.as_deref() {
        db.load_club(&world_id, club_id)
            .await?
            .ok_or_else(|| RequestError::not_found(format!("club not found: {club_id}")))?;
    }

    let position = match optional_text(args, "position")? {
        Some(position) => {
            if !SEARCH_POSITIONS.contains(&position.as_str()) {
                return Err(RequestError::invalid_args(format!(
                    "`position` must be one of {}",
                    SEARCH_POSITIONS.join(", ")
                )));
            }
            Some(position)
        }
        None => None,
    };

    let min_ability = optional_int(args, "min_ability", 1, Some(100))?;
    let max_ability = optional_int(args, "max_ability", 1, Some(100))?;
    if let (Some(min), Some(max)) = (min_ability, max_ability)
        && min > max
    {
        return Err(RequestError::invalid_args(
            "`min_ability` must be less than or equal to `max_ability`",
        ));
    }
    let min_potential = optional_int(args, "min_potential", 1, Some(100))?;
    let max_age = optional_int(args, "max_age", 14, Some(50))?;

    let free_agents = optional_bool(args, "free_agents")?.unwrap_or(false);
    let sort = optional_text(args, "sort")?.unwrap_or_else(|| "ability".to_owned());
    let order = optional_text(args, "order")?.unwrap_or_else(|| "desc".to_owned());
    let limit = optional_int(args, "limit", 1, Some(50))?.unwrap_or(20);
    let offset = optional_int(args, "offset", 0, None)?.unwrap_or(0);

    let order_expr = match sort.as_str() {
        "ability" => "player.ability",
        "potential" => "player.potential",
        "age" => "age",
        "name" => "player.name",
        other => {
            return Err(RequestError::invalid_args(format!(
                "`sort` must be ability, potential, age or name, got `{other}`"
            )));
        }
    };
    let direction = match order.as_str() {
        "asc" => "ASC",
        "desc" => "DESC",
        other => {
            return Err(RequestError::invalid_args(format!(
                "`order` must be asc or desc, got `{other}`"
            )));
        }
    };

    // Age is measured at the newest season's kickoff so the same world always
    // reports the same ages, even when the wall clock moves on.
    let starts_on: Option<NaiveDate> = sqlx::query_scalar(
        "SELECT starts_on FROM world.seasons
         WHERE world_id = $1
         ORDER BY starts_on DESC, id DESC
         LIMIT 1",
    )
    .bind(&world_id)
    .fetch_optional(db.pool())
    .await?;
    let reference_date = starts_on.unwrap_or_else(|| Utc::now().date_naive());

    let name_pattern = query.as_deref().map(like_pattern);

    let count_sql = format!("SELECT COUNT(*)::bigint {SEARCH_FROM} {SEARCH_WHERE}");
    let total: i64 = sqlx::query_scalar(&count_sql)
        .bind(&world_id)
        .bind(reference_date)
        .bind(name_pattern.as_deref())
        .bind(club_id.as_deref())
        .bind(position.as_deref())
        .bind(min_ability)
        .bind(max_ability)
        .bind(min_potential)
        .bind(max_age)
        .bind(free_agents)
        .fetch_one(db.pool())
        .await?;

    let select_sql = format!(
        "SELECT player.id AS player_id,
                player.name AS name,
                player.\"position\" AS position,
                player.ability AS ability,
                player.potential AS potential,
                {SEARCH_AGE} AS age,
                contract.club_id AS club_id,
                club.name AS club_name,
                contract.wage_cents AS wage_cents,
                contract.years_remaining AS years_remaining
         {SEARCH_FROM}
         {SEARCH_WHERE}
         ORDER BY {order_expr} {direction}, player.id ASC
         LIMIT $11 OFFSET $12"
    );

    let rows = sqlx::query_as::<_, PlayerSearchRow>(&select_sql)
        .bind(&world_id)
        .bind(reference_date)
        .bind(name_pattern.as_deref())
        .bind(club_id.as_deref())
        .bind(position.as_deref())
        .bind(min_ability)
        .bind(max_ability)
        .bind(min_potential)
        .bind(max_age)
        .bind(free_agents)
        .bind(limit)
        .bind(offset)
        .fetch_all(db.pool())
        .await?;

    let players: Vec<Value> = rows
        .iter()
        .map(|row| {
            json!({
                "player_id": &row.player_id,
                "name": &row.name,
                "position": &row.position,
                "ability": row.ability,
                "potential": row.potential,
                "age": row.age,
                "club_id": &row.club_id,
                "club_name": &row.club_name,
                "wage_cents": row.wage_cents,
                "years_remaining": row.years_remaining,
                "asking_price_cents": crate::market::asking_price_cents(row.ability),
                "expected_wage_cents": crate::market::wage_cents_for(row.ability),
                "free_agent": row.club_id.is_none(),
            })
        })
        .collect();

    Ok(json!({
        "world_id": world_id,
        "total": total,
        "players": players,
    }))
}

async fn transfers_list(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_id(args, "world_id")?;
    let season_id = optional_id(args, "season_id")?;
    ensure_world(db, &world_id).await?;
    if let Some(season_id) = season_id.as_deref() {
        ensure_season(db, &world_id, season_id).await?;
    }

    let transfers = sqlx::query_as::<_, TransferRow>(
        "SELECT transfer.id AS id,
                transfer.world_id AS world_id,
                transfer.season_id AS season_id,
                transfer.player_id AS player_id,
                player.name AS player_name,
                transfer.from_club_id AS from_club_id,
                from_club.name AS from_club_name,
                transfer.to_club_id AS to_club_id,
                to_club.name AS to_club_name,
                transfer.fee_cents AS fee_cents,
                transfer.wage_cents AS wage_cents,
                transfer.created_at AS created_at
         FROM world.transfers transfer
         JOIN world.players player
           ON player.world_id = transfer.world_id
          AND player.id = transfer.player_id
         JOIN world.clubs to_club
           ON to_club.world_id = transfer.world_id
          AND to_club.id = transfer.to_club_id
         LEFT JOIN world.clubs from_club
           ON from_club.world_id = transfer.world_id
          AND from_club.id = transfer.from_club_id
         WHERE transfer.world_id = $1
           AND ($2::text IS NULL OR transfer.season_id = $2)
         ORDER BY transfer.created_at, transfer.id",
    )
    .bind(&world_id)
    .bind(season_id.as_deref())
    .fetch_all(db.pool())
    .await?;

    let transfers: Vec<Value> = transfers
        .iter()
        .map(|transfer| {
            json!({
                "id": &transfer.id,
                "world_id": &transfer.world_id,
                "season_id": &transfer.season_id,
                "player_id": &transfer.player_id,
                "player_name": &transfer.player_name,
                "from_club_id": &transfer.from_club_id,
                "from_club_name": &transfer.from_club_name,
                "to_club_id": &transfer.to_club_id,
                "to_club_name": &transfer.to_club_name,
                "fee_cents": transfer.fee_cents,
                "wage_cents": transfer.wage_cents,
                "created_at": transfer.created_at,
            })
        })
        .collect();

    Ok(json!({ "transfers": transfers }))
}

async fn season_summary(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_id(args, "world_id")?;
    let season_id = required_id(args, "season_id")?;
    ensure_world(db, &world_id).await?;

    let season = db
        .load_season(&world_id, &season_id)
        .await?
        .ok_or_else(|| RequestError::not_found(format!("season not found: {season_id}")))?;

    let counts = sqlx::query_as::<_, SummaryCounts>(
        "SELECT
            (SELECT count(*) FROM world.clubs WHERE world_id = $1) AS clubs,
            (SELECT count(*) FROM world.players WHERE world_id = $1) AS players,
            (SELECT count(*) FROM world.fixtures
              WHERE world_id = $1 AND season_id = $2) AS fixtures,
            (SELECT count(*) FROM world.standings
              WHERE world_id = $1 AND season_id = $2) AS standings,
            (SELECT count(*) FROM world.transfers
              WHERE world_id = $1 AND season_id = $2) AS transfers,
            (SELECT count(*)
               FROM world.match_results result
               JOIN world.fixtures fixture
                 ON fixture.world_id = result.world_id
                AND fixture.id = result.fixture_id
              WHERE result.world_id = $1 AND fixture.season_id = $2) AS results,
            (SELECT COALESCE(SUM(result.home_goals + result.away_goals), 0)::bigint
               FROM world.match_results result
               JOIN world.fixtures fixture
                 ON fixture.world_id = result.world_id
                AND fixture.id = result.fixture_id
              WHERE result.world_id = $1 AND fixture.season_id = $2) AS total_goals",
    )
    .bind(&world_id)
    .bind(&season_id)
    .fetch_one(db.pool())
    .await?;

    // A table leader only becomes the champion once the season is finished;
    // mid-season the standings leader is just the current leader.
    let champion = if season.status == "finished" {
        sqlx::query_as::<_, LeagueRow>(
            "SELECT standing.\"position\" AS position,
                    standing.club_id AS club_id,
                    club.name AS club_name,
                    standing.played AS played,
                    standing.won AS won,
                    standing.drawn AS drawn,
                    standing.lost AS lost,
                    standing.goals_for AS goals_for,
                    standing.goals_against AS goals_against,
                    standing.points AS points
             FROM world.standings standing
             JOIN world.clubs club
               ON club.world_id = standing.world_id
              AND club.id = standing.club_id
             WHERE standing.world_id = $1
               AND standing.season_id = $2
               AND standing.\"position\" = 1
             ORDER BY standing.club_id
             LIMIT 1",
        )
        .bind(&world_id)
        .bind(&season_id)
        .fetch_optional(db.pool())
        .await?
        .map(|row| league_row_value(&row))
        .unwrap_or(Value::Null)
    } else {
        Value::Null
    };

    let awards = season_awards(db, &world_id, &season_id).await?;

    Ok(json!({
        "season": season_value(&season),
        "champion": champion,
        "matches_played": counts.results,
        "total_goals": counts.total_goals,
        "counts": {
            "clubs": counts.clubs,
            "players": counts.players,
            "fixtures": counts.fixtures,
            "standings": counts.standings,
            "transfers": counts.transfers,
            "results": counts.results,
        },
        "awards": awards,
    }))
}

/// Maximum entries returned for each awards list.
const AWARD_LIMIT: usize = 5;

/// Aggregates goals and assists for one season from the stored match reports.
async fn season_awards(
    db: &Database,
    world_id: &str,
    season_id: &str,
) -> Result<Value, sqlx::Error> {
    let reports = sqlx::query_as::<_, SeasonReportRow>(
        "SELECT fixture.home_club_id AS home_club_id,
                fixture.away_club_id AS away_club_id,
                result.report_json AS report_json
         FROM world.match_results result
         JOIN world.fixtures fixture
           ON fixture.world_id = result.world_id
          AND fixture.id = result.fixture_id
         WHERE result.world_id = $1
           AND fixture.season_id = $2
         ORDER BY fixture.match_date, fixture.id",
    )
    .bind(world_id)
    .bind(season_id)
    .fetch_all(db.pool())
    .await?;

    let mut tallies: HashMap<String, AwardTally> = HashMap::new();

    for report in &reports {
        for scorer in report_entries(&report.report_json, "home_scorers") {
            record_award(&mut tallies, scorer, &report.home_club_id, true);
        }
        for scorer in report_entries(&report.report_json, "away_scorers") {
            record_award(&mut tallies, scorer, &report.away_club_id, true);
        }
        for assist in report_entries(&report.report_json, "assists") {
            let club_id = match assist.get("team").and_then(Value::as_str) {
                Some("home") => Some(report.home_club_id.as_str()),
                Some("away") => Some(report.away_club_id.as_str()),
                _ => None,
            };
            if let Some(club_id) = club_id {
                record_award(&mut tallies, assist, club_id, false);
            }
        }
    }

    let players = sqlx::query_as::<_, PlayerNameRow>(
        "SELECT id, name FROM world.players WHERE world_id = $1",
    )
    .bind(world_id)
    .fetch_all(db.pool())
    .await?;
    let player_names: HashMap<String, String> =
        players.into_iter().map(|row| (row.id, row.name)).collect();

    for tally in tallies.values_mut() {
        if tally.player_name.is_empty()
            && let Some(name) = player_names.get(&tally.player_id)
        {
            tally.player_name.clone_from(name);
        }
    }

    let clubs =
        sqlx::query_as::<_, ClubNameRow>("SELECT id, name FROM world.clubs WHERE world_id = $1")
            .bind(world_id)
            .fetch_all(db.pool())
            .await?;
    let club_names: HashMap<String, String> =
        clubs.into_iter().map(|row| (row.id, row.name)).collect();

    let club_name = |club_id: &str| club_names.get(club_id).cloned().unwrap_or_default();

    let mut ranked: Vec<&AwardTally> = tallies.values().collect();

    ranked.sort_by(|a, b| {
        b.goals
            .cmp(&a.goals)
            .then_with(|| a.player_id.cmp(&b.player_id))
    });
    let top_scorers: Vec<Value> = ranked
        .iter()
        .filter(|tally| tally.goals > 0)
        .take(AWARD_LIMIT)
        .map(|tally| {
            json!({
                "player_id": &tally.player_id,
                "player_name": &tally.player_name,
                "club_id": &tally.club_id,
                "club_name": club_name(&tally.club_id),
                "goals": tally.goals,
            })
        })
        .collect();

    ranked.sort_by(|a, b| {
        b.assists
            .cmp(&a.assists)
            .then_with(|| a.player_id.cmp(&b.player_id))
    });
    let top_assists: Vec<Value> = ranked
        .iter()
        .filter(|tally| tally.assists > 0)
        .take(AWARD_LIMIT)
        .map(|tally| {
            json!({
                "player_id": &tally.player_id,
                "player_name": &tally.player_name,
                "club_id": &tally.club_id,
                "club_name": club_name(&tally.club_id),
                "assists": tally.assists,
            })
        })
        .collect();

    ranked.sort_by(|a, b| {
        mvp_score(b)
            .cmp(&mvp_score(a))
            .then_with(|| b.goals.cmp(&a.goals))
            .then_with(|| b.assists.cmp(&a.assists))
            .then_with(|| a.player_id.cmp(&b.player_id))
    });
    let mvp = ranked.first().map(|tally| {
        json!({
            "player_id": &tally.player_id,
            "player_name": &tally.player_name,
            "club_id": &tally.club_id,
            "club_name": club_name(&tally.club_id),
            "goals": tally.goals,
            "assists": tally.assists,
            "score": mvp_score(tally),
        })
    });

    Ok(json!({
        "top_scorers": top_scorers,
        "top_assists": top_assists,
        "mvp": mvp,
    }))
}

/// Returns the entries stored under `key` when the report has an array there.
fn report_entries<'a>(report: &'a Value, key: &str) -> &'a [Value] {
    match report.get(key).and_then(Value::as_array) {
        Some(entries) => entries.as_slice(),
        None => &[],
    }
}

/// Adds one goal (`is_goal`) or one assist to the player's tally.
fn record_award(
    tallies: &mut HashMap<String, AwardTally>,
    entry: &Value,
    club_id: &str,
    is_goal: bool,
) {
    let Some(player_id) = entry.get("player_id").and_then(Value::as_str) else {
        return;
    };
    let player_name = entry
        .get("player_name")
        .and_then(Value::as_str)
        .unwrap_or("");

    let tally = tallies
        .entry(player_id.to_string())
        .or_insert_with(|| AwardTally {
            player_id: player_id.to_string(),
            player_name: String::new(),
            club_id: club_id.to_string(),
            goals: 0,
            assists: 0,
        });

    if tally.player_name.is_empty() && !player_name.is_empty() {
        tally.player_name = player_name.to_string();
    }
    if tally.club_id.is_empty() {
        tally.club_id = club_id.to_string();
    }
    if is_goal {
        tally.goals += 1;
    } else {
        tally.assists += 1;
    }
}

/// Weighted score used to rank the MVP: three points per goal, two per assist.
fn mvp_score(tally: &AwardTally) -> i64 {
    i64::from(tally.goals) * 3 + i64::from(tally.assists) * 2
}

async fn liguilla_bracket(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_id(args, "world_id")?;
    let season_id = required_id(args, "season_id")?;
    ensure_world(db, &world_id).await?;

    let bracket = db
        .load_season_bracket(&world_id, &season_id)
        .await?
        .ok_or_else(|| {
            RequestError::not_found(format!("liguilla bracket not found: {season_id}"))
        })?;

    Ok(json!({
        "world_id": &bracket.world_id,
        "season_id": &bracket.season_id,
        "bracket": &bracket.bracket_json,
        "digest": &bracket.digest,
        "created_at": bracket.created_at,
    }))
}

async fn match_report(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_id(args, "world_id")?;
    let fixture_id = required_id(args, "fixture_id")?;
    ensure_world(db, &world_id).await?;

    let fixture = sqlx::query_as::<_, Fixture>(
        "SELECT world_id, id, season_id, \"round\", leg, home_club_id, away_club_id,
                match_date, status
         FROM world.fixtures
         WHERE world_id = $1 AND id = $2",
    )
    .bind(&world_id)
    .bind(&fixture_id)
    .fetch_optional(db.pool())
    .await?
    .ok_or_else(|| RequestError::not_found(format!("fixture not found: {fixture_id}")))?;

    let result = db
        .load_match_result(&world_id, &fixture_id)
        .await?
        .ok_or_else(|| RequestError::not_found(format!("match not played yet: {fixture_id}")))?;

    let home_name = db
        .load_club(&world_id, &fixture.home_club_id)
        .await?
        .map(|club| club.name)
        .unwrap_or_default();
    let away_name = db
        .load_club(&world_id, &fixture.away_club_id)
        .await?
        .map(|club| club.name)
        .unwrap_or_default();

    Ok(json!({
        "world_id": &world_id,
        "fixture_id": &fixture.id,
        "season_id": &fixture.season_id,
        "round": fixture.round,
        "leg": fixture.leg,
        "match_date": fixture.match_date,
        "home_club_id": &fixture.home_club_id,
        "home_club_name": home_name,
        "away_club_id": &fixture.away_club_id,
        "away_club_name": away_name,
        "home_goals": result.home_goals,
        "away_goals": result.away_goals,
        "digest": &result.digest,
        "report": &result.report_json,
    }))
}

/// Lists a season's fixtures with club names and, when played, the score.
///
/// A fixture counts as played as soon as it has a `world.match_results` row;
/// its `status` column is not consulted. The reported `status` therefore
/// mirrors that derived state (`played` or `scheduled`), not the legacy
/// persisted column. `live` is `true` when `world.live_matches` holds a row
/// for the fixture.
async fn fixtures_list(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_id(args, "world_id")?;
    ensure_world(db, &world_id).await?;

    let season_id = match optional_id(args, "season_id")? {
        Some(season_id) => {
            ensure_season(db, &world_id, &season_id).await?;
            season_id
        }
        None => {
            let newest: Option<String> = sqlx::query_scalar(
                "SELECT id FROM world.seasons
                 WHERE world_id = $1
                 ORDER BY starts_on DESC, id DESC
                 LIMIT 1",
            )
            .bind(&world_id)
            .fetch_optional(db.pool())
            .await?;

            newest.ok_or_else(|| {
                RequestError::not_found(format!("season not found for world: {world_id}"))
            })?
        }
    };

    let club_id = optional_id(args, "club_id")?;
    if let Some(club_id) = club_id.as_deref() {
        db.load_club(&world_id, club_id)
            .await?
            .ok_or_else(|| RequestError::not_found(format!("club not found: {club_id}")))?;
    }

    let status = optional_text(args, "status")?.unwrap_or_else(|| "all".to_owned());
    let played_filter = match status.as_str() {
        "all" => None,
        "scheduled" => Some(false),
        "played" => Some(true),
        other => {
            return Err(RequestError::invalid_args(format!(
                "`status` must be scheduled, played or all, got `{other}`"
            )));
        }
    };

    let limit = optional_int(args, "limit", 1, Some(200))?.unwrap_or(100);

    let rows = sqlx::query_as::<_, FixtureListRow>(
        "SELECT fixture.id AS fixture_id,
                fixture.season_id AS season_id,
                fixture.\"round\" AS round,
                fixture.leg AS leg,
                fixture.match_date AS match_date,
                fixture.home_club_id AS home_club_id,
                home.name AS home_club_name,
                fixture.away_club_id AS away_club_id,
                away.name AS away_club_name,
                result.home_goals AS home_goals,
                result.away_goals AS away_goals,
                (result.fixture_id IS NOT NULL) AS played,
                (live.fixture_id IS NOT NULL) AS live
         FROM world.fixtures fixture
         JOIN world.clubs home
           ON home.world_id = fixture.world_id
          AND home.id = fixture.home_club_id
         JOIN world.clubs away
           ON away.world_id = fixture.world_id
          AND away.id = fixture.away_club_id
         LEFT JOIN world.match_results result
           ON result.world_id = fixture.world_id
          AND result.fixture_id = fixture.id
         LEFT JOIN world.live_matches live
           ON live.world_id = fixture.world_id
          AND live.fixture_id = fixture.id
         WHERE fixture.world_id = $1
           AND fixture.season_id = $2
           AND ($3::text IS NULL
                OR fixture.home_club_id = $3
                OR fixture.away_club_id = $3)
           AND ($4::boolean IS NULL
                OR ($4::boolean AND result.fixture_id IS NOT NULL)
                OR (NOT $4::boolean AND result.fixture_id IS NULL))
         ORDER BY fixture.\"round\", fixture.leg, fixture.match_date, fixture.id
         LIMIT $5",
    )
    .bind(&world_id)
    .bind(&season_id)
    .bind(club_id.as_deref())
    .bind(played_filter)
    .bind(limit)
    .fetch_all(db.pool())
    .await?;

    let fixtures: Vec<Value> = rows
        .iter()
        .map(|row| {
            json!({
                "fixture_id": &row.fixture_id,
                "season_id": &row.season_id,
                "round": row.round,
                "leg": row.leg,
                "match_date": row.match_date,
                "status": if row.played { "played" } else { "scheduled" },
                "home_club_id": &row.home_club_id,
                "home_club_name": &row.home_club_name,
                "away_club_id": &row.away_club_id,
                "away_club_name": &row.away_club_name,
                "home_goals": row.home_goals,
                "away_goals": row.away_goals,
                "played": row.played,
                "live": row.live,
            })
        })
        .collect();

    Ok(json!({
        "world_id": world_id,
        "season_id": season_id,
        "fixtures": fixtures,
    }))
}

// ── players.search query ───────────────────────────────────────────────────

/// Valid positions accepted by `players.search`.
const SEARCH_POSITIONS: [&str; 4] = ["goalkeeper", "defender", "midfielder", "forward"];

/// Completed years at the newest season's kickoff. `$2` is the reference date.
const SEARCH_AGE: &str =
    "EXTRACT(YEAR FROM AGE($2::timestamp, player.birth_date::timestamp))::bigint";

/// One row per player: the player joined to its single active contract (if any)
/// and that contract's club. The lateral join keeps a player from multiplying
/// when more than one active contract exists.
const SEARCH_FROM: &str = "\
FROM world.players player
LEFT JOIN LATERAL (
    SELECT contract.club_id, contract.wage_cents, contract.years_remaining
    FROM world.contracts contract
    WHERE contract.world_id = player.world_id
      AND contract.player_id = player.id
      AND contract.active
    ORDER BY contract.signed_on DESC, contract.id
    LIMIT 1
) contract ON TRUE
LEFT JOIN world.clubs club
  ON club.world_id = player.world_id
 AND club.id = contract.club_id
";

/// Shared filter for the count and page queries. `$3` is the `%pattern%`,
/// `$4` the club id, `$5` the position, `$6`/`$7`/`$8`/`$9` the numeric bounds
/// and `$10` the free-agent flag.
const SEARCH_WHERE: &str = "\
WHERE player.world_id = $1
  AND ($3::text IS NULL OR player.name ILIKE $3)
  AND ($4::text IS NULL OR contract.club_id = $4)
  AND ($5::text IS NULL OR player.\"position\" = $5)
  AND ($6::bigint IS NULL OR player.ability::bigint >= $6)
  AND ($7::bigint IS NULL OR player.ability::bigint <= $7)
  AND ($8::bigint IS NULL OR player.potential::bigint >= $8)
  AND ($9::bigint IS NULL OR EXTRACT(YEAR FROM AGE($2::timestamp, player.birth_date::timestamp))::bigint <= $9)
  AND (
        ($10::boolean AND contract.club_id IS NULL)
     OR (NOT $10::boolean AND contract.club_id IS NOT NULL AND club.id IS NOT NULL)
  )
";

/// Escapes `%`, `_` and `\` so `query` is matched as a literal substring.
fn like_pattern(query: &str) -> String {
    let mut escaped = String::with_capacity(query.len() + 2);
    for ch in query.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    format!("%{escaped}%")
}

fn optional_text(args: &Value, key: &str) -> Result<Option<String>, RequestError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.trim().to_owned())),
        Some(_) => Err(RequestError::invalid_args(format!(
            "`{key}` must be a string when present"
        ))),
    }
}

fn optional_bool(args: &Value, key: &str) -> Result<Option<bool>, RequestError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(RequestError::invalid_args(format!(
            "`{key}` must be a boolean when present"
        ))),
    }
}

/// Reads an optional integer, enforcing an inclusive `min` and optional `max`.
fn optional_int(
    args: &Value,
    key: &str,
    min: i64,
    max: Option<i64>,
) -> Result<Option<i64>, RequestError> {
    let Some(value) = args.get(key) else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let value = value.as_i64().ok_or_else(|| {
        RequestError::invalid_args(format!("`{key}` must be an integer when present"))
    })?;
    let out_of_range = value < min || max.is_some_and(|max| value > max);
    if out_of_range {
        return Err(RequestError::invalid_args(match max {
            Some(max) => format!("`{key}` must be between {min} and {max}"),
            None => format!("`{key}` must be >= {min}"),
        }));
    }
    Ok(Some(value))
}

fn required_id(args: &Value, key: &str) -> Result<String, RequestError> {
    match args.get(key).and_then(Value::as_str) {
        Some(value) if !value.trim().is_empty() => Ok(value.to_owned()),
        _ => Err(RequestError::invalid_args(format!(
            "`{key}` must be a non-empty string"
        ))),
    }
}

fn optional_id(args: &Value, key: &str) -> Result<Option<String>, RequestError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(Some(value.clone())),
        Some(_) => Err(RequestError::invalid_args(format!(
            "`{key}` must be a non-empty string when present"
        ))),
    }
}

async fn ensure_world(db: &Database, world_id: &str) -> Result<(), RequestError> {
    let found: Option<String> = sqlx::query_scalar("SELECT id FROM control.worlds WHERE id = $1")
        .bind(world_id)
        .fetch_optional(db.pool())
        .await?;

    found
        .map(|_| ())
        .ok_or_else(|| RequestError::not_found(format!("world not found: {world_id}")))
}

async fn ensure_season(db: &Database, world_id: &str, season_id: &str) -> Result<(), RequestError> {
    let found = db.load_season(world_id, season_id).await?;
    found
        .map(|_| ())
        .ok_or_else(|| RequestError::not_found(format!("season not found: {season_id}")))
}

fn season_value(season: &Season) -> Value {
    json!({
        "world_id": &season.world_id,
        "id": &season.id,
        "competition_id": &season.competition_id,
        "edition_id": &season.edition_id,
        "name": &season.name,
        "status": &season.status,
        "seed": season.seed,
        "starts_on": season.starts_on,
        "ends_on": season.ends_on,
    })
}

fn club_value(club: &Club) -> Value {
    json!({
        "world_id": &club.world_id,
        "id": &club.id,
        "name": &club.name,
        "short_name": &club.short_name,
        "budget_cents": club.budget_cents,
        "wage_budget_cents": club.wage_budget_cents,
        "reputation": club.reputation,
        "created_at": club.created_at,
    })
}

fn player_value(
    player: &Player,
    banned_matches: i32,
    injured_matches: i16,
    age: Option<i32>,
    contract: Option<&Contract>,
) -> Value {
    json!({
        "world_id": &player.world_id,
        "id": &player.id,
        "name": &player.name,
        "birth_date": player.birth_date,
        "age": age,
        "position": &player.position,
        "ability": player.ability,
        "potential": player.potential,
        "wage_cents": contract.map(|contract| contract.wage_cents),
        "years_remaining": contract.map(|contract| contract.years_remaining),
        "expires_on": contract.map(|contract| contract.expires_on),
        "banned_matches": banned_matches,
        "injured_matches": injured_matches,
        "created_at": player.created_at,
    })
}

fn contract_value(contract: &Contract) -> Value {
    json!({
        "world_id": &contract.world_id,
        "id": &contract.id,
        "player_id": &contract.player_id,
        "club_id": &contract.club_id,
        "wage_cents": contract.wage_cents,
        "years_remaining": contract.years_remaining,
        "signed_on": contract.signed_on,
        "expires_on": contract.expires_on,
        "active": contract.active,
    })
}

fn league_row_value(row: &LeagueRow) -> Value {
    json!({
        "position": row.position,
        "club_id": &row.club_id,
        "club_name": &row.club_name,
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

// ── row types ──────────────────────────────────────────────────────────────

#[derive(Debug, sqlx::FromRow)]
struct WorldRow {
    id: String,
    name: String,
    status: String,
    created_at: DateTime<Utc>,
}

#[derive(Debug, sqlx::FromRow)]
struct LeagueRow {
    position: i32,
    club_id: String,
    club_name: String,
    played: i32,
    won: i32,
    drawn: i32,
    lost: i32,
    goals_for: i32,
    goals_against: i32,
    points: i32,
}

#[derive(Debug, sqlx::FromRow)]
struct TransferRow {
    id: String,
    world_id: String,
    season_id: String,
    player_id: String,
    player_name: String,
    from_club_id: Option<String>,
    from_club_name: Option<String>,
    to_club_id: String,
    to_club_name: String,
    fee_cents: i64,
    wage_cents: i64,
    created_at: DateTime<Utc>,
}

#[derive(Debug, sqlx::FromRow)]
struct FixtureListRow {
    fixture_id: String,
    season_id: String,
    round: i32,
    leg: i16,
    match_date: NaiveDate,
    home_club_id: String,
    home_club_name: String,
    away_club_id: String,
    away_club_name: String,
    home_goals: Option<i16>,
    away_goals: Option<i16>,
    played: bool,
    live: bool,
}

#[derive(Debug, sqlx::FromRow)]
struct PlayerSearchRow {
    player_id: String,
    name: String,
    position: String,
    ability: i16,
    potential: i16,
    age: i64,
    club_id: Option<String>,
    club_name: Option<String>,
    wage_cents: Option<i64>,
    years_remaining: Option<i16>,
}

#[derive(Debug, sqlx::FromRow)]
struct SummaryCounts {
    clubs: i64,
    players: i64,
    fixtures: i64,
    standings: i64,
    transfers: i64,
    results: i64,
    total_goals: i64,
}

#[derive(Debug, sqlx::FromRow)]
struct SeasonReportRow {
    home_club_id: String,
    away_club_id: String,
    report_json: Value,
}

#[derive(Debug, sqlx::FromRow)]
struct ClubNameRow {
    id: String,
    name: String,
}

#[derive(Debug, sqlx::FromRow)]
struct PlayerNameRow {
    id: String,
    name: String,
}

/// Accumulated goals, assists and club for one player in a season.
#[derive(Debug)]
struct AwardTally {
    player_id: String,
    player_name: String,
    club_id: String,
    goals: u32,
    assists: u32,
}
