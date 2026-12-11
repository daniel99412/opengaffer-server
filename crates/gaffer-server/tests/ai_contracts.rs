//! `world.ai_contracts`, exercised against a real PostgreSQL database.

use chrono::{Duration, NaiveDate};
use gaffer_core::protocol::{Message, ResponseBody};
use gaffer_db::{Database, NewClub, NewContract, NewPlayer, NewSeason};
use gaffer_server::transport::stdio::handle_line_async;
use serde_json::{Value, json};
use sqlx::PgPool;

const ID: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const WORLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const SEASON: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0E1";
const COMPETITION: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0J1";

const CLUB_BUDGET: i64 = 5_000_000_000;
const HIGH_WAGE_BUDGET: i64 = 5_000_000_000_000;
const SEED_WAGE: i64 = 10_000_000;

/// Healthy squad: 2 GK, 7 DEF, 5 MID, 4 FWD.
const HEALTHY: [&str; 18] = [
    "goalkeeper",
    "goalkeeper",
    "defender",
    "defender",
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

#[derive(Clone)]
struct PlayerSeed {
    position: &'static str,
    ability: i16,
    potential: i16,
    birth_date: NaiveDate,
    years_remaining: i16,
    wage_cents: i64,
}

fn normal(position: &'static str) -> PlayerSeed {
    PlayerSeed {
        position,
        ability: 60,
        potential: 70,
        birth_date: ymd(2000, 1, 1),
        years_remaining: 3,
        wage_cents: SEED_WAGE,
    }
}

fn standard_squad() -> Vec<PlayerSeed> {
    HEALTHY.iter().map(|position| normal(position)).collect()
}

fn star() -> PlayerSeed {
    PlayerSeed {
        position: "forward",
        ability: 90,
        potential: 95,
        birth_date: ymd(2005, 1, 1),
        years_remaining: 1,
        wage_cents: SEED_WAGE,
    }
}

fn veteran() -> PlayerSeed {
    PlayerSeed {
        position: "defender",
        ability: 40,
        potential: 40,
        birth_date: ymd(1960, 1, 1),
        years_remaining: 1,
        wage_cents: SEED_WAGE,
    }
}

async fn seed_world(pool: &PgPool, squads: &[Vec<PlayerSeed>], wage_budgets: &[i64]) {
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

    for (index, squad) in squads.iter().enumerate() {
        db.insert_club(
            WORLD,
            &NewClub {
                id: club_id(index),
                name: format!("Club {index}"),
                short_name: format!("C{index}"),
                budget_cents: CLUB_BUDGET,
                wage_budget_cents: wage_budgets[index],
                reputation: 50,
            },
        )
        .await
        .unwrap();

        for (slot, player) in squad.iter().enumerate() {
            db.insert_player(
                WORLD,
                &NewPlayer {
                    id: player_id(index, slot),
                    name: format!("Player {index}-{slot}"),
                    birth_date: player.birth_date,
                    position: player.position.to_owned(),
                    ability: player.ability,
                    potential: player.potential,
                },
            )
            .await
            .unwrap();
            db.insert_contract(
                WORLD,
                &NewContract {
                    id: contract_id(index, slot),
                    player_id: player_id(index, slot),
                    club_id: club_id(index),
                    wage_cents: player.wage_cents,
                    years_remaining: player.years_remaining,
                    signed_on: date(1),
                    expires_on: date(1) + Duration::days(365 * i64::from(player.years_remaining)),
                    active: true,
                },
            )
            .await
            .unwrap();
        }
    }

    db.ensure_seats_for_world(WORLD).await.unwrap();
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

async fn login(pool: &PgPool, display_name: &str, password: &str) -> (String, String) {
    let body = result(
        request(
            pool,
            "session.create",
            json!({ "display_name": display_name, "password": password }),
        )
        .await,
    );
    let session_id = body["session_id"].as_str().expect("session id").to_owned();
    let token = body["token"].as_str().expect("token").to_owned();
    (session_id, token)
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

async fn assign_human_seat(pool: &PgPool, session_id: &str, club: usize) {
    sqlx::query(
        "UPDATE world.seats
         SET manager_session_id = $1, status = 'human', claimed_at = now(),
             version = version + 1
         WHERE world_id = $2 AND club_id = $3",
    )
    .bind(session_id)
    .bind(WORLD)
    .bind(club_id(club))
    .execute(pool)
    .await
    .unwrap();
}

fn contracts_args(token: &str, max_moves: Option<i64>) -> Value {
    let mut args = json!({
        "world_id": WORLD,
        "season_id": SEASON,
        "token": token,
    });
    if let Some(max_moves) = max_moves {
        args["max_moves"] = json!(max_moves);
    }
    args
}

async fn contract_row(pool: &PgPool, club: usize, slot: usize) -> (i64, i16, bool) {
    sqlx::query_as(
        "SELECT wage_cents, years_remaining, active
         FROM world.contracts
         WHERE world_id = $1 AND id = $2",
    )
    .bind(WORLD)
    .bind(contract_id(club, slot))
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn squad_size(pool: &PgPool, club: usize) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM world.contracts
         WHERE world_id = $1 AND club_id = $2 AND active",
    )
    .bind(WORLD)
    .bind(club_id(club))
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn ai_club_renews_a_good_expiring_player(pool: PgPool) {
    let mut squad = standard_squad();
    squad[14] = star();
    seed_world(&pool, &[squad], &[HIGH_WAGE_BUDGET]).await;

    let (_session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    let body = result(request(&pool, "world.ai_contracts", contracts_args(&token, None)).await);
    let renewals = body["renewals"].as_array().unwrap();
    assert_eq!(renewals.len(), 1, "{body:?}");
    assert!(body["releases"].as_array().unwrap().is_empty(), "{body:?}");
    assert_eq!(body["clubs_changed"], json!(1));

    let renewal = &renewals[0];
    assert_eq!(renewal["club_id"], json!(club_id(0)));
    assert_eq!(renewal["player_id"], json!(player_id(0, 14)));
    assert_eq!(renewal["old_wage_cents"], json!(SEED_WAGE));
    assert_eq!(renewal["new_wage_cents"], json!(6_480_000_000_i64));
    assert_eq!(renewal["old_years_remaining"], json!(1));
    let new_years = renewal["new_years_remaining"].as_i64().unwrap();
    assert!((1..=4).contains(&new_years), "{body:?}");

    let (wage, years, active) = contract_row(&pool, 0, 14).await;
    assert_eq!(wage, 6_480_000_000);
    assert_eq!(i64::from(years), new_years);
    assert!(active);
    assert_eq!(squad_size(&pool, 0).await, 18);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn ai_club_releases_a_low_ability_veteran(pool: PgPool) {
    let mut squad = standard_squad();
    squad[2] = veteran();
    seed_world(&pool, &[squad], &[HIGH_WAGE_BUDGET]).await;

    let (_session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    let body = result(request(&pool, "world.ai_contracts", contracts_args(&token, None)).await);
    assert!(body["renewals"].as_array().unwrap().is_empty(), "{body:?}");
    let releases = body["releases"].as_array().unwrap();
    assert_eq!(releases.len(), 1, "{body:?}");
    assert_eq!(releases[0]["club_id"], json!(club_id(0)));
    assert_eq!(releases[0]["player_id"], json!(player_id(0, 2)));
    assert_eq!(releases[0]["old_wage_cents"], json!(SEED_WAGE));
    assert_eq!(releases[0]["old_years_remaining"], json!(1));
    assert_eq!(body["clubs_changed"], json!(1));

    let (_, _, active) = contract_row(&pool, 0, 2).await;
    assert!(!active);
    assert_eq!(squad_size(&pool, 0).await, 17);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn release_never_drops_below_the_squad_floor(pool: PgPool) {
    // 16 players: 2 GK, 6 DEF, 4 MID, 4 FWD.
    const MINIMAL: [&str; 16] = [
        "goalkeeper",
        "goalkeeper",
        "defender",
        "defender",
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
        "forward",
        "forward",
    ];
    let mut squad: Vec<PlayerSeed> = MINIMAL.iter().map(|position| normal(position)).collect();
    squad[2] = veteran();
    seed_world(&pool, &[squad], &[HIGH_WAGE_BUDGET]).await;

    let (_session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    let body = result(request(&pool, "world.ai_contracts", contracts_args(&token, None)).await);
    assert!(body["releases"].as_array().unwrap().is_empty(), "{body:?}");
    assert_eq!(body["clubs_changed"], json!(0));

    let (_, years, active) = contract_row(&pool, 0, 2).await;
    assert_eq!(years, 1);
    assert!(active);
    assert_eq!(squad_size(&pool, 0).await, 16);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn human_club_is_untouched(pool: PgPool) {
    let mut human_squad = standard_squad();
    human_squad[2] = veteran();
    let mut ai_squad = standard_squad();
    ai_squad[14] = star();
    seed_world(&pool, &[human_squad, ai_squad], &[HIGH_WAGE_BUDGET; 2]).await;

    let (session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    assign_human_seat(&pool, &session_id, 0).await;
    acquire_host(&pool, &token).await;

    let body = result(request(&pool, "world.ai_contracts", contracts_args(&token, None)).await);
    let renewals = body["renewals"].as_array().unwrap();
    assert_eq!(renewals.len(), 1, "{body:?}");
    assert_eq!(renewals[0]["club_id"], json!(club_id(1)));
    assert!(body["releases"].as_array().unwrap().is_empty(), "{body:?}");
    assert_eq!(body["clubs_changed"], json!(1));

    // The human veteran keeps its expiring contract.
    let (_, human_years, human_active) = contract_row(&pool, 0, 2).await;
    assert_eq!(human_years, 1);
    assert!(human_active);

    let (_, ai_years, ai_active) = contract_row(&pool, 1, 14).await;
    assert!(ai_years > 1);
    assert!(ai_active);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn wage_budget_prevents_renewals(pool: PgPool) {
    let mut squad = standard_squad();
    squad[14] = star();
    // Exactly the current wage bill: the higher renewal wage does not fit.
    let wage_budget = 18 * SEED_WAGE;
    seed_world(&pool, &[squad], &[wage_budget]).await;

    let (_session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    let body = result(request(&pool, "world.ai_contracts", contracts_args(&token, None)).await);
    assert!(body["renewals"].as_array().unwrap().is_empty(), "{body:?}");
    assert!(body["releases"].as_array().unwrap().is_empty(), "{body:?}");
    assert_eq!(body["clubs_changed"], json!(0));

    let (wage, years, active) = contract_row(&pool, 0, 14).await;
    assert_eq!(wage, SEED_WAGE);
    assert_eq!(years, 1);
    assert!(active);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn max_moves_limits_contract_moves(pool: PgPool) {
    let mut first = standard_squad();
    first[14] = star();
    let mut second = standard_squad();
    second[14] = star();
    seed_world(&pool, &[first, second], &[HIGH_WAGE_BUDGET; 2]).await;

    let (_session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    let body = result(request(&pool, "world.ai_contracts", contracts_args(&token, Some(1))).await);
    let renewals = body["renewals"].as_array().unwrap();
    assert_eq!(renewals.len(), 1, "{body:?}");
    assert_eq!(renewals[0]["club_id"], json!(club_id(0)));
    assert_eq!(body["clubs_changed"], json!(1));

    assert!(contract_row(&pool, 0, 14).await.1 > 1);
    assert_eq!(contract_row(&pool, 1, 14).await.1, 1);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn non_host_token_is_rejected(pool: PgPool) {
    seed_world(&pool, &[standard_squad()], &[HIGH_WAGE_BUDGET]).await;
    let (_host_session, host_token) = login(&pool, "Memo", "caballo-verde-1").await;
    let (_other_session, other_token) = login(&pool, "Beto", "caballo-verde-2").await;

    // No lease yet.
    let body = request(
        &pool,
        "world.ai_contracts",
        contracts_args(&other_token, None),
    )
    .await;
    assert_eq!(error_code(body), "unauthorized");

    // Lease held by someone else.
    acquire_host(&pool, &host_token).await;
    let body = request(
        &pool,
        "world.ai_contracts",
        contracts_args(&other_token, None),
    )
    .await;
    assert_eq!(error_code(body), "lease_held");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn max_moves_out_of_range_is_invalid_args(pool: PgPool) {
    seed_world(&pool, &[standard_squad()], &[HIGH_WAGE_BUDGET]).await;
    let (_session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    for value in [0, 51] {
        let body = request(
            &pool,
            "world.ai_contracts",
            contracts_args(&token, Some(value)),
        )
        .await;
        assert_eq!(error_code(body), "invalid_args");
    }
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn unknown_world_is_not_found(pool: PgPool) {
    let (_session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;

    let body = request(
        &pool,
        "world.ai_contracts",
        json!({ "world_id": WORLD, "season_id": SEASON, "token": token }),
    )
    .await;
    assert_eq!(error_code(body), "not_found");
}

#[tokio::test]
async fn ai_contracts_without_database_returns_database_unavailable() {
    let line = json!({
        "protocol": 0,
        "id": ID,
        "type": "request",
        "body": {
            "name": "world.ai_contracts",
            "args": {
                "world_id": WORLD,
                "season_id": SEASON,
                "token": "whatever"
            }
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
