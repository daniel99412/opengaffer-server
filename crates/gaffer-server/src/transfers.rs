//! Market requests: `transfers.sign`.
//!
//! A manager signs a player for a club they control: either they hold the
//! club's human seat or they own the world's live host lease. Authentication and
//! authorization live here; every legality guard and the atomic write are
//! shared with `world.ai_market` through [`crate::market`].

use gaffer_db::{Club, Contract, Database};
use serde_json::{Value, json};

use crate::market;
use crate::service::RequestError;

/// Request methods served by this module.
pub const METHODS: &[&str] = &["transfers.sign"];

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
    if !(1..=market::MAX_YEARS).contains(&years) {
        return Err(RequestError::invalid_args(format!(
            "`years` must be between 1 and {}",
            market::MAX_YEARS
        )));
    }

    let (session, account) = crate::session::authenticate(db, token_arg(args)?).await?;

    market::ensure_world(db, world_id).await?;

    authorize_club(db, world_id, to_club_id, &account.id, &session.id).await?;

    let season = market::resolve_season(db, world_id, season_id).await?;

    let record = market::sign_player(
        db,
        &market::SigningRequest {
            world_id,
            season_id: &season.id,
            player_id,
            to_club_id,
            from_club_id,
            fee_cents,
            wage_cents,
            years,
        },
    )
    .await?;

    crate::events::emit(
        db,
        world_id,
        "transfer.signed",
        json!({
            "player_id": player_id,
            "to_club_id": to_club_id,
            "from_club_id": from_club_id,
            "fee_cents": fee_cents,
            "wage_cents": wage_cents,
            "years": years,
        }),
    )
    .await;

    Ok(json!({
        "transfer": transfer_value(&record.transfer),
        "buyer": budget_value(&record.buyer),
        "seller": record.seller.as_ref().map(budget_value),
        "contract": contract_value(&record.contract),
    }))
}

/// Ensures the account/session may act for `to_club_id`.
///
/// The account must either own the club's human seat (with a legacy fallback
/// for seats that only carry `manager_session_id`) or the session must own the
/// world's live host lease. A seat held by another account/session (or a live
/// lease held by another session) is `not_your_club`; a world with neither is
/// `lease_required`.
pub(crate) async fn authorize_club(
    db: &Database,
    world_id: &str,
    to_club_id: &str,
    account_id: &str,
    session_id: &str,
) -> Result<(), RequestError> {
    let seats = db.list_seats(world_id).await?;
    let seat = seats.iter().find(|seat| seat.club_id == to_club_id);
    let owns_seat =
        seat.is_some_and(|seat| crate::session::seat_owned_by(seat, account_id, session_id));
    if owns_seat {
        return Ok(());
    }

    let now = chrono::Utc::now();
    let lease = db.load_lease(world_id).await?;
    let owns_lease = lease
        .as_ref()
        .is_some_and(|lease| lease.owner_session_id == session_id && lease.expires_at > now);
    if owns_lease {
        return Ok(());
    }

    let seat_held_by_other = seat.is_some_and(|seat| {
        seat.status == "human" && !crate::session::seat_owned_by(seat, account_id, session_id)
    });
    let lease_held_by_other = lease
        .as_ref()
        .is_some_and(|lease| lease.expires_at > now && lease.owner_session_id != session_id);

    if seat_held_by_other || lease_held_by_other {
        return Err(RequestError::not_your_club(format!(
            "account is not allowed to sign for club {to_club_id}"
        )));
    }

    Err(RequestError::lease_required(
        "claim the club seat or acquire the world host lease first",
    ))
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
