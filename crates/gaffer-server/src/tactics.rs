//! Tactics requests: `tactics.get` and `tactics.set`.
//!
//! A human manager saves a formation and an ordered eleven for a club; the
//! match engine still picks the best eleven from the players it is given, but
//! `world.advance` feeds it exactly the saved starters when they remain valid.
//! `tactics.get` is read-only and needs no token. `tactics.set` reuses the same
//! seat-or-lease authorization as `transfers.sign`.

use std::collections::HashSet;

use gaffer_db::{ClubTactics, Database, LineupPlayer, Player};
use serde_json::{Value, json};

use crate::service::RequestError;

/// Request methods served by this module.
pub const METHODS: &[&str] = &["tactics.get", "tactics.set"];

/// Formation labels accepted by the protocol.
pub const FORMATIONS: &[&str] = &["4-4-2", "4-3-3", "3-5-2", "4-2-3-1", "5-3-2"];

/// Formation returned when a club has never saved tactics.
pub const DEFAULT_FORMATION: &str = "4-4-2";

/// Starters a saved lineup must contain.
const STARTERS: usize = 11;

/// Returns whether `name` is a tactics request method.
pub fn is_method(name: &str) -> bool {
    METHODS.contains(&name)
}

/// Answers a tactics request.
pub async fn handle(db: &Database, name: &str, args: &Value) -> Result<Value, RequestError> {
    match name {
        "tactics.get" => tactics_get(db, args).await,
        "tactics.set" => tactics_set(db, args).await,
        other => Err(RequestError::Internal(format!(
            "request method not routed: {other}"
        ))),
    }
}

async fn tactics_get(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_str(args, "world_id")?;
    let club_id = required_str(args, "club_id")?;

    crate::market::ensure_world(db, world_id).await?;
    db.load_club(world_id, club_id)
        .await?
        .ok_or_else(|| RequestError::not_found(format!("club not found: {club_id}")))?;

    match db.load_club_tactics(world_id, club_id).await? {
        Some(tactics) => Ok(tactics_value(&tactics)),
        None => Ok(json!({
            "world_id": world_id,
            "club_id": club_id,
            "formation": DEFAULT_FORMATION,
            "lineup": [],
            "updated_at": Value::Null,
        })),
    }
}

async fn tactics_set(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_str(args, "world_id")?;
    let club_id = required_str(args, "club_id")?;
    let formation = required_str(args, "formation")?;
    if !FORMATIONS.contains(&formation) {
        return Err(RequestError::invalid_args(format!(
            "`formation` must be one of {}",
            FORMATIONS.join(", ")
        )));
    }
    let player_ids = player_ids_arg(args)?;

    let (session, account) = crate::session::authenticate(db, token_arg(args)?).await?;

    crate::market::ensure_world(db, world_id).await?;
    db.load_club(world_id, club_id)
        .await?
        .ok_or_else(|| RequestError::not_found(format!("club not found: {club_id}")))?;

    crate::transfers::authorize_club(db, world_id, club_id, &account.id, &session.id).await?;

    let players = db.list_players(world_id, club_id).await?;
    let lineup = resolve_lineup(&player_ids, &players)?;
    let tactics = db
        .save_club_tactics(world_id, club_id, formation, &lineup)
        .await?;

    Ok(tactics_value(&tactics))
}

/// Resolves the requested ids to active players at the club, preserving order.
///
/// Every id must name a player with an active contract at the club; otherwise
/// the request is `invalid_args`. Duplicates are rejected before this runs.
fn resolve_lineup(
    player_ids: &[String],
    players: &[Player],
) -> Result<Vec<LineupPlayer>, RequestError> {
    let active: std::collections::HashMap<&str, &Player> = players
        .iter()
        .map(|player| (player.id.as_str(), player))
        .collect();

    let mut lineup = Vec::with_capacity(player_ids.len());
    for player_id in player_ids {
        let player = active.get(player_id.as_str()).ok_or_else(|| {
            RequestError::invalid_args(format!(
                "player {player_id} does not have an active contract at this club"
            ))
        })?;
        lineup.push(LineupPlayer {
            player_id: player.id.clone(),
            player_name: player.name.clone(),
            position: player.position.clone(),
        });
    }

    Ok(lineup)
}

fn tactics_value(tactics: &ClubTactics) -> Value {
    let lineup: Vec<Value> = tactics
        .lineup
        .iter()
        .map(|player| {
            json!({
                "player_id": &player.player_id,
                "player_name": &player.player_name,
                "position": &player.position,
            })
        })
        .collect();

    json!({
        "world_id": &tactics.world_id,
        "club_id": &tactics.club_id,
        "formation": &tactics.formation,
        "lineup": lineup,
        "updated_at": tactics.updated_at,
    })
}

/// Parses `player_ids` as exactly eleven distinct non-empty ids.
fn player_ids_arg(args: &Value) -> Result<Vec<String>, RequestError> {
    let values = args
        .get("player_ids")
        .and_then(Value::as_array)
        .ok_or_else(|| RequestError::invalid_args("`player_ids` must be an array of player ids"))?;

    if values.len() != STARTERS {
        return Err(RequestError::invalid_args(format!(
            "`player_ids` must contain exactly {STARTERS} players"
        )));
    }

    let mut ids = Vec::with_capacity(STARTERS);
    let mut seen = HashSet::with_capacity(STARTERS);
    for value in values {
        let id = value
            .as_str()
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| {
                RequestError::invalid_args("`player_ids` entries must be non-empty strings")
            })?;
        if !seen.insert(id) {
            return Err(RequestError::invalid_args(format!(
                "`player_ids` contains duplicate player {id}"
            )));
        }
        ids.push(id.to_owned());
    }

    Ok(ids)
}

fn required_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, RequestError> {
    match args.get(key).and_then(Value::as_str) {
        Some(value) if !value.trim().is_empty() => Ok(value),
        _ => Err(RequestError::invalid_args(format!(
            "`{key}` must be a non-empty string"
        ))),
    }
}

fn token_arg(args: &Value) -> Result<&str, RequestError> {
    match args.get("token").and_then(Value::as_str) {
        Some(token) if !token.trim().is_empty() => Ok(token),
        _ => Err(RequestError::unauthorized("a session token is required")),
    }
}
