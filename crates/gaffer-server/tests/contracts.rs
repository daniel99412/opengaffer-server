//! `contracts.renew` and `contracts.release`, exercised against a real
//! PostgreSQL database.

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

/// Season end the renewal rule anchors to.
fn season_end() -> NaiveDate {
    ymd(2026, 5, 31)
}

const CLUB_BUDGET: i64 = 50_000_000;
const SEED_WAGE: i64 = 100_000;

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

/// 17 players: 2 goalkeepers, 6 defenders, 5 midfielders, 4 forwards.
fn base_squad() -> Vec<&'static str> {
    vec![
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
    ]
}

/// 16 players: exactly at the squad floor.
fn floor_squad() -> Vec<&'static str> {
    vec![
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
    ]
}

/// 18 players: one release still leaves 17, so only the keeper floor can fail.
fn keeper_floor_squad() -> Vec<&'static str> {
    vec![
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
    ]
}

async fn seed_world(pool: &PgPool, squads: &[Vec<&'static str>], wage_budgets: &[i64]) {
    let db = Database::from_pool(pool.clone());
    db.create_world_if_missing(WORLD, "Liga MX").await.unwrap();
    db.create_season(
        WORLD,
        &NewSeason {
            id: SEASON.to_owned(),
            competition_id: COMPETITION.to_owned(),
            edition_id: None,
            name: "Clausura 2026".to_owned(),
            status: "scheduled".to_owned(),
            seed: 7,
            starts_on: date(1),
            ends_on: season_end(),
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

        for (slot, position) in squad.iter().enumerate() {
            let player = player_id(index, slot);
            db.insert_player(
                WORLD,
                &NewPlayer {
                    id: player.clone(),
                    name: format!("Player {index}-{slot}"),
                    birth_date: ymd(2000, 1, 1),
                    position: (*position).to_owned(),
                    ability: 60,
                    potential: 70,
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
                    expires_on: season_end(),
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

fn renew_args(club: usize, player: &str, wage: i64, years: i64, token: &str) -> Value {
    json!({
        "world_id": WORLD,
        "club_id": club_id(club),
        "player_id": player,
        "wage_cents": wage,
        "years": years,
        "token": token,
    })
}

fn release_args(club: usize, player: &str, token: &str) -> Value {
    json!({
        "world_id": WORLD,
        "club_id": club_id(club),
        "player_id": player,
        "token": token,
    })
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn renew_updates_contract_and_matches_season_rule(pool: PgPool) {
    seed_world(&pool, &[base_squad()], &[5_000_000]).await;
    let (session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    assign_seat(&pool, &session_id, 0).await;

    let player = player_id(0, 16);
    let body = result(
        request(
            &pool,
            "contracts.renew",
            renew_args(0, &player, 250_000, 3, &token),
        )
        .await,
    );

    assert_eq!(body["world_id"], json!(WORLD));
    assert_eq!(body["club_id"], json!(club_id(0)));
    assert_eq!(body["player_id"], json!(player));
    assert_eq!(body["club"]["budget_cents"], json!(CLUB_BUDGET));
    assert_eq!(body["club"]["wage_budget_cents"], json!(5_000_000));

    let contract = &body["contract"];
    assert_eq!(contract["id"], json!(contract_id(0, 16)));
    assert_eq!(contract["wage_cents"], json!(250_000));
    assert_eq!(contract["years_remaining"], json!(3));
    assert_eq!(contract["signed_on"], json!("2026-01-01"));
    assert_eq!(contract["expires_on"], json!("2028-05-31"));
    assert_eq!(contract["active"], json!(true));

    // The row is updated in place: same id, unchanged signing date.
    let (wage, years, signed_on, expires_on, active): (i64, i16, NaiveDate, NaiveDate, bool) =
        sqlx::query_as(
            "SELECT wage_cents, years_remaining, signed_on, expires_on, active
             FROM world.contracts
             WHERE world_id = $1 AND id = $2",
        )
        .bind(WORLD)
        .bind(contract_id(0, 16))
        .fetch_one(&pool)
        .await
        .unwrap();

    assert_eq!(wage, 250_000);
    assert_eq!(years, 3);
    assert_eq!(signed_on, date(1));
    assert_eq!(expires_on, ymd(2028, 5, 31));
    assert!(active);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn renew_enforces_wage_ceiling_and_ranges(pool: PgPool) {
    // 17 players at 100_000 = 1_700_000. Replacing one wage with 500_000
    // projects 2_100_000, above the 2_000_000 ceiling.
    seed_world(&pool, &[base_squad()], &[2_000_000]).await;
    let (session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    assign_seat(&pool, &session_id, 0).await;
    let player = player_id(0, 16);

    let code = error_code(
        request(
            &pool,
            "contracts.renew",
            renew_args(0, &player, 500_000, 2, &token),
        )
        .await,
    );
    assert_eq!(code, "budget_exceeded");

    // Exactly at the ceiling is accepted.
    result(
        request(
            &pool,
            "contracts.renew",
            renew_args(0, &player, 400_000, 2, &token),
        )
        .await,
    );

    for wage in [0, -1] {
        let code = error_code(
            request(
                &pool,
                "contracts.renew",
                renew_args(0, &player, wage, 2, &token),
            )
            .await,
        );
        assert_eq!(code, "invalid_args", "wage {wage} must be invalid");
    }

    for years in [0, 6] {
        let code = error_code(
            request(
                &pool,
                "contracts.renew",
                renew_args(0, &player, 100_000, years, &token),
            )
            .await,
        );
        assert_eq!(code, "invalid_args", "years {years} must be invalid");
    }
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn renew_rejects_player_from_another_club(pool: PgPool) {
    seed_world(
        &pool,
        &[base_squad(), base_squad()],
        &[5_000_000, 5_000_000],
    )
    .await;
    let (session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    assign_seat(&pool, &session_id, 0).await;

    // The player is contracted to club 1 but the renewal targets club 0.
    let code = error_code(
        request(
            &pool,
            "contracts.renew",
            renew_args(0, &player_id(1, 0), 100_000, 2, &token),
        )
        .await,
    );
    assert_eq!(code, "invalid_args");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn renew_works_with_host_lease_and_club_seat(pool: PgPool) {
    seed_world(
        &pool,
        &[base_squad(), base_squad()],
        &[5_000_000, 5_000_000],
    )
    .await;

    // Host lease without claiming a seat.
    let (_host_session, host_token) = login(&pool, "Host", "caballo-verde-1").await;
    acquire_host(&pool, &host_token).await;
    result(
        request(
            &pool,
            "contracts.renew",
            renew_args(0, &player_id(0, 0), 150_000, 2, &host_token),
        )
        .await,
    );

    // A human seat owned by the session, no lease needed.
    let (seat_session, seat_token) = login(&pool, "Seat", "caballo-verde-1").await;
    assign_seat(&pool, &seat_session, 1).await;
    result(
        request(
            &pool,
            "contracts.renew",
            renew_args(1, &player_id(1, 0), 160_000, 1, &seat_token),
        )
        .await,
    );
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn renew_rejects_unrelated_session(pool: PgPool) {
    seed_world(&pool, &[base_squad()], &[5_000_000]).await;

    let (seat_session, _seat_token) = login(&pool, "Seat", "caballo-verde-1").await;
    assign_seat(&pool, &seat_session, 0).await;

    // Another session, no seat and no lease, cannot renew for the club.
    let (_other_session, other_token) = login(&pool, "Other", "caballo-verde-1").await;
    let code = error_code(
        request(
            &pool,
            "contracts.renew",
            renew_args(0, &player_id(0, 0), 100_000, 2, &other_token),
        )
        .await,
    );
    assert_eq!(code, "not_your_club");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn release_deactivates_contract_and_reports_squad_size(pool: PgPool) {
    seed_world(&pool, &[base_squad()], &[5_000_000]).await;
    let (session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    assign_seat(&pool, &session_id, 0).await;

    let player = player_id(0, 16);
    let body = result(request(&pool, "contracts.release", release_args(0, &player, &token)).await);

    assert_eq!(body["released"], json!(true));
    assert_eq!(body["player_id"], json!(player));
    assert_eq!(body["club_id"], json!(club_id(0)));
    assert_eq!(body["squad_size"], json!(16));

    // The row survives, inactive.
    let active: bool =
        sqlx::query_scalar("SELECT active FROM world.contracts WHERE world_id = $1 AND id = $2")
            .bind(WORLD)
            .bind(contract_id(0, 16))
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!active);

    // Releasing an already released player is not_found: no active contract.
    let code =
        error_code(request(&pool, "contracts.release", release_args(0, &player, &token)).await);
    assert_eq!(code, "not_found");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn release_respects_squad_and_keeper_floors(pool: PgPool) {
    seed_world(
        &pool,
        &[floor_squad(), keeper_floor_squad()],
        &[5_000_000, 5_000_000],
    )
    .await;
    let (session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    assign_seat(&pool, &session_id, 0).await;
    assign_seat(&pool, &session_id, 1).await;

    // 16 players -> 15 after the release.
    let code = error_code(
        request(
            &pool,
            "contracts.release",
            release_args(0, &player_id(0, 15), &token),
        )
        .await,
    );
    assert_eq!(code, "squad_limit");

    // 18 players with 2 keepers -> 17 and only 1 keeper after releasing one.
    let code = error_code(
        request(
            &pool,
            "contracts.release",
            release_args(1, &player_id(1, 0), &token),
        )
        .await,
    );
    assert_eq!(code, "squad_limit");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn unknown_world_club_or_player_is_not_found(pool: PgPool) {
    seed_world(&pool, &[base_squad()], &[5_000_000]).await;
    let (session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    assign_seat(&pool, &session_id, 0).await;

    let unknown = "01JB7Y6Q3M8ZC4R5T9V2K1X0ZZ";

    let mut args = renew_args(0, &player_id(0, 0), 100_000, 2, &token);
    args["world_id"] = json!(unknown);
    assert_eq!(
        error_code(request(&pool, "contracts.renew", args).await),
        "not_found"
    );

    let mut args = renew_args(0, &player_id(0, 0), 100_000, 2, &token);
    args["club_id"] = json!(unknown);
    assert_eq!(
        error_code(request(&pool, "contracts.renew", args).await),
        "not_found"
    );

    assert_eq!(
        error_code(
            request(
                &pool,
                "contracts.renew",
                renew_args(0, unknown, 100_000, 2, &token),
            )
            .await,
        ),
        "not_found"
    );

    assert_eq!(
        error_code(request(&pool, "contracts.release", release_args(0, unknown, &token),).await,),
        "not_found"
    );
}

#[tokio::test]
async fn contract_request_without_database_returns_database_unavailable() {
    let line = json!({
        "protocol": 0,
        "id": ID,
        "type": "request",
        "body": {
            "name": "contracts.renew",
            "args": {
                "world_id": WORLD,
                "club_id": club_id(0),
                "player_id": player_id(0, 0),
                "wage_cents": 100_000,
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
