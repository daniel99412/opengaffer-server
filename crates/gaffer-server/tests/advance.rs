//! `world.advance`, exercised against a real PostgreSQL database.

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
/// Players per seeded club (a full XI).
const SQUAD: usize = 11;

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

/// Seeds an 8-club world with an active XI per club and `rounds` matchdays.
async fn seed(pool: &PgPool, rounds: usize) {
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
    ];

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

        for (player, role) in POSITIONS.iter().enumerate() {
            let index = club * SQUAD + player;
            let player_id = player_id(index);
            db.insert_player(
                WORLD,
                &NewPlayer {
                    id: player_id.clone(),
                    name: format!("Player {club}-{player}"),
                    birth_date: date(1),
                    position: (*role).to_owned(),
                    ability: 62 + (player as i16 % 15),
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

    let pairings: [[(usize, usize); 4]; 3] = [
        [(0, 1), (2, 3), (4, 5), (6, 7)],
        [(1, 2), (3, 4), (5, 6), (7, 0)],
        [(0, 2), (1, 3), (4, 6), (5, 7)],
    ];
    assert!(rounds <= pairings.len(), "seed only knows three matchdays");

    for (round, matchday) in pairings.iter().enumerate().take(rounds) {
        for (index, (home, away)) in matchday.iter().enumerate() {
            db.insert_fixture(
                WORLD,
                &NewFixture {
                    id: fixture_id(round * 8 + index),
                    season_id: SEASON.to_owned(),
                    round: i32::try_from(round + 1).unwrap(),
                    leg: 1,
                    home_club_id: club_id(*home),
                    away_club_id: club_id(*away),
                    match_date: date(10 + u32::try_from(round).unwrap() * 7),
                    status: "scheduled".to_owned(),
                },
            )
            .await
            .unwrap();
        }
    }
}

fn sum_field(rows: &[Value], field: &str) -> i64 {
    rows.iter()
        .map(|row| row[field].as_i64().expect("numeric field"))
        .sum()
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn advance_plays_the_next_round_and_rebuilds_standings(pool: PgPool) {
    seed(&pool, 3).await;
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    let body = result(
        request(
            &pool,
            "world.advance",
            json!({ "world_id": WORLD, "season_id": SEASON, "token": token }),
        )
        .await,
    );

    assert_eq!(body["rounds"], json!([1]));
    let results = body["results"].as_array().expect("results array");
    assert_eq!(results.len(), 4);
    for row in results {
        assert_eq!(row["round"], 1);
        assert!(row["home_club_id"].is_string());
        assert!(row["away_club_id"].is_string());
        assert!(row["home_goals"].is_u64());
        assert!(row["away_goals"].is_u64());
        assert_eq!(row["digest"].as_str().expect("digest").len(), 64);
    }

    let standings = body["standings"].as_array().expect("standings array");
    assert_eq!(standings.len(), CLUBS);
    assert_eq!(sum_field(standings, "played"), 8);
    assert_eq!(
        sum_field(standings, "goals_for"),
        sum_field(standings, "goals_against")
    );
    let positions: Vec<i64> = standings
        .iter()
        .map(|row| row["position"].as_i64().unwrap())
        .collect();
    assert_eq!(positions, (1..=8).collect::<Vec<_>>());

    let persisted: i64 =
        sqlx::query_scalar("SELECT count(*) FROM world.match_results WHERE world_id = $1")
            .bind(WORLD)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(persisted, 4);

    let standing_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM world.standings WHERE world_id = $1 AND season_id = $2",
    )
    .bind(WORLD)
    .bind(SEASON)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(standing_rows, 8);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn second_advance_plays_the_next_round(pool: PgPool) {
    seed(&pool, 3).await;
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    let first = result(
        request(
            &pool,
            "world.advance",
            json!({ "world_id": WORLD, "season_id": SEASON, "token": &token }),
        )
        .await,
    );
    assert_eq!(first["rounds"], json!([1]));

    let second = result(
        request(
            &pool,
            "world.advance",
            json!({ "world_id": WORLD, "season_id": SEASON, "token": token }),
        )
        .await,
    );

    assert_eq!(second["rounds"], json!([2]));
    let results = second["results"].as_array().expect("results array");
    assert_eq!(results.len(), 4);
    let standings = second["standings"].as_array().expect("standings array");
    assert_eq!(standings.len(), CLUBS);
    assert_eq!(sum_field(standings, "played"), 16);
    assert!(standings.iter().all(|row| row["played"] == 2));

    let persisted: i64 =
        sqlx::query_scalar("SELECT count(*) FROM world.match_results WHERE world_id = $1")
            .bind(WORLD)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(persisted, 8);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn advance_uses_stored_tactics_and_writes_results(pool: PgPool) {
    seed(&pool, 2).await;
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    // The host lease authorizes saving tactics for any club.
    let starters: Vec<String> = (0..SQUAD).map(player_id).collect();
    let saved = result(
        request(
            &pool,
            "tactics.set",
            json!({
                "world_id": WORLD,
                "club_id": club_id(0),
                "formation": "4-3-3",
                "player_ids": starters,
                "token": &token,
            }),
        )
        .await,
    );
    assert_eq!(saved["formation"], "4-3-3");
    assert_eq!(saved["lineup"].as_array().unwrap().len(), SQUAD);

    let body = result(
        request(
            &pool,
            "world.advance",
            json!({ "world_id": WORLD, "season_id": SEASON, "token": token }),
        )
        .await,
    );

    assert_eq!(body["rounds"], json!([1]));
    assert_eq!(body["results"].as_array().unwrap().len(), 4);
    let standings = body["standings"].as_array().expect("standings array");
    assert_eq!(standings.len(), CLUBS);
    assert_eq!(sum_field(standings, "played"), 8);

    let persisted: i64 =
        sqlx::query_scalar("SELECT count(*) FROM world.match_results WHERE world_id = $1")
            .bind(WORLD)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(persisted, 4);

    let tactics: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM world.club_tactics WHERE world_id = $1 AND club_id = $2",
    )
    .bind(WORLD)
    .bind(club_id(0))
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(tactics, 1);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn advance_can_play_several_rounds_at_once(pool: PgPool) {
    seed(&pool, 3).await;
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    let body = result(
        request(
            &pool,
            "world.advance",
            json!({ "world_id": WORLD, "season_id": SEASON, "token": token, "rounds": 2 }),
        )
        .await,
    );

    assert_eq!(body["rounds"], json!([1, 2]));
    assert_eq!(body["results"].as_array().unwrap().len(), 8);
    let standings = body["standings"].as_array().unwrap();
    assert_eq!(standings.len(), CLUBS);
    assert!(standings.iter().all(|row| row["played"] == 2));
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn advance_requires_the_host_lease(pool: PgPool) {
    seed(&pool, 1).await;
    let host = login(&pool, "Memo", "caballo-verde-1").await;

    // No lease exists yet.
    let code = error_code(
        request(
            &pool,
            "world.advance",
            json!({ "world_id": WORLD, "season_id": SEASON, "token": &host }),
        )
        .await,
    );
    assert_eq!(code, "unauthorized");

    acquire_host(&pool, &host).await;

    // A different live session cannot advance the host's world.
    let other = login(&pool, "Beto", "caballo-azul-2").await;
    let code = error_code(
        request(
            &pool,
            "world.advance",
            json!({ "world_id": WORLD, "season_id": SEASON, "token": other }),
        )
        .await,
    );
    assert_eq!(code, "lease_held");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn advance_with_no_fixtures_left_is_season_complete(pool: PgPool) {
    seed(&pool, 1).await;
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    result(
        request(
            &pool,
            "world.advance",
            json!({ "world_id": WORLD, "season_id": SEASON, "token": &token }),
        )
        .await,
    );

    let code = error_code(
        request(
            &pool,
            "world.advance",
            json!({ "world_id": WORLD, "season_id": SEASON, "token": token }),
        )
        .await,
    );
    assert_eq!(code, "season_complete");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn advance_missing_or_bad_arguments_are_invalid_args(pool: PgPool) {
    seed(&pool, 1).await;
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    let code = error_code(request(&pool, "world.advance", json!({ "season_id": SEASON })).await);
    assert_eq!(code, "invalid_args");

    let code = error_code(
        request(
            &pool,
            "world.advance",
            json!({ "world_id": WORLD, "season_id": SEASON, "token": &token, "rounds": 0 }),
        )
        .await,
    );
    assert_eq!(code, "invalid_args");

    let code = error_code(
        request(
            &pool,
            "world.advance",
            json!({ "world_id": WORLD, "season_id": SEASON, "token": token, "rounds": "two" }),
        )
        .await,
    );
    assert_eq!(code, "invalid_args");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn advance_appends_a_round_played_event_readable_through_world_events(pool: PgPool) {
    seed(&pool, 2).await;
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    let played = result(
        request(
            &pool,
            "world.advance",
            json!({ "world_id": WORLD, "season_id": SEASON, "token": token }),
        )
        .await,
    );
    assert_eq!(played["rounds"], json!([1]));

    let body = result(request(&pool, "world.events", json!({ "world_id": WORLD })).await);
    let events = body["events"].as_array().expect("events array");
    assert_eq!(body["latest_seq"], json!(events.len()));

    let round_played = events
        .iter()
        .find(|event| event["name"] == "round.played")
        .expect("world.advance must append round.played");
    assert_eq!(round_played["data"]["round"], 1);
    assert_eq!(
        round_played["data"]["results"]
            .as_array()
            .expect("results array")
            .len(),
        4
    );
    assert!(round_played["event_id"].is_string());
    assert!(round_played["created_at"].is_string());
}

#[tokio::test]
async fn advance_without_database_returns_database_unavailable() {
    let line = json!({
        "protocol": 0,
        "id": ID,
        "type": "request",
        "body": {
            "name": "world.advance",
            "args": { "world_id": WORLD, "season_id": SEASON, "token": "whatever" }
        }
    })
    .to_string();

    let envelope = handle_line_async(&line, None).await;
    envelope.validate().expect("response must be valid");

    let body = match envelope.message {
        Message::Response { body } => body,
        other => panic!("expected response, got {other:?}"),
    };

    assert_eq!(error_code(body), "database_unavailable");
}
