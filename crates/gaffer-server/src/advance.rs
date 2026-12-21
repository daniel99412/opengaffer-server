//! Playable-world request: `world.advance`.
//!
//! Advances a season by simulating the next matchday (or several). The caller
//! must present a live session token and own the world's host lease, mirroring
//! the write gate used by `session.invite`. Every fixture in the selected
//! rounds is simulated with `gaffer-sim`, its result is persisted and the
//! season standings are rebuilt from every recorded result.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use gaffer_db::{
    BudgetDelta, Club, Database, Fixture, LineupPlayer, NewLedgerEntry, NewMatchResult,
    NewStanding, Player, ledger_entry_id,
};
use gaffer_sim::{MatchInput, PlayerSnapshot, Position, TeamSnapshot, simulate};
use serde_json::{Value, json};

use crate::service::RequestError;

/// Request methods served by this module.
pub const METHODS: &[&str] = &["world.advance", "world.matchday"];

/// Maximum number of matchdays a single request may play.
const MAX_ROUNDS: usize = 100;

/// Players the engine needs per side.
const MIN_SQUAD: usize = 11;

/// First round reserved for knockout (Liguilla) fixtures, which do not count
/// toward the league table. League matchdays use rounds `< 100`.
const KNOCKOUT_ROUND_START: i32 = 100;

/// Base matchday gate per fixture, in cents. Calibrated so one round of gates
/// is in the same order of magnitude as one round of wages: at reputation 60 it
/// contributes 1.5 billion cents before the reputation bonus.
const GATE_BASE_CENTS: i64 = 1_500_000_000;

/// Extra gate per point of the home club's reputation, in cents. At reputation
/// 60 this adds 2.4 billion cents, so the full gate is 3.9 billion cents.
const GATE_PER_REPUTATION_CENTS: i64 = 40_000_000;

/// Share of the gate the away club receives, in percent. It is deliberately a
/// minority so the home club always earns more than its visitor.
const AWAY_GATE_PERCENT: i64 = 35;

/// Home result multipliers, in percent of the gate: win, draw and loss.
const HOME_WIN_PERCENT: i64 = 140;
const HOME_DRAW_PERCENT: i64 = 115;
const HOME_LOSS_PERCENT: i64 = 100;

/// Matchday count assumed when a season has no fixtures to derive it from.
const FALLBACK_ROUNDS: i64 = 38;

/// Returns whether `name` is a playable-world request method.
pub fn is_method(name: &str) -> bool {
    METHODS.contains(&name)
}

/// Answers a playable-world request.
pub async fn handle(db: &Database, name: &str, args: &Value) -> Result<Value, RequestError> {
    match name {
        "world.advance" => world_advance(db, args).await,
        "world.matchday" => world_matchday(db, args).await,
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

    // A matchday in progress owns the round until its live matches finish and
    // the round is closed; advancing now would skip the matchday lifecycle.
    if let Some(matchday) = db.load_matchday(world_id).await? {
        return Err(RequestError::conflict(
            "matchday in progress: finish the live matches first",
            json!({ "season_id": matchday.season_id, "round": matchday.round }),
        ));
    }

    // An interactive match lives in `world.live_matches` until it reaches 90'.
    // Advancing now would simulate that fixture one-shot and orphan the live
    // state, so require the manager to finish (or keep playing) it first.
    let live_fixtures: Vec<String> = db
        .list_live_matches(world_id)
        .await?
        .into_iter()
        .map(|live| live.fixture_id)
        .collect();
    if !live_fixtures.is_empty() {
        return Err(RequestError::Conflict {
            message: "finish the live match before advancing the round".to_owned(),
            details: json!({ "fixture_ids": live_fixtures }),
        });
    }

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
    let clubs = load_clubs(db, world_id).await?;

    let mut results = Vec::with_capacity(selected.len());

    for (round, fixtures) in group_by_round(selected) {
        // Snapshots are rebuilt per round so bans earned in round N are
        // already visible when round N+1 picks its eleven.
        let round_results =
            simulate_round_fixtures(db, world_id, season_id, season.seed, &clubs, &fixtures)
                .await?;
        results.extend(round_results);

        // The round is complete now, so settle its discipline and injuries from
        // the stored reports.
        settle_round_discipline_and_injuries(db, world_id, season_id, round).await?;
    }

    let standings = recompute_standings(db, world_id, season_id, &clubs).await?;

    // Settle the money over every result stored for the selected rounds, not
    // just the fixtures simulated in this call. That keeps an interactive
    // result finished through `match.resume` inside the normal round finances.
    let outcomes = round_outcomes(db, world_id, season_id, &played_rounds).await?;
    apply_round_finances(db, world_id, season_id, &clubs, &outcomes).await?;

    for round in &played_rounds {
        emit_round_played_event(db, world_id, *round, &results).await;
    }

    Ok(json!({
        "world_id": world_id,
        "season_id": season_id,
        "rounds": played_rounds,
        "results": results,
        "standings": standings,
    }))
}

async fn world_matchday(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_str(args, "world_id")?;
    let season_id = required_str(args, "season_id")?;
    let (session, _account) = crate::session::authenticate(db, required_token(args)?).await?;

    crate::market::ensure_world(db, world_id).await?;

    let season = db
        .load_season(world_id, season_id)
        .await?
        .ok_or_else(|| RequestError::not_found(format!("season not found: {season_id}")))?;

    // Only the current host lease owner may open a matchday.
    crate::session::ensure_host_lease(db, world_id, &session.id).await?;

    if let Some(matchday) = db.load_matchday(world_id).await? {
        return Err(RequestError::conflict(
            "matchday already in progress",
            json!({ "season_id": matchday.season_id, "round": matchday.round }),
        ));
    }

    let live: Vec<String> = db
        .list_live_matches(world_id)
        .await?
        .into_iter()
        .map(|live| live.fixture_id)
        .collect();
    if !live.is_empty() {
        return Err(RequestError::conflict(
            "finish the live match before starting a matchday",
            json!({ "fixture_ids": live }),
        ));
    }

    let unplayed = db.list_unplayed_fixtures(world_id, season_id).await?;
    if unplayed.is_empty() {
        return Err(RequestError::season_complete(format!(
            "season has no unplayed fixtures: {season_id}"
        )));
    }

    let season_fixtures = db.list_fixtures(world_id, season_id).await?;
    let has_league_rounds = season_fixtures
        .iter()
        .any(|fixture| fixture.round < KNOCKOUT_ROUND_START);
    let candidates: Vec<Fixture> = if has_league_rounds {
        unplayed
            .into_iter()
            .filter(|fixture| fixture.round < KNOCKOUT_ROUND_START)
            .collect()
    } else {
        unplayed
    };
    if candidates.is_empty() {
        return Err(RequestError::season_complete(format!(
            "season has no unplayed league fixtures: {season_id}"
        )));
    }

    let round = candidates
        .iter()
        .map(|fixture| fixture.round)
        .min()
        .ok_or_else(|| RequestError::Internal("no matchday round available".to_owned()))?;
    let round_unplayed: Vec<Fixture> = candidates
        .into_iter()
        .filter(|fixture| fixture.round == round)
        .collect();

    let human = human_clubs(db, world_id).await?;
    let human_fixtures: Vec<Fixture> = round_unplayed
        .iter()
        .filter(|fixture| {
            human.contains(&fixture.home_club_id) || human.contains(&fixture.away_club_id)
        })
        .cloned()
        .collect();
    let clubs = load_clubs(db, world_id).await?;

    // No human club plays this round: behave exactly like one `world.advance`.
    if human_fixtures.is_empty() {
        let results = simulate_round_fixtures(
            db,
            world_id,
            season_id,
            season.seed,
            &clubs,
            &round_unplayed,
        )
        .await?;
        settle_round_discipline_and_injuries(db, world_id, season_id, round).await?;
        let standings = recompute_standings(db, world_id, season_id, &clubs).await?;
        settle_round_finances(db, world_id, season_id, round, &clubs).await?;
        emit_round_played_event(db, world_id, round, &results).await;

        return Ok(json!({
            "world_id": world_id,
            "season_id": season_id,
            "status": "completed",
            "round": round,
            "results": results,
            "standings": standings,
        }));
    }

    // Open the matchday row first so concurrent calls conflict before any live
    // match is created.
    db.create_matchday(world_id, season_id, round)
        .await
        .map_err(|error| match error {
            gaffer_db::DbError::Conflict { .. } => RequestError::conflict(
                "matchday already in progress",
                json!({ "season_id": season_id, "round": round }),
            ),
            other => other.into(),
        })?;

    let mut live_fixtures = Vec::with_capacity(human_fixtures.len());
    let mut live_fixture_ids: Vec<String> = Vec::with_capacity(human_fixtures.len());
    for fixture in &human_fixtures {
        match crate::live::start_live_match(db, world_id, fixture, season.seed).await {
            Ok(state) => {
                let (home_name, away_name) = state.club_names();
                live_fixture_ids.push(fixture.id.clone());
                live_fixtures.push(json!({
                    "fixture_id": &fixture.id,
                    "home_club_id": &fixture.home_club_id,
                    "home_club_name": home_name,
                    "away_club_id": &fixture.away_club_id,
                    "away_club_name": away_name,
                }));
            }
            Err(error) => {
                // Roll back the partial matchday so the world is not stuck.
                for id in &live_fixture_ids {
                    let _ = db.delete_live_match(world_id, id).await;
                }
                let _ = db.delete_matchday(world_id).await;
                return Err(error);
            }
        }
    }

    crate::events::emit(
        db,
        world_id,
        "matchday.started",
        json!({
            "season_id": season_id,
            "round": round,
            "live_fixture_ids": &live_fixture_ids,
        }),
    )
    .await;
    for fixture in &human_fixtures {
        crate::events::emit(
            db,
            world_id,
            "match.started",
            json!({
                "fixture_id": &fixture.id,
                "minute": 0,
                "home_goals": 0,
                "away_goals": 0,
                "round": fixture.round,
            }),
        )
        .await;
    }

    Ok(json!({
        "world_id": world_id,
        "season_id": season_id,
        "status": "matchday",
        "round": round,
        "live_fixtures": live_fixtures,
    }))
}

/// Closes the active matchday once its last live match has finished.
///
/// Simulates the round's remaining unplayed fixtures (AI fixtures and any human
/// fixture whose result is still missing), settles discipline, injuries and
/// finances, rebuilds standings, deletes the matchday row and emits
/// `round.played` and `matchday.finished`. Returns `true` when a matchday was
/// closed, `false` when there was no active matchday or another live match is
/// still open.
pub(crate) async fn close_matchday_if_ready(
    db: &Database,
    world_id: &str,
) -> Result<bool, RequestError> {
    let Some(matchday) = db.load_matchday(world_id).await? else {
        return Ok(false);
    };
    if !db.list_live_matches(world_id).await?.is_empty() {
        return Ok(false);
    }

    let clubs = load_clubs(db, world_id).await?;
    let season = db
        .load_season(world_id, &matchday.season_id)
        .await?
        .ok_or_else(|| {
            RequestError::not_found(format!("season not found: {}", matchday.season_id))
        })?;

    let unplayed: Vec<Fixture> = db
        .list_unplayed_fixtures(world_id, &matchday.season_id)
        .await?
        .into_iter()
        .filter(|fixture| fixture.round == matchday.round)
        .collect();
    simulate_round_fixtures(
        db,
        world_id,
        &matchday.season_id,
        season.seed,
        &clubs,
        &unplayed,
    )
    .await?;

    settle_round_discipline_and_injuries(db, world_id, &matchday.season_id, matchday.round).await?;
    let _standings = recompute_standings(db, world_id, &matchday.season_id, &clubs).await?;
    settle_round_finances(db, world_id, &matchday.season_id, matchday.round, &clubs).await?;

    let live_fixture_ids =
        human_fixture_ids(db, world_id, &matchday.season_id, matchday.round).await?;
    db.delete_matchday(world_id).await?;

    let round_results =
        stored_round_results(db, world_id, &matchday.season_id, matchday.round).await?;
    crate::events::emit(
        db,
        world_id,
        "round.played",
        json!({ "round": matchday.round, "results": round_results }),
    )
    .await;
    crate::events::emit(
        db,
        world_id,
        "matchday.finished",
        json!({
            "season_id": &matchday.season_id,
            "round": matchday.round,
            "live_fixture_ids": live_fixture_ids,
        }),
    )
    .await;

    Ok(true)
}

/// Loads a world's clubs keyed by id.
async fn load_clubs(db: &Database, world_id: &str) -> Result<HashMap<String, Club>, RequestError> {
    Ok(db
        .list_clubs(world_id)
        .await?
        .into_iter()
        .map(|club| (club.id.clone(), club))
        .collect())
}

/// Clubs with a human seat (`status = 'human'` with a manager account or a
/// legacy manager session).
async fn human_clubs(db: &Database, world_id: &str) -> Result<HashSet<String>, RequestError> {
    Ok(db
        .list_seats(world_id)
        .await?
        .into_iter()
        .filter(|seat| {
            seat.status == "human"
                && (seat.manager_account_id.is_some() || seat.manager_session_id.is_some())
        })
        .map(|seat| seat.club_id)
        .collect())
}

/// Fixture ids of a round that involve at least one human-managed club.
async fn human_fixture_ids(
    db: &Database,
    world_id: &str,
    season_id: &str,
    round: i32,
) -> Result<Vec<String>, RequestError> {
    let human = human_clubs(db, world_id).await?;
    let mut ids = Vec::new();
    for fixture in db.list_fixtures(world_id, season_id).await? {
        if fixture.round == round
            && (human.contains(&fixture.home_club_id) || human.contains(&fixture.away_club_id))
        {
            ids.push(fixture.id);
        }
    }
    Ok(ids)
}

/// Stored results of a round shaped for the `round.played` event payload.
async fn stored_round_results(
    db: &Database,
    world_id: &str,
    season_id: &str,
    round: i32,
) -> Result<Vec<Value>, RequestError> {
    let results = db.list_season_results(world_id, season_id).await?;
    Ok(results
        .into_iter()
        .filter(|result| result.round == round)
        .map(|result| {
            json!({
                "fixture_id": result.fixture_id,
                "home_club_id": result.home_club_id,
                "away_club_id": result.away_club_id,
                "home_goals": result.home_goals,
                "away_goals": result.away_goals,
            })
        })
        .collect())
}

/// Simulates every fixture in `fixtures`, persists its result and returns the
/// result entries in the same shape `world.advance` reports.
async fn simulate_round_fixtures(
    db: &Database,
    world_id: &str,
    season_id: &str,
    season_seed: i64,
    clubs: &HashMap<String, Club>,
    fixtures: &[Fixture],
) -> Result<Vec<Value>, RequestError> {
    // Snapshots are rebuilt per call so bans earned in round N are already
    // visible when round N+1 picks its eleven.
    let mut snapshots: HashMap<String, TeamSnapshot> = HashMap::new();
    for fixture in fixtures {
        for club_id in [&fixture.home_club_id, &fixture.away_club_id] {
            if snapshots.contains_key(club_id) {
                continue;
            }
            let club = clubs.get(club_id).ok_or_else(|| {
                RequestError::Internal(format!("club not found in world {world_id}: {club_id}"))
            })?;
            let snapshot = build_team_snapshot(db, world_id, season_id, club).await?;
            snapshots.insert(club_id.clone(), snapshot);
        }
    }

    let mut results = Vec::with_capacity(fixtures.len());
    for fixture in fixtures {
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

        let seed = match_seed(world_id, season_id, season_seed, fixture);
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

    Ok(results)
}

/// Settles a round's discipline and injuries from its stored match reports.
///
/// Every club that appears in a fixture of the round counts as having played,
/// even if its fixture was finished interactively before the round closed.
async fn settle_round_discipline_and_injuries(
    db: &Database,
    world_id: &str,
    season_id: &str,
    round: i32,
) -> Result<(), RequestError> {
    let mut playing: BTreeSet<String> = BTreeSet::new();
    for fixture in db.list_fixtures(world_id, season_id).await? {
        if fixture.round == round {
            playing.insert(fixture.home_club_id);
            playing.insert(fixture.away_club_id);
        }
    }
    let playing_clubs: Vec<String> = playing.into_iter().collect();

    let tallies = db.round_card_tallies(world_id, season_id, round).await?;
    db.apply_round_discipline(world_id, season_id, &playing_clubs, &tallies)
        .await?;

    // Injuries settle from the same stored reports. Old injuries tick down for
    // the clubs that played, then this round's new injuries are added, so a
    // knock in round N applies from round N+1.
    db.apply_round_injuries(world_id, season_id, &playing_clubs, round)
        .await?;
    Ok(())
}

/// Applies a single round's finances from every result stored for that round.
async fn settle_round_finances(
    db: &Database,
    world_id: &str,
    season_id: &str,
    round: i32,
    clubs: &HashMap<String, Club>,
) -> Result<(), RequestError> {
    let outcomes = round_outcomes(db, world_id, season_id, &[round]).await?;
    apply_round_finances(db, world_id, season_id, clubs, &outcomes).await
}

/// Emits the `round.played` event for a round from its result entries.
async fn emit_round_played_event(db: &Database, world_id: &str, round: i32, results: &[Value]) {
    // Keep the event payload small enough for pg_notify's 8000-byte limit:
    // the goal line is enough to render a scoreboard.
    let round_results: Vec<Value> = results
        .iter()
        .filter(|result| result.get("round").and_then(Value::as_i64) == Some(i64::from(round)))
        .map(|result| {
            json!({
                "fixture_id": result.get("fixture_id"),
                "home_club_id": result.get("home_club_id"),
                "away_club_id": result.get("away_club_id"),
                "home_goals": result.get("home_goals"),
                "away_goals": result.get("away_goals"),
            })
        })
        .collect();

    crate::events::emit(
        db,
        world_id,
        "round.played",
        json!({ "round": round, "results": round_results }),
    )
    .await;
}

/// Groups a schedule-ordered fixture list into consecutive matchdays.
fn group_by_round(selected: Vec<Fixture>) -> Vec<(i32, Vec<Fixture>)> {
    let mut grouped: Vec<(i32, Vec<Fixture>)> = Vec::new();
    for fixture in selected {
        match grouped.last_mut() {
            Some((round, fixtures)) if *round == fixture.round => fixtures.push(fixture),
            _ => grouped.push((fixture.round, vec![fixture])),
        }
    }
    grouped
}

/// One played fixture, kept after the result is written so the round's money
/// can be settled from the same data.
#[derive(Debug, Clone)]
struct MatchOutcome {
    fixture_id: String,
    round: i32,
    home_club_id: String,
    away_club_id: String,
    home_goals: i64,
    away_goals: i64,
}

/// Collects every stored result belonging to `rounds` so the round can be
/// settled from persisted data.
///
/// This includes results finished interactively before `world.advance` ran:
/// they were never financed at resume time, and the round they belong to is
/// being settled exactly once here.
async fn round_outcomes(
    db: &Database,
    world_id: &str,
    season_id: &str,
    rounds: &[i32],
) -> Result<Vec<MatchOutcome>, RequestError> {
    let results = db.list_season_results(world_id, season_id).await?;

    Ok(results
        .into_iter()
        .filter(|result| rounds.contains(&result.round))
        .map(|result| MatchOutcome {
            fixture_id: result.fixture_id,
            round: result.round,
            home_club_id: result.home_club_id,
            away_club_id: result.away_club_id,
            home_goals: i64::from(result.home_goals),
            away_goals: i64::from(result.away_goals),
        })
        .collect())
}

/// Writes a round's matchday income and wage expense to the ledger and applies
/// the net to every playing club's transfer budget.
///
/// Money model (all amounts in cents):
///
/// * **Matchday.** Every fixture pays a gate derived from the home club's
///   reputation: `gate = GATE_BASE_CENTS + reputation * GATE_PER_REPUTATION_CENTS`.
///   The home club earns `gate * home_result_percent / 100`, where a win pays
///   140%, a draw 115% and a loss 100%. The away club earns a flat
///   `gate * 35 / 100`, so the host always out-earns its visitor. One gate row is
///   written per club per fixture.
/// * **Wages.** Every club that played a round pays
///   `annual_wage_total / round_count` for that round, where
///   `annual_wage_total` is the sum of its active contracts' `wage_cents` and
///   `round_count` is the number of distinct league rounds in the season (or 38
///   when the season has no fixtures). One row is written per club per round.
///
/// The net (income minus wages) is applied to `budget_cents`, which is allowed
/// to go negative. Ledger rows and budget deltas land in one transaction, and
/// the entry ids derive from world/fixture/club/kind/content so replays are
/// stable and never depend on the wall clock.
async fn apply_round_finances(
    db: &Database,
    world_id: &str,
    season_id: &str,
    clubs: &HashMap<String, Club>,
    outcomes: &[MatchOutcome],
) -> Result<(), RequestError> {
    if outcomes.is_empty() {
        return Ok(());
    }

    let round_count = match db.season_round_count(world_id, season_id).await? {
        0 => FALLBACK_ROUNDS,
        rounds => rounds,
    };

    let mut entries = Vec::new();
    let mut net: BTreeMap<String, i64> = BTreeMap::new();
    let mut played: BTreeMap<i32, BTreeSet<String>> = BTreeMap::new();

    for outcome in outcomes {
        let home_name = clubs
            .get(&outcome.home_club_id)
            .map_or(outcome.home_club_id.as_str(), |club| club.name.as_str());
        let away_name = clubs
            .get(&outcome.away_club_id)
            .map_or(outcome.away_club_id.as_str(), |club| club.name.as_str());
        let home_reputation = i64::from(
            clubs
                .get(&outcome.home_club_id)
                .map_or(0, |club| club.reputation),
        );

        let gate = GATE_BASE_CENTS
            .saturating_add(home_reputation.saturating_mul(GATE_PER_REPUTATION_CENTS));
        let home_percent = match outcome.home_goals.cmp(&outcome.away_goals) {
            std::cmp::Ordering::Greater => HOME_WIN_PERCENT,
            std::cmp::Ordering::Equal => HOME_DRAW_PERCENT,
            std::cmp::Ordering::Less => HOME_LOSS_PERCENT,
        };
        let home_income = gate.saturating_mul(home_percent) / 100;
        let away_income = gate.saturating_mul(AWAY_GATE_PERCENT) / 100;

        entries.push(NewLedgerEntry {
            id: ledger_entry_id(&format!(
                "matchday|{world_id}|{season_id}|{}|{}|{home_income}",
                outcome.fixture_id, outcome.home_club_id
            )),
            club_id: outcome.home_club_id.clone(),
            season_id: season_id.to_owned(),
            entry_kind: "matchday".to_owned(),
            amount_cents: home_income,
            fixture_id: Some(outcome.fixture_id.clone()),
            description: format!(
                "Matchday gate (round {}): {} vs {}",
                outcome.round, home_name, away_name
            ),
        });
        entries.push(NewLedgerEntry {
            id: ledger_entry_id(&format!(
                "matchday|{world_id}|{season_id}|{}|{}|{away_income}",
                outcome.fixture_id, outcome.away_club_id
            )),
            club_id: outcome.away_club_id.clone(),
            season_id: season_id.to_owned(),
            entry_kind: "matchday".to_owned(),
            amount_cents: away_income,
            fixture_id: Some(outcome.fixture_id.clone()),
            description: format!("Away gate (round {}): at {}", outcome.round, home_name),
        });

        add_net(&mut net, &outcome.home_club_id, home_income);
        add_net(&mut net, &outcome.away_club_id, away_income);

        played
            .entry(outcome.round)
            .or_default()
            .insert(outcome.home_club_id.clone());
        played
            .entry(outcome.round)
            .or_default()
            .insert(outcome.away_club_id.clone());
    }

    let mut annual_wages: HashMap<String, i64> = HashMap::new();
    for (round, club_ids) in &played {
        for club_id in club_ids {
            let annual = match annual_wages.get(club_id.as_str()) {
                Some(annual) => *annual,
                None => {
                    let annual = db.annual_wage_total(world_id, club_id).await?;
                    annual_wages.insert(club_id.clone(), annual);
                    annual
                }
            };
            let expense = annual / round_count;

            entries.push(NewLedgerEntry {
                id: ledger_entry_id(&format!(
                    "wages|{world_id}|{season_id}|{round}|{club_id}|{expense}"
                )),
                club_id: club_id.clone(),
                season_id: season_id.to_owned(),
                entry_kind: "wages".to_owned(),
                amount_cents: -expense,
                fixture_id: None,
                description: format!("Wages (round {round})"),
            });

            add_net(&mut net, club_id, -expense);
        }
    }

    let deltas: Vec<BudgetDelta> = net
        .into_iter()
        .map(|(club_id, amount_cents)| BudgetDelta {
            club_id,
            amount_cents,
        })
        .collect();

    db.apply_ledger_and_budgets(world_id, &entries, &deltas)
        .await?;

    Ok(())
}

/// Adds `amount` to a club's running net, saturating instead of wrapping.
fn add_net(net: &mut BTreeMap<String, i64>, club_id: &str, amount: i64) {
    let total = net.entry(club_id.to_owned()).or_default();
    *total = total.saturating_add(amount);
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
/// contracts at the club and every one of them is available, exactly those
/// starters are fielded. A saved eleven that names an injured, suspended or
/// banned player is stale and the full squad is used instead. Otherwise the
/// full squad is passed to the engine, which picks the best eleven.
///
/// Players with a ban are always left out. Injured or suspended players are
/// left out first too; if that drops the squad below a legal eleven, the best
/// available injured/suspended players are called up anyway so the engine
/// always receives a valid side (matching the demo). Bans are never filled
/// back in: a suspended player cannot play.
pub async fn build_team_snapshot(
    db: &Database,
    world_id: &str,
    season_id: &str,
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

    let injured: HashSet<String> = db
        .list_unavailable_players(world_id, &club.id)
        .await?
        .into_iter()
        .map(|entry| entry.player_id)
        .collect();
    let banned: HashSet<String> = db
        .list_player_bans(world_id, season_id, &club.id)
        .await?
        .into_iter()
        .map(|entry| entry.player_id)
        .collect();
    let unavailable: HashSet<String> = injured.union(&banned).cloned().collect();

    let starters = db
        .load_club_tactics(world_id, &club.id)
        .await?
        .and_then(|tactics| select_stored_eleven(&tactics.lineup, &players, &unavailable));
    if let Some(starters) = starters {
        return Ok(TeamSnapshot {
            id: club.id.clone(),
            name: club.name.clone(),
            players: starters.into_iter().map(snapshot_player).collect(),
        });
    }

    let mut chosen: Vec<&Player> = players
        .iter()
        .filter(|player| !unavailable.contains(&player.id))
        .collect();

    if chosen.len() < MIN_SQUAD {
        let mut forced: Vec<&Player> = players
            .iter()
            .filter(|player| injured.contains(&player.id) && !banned.contains(&player.id))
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

    if chosen.len() < MIN_SQUAD {
        return Err(RequestError::Internal(format!(
            "club {} has {} players available after bans; at least {MIN_SQUAD} are required",
            club.id,
            chosen.len()
        )));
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
/// left, retired or lost the contract simply disappears from the map. When any
/// starter is in `unavailable` (injured, suspended or banned) the saved eleven
/// is stale and `None` is returned so the caller falls back to the squad.
pub fn select_stored_eleven<'a>(
    lineup: &[LineupPlayer],
    players: &'a [Player],
    unavailable: &HashSet<String>,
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
        if !seen.insert(entry.player_id.as_str()) || unavailable.contains(&entry.player_id) {
            return None;
        }
        starters.push(*active.get(entry.player_id.as_str())?);
    }

    Some(starters)
}

/// Maps a stored player row to the engine snapshot shape.
pub(crate) fn snapshot_player(player: &Player) -> PlayerSnapshot {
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
pub(crate) fn position(value: &str) -> Position {
    match value {
        "goalkeeper" => Position::Goalkeeper,
        "defender" => Position::Defender,
        "forward" => Position::Forward,
        _ => Position::Midfielder,
    }
}

/// Derives a deterministic match seed from the world, season, round and
/// fixture ids plus the season seed.
pub(crate) fn match_seed(
    world_id: &str,
    season_id: &str,
    season_seed: i64,
    fixture: &Fixture,
) -> u64 {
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

    fn unavailable() -> HashSet<String> {
        HashSet::new()
    }

    #[test]
    fn stored_lineup_is_used_when_every_player_is_still_active() {
        let squad: Vec<Player> = (0..12)
            .map(|index| player(&format!("P{index:02}")))
            .collect();
        // Deliberately different from the squad order to prove display order wins.
        let lineup: Vec<LineupPlayer> = (0..11).rev().map(|index| entry(&squad[index])).collect();

        let starters =
            select_stored_eleven(&lineup, &squad, &unavailable()).expect("lineup must validate");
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
        assert!(select_stored_eleven(&lineup, &squad[1..], &unavailable()).is_none());
    }

    #[test]
    fn stored_lineup_is_ignored_when_incomplete_or_duplicated() {
        let squad: Vec<Player> = (0..12)
            .map(|index| player(&format!("P{index:02}")))
            .collect();

        let ten: Vec<LineupPlayer> = (0..10).map(|index| entry(&squad[index])).collect();
        assert!(select_stored_eleven(&ten, &squad, &unavailable()).is_none());

        let mut duplicated: Vec<LineupPlayer> = (0..11).map(|index| entry(&squad[index])).collect();
        duplicated[10] = entry(&squad[0]);
        assert!(select_stored_eleven(&duplicated, &squad, &unavailable()).is_none());
    }

    #[test]
    fn stored_lineup_is_ignored_when_a_starter_is_unavailable() {
        let squad: Vec<Player> = (0..12)
            .map(|index| player(&format!("P{index:02}")))
            .collect();
        let lineup: Vec<LineupPlayer> = (0..11).map(|index| entry(&squad[index])).collect();

        let mut unavailable = HashSet::new();
        unavailable.insert(squad[4].id.clone());

        assert!(select_stored_eleven(&lineup, &squad, &unavailable).is_none());
    }
}
