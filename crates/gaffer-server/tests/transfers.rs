//! `transfers.sign`, exercised against a real PostgreSQL database.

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

/// Players per seeded club: 2 goalkeepers + 15 outfield players.
const SQUAD: usize = 17;
/// Seed index of the goalkeeper to sell (within a club).
const SELL_GK_SLOT: usize = 1;
/// Seed index of the forward to sell (within a club).
const SELL_FORWARD_SLOT: usize = 16;

const BUYER_BUDGET: i64 = 10_000_000;
const BUYER_WAGE_BUDGET: i64 = 120_000_000_000;
const SELLER_BUDGET: i64 = 2_000_000;
const SELLER_WAGE_BUDGET: i64 = 60_000_000_000;
/// Market wage for the seeded ability 65: `65² * 800_000`. Seeding contracts on
/// the live catalog scale keeps every legal signing at or above the floor.
const SEED_WAGE: i64 = 3_380_000_000;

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
    id('P', club * SQUAD + slot)
}

fn contract_id(club: usize, slot: usize) -> String {
    id('K', club * SQUAD + slot)
}

/// Positions seeded for every club, in slot order.
const POSITIONS: [&str; SQUAD] = [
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
    "forward",
];

const BUYER_INDEX: usize = 0;
const SELLER_INDEX: usize = 1;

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

fn sign_args(from_club_id: Option<&str>, player: &str, fee: i64, wage: i64, years: i64) -> Value {
    json!({
        "world_id": WORLD,
        "season_id": SEASON,
        "player_id": player,
        "to_club_id": club_id(BUYER_INDEX),
        "from_club_id": from_club_id,
        "fee_cents": fee,
        "wage_cents": wage,
        "years": years,
    })
}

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

    let clubs = [
        (
            BUYER_INDEX,
            BUYER_BUDGET,
            BUYER_WAGE_BUDGET,
            "Aguilas",
            "Agu",
        ),
        (
            SELLER_INDEX,
            SELLER_BUDGET,
            SELLER_WAGE_BUDGET,
            "Zorros",
            "Zor",
        ),
    ];
    for (index, budget, wage_budget, name, short_name) in clubs {
        db.insert_club(
            WORLD,
            &NewClub {
                id: club_id(index),
                name: name.to_owned(),
                short_name: short_name.to_owned(),
                budget_cents: budget,
                wage_budget_cents: wage_budget,
                reputation: 50,
            },
        )
        .await
        .unwrap();

        for (slot, role) in POSITIONS.iter().enumerate() {
            let player = player_id(index, slot);
            db.insert_player(
                WORLD,
                &NewPlayer {
                    id: player.clone(),
                    name: format!("Player {index}-{slot}"),
                    birth_date: date(1),
                    position: (*role).to_owned(),
                    ability: 65,
                    potential: 85,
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

/// Adds `count` extra contracted players to a club, used to hit the squad cap.
async fn add_extra_players(pool: &PgPool, club: usize, count: usize) {
    let db = Database::from_pool(pool.clone());
    for extra in 0..count {
        let n = 1000 + club * 100 + extra;
        let player = id('P', n);
        db.insert_player(
            WORLD,
            &NewPlayer {
                id: player.clone(),
                name: format!("Extra {n}"),
                birth_date: date(1),
                position: "defender".to_owned(),
                ability: 60,
                potential: 70,
            },
        )
        .await
        .unwrap();
        db.insert_contract(
            WORLD,
            &NewContract {
                id: id('K', n),
                player_id: player,
                club_id: club_id(club),
                wage_cents: SEED_WAGE,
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

async fn create_free_agent(pool: &PgPool) -> String {
    let db = Database::from_pool(pool.clone());
    let player = "01JB7Y6Q3M8ZC4R5T9V2K1X0FA".to_owned();
    db.insert_player(
        WORLD,
        &NewPlayer {
            id: player.clone(),
            name: "Free Agent".to_owned(),
            birth_date: date(1),
            position: "forward".to_owned(),
            ability: 65,
            potential: 80,
        },
    )
    .await
    .unwrap();
    player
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

async fn assign_seat(pool: &PgPool, session_id: &str, club: usize) {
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

async fn transfer_count(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM world.transfers WHERE world_id = $1")
        .bind(WORLD)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn paid_transfer_moves_player_and_updates_budgets(pool: PgPool) {
    seed(&pool).await;
    let (session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    assign_seat(&pool, &session_id, BUYER_INDEX).await;

    let player = player_id(SELLER_INDEX, SELL_FORWARD_SLOT);
    let mut args = sign_args(
        Some(&club_id(SELLER_INDEX)),
        &player,
        1_000_000,
        SEED_WAGE,
        3,
    );
    args["token"] = json!(token);

    let body = result(request(&pool, "transfers.sign", args).await);

    assert_eq!(body["transfer"]["player_id"], player);
    assert_eq!(body["transfer"]["from_club_id"], club_id(SELLER_INDEX));
    assert_eq!(body["transfer"]["to_club_id"], club_id(BUYER_INDEX));
    assert_eq!(body["transfer"]["fee_cents"], 1_000_000);
    assert_eq!(body["transfer"]["wage_cents"], SEED_WAGE);
    assert!(body["transfer"]["id"].is_string());

    assert_eq!(body["buyer"]["club_id"], club_id(BUYER_INDEX));
    assert_eq!(body["buyer"]["budget_cents"], BUYER_BUDGET - 1_000_000);
    assert_eq!(body["seller"]["club_id"], club_id(SELLER_INDEX));
    assert_eq!(body["seller"]["budget_cents"], SELLER_BUDGET + 1_000_000);

    assert_eq!(body["contract"]["club_id"], club_id(BUYER_INDEX));
    assert_eq!(body["contract"]["wage_cents"], SEED_WAGE);
    assert_eq!(body["contract"]["years_remaining"], 3);
    assert_eq!(body["contract"]["active"], true);

    let old_active: bool =
        sqlx::query_scalar("SELECT active FROM world.contracts WHERE world_id = $1 AND id = $2")
            .bind(WORLD)
            .bind(contract_id(SELLER_INDEX, SELL_FORWARD_SLOT))
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!old_active, "seller contract must be deactivated");

    let active_at_buyer: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM world.contracts
         WHERE world_id = $1 AND player_id = $2 AND club_id = $3 AND active",
    )
    .bind(WORLD)
    .bind(&player)
    .bind(club_id(BUYER_INDEX))
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(active_at_buyer, 1);

    assert_eq!(transfer_count(&pool).await, 1);

    let buyer_budget: i64 =
        sqlx::query_scalar("SELECT budget_cents FROM world.clubs WHERE world_id = $1 AND id = $2")
            .bind(WORLD)
            .bind(club_id(BUYER_INDEX))
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(buyer_budget, BUYER_BUDGET - 1_000_000);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn free_agent_signing_records_null_seller(pool: PgPool) {
    seed(&pool).await;
    let (session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    assign_seat(&pool, &session_id, BUYER_INDEX).await;
    let player = create_free_agent(&pool).await;

    let mut args = sign_args(None, &player, 0, SEED_WAGE, 2);
    args["token"] = json!(token);

    let body = result(request(&pool, "transfers.sign", args).await);

    assert_eq!(body["transfer"]["from_club_id"], Value::Null);
    assert_eq!(body["seller"], Value::Null);
    assert_eq!(body["buyer"]["budget_cents"], BUYER_BUDGET);
    assert_eq!(body["contract"]["club_id"], club_id(BUYER_INDEX));
    assert_eq!(body["contract"]["active"], true);

    let active: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM world.contracts
         WHERE world_id = $1 AND player_id = $2 AND club_id = $3 AND active",
    )
    .bind(WORLD)
    .bind(&player)
    .bind(club_id(BUYER_INDEX))
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(active, 1);
    assert_eq!(transfer_count(&pool).await, 1);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn free_agent_below_market_wage_is_rejected(pool: PgPool) {
    seed(&pool).await;
    let (session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    assign_seat(&pool, &session_id, BUYER_INDEX).await;
    let player = create_free_agent(&pool).await;

    // One cent below the deterministic market wage (ability 65 -> 65² * 800_000).
    let mut args = sign_args(None, &player, 0, SEED_WAGE - 1, 2);
    args["token"] = json!(token.clone());

    let code = error_code(request(&pool, "transfers.sign", args).await);
    assert_eq!(code, "invalid_args");
    assert_eq!(transfer_count(&pool).await, 0);

    // Exactly the market wage is accepted.
    let mut args = sign_args(None, &player, 0, SEED_WAGE, 2);
    args["token"] = json!(token);

    let body = result(request(&pool, "transfers.sign", args).await);
    assert_eq!(body["contract"]["wage_cents"], SEED_WAGE);
    assert_eq!(transfer_count(&pool).await, 1);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn contracted_player_below_market_wage_is_rejected(pool: PgPool) {
    seed(&pool).await;
    let (session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    assign_seat(&pool, &session_id, BUYER_INDEX).await;

    let player = player_id(SELLER_INDEX, SELL_FORWARD_SLOT);
    let mut args = sign_args(Some(&club_id(SELLER_INDEX)), &player, 0, SEED_WAGE - 1, 2);
    args["token"] = json!(token);

    let code = error_code(request(&pool, "transfers.sign", args).await);
    assert_eq!(code, "invalid_args");
    assert_eq!(transfer_count(&pool).await, 0);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn fee_above_budget_is_rejected(pool: PgPool) {
    seed(&pool).await;
    let (session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    assign_seat(&pool, &session_id, BUYER_INDEX).await;

    let player = player_id(SELLER_INDEX, SELL_FORWARD_SLOT);
    let mut args = sign_args(
        Some(&club_id(SELLER_INDEX)),
        &player,
        BUYER_BUDGET + 1,
        SEED_WAGE,
        2,
    );
    args["token"] = json!(token);

    let code = error_code(request(&pool, "transfers.sign", args).await);
    assert_eq!(code, "budget_exceeded");
    assert_eq!(transfer_count(&pool).await, 0);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn wage_above_wage_budget_is_rejected(pool: PgPool) {
    seed(&pool).await;
    let (session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    assign_seat(&pool, &session_id, BUYER_INDEX).await;

    // Seed wage bill is SQUAD * SEED_WAGE; ask for one cent more than the room.
    let bill = (SQUAD as i64) * SEED_WAGE;
    let wage = BUYER_WAGE_BUDGET - bill + 1;

    let player = player_id(SELLER_INDEX, SELL_FORWARD_SLOT);
    let mut args = sign_args(Some(&club_id(SELLER_INDEX)), &player, 0, wage, 2);
    args["token"] = json!(token);

    let code = error_code(request(&pool, "transfers.sign", args).await);
    assert_eq!(code, "budget_exceeded");
    assert_eq!(transfer_count(&pool).await, 0);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn buyer_squad_cap_is_enforced(pool: PgPool) {
    seed(&pool).await;
    let (session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    assign_seat(&pool, &session_id, BUYER_INDEX).await;

    // Seed squad is 17; 9 more reaches the 26 cap.
    add_extra_players(&pool, BUYER_INDEX, 9).await;

    let player = player_id(SELLER_INDEX, SELL_FORWARD_SLOT);
    let mut args = sign_args(
        Some(&club_id(SELLER_INDEX)),
        &player,
        1_000_000,
        SEED_WAGE,
        2,
    );
    args["token"] = json!(token);

    let code = error_code(request(&pool, "transfers.sign", args).await);
    assert_eq!(code, "squad_limit");
    assert_eq!(transfer_count(&pool).await, 0);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn seller_goalkeeper_minimum_is_enforced(pool: PgPool) {
    seed(&pool).await;
    let (session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    assign_seat(&pool, &session_id, BUYER_INDEX).await;

    // The seller has exactly two goalkeepers, so selling one leaves one.
    let player = player_id(SELLER_INDEX, SELL_GK_SLOT);
    let mut args = sign_args(Some(&club_id(SELLER_INDEX)), &player, 500_000, SEED_WAGE, 2);
    args["token"] = json!(token);

    let code = error_code(request(&pool, "transfers.sign", args).await);
    assert_eq!(code, "squad_limit");
    assert_eq!(transfer_count(&pool).await, 0);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn signing_without_the_seat_or_lease_is_not_your_club(pool: PgPool) {
    seed(&pool).await;
    let (owner_session, owner_token) = login(&pool, "Memo", "caballo-verde-1").await;
    assign_seat(&pool, &owner_session, BUYER_INDEX).await;
    acquire_host(&pool, &owner_token).await;

    let (_other_session, other_token) = login(&pool, "Beto", "caballo-azul-2").await;
    let player = player_id(SELLER_INDEX, SELL_FORWARD_SLOT);
    let mut args = sign_args(
        Some(&club_id(SELLER_INDEX)),
        &player,
        1_000_000,
        SEED_WAGE,
        2,
    );
    args["token"] = json!(other_token);

    let code = error_code(request(&pool, "transfers.sign", args).await);
    assert_eq!(code, "not_your_club");
    assert_eq!(transfer_count(&pool).await, 0);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn signing_without_seat_or_lease_requires_a_lease(pool: PgPool) {
    seed(&pool).await;
    let (_session, token) = login(&pool, "Memo", "caballo-verde-1").await;

    let player = player_id(SELLER_INDEX, SELL_FORWARD_SLOT);
    let mut args = sign_args(
        Some(&club_id(SELLER_INDEX)),
        &player,
        1_000_000,
        SEED_WAGE,
        2,
    );
    args["token"] = json!(token);

    let code = error_code(request(&pool, "transfers.sign", args).await);
    assert_eq!(code, "lease_required");
    assert_eq!(transfer_count(&pool).await, 0);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn host_lease_owner_can_sign_without_a_seat(pool: PgPool) {
    seed(&pool).await;
    let (_session, token) = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    let player = player_id(SELLER_INDEX, SELL_FORWARD_SLOT);
    let mut args = sign_args(
        Some(&club_id(SELLER_INDEX)),
        &player,
        1_000_000,
        SEED_WAGE,
        2,
    );
    args["token"] = json!(token);

    let body = result(request(&pool, "transfers.sign", args).await);
    assert_eq!(body["transfer"]["to_club_id"], club_id(BUYER_INDEX));
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn missing_token_is_unauthorized(pool: PgPool) {
    seed(&pool).await;
    let (session_id, _token) = login(&pool, "Memo", "caballo-verde-1").await;
    assign_seat(&pool, &session_id, BUYER_INDEX).await;

    let player = player_id(SELLER_INDEX, SELL_FORWARD_SLOT);
    let args = sign_args(
        Some(&club_id(SELLER_INDEX)),
        &player,
        1_000_000,
        SEED_WAGE,
        2,
    );

    let code = error_code(request(&pool, "transfers.sign", args).await);
    assert_eq!(code, "unauthorized");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn same_club_is_rejected(pool: PgPool) {
    seed(&pool).await;
    let (session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    assign_seat(&pool, &session_id, BUYER_INDEX).await;

    let player = player_id(BUYER_INDEX, SELL_FORWARD_SLOT);
    let mut args = sign_args(
        Some(&club_id(BUYER_INDEX)),
        &player,
        1_000_000,
        SEED_WAGE,
        2,
    );
    args["token"] = json!(token);

    let code = error_code(request(&pool, "transfers.sign", args).await);
    assert_eq!(code, "same_club");
    assert_eq!(transfer_count(&pool).await, 0);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn player_not_at_from_club_is_free_agent_mismatch(pool: PgPool) {
    seed(&pool).await;
    let (session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    assign_seat(&pool, &session_id, BUYER_INDEX).await;

    // The player is contracted to the buyer, but we claim the seller owns him.
    let player = player_id(BUYER_INDEX, SELL_FORWARD_SLOT);
    let mut args = sign_args(
        Some(&club_id(SELLER_INDEX)),
        &player,
        1_000_000,
        SEED_WAGE,
        2,
    );
    args["token"] = json!(token);
    let code = error_code(request(&pool, "transfers.sign", args).await);
    assert_eq!(code, "free_agent_mismatch");

    // Declaring a free agent while the player is actually under contract.
    let contracted = player_id(SELLER_INDEX, SELL_FORWARD_SLOT);
    let mut args = sign_args(None, &contracted, 0, SEED_WAGE, 2);
    args["token"] = json!(token);
    let code = error_code(request(&pool, "transfers.sign", args).await);
    assert_eq!(code, "free_agent_mismatch");

    assert_eq!(transfer_count(&pool).await, 0);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn missing_or_out_of_range_arguments_are_invalid_args(pool: PgPool) {
    seed(&pool).await;
    let (session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    assign_seat(&pool, &session_id, BUYER_INDEX).await;

    let player = player_id(SELLER_INDEX, SELL_FORWARD_SLOT);

    // Missing required argument.
    let mut args = sign_args(Some(&club_id(SELLER_INDEX)), &player, 0, 100_000, 2);
    args["token"] = json!(token);
    args.as_object_mut().unwrap().remove("fee_cents");
    let code = error_code(request(&pool, "transfers.sign", args).await);
    assert_eq!(code, "invalid_args");

    // Years outside 1..=5.
    let mut args = sign_args(Some(&club_id(SELLER_INDEX)), &player, 0, 100_000, 6);
    args["token"] = json!(token);
    let code = error_code(request(&pool, "transfers.sign", args).await);
    assert_eq!(code, "invalid_args");

    // Non-positive wage.
    let mut args = sign_args(Some(&club_id(SELLER_INDEX)), &player, 0, 0, 2);
    args["token"] = json!(token);
    let code = error_code(request(&pool, "transfers.sign", args).await);
    assert_eq!(code, "invalid_args");

    // Negative fee.
    let mut args = sign_args(Some(&club_id(SELLER_INDEX)), &player, -1, 100_000, 2);
    args["token"] = json!(token);
    let code = error_code(request(&pool, "transfers.sign", args).await);
    assert_eq!(code, "invalid_args");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn unknown_player_or_club_is_not_found(pool: PgPool) {
    seed(&pool).await;
    let (session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    assign_seat(&pool, &session_id, BUYER_INDEX).await;

    let unknown = "01JB7Y6Q3M8ZC4R5T9V2K1X0ZZ";
    let mut args = sign_args(Some(&club_id(SELLER_INDEX)), unknown, 0, 100_000, 2);
    args["token"] = json!(token);
    let code = error_code(request(&pool, "transfers.sign", args).await);
    assert_eq!(code, "not_found");

    let player = player_id(SELLER_INDEX, SELL_FORWARD_SLOT);
    let mut args = sign_args(Some(unknown), &player, 0, 100_000, 2);
    args["token"] = json!(token);
    let code = error_code(request(&pool, "transfers.sign", args).await);
    assert_eq!(code, "not_found");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn catalog_signing_uses_the_senior_wage_scale(pool: PgPool) {
    // A fresh catalog world ships senior wages at `ability² * 8_000` pesos, i.e.
    // `ability² * 800_000` cents. A signing must land on that same scale instead
    // of the old demo scale (which was ~132x cheaper) and must respect the
    // buyer's wage ceiling.
    const CENTS_PER_ABILITY_SQUARED: i64 = 800_000;

    let (_session, token) = login(&pool, "Memo", "caballo-verde-1").await;
    let created = result(
        request(
            &pool,
            "world.create",
            json!({ "name": "Mercado catalogado", "seed": 7, "token": &token }),
        )
        .await,
    );
    let world_id = created["world_id"].as_str().expect("world_id").to_owned();

    let club: String =
        sqlx::query_scalar("SELECT id FROM world.clubs WHERE world_id = $1 ORDER BY id LIMIT 1")
            .bind(&world_id)
            .fetch_one(&pool)
            .await
            .unwrap();

    // The buyer's strongest incumbent: the harshest wage the new deal could
    // exceed. Its wage is the catalog senior wage for its ability.
    let (incumbent_id, ability, incumbent_wage, position): (String, i16, i64, String) =
        sqlx::query_as(
            "SELECT player.id, player.ability, contract.wage_cents, player.\"position\"
             FROM world.players player
             JOIN world.contracts contract
               ON contract.world_id = player.world_id
              AND contract.player_id = player.id
             WHERE player.world_id = $1 AND contract.club_id = $2 AND contract.active
             ORDER BY player.ability DESC, player.id
             LIMIT 1",
        )
        .bind(&world_id)
        .bind(&club)
        .fetch_one(&pool)
        .await
        .unwrap();

    let market_wage = i64::from(ability) * i64::from(ability) * CENTS_PER_ABILITY_SQUARED;
    assert_eq!(
        incumbent_wage, market_wage,
        "incumbent {incumbent_id} is not on the catalog senior wage scale"
    );

    let wage_bill_before: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(wage_cents), 0)::bigint FROM world.contracts
         WHERE world_id = $1 AND club_id = $2 AND active",
    )
    .bind(&world_id)
    .bind(&club)
    .fetch_one(&pool)
    .await
    .unwrap();
    let wage_budget: i64 = sqlx::query_scalar(
        "SELECT wage_budget_cents FROM world.clubs WHERE world_id = $1 AND id = $2",
    )
    .bind(&world_id)
    .bind(&club)
    .fetch_one(&pool)
    .await
    .unwrap();

    // A free agent with the same ability as the incumbent: the market wage is
    // a fair deal, not a 100x discount.
    let free_agent = ulid::Ulid::new().to_string();
    let db = Database::from_pool(pool.clone());
    db.insert_player(
        &world_id,
        &NewPlayer {
            id: free_agent.clone(),
            name: "Agente de escala".to_owned(),
            birth_date: date(1),
            position,
            ability,
            potential: ability,
        },
    )
    .await
    .unwrap();

    let body = result(
        request(
            &pool,
            "transfers.sign",
            json!({
                "world_id": &world_id,
                "player_id": &free_agent,
                "to_club_id": &club,
                "fee_cents": 0,
                "wage_cents": market_wage,
                "years": 3,
                "token": &token,
            }),
        )
        .await,
    );

    let signed_wage = body["contract"]["wage_cents"].as_i64().expect("wage_cents");
    assert_eq!(signed_wage, market_wage);
    assert!(
        signed_wage * 2 >= incumbent_wage && incumbent_wage * 2 >= signed_wage,
        "signed wage {signed_wage} is not within 2x of incumbent wage {incumbent_wage}"
    );

    let wage_bill_after: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(wage_cents), 0)::bigint FROM world.contracts
         WHERE world_id = $1 AND club_id = $2 AND active",
    )
    .bind(&world_id)
    .bind(&club)
    .fetch_one(&pool)
    .await
    .unwrap();

    assert_eq!(wage_bill_after, wage_bill_before + market_wage);
    assert!(
        wage_bill_after <= wage_budget,
        "buyer wage bill {wage_bill_after} exceeds its ceiling {wage_budget}"
    );
}

#[tokio::test]
async fn signing_without_database_returns_database_unavailable() {
    let line = json!({
        "protocol": 0,
        "id": ID,
        "type": "request",
        "body": {
            "name": "transfers.sign",
            "args": {
                "world_id": WORLD,
                "player_id": "01JB7Y6Q3M8ZC4R5T9V2K1X0D1",
                "to_club_id": "01JB7Y6Q3M8ZC4R5T9V2K1X0C1",
                "fee_cents": 0,
                "wage_cents": 100000,
                "years": 2,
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
