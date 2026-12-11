//! Market requests: `transfers.sign`.
//!
//! The first write command outside `world.advance`. A manager signs a player for
//! a club they control: either they hold the club's human seat or they own the
//! world's live host lease. Every guard that protects budgets and squad legality
//! lives here; the actual writes are persisted atomically by
//! [`gaffer_db::Database::record_signing`].

use chrono::{Duration, Utc};
use gaffer_db::{Club, Contract, Database, NewSigning, Player, Season};
use serde_json::{Value, json};
use ulid::Ulid;

use crate::service::RequestError;

/// Request methods served by this module.
pub const METHODS: &[&str] = &["transfers.sign"];

/// Hard cap on a squad after a signing.
const MAX_SQUAD: usize = 26;
/// Minimum legal squad size.
const MIN_SQUAD: usize = 16;
/// Minimum number of goalkeepers a squad must keep.
const MIN_KEEPERS: usize = 2;
/// Maximum contract length accepted by the command.
const MAX_YEARS: i64 = 5;

/// Returns whether `name` is a market request method.
pub fn is_method(name: &str) -> bool {
    METHODS.contains(&name)
}

/// Answers a market request.
pub async fn handle(db: &Database, name: &str, args: &Value) -> Result<Value, RequestError> {
    match name {
        "transfers.sign" => transfers_sign(db, args).await,
        other => Err(RequestError::Internal(format!(
            "request method not routed: {other}"
        ))),
    }
}

async fn transfers_sign(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_str(args, "world_id")?;
    let player_id = required_str(args, "player_id")?;
    let to_club_id = required_str(args, "to_club_id")?;
    let from_club_id = optional_str(args, "from_club_id")?;
    let season_id = optional_str(args, "season_id")?;
    let fee_cents = required_i64(args, "fee_cents")?;
    let wage_cents = required_i64(args, "wage_cents")?;
    let years = required_i64(args, "years")?;

    if fee_cents < 0 {
        return Err(RequestError::invalid_args("`fee_cents` must be >= 0"));
    }
    if wage_cents <= 0 {
        return Err(RequestError::invalid_args("`wage_cents` must be > 0"));
    }
    if !(1..=MAX_YEARS).contains(&years) {
        return Err(RequestError::invalid_args(format!(
            "`years` must be between 1 and {MAX_YEARS}"
        )));
    }

    let (session, _account) = crate::session::authenticate(db, token_arg(args)?).await?;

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

    authorize_club(db, world_id, to_club_id, &session.id).await?;

    let season = resolve_season(db, world_id, season_id).await?;

    let player = db
        .load_player(world_id, player_id)
        .await?
        .ok_or_else(|| RequestError::not_found(format!("player not found: {player_id}")))?;

    let to_club = db
        .load_club(world_id, to_club_id)
        .await?
        .ok_or_else(|| RequestError::not_found(format!("club not found: {to_club_id}")))?;

    let active_contract = load_active_contract(db, world_id, player_id).await?;

    let from_club = match from_club_id {
        Some(from_club_id) => {
            if from_club_id == to_club_id {
                return Err(RequestError::same_club(
                    "the selling club and buying club are the same",
                ));
            }

            let from_club = db.load_club(world_id, from_club_id).await?.ok_or_else(|| {
                RequestError::not_found(format!("club not found: {from_club_id}"))
            })?;

            match &active_contract {
                Some(contract) if contract.club_id == from_club_id => Some(from_club),
                _ => {
                    return Err(RequestError::free_agent_mismatch(format!(
                        "player {player_id} is not under an active contract at {from_club_id}"
                    )));
                }
            }
        }
        None => {
            if let Some(contract) = &active_contract {
                return Err(RequestError::free_agent_mismatch(format!(
                    "player {player_id} is under contract at {}",
                    contract.club_id
                )));
            }
            None
        }
    };

    check_buyer_affordable(db, &to_club, fee_cents, wage_cents).await?;
    check_buyer_squad(db, world_id, &to_club, &player).await?;
    if let Some(from_club) = &from_club {
        check_seller_squad(db, world_id, from_club, &player).await?;
    }

    let signed_on = Utc::now().date_naive();
    let expires_on = signed_on + Duration::days(365 * years);
    let signing = NewSigning {
        transfer_id: Ulid::new().to_string(),
        contract_id: Ulid::new().to_string(),
        season_id: season.id.clone(),
        player_id: player_id.to_owned(),
        from_club_id: from_club.as_ref().map(|club| club.id.clone()),
        to_club_id: to_club_id.to_owned(),
        fee_cents,
        wage_cents,
        years_remaining: i16::try_from(years).unwrap_or(i16::MAX),
        signed_on,
        expires_on,
    };

    let record = db.record_signing(world_id, &signing).await?;

    Ok(json!({
        "transfer": transfer_value(&record.transfer),
        "buyer": budget_value(&record.buyer),
        "seller": record.seller.as_ref().map(budget_value),
        "contract": contract_value(&record.contract),
    }))
}

/// Ensures `session_id` may act for `to_club_id`.
///
/// The session must either manage the club's human seat or own the world's live
/// host lease. A seat held by another session (or a live lease held by another
/// session) is `not_your_club`; a world with neither is `lease_required`.
async fn authorize_club(
    db: &Database,
    world_id: &str,
    to_club_id: &str,
    session_id: &str,
) -> Result<(), RequestError> {
    let seats = db.list_seats(world_id).await?;
    let seat = seats.iter().find(|seat| seat.club_id == to_club_id);
    let owns_seat = seat.is_some_and(|seat| {
        seat.status == "human" && seat.manager_session_id.as_deref() == Some(session_id)
    });
    if owns_seat {
        return Ok(());
    }

    let now = Utc::now();
    let lease = db.load_lease(world_id).await?;
    let owns_lease = lease
        .as_ref()
        .is_some_and(|lease| lease.owner_session_id == session_id && lease.expires_at > now);
    if owns_lease {
        return Ok(());
    }

    let seat_held_by_other = seat.is_some_and(|seat| {
        seat.status == "human" && seat.manager_session_id.as_deref() != Some(session_id)
    });
    let lease_held_by_other = lease
        .as_ref()
        .is_some_and(|lease| lease.expires_at > now && lease.owner_session_id != session_id);

    if seat_held_by_other || lease_held_by_other {
        return Err(RequestError::not_your_club(format!(
            "session is not allowed to sign for club {to_club_id}"
        )));
    }

    Err(RequestError::lease_required(
        "claim the club seat or acquire the world host lease first",
    ))
}

async fn resolve_season(
    db: &Database,
    world_id: &str,
    season_id: Option<&str>,
) -> Result<Season, RequestError> {
    match season_id {
        Some(season_id) => db
            .load_season(world_id, season_id)
            .await?
            .ok_or_else(|| RequestError::not_found(format!("season not found: {season_id}"))),
        None => {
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

            season
                .ok_or_else(|| RequestError::not_found(format!("world has no season: {world_id}")))
        }
    }
}

async fn load_active_contract(
    db: &Database,
    world_id: &str,
    player_id: &str,
) -> Result<Option<Contract>, RequestError> {
    let contract = sqlx::query_as::<_, Contract>(
        "SELECT world_id, id, player_id, club_id, wage_cents, years_remaining,
                signed_on, expires_on, active
         FROM world.contracts
         WHERE world_id = $1 AND player_id = $2 AND active
         ORDER BY signed_on DESC, id
         LIMIT 1",
    )
    .bind(world_id)
    .bind(player_id)
    .fetch_optional(db.pool())
    .await?;

    Ok(contract)
}

async fn check_buyer_affordable(
    db: &Database,
    buyer: &Club,
    fee_cents: i64,
    wage_cents: i64,
) -> Result<(), RequestError> {
    if buyer.budget_cents < fee_cents {
        return Err(RequestError::budget_exceeded(format!(
            "fee {fee_cents} exceeds the transfer budget {}",
            buyer.budget_cents
        )));
    }

    let wage_bill: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(wage_cents), 0)::bigint
         FROM world.contracts
         WHERE world_id = $1 AND club_id = $2 AND active",
    )
    .bind(&buyer.world_id)
    .bind(&buyer.id)
    .fetch_one(db.pool())
    .await?;

    if wage_bill.saturating_add(wage_cents) > buyer.wage_budget_cents {
        return Err(RequestError::budget_exceeded(format!(
            "wage bill {} plus {wage_cents} exceeds the wage budget {}",
            wage_bill, buyer.wage_budget_cents
        )));
    }

    Ok(())
}

async fn check_buyer_squad(
    db: &Database,
    world_id: &str,
    buyer: &Club,
    player: &Player,
) -> Result<(), RequestError> {
    let squad = db.list_players(world_id, &buyer.id).await?;
    let total = squad.len().saturating_add(1);
    let keepers = squad
        .iter()
        .filter(|squad_player| squad_player.position == "goalkeeper")
        .count()
        .saturating_add(usize::from(player.position == "goalkeeper"));

    if total > MAX_SQUAD {
        return Err(RequestError::squad_limit(format!(
            "buyer squad would reach {total} players (max {MAX_SQUAD})"
        )));
    }
    if total < MIN_SQUAD || keepers < MIN_KEEPERS {
        return Err(RequestError::squad_limit(format!(
            "buyer squad would have {total} players and {keepers} goalkeepers"
        )));
    }

    Ok(())
}

async fn check_seller_squad(
    db: &Database,
    world_id: &str,
    seller: &Club,
    player: &Player,
) -> Result<(), RequestError> {
    let squad = db.list_players(world_id, &seller.id).await?;
    let total = squad.len().saturating_sub(1);
    let keepers = squad
        .iter()
        .filter(|squad_player| squad_player.position == "goalkeeper")
        .count()
        .saturating_sub(usize::from(player.position == "goalkeeper"));

    if total < MIN_SQUAD {
        return Err(RequestError::squad_limit(format!(
            "seller squad would drop to {total} players (min {MIN_SQUAD})"
        )));
    }
    if keepers < MIN_KEEPERS {
        return Err(RequestError::squad_limit(format!(
            "seller squad would be left with {keepers} goalkeepers (min {MIN_KEEPERS})"
        )));
    }

    Ok(())
}

fn transfer_value(transfer: &gaffer_db::Transfer) -> Value {
    json!({
        "world_id": &transfer.world_id,
        "id": &transfer.id,
        "season_id": &transfer.season_id,
        "player_id": &transfer.player_id,
        "from_club_id": &transfer.from_club_id,
        "to_club_id": &transfer.to_club_id,
        "fee_cents": transfer.fee_cents,
        "wage_cents": transfer.wage_cents,
        "created_at": transfer.created_at,
    })
}

fn budget_value(club: &Club) -> Value {
    json!({
        "club_id": &club.id,
        "budget_cents": club.budget_cents,
        "wage_budget_cents": club.wage_budget_cents,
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

fn required_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, RequestError> {
    match args.get(key).and_then(Value::as_str) {
        Some(value) if !value.trim().is_empty() => Ok(value),
        _ => Err(RequestError::invalid_args(format!(
            "`{key}` must be a non-empty string"
        ))),
    }
}

fn optional_str<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, RequestError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(Some(value)),
        Some(_) => Err(RequestError::invalid_args(format!(
            "`{key}` must be a non-empty string when present"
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
