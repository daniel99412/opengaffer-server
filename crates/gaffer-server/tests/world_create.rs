//! `world.create`, exercised against a real PostgreSQL database.

use gaffer_core::protocol::{Message, ResponseBody};
use gaffer_db::Database;
use gaffer_server::transport::stdio::handle_line_async;
use serde_json::{Value, json};
use sqlx::PgPool;

const ID: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const EXPECTED_CLUBS: i64 = 18;
const EXPECTED_PLAYERS: i64 = 360;
const EXPECTED_FREE_AGENTS: i64 = 24;
const EXPECTED_FIXTURES: i64 = 153;
const EXPECTED_ROUNDS: i64 = 17;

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

async fn create_world(pool: &PgPool, token: &str, name: &str, seed: u64) -> Value {
    result(
        request(
            pool,
            "world.create",
            json!({ "name": name, "seed": seed, "token": token }),
        )
        .await,
    )
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn world_create_builds_a_playable_world(pool: PgPool) {
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    let created = create_world(&pool, &token, "Liga MX de prueba", 7).await;

    let world_id = created["world_id"].as_str().expect("world_id").to_owned();
    let season_id = created["season_id"].as_str().expect("season_id").to_owned();
    assert_eq!(world_id.len(), 26, "world_id is a ULID");
    assert!(ulid::Ulid::from_string(&world_id).is_ok());
    assert!(ulid::Ulid::from_string(&season_id).is_ok());

    assert_eq!(created["name"], json!("Liga MX de prueba"));
    assert_eq!(created["clubs"], json!(EXPECTED_CLUBS));
    assert_eq!(created["players"], json!(EXPECTED_PLAYERS));
    assert_eq!(created["free_agents"], json!(EXPECTED_FREE_AGENTS));
    assert_eq!(created["fixtures"], json!(EXPECTED_FIXTURES));
    assert_eq!(created["seats"], json!(EXPECTED_CLUBS));
    assert!(created["host_epoch"].as_i64().unwrap_or(0) >= 1);

    // World row is running.
    let status: String = sqlx::query_scalar("SELECT status FROM control.worlds WHERE id = $1")
        .bind(&world_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "running");

    // Clubs, players and active contracts.
    let clubs: i64 = sqlx::query_scalar("SELECT count(*) FROM world.clubs WHERE world_id = $1")
        .bind(&world_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(clubs, EXPECTED_CLUBS);

    let players: i64 = sqlx::query_scalar("SELECT count(*) FROM world.players WHERE world_id = $1")
        .bind(&world_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(players, EXPECTED_PLAYERS + EXPECTED_FREE_AGENTS);

    let contracts: i64 =
        sqlx::query_scalar("SELECT count(*) FROM world.contracts WHERE world_id = $1 AND active")
            .bind(&world_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(contracts, EXPECTED_PLAYERS);

    // The free agents exist in world.players but have no active contract.
    let free_agents: i64 = sqlx::query_scalar(
        "SELECT count(*)
         FROM world.players player
         WHERE player.world_id = $1
           AND NOT EXISTS (
               SELECT 1 FROM world.contracts contract
               WHERE contract.world_id = player.world_id
                 AND contract.player_id = player.id
                 AND contract.active
           )",
    )
    .bind(&world_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(free_agents, EXPECTED_FREE_AGENTS);

    // And players.search exposes them behind the free_agents flag.
    let search = result(
        request(
            &pool,
            "players.search",
            json!({ "world_id": &world_id, "free_agents": true, "limit": 50 }),
        )
        .await,
    );
    assert_eq!(search["total"], json!(EXPECTED_FREE_AGENTS));
    assert_eq!(
        search["players"].as_array().expect("players array").len() as i64,
        EXPECTED_FREE_AGENTS
    );
    assert!(
        search["players"]
            .as_array()
            .expect("players array")
            .iter()
            .all(|player| player["free_agent"] == true && player["club_id"].is_null())
    );

    let positions: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT \"position\" FROM world.players WHERE world_id = $1 ORDER BY 1",
    )
    .bind(&world_id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        positions,
        vec!["defender", "forward", "goalkeeper", "midfielder"]
    );

    // One scheduled season and its league calendar.
    let season: (String, String, i64) = sqlx::query_as(
        "SELECT name, status, seed FROM world.seasons WHERE world_id = $1 AND id = $2",
    )
    .bind(&world_id)
    .bind(&season_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        season,
        ("Apertura 2026".to_owned(), "scheduled".to_owned(), 7)
    );

    let fixtures: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM world.fixtures WHERE world_id = $1 AND season_id = $2",
    )
    .bind(&world_id)
    .bind(&season_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(fixtures, EXPECTED_FIXTURES);

    let rounds: i64 = sqlx::query_scalar(
        "SELECT count(DISTINCT \"round\") FROM world.fixtures WHERE world_id = $1 AND season_id = $2",
    )
    .bind(&world_id)
    .bind(&season_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(rounds, EXPECTED_ROUNDS);

    let unscheduled: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM world.fixtures
         WHERE world_id = $1 AND season_id = $2 AND status <> 'scheduled'",
    )
    .bind(&world_id)
    .bind(&season_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(unscheduled, 0);

    // One AI seat per club and the host lease for the creating session.
    let seats: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM world.seats WHERE world_id = $1 AND status = 'ai'",
    )
    .bind(&world_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(seats, EXPECTED_CLUBS);

    let lease: (i64, String) = sqlx::query_as(
        "SELECT epoch, owner_session_id FROM control.world_leases WHERE world_id = $1",
    )
    .bind(&world_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(lease.0, created["host_epoch"].as_i64().unwrap());

    let resumed = result(request(&pool, "session.resume", json!({ "token": &token })).await);
    assert_eq!(
        lease.1,
        resumed["session_id"].as_str().expect("session_id"),
        "the lease belongs to the creating session"
    );

    // No results and no standings were created.
    let results: i64 =
        sqlx::query_scalar("SELECT count(*) FROM world.match_results WHERE world_id = $1")
            .bind(&world_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(results, 0);
    let standings: i64 =
        sqlx::query_scalar("SELECT count(*) FROM world.standings WHERE world_id = $1")
            .bind(&world_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(standings, 0);

    // The created world is playable: the first advance simulates one matchday.
    let advanced = result(
        request(
            &pool,
            "world.advance",
            json!({ "world_id": world_id, "season_id": season_id, "token": token }),
        )
        .await,
    );
    assert_eq!(advanced["rounds"], json!([1]));
    assert_eq!(
        advanced["results"].as_array().unwrap().len(),
        9,
        "nine fixtures per matchday"
    );
    assert_eq!(
        advanced["standings"].as_array().unwrap().len(),
        EXPECTED_CLUBS as usize
    );

    let results: i64 =
        sqlx::query_scalar("SELECT count(*) FROM world.match_results WHERE world_id = $1")
            .bind(&world_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(results, 9);
    let standings: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM world.standings WHERE world_id = $1 AND season_id = $2",
    )
    .bind(&world_id)
    .bind(&season_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(standings, EXPECTED_CLUBS);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn a_second_create_is_an_independent_world(pool: PgPool) {
    let token = login(&pool, "Memo", "caballo-verde-1").await;

    let first = create_world(&pool, &token, "Misma liga", 42).await;
    let second = create_world(&pool, &token, "Misma liga", 42).await;

    assert_ne!(first["world_id"], second["world_id"]);
    assert_ne!(first["season_id"], second["season_id"]);
    assert_eq!(first["clubs"], second["clubs"]);
    assert_eq!(first["players"], second["players"]);
    assert_eq!(first["free_agents"], second["free_agents"]);
    assert_eq!(first["fixtures"], second["fixtures"]);

    let worlds: i64 = sqlx::query_scalar("SELECT count(*) FROM control.worlds")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(worlds, 2);

    let clubs: i64 = sqlx::query_scalar("SELECT count(*) FROM world.clubs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(clubs, EXPECTED_CLUBS * 2);

    let fixtures: i64 = sqlx::query_scalar("SELECT count(*) FROM world.fixtures")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(fixtures, EXPECTED_FIXTURES * 2);

    // The same catalog ids are reused per world, never shared.
    let shared: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM (
            SELECT id FROM world.clubs GROUP BY id HAVING count(DISTINCT world_id) > 1
         ) duplicated",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(shared, EXPECTED_CLUBS);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn missing_or_invalid_tokens_are_unauthorized(pool: PgPool) {
    let code = error_code(request(&pool, "world.create", json!({ "name": "Sin token" })).await);
    assert_eq!(code, "unauthorized");

    let code = error_code(
        request(
            &pool,
            "world.create",
            json!({ "name": "Token falso", "token": "not-a-token" }),
        )
        .await,
    );
    assert_eq!(code, "unauthorized");

    let worlds: i64 = sqlx::query_scalar("SELECT count(*) FROM control.worlds")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(worlds, 0);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn bad_arguments_are_invalid_args(pool: PgPool) {
    let token = login(&pool, "Memo", "caballo-verde-1").await;

    for args in [
        json!({ "token": &token }),
        json!({ "name": "", "token": &token }),
        json!({ "name": "   ", "token": &token }),
        json!({ "name": "Liga", "seed": "siete", "token": &token }),
        json!({ "name": "Liga", "seed": -1, "token": &token }),
    ] {
        let code = error_code(request(&pool, "world.create", args).await);
        assert_eq!(code, "invalid_args");
    }

    let worlds: i64 = sqlx::query_scalar("SELECT count(*) FROM control.worlds")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(worlds, 0);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn every_club_starts_under_its_wage_ceiling(pool: PgPool) {
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    let created = create_world(&pool, &token, "Techo salarial", 7).await;
    let world_id = created["world_id"].as_str().expect("world_id").to_owned();

    let over_ceiling: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM world.clubs club
         WHERE club.world_id = $1
           AND club.wage_budget_cents < (
             SELECT COALESCE(SUM(contract.wage_cents), 0)
             FROM world.contracts contract
             WHERE contract.world_id = club.world_id
               AND contract.club_id = club.id
               AND contract.active
           )",
    )
    .bind(&world_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(over_ceiling, 0, "a club starts above its wage ceiling");

    // The ceiling also leaves the 25% headroom the normalization promises.
    let under_headroom: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM world.clubs club
         WHERE club.world_id = $1
           AND club.wage_budget_cents * 100 < (
             SELECT COALESCE(SUM(contract.wage_cents), 0) * 120
             FROM world.contracts contract
             WHERE contract.world_id = club.world_id
               AND contract.club_id = club.id
               AND contract.active
           )",
    )
    .bind(&world_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(under_headroom, 0, "a club starts without wage headroom");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn fresh_world_ai_market_returns_moves(pool: PgPool) {
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    let created = create_world(&pool, &token, "Mercado con presupuesto", 7).await;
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

    let moves = body["moves"].as_array().expect("ai_market returns moves");
    assert!(
        !moves.is_empty(),
        "a fresh world must allow AI moves, got {body:?}"
    );

    let transfers: i64 =
        sqlx::query_scalar("SELECT count(*) FROM world.transfers WHERE world_id = $1")
            .bind(&world_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(transfers as usize, moves.len());
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn human_club_can_sign_a_free_agent_on_a_fresh_world(pool: PgPool) {
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    let created = create_world(&pool, &token, "Fichaje de prueba", 7).await;
    let world_id = created["world_id"].as_str().expect("world_id").to_owned();

    let club_id: String =
        sqlx::query_scalar("SELECT id FROM world.clubs WHERE world_id = $1 ORDER BY id LIMIT 1")
            .bind(&world_id)
            .fetch_one(&pool)
            .await
            .unwrap();

    // Pick a seeded free agent: the lowest ability keeps the wage check easy
    // while still exercising a real catalog free agent.
    let (player_id, ability): (String, i16) = sqlx::query_as(
        "SELECT player.id, player.ability
         FROM world.players player
         WHERE player.world_id = $1
           AND NOT EXISTS (
               SELECT 1 FROM world.contracts contract
               WHERE contract.world_id = player.world_id
                 AND contract.player_id = player.id
                 AND contract.active
           )
         ORDER BY player.ability ASC, player.id
         LIMIT 1",
    )
    .bind(&world_id)
    .fetch_one(&pool)
    .await
    .expect("a fresh world has seeded free agents");

    // Pay exactly the deterministic market wage the signing floor enforces.
    let market_ability = i64::from(ability.max(40));
    let market_wage = market_ability * market_ability * 800_000;

    let body = result(
        request(
            &pool,
            "transfers.sign",
            json!({
                "world_id": &world_id,
                "player_id": &player_id,
                "to_club_id": &club_id,
                "fee_cents": 0,
                "wage_cents": market_wage,
                "years": 2,
                "token": &token,
            }),
        )
        .await,
    );

    assert_eq!(body["contract"]["player_id"], json!(player_id));
    assert_eq!(body["contract"]["club_id"], json!(club_id));
    assert_eq!(body["contract"]["wage_cents"], json!(market_wage));
    assert_eq!(body["contract"]["active"], json!(true));

    let active_club: String = sqlx::query_scalar(
        "SELECT club_id FROM world.contracts
         WHERE world_id = $1 AND player_id = $2 AND active",
    )
    .bind(&world_id)
    .bind(&player_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(active_club, club_id);
}

#[tokio::test]
async fn world_create_without_database_returns_database_unavailable() {
    let line = json!({
        "protocol": 0,
        "id": ID,
        "type": "request",
        "body": {
            "name": "world.create",
            "args": { "name": "Sin base", "token": "whatever" }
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
