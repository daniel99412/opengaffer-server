//! Host-only contract command: `world.ai_contracts`.
//!
//! Lets every AI-controlled club renew its key players and release dead weight
//! before the offseason expires every short contract. The host lease owner
//! triggers it; human (and reserved) seats are never touched.
//!
//! The command only looks at active contracts with `years_remaining <= 1`. It
//! renews above-average players while the wage ceiling allows it, then releases
//! leftover low-ability veterans and surplus players as long as the squad stays
//! at 16 players and 2 goalkeepers. Every write lands in one transaction.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use chrono::{Datelike, Duration, NaiveDate, Utc};
use gaffer_db::{Club, ContractChange, Database};
use serde_json::{Value, json};

use crate::ai_market::POSITION_MINIMUMS;
use crate::market;
use crate::service::RequestError;

/// Request methods served by this module.
pub const METHODS: &[&str] = &["world.ai_contracts"];

/// Contract moves per call when `max_moves` is omitted.
const DEFAULT_MOVES: i64 = 5;
/// Upper bound on contract moves per call.
const MAX_MOVES: i64 = 50;
/// Shortest renewal accepted by the command.
const MIN_RENEWAL_YEARS: i64 = 1;
/// Longest renewal accepted by the command.
const MAX_RENEWAL_YEARS: i64 = 4;
/// Wage raise offered on top of the current wage, in percent.
const RENEWAL_RAISE_PERCENT: i64 = 10;
/// Ability at or below which an expiring player is dead weight.
const LOW_ABILITY: i16 = 45;
/// Age at which an under-performing expiring player counts as a veteran.
const VETERAN_AGE: i32 = 32;
/// Age at or below which a high-potential player is still a prospect.
const PROSPECT_AGE: i32 = 24;
/// How far above the squad average a player must sit to be a key player.
const KEY_ABILITY_MARGIN: i16 = 2;
/// Potential that makes a young player worth keeping.
const PROSPECT_POTENTIAL: i16 = 80;
/// How far below the squad average a prospect may sit.
const PROSPECT_ABILITY_MARGIN: i16 = 5;
/// Positions in canonical order.
const POSITIONS: [&str; 4] = ["goalkeeper", "defender", "midfielder", "forward"];

/// Returns whether `name` is an AI-contracts request method.
pub fn is_method(name: &str) -> bool {
    METHODS.contains(&name)
}

/// Answers an AI-contracts request.
pub async fn handle(db: &Database, name: &str, args: &Value) -> Result<Value, RequestError> {
    match name {
        "world.ai_contracts" => world_ai_contracts(db, args).await,
        other => Err(RequestError::Internal(format!(
            "request method not routed: {other}"
        ))),
    }
}

/// A player plus its live contract state, loaded once per call.
#[derive(Debug, Clone, sqlx::FromRow)]
struct SquadPlayer {
    club_id: String,
    contract_id: String,
    player_id: String,
    player_name: String,
    position: String,
    ability: i16,
    potential: i16,
    birth_date: NaiveDate,
    wage_cents: i64,
    years_remaining: i16,
}

/// One planned, not yet persisted contract mutation.
enum PlannedAction {
    Renew {
        contract_id: String,
        player_id: String,
        player_name: String,
        old_wage_cents: i64,
        new_wage_cents: i64,
        old_years_remaining: i16,
        new_years_remaining: i16,
        expires_on: NaiveDate,
    },
    Release {
        contract_id: String,
        player_id: String,
        player_name: String,
        old_wage_cents: i64,
        old_years_remaining: i16,
        reason: &'static str,
    },
}

/// A club's ordered plan: renewals first, then releases.
struct ClubPlan {
    club_id: String,
    club_name: String,
    actions: Vec<PlannedAction>,
}

async fn world_ai_contracts(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_str(args, "world_id")?;
    let season_id = optional_str(args, "season_id")?;
    let max_moves = max_moves_arg(args)?;

    let (session, _account) = crate::session::authenticate(db, token_arg(args)?).await?;

    market::ensure_world(db, world_id).await?;
    market::resolve_season(db, world_id, season_id).await?;

    // Same write gate as `world.advance` and `world.ai_market`.
    crate::session::ensure_host_lease(db, world_id, &session.id).await?;

    let mut squads = load_squads(db, world_id).await?;
    let seats: HashMap<String, String> = db
        .list_seats(world_id)
        .await?
        .into_iter()
        .map(|seat| (seat.club_id, seat.status))
        .collect();

    let mut clubs = db.list_clubs(world_id).await?;
    clubs.sort_by(|left, right| left.id.cmp(&right.id));

    let today = Utc::now().date_naive();
    let mut plans = Vec::new();
    for club in &clubs {
        if seats.get(&club.id).map(String::as_str) != Some("ai") {
            continue;
        }
        let squad = squads.remove(&club.id).unwrap_or_default();
        if squad.is_empty() {
            continue;
        }

        let actions = plan_club(club, &squad, today);
        if !actions.is_empty() {
            plans.push(ClubPlan {
                club_id: club.id.clone(),
                club_name: club.name.clone(),
                actions,
            });
        }
    }

    // Round-robin across clubs so a low max_moves does not let the first clubs
    // consume the whole budget, while the order inside each club is preserved
    // (all renewals before any release).
    let mut cursors = vec![0usize; plans.len()];
    let mut changes = Vec::new();
    let mut renewals = Vec::new();
    let mut releases = Vec::new();
    let mut changed: HashSet<String> = HashSet::new();
    let mut moves = 0usize;

    'apply: loop {
        let mut progressed = false;

        for (index, plan) in plans.iter().enumerate() {
            if moves >= max_moves {
                break 'apply;
            }
            let Some(action) = plan.actions.get(cursors[index]) else {
                continue;
            };
            progressed = true;
            cursors[index] += 1;

            match action {
                PlannedAction::Renew {
                    contract_id,
                    player_id,
                    player_name,
                    old_wage_cents,
                    new_wage_cents,
                    old_years_remaining,
                    new_years_remaining,
                    expires_on,
                } => {
                    changes.push(ContractChange::Renew {
                        contract_id: contract_id.clone(),
                        wage_cents: *new_wage_cents,
                        years_remaining: *new_years_remaining,
                        expires_on: *expires_on,
                    });
                    renewals.push(json!({
                        "club_id": &plan.club_id,
                        "club_name": &plan.club_name,
                        "player_id": player_id,
                        "player_name": player_name,
                        "old_wage_cents": old_wage_cents,
                        "new_wage_cents": new_wage_cents,
                        "old_years_remaining": old_years_remaining,
                        "new_years_remaining": new_years_remaining,
                    }));
                }
                PlannedAction::Release {
                    contract_id,
                    player_id,
                    player_name,
                    old_wage_cents,
                    old_years_remaining,
                    reason,
                } => {
                    changes.push(ContractChange::Release {
                        contract_id: contract_id.clone(),
                    });
                    releases.push(json!({
                        "club_id": &plan.club_id,
                        "club_name": &plan.club_name,
                        "player_id": player_id,
                        "player_name": player_name,
                        "old_wage_cents": old_wage_cents,
                        "old_years_remaining": old_years_remaining,
                        "reason": reason,
                    }));
                }
            }

            changed.insert(plan.club_id.clone());
            moves += 1;
        }

        if !progressed {
            break;
        }
    }

    db.apply_contract_changes(world_id, &changes).await?;

    let renewals_len = renewals.len();
    let releases_len = releases.len();
    let clubs_changed = changed.len();

    crate::events::emit(
        db,
        world_id,
        "ai.contracts_ran",
        json!({
            "renewals": renewals_len,
            "releases": releases_len,
            "clubs_changed": clubs_changed,
        }),
    )
    .await;

    Ok(json!({
        "renewals": renewals,
        "releases": releases,
        "clubs_changed": changed.len(),
    }))
}

/// Loads every active contract joined to its player, grouped by club.
async fn load_squads(
    db: &Database,
    world_id: &str,
) -> Result<HashMap<String, Vec<SquadPlayer>>, RequestError> {
    let rows = sqlx::query_as::<_, SquadPlayer>(
        "SELECT contract.club_id, contract.id AS contract_id,
                contract.player_id, player.name AS player_name,
                player.\"position\", player.ability, player.potential,
                player.birth_date, contract.wage_cents,
                contract.years_remaining
         FROM world.contracts contract
         JOIN world.players player
           ON player.world_id = contract.world_id
          AND player.id = contract.player_id
         WHERE contract.world_id = $1 AND contract.active
         ORDER BY contract.club_id, player.id",
    )
    .bind(world_id)
    .fetch_all(db.pool())
    .await?;

    let mut squads: HashMap<String, Vec<SquadPlayer>> = HashMap::new();
    for row in rows {
        squads.entry(row.club_id.clone()).or_default().push(row);
    }

    Ok(squads)
}

/// Builds a club's ordered action plan.
fn plan_club(club: &Club, squad: &[SquadPlayer], today: NaiveDate) -> Vec<PlannedAction> {
    let mut actions = Vec::new();
    let squad_len = squad.len();
    let mut live_count = squad_len;
    let mut counts = position_counts(squad);
    let mut live_keepers = counts[0];
    let total_ability: i64 = squad.iter().map(|player| i64::from(player.ability)).sum();
    let average_ability = total_ability / squad_len as i64;
    let mut wage_bill: i64 = squad
        .iter()
        .map(|player| player.wage_cents)
        .fold(0i64, i64::saturating_add);

    let mut expiring: Vec<usize> = (0..squad_len)
        .filter(|&index| squad[index].years_remaining <= 1)
        .collect();
    expiring.sort_by(|&left, &right| compare_players(squad, left, right, today));

    let mut renewed: HashSet<String> = HashSet::new();

    // Renew the best expiring players while the wage ceiling allows it.
    for &index in &expiring {
        let player = &squad[index];
        let age = age_on(player.birth_date, today);
        if !worth_renewing(player, age, average_ability) {
            continue;
        }

        let raised_wage = player
            .wage_cents
            .saturating_add(player.wage_cents / RENEWAL_RAISE_PERCENT);
        let new_wage_cents = raised_wage.max(market::wage_cents_for(player.ability));
        let delta = new_wage_cents.saturating_sub(player.wage_cents);
        if wage_bill.saturating_add(delta) > club.wage_budget_cents {
            continue;
        }

        let years = renewal_years(age);
        let expires_on = today + Duration::days(365 * years);
        wage_bill = wage_bill.saturating_add(delta);
        renewed.insert(player.contract_id.clone());
        actions.push(PlannedAction::Renew {
            contract_id: player.contract_id.clone(),
            player_id: player.player_id.clone(),
            player_name: player.player_name.clone(),
            old_wage_cents: player.wage_cents,
            new_wage_cents,
            old_years_remaining: player.years_remaining,
            new_years_remaining: i16::try_from(years).unwrap_or(i16::MAX),
            expires_on,
        });
    }

    // Release dead weight that could not be renewed, never breaking the floors.
    for &index in &expiring {
        let player = &squad[index];
        if renewed.contains(&player.contract_id) {
            continue;
        }

        let age = age_on(player.birth_date, today);
        let Some(reason) = dead_weight_reason(player, age, average_ability, &counts) else {
            continue;
        };

        if live_count <= market::MIN_SQUAD {
            break;
        }
        let is_keeper = player.position == "goalkeeper";
        if is_keeper && live_keepers <= market::MIN_KEEPERS {
            continue;
        }

        actions.push(PlannedAction::Release {
            contract_id: player.contract_id.clone(),
            player_id: player.player_id.clone(),
            player_name: player.player_name.clone(),
            old_wage_cents: player.wage_cents,
            old_years_remaining: player.years_remaining,
            reason,
        });
        live_count -= 1;
        counts[position_index(&player.position)] -= 1;
        if is_keeper {
            live_keepers -= 1;
        }
    }

    actions
}

/// Whether an expiring player is valuable enough to extend.
fn worth_renewing(player: &SquadPlayer, age: i32, average_ability: i64) -> bool {
    let ability = i64::from(player.ability);
    let key_player = ability >= average_ability + i64::from(KEY_ABILITY_MARGIN);
    let prospect = age <= PROSPECT_AGE
        && player.potential >= PROSPECT_POTENTIAL
        && ability + i64::from(PROSPECT_ABILITY_MARGIN) >= average_ability;
    let dead_weight_veteran = age >= VETERAN_AGE && ability < average_ability;

    (key_player || prospect) && !dead_weight_veteran
}

/// Classifies an expiring player that should be released, if any.
fn dead_weight_reason(
    player: &SquadPlayer,
    age: i32,
    average_ability: i64,
    counts: &[usize; 4],
) -> Option<&'static str> {
    let ability = i64::from(player.ability);

    if player.ability < LOW_ABILITY {
        return Some("low ability");
    }
    if age >= VETERAN_AGE && ability < average_ability {
        return Some("aging veteran");
    }

    let position = position_index(&player.position);
    if counts[position] > POSITION_MINIMUMS[position] && ability < average_ability {
        return Some("surplus");
    }

    None
}

/// Renewal length: younger players get the longest extensions.
fn renewal_years(age: i32) -> i64 {
    match age {
        ..=23 => MAX_RENEWAL_YEARS,
        24..=27 => 3,
        28..=31 => 2,
        _ => MIN_RENEWAL_YEARS,
    }
}

/// Orders expiring players by ability, potential, age and id.
fn compare_players(squad: &[SquadPlayer], left: usize, right: usize, today: NaiveDate) -> Ordering {
    let left_player = &squad[left];
    let right_player = &squad[right];

    right_player
        .ability
        .cmp(&left_player.ability)
        .then_with(|| right_player.potential.cmp(&left_player.potential))
        .then_with(|| {
            age_on(left_player.birth_date, today).cmp(&age_on(right_player.birth_date, today))
        })
        .then_with(|| left_player.player_id.cmp(&right_player.player_id))
}

fn position_counts(squad: &[SquadPlayer]) -> [usize; 4] {
    let mut counts = [0usize; 4];
    for player in squad {
        counts[position_index(&player.position)] += 1;
    }
    counts
}

fn position_index(position: &str) -> usize {
    POSITIONS
        .iter()
        .position(|candidate| *candidate == position)
        .unwrap_or(POSITIONS.len() - 1)
}

/// Full years between `birth` and `today`.
fn age_on(birth: NaiveDate, today: NaiveDate) -> i32 {
    let mut age = today.year() - birth.year();
    if (today.month(), today.day()) < (birth.month(), birth.day()) {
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
