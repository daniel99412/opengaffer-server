//! `fixtures.list` request, exercised against a real PostgreSQL database via
//! `#[sqlx::test(migrations = "../gaffer-db/migrations")]`.

use gaffer_core::protocol::{Message, ResponseBody};
use gaffer_db::Database;
use gaffer_server::transport::stdio::handle_line_async;
use serde_json::{Value, json};
use sqlx::PgPool;

const ID: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const WORLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AC";
const CLUB_A: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0C1";
const CLUB_B: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0C2";
const CLUB_C: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0C3";
const SEASON_NEW: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0E2";
const SEASON_OLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0E1";
const FIX_PLAYED: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0F1";
const FIX_SCHEDULED: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0F2";
const FIX_C: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0F3";
const FIX_STALE_STATUS: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0F4";
const FIX_OLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0F5";
const COMPETITION: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0J1";

async fn request(pool: &PgPool, args: Value) -> ResponseBody {
    let database = Database::from_pool(pool.clone());
    let line = json!({
        "protocol": 0,
        "id": ID,
        "type": "request",
        "body": { "name": "fixtures.list", "args": args }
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

fn fixture_ids(value: &Value) -> Vec<&str> {
    value["fixtures"]
        .as_array()
        .expect("fixtures must be an array")
        .iter()
        .map(|fixture| fixture["fixture_id"].as_str().expect("fixture_id"))
        .collect()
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
                ($1, $3, 'Zorros', 'Zor', 8000000, 4000000, 55),
                ($1, $4, 'Pumas', 'Pum', 7000000, 3500000, 50)",
    )
    .bind(WORLD)
    .bind(CLUB_A)
    .bind(CLUB_B)
    .bind(CLUB_C)
    .execute(pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO world.seasons
         (world_id, id, competition_id, edition_id, name, status, seed, starts_on, ends_on)
         VALUES ($1, $2, $3, NULL, 'Apertura 2025', 'finished', 7, '2025-01-01', '2025-05-31'),
                ($1, $4, $3, NULL, 'Apertura 2026', 'running', 8, '2026-01-01', '2026-05-31')",
    )
    .bind(WORLD)
    .bind(SEASON_OLD)
    .bind(COMPETITION)
    .bind(SEASON_NEW)
    .execute(pool)
    .await
    .unwrap();

    // Newest season: a played fixture, two scheduled ones and one whose
    // `status` column still says scheduled even though it has a result.
    sqlx::query(
        "INSERT INTO world.fixtures
         (world_id, id, season_id, \"round\", leg, home_club_id, away_club_id,
          match_date, status)
         VALUES ($1, $2, $3, 1, 1, $4, $5, '2026-01-10', 'played'),
                ($1, $6, $3, 2, 1, $5, $4, '2026-01-17', 'scheduled'),
                ($1, $7, $3, 1, 1, $8, $4, '2026-01-11', 'scheduled'),
                ($1, $9, $3, 3, 1, $4, $8, '2026-01-24', 'scheduled'),
                ($1, $10, $11, 1, 1, $4, $5, '2025-01-10', 'played')",
    )
    .bind(WORLD)
    .bind(FIX_PLAYED)
    .bind(SEASON_NEW)
    .bind(CLUB_A)
    .bind(CLUB_B)
    .bind(FIX_SCHEDULED)
    .bind(FIX_C)
    .bind(CLUB_C)
    .bind(FIX_STALE_STATUS)
    .bind(FIX_OLD)
    .bind(SEASON_OLD)
    .execute(pool)
    .await
    .unwrap();

    for (fixture, home_goals, away_goals, digest) in [
        (FIX_PLAYED, 2_i16, 1_i16, "digest-played"),
        (FIX_STALE_STATUS, 0_i16, 0_i16, "digest-stale"),
        (FIX_OLD, 3_i16, 3_i16, "digest-old"),
    ] {
        sqlx::query(
            "INSERT INTO world.match_results
             (world_id, fixture_id, home_goals, away_goals, report_json, digest)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(WORLD)
        .bind(fixture)
        .bind(home_goals)
        .bind(away_goals)
        .bind(json!({ "home_goals": home_goals, "away_goals": away_goals }))
        .bind(digest)
        .execute(pool)
        .await
        .unwrap();
    }
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn lists_played_and_scheduled_fixtures_in_order(pool: PgPool) {
    seed(&pool).await;

    let value = result(request(&pool, json!({ "world_id": WORLD, "season_id": SEASON_NEW })).await);

    assert_eq!(value["world_id"], WORLD);
    assert_eq!(value["season_id"], SEASON_NEW);
    assert_eq!(
        fixture_ids(&value),
        vec![FIX_PLAYED, FIX_C, FIX_SCHEDULED, FIX_STALE_STATUS]
    );

    let fixtures = value["fixtures"].as_array().unwrap();
    let played = &fixtures[0];
    assert_eq!(played["status"], "played");
    assert_eq!(played["played"], true);
    assert_eq!(played["round"], 1);
    assert_eq!(played["leg"], 1);
    assert_eq!(played["match_date"], "2026-01-10");
    assert_eq!(played["home_club_id"], CLUB_A);
    assert_eq!(played["home_club_name"], "Aguilas");
    assert_eq!(played["away_club_id"], CLUB_B);
    assert_eq!(played["away_club_name"], "Zorros");
    assert_eq!(played["home_goals"], 2);
    assert_eq!(played["away_goals"], 1);
    assert_eq!(played["live"], false);

    let scheduled = &fixtures[2];
    assert_eq!(scheduled["status"], "scheduled");
    assert_eq!(scheduled["played"], false);
    assert_eq!(scheduled["home_goals"], Value::Null);
    assert_eq!(scheduled["away_goals"], Value::Null);
    assert_eq!(scheduled["live"], false);

    // Played is derived from the result row, not the persisted status column.
    let stale = &fixtures[3];
    assert_eq!(stale["status"], "played");
    assert_eq!(stale["played"], true);
    assert_eq!(stale["home_goals"], 0);
    assert_eq!(stale["away_goals"], 0);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn marks_fixtures_with_a_live_match_row_as_live(pool: PgPool) {
    seed(&pool).await;

    sqlx::query(
        "INSERT INTO world.live_matches (world_id, fixture_id, state_json)
         VALUES ($1, $2, $3)",
    )
    .bind(WORLD)
    .bind(FIX_SCHEDULED)
    .bind(json!({ "fixture_id": FIX_SCHEDULED }))
    .execute(&pool)
    .await
    .unwrap();

    let value = result(request(&pool, json!({ "world_id": WORLD, "season_id": SEASON_NEW })).await);
    let fixtures = value["fixtures"].as_array().unwrap();
    for fixture in fixtures {
        let expected = fixture["fixture_id"] == FIX_SCHEDULED;
        assert_eq!(
            fixture["live"], expected,
            "fixture {} live mismatch",
            fixture["fixture_id"]
        );
    }
    assert_eq!(fixtures[0]["live"], false);
    assert_eq!(fixtures[2]["fixture_id"], FIX_SCHEDULED);
    assert_eq!(fixtures[2]["live"], true);

    let played = result(
        request(
            &pool,
            json!({ "world_id": WORLD, "season_id": SEASON_NEW, "status": "played" }),
        )
        .await,
    );
    assert!(
        played["fixtures"]
            .as_array()
            .unwrap()
            .iter()
            .all(|fixture| fixture["live"] == false)
    );
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn filters_by_club_status_and_limit(pool: PgPool) {
    seed(&pool).await;

    let by_club = result(
        request(
            &pool,
            json!({ "world_id": WORLD, "season_id": SEASON_NEW, "club_id": CLUB_B }),
        )
        .await,
    );
    assert_eq!(fixture_ids(&by_club), vec![FIX_PLAYED, FIX_SCHEDULED]);

    // The club may be the away side too.
    let away_club = result(
        request(
            &pool,
            json!({ "world_id": WORLD, "season_id": SEASON_NEW, "club_id": CLUB_C }),
        )
        .await,
    );
    assert_eq!(fixture_ids(&away_club), vec![FIX_C, FIX_STALE_STATUS]);

    let played = result(
        request(
            &pool,
            json!({ "world_id": WORLD, "season_id": SEASON_NEW, "status": "played" }),
        )
        .await,
    );
    assert_eq!(fixture_ids(&played), vec![FIX_PLAYED, FIX_STALE_STATUS]);

    let scheduled = result(
        request(
            &pool,
            json!({ "world_id": WORLD, "season_id": SEASON_NEW, "status": "scheduled" }),
        )
        .await,
    );
    assert_eq!(fixture_ids(&scheduled), vec![FIX_C, FIX_SCHEDULED]);

    let limited = result(
        request(
            &pool,
            json!({ "world_id": WORLD, "season_id": SEASON_NEW, "limit": 2 }),
        )
        .await,
    );
    assert_eq!(fixture_ids(&limited), vec![FIX_PLAYED, FIX_C]);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn defaults_to_the_newest_season(pool: PgPool) {
    seed(&pool).await;

    let newest = result(request(&pool, json!({ "world_id": WORLD })).await);
    assert_eq!(newest["season_id"], SEASON_NEW);
    assert!(!fixture_ids(&newest).contains(&FIX_OLD));

    let old = result(request(&pool, json!({ "world_id": WORLD, "season_id": SEASON_OLD })).await);
    assert_eq!(old["season_id"], SEASON_OLD);
    assert_eq!(fixture_ids(&old), vec![FIX_OLD]);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn unknown_world_season_or_club_is_not_found(pool: PgPool) {
    seed(&pool).await;

    for args in [
        json!({ "world_id": "01JB7Y6Q3M8ZC4R5T9V2K1X0ZZ" }),
        json!({ "world_id": WORLD, "season_id": "01JB7Y6Q3M8ZC4R5T9V2K1X0ZZ" }),
        json!({ "world_id": WORLD, "club_id": "01JB7Y6Q3M8ZC4R5T9V2K1X0ZZ" }),
    ] {
        let code = error_code(request(&pool, args.clone()).await);
        assert_eq!(code, "not_found", "args {args}");
    }
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn bad_args_are_invalid(pool: PgPool) {
    seed(&pool).await;

    for args in [
        json!({}),
        json!({ "world_id": 42 }),
        json!({ "world_id": WORLD, "status": "finished" }),
        json!({ "world_id": WORLD, "limit": 0 }),
        json!({ "world_id": WORLD, "limit": 201 }),
        json!({ "world_id": WORLD, "limit": "ten" }),
        json!({ "world_id": WORLD, "club_id": 7 }),
    ] {
        let code = error_code(request(&pool, args.clone()).await);
        assert_eq!(code, "invalid_args", "args {args}");
    }
}

#[tokio::test]
async fn fixtures_list_without_a_database_returns_database_unavailable() {
    let line = json!({
        "protocol": 0,
        "id": ID,
        "type": "request",
        "body": {
            "name": "fixtures.list",
            "args": { "world_id": WORLD }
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
