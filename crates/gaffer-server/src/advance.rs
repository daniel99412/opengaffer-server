//! Playable-world request: `world.advance`.
//!
//! Advances a season by simulating the next matchday (or several). The caller
//! must present a live session token and own the world's host lease, mirroring
//! the write gate used by `session.invite`. Every fixture in the selected
//! rounds is simulated with `gaffer-sim`, its result is persisted and the
//! season standings are rebuilt from every recorded result.

use std::collections::{BTreeMap, HashMap, HashSet};

use gaffer_db::{Club, Database, Fixture, LineupPlayer, NewMatchResult, NewStanding, Player};
use gaffer_sim::{MatchInput, PlayerSnapshot, Position, TeamSnapshot, simulate};
use serde_json::{Value, json};

use crate::service::RequestError;

/// Request methods served by this module.
pub const METHODS: &[&str] = &["world.advance"];

/// Maximum number of matchdays a single request may play.
const MAX_ROUNDS: usize = 100;

/// Players the engine needs per side.
const MIN_SQUAD: usize = 11;

/// First round reserved for knockout (Liguilla) fixtures, which do not count
/// toward the league table. League matchdays use rounds `< 100`.
const KNOCKOUT_ROUND_START: i32 = 100;

/// Returns whether `name` is a playable-world request method.
pub fn is_method(name: &str) -> bool {
    METHODS.contains(&name)
}

/// Answers a playable-world request.
pub async fn handle(db: &Database, name: &str, args: &Value) -> Result<Value, RequestError> {
    match name {
        "world.advance" => world_advance(db, args).await,
        other => Err(RequestError::Internal(format!(
            "request method not routed: {other}"
        ))),
    }
}

async fn world_advance(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_str(args, "world_id")?;
    let season_id = required_str(args, "season_id")?;
    let rounds = rounds_arg(args)?;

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

    // Only the current host lease owner may mutate the world.
    crate::session::ensure_host_lease(db, world_id, &session.id).await?;

    let unplayed = db.list_unplayed_fixtures(world_id, season_id).await?;
    if unplayed.is_empty() {
        return Err(RequestError::season_complete(format!(
            "season has no unplayed fixtures: {season_id}"
        )));
    }

    let (selected, played_rounds) = select_rounds(unplayed, rounds);

    let clubs: HashMap<String, Club> = db
        .list_clubs(world_id)
        .await?
        .into_iter()
        .map(|club| (club.id.clone(), club))
        .collect();

    let mut snapshots: HashMap<String, TeamSnapshot> = HashMap::new();
    for fixture in &selected {
        for club_id in [&fixture.home_club_id, &fixture.away_club_id] {
            if snapshots.contains_key(club_id) {
                continue;
            }
            let club = clubs.get(club_id).ok_or_else(|| {
                RequestError::Internal(format!("club not found in world {world_id}: {club_id}"))
            })?;
            let snapshot = build_team_snapshot(db, world_id, club).await?;
            snapshots.insert(club_id.clone(), snapshot);
        }
    }

    let mut results = Vec::with_capacity(selected.len());
    for fixture in &selected {
        let home = snapshots
            .get(&fixture.home_club_id)
            .cloned()
            .ok_or_else(|| {
                RequestError::Internal(format!("home snapshot missing for fixture {}", fixture.id))
            })?;
        let away = snapshots
            .get(&fixture.away_club_id)
            .cloned()
            .ok_or_else(|| {
                RequestError::Internal(format!("away snapshot missing for fixture {}", fixture.id))
            })?;

        let seed = match_seed(world_id, season_id, season.seed, fixture);
        let report = simulate(&MatchInput { home, away, seed })
            .map_err(|error| RequestError::Internal(format!("match simulation failed: {error}")))?;

        let report_json = serde_json::to_value(&report).map_err(|error| {
            RequestError::Internal(format!("cannot serialise match report: {error}"))
        })?;

        db.record_match_result(
            world_id,
            &NewMatchResult {
                fixture_id: fixture.id.clone(),
                home_goals: i16::from(report.home_goals),
                away_goals: i16::from(report.away_goals),
                report_json,
                digest: report.trace_hash.clone(),
            },
        )
        .await?;

        results.push(json!({
            "fixture_id": &fixture.id,
            "round": fixture.round,
            "leg": fixture.leg,
            "home_club_id": &fixture.home_club_id,
            "away_club_id": &fixture.away_club_id,
            "home_club_name": clubs.get(&fixture.home_club_id).map(|club| &club.name),
            "away_club_name": clubs.get(&fixture.away_club_id).map(|club| &club.name),
            "home_goals": report.home_goals,
            "away_goals": report.away_goals,
            "home_scorers": &report.home_scorers,
            "away_scorers": &report.away_scorers,
            "digest": &report.trace_hash,
        }));
    }

    let standings = recompute_standings(db, world_id, season_id, &clubs).await?;

    Ok(json!({
        "world_id": world_id,
        "season_id": season_id,
        "rounds": played_rounds,
        "results": results,
        "standings": standings,
    }))
}

/// Picks the fixtures of the first `rounds` distinct unplayed matchdays.
///
/// `unplayed` is ordered by round, so the result keeps schedule order and every
/// fixture of each selected matchday is included.
fn select_rounds(unplayed: Vec<Fixture>, rounds: usize) -> (Vec<Fixture>, Vec<i32>) {
    let mut selected = Vec::new();
    let mut played_rounds: Vec<i32> = Vec::new();

    for fixture in unplayed {
        if played_rounds.contains(&fixture.round) {
            selected.push(fixture);
            continue;
        }
        if played_rounds.len() >= rounds {
            break;
        }
        played_rounds.push(fixture.round);
        selected.push(fixture);
    }

    (selected, played_rounds)
}

/// Builds a [`TeamSnapshot`] from a club's active contracts.
///
/// When the club has saved tactics whose eleven players still have active
/// contracts at the club, exactly those starters are fielded. Otherwise the
/// full squad is passed to the engine, which picks the best eleven. Injured or
/// suspended players are left out of the fallback first; if that drops the
/// squad below a legal eleven, the best unavailable players are called up
/// anyway so the engine always receives a valid side (matching the demo).
async fn build_team_snapshot(
    db: &Database,
    world_id: &str,
    club: &Club,
) -> Result<TeamSnapshot, RequestError> {
    let players = db.list_players(world_id, &club.id).await?;
    if players.len() < MIN_SQUAD {
        return Err(RequestError::Internal(format!(
            "club {} has {} contracted players; at least {MIN_SQUAD} are required",
            club.id,
            players.len()
        )));
    }

    let starters = db
        .load_club_tactics(world_id, &club.id)
        .await?
        .and_then(|tactics| select_stored_eleven(&tactics.lineup, &players));
    if let Some(starters) = starters {
        return Ok(TeamSnapshot {
            id: club.id.clone(),
            name: club.name.clone(),
            players: starters.into_iter().map(snapshot_player).collect(),
        });
    }

    let unavailable: HashSet<String> = db
        .list_unavailable_players(world_id, &club.id)
        .await?
        .into_iter()
        .map(|entry| entry.player_id)
        .collect();

    let mut chosen: Vec<&Player> = players
        .iter()
        .filter(|player| !unavailable.contains(&player.id))
        .collect();

    if chosen.len() < MIN_SQUAD {
        let mut forced: Vec<&Player> = players
            .iter()
            .filter(|player| unavailable.contains(&player.id))
            .collect();
        forced.sort_by(|left, right| {
            right
                .ability
                .cmp(&left.ability)
                .then_with(|| left.id.cmp(&right.id))
        });
        let missing = MIN_SQUAD - chosen.len();
        chosen.extend(forced.into_iter().take(missing));
    }

    let players = chosen.into_iter().map(snapshot_player).collect();

    Ok(TeamSnapshot {
        id: club.id.clone(),
        name: club.name.clone(),
        players,
    })
}

/// Returns the stored starters when the saved lineup still names eleven
/// distinct players active at the club, in display order.
///
/// `players` is already scoped to the club's active contracts, so a player who
/// left, retired or lost the contract simply disappears from the map. `None`
/// means the lineup is stale or malformed and the caller must fall back to the
/// full squad.
pub fn select_stored_eleven<'a>(
    lineup: &[LineupPlayer],
    players: &'a [Player],
) -> Option<Vec<&'a Player>> {
    if lineup.len() != MIN_SQUAD {
        return None;
    }

    let active: HashMap<&str, &Player> = players
        .iter()
        .map(|player| (player.id.as_str(), player))
        .collect();
    let mut seen = HashSet::with_capacity(MIN_SQUAD);
    let mut starters = Vec::with_capacity(MIN_SQUAD);

    for entry in lineup {
        if !seen.insert(entry.player_id.as_str()) {
            return None;
        }
        starters.push(*active.get(entry.player_id.as_str())?);
    }

    Some(starters)
}

/// Maps a stored player row to the engine snapshot shape.
fn snapshot_player(player: &Player) -> PlayerSnapshot {
    PlayerSnapshot {
        id: player.id.clone(),
        name: player.name.clone(),
        position: position(&player.position),
        ability: player.ability.clamp(1, 100) as u8,
    }
}

/// Rebuilds the season table from every recorded result and persists it.
///
/// Clubs that only appear in fixtures still get a zeroed row. Rows are ranked
/// by points, goal difference, goals scored and finally club id so the table is
/// deterministic.
async fn recompute_standings(
    db: &Database,
    world_id: &str,
    season_id: &str,
    clubs: &HashMap<String, Club>,
) -> Result<Vec<Value>, RequestError> {
    let fixtures = db.list_fixtures(world_id, season_id).await?;
    let results = db.list_season_results(world_id, season_id).await?;

    // Knockout rounds (Liguilla) share the season's fixtures but must not feed
    // the league table. A knockout-only season has no league phase, so every
    // result counts.
    let has_league_rounds = fixtures
        .iter()
        .any(|fixture| fixture.round < KNOCKOUT_ROUND_START);
    let counts_for_table = |round: i32| !has_league_rounds || round < KNOCKOUT_ROUND_START;

    let mut table: BTreeMap<String, Stats> = BTreeMap::new();
    for fixture in &fixtures {
        if !counts_for_table(fixture.round) {
            continue;
        }
        table.entry(fixture.home_club_id.clone()).or_default();
        table.entry(fixture.away_club_id.clone()).or_default();
    }
    for result in &results {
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

    for (index, (club_id, stats)) in rows.iter().enumerate() {
        db.upsert_standing(
            world_id,
            &NewStanding {
                season_id: season_id.to_owned(),
                club_id: club_id.clone(),
                played: stats.played,
                won: stats.won,
                drawn: stats.drawn,
                lost: stats.lost,
                goals_for: stats.goals_for,
                goals_against: stats.goals_against,
                points: stats.points,
                position: i32::try_from(index + 1).unwrap_or(i32::MAX),
            },
        )
        .await?;
    }

    let standings = db.list_standings(world_id, season_id).await?;
    Ok(standings
        .iter()
        .map(|row| {
            json!({
                "position": row.position,
                "club_id": &row.club_id,
                "club_name": clubs.get(&row.club_id).map(|club| &club.name),
                "played": row.played,
                "won": row.won,
                "drawn": row.drawn,
                "lost": row.lost,
                "goals_for": row.goals_for,
                "goals_against": row.goals_against,
                "goal_difference": row.goals_for - row.goals_against,
                "points": row.points,
            })
        })
        .collect())
}

/// Adds one result to the table accumulator.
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

/// Maps a database position spelling to the engine enum.
fn position(value: &str) -> Position {
    match value {
        "goalkeeper" => Position::Goalkeeper,
        "defender" => Position::Defender,
        "forward" => Position::Forward,
        _ => Position::Midfielder,
    }
}

/// Derives a deterministic match seed from the world, season, round and
/// fixture ids plus the season seed.
fn match_seed(world_id: &str, season_id: &str, season_seed: i64, fixture: &Fixture) -> u64 {
    let key = format!(
        "{world_id}|{season_id}|{season_seed}|{}|{}",
        fixture.round, fixture.id
    );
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

fn rounds_arg(args: &Value) -> Result<usize, RequestError> {
    match args.get("rounds") {
        None | Some(Value::Null) => Ok(1),
        Some(value) => {
            let rounds = value
                .as_u64()
                .ok_or_else(|| RequestError::invalid_args("`rounds` must be a positive integer"))?;
            let rounds = usize::try_from(rounds).map_err(|_| {
                RequestError::invalid_args(format!("`rounds` must be between 1 and {MAX_ROUNDS}"))
            })?;
            if !(1..=MAX_ROUNDS).contains(&rounds) {
                return Err(RequestError::invalid_args(format!(
                    "`rounds` must be between 1 and {MAX_ROUNDS}"
                )));
            }
            Ok(rounds)
        }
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

fn required_token(args: &Value) -> Result<&str, RequestError> {
    match args.get("token").and_then(Value::as_str) {
        Some(token) if !token.trim().is_empty() => Ok(token),
        _ => Err(RequestError::unauthorized("a session token is required")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{NaiveDate, Utc};

    fn player(id: &str) -> Player {
        Player {
            world_id: "01JB7Y6Q3M8ZC4R5T9V2K1X0AB".to_owned(),
            id: id.to_owned(),
            name: format!("Player {id}"),
            birth_date: NaiveDate::from_ymd_opt(2000, 1, 1).unwrap(),
            position: "midfielder".to_owned(),
            ability: 60,
            potential: 70,
            created_at: Utc::now(),
        }
    }

    fn entry(player: &Player) -> LineupPlayer {
        LineupPlayer {
            player_id: player.id.clone(),
            player_name: player.name.clone(),
            position: player.position.clone(),
        }
    }

    #[test]
    fn stored_lineup_is_used_when_every_player_is_still_active() {
        let squad: Vec<Player> = (0..12)
            .map(|index| player(&format!("P{index:02}")))
            .collect();
        // Deliberately different from the squad order to prove display order wins.
        let lineup: Vec<LineupPlayer> = (0..11).rev().map(|index| entry(&squad[index])).collect();

        let starters = select_stored_eleven(&lineup, &squad).expect("lineup must validate");
        let ids: Vec<&str> = starters.iter().map(|player| player.id.as_str()).collect();
        let expected: Vec<&str> = (0..11)
            .rev()
            .map(|index| squad[index].id.as_str())
            .collect();
        assert_eq!(ids, expected);
    }

    #[test]
    fn stored_lineup_is_ignored_when_a_player_left() {
        let squad: Vec<Player> = (0..12)
            .map(|index| player(&format!("P{index:02}")))
            .collect();
        let lineup: Vec<LineupPlayer> = (0..11).map(|index| entry(&squad[index])).collect();

        // `P00` no longer has an active contract, so the saved eleven is stale.
        assert!(select_stored_eleven(&lineup, &squad[1..]).is_none());
    }

    #[test]
    fn stored_lineup_is_ignored_when_incomplete_or_duplicated() {
        let squad: Vec<Player> = (0..12)
            .map(|index| player(&format!("P{index:02}")))
            .collect();

        let ten: Vec<LineupPlayer> = (0..10).map(|index| entry(&squad[index])).collect();
        assert!(select_stored_eleven(&ten, &squad).is_none());

        let mut duplicated: Vec<LineupPlayer> = (0..11).map(|index| entry(&squad[index])).collect();
        duplicated[10] = entry(&squad[0]);
        assert!(select_stored_eleven(&duplicated, &squad).is_none());
    }
}
