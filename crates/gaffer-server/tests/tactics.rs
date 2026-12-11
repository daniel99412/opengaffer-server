//! `tactics.get` and `tactics.set`, exercised against a real PostgreSQL database.

use chrono::NaiveDate;
use gaffer_core::protocol::{Message, ResponseBody};
use gaffer_db::{Database, NewClub, NewContract, NewPlayer};
use gaffer_server::transport::stdio::handle_line_async;
use serde_json::{Value, json};
use sqlx::PgPool;

const ID: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const WORLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";

/// Clubs seeded per world.
const CLUBS: usize = 2;
/// Players seeded per club; the last one of the first club has an inactive contract.
const SQUAD: usize = 12;
/// Slots that make up a legal saved eleven for every club.
const XI: usize = 11;

const POSITIONS: [&str; SQUAD] = [
    "goalkeeper",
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
    "midfielder",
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
    id('P', club * SQUAD + slot)
}

fn contract_id(club: usize, slot: usize) -> String {
    id('K', club * SQUAD + slot)
}

/// Ids of the first eleven active players at a club, in slot order.
fn eleven(club: usize) -> Vec<String> {
    (0..XI).map(|slot| player_id(club, slot)).collect()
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

async fn seed(pool: &PgPool) {
    let db = Database::from_pool(pool.clone());
    db.create_world_if_missing(WORLD, "Liga MX").await.unwrap();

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

        for (slot, role) in POSITIONS.iter().enumerate() {
            let player = player_id(club, slot);
            db.insert_player(
                WORLD,
                &NewPlayer {
                    id: player.clone(),
                    name: format!("Player {club}-{slot}"),
                    birth_date: date(1),
                    position: (*role).to_owned(),
                    ability: 60 + i16::try_from(slot).unwrap(),
                    potential: 90,
                },
            )
            .await
            .unwrap();

            // The last midfielder of the first club is a former player.
            let active = !(club == 0 && slot == SQUAD - 1);
            db.insert_contract(
                WORLD,
                &NewContract {
                    id: contract_id(club, slot),
                    player_id: player,
                    club_id: club_id(club),
                    wage_cents: 0,
                    years_remaining: 1,
                    signed_on: date(1),
                    expires_on: date(28),
                    active,
                },
            )
            .await
            .unwrap();
        }
    }

    db.ensure_seats_for_world(WORLD).await.unwrap();
}

fn set_args(club: usize, formation: &str, player_ids: &[String], token: &str) -> Value {
    json!({
        "world_id": WORLD,
        "club_id": club_id(club),
        "formation": formation,
        "player_ids": player_ids,
        "token": token,
    })
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn get_returns_the_default_when_nothing_is_saved(pool: PgPool) {
    seed(&pool).await;

    let body = result(
        request(
            &pool,
            "tactics.get",
            json!({ "world_id": WORLD, "club_id": club_id(0) }),
        )
        .await,
    );

    assert_eq!(body["world_id"], WORLD);
    assert_eq!(body["club_id"], club_id(0));
    assert_eq!(body["formation"], "4-4-2");
    assert_eq!(body["lineup"], json!([]));
    assert_eq!(body["updated_at"], Value::Null);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn set_stores_the_lineup_and_get_returns_it(pool: PgPool) {
    seed(&pool).await;
    let (session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    assign_seat(&pool, &session_id, 0).await;

    let ids = eleven(0);
    let body = result(request(&pool, "tactics.set", set_args(0, "4-3-3", &ids, &token)).await);

    assert_eq!(body["formation"], "4-3-3");
    let lineup = body["lineup"].as_array().expect("lineup array");
    assert_eq!(lineup.len(), XI);
    for (slot, entry) in lineup.iter().enumerate() {
        assert_eq!(entry["player_id"], ids[slot]);
        assert_eq!(entry["player_name"], format!("Player 0-{slot}"));
        assert_eq!(entry["position"], POSITIONS[slot]);
    }
    assert!(body["updated_at"].is_string());

    let stored = result(
        request(
            &pool,
            "tactics.get",
            json!({ "world_id": WORLD, "club_id": club_id(0) }),
        )
        .await,
    );
    assert_eq!(stored["formation"], "4-3-3");
    let lineup = stored["lineup"].as_array().expect("lineup array");
    assert_eq!(lineup.len(), XI);
    assert_eq!(lineup[4]["player_id"], ids[4]);
    assert_eq!(lineup[4]["player_name"], "Player 0-4");
    assert_eq!(lineup[4]["position"], POSITIONS[4]);
    assert!(stored["updated_at"].is_string());

    let rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM world.club_tactics WHERE world_id = $1 AND club_id = $2",
    )
    .bind(WORLD)
    .bind(club_id(0))
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(rows, 1);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn set_rejects_invalid_lineups(pool: PgPool) {
    seed(&pool).await;
    let (session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    assign_seat(&pool, &session_id, 0).await;

    let ids = eleven(0);

    let ten = ids[..10].to_vec();
    assert_eq!(
        error_code(request(&pool, "tactics.set", set_args(0, "4-4-2", &ten, &token)).await),
        "invalid_args"
    );

    let mut duplicated = ids.clone();
    duplicated[10] = ids[0].clone();
    assert_eq!(
        error_code(
            request(
                &pool,
                "tactics.set",
                set_args(0, "4-4-2", &duplicated, &token)
            )
            .await
        ),
        "invalid_args"
    );

    let mut foreign = ids.clone();
    foreign[10] = player_id(1, 0);
    assert_eq!(
        error_code(request(&pool, "tactics.set", set_args(0, "4-4-2", &foreign, &token)).await),
        "invalid_args"
    );

    let mut inactive = ids.clone();
    inactive[10] = player_id(0, SQUAD - 1);
    assert_eq!(
        error_code(
            request(
                &pool,
                "tactics.set",
                set_args(0, "4-4-2", &inactive, &token)
            )
            .await
        ),
        "invalid_args"
    );

    assert_eq!(
        error_code(request(&pool, "tactics.set", set_args(0, "4-4-1", &ids, &token)).await),
        "invalid_args"
    );

    let rows: i64 =
        sqlx::query_scalar("SELECT count(*) FROM world.club_tactics WHERE world_id = $1")
            .bind(WORLD)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(rows, 0);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn set_requires_the_club_seat_or_the_host_lease(pool: PgPool) {
    seed(&pool).await;
    let (owner, owner_token) = login(&pool, "Memo", "caballo-verde-1").await;
    let (_other, other_token) = login(&pool, "Beto", "caballo-azul-2").await;
    assign_seat(&pool, &owner, 0).await;

    // A different session cannot save tactics for a human-owned club.
    assert_eq!(
        error_code(
            request(
                &pool,
                "tactics.set",
                set_args(0, "4-4-2", &eleven(0), &other_token),
            )
            .await,
        ),
        "not_your_club"
    );

    // The AI club has no human seat and no lease yet.
    assert_eq!(
        error_code(
            request(
                &pool,
                "tactics.set",
                set_args(1, "4-4-2", &eleven(1), &owner_token),
            )
            .await,
        ),
        "lease_required"
    );

    // Holding the live host lease authorizes any club in the world.
    acquire_host(&pool, &owner_token).await;
    result(
        request(
            &pool,
            "tactics.set",
            set_args(1, "3-5-2", &eleven(1), &owner_token),
        )
        .await,
    );
}
