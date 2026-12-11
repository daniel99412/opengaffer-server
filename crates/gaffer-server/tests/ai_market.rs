//! `world.ai_market`, exercised against a real PostgreSQL database.

use chrono::NaiveDate;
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
const CLUB_WAGE_BUDGET: i64 = 500_000_000_000;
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

/// Weak squad: 2 GK, 6 DEF, 5 MID, 3 FWD (16 players, below 18).
const WEAK: [&str; 16] = [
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
    "midfielder",
    "forward",
    "forward",
    "forward",
];

/// One goalkeeper only, but a full 18-player squad.
const ONE_KEEPER: [&str; 18] = [
    "goalkeeper",
    "defender",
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

/// Squad at the 26-player cap: 2 GK, 8 DEF, 8 MID, 8 FWD.
const FULL: [&str; 26] = [
    "goalkeeper",
    "goalkeeper",
    "defender",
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
    "midfielder",
    "midfielder",
    "midfielder",
    "forward",
    "forward",
    "forward",
    "forward",
    "forward",
    "forward",
    "forward",
    "forward",
];

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 1, day).unwrap()
}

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

fn free_agent_id(n: usize) -> String {
    id('P', 9_000 + n)
}

struct ClubSeed<'a> {
    positions: &'a [&'a str],
    ability: i16,
    budget: i64,
    wage_budget: i64,
}

async fn seed_world(pool: &PgPool, seeds: &[ClubSeed<'_>]) {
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

    for (index, seed) in seeds.iter().enumerate() {
        db.insert_club(
            WORLD,
            &NewClub {
                id: club_id(index),
                name: format!("Club {index}"),
                short_name: format!("C{index}"),
                budget_cents: seed.budget,
                wage_budget_cents: seed.wage_budget,
                reputation: 50,
            },
        )
        .await
        .unwrap();

        for (slot, role) in seed.positions.iter().enumerate() {
            let player = player_id(index, slot);
            db.insert_player(
                WORLD,
                &NewPlayer {
                    id: player.clone(),
                    name: format!("Player {index}-{slot}"),
                    birth_date: date(1),
                    position: (*role).to_owned(),
                    ability: seed.ability,
                    potential: 90,
                },
            )
            .await
            .unwrap();
            db.insert_contract(
                WORLD,
                &NewContract {
                    id: contract_id(index, slot),
                    player_id: player,
                    club_id: club_id(index),
                    wage_cents: SEED_WAGE,
                    years_remaining: 2,
                    signed_on: date(1),
                    expires_on: date(28),
                    active: true,
                },
            )
            .await
            .unwrap();
        }
    }

    db.ensure_seats_for_world(WORLD).await.unwrap();
}

fn seed(positions: &'static [&'static str], ability: i16) -> ClubSeed<'static> {
    ClubSeed {
        positions,
        ability,
        budget: CLUB_BUDGET,
        wage_budget: CLUB_WAGE_BUDGET,
    }
}

async fn add_free_agent(pool: &PgPool, n: usize, position: &str, ability: i16) {
    let db = Database::from_pool(pool.clone());
    db.insert_player(
        WORLD,
        &NewPlayer {
            id: free_agent_id(n),
            name: format!("Free {n}"),
            birth_date: date(1),
            position: position.to_owned(),
            ability,
            potential: 90,
        },
    )
    .await
    .unwrap();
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

fn market_args(token: &str, max_moves: Option<i64>) -> Value {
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

async fn transfer_count(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM world.transfers WHERE world_id = $1")
        .bind(WORLD)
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

async fn keeper_count(pool: &PgPool, club: usize) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM world.contracts contract
         JOIN world.players player
           ON player.world_id = contract.world_id
          AND player.id = contract.player_id
         WHERE contract.world_id = $1 AND contract.club_id = $2 AND contract.active
           AND player.\"position\" = 'goalkeeper'",
    )
    .bind(WORLD)
    .bind(club_id(club))
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn club_budget(pool: &PgPool, club: usize) -> i64 {
    sqlx::query_scalar("SELECT budget_cents FROM world.clubs WHERE world_id = $1 AND id = $2")
        .bind(WORLD)
        .bind(club_id(club))
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn active_contract_at(pool: &PgPool, player: &str) -> Option<String> {
    sqlx::query_scalar(
        "SELECT club_id FROM world.contracts
         WHERE world_id = $1 AND player_id = $2 AND active",
    )
    .bind(WORLD)
    .bind(player)
    .fetch_optional(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn ai_club_with_weak_squad_signs_a_free_agent(pool: PgPool) {
    seed_world(
        &pool,
        &[seed(&WEAK, 60), seed(&HEALTHY, 90), seed(&HEALTHY, 90)],
    )
    .await;
    add_free_agent(&pool, 1, "forward", 80).await;

    let (_session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    let body = result(request(&pool, "world.ai_market", market_args(&token, Some(1))).await);
    let moves = body["moves"].as_array().unwrap();
    assert_eq!(moves.len(), 1, "{body:?}");

    let movement = &moves[0];
    assert_eq!(movement["club_id"], json!(club_id(0)));
    assert_eq!(movement["player_id"], json!(free_agent_id(1)));
    assert_eq!(movement["from_club_id"], Value::Null);
    assert_eq!(movement["fee_cents"], json!(0));
    assert_eq!(movement["reason"], json!("small squad"));
    assert_eq!(body["clubs_changed"], json!(1));

    assert_eq!(squad_size(&pool, 0).await, 17);
    assert_eq!(
        active_contract_at(&pool, &free_agent_id(1)).await,
        Some(club_id(0))
    );
    assert_eq!(transfer_count(&pool).await, 1);
    // Free agents cost no transfer fee, so the budget is untouched.
    assert_eq!(club_budget(&pool, 0).await, CLUB_BUDGET);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn ai_club_with_too_few_keepers_signs_a_goalkeeper(pool: PgPool) {
    seed_world(
        &pool,
        &[
            seed(&ONE_KEEPER, 60),
            seed(&HEALTHY, 90),
            seed(&HEALTHY, 90),
        ],
    )
    .await;
    add_free_agent(&pool, 1, "goalkeeper", 80).await;

    let (_session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    let body = result(request(&pool, "world.ai_market", market_args(&token, Some(1))).await);
    let moves = body["moves"].as_array().unwrap();
    assert_eq!(moves.len(), 1, "{body:?}");
    assert_eq!(moves[0]["club_id"], json!(club_id(0)));
    assert_eq!(moves[0]["player_id"], json!(free_agent_id(1)));
    assert_eq!(moves[0]["reason"], json!("goalkeeper shortage"));
    assert_eq!(moves[0]["from_club_id"], Value::Null);

    assert_eq!(keeper_count(&pool, 0).await, 2);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn human_club_is_untouched(pool: PgPool) {
    seed_world(
        &pool,
        &[seed(&WEAK, 60), seed(&HEALTHY, 90), seed(&HEALTHY, 90)],
    )
    .await;
    add_free_agent(&pool, 1, "forward", 80).await;

    let (session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    assign_human_seat(&pool, &session_id, 0).await;
    acquire_host(&pool, &token).await;

    let body = result(request(&pool, "world.ai_market", market_args(&token, None)).await);
    assert_eq!(body["moves"].as_array().unwrap().len(), 0, "{body:?}");
    assert_eq!(body["clubs_changed"], json!(0));
    assert_eq!(squad_size(&pool, 0).await, 16);
    assert_eq!(transfer_count(&pool).await, 0);
    assert_eq!(active_contract_at(&pool, &free_agent_id(1)).await, None);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn wage_budget_prevents_moves(pool: PgPool) {
    let broke = ClubSeed {
        positions: &WEAK,
        ability: 60,
        budget: CLUB_BUDGET,
        // Exactly the seeded wage bill: zero room.
        wage_budget: 16 * SEED_WAGE,
    };
    seed_world(&pool, &[broke, seed(&HEALTHY, 90), seed(&HEALTHY, 90)]).await;
    add_free_agent(&pool, 1, "forward", 80).await;

    let (_session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    let body = result(request(&pool, "world.ai_market", market_args(&token, Some(1))).await);
    assert_eq!(body["moves"].as_array().unwrap().len(), 0, "{body:?}");
    assert_eq!(transfer_count(&pool).await, 0);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn squad_cap_prevents_moves(pool: PgPool) {
    seed_world(
        &pool,
        &[seed(&FULL, 60), seed(&HEALTHY, 90), seed(&HEALTHY, 90)],
    )
    .await;
    add_free_agent(&pool, 1, "forward", 80).await;

    let (_session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    let body = result(request(&pool, "world.ai_market", market_args(&token, Some(1))).await);
    assert_eq!(body["moves"].as_array().unwrap().len(), 0, "{body:?}");
    assert_eq!(squad_size(&pool, 0).await, 26);
    assert_eq!(transfer_count(&pool).await, 0);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn max_moves_limits_moves(pool: PgPool) {
    seed_world(
        &pool,
        &[
            seed(&WEAK, 60),
            seed(&WEAK, 60),
            seed(&WEAK, 60),
            seed(&WEAK, 60),
            seed(&HEALTHY, 90),
        ],
    )
    .await;
    for n in 0..6 {
        add_free_agent(&pool, n, "forward", 80 + n as i16).await;
    }

    let (_session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    let body = result(request(&pool, "world.ai_market", market_args(&token, Some(2))).await);
    let moves = body["moves"].as_array().unwrap();
    assert_eq!(moves.len(), 2, "{body:?}");
    assert_eq!(body["clubs_changed"], json!(2));
    assert_eq!(moves[0]["club_id"], json!(club_id(0)));
    assert_eq!(moves[1]["club_id"], json!(club_id(1)));
    assert_eq!(transfer_count(&pool).await, 2);

    // Default is three moves. The first two clubs signed one player each and
    // are still below the healthy squad size, so they can sign again.
    let body = result(request(&pool, "world.ai_market", market_args(&token, None)).await);
    assert_eq!(body["moves"].as_array().unwrap().len(), 3, "{body:?}");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn ai_club_can_buy_a_surplus_goalkeeper_from_another_ai_club(pool: PgPool) {
    // Seller: 3 GK, 7 DEF, 5 MID, 4 FWD = 19 players (healthy surplus).
    const SELLER: [&str; 19] = [
        "goalkeeper",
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
    seed_world(
        &pool,
        &[seed(&ONE_KEEPER, 60), seed(&SELLER, 80), seed(&HEALTHY, 90)],
    )
    .await;

    let (_session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    let buyer_budget_before = club_budget(&pool, 0).await;
    let seller_budget_before = club_budget(&pool, 1).await;

    let body = result(request(&pool, "world.ai_market", market_args(&token, Some(1))).await);
    let moves = body["moves"].as_array().unwrap();
    assert_eq!(moves.len(), 1, "{body:?}");
    assert_eq!(moves[0]["club_id"], json!(club_id(0)));
    assert_eq!(moves[0]["from_club_id"], json!(club_id(1)));
    assert_eq!(moves[0]["reason"], json!("goalkeeper shortage"));
    assert_eq!(body["clubs_changed"], json!(2));

    let fee = moves[0]["fee_cents"].as_i64().unwrap();
    assert!(fee > 0);
    assert_eq!(club_budget(&pool, 0).await, buyer_budget_before - fee);
    assert_eq!(club_budget(&pool, 1).await, seller_budget_before + fee);
    assert_eq!(squad_size(&pool, 0).await, 19);
    assert_eq!(squad_size(&pool, 1).await, 18);
    assert_eq!(keeper_count(&pool, 1).await, 2);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn ai_club_never_sells_below_keeper_minimum(pool: PgPool) {
    // Seller: 19 players but only 2 GK, so its keepers are not surplus.
    const SELLER: [&str; 19] = [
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
        "forward",
    ];
    seed_world(
        &pool,
        &[seed(&ONE_KEEPER, 60), seed(&SELLER, 80), seed(&HEALTHY, 90)],
    )
    .await;

    let (_session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    let body = result(request(&pool, "world.ai_market", market_args(&token, Some(1))).await);
    assert_eq!(body["moves"].as_array().unwrap().len(), 0, "{body:?}");
    assert_eq!(keeper_count(&pool, 1).await, 2);
    assert_eq!(transfer_count(&pool).await, 0);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn max_moves_out_of_range_is_invalid_args(pool: PgPool) {
    seed_world(&pool, &[seed(&HEALTHY, 90)]).await;
    let (_session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    for value in [0, 51] {
        let body = request(&pool, "world.ai_market", market_args(&token, Some(value))).await;
        assert_eq!(error_code(body), "invalid_args");
    }
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn non_host_token_is_rejected(pool: PgPool) {
    seed_world(&pool, &[seed(&HEALTHY, 90)]).await;
    let (_host_session, host_token) = login(&pool, "Memo", "caballo-verde-1").await;
    let (_other_session, other_token) = login(&pool, "Beto", "caballo-verde-2").await;

    // No lease yet.
    let body = request(&pool, "world.ai_market", market_args(&other_token, None)).await;
    assert_eq!(error_code(body), "unauthorized");

    // Lease held by someone else.
    acquire_host(&pool, &host_token).await;
    let body = request(&pool, "world.ai_market", market_args(&other_token, None)).await;
    assert_eq!(error_code(body), "lease_held");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn fresh_catalog_world_market_uses_catalog_wages_and_stays_under_the_ceiling(pool: PgPool) {
    // A fresh catalog world only has the 25% wage headroom `world.create`
    // guarantees, yet the AI market must still find legal moves and pay the
    // catalog senior scale (`ability² * 800_000` cents), not the old demo scale.
    const CENTS_PER_ABILITY_SQUARED: i64 = 800_000;

    let (_session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    let created = result(
        request(
            &pool,
            "world.create",
            json!({ "name": "Mercado catalogado", "seed": 7, "token": &token }),
        )
        .await,
    );
    let world_id = created["world_id"].as_str().expect("world_id").to_owned();
    let season_id = created["season_id"].as_str().expect("season_id").to_owned();

    let body = result(
        request(
            &pool,
            "world.ai_market",
            json!({ "world_id": &world_id, "season_id": &season_id, "token": &token }),
        )
        .await,
    );
    let moves = body["moves"].as_array().expect("moves array");
    assert!(
        !moves.is_empty(),
        "a fresh catalog world must still allow AI moves, got {body:?}"
    );

    for movement in moves {
        let player_id = movement["player_id"].as_str().expect("player_id");
        let club_id = movement["club_id"].as_str().expect("club_id");

        let (ability, wage): (i16, i64) = sqlx::query_as(
            "SELECT player.ability, contract.wage_cents
             FROM world.contracts contract
             JOIN world.players player
               ON player.world_id = contract.world_id
              AND player.id = contract.player_id
             WHERE contract.world_id = $1 AND contract.player_id = $2 AND contract.active",
        )
        .bind(&world_id)
        .bind(player_id)
        .fetch_one(&pool)
        .await
        .expect("the moved player keeps an active contract");

        let expected = i64::from(ability) * i64::from(ability) * CENTS_PER_ABILITY_SQUARED;
        assert_eq!(
            wage, expected,
            "{player_id} (ability {ability}) signed off the catalog wage scale"
        );

        let (bill, ceiling): (i64, i64) = sqlx::query_as(
            "SELECT COALESCE(SUM(contract.wage_cents), 0)::bigint,
                    (SELECT wage_budget_cents FROM world.clubs
                     WHERE world_id = $1 AND id = $2)
             FROM world.contracts contract
             WHERE contract.world_id = $1 AND contract.club_id = $2 AND contract.active",
        )
        .bind(&world_id)
        .bind(club_id)
        .fetch_one(&pool)
        .await
        .unwrap();

        assert!(
            bill <= ceiling,
            "buyer {club_id} ended at wage bill {bill} over its ceiling {ceiling}"
        );
    }
}

#[tokio::test]
async fn ai_market_without_database_returns_database_unavailable() {
    let line = json!({
        "protocol": 0,
        "id": ID,
        "type": "request",
        "body": {
            "name": "world.ai_market",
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
