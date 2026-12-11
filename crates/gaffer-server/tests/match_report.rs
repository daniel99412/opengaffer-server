//! `matches.report` request, exercised against a real PostgreSQL database via
//! `#[sqlx::test(migrations = "../gaffer-db/migrations")]`.

use gaffer_core::protocol::{Message, ResponseBody};
use gaffer_db::Database;
use gaffer_server::transport::stdio::handle_line_async;
use serde_json::{Value, json};
use sqlx::PgPool;

const ID: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const WORLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AC";
const CLUB_HOME: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0C1";
const CLUB_AWAY: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0C2";
const SEASON: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0E1";
const FIXTURE: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0F1";
const FIXTURE_UNPLAYED: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0F2";
const COMPETITION: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0J1";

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

fn stored_report() -> Value {
    json!({
        "home_goals": 2,
        "away_goals": 1,
        "events": [
            {
                "minute": 12,
                "kind": "goal",
                "team": "home",
                "player": "p1",
                "detail": "Ana opens the scoring"
            },
            {
                "minute": 67,
                "kind": "goal",
                "team": "away",
                "player": "p2",
                "detail": "Beto pulls one back"
            },
            {
                "minute": 90,
                "kind": "full_time",
                "team": "neutral",
                "player": null,
                "detail": "Full time"
            }
        ],
        "home_scorers": [
            { "player_id": "p1", "player_name": "Ana", "minute": 12, "penalty": false }
        ],
        "away_scorers": [
            { "player_id": "p2", "player_name": "Beto", "minute": 67, "penalty": false }
        ],
        "injuries": [],
        "cards": [
            { "player_id": "p2", "player_name": "Beto", "team": "away", "minute": 40, "kind": "yellow" }
        ],
        "trace_hash": "0123456789abcdef"
    })
}

async fn seed(pool: &PgPool) {
    sqlx::query(
        "INSERT INTO control.worlds (id, name, status, created_at)
         VALUES ($1, 'Liga MX', 'running', '2026-01-01T00:00:00Z')",
    )
    .bind(WORLD)
    .execute(pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO world.clubs
         (world_id, id, name, short_name, budget_cents, wage_budget_cents, reputation)
         VALUES ($1, $2, 'Aguilas', 'Agu', 10000000, 5000000, 60),
                ($1, $3, 'Zorros', 'Zor', 8000000, 4000000, 55)",
    )
    .bind(WORLD)
    .bind(CLUB_HOME)
    .bind(CLUB_AWAY)
    .execute(pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO world.seasons
         (world_id, id, competition_id, edition_id, name, status, seed, starts_on, ends_on)
         VALUES ($1, $2, $3, NULL, 'Apertura 2026', 'running', 7, '2026-01-01', '2026-05-31')",
    )
    .bind(WORLD)
    .bind(SEASON)
    .bind(COMPETITION)
    .execute(pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO world.fixtures
         (world_id, id, season_id, \"round\", leg, home_club_id, away_club_id,
          match_date, status)
         VALUES ($1, $2, $3, 1, 1, $4, $5, '2026-01-10', 'played'),
                ($1, $6, $3, 2, 1, $5, $4, '2026-01-17', 'scheduled')",
    )
    .bind(WORLD)
    .bind(FIXTURE)
    .bind(SEASON)
    .bind(CLUB_HOME)
    .bind(CLUB_AWAY)
    .bind(FIXTURE_UNPLAYED)
    .execute(pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO world.match_results
         (world_id, fixture_id, home_goals, away_goals, report_json, digest)
         VALUES ($1, $2, 2, 1, $3, 'digest-a')",
    )
    .bind(WORLD)
    .bind(FIXTURE)
    .bind(stored_report())
    .execute(pool)
    .await
    .unwrap();
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn returns_the_stored_report(pool: PgPool) {
    seed(&pool).await;

    let body = request(
        &pool,
        "matches.report",
        json!({ "world_id": WORLD, "fixture_id": FIXTURE }),
    )
    .await;
    let value = result(body);

    assert_eq!(value["world_id"], WORLD);
    assert_eq!(value["fixture_id"], FIXTURE);
    assert_eq!(value["season_id"], SEASON);
    assert_eq!(value["round"], 1);
    assert_eq!(value["leg"], 1);
    assert_eq!(value["home_club_id"], CLUB_HOME);
    assert_eq!(value["home_club_name"], "Aguilas");
    assert_eq!(value["away_club_id"], CLUB_AWAY);
    assert_eq!(value["away_club_name"], "Zorros");
    assert_eq!(value["home_goals"], 2);
    assert_eq!(value["away_goals"], 1);
    assert_eq!(value["digest"], "digest-a");

    let report = &value["report"];
    assert_eq!(report["trace_hash"], "0123456789abcdef");
    assert_eq!(report["events"].as_array().unwrap().len(), 3);
    assert_eq!(report["events"][0]["kind"], "goal");
    assert_eq!(report["home_scorers"][0]["player_name"], "Ana");
    assert_eq!(report["away_scorers"][0]["player_name"], "Beto");
    assert_eq!(report["cards"][0]["kind"], "yellow");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn unknown_fixture_is_not_found(pool: PgPool) {
    seed(&pool).await;

    let body = request(
        &pool,
        "matches.report",
        json!({ "world_id": WORLD, "fixture_id": "01JB7Y6Q3M8ZC4R5T9V2K1X0FF" }),
    )
    .await;

    assert_eq!(error_code(body), "not_found");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn unplayed_fixture_is_not_found(pool: PgPool) {
    seed(&pool).await;

    let body = request(
        &pool,
        "matches.report",
        json!({ "world_id": WORLD, "fixture_id": FIXTURE_UNPLAYED }),
    )
    .await;

    assert_eq!(error_code(body), "not_found");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn unknown_world_is_not_found(pool: PgPool) {
    seed(&pool).await;

    let body = request(
        &pool,
        "matches.report",
        json!({ "world_id": "01JB7Y6Q3M8ZC4R5T9V2K1X0AA", "fixture_id": FIXTURE }),
    )
    .await;

    assert_eq!(error_code(body), "not_found");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn missing_args_is_invalid_args(pool: PgPool) {
    seed(&pool).await;

    let body = request(&pool, "matches.report", json!({ "world_id": WORLD })).await;
    assert_eq!(error_code(body), "invalid_args");

    let body = request(
        &pool,
        "matches.report",
        json!({ "world_id": WORLD, "fixture_id": "   " }),
    )
    .await;
    assert_eq!(error_code(body), "invalid_args");
}
