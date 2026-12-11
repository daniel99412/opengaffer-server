//! Host-only weekly development command: `world.train`.
//!
//! Advances every active player one development cycle for the current played
//! week. The caller must present a live session token and own the world's host
//! lease, mirroring the write gate used by `world.advance`, `world.ai_market`
//! and `world.ai_contracts`.
//!
//! A week is the number of distinct matchdays that already have results, so a
//! cycle can only run after at least one round has been played and only once
//! per played week. Progression is deterministic: the ability/potential deltas
//! come from a hash of `(world_id, season_id, week, player_id)` and age is
//! measured against the season's `starts_on`, never wall-clock time. Every write
//! lands in a single transaction.

use std::collections::HashSet;

use chrono::{Datelike, NaiveDate};
use gaffer_db::{Database, NewPlayerProgress, NewTrainingSession, TrainingPlayerUpdate};
use serde_json::{Value, json};

use crate::service::RequestError;

/// Request methods served by this module.
pub const METHODS: &[&str] = &["world.train"];

/// Returns whether `name` is a training request method.
pub fn is_method(name: &str) -> bool {
    METHODS.contains(&name)
}

/// Answers a training request.
pub async fn handle(db: &Database, name: &str, args: &Value) -> Result<Value, RequestError> {
    match name {
        "world.train" => world_train(db, args).await,
        other => Err(RequestError::Internal(format!(
            "request method not routed: {other}"
        ))),
    }
}

/// A player with an active contract, loaded once per call.
#[derive(Debug, Clone, sqlx::FromRow)]
struct TrainingPlayer {
    id: String,
    name: String,
    birth_date: NaiveDate,
    ability: i16,
    potential: i16,
    club_id: String,
}

/// One player's ability/potential change in this cycle.
#[derive(Debug, Clone)]
struct Change {
    player_id: String,
    player_name: String,
    club_id: String,
    old_ability: i16,
    new_ability: i16,
    old_potential: i16,
    new_potential: i16,
    delta: i16,
}

async fn world_train(db: &Database, args: &Value) -> Result<Value, RequestError> {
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

    // Same write gate as `world.advance`, `world.ai_market` and `world.ai_contracts`.
    crate::session::ensure_host_lease(db, world_id, &session.id).await?;

    let played_rounds: i64 = sqlx::query_scalar(
        "SELECT COUNT(DISTINCT fixture.\"round\")
         FROM world.fixtures fixture
         JOIN world.match_results result
           ON result.world_id = fixture.world_id
          AND result.fixture_id = fixture.id
         WHERE fixture.world_id = $1 AND fixture.season_id = $2",
    )
    .bind(world_id)
    .bind(season_id)
    .fetch_one(db.pool())
    .await?;

    if played_rounds <= 0 {
        return Err(RequestError::invalid_args("no rounds played yet"));
    }
    let week = i32::try_from(played_rounds)
        .map_err(|_| RequestError::invalid_args("too many played rounds"))?;

    if db
        .training_session_exists(world_id, season_id, week)
        .await?
    {
        return Err(RequestError::conflict(
            "training cycle already applied for this week",
            json!({ "week": week }),
        ));
    }

    let players = load_players(db, world_id).await?;

    let mut updates = Vec::new();
    let mut progress = Vec::with_capacity(players.len());
    let mut changes = Vec::new();
    let mut improved = 0i32;
    let mut declined = 0i32;
    let mut unchanged = 0i32;
    let mut clubs: HashSet<String> = HashSet::new();

    for player in &players {
        let age = age_on(player.birth_date, season.starts_on);
        let hash = training_hash(world_id, season_id, week, &player.id);
        let (new_ability, new_potential) = progression(age, hash, player.ability, player.potential);
        let delta = new_ability - player.ability;

        match delta.cmp(&0) {
            std::cmp::Ordering::Greater => improved += 1,
            std::cmp::Ordering::Less => declined += 1,
            std::cmp::Ordering::Equal => unchanged += 1,
        }

        let changed = new_ability != player.ability || new_potential != player.potential;
        if changed {
            clubs.insert(player.club_id.clone());
            updates.push(TrainingPlayerUpdate {
                player_id: player.id.clone(),
                ability: new_ability,
                potential: new_potential,
            });
            changes.push(Change {
                player_id: player.id.clone(),
                player_name: player.name.clone(),
                club_id: player.club_id.clone(),
                old_ability: player.ability,
                new_ability,
                old_potential: player.potential,
                new_potential,
                delta,
            });
        }

        progress.push(NewPlayerProgress {
            season_id: season_id.to_owned(),
            week,
            player_id: player.id.clone(),
            club_id: player.club_id.clone(),
            old_ability: player.ability,
            new_ability,
            old_potential: player.potential,
            new_potential,
        });
    }

    let players_count = i32::try_from(players.len()).unwrap_or(i32::MAX);

    db.apply_training_cycle(
        world_id,
        &NewTrainingSession {
            season_id: season_id.to_owned(),
            week,
            players: players_count,
            improved,
            declined,
            unchanged,
        },
        &updates,
        &progress,
    )
    .await?;

    changes.sort_by(|left, right| left.player_id.cmp(&right.player_id));

    let mut improvers: Vec<&Change> = changes.iter().filter(|change| change.delta > 0).collect();
    improvers.sort_by(|left, right| {
        right
            .delta
            .cmp(&left.delta)
            .then_with(|| right.new_ability.cmp(&left.new_ability))
            .then_with(|| left.player_id.cmp(&right.player_id))
    });
    improvers.truncate(10);

    let mut decliners: Vec<&Change> = changes.iter().filter(|change| change.delta < 0).collect();
    decliners.sort_by(|left, right| {
        left.delta
            .cmp(&right.delta)
            .then_with(|| left.new_ability.cmp(&right.new_ability))
            .then_with(|| left.player_id.cmp(&right.player_id))
    });
    decliners.truncate(10);

    crate::events::emit(
        db,
        world_id,
        "training.applied",
        json!({
            "season_id": season_id,
            "week": week,
            "players": players_count,
            "improved": improved,
            "declined": declined,
            "unchanged": unchanged,
            "clubs_changed": i32::try_from(clubs.len()).unwrap_or(i32::MAX),
        }),
    )
    .await;

    Ok(json!({
        "world_id": world_id,
        "season_id": season_id,
        "week": week,
        "players": players_count,
        "improved": improved,
        "declined": declined,
        "unchanged": unchanged,
        "clubs_changed": i32::try_from(clubs.len()).unwrap_or(i32::MAX),
        "changes": changes.iter().map(change_value).collect::<Vec<_>>(),
        "top_improvers": improvers.iter().map(|change| ranked_value(change)).collect::<Vec<_>>(),
        "top_decliners": decliners.iter().map(|change| ranked_value(change)).collect::<Vec<_>>(),
    }))
}

/// Deterministic progression for one player.
///
/// `hash` is [`training_hash`] for the cycle and player; it drives the
/// variation inside each age band. Ability never leaves `1..=100` and never
/// exceeds potential; potential only grows for players aged 21 or younger.
pub fn progression(age: i32, hash: u64, ability: i16, potential: i16) -> (i16, i16) {
    let mut new_potential = potential;

    let delta: i16 = if age <= 21 {
        // "Some chance" of one extra potential point: one hash in four.
        if (hash >> 8).is_multiple_of(4) {
            new_potential = new_potential.saturating_add(1).min(100);
        }
        1 + ((hash % 2) as i16)
    } else if age <= 25 {
        (hash % 2) as i16
    } else if age <= 29 {
        (hash % 3) as i16 - 1
    } else if age <= 32 {
        -((hash % 2) as i16)
    } else {
        -1 - ((hash % 2) as i16)
    };

    let mut new_ability = ability.saturating_add(delta).clamp(1, 100);
    if new_ability > new_potential {
        new_ability = new_potential;
    }
    new_ability = new_ability.clamp(1, 100);
    new_potential = new_potential.clamp(1, 100).max(new_ability);

    (new_ability, new_potential)
}

/// Hash that seeds the deterministic progression of one player in one cycle.
pub fn training_hash(world_id: &str, season_id: &str, week: i32, player_id: &str) -> u64 {
    let key = format!("{world_id}|{season_id}|{week}|{player_id}");
    fnv1a(&key)
}

/// FNV-1a 64-bit hash.
fn fnv1a(value: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in value.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Loads every player with an active contract, plus the club holding it.
async fn load_players(db: &Database, world_id: &str) -> Result<Vec<TrainingPlayer>, RequestError> {
    let players = sqlx::query_as::<_, TrainingPlayer>(
        "SELECT player.id, player.name, player.birth_date,
                player.ability, player.potential, contract.club_id
         FROM world.players player
         JOIN LATERAL (
             SELECT current.club_id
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

    Ok(players)
}

fn change_value(change: &Change) -> Value {
    json!({
        "player_id": &change.player_id,
        "player_name": &change.player_name,
        "club_id": &change.club_id,
        "old_ability": change.old_ability,
        "new_ability": change.new_ability,
        "old_potential": change.old_potential,
        "new_potential": change.new_potential,
    })
}

fn ranked_value(change: &Change) -> Value {
    json!({
        "player_id": &change.player_id,
        "player_name": &change.player_name,
        "club_id": &change.club_id,
        "delta": change.delta,
        "old_ability": change.old_ability,
        "new_ability": change.new_ability,
        "old_potential": change.old_potential,
        "new_potential": change.new_potential,
    })
}

/// Full years between `birth_date` and `date`.
fn age_on(birth_date: NaiveDate, date: NaiveDate) -> i32 {
    let mut age = date.year() - birth_date.year();
    if (date.month(), date.day()) < (birth_date.month(), birth_date.day()) {
        age -= 1;
    }
    age.max(0)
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
