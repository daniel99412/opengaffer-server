//! Host-only market command: `world.ai_market`.
//!
//! Gives every AI-controlled club one sensible signing per call. The host lease
//! owner triggers it; human (and reserved) seats are never touched. Candidate
//! selection mirrors the demo transfer window: reinforce the weakest position
//! group from the free-agent pool or from another AI club's surplus, and let
//! [`crate::market::sign_player`] enforce every budget and squad guard before the
//! move is persisted atomically.
//!
//! The persisted schema has no "listed" flag, so an AI club's transfer list is
//! modelled deterministically: a player is available when its club keeps a
//! surplus above the positional minimums, is above the healthy squad size and
//! can still satisfy the seller minimums after the sale.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use gaffer_db::{Club, Database};
use serde_json::{Value, json};

use crate::market;
use crate::service::RequestError;

/// Request methods served by this module.
pub const METHODS: &[&str] = &["world.ai_market"];

/// Signings per call when `max_moves` is omitted.
const DEFAULT_MOVES: i64 = 3;
/// Upper bound on signings per call.
const MAX_MOVES: i64 = 50;
/// Below this squad size a club is considered to have a small squad.
const HEALTHY_SQUAD: usize = 18;
/// Positions in canonical order.
const POSITIONS: [&str; 4] = ["goalkeeper", "defender", "midfielder", "forward"];
/// Minimum bodies expected per position group.
pub(crate) const POSITION_MINIMUMS: [usize; 4] = [2, 7, 7, 4];

/// Returns whether `name` is an AI-market request method.
pub fn is_method(name: &str) -> bool {
    METHODS.contains(&name)
}

/// Answers an AI-market request.
pub async fn handle(db: &Database, name: &str, args: &Value) -> Result<Value, RequestError> {
    match name {
        "world.ai_market" => world_ai_market(db, args).await,
        other => Err(RequestError::Internal(format!(
            "request method not routed: {other}"
        ))),
    }
}

/// A player plus its live contract state, loaded once per call.
#[derive(Debug, Clone, sqlx::FromRow)]
struct MarketPlayer {
    id: String,
    name: String,
    position: String,
    ability: i16,
    active_club_id: Option<String>,
    active_wage_cents: Option<i64>,
}

/// The in-memory world mutated move by move during a call.
struct MarketState {
    clubs: Vec<Club>,
    seat_status: HashMap<String, String>,
    players: Vec<MarketPlayer>,
}

/// A chosen signing that has not been persisted yet.
struct MoveChoice {
    player_index: usize,
    from_club_id: Option<String>,
    fee_cents: i64,
    wage_cents: i64,
    reason: String,
}

async fn world_ai_market(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_str(args, "world_id")?;
    let season_id = optional_str(args, "season_id")?;
    let max_moves = max_moves_arg(args)?;

    let (session, _account) = crate::session::authenticate(db, token_arg(args)?).await?;

    market::ensure_world(db, world_id).await?;
    let season = market::resolve_season(db, world_id, season_id).await?;

    // Same write gate as `world.advance`.
    crate::session::ensure_host_lease(db, world_id, &session.id).await?;

    let mut state = load_state(db, world_id).await?;
    let mut moves = Vec::new();
    let mut changed: HashSet<String> = HashSet::new();
    let mut moved_players: HashSet<String> = HashSet::new();
    let mut locked_clubs: HashSet<String> = HashSet::new();

    let mut club_order: Vec<usize> = (0..state.clubs.len()).collect();
    club_order.sort_by(|a, b| state.clubs[*a].id.cmp(&state.clubs[*b].id));

    for index in club_order {
        if moves.len() >= max_moves {
            break;
        }

        let buyer = state.clubs[index].clone();
        if locked_clubs.contains(&buyer.id) {
            continue;
        }
        if state.seat_status.get(&buyer.id).map(String::as_str) != Some("ai") {
            continue;
        }

        let Some(choice) = choose_move(
            &state.players,
            &buyer,
            &state.seat_status,
            &moved_players,
            &locked_clubs,
        ) else {
            continue;
        };

        let player = state.players[choice.player_index].clone();
        let result = market::sign_player(
            db,
            &market::SigningRequest {
                world_id,
                season_id: &season.id,
                player_id: &player.id,
                to_club_id: &buyer.id,
                from_club_id: choice.from_club_id.as_deref(),
                fee_cents: choice.fee_cents,
                wage_cents: choice.wage_cents,
                years: 3,
            },
        )
        .await;

        match result {
            Ok(_) => {}
            // A candidate can lose a race against the stored world; skip it
            // and keep trying other clubs instead of failing the whole call.
            Err(
                RequestError::NotFound(_)
                | RequestError::BudgetExceeded(_)
                | RequestError::SquadLimit(_)
                | RequestError::SameClub(_)
                | RequestError::FreeAgentMismatch(_),
            ) => continue,
            Err(error) => return Err(error),
        }

        apply_move(&mut state, index, &choice);
        moved_players.insert(player.id.clone());
        locked_clubs.insert(buyer.id.clone());
        changed.insert(buyer.id.clone());
        if let Some(from_club_id) = &choice.from_club_id {
            locked_clubs.insert(from_club_id.clone());
            changed.insert(from_club_id.clone());
        }

        moves.push(json!({
            "club_id": &buyer.id,
            "club_name": &buyer.name,
            "player_id": &player.id,
            "player_name": &player.name,
            "from_club_id": &choice.from_club_id,
            "fee_cents": choice.fee_cents,
            "reason": &choice.reason,
        }));
    }

    let moves_len = moves.len();
    let clubs_changed = changed.len();

    crate::events::emit(
        db,
        world_id,
        "ai.market_ran",
        json!({ "moves": moves_len, "clubs_changed": clubs_changed }),
    )
    .await;

    Ok(json!({
        "moves": moves,
        "clubs_changed": changed.len(),
    }))
}

async fn load_state(db: &Database, world_id: &str) -> Result<MarketState, RequestError> {
    let mut clubs = db.list_clubs(world_id).await?;
    clubs.sort_by(|a, b| a.id.cmp(&b.id));

    let seats = db.list_seats(world_id).await?;
    let seat_status: HashMap<String, String> = seats
        .into_iter()
        .map(|seat| (seat.club_id, seat.status))
        .collect();

    let players = sqlx::query_as::<_, MarketPlayer>(
        "SELECT player.id, player.name, player.\"position\", player.ability,
                contract.club_id AS active_club_id,
                contract.wage_cents AS active_wage_cents
         FROM world.players player
         LEFT JOIN LATERAL (
             SELECT current.club_id, current.wage_cents
             FROM world.contracts current
             WHERE current.world_id = player.world_id
               AND current.player_id = player.id
               AND current.active
             ORDER BY current.signed_on DESC, current.id
             LIMIT 1
         ) contract ON TRUE
         WHERE player.world_id = $1
         ORDER BY player.id",
    )
    .bind(world_id)
    .fetch_all(db.pool())
    .await?;

    Ok(MarketState {
        clubs,
        seat_status,
        players,
    })
}

/// Picks the best legal, affordable candidate for `buyer`.
fn choose_move(
    players: &[MarketPlayer],
    buyer: &Club,
    seat_status: &HashMap<String, String>,
    moved_players: &HashSet<String>,
    locked_clubs: &HashSet<String>,
) -> Option<MoveChoice> {
    let squad: Vec<&MarketPlayer> = squad_of(players, &buyer.id);
    if squad.len().saturating_add(1) > market::MAX_SQUAD {
        return None;
    }

    let (order, reason) = target_order(&squad);
    let wage_bill: i64 = squad
        .iter()
        .filter_map(|player| player.active_wage_cents)
        .sum();
    // Only hold the "upgrade" floor when the squad is already healthy and the
    // target comes from average ability; shortages must accept any body.
    let use_floor = squad.len() >= HEALTHY_SQUAD
        && !reason.starts_with("goalkeeper")
        && reason != "small squad";

    for position_index in order {
        let floor = if use_floor {
            group_average(&squad, position_index)
        } else {
            0
        };

        let mut best: Option<usize> = None;
        for (index, player) in players.iter().enumerate() {
            if player.position_index() != position_index {
                continue;
            }
            if moved_players.contains(&player.id) {
                continue;
            }
            if player.active_club_id.as_deref() == Some(buyer.id.as_str()) {
                continue;
            }
            if use_floor && i64::from(player.ability) <= floor {
                continue;
            }

            let fee_cents = match &player.active_club_id {
                None => 0,
                Some(seller_id) => {
                    if seller_id == &buyer.id {
                        continue;
                    }
                    if locked_clubs.contains(seller_id) {
                        continue;
                    }
                    if seat_status.get(seller_id).map(String::as_str) != Some("ai") {
                        continue;
                    }
                    let seller_squad = squad_of(players, seller_id);
                    if seller_squad.len() <= HEALTHY_SQUAD {
                        continue;
                    }
                    let counts = position_counts(&seller_squad);
                    if counts[position_index] <= POSITION_MINIMUMS[position_index] {
                        continue;
                    }
                    if seller_squad.len().saturating_sub(1) < market::MIN_SQUAD {
                        continue;
                    }
                    let keepers_after = counts[0].saturating_sub(usize::from(position_index == 0));
                    if keepers_after < market::MIN_KEEPERS {
                        continue;
                    }
                    market::asking_price_cents(player.ability)
                }
            };

            let wage_cents = market::wage_cents_for(player.ability);
            if fee_cents > buyer.budget_cents {
                continue;
            }
            if wage_bill.saturating_add(wage_cents) > buyer.wage_budget_cents {
                continue;
            }

            let better = match best {
                None => true,
                Some(current) => {
                    player.ability > players[current].ability
                        || (player.ability == players[current].ability
                            && player.id < players[current].id)
                }
            };
            if better {
                best = Some(index);
            }
        }

        if let Some(index) = best {
            let player = &players[index];
            return Some(MoveChoice {
                player_index: index,
                from_club_id: player.active_club_id.clone(),
                fee_cents: match &player.active_club_id {
                    Some(_) => market::asking_price_cents(player.ability),
                    None => 0,
                },
                wage_cents: market::wage_cents_for(player.ability),
                reason: reason.clone(),
            });
        }
    }

    None
}

/// Applies a persisted move to the in-memory state so later clubs see it.
fn apply_move(state: &mut MarketState, buyer_index: usize, choice: &MoveChoice) {
    if let Some(player) = state.players.get_mut(choice.player_index) {
        player.active_club_id = Some(state.clubs[buyer_index].id.clone());
        player.active_wage_cents = Some(choice.wage_cents);
    }

    if let Some(buyer) = state.clubs.get_mut(buyer_index) {
        buyer.budget_cents = buyer.budget_cents.saturating_sub(choice.fee_cents);
    }

    if let Some(seller_id) = &choice.from_club_id
        && let Some(seller) = state.clubs.iter_mut().find(|club| &club.id == seller_id)
    {
        seller.budget_cents = seller.budget_cents.saturating_add(choice.fee_cents);
    }
}

/// Position groups to try, in order, plus the human-readable reason.
fn target_order(squad: &[&MarketPlayer]) -> (Vec<usize>, String) {
    let counts = position_counts(squad);
    let weakness = weakness_order(squad);

    if counts[0] < market::MIN_KEEPERS {
        let mut order = vec![0];
        order.extend(weakness.iter().copied().filter(|&index| index != 0));
        return (order, "goalkeeper shortage".to_owned());
    }

    if squad.len() < HEALTHY_SQUAD {
        let mut order: Vec<usize> = (0..POSITIONS.len()).collect();
        order.sort_by_key(|&index| {
            (
                Reverse(POSITION_MINIMUMS[index].saturating_sub(counts[index])),
                index,
            )
        });
        return (order, "small squad".to_owned());
    }

    let weakest = weakness.first().copied().unwrap_or(0);
    (
        vec![weakest],
        format!("weakest position: {}", POSITIONS[weakest]),
    )
}

/// Positions ordered by ascending group average, ties by canonical order.
fn weakness_order(squad: &[&MarketPlayer]) -> Vec<usize> {
    let counts = position_counts(squad);
    let totals = position_totals(squad);
    let mut order: Vec<usize> = (0..POSITIONS.len()).collect();
    order.sort_by_key(|&index| {
        let average = if counts[index] == 0 {
            0
        } else {
            totals[index] * 1_000 / counts[index] as i64
        };
        (average, index)
    });
    order
}

fn squad_of<'a>(players: &'a [MarketPlayer], club_id: &str) -> Vec<&'a MarketPlayer> {
    players
        .iter()
        .filter(|player| player.active_club_id.as_deref() == Some(club_id))
        .collect()
}

fn position_counts(squad: &[&MarketPlayer]) -> [usize; 4] {
    let mut counts = [0usize; 4];
    for player in squad {
        counts[player.position_index()] += 1;
    }
    counts
}

fn position_totals(squad: &[&MarketPlayer]) -> [i64; 4] {
    let mut totals = [0i64; 4];
    for player in squad {
        totals[player.position_index()] += i64::from(player.ability);
    }
    totals
}

fn group_average(squad: &[&MarketPlayer], position_index: usize) -> i64 {
    let counts = position_counts(squad);
    if counts[position_index] == 0 {
        return 0;
    }
    position_totals(squad)[position_index] / counts[position_index] as i64
}

impl MarketPlayer {
    fn position_index(&self) -> usize {
        POSITIONS
            .iter()
            .position(|position| *position == self.position)
            .unwrap_or(POSITIONS.len() - 1)
    }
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

fn max_moves_arg(args: &Value) -> Result<usize, RequestError> {
    let value = match args.get("max_moves") {
        None | Some(Value::Null) => return Ok(DEFAULT_MOVES as usize),
        Some(value) => value,
    };

    let moves = value
        .as_i64()
        .ok_or_else(|| RequestError::invalid_args("`max_moves` must be an integer"))?;

    if !(1..=MAX_MOVES).contains(&moves) {
        return Err(RequestError::invalid_args(format!(
            "`max_moves` must be between 1 and {MAX_MOVES}"
        )));
    }

    Ok(moves as usize)
}

fn token_arg(args: &Value) -> Result<&str, RequestError> {
    match args.get("token").and_then(Value::as_str) {
        Some(token) if !token.trim().is_empty() => Ok(token),
        _ => Err(RequestError::unauthorized("a session token is required")),
    }
}
