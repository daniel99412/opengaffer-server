//! World matchday orchestration (`world.matchday`), shared per-side live
//! matches, `match.state` and `match.simulate`, exercised against a real
//! PostgreSQL database.

use chrono::NaiveDate;
use gaffer_core::protocol::{Message, ResponseBody};
use gaffer_db::{Database, NewClub, NewContract, NewFixture, NewPlayer, NewSeason};
use gaffer_server::transport::stdio::handle_line_async;
use serde_json::{Value, json};
use sqlx::PgPool;

const ID: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const WORLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const SEASON: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0E1";
const COMPETITION: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0J1";

/// Clubs per seeded world.
const CLUBS: usize = 8;
/// Players per seeded club: a full XI plus three bench players.
const SQUAD: usize = 14;

const POSITIONS: [&str; SQUAD] = [
    "goalkeeper",
    "defender",
    "defender",
    "defender",
    "defender",
    "midfielder",
    "midfielder",
    "midfielder",
    "midfielder",
    "forward",
    "forward",
    "defender",
    "midfielder",
    "forward",
];

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 1, day).unwrap()
}

/// Builds a kind-prefixed 26-character id.
fn id(prefix: char, n: usize) -> String {
    let mut value = String::with_capacity(26);
    value.push(prefix);
    value.push_str(&format!("{n:0>25}"));
    value
}

fn club_id(index: usize) -> String {
    id('C', index)
}

fn player_id(index: usize) -> String {
    id('P', index)
}

fn contract_id(index: usize) -> String {
    id('K', index)
}

fn fixture_id(index: usize) -> String {
    id('F', index)
}

async fn request(pool: &PgPool, name: &str, args: Value) -> ResponseBody {
    let database = Database::from_pool(pool.clone());
    let line = json!({
        "protocol": 0,
        "id": ID,
        "type": "request",
        "body": { "name": name, "args": args }
    })
    .to_string();

    let envelope = handle_line_async(&line, Some(&database)).await;
    envelope.validate().expect("response must be valid");

    match envelope.message {
        Message::Response { body } => body,
        other => panic!("expected response, got {other:?}"),
    }
}

fn result(body: ResponseBody) -> Value {
    assert!(body.ok, "expected ok response, got {:?}", body.error);
    body.result.expect("ok response must carry a result")
}

fn error_code(body: ResponseBody) -> String {
    assert!(!body.ok, "expected failed response, got {:?}", body.result);
    body.error
        .expect("failed response must carry an error")
        .code
}

async fn login(pool: &PgPool, display_name: &str, password: &str) -> String {
    let body = result(
        request(
            pool,
            "session.create",
            json!({ "display_name": display_name, "password": password }),
        )
        .await,
    );
    body["token"].as_str().expect("token").to_owned()
}

async fn session_id(pool: &PgPool, display_name: &str) -> String {
    sqlx::query_scalar(
        "SELECT s.id FROM control.sessions s
         JOIN control.accounts a ON a.id = s.account_id
         WHERE a.display_name = $1
         ORDER BY s.created_at DESC LIMIT 1",
    )
    .bind(display_name)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn acquire_host(pool: &PgPool, token: &str) {
    result(
        request(
            pool,
            "host.acquire",
            json!({ "world_id": WORLD, "token": token }),
        )
        .await,
    );
}

async fn assign_seat(pool: &PgPool, session: &str, club: usize) {
    sqlx::query(
        "UPDATE world.seats
         SET manager_session_id = $1, status = 'human', claimed_at = now(),
             version = version + 1
         WHERE world_id = $2 AND club_id = $3",
    )
    .bind(session)
    .bind(WORLD)
    .bind(club_id(club))
    .execute(pool)
    .await
    .unwrap();
}

/// Seeds an 8-club world with an active XI plus a three-player bench per club
/// and a single matchday of four fixtures.
async fn seed(pool: &PgPool) {
    let db = Database::from_pool(pool.clone());
    db.create_world_if_missing(WORLD, "Liga MX").await.unwrap();
    db.create_season(
        WORLD,
        &NewSeason {
            id: SEASON.to_owned(),
            competition_id: COMPETITION.to_owned(),
            edition_id: None,
            name: "Apertura 2026".to_owned(),
            status: "scheduled".to_owned(),
            seed: 7,
            starts_on: date(1),
            ends_on: date(31),
        },
    )
    .await
    .unwrap();

    for club in 0..CLUBS {
        let club_id = club_id(club);
        db.insert_club(
            WORLD,
            &NewClub {
                id: club_id.clone(),
                name: format!("Club {club}"),
                short_name: format!("C{club}"),
                budget_cents: 0,
                wage_budget_cents: 0,
                reputation: 50,
            },
        )
        .await
        .unwrap();

        for (slot, role) in POSITIONS.iter().enumerate() {
            let index = club * SQUAD + slot;
            let player_id = player_id(index);
            let ability = if slot < 11 {
                70 + i16::try_from(slot).unwrap()
            } else {
                40 + i16::try_from(slot).unwrap()
            };
            db.insert_player(
                WORLD,
                &NewPlayer {
                    id: player_id.clone(),
                    name: format!("Player {club}-{slot}"),
                    birth_date: date(1),
                    position: (*role).to_owned(),
                    ability,
                    potential: 90,
                },
            )
            .await
            .unwrap();
            db.insert_contract(
                WORLD,
                &NewContract {
                    id: contract_id(index),
                    player_id,
                    club_id: club_id.clone(),
                    wage_cents: 0,
                    years_remaining: 1,
                    signed_on: date(1),
                    expires_on: date(28),
                    active: true,
                },
            )
            .await
            .unwrap();
        }
    }

    for (index, (home, away)) in [(0, 1), (2, 3), (4, 5), (6, 7)].iter().enumerate() {
        db.insert_fixture(
            WORLD,
            &NewFixture {
                id: fixture_id(index),
                season_id: SEASON.to_owned(),
                round: 1,
                leg: 1,
                home_club_id: club_id(*home),
                away_club_id: club_id(*away),
                match_date: date(10),
                status: "scheduled".to_owned(),
            },
        )
        .await
        .unwrap();
    }

    db.ensure_seats_for_world(WORLD).await.unwrap();
}

fn matchday_args(token: &str) -> Value {
    json!({ "world_id": WORLD, "season_id": SEASON, "token": token })
}

fn state_args(token: &str, fixture: usize) -> Value {
    json!({
        "world_id": WORLD,
        "fixture_id": fixture_id(fixture),
        "token": token,
    })
}

fn simulate_args(token: &str, fixture: usize) -> Value {
    json!({
        "world_id": WORLD,
        "fixture_id": fixture_id(fixture),
        "token": token,
    })
}

fn resume_args(token: &str, fixture: usize, extra: Value) -> Value {
    let mut args = json!({
        "world_id": WORLD,
        "fixture_id": fixture_id(fixture),
        "token": token,
    });
    if let (Some(object), Value::Object(extra)) = (args.as_object_mut(), extra) {
        object.extend(extra);
    }
    args
}

async fn live_count(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM world.live_matches WHERE world_id = $1")
        .bind(WORLD)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn result_count(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM world.match_results WHERE world_id = $1")
        .bind(WORLD)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn matchday_count(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM world.matchdays WHERE world_id = $1")
        .bind(WORLD)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn standings_count(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM world.standings WHERE world_id = $1")
        .bind(WORLD)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn play_to_finish(pool: &PgPool, token: &str, fixture: usize) -> Value {
    let mut last = Value::Null;
    for _ in 0..8 {
        let body = result(
            request(
                pool,
                "match.resume",
                resume_args(
                    token,
                    fixture,
                    json!({ "minutes": 15, "pause_on_events": false }),
                ),
            )
            .await,
        );
        if body["status"] == "finished" {
            return body;
        }
        last = body;
    }
    panic!("match did not finish in time; last response: {last}");
}

fn event_names(events: &[Value]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| event["name"].as_str().map(str::to_owned))
        .collect()
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn matchday_with_a_human_fixture_opens_only_human_live_matches(pool: PgPool) {
    seed(&pool).await;
    let host = login(&pool, "Host", "caballo-verde-1").await;
    login(&pool, "Manager", "caballo-verde-1").await;
    acquire_host(&pool, &host).await;
    let manager_session = session_id(&pool, "Manager").await;
    assign_seat(&pool, &manager_session, 0).await;

    let body = result(request(&pool, "world.matchday", matchday_args(&host)).await);
    assert_eq!(body["status"], "matchday");
    assert_eq!(body["world_id"], WORLD);
    assert_eq!(body["season_id"], SEASON);
    assert_eq!(body["round"], 1);

    let live_fixtures = body["live_fixtures"].as_array().expect("live fixtures");
    assert_eq!(live_fixtures.len(), 1);
    assert_eq!(live_fixtures[0]["fixture_id"], fixture_id(0));
    assert_eq!(live_fixtures[0]["home_club_id"], club_id(0));
    assert_eq!(live_fixtures[0]["home_club_name"], "Club 0");
    assert_eq!(live_fixtures[0]["away_club_id"], club_id(1));
    assert_eq!(live_fixtures[0]["away_club_name"], "Club 1");

    assert_eq!(matchday_count(&pool).await, 1);
    assert_eq!(live_count(&pool).await, 1);
    assert_eq!(result_count(&pool).await, 0);
    assert_eq!(standings_count(&pool).await, 0);

    // The three AI-only fixtures are still unplayed and have no live row.
    let ai_fixtures_live: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM world.live_matches
         WHERE world_id = $1 AND fixture_id <> $2",
    )
    .bind(WORLD)
    .bind(fixture_id(0))
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(ai_fixtures_live, 0);

    // Starting another matchday or advancing the world is rejected while the
    // matchday is open.
    assert_eq!(
        error_code(request(&pool, "world.matchday", matchday_args(&host)).await),
        "conflict"
    );
    let advance = request(
        &pool,
        "world.advance",
        json!({ "world_id": WORLD, "season_id": SEASON, "token": host }),
    )
    .await;
    assert_eq!(error_code(advance), "conflict");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn finishing_the_live_match_closes_the_matchday(pool: PgPool) {
    seed(&pool).await;
    let host = login(&pool, "Host", "caballo-verde-1").await;
    let manager = login(&pool, "Manager", "caballo-verde-1").await;
    acquire_host(&pool, &host).await;
    let manager_session = session_id(&pool, "Manager").await;
    assign_seat(&pool, &manager_session, 0).await;

    result(request(&pool, "world.matchday", matchday_args(&host)).await);

    // While the matchday is open, an AI fixture is still scheduled.
    let scheduled = result(request(&pool, "match.state", state_args(&host, 1)).await);
    assert_eq!(scheduled["status"], "scheduled");
    assert_eq!(scheduled["fixture_id"], fixture_id(1));

    let finished = play_to_finish(&pool, &manager, 0).await;
    assert_eq!(finished["status"], "finished");
    assert_eq!(finished["minute"], 90);
    assert_eq!(finished["matchday_finished"], true);

    let home_goals = finished["home_goals"].as_i64().unwrap();
    let away_goals = finished["away_goals"].as_i64().unwrap();

    // Every fixture of the round now has a result, including the AI fixtures.
    assert_eq!(live_count(&pool).await, 0);
    assert_eq!(result_count(&pool).await, 4);
    assert_eq!(matchday_count(&pool).await, 0);

    let ai_results: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM world.match_results
         WHERE world_id = $1 AND fixture_id <> $2",
    )
    .bind(WORLD)
    .bind(fixture_id(0))
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(ai_results, 3);

    // Standings were rebuilt from both the interactive and the AI results.
    assert_eq!(standings_count(&pool).await, CLUBS as i64);
    let home_row: (i32, i32, i32) = sqlx::query_as(
        "SELECT played, goals_for, goals_against FROM world.standings
         WHERE world_id = $1 AND season_id = $2 AND club_id = $3",
    )
    .bind(WORLD)
    .bind(SEASON)
    .bind(club_id(0))
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(home_row.0, 1);
    assert_eq!(i64::from(home_row.1), home_goals);
    assert_eq!(i64::from(home_row.2), away_goals);

    let played_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM world.standings
         WHERE world_id = $1 AND season_id = $2 AND played = 1",
    )
    .bind(WORLD)
    .bind(SEASON)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(played_rows, CLUBS as i64);

    // Finances were settled for every club that played the round.
    for club in 0..CLUBS {
        let matchday_entries: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM world.club_ledger
             WHERE world_id = $1 AND club_id = $2 AND entry_kind = 'matchday'",
        )
        .bind(WORLD)
        .bind(club_id(club))
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(matchday_entries, 1, "club {club} matchday ledger row");
        let wage_entries: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM world.club_ledger
             WHERE world_id = $1 AND club_id = $2 AND entry_kind = 'wages'",
        )
        .bind(WORLD)
        .bind(club_id(club))
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(wage_entries, 1, "club {club} wages ledger row");
    }

    // Discipline tallies match the carded players across the stored reports.
    let carded: i64 = sqlx::query_scalar(
        "SELECT count(DISTINCT card ->> 'player_id')
         FROM world.match_results result,
              jsonb_array_elements(result.report_json -> 'cards') card
         WHERE result.world_id = $1",
    )
    .bind(WORLD)
    .fetch_one(&pool)
    .await
    .unwrap();
    let totals: i64 =
        sqlx::query_scalar("SELECT count(*) FROM world.player_card_totals WHERE world_id = $1")
            .bind(WORLD)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(totals, carded);

    // match.state reports the finished interactive result and the AI result
    // simulated when the matchday closed.
    let state = result(request(&pool, "match.state", state_args(&manager, 0)).await);
    assert_eq!(state["status"], "finished");
    assert_eq!(state["home_goals"], home_goals);
    assert_eq!(state["away_goals"], away_goals);
    assert!(state["report"].is_object());

    let ai_state = result(request(&pool, "match.state", state_args(&host, 1)).await);
    assert_eq!(ai_state["status"], "finished");
    assert_eq!(ai_state["fixture_id"], fixture_id(1));
    assert!(ai_state["report"].is_object());
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn matchday_on_an_all_ai_round_completes_like_advance(pool: PgPool) {
    seed(&pool).await;
    let host = login(&pool, "Host", "caballo-verde-1").await;
    acquire_host(&pool, &host).await;

    let body = result(request(&pool, "world.matchday", matchday_args(&host)).await);
    assert_eq!(body["status"], "completed");
    assert_eq!(body["round"], 1);
    assert_eq!(body["results"].as_array().unwrap().len(), 4);
    assert_eq!(body["standings"].as_array().unwrap().len(), CLUBS);

    assert_eq!(matchday_count(&pool).await, 0);
    assert_eq!(live_count(&pool).await, 0);
    assert_eq!(result_count(&pool).await, 4);
    assert_eq!(standings_count(&pool).await, CLUBS as i64);

    let events = result(request(&pool, "world.events", json!({ "world_id": WORLD })).await);
    let events = events["events"].as_array().expect("events array");
    let names = event_names(events);
    assert!(names.contains(&"round.played".to_owned()));
    let round_played = events
        .iter()
        .find(|event| event["name"] == "round.played")
        .unwrap();
    assert_eq!(round_played["data"]["round"], 1);
    assert_eq!(round_played["data"]["results"].as_array().unwrap().len(), 4);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn two_managers_share_a_fixture_and_only_control_their_own_side(pool: PgPool) {
    seed(&pool).await;
    let host = login(&pool, "Host", "caballo-verde-1").await;
    let home_token = login(&pool, "HomeMgr", "caballo-verde-1").await;
    let away_token = login(&pool, "AwayMgr", "caballo-verde-1").await;
    acquire_host(&pool, &host).await;
    let home_session = session_id(&pool, "HomeMgr").await;
    let away_session = session_id(&pool, "AwayMgr").await;
    assign_seat(&pool, &home_session, 0).await;
    assign_seat(&pool, &away_session, 1).await;

    result(request(&pool, "world.matchday", matchday_args(&host)).await);

    // A pure host cannot adjust either side while both clubs are human-managed.
    assert_eq!(
        error_code(
            request(
                &pool,
                "match.resume",
                resume_args(&host, 0, json!({ "formation": "4-3-3" })),
            )
            .await,
        ),
        "not_your_club"
    );

    // The host may still advance the clock with no changes.
    let host_clock = result(
        request(
            &pool,
            "match.resume",
            resume_args(&host, 0, json!({ "minutes": 5, "pause_on_events": false })),
        )
        .await,
    );
    assert_eq!(host_clock["status"], "in_play");
    assert_eq!(host_clock["minute"], 5);

    // Home manager sees its own side as controlled and can adjust only it.
    let home_state = result(request(&pool, "match.state", state_args(&home_token, 0)).await);
    assert_eq!(home_state["controlled_side"], "home");
    assert_eq!(home_state["controlled_club_id"], club_id(0));
    assert_eq!(home_state["home_formation"], "4-4-2");
    assert_eq!(home_state["away_formation"], "4-4-2");
    assert_eq!(home_state["home_mentality"], "balanced");
    assert_eq!(home_state["away_mentality"], "balanced");

    let home_xi: Vec<String> = home_state["home_lineup"]
        .as_array()
        .unwrap()
        .iter()
        .map(|player| player["player_id"].as_str().unwrap().to_owned())
        .collect();
    let home_bench: Vec<String> = home_state["bench"]
        .as_array()
        .unwrap()
        .iter()
        .map(|player| player["player_id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(home_bench.len(), 3);

    let home_out = home_xi[0].clone();
    let home_in = home_bench[0].clone();
    let home_change = result(
        request(
            &pool,
            "match.resume",
            resume_args(
                &home_token,
                0,
                json!({
                    "minutes": 5,
                    "pause_on_events": false,
                    "expected_minute": 5,
                    "formation": "4-3-3",
                    "mentality": "attacking",
                    "substitutions": [{ "out_player_id": home_out, "in_player_id": home_in }],
                }),
            ),
        )
        .await,
    );
    assert_eq!(home_change["status"], "in_play");
    assert_eq!(home_change["minute"], 10);
    assert_eq!(home_change["controlled_side"], "home");
    assert_eq!(home_change["controlled_club_id"], club_id(0));
    assert_eq!(home_change["formation"], "4-3-3");
    assert_eq!(home_change["mentality"], "attacking");
    assert_eq!(home_change["home_formation"], "4-3-3");
    assert_eq!(home_change["away_formation"], "4-4-2");
    assert_eq!(home_change["home_mentality"], "attacking");
    assert_eq!(home_change["away_mentality"], "balanced");
    assert_eq!(home_change["subs_used"], 1);
    assert_eq!(home_change["subs_left"], 2);
    let home_lineup_after: Vec<&str> = home_change["home_lineup"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|player| player["player_id"].as_str())
        .collect();
    assert!(home_lineup_after.contains(&home_in.as_str()));

    // Away manager sees the away side as controlled.
    let away_state = result(request(&pool, "match.state", state_args(&away_token, 0)).await);
    assert_eq!(away_state["controlled_side"], "away");
    assert_eq!(away_state["controlled_club_id"], club_id(1));
    assert_eq!(away_state["home_formation"], "4-3-3");
    assert_eq!(away_state["away_formation"], "4-4-2");
    let away_xi: Vec<String> = away_state["away_lineup"]
        .as_array()
        .unwrap()
        .iter()
        .map(|player| player["player_id"].as_str().unwrap().to_owned())
        .collect();
    let away_bench: Vec<String> = away_state["bench"]
        .as_array()
        .unwrap()
        .iter()
        .map(|player| player["player_id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(away_bench.len(), 3);

    // The away manager cannot substitute a home player.
    assert_eq!(
        error_code(
            request(
                &pool,
                "match.resume",
                resume_args(
                    &away_token,
                    0,
                    json!({
                        "substitutions": [{ "out_player_id": home_xi[0], "in_player_id": away_bench[0] }],
                    }),
                ),
            )
            .await,
        ),
        "invalid_args"
    );

    let away_out = away_xi[0].clone();
    let away_in = away_bench[0].clone();
    let away_change = result(
        request(
            &pool,
            "match.resume",
            resume_args(
                &away_token,
                0,
                json!({
                    "minutes": 5,
                    "pause_on_events": false,
                    "expected_minute": 10,
                    "formation": "5-3-2",
                    "mentality": "defensive",
                    "substitutions": [{ "out_player_id": away_out, "in_player_id": away_in }],
                }),
            ),
        )
        .await,
    );
    assert_eq!(away_change["status"], "in_play");
    assert_eq!(away_change["minute"], 15);
    assert_eq!(away_change["controlled_side"], "away");
    assert_eq!(away_change["controlled_club_id"], club_id(1));
    assert_eq!(away_change["formation"], "5-3-2");
    assert_eq!(away_change["mentality"], "defensive");
    assert_eq!(away_change["home_formation"], "4-3-3");
    assert_eq!(away_change["away_formation"], "5-3-2");
    assert_eq!(away_change["home_mentality"], "attacking");
    assert_eq!(away_change["away_mentality"], "defensive");
    assert_eq!(away_change["subs_used"], 1);
    assert_eq!(away_change["subs_left"], 2);
    let away_lineup_after: Vec<&str> = away_change["away_lineup"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|player| player["player_id"].as_str())
        .collect();
    assert!(away_lineup_after.contains(&away_in.as_str()));

    // Substitutions are capped per side: home already used one, so three more
    // exceed the limit even before per-player validation.
    let over_limit = request(
        &pool,
        "match.resume",
        resume_args(
            &home_token,
            0,
            json!({
                "substitutions": [
                    { "out_player_id": home_xi[0], "in_player_id": home_bench[1] },
                    { "out_player_id": home_xi[1], "in_player_id": home_bench[2] },
                    { "out_player_id": home_xi[2], "in_player_id": home_in },
                ],
            }),
        ),
    )
    .await;
    assert_eq!(error_code(over_limit), "invalid_args");

    // Optimistic concurrency rejects a stale expected_minute.
    let stale = request(
        &pool,
        "match.resume",
        resume_args(
            &home_token,
            0,
            json!({ "expected_minute": 10, "minutes": 5 }),
        ),
    )
    .await;
    assert!(!stale.ok);
    let error = stale.error.expect("error");
    assert_eq!(error.code, "conflict");
    assert_eq!(error.details.expect("details")["minute"], 15);

    // Both managers read the exact same clock, score, lineups and pitch.
    let home_view = result(request(&pool, "match.state", state_args(&home_token, 0)).await);
    let away_view = result(request(&pool, "match.state", state_args(&away_token, 0)).await);
    assert_eq!(home_view["minute"], away_view["minute"]);
    assert_eq!(home_view["minute"], 15);
    assert_eq!(home_view["home_goals"], away_view["home_goals"]);
    assert_eq!(home_view["away_goals"], away_view["away_goals"]);
    assert_eq!(home_view["home_lineup"], away_view["home_lineup"]);
    assert_eq!(home_view["away_lineup"], away_view["away_lineup"]);
    assert_eq!(home_view["pitch"], away_view["pitch"]);
    assert_eq!(home_view["controlled_side"], "home");
    assert_eq!(away_view["controlled_side"], "away");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn host_can_simulate_an_unfinished_live_match_and_close_the_matchday(pool: PgPool) {
    seed(&pool).await;
    let host = login(&pool, "Host", "caballo-verde-1").await;
    let manager = login(&pool, "Manager", "caballo-verde-1").await;
    acquire_host(&pool, &host).await;
    let manager_session = session_id(&pool, "Manager").await;
    assign_seat(&pool, &manager_session, 0).await;

    result(request(&pool, "world.matchday", matchday_args(&host)).await);

    // Advance a little first so the simulation covers the remaining minutes.
    result(
        request(
            &pool,
            "match.resume",
            resume_args(
                &manager,
                0,
                json!({ "minutes": 10, "pause_on_events": false }),
            ),
        )
        .await,
    );

    let simulated = result(request(&pool, "match.simulate", simulate_args(&host, 0)).await);
    assert_eq!(simulated["status"], "finished");
    assert_eq!(simulated["minute"], 90);
    assert_eq!(simulated["matchday_finished"], true);
    assert!(simulated["report"]["trace_hash"].is_string());

    assert_eq!(live_count(&pool).await, 0);
    assert_eq!(result_count(&pool).await, 4);
    assert_eq!(matchday_count(&pool).await, 0);
    assert_eq!(standings_count(&pool).await, CLUBS as i64);

    // Simulating an already finished match conflicts.
    assert_eq!(
        error_code(request(&pool, "match.simulate", simulate_args(&host, 0)).await,),
        "conflict"
    );
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn matchday_emits_started_updated_finished_events(pool: PgPool) {
    seed(&pool).await;
    let host = login(&pool, "Host", "caballo-verde-1").await;
    let manager = login(&pool, "Manager", "caballo-verde-1").await;
    acquire_host(&pool, &host).await;
    let manager_session = session_id(&pool, "Manager").await;
    assign_seat(&pool, &manager_session, 0).await;

    result(request(&pool, "world.matchday", matchday_args(&host)).await);
    play_to_finish(&pool, &manager, 0).await;

    let body = result(request(&pool, "world.events", json!({ "world_id": WORLD })).await);
    let events = body["events"].as_array().expect("events array");
    let names = event_names(events);

    for expected in [
        "matchday.started",
        "match.started",
        "match.updated",
        "match.finished",
        "matchday.finished",
        "round.played",
    ] {
        assert!(
            names.contains(&expected.to_owned()),
            "missing event {expected} in {names:?}"
        );
    }

    let started = events
        .iter()
        .find(|event| event["name"] == "matchday.started")
        .unwrap();
    assert_eq!(started["data"]["season_id"], SEASON);
    assert_eq!(started["data"]["round"], 1);
    assert_eq!(started["data"]["live_fixture_ids"], json!([fixture_id(0)]));

    let match_started = events
        .iter()
        .find(|event| event["name"] == "match.started")
        .unwrap();
    assert_eq!(match_started["data"]["fixture_id"], fixture_id(0));
    assert_eq!(match_started["data"]["minute"], 0);
    assert_eq!(match_started["data"]["home_goals"], 0);
    assert_eq!(match_started["data"]["away_goals"], 0);
    assert_eq!(match_started["data"]["round"], 1);

    let updated = events
        .iter()
        .find(|event| event["name"] == "match.updated")
        .unwrap();
    assert_eq!(updated["data"]["fixture_id"], fixture_id(0));
    assert_eq!(updated["data"]["status"], "in_play");
    assert!(updated["data"]["minute"].as_u64().is_some());

    let finished = events
        .iter()
        .find(|event| event["name"] == "match.finished")
        .unwrap();
    assert_eq!(finished["data"]["fixture_id"], fixture_id(0));
    assert_eq!(finished["data"]["minute"], 90);
    assert_eq!(finished["data"]["status"], "finished");

    let matchday_finished = events
        .iter()
        .find(|event| event["name"] == "matchday.finished")
        .unwrap();
    assert_eq!(matchday_finished["data"]["season_id"], SEASON);
    assert_eq!(matchday_finished["data"]["round"], 1);
    assert_eq!(
        matchday_finished["data"]["live_fixture_ids"],
        json!([fixture_id(0)])
    );
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn outdated_live_state_returns_conflict_instead_of_internal_error(pool: PgPool) {
    seed(&pool).await;
    let host = login(&pool, "Host", "caballo-verde-1").await;
    let manager = login(&pool, "Manager", "caballo-verde-1").await;
    acquire_host(&pool, &host).await;
    let manager_session = session_id(&pool, "Manager").await;
    assign_seat(&pool, &manager_session, 0).await;

    result(
        request(
            &pool,
            "match.start",
            json!({
                "world_id": WORLD,
                "fixture_id": fixture_id(0),
                "token": host,
            }),
        )
        .await,
    );

    // Rewrite the row into the pre-per-side layout (no version, single subs
    // counter and single controlled club).
    let mut state: Value = sqlx::query_scalar(
        "SELECT state_json FROM world.live_matches WHERE world_id = $1 AND fixture_id = $2",
    )
    .bind(WORLD)
    .bind(fixture_id(0))
    .fetch_one(&pool)
    .await
    .unwrap();
    let object = state.as_object_mut().expect("state object");
    object.remove("version");
    object.remove("home_subs_used");
    object.remove("away_subs_used");
    object.insert("controlled_club_id".to_owned(), json!(club_id(0)));
    object.insert("subs_used".to_owned(), json!(0));
    sqlx::query(
        "UPDATE world.live_matches SET state_json = $3
         WHERE world_id = $1 AND fixture_id = $2",
    )
    .bind(WORLD)
    .bind(fixture_id(0))
    .bind(&state)
    .execute(&pool)
    .await
    .unwrap();

    for (name, args) in [
        (
            "match.resume",
            resume_args(&manager, 0, json!({ "minutes": 5 })),
        ),
        ("match.state", state_args(&manager, 0)),
        ("match.simulate", simulate_args(&host, 0)),
    ] {
        let body = request(&pool, name, args).await;
        assert!(!body.ok, "{name} must reject an outdated live row");
        let error = body.error.expect("error");
        assert_eq!(error.code, "conflict", "{name}");
        assert!(
            error.message.contains("outdated"),
            "{name} message: {}",
            error.message
        );
    }
    assert_eq!(live_count(&pool).await, 1);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn matchday_and_match_auth_errors(pool: PgPool) {
    seed(&pool).await;
    let host = login(&pool, "Host", "caballo-verde-1").await;
    let other = login(&pool, "Other", "caballo-verde-1").await;
    let manager = login(&pool, "Manager", "caballo-verde-1").await;
    let manager_session = session_id(&pool, "Manager").await;
    assign_seat(&pool, &manager_session, 0).await;

    // Missing token.
    assert_eq!(
        error_code(
            request(
                &pool,
                "world.matchday",
                json!({ "world_id": WORLD, "season_id": SEASON }),
            )
            .await,
        ),
        "unauthorized"
    );
    assert_eq!(
        error_code(request(&pool, "match.state", state_args("", 0)).await),
        "unauthorized"
    );
    assert_eq!(
        error_code(request(&pool, "match.simulate", simulate_args("", 0)).await),
        "unauthorized"
    );

    // No lease yet.
    assert_eq!(
        error_code(request(&pool, "world.matchday", matchday_args(&other)).await),
        "unauthorized"
    );

    acquire_host(&pool, &host).await;
    // Another session holds the lease.
    assert_eq!(
        error_code(request(&pool, "world.matchday", matchday_args(&other)).await),
        "lease_held"
    );
    let opened = result(request(&pool, "world.matchday", matchday_args(&host)).await);
    assert_eq!(opened["status"], "matchday");

    // The matchday is live on fixture 0.
    assert_eq!(
        error_code(request(&pool, "match.simulate", simulate_args(&other, 0)).await),
        "lease_held"
    );
    assert_eq!(
        error_code(
            request(
                &pool,
                "match.resume",
                resume_args(&other, 0, json!({ "minutes": 5 })),
            )
            .await,
        ),
        "lease_required"
    );
    assert_eq!(
        error_code(request(&pool, "match.state", state_args(&other, 0)).await),
        "lease_required"
    );

    // The seat owner can read the state.
    let state = result(request(&pool, "match.state", state_args(&manager, 0)).await);
    assert_eq!(state["status"], "in_play");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn unknown_world_or_fixture_is_not_found(pool: PgPool) {
    seed(&pool).await;
    let host = login(&pool, "Host", "caballo-verde-1").await;
    acquire_host(&pool, &host).await;

    assert_eq!(
        error_code(
            request(
                &pool,
                "world.matchday",
                json!({
                    "world_id": "01JB7Y6Q3M8ZC4R5T9V2K1X0ZZ",
                    "season_id": SEASON,
                    "token": host,
                }),
            )
            .await,
        ),
        "not_found"
    );

    assert_eq!(
        error_code(
            request(
                &pool,
                "match.state",
                json!({
                    "world_id": WORLD,
                    "fixture_id": "01JB7Y6Q3M8ZC4R5T9V2K1X0ZZ",
                    "token": host,
                }),
            )
            .await,
        ),
        "not_found"
    );
}

#[tokio::test]
async fn matchday_requests_without_a_database_return_database_unavailable() {
    for (name, args) in [
        (
            "world.matchday",
            json!({ "world_id": WORLD, "season_id": SEASON, "token": "whatever" }),
        ),
        (
            "match.state",
            json!({ "world_id": WORLD, "fixture_id": fixture_id(0), "token": "whatever" }),
        ),
        (
            "match.simulate",
            json!({ "world_id": WORLD, "fixture_id": fixture_id(0), "token": "whatever" }),
        ),
    ] {
        let line = json!({
            "protocol": 0,
            "id": ID,
            "type": "request",
            "body": { "name": name, "args": args }
        })
        .to_string();

        let envelope = handle_line_async(&line, None).await;
        envelope.validate().expect("response must be valid");

        let body = match envelope.message {
            Message::Response { body } => body,
            other => panic!("expected response, got {other:?}"),
        };

        assert_eq!(error_code(body), "database_unavailable", "{name}");
    }
}
