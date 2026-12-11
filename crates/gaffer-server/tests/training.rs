//! `world.train`, exercised against a real PostgreSQL database.

use chrono::NaiveDate;
use gaffer_core::protocol::{ErrorBody, Message, ResponseBody};
use gaffer_db::{Database, NewClub, NewContract, NewFixture, NewMatchResult, NewPlayer, NewSeason};
use gaffer_server::transport::stdio::handle_line_async;
use serde_json::{Value, json};
use sqlx::PgPool;

const ID: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const WORLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const UNKNOWN_WORLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0ZZ";
const SEASON: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0E1";
const COMPETITION: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0J1";

const CLUBS: usize = 2;

fn ymd(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

fn date(day: u32) -> NaiveDate {
    ymd(2026, 1, day)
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

fn player_id(club: usize, slot: usize) -> String {
    id('P', club * 100 + slot)
}

fn contract_id(club: usize, slot: usize) -> String {
    id('K', club * 100 + slot)
}

fn fixture_id(index: usize) -> String {
    id('F', index)
}

struct SeedPlayer {
    club: usize,
    slot: usize,
    name: &'static str,
    birth_date: NaiveDate,
    ability: i16,
    potential: i16,
    active: bool,
}

fn player(club: usize, slot: usize, name: &'static str) -> SeedPlayer {
    SeedPlayer {
        club,
        slot,
        name,
        birth_date: ymd(2000, 1, 1),
        ability: 60,
        potential: 70,
        active: true,
    }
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

/// Seeds a two-club world, one active contract per active player, and optionally
/// a round-1 result so a week has been played.
async fn seed(pool: &PgPool, players: &[SeedPlayer], played: bool) {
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
        db.insert_club(
            WORLD,
            &NewClub {
                id: club_id(club),
                name: format!("Club {club}"),
                short_name: format!("C{club}"),
                budget_cents: 0,
                wage_budget_cents: 0,
                reputation: 50,
            },
        )
        .await
        .unwrap();
    }

    for seed in players {
        db.insert_player(
            WORLD,
            &NewPlayer {
                id: player_id(seed.club, seed.slot),
                name: seed.name.to_owned(),
                birth_date: seed.birth_date,
                position: "midfielder".to_owned(),
                ability: seed.ability,
                potential: seed.potential,
            },
        )
        .await
        .unwrap();
        db.insert_contract(
            WORLD,
            &NewContract {
                id: contract_id(seed.club, seed.slot),
                player_id: player_id(seed.club, seed.slot),
                club_id: club_id(seed.club),
                wage_cents: 0,
                years_remaining: 3,
                signed_on: date(1),
                expires_on: date(28),
                active: seed.active,
            },
        )
        .await
        .unwrap();
    }

    if played {
        db.insert_fixture(
            WORLD,
            &NewFixture {
                id: fixture_id(0),
                season_id: SEASON.to_owned(),
                round: 1,
                leg: 1,
                home_club_id: club_id(0),
                away_club_id: club_id(1),
                match_date: date(10),
                status: "scheduled".to_owned(),
            },
        )
        .await
        .unwrap();
        db.record_match_result(
            WORLD,
            &NewMatchResult {
                fixture_id: fixture_id(0),
                home_goals: 1,
                away_goals: 0,
                report_json: json!({}),
                digest: "digest-1".to_owned(),
            },
        )
        .await
        .unwrap();
    }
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

fn error_body(body: ResponseBody) -> ErrorBody {
    assert!(!body.ok, "expected failed response, got {:?}", body.result);
    body.error.expect("failed response must carry an error")
}

fn error_code(body: ResponseBody) -> String {
    error_body(body).code
}

fn args(token: &str) -> Value {
    json!({ "world_id": WORLD, "season_id": SEASON, "token": token })
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn train_writes_progress_and_session_for_a_played_round(pool: PgPool) {
    let inactive = SeedPlayer {
        active: false,
        ..player(0, 3, "Inactive")
    };
    let players = [
        player(0, 0, "Ana"),
        player(0, 1, "Beto"),
        player(1, 0, "Caro"),
        inactive,
    ];
    seed(&pool, &players, true).await;

    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    let body = result(request(&pool, "world.train", args(&token)).await);
    assert_eq!(body["week"], json!(1));
    assert_eq!(body["players"], json!(3));
    let improved = body["improved"].as_i64().unwrap();
    let declined = body["declined"].as_i64().unwrap();
    let unchanged = body["unchanged"].as_i64().unwrap();
    assert_eq!(improved + declined + unchanged, 3, "{body:?}");

    let progress_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM world.player_progress
         WHERE world_id = $1 AND season_id = $2 AND week = 1",
    )
    .bind(WORLD)
    .bind(SEASON)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(progress_rows, 3);

    let session: (i32, i32, i32, i32, i32) = sqlx::query_as(
        "SELECT week, players, improved, declined, unchanged
         FROM world.training_sessions
         WHERE world_id = $1 AND season_id = $2 AND week = 1",
    )
    .bind(WORLD)
    .bind(SEASON)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(session.1, 3);
    assert_eq!(session.2 + session.3 + session.4, 3);

    // Every active player's stored ability matches the audit's new_ability.
    let mismatches: i64 = sqlx::query_scalar(
        "SELECT count(*)
         FROM world.players player
         JOIN world.player_progress progress
           ON progress.world_id = player.world_id
          AND progress.player_id = player.id
          AND progress.week = 1
         WHERE player.world_id = $1 AND player.ability <> progress.new_ability",
    )
    .bind(WORLD)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(mismatches, 0);

    // The inactive player never enters the cycle.
    let inactive_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM world.player_progress
         WHERE world_id = $1 AND player_id = $2",
    )
    .bind(WORLD)
    .bind(player_id(0, 3))
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(inactive_rows, 0);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn young_player_never_exceeds_potential_and_veteran_declines(pool: PgPool) {
    let young = SeedPlayer {
        birth_date: ymd(2010, 6, 15),
        ability: 40,
        potential: 41,
        ..player(0, 0, "Young")
    };
    let veteran = SeedPlayer {
        birth_date: ymd(1988, 1, 1),
        ability: 80,
        potential: 90,
        ..player(0, 1, "Veteran")
    };
    seed(&pool, &[young, veteran], true).await;

    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;
    result(request(&pool, "world.train", args(&token)).await);

    let young_row: (i16, i16, i16) = sqlx::query_as(
        "SELECT old_ability, new_ability, new_potential
         FROM world.player_progress
         WHERE world_id = $1 AND player_id = $2 AND week = 1",
    )
    .bind(WORLD)
    .bind(player_id(0, 0))
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(young_row.1 >= young_row.0, "{young_row:?}");
    assert!(young_row.1 <= young_row.2, "{young_row:?}");
    assert!((1..=100).contains(&young_row.2), "{young_row:?}");
    assert!(young_row.2 >= 41, "{young_row:?}");

    let veteran_row: (i16, i16) = sqlx::query_as(
        "SELECT old_ability, new_ability
         FROM world.player_progress
         WHERE world_id = $1 AND player_id = $2 AND week = 1",
    )
    .bind(WORLD)
    .bind(player_id(0, 1))
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(veteran_row.1 < veteran_row.0, "{veteran_row:?}");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn second_call_for_the_same_week_conflicts(pool: PgPool) {
    seed(&pool, &[player(0, 0, "Ana")], true).await;
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    result(request(&pool, "world.train", args(&token)).await);
    let error = error_body(request(&pool, "world.train", args(&token)).await);
    assert_eq!(error.code, "conflict");
    assert_eq!(error.details.expect("details")["week"], json!(1));
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn no_played_rounds_is_invalid_args(pool: PgPool) {
    seed(&pool, &[player(0, 0, "Ana")], false).await;
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    let code = error_code(request(&pool, "world.train", args(&token)).await);
    assert_eq!(code, "invalid_args");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn non_host_is_rejected_and_unknown_world_is_not_found(pool: PgPool) {
    seed(&pool, &[player(0, 0, "Ana")], true).await;
    let host = login(&pool, "Memo", "caballo-verde-1").await;

    // No lease exists yet.
    let code = error_code(request(&pool, "world.train", args(&host)).await);
    assert_eq!(code, "unauthorized");

    acquire_host(&pool, &host).await;

    // A different live session cannot train the host's world.
    let other = login(&pool, "Beto", "caballo-azul-2").await;
    let code = error_code(request(&pool, "world.train", args(&other)).await);
    assert_eq!(code, "lease_held");

    let code = error_code(
        request(
            &pool,
            "world.train",
            json!({ "world_id": UNKNOWN_WORLD, "season_id": SEASON, "token": other }),
        )
        .await,
    );
    assert_eq!(code, "not_found");
}

#[test]
fn progression_is_deterministic_and_respects_age_bands() {
    use gaffer_server::training::{progression, training_hash};

    let hash = training_hash(WORLD, SEASON, 1, &player_id(0, 0));
    assert_eq!(progression(20, hash, 50, 80), progression(20, hash, 50, 80));

    // Each age band stays inside its documented delta range.
    let bands = [
        (18, 1, 2),
        (22, 0, 1),
        (24, 0, 1),
        (26, -1, 1),
        (29, -1, 1),
        (30, -1, 0),
        (32, -1, 0),
        (33, -2, -1),
        (38, -2, -1),
    ];
    for (age, min_delta, max_delta) in bands {
        for seed in 0..64u64 {
            let hash = training_hash(WORLD, SEASON, 1, &format!("P{seed}"));
            let (ability, potential) = progression(age, hash, 50, 80);
            let delta = ability - 50;
            assert!(
                (min_delta..=max_delta).contains(&delta),
                "age {age} delta {delta} out of range"
            );
            assert!(ability <= potential, "age {age} ability > potential");
        }
    }

    // Ability never leaves 1..=100 nor exceeds potential.
    let hash = training_hash(WORLD, SEASON, 1, "P0");
    let (ability, potential) = progression(40, hash, 1, 1);
    assert_eq!((ability, potential), (1, 1));
    let (ability, potential) = progression(20, hash, 100, 100);
    assert_eq!((ability, potential), (100, 100));

    // Different cycle inputs change the hash.
    assert_ne!(
        training_hash(WORLD, SEASON, 1, "P0"),
        training_hash(WORLD, SEASON, 2, "P0")
    );
}
