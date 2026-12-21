//! Manager contract commands: `contracts.renew` and `contracts.release`.
//!
//! Before these requests a human had no way to extend or drop one player: only
//! the AI pass (`world.ai_contracts`) and the seasonal expiry inside
//! `world.offseason` touched a contract. Both new methods let a manager (or the
//! world's host lease owner) act on a single player while reusing
//! [`crate::transfers::authorize_club`] for the seat/lease gate and
//! [`crate::market::active_wage_bill`] for the wage ceiling.
//!
//! A renewal rewrites the existing contract row in place (same `id`,
//! `signed_on` untouched) with the new wage, `years_remaining` and expiry. A
//! release flips `active = false` instead of deleting the row, so the history
//! survives.

use chrono::{Datelike, Duration, NaiveDate, Utc};
use gaffer_db::{Contract, ContractChange, Database, Player, Season};
use serde_json::{Value, json};

use crate::market;
use crate::service::RequestError;
use crate::transfers;

/// Request methods served by this module.
pub const METHODS: &[&str] = &["contracts.renew", "contracts.release"];

/// Returns whether `name` is a contract-management request method.
pub fn is_method(name: &str) -> bool {
    METHODS.contains(&name)
}

/// Answers a contract-management request.
pub async fn handle(db: &Database, name: &str, args: &Value) -> Result<Value, RequestError> {
    match name {
        "contracts.renew" => contracts_renew(db, args).await,
        "contracts.release" => contracts_release(db, args).await,
        other => Err(RequestError::Internal(format!(
            "request method not routed: {other}"
        ))),
    }
}

async fn contracts_renew(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_str(args, "world_id")?;
    let club_id = required_str(args, "club_id")?;
    let player_id = required_str(args, "player_id")?;
    let wage_cents = required_i64(args, "wage_cents")?;
    let years = required_i64(args, "years")?;

    if wage_cents <= 0 {
        return Err(RequestError::invalid_args("`wage_cents` must be > 0"));
    }
    if !(1..=market::MAX_YEARS).contains(&years) {
        return Err(RequestError::invalid_args(format!(
            "`years` must be between 1 and {}",
            market::MAX_YEARS
        )));
    }

    let (session, account) = crate::session::authenticate(db, token_arg(args)?).await?;

    market::ensure_world(db, world_id).await?;
    let club = load_club(db, world_id, club_id).await?;
    transfers::authorize_club(db, world_id, club_id, &account.id, &session.id).await?;

    let (_player, contract) = load_contracted_player(db, world_id, club_id, player_id).await?;

    // The renewal replaces this contract's wage, so the rest of the active bill
    // is the bill minus the old wage. Saturating math keeps a malformed bill
    // from panicking; the comparison still fails closed.
    let wage_bill = market::active_wage_bill(db, world_id, club_id).await?;
    let projected = wage_bill
        .saturating_sub(contract.wage_cents)
        .saturating_add(wage_cents);
    if projected > club.wage_budget_cents {
        return Err(RequestError::budget_exceeded(format!(
            "wage bill {} minus the old wage {} plus {wage_cents} exceeds the wage budget {}",
            wage_bill, contract.wage_cents, club.wage_budget_cents
        )));
    }

    let expires_on = renewal_expiry(db, world_id, years).await?;
    // `world.contracts` requires `expires_on >= signed_on`. A contract signed
    // after the newest season closed (e.g. a free-agent signing) can otherwise
    // land its expiry before its unchanged signing date; clamp to keep the row
    // valid.
    let expires_on = expires_on.max(contract.signed_on);
    let updated = db
        .update_contract(
            world_id,
            &contract.id,
            club_id,
            wage_cents,
            i16::try_from(years).unwrap_or(i16::MAX),
            true,
            expires_on,
        )
        .await?;

    crate::events::emit(
        db,
        world_id,
        "contract.renewed",
        json!({
            "club_id": club_id,
            "player_id": player_id,
            "wage_cents": wage_cents,
            "years": years,
        }),
    )
    .await;

    Ok(json!({
        "world_id": world_id,
        "club_id": club_id,
        "player_id": player_id,
        "contract": contract_value(&updated),
        "club": {
            "budget_cents": club.budget_cents,
            "wage_budget_cents": club.wage_budget_cents,
        },
    }))
}

async fn contracts_release(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_str(args, "world_id")?;
    let club_id = required_str(args, "club_id")?;
    let player_id = required_str(args, "player_id")?;

    let (session, account) = crate::session::authenticate(db, token_arg(args)?).await?;

    market::ensure_world(db, world_id).await?;
    load_club(db, world_id, club_id).await?;
    transfers::authorize_club(db, world_id, club_id, &account.id, &session.id).await?;

    let (player, contract) = load_contracted_player(db, world_id, club_id, player_id).await?;

    // `list_players` only returns players with an active contract at the club,
    // so its length is the live squad size. Releasing this player drops one
    // body and, when the player is a goalkeeper, one keeper.
    let squad = db.list_players(world_id, club_id).await?;
    let squad_size = squad.len().saturating_sub(1);
    let keepers = squad
        .iter()
        .filter(|squad_player| squad_player.position == "goalkeeper")
        .count()
        .saturating_sub(usize::from(player.position == "goalkeeper"));

    if squad_size < market::MIN_SQUAD {
        return Err(RequestError::squad_limit(format!(
            "release would leave club {club_id} with {squad_size} players (min {})",
            market::MIN_SQUAD
        )));
    }
    if keepers < market::MIN_KEEPERS {
        return Err(RequestError::squad_limit(format!(
            "release would leave club {club_id} with {keepers} goalkeepers (min {})",
            market::MIN_KEEPERS
        )));
    }

    db.apply_contract_changes(
        world_id,
        &[ContractChange::Release {
            contract_id: contract.id.clone(),
        }],
    )
    .await?;

    crate::events::emit(
        db,
        world_id,
        "contract.released",
        json!({ "club_id": club_id, "player_id": player_id }),
    )
    .await;

    Ok(json!({
        "released": true,
        "player_id": player_id,
        "club_id": club_id,
        "squad_size": squad_size,
    }))
}

/// Loads the contract of `player_id` at `club_id`.
///
/// A missing player or a player without an active contract is `not_found`; an
/// active contract belonging to a different club is `invalid_args`.
async fn load_contracted_player(
    db: &Database,
    world_id: &str,
    club_id: &str,
    player_id: &str,
) -> Result<(Player, Contract), RequestError> {
    let player = db
        .load_player(world_id, player_id)
        .await?
        .ok_or_else(|| RequestError::not_found(format!("player not found: {player_id}")))?;

    let contract = market::load_active_contract(db, world_id, player_id)
        .await?
        .ok_or_else(|| {
            RequestError::not_found(format!(
                "player {player_id} has no active contract in {world_id}"
            ))
        })?;

    if contract.club_id != club_id {
        return Err(RequestError::invalid_args(format!(
            "player {player_id} is not under an active contract at {club_id}"
        )));
    }

    Ok((player, contract))
}

async fn load_club(
    db: &Database,
    world_id: &str,
    club_id: &str,
) -> Result<gaffer_db::Club, RequestError> {
    db.load_club(world_id, club_id)
        .await?
        .ok_or_else(|| RequestError::not_found(format!("club not found: {club_id}")))
}

/// Expiry for a renewal.
///
/// With a season on record (the usual case) the contract runs to the newest
/// season's `ends_on` plus `years - 1` full years, so a 1-year renewal ends with
/// the current season. A world with no season at all has no calendar to anchor
/// to, so it falls back to the `transfers.sign` rule: today plus `years * 365`
/// days.
async fn renewal_expiry(
    db: &Database,
    world_id: &str,
    years: i64,
) -> Result<NaiveDate, RequestError> {
    match newest_season(db, world_id).await? {
        Some(season) => {
            let offset = i32::try_from(years.saturating_sub(1)).unwrap_or(i32::MAX);
            Ok(add_years(season.ends_on, offset))
        }
        None => Ok(Utc::now().date_naive() + Duration::days(365 * years)),
    }
}

async fn newest_season(db: &Database, world_id: &str) -> Result<Option<Season>, RequestError> {
    let season = sqlx::query_as::<_, Season>(
        "SELECT world_id, id, competition_id, edition_id, name, status, seed,
                starts_on, ends_on
         FROM world.seasons
         WHERE world_id = $1
         ORDER BY starts_on DESC, id DESC
         LIMIT 1",
    )
    .bind(world_id)
    .fetch_optional(db.pool())
    .await?;

    Ok(season)
}

/// Adds `years` to `date`, clamping a leap-day result to February 28.
fn add_years(date: NaiveDate, years: i32) -> NaiveDate {
    let target = date.year().saturating_add(years);
    date.with_year(target)
        .or_else(|| date.with_day(28).and_then(|day| day.with_year(target)))
        .unwrap_or(date)
}

fn contract_value(contract: &Contract) -> Value {
    json!({
        "id": &contract.id,
        "wage_cents": contract.wage_cents,
        "years_remaining": contract.years_remaining,
        "signed_on": contract.signed_on,
        "expires_on": contract.expires_on,
        "active": contract.active,
    })
}

fn required_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, RequestError> {
    match args.get(key).and_then(Value::as_str) {
        Some(value) if !value.trim().is_empty() => Ok(value),
        _ => Err(RequestError::invalid_args(format!(
            "`{key}` must be a non-empty string"
        ))),
    }
}

fn required_i64(args: &Value, key: &str) -> Result<i64, RequestError> {
    match args.get(key).and_then(Value::as_i64) {
        Some(value) => Ok(value),
        None => Err(RequestError::invalid_args(format!(
            "`{key}` must be an integer"
        ))),
    }
}

fn token_arg(args: &Value) -> Result<&str, RequestError> {
    match args.get("token").and_then(Value::as_str) {
        Some(token) if !token.trim().is_empty() => Ok(token),
        _ => Err(RequestError::unauthorized("a session token is required")),
    }
}
