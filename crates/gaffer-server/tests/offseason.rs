//! `world.offseason`, exercised against a real PostgreSQL database.

use chrono::NaiveDate;
use gaffer_core::protocol::{Message, ResponseBody};
use gaffer_db::{Database, NewClub, NewContract, NewMatchResult, NewPlayer, NewSeason};
use gaffer_rules::{Legs, TeamId, round_robin};
use gaffer_server::transport::stdio::{handle_line, handle_line_async};
use serde_json::{Value, json};
use sqlx::PgPool;

const ID: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const WORLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const WORLD_B: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AC";
const SEASON: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0E1";
const COMPETITION: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0J1";

/// Clubs per seeded world.
const CLUBS: usize = 8;
/// Players per seeded club.
const SQUAD: usize = 16;

const POSITIONS: [&str; SQUAD] = [
    "goalkeeper",
    "goalkeeper",
    "defender",
    "defender",
    "defender",
    "defender",
    "defender",
    "midfielder",
    "midfielder",
    "midfielder",
    "midfielder",
    "midfielder",
    "forward",
    "forward",
    "forward",
    "forward",
];

fn date(year: i32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, 1, 1).unwrap()
}

fn start_date() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 1, 1).unwrap()
}

fn end_date() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 5, 31).unwrap()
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
    id('P', club * SQUAD + slot)
}

fn contract_id(club: usize, slot: usize) -> String {
    id('K', club * SQUAD + slot)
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

async fn acquire_host(pool: &PgPool, world: &str, token: &str) {
    result(
        request(
            pool,
            "host.acquire",
            json!({ "world_id": world, "token": token }),
        )
        .await,
    );
}

/// Seeds an 8-club world with a completed round-robin season.
async fn seed(pool: &PgPool, world: &str) {
    let db = Database::from_pool(pool.clone());
    db.create_world_if_missing(world, "Liga MX").await.unwrap();
    db.create_season(
        world,
        &NewSeason {
            id: SEASON.to_owned(),
            competition_id: COMPETITION.to_owned(),
            edition_id: None,
            name: "Apertura 2026".to_owned(),
            status: "scheduled".to_owned(),
            seed: 7,
            starts_on: start_date(),
            ends_on: end_date(),
        },
    )
    .await
    .unwrap();

    for club in 0..CLUBS {
        let club_id = club_id(club);
        db.insert_club(
            world,
            &NewClub {
                id: club_id.clone(),
                name: format!("Club {club}"),
                short_name: format!("C{club}"),
                budget_cents: 5_000_000,
                wage_budget_cents: 20_000_000,
                reputation: 50,
            },
        )
        .await
        .unwrap();

        for (slot, role) in POSITIONS.iter().enumerate() {
            let player = player_id(club, slot);
            let (birth_date, ability, potential) = match slot {
                0..=5 => (date(2007), 60, 95),
                6..=11 => (date(1998), 70, 85),
                _ => (date(1987), 65, 85),
            };
            db.insert_player(
                world,
                &NewPlayer {
                    id: player.clone(),
                    name: format!("Player {club}-{slot}"),
                    birth_date,
                    position: (*role).to_owned(),
                    ability: ability + i16::try_from(club % 5).unwrap(),
                    potential,
                },
            )
            .await
            .unwrap();
            db.insert_contract(
                world,
                &NewContract {
                    id: contract_id(club, slot),
                    player_id: player,
                    club_id: club_id.clone(),
                    wage_cents: 100_000,
                    years_remaining: if slot == 0 || slot == 15 { 1 } else { 2 },
                    signed_on: start_date(),
                    expires_on: NaiveDate::from_ymd_opt(2026, 12, 31).unwrap(),
                    active: true,
                },
            )
            .await
            .unwrap();
        }
    }

    let mut teams: Vec<TeamId> = (0..CLUBS).map(|club| TeamId::new(club_id(club))).collect();
    teams.sort_by(|left, right| left.as_str().cmp(right.as_str()));
    let schedule = round_robin(&teams, Legs::Single).unwrap();

    for (index, fixture) in schedule.iter().enumerate() {
        let fixture_id = fixture_id(index);
        let round = i32::try_from(fixture.round).unwrap();
        db.insert_fixture(
            world,
            &gaffer_db::NewFixture {
                id: fixture_id.clone(),
                season_id: SEASON.to_owned(),
                round,
                leg: i16::from(fixture.leg),
                home_club_id: fixture.home.as_str().to_owned(),
                away_club_id: fixture.away.as_str().to_owned(),
                match_date: start_date()
                    .checked_add_days(chrono::Days::new(
                        u64::try_from(round.saturating_sub(1)).unwrap() * 7,
                    ))
                    .unwrap(),
                status: "scheduled".to_owned(),
            },
        )
        .await
        .unwrap();

        db.record_match_result(
            world,
            &NewMatchResult {
                fixture_id,
                home_goals: (index % 3) as i16,
                away_goals: ((index * 2) % 3) as i16,
                report_json: json!({ "events": [] }),
                digest: format!("digest-{index}"),
            },
        )
        .await
        .unwrap();
    }

    db.ensure_seats_for_world(world).await.unwrap();
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn offseason_finishes_the_season_and_creates_the_next(pool: PgPool) {
    seed(&pool, WORLD).await;
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, WORLD, &token).await;

    let budget_before: i64 =
        sqlx::query_scalar("SELECT budget_cents FROM world.clubs WHERE world_id = $1 AND id = $2")
            .bind(WORLD)
            .bind(club_id(0))
            .fetch_one(&pool)
            .await
            .unwrap();

    let body = result(
        request(
            &pool,
            "world.offseason",
            json!({ "world_id": WORLD, "season_id": SEASON, "token": token }),
        )
        .await,
    );

    assert_eq!(body["finished"], true);
    assert!(body["champion"].is_object());
    assert!(body["champion"]["club_id"].is_string());
    assert!(body["development"]["best_improver"].is_object());
    assert_eq!(body["fixtures_created"], 28);
    assert_eq!(body["digest"].as_str().expect("digest").len(), 16);

    let next_season_id = body["next_season"]["id"].as_str().expect("next id");
    assert_ne!(next_season_id, SEASON);
    assert_eq!(body["next_season"]["name"], "Apertura 2027");
    assert_eq!(body["next_season"]["status"], "scheduled");
    assert_eq!(body["next_season"]["fixtures"], 28);

    let status: String =
        sqlx::query_scalar("SELECT status FROM world.seasons WHERE world_id = $1 AND id = $2")
            .bind(WORLD)
            .bind(SEASON)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(status, "finished");

    let next_status: String =
        sqlx::query_scalar("SELECT status FROM world.seasons WHERE world_id = $1 AND id = $2")
            .bind(WORLD)
            .bind(next_season_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(next_status, "scheduled");

    let next_fixtures: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM world.fixtures WHERE world_id = $1 AND season_id = $2",
    )
    .bind(WORLD)
    .bind(next_season_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(next_fixtures, 28);

    let unplayed_next: i64 = sqlx::query_scalar(
        "SELECT count(*)
         FROM world.fixtures fixture
         WHERE fixture.world_id = $1 AND fixture.season_id = $2
           AND NOT EXISTS (
               SELECT 1 FROM world.match_results result
               WHERE result.world_id = fixture.world_id AND result.fixture_id = fixture.id
           )",
    )
    .bind(WORLD)
    .bind(next_season_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(unplayed_next, 28);

    let expired = body["contracts"]["expired"].as_array().expect("expired");
    assert!(!expired.is_empty());
    for contract in expired {
        let contract_id = contract["contract_id"].as_str().expect("contract id");
        let (active, years): (bool, i16) = sqlx::query_as(
            "SELECT active, years_remaining FROM world.contracts
             WHERE world_id = $1 AND id = $2",
        )
        .bind(WORLD)
        .bind(contract_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(!active, "expired contract must be inactive");
        assert_eq!(years, 0);
    }

    let youth = body["youth"].as_array().expect("youth");
    assert!((16..=32).contains(&youth.len()));
    for signing in youth {
        let age = signing["age"].as_i64().expect("age");
        assert!((16..=18).contains(&age));
        let ability = signing["ability"].as_i64().expect("ability");
        let potential = signing["potential"].as_i64().expect("potential");
        assert!((1..=100).contains(&ability));
        assert!((1..=100).contains(&potential));
        assert!(potential >= ability);

        let player_id = signing["player_id"].as_str().expect("player id");
        let stored: (i16, i16) = sqlx::query_as(
            "SELECT ability, potential FROM world.players WHERE world_id = $1 AND id = $2",
        )
        .bind(WORLD)
        .bind(player_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(i64::from(stored.0), ability);
        assert_eq!(i64::from(stored.1), potential);
    }

    let best = &body["development"]["best_improver"];
    let best_id = best["player_id"].as_str().expect("best player");
    let best_to = best["to"].as_i64().expect("best to");
    let stored_ability: i16 =
        sqlx::query_scalar("SELECT ability FROM world.players WHERE world_id = $1 AND id = $2")
            .bind(WORLD)
            .bind(best_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(i64::from(stored_ability), best_to);

    let budget_after: i64 =
        sqlx::query_scalar("SELECT budget_cents FROM world.clubs WHERE world_id = $1 AND id = $2")
            .bind(WORLD)
            .bind(club_id(0))
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(budget_after > budget_before);

    let negative_budgets: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM world.clubs
         WHERE world_id = $1 AND (budget_cents < 0 OR wage_budget_cents < 0)",
    )
    .bind(WORLD)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(negative_budgets, 0);

    for club in 0..CLUBS {
        let active_players: i64 = sqlx::query_scalar(
            "SELECT count(DISTINCT player_id) FROM world.contracts
             WHERE world_id = $1 AND club_id = $2 AND active",
        )
        .bind(WORLD)
        .bind(club_id(club))
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(
            active_players >= 11,
            "club {club} must keep a playable squad"
        );
    }
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn offseason_is_reproducible_for_the_same_inputs(pool: PgPool) {
    seed(&pool, WORLD).await;
    seed(&pool, WORLD_B).await;

    let token_a = login(&pool, "Memo", "caballo-verde-1").await;
    let token_b = login(&pool, "Otro", "caballo-verde-2").await;
    acquire_host(&pool, WORLD, &token_a).await;
    acquire_host(&pool, WORLD_B, &token_b).await;

    let first = result(
        request(
            &pool,
            "world.offseason",
            json!({ "world_id": WORLD, "season_id": SEASON, "token": token_a }),
        )
        .await,
    );
    let second = result(
        request(
            &pool,
            "world.offseason",
            json!({ "world_id": WORLD_B, "season_id": SEASON, "token": token_b }),
        )
        .await,
    );

    assert_eq!(first["digest"], second["digest"]);
    assert_eq!(first["champion"]["club_id"], second["champion"]["club_id"]);
    assert_eq!(first["next_season"]["name"], second["next_season"]["name"]);
    assert_eq!(first["next_season"]["seed"], second["next_season"]["seed"]);
    assert_eq!(first["fixtures_created"], second["fixtures_created"]);
    assert_eq!(
        first["youth"].as_array().unwrap().len(),
        second["youth"].as_array().unwrap().len()
    );
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn offseason_rejects_a_season_with_unplayed_fixtures(pool: PgPool) {
    seed(&pool, WORLD).await;
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, WORLD, &token).await;

    sqlx::query("DELETE FROM world.match_results WHERE world_id = $1 AND fixture_id = $2")
        .bind(WORLD)
        .bind(fixture_id(0))
        .execute(&pool)
        .await
        .unwrap();

    let body = request(
        &pool,
        "world.offseason",
        json!({ "world_id": WORLD, "season_id": SEASON, "token": token }),
    )
    .await;
    assert_eq!(error_code(body), "season_not_finished");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn offseason_requires_the_host_lease(pool: PgPool) {
    seed(&pool, WORLD).await;
    let owner = login(&pool, "Memo", "caballo-verde-1").await;
    let rival = login(&pool, "Otro", "caballo-verde-2").await;

    // No lease at all.
    let body = request(
        &pool,
        "world.offseason",
        json!({ "world_id": WORLD, "season_id": SEASON, "token": rival }),
    )
    .await;
    assert_eq!(error_code(body), "unauthorized");

    // Someone else owns the lease.
    acquire_host(&pool, WORLD, &owner).await;
    let body = request(
        &pool,
        "world.offseason",
        json!({ "world_id": WORLD, "season_id": SEASON, "token": rival }),
    )
    .await;
    assert_eq!(error_code(body), "lease_held");
}

#[test]
fn offseason_without_a_database_returns_database_unavailable() {
    let line = json!({
        "protocol": 0,
        "id": ID,
        "type": "request",
        "body": {
            "name": "world.offseason",
            "args": { "world_id": WORLD, "season_id": SEASON, "token": "token" }
        }
    })
    .to_string();

    let envelope = handle_line(&line);
    envelope.validate().expect("response must be valid");

    let body = match envelope.message {
        Message::Response { body } => body,
        other => panic!("expected response, got {other:?}"),
    };
    assert_eq!(error_code(body), "database_unavailable");
}
