//! Database-backed protocol requests, exercised against a real PostgreSQL
//! database via `#[sqlx::test]`.

use gaffer_core::protocol::{Message, ResponseBody};
use gaffer_db::Database;
use gaffer_server::transport::stdio::handle_line_async;
use serde_json::{Value, json};
use sqlx::PgPool;

const ID: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const WORLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const WORLD_OTHER: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AC";
const CLUB_A: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0C1";
const CLUB_B: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0C2";
const PLAYER_A: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0D1";
const PLAYER_B: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0D2";
const PLAYER_C: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0D3";
const SEASON: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0E1";
const FIXTURE_A: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0F1";
const FIXTURE_B: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0F2";
const CONTRACT_A: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0G1";
const CONTRACT_B: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0G2";
const CONTRACT_C: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0G3";
const TRANSFER_A: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0H1";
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

async fn seed(pool: &PgPool) {
    sqlx::query(
        "INSERT INTO control.worlds (id, name, status, created_at) VALUES
         ($1, 'Liga MX', 'running', '2026-01-01T00:00:00Z'),
         ($2, 'Copa', 'lobby', '2026-01-02T00:00:00Z')",
    )
    .bind(WORLD)
    .bind(WORLD_OTHER)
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
    .bind(CLUB_A)
    .bind(CLUB_B)
    .execute(pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO world.players
         (world_id, id, name, birth_date, \"position\", ability, potential)
         VALUES ($1, $2, 'Ana', '2000-06-15', 'forward', 78, 90),
                ($1, $3, 'Beto', '1999-03-02', 'midfielder', 70, 80),
                ($1, $4, 'Carla', '2001-10-20', 'defender', 65, 75)",
    )
    .bind(WORLD)
    .bind(PLAYER_A)
    .bind(PLAYER_B)
    .bind(PLAYER_C)
    .execute(pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO world.contracts
         (world_id, id, player_id, club_id, wage_cents, years_remaining,
          signed_on, expires_on, active)
         VALUES ($1, $2, $3, $4, 1000000, 2, '2026-01-01', '2027-12-31', TRUE),
                ($1, $5, $6, $7, 900000, 2, '2026-01-01', '2027-12-31', TRUE),
                ($1, $8, $9, $4, 800000, 1, '2025-01-01', '2025-12-31', FALSE)",
    )
    .bind(WORLD)
    .bind(CONTRACT_A)
    .bind(PLAYER_A)
    .bind(CLUB_A)
    .bind(CONTRACT_B)
    .bind(PLAYER_B)
    .bind(CLUB_B)
    .bind(CONTRACT_C)
    .bind(PLAYER_C)
    .execute(pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO world.seasons
         (world_id, id, competition_id, edition_id, name, status, seed, starts_on, ends_on)
         VALUES ($1, $2, $3, NULL, 'Apertura 2026', 'finished', 7, '2026-01-01', '2026-05-31')",
    )
    .bind(WORLD)
    .bind(SEASON)
    .bind(COMPETITION)
    .execute(pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO world.season_brackets (world_id, season_id, bracket_json, digest)
         VALUES ($1, $2, $3::jsonb, 'bracket-digest')",
    )
    .bind(WORLD)
    .bind(SEASON)
    .bind(
        json!({
            "champion": "Aguilas",
            "rounds": [
                {
                    "name": "Final",
                    "ties": [
                        {
                            "home": "Aguilas",
                            "away": "Zorros",
                            "legs": [
                                { "home_goals": 2, "away_goals": 0 },
                                { "home_goals": 1, "away_goals": 1 }
                            ],
                            "aggregate": { "home": 3, "away": 1 },
                            "penalties": null,
                            "winner": "Aguilas",
                            "decided_by": "aggregate"
                        }
                    ]
                }
            ]
        })
        .to_string(),
    )
    .execute(pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO world.fixtures
         (world_id, id, season_id, \"round\", leg, home_club_id, away_club_id,
          match_date, status)
         VALUES ($1, $2, $3, 1, 1, $4, $5, '2026-01-10', 'played'),
                ($1, $6, $3, 2, 1, $5, $4, '2026-01-17', 'played')",
    )
    .bind(WORLD)
    .bind(FIXTURE_A)
    .bind(SEASON)
    .bind(CLUB_A)
    .bind(CLUB_B)
    .bind(FIXTURE_B)
    .execute(pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO world.match_results
         (world_id, fixture_id, home_goals, away_goals, report_json, digest)
         VALUES ($1, $2, 2, 1, '{\"events\": []}'::jsonb, 'digest-a'),
                ($1, $3, 0, 0, '{\"events\": []}'::jsonb, 'digest-b')",
    )
    .bind(WORLD)
    .bind(FIXTURE_A)
    .bind(FIXTURE_B)
    .execute(pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO world.standings
         (world_id, season_id, club_id, played, won, drawn, lost,
          goals_for, goals_against, points, \"position\")
         VALUES ($1, $2, $3, 2, 1, 1, 0, 2, 1, 4, 1),
                ($1, $2, $4, 2, 0, 1, 1, 1, 2, 1, 2)",
    )
    .bind(WORLD)
    .bind(SEASON)
    .bind(CLUB_A)
    .bind(CLUB_B)
    .execute(pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO world.transfers
         (world_id, id, season_id, player_id, from_club_id, to_club_id,
          fee_cents, wage_cents)
         VALUES ($1, $2, $3, $4, NULL, $5, 0, 750000)",
    )
    .bind(WORLD)
    .bind(TRANSFER_A)
    .bind(SEASON)
    .bind(PLAYER_A)
    .bind(CLUB_A)
    .execute(pool)
    .await
    .unwrap();
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn world_list_returns_worlds_ordered_by_creation(pool: PgPool) {
    seed(&pool).await;

    let result = result(request(&pool, "world.list", json!({})).await);
    let worlds = result["worlds"].as_array().expect("worlds array");

    assert_eq!(worlds.len(), 2);
    assert_eq!(worlds[0]["id"], WORLD);
    assert_eq!(worlds[0]["name"], "Liga MX");
    assert_eq!(worlds[0]["status"], "running");
    assert!(worlds[0]["created_at"].is_string());
    assert_eq!(worlds[1]["id"], WORLD_OTHER);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn season_list_returns_the_world_seasons(pool: PgPool) {
    seed(&pool).await;

    let result = result(request(&pool, "season.list", json!({ "world_id": WORLD })).await);
    let seasons = result["seasons"].as_array().expect("seasons array");

    assert_eq!(seasons.len(), 1);
    assert_eq!(seasons[0]["id"], SEASON);
    assert_eq!(seasons[0]["world_id"], WORLD);
    assert_eq!(seasons[0]["name"], "Apertura 2026");
    assert_eq!(seasons[0]["status"], "finished");
    assert_eq!(seasons[0]["seed"], 7);
    assert_eq!(seasons[0]["starts_on"], "2026-01-01");
    assert_eq!(seasons[0]["ends_on"], "2026-05-31");
    assert_eq!(seasons[0]["edition_id"], Value::Null);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn league_table_orders_by_position_with_club_names(pool: PgPool) {
    seed(&pool).await;

    let result = result(
        request(
            &pool,
            "league.table",
            json!({ "world_id": WORLD, "season_id": SEASON }),
        )
        .await,
    );
    let rows = result["rows"].as_array().expect("rows array");

    assert_eq!(result["world_id"], WORLD);
    assert_eq!(result["season_id"], SEASON);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["position"], 1);
    assert_eq!(rows[0]["club_id"], CLUB_A);
    assert_eq!(rows[0]["club_name"], "Aguilas");
    assert_eq!(rows[0]["points"], 4);
    assert_eq!(rows[0]["goal_difference"], 1);
    assert_eq!(rows[1]["position"], 2);
    assert_eq!(rows[1]["club_name"], "Zorros");
    assert_eq!(rows[1]["goal_difference"], -1);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn clubs_squad_returns_club_players_and_active_contracts(pool: PgPool) {
    seed(&pool).await;

    let result = result(
        request(
            &pool,
            "clubs.squad",
            json!({ "world_id": WORLD, "club_id": CLUB_A }),
        )
        .await,
    );

    assert_eq!(result["club"]["id"], CLUB_A);
    assert_eq!(result["club"]["name"], "Aguilas");
    assert_eq!(result["club"]["short_name"], "Agu");

    let players = result["players"].as_array().expect("players array");
    assert_eq!(players.len(), 1);
    assert_eq!(players[0]["id"], PLAYER_A);
    assert_eq!(players[0]["name"], "Ana");
    assert_eq!(players[0]["position"], "forward");
    assert_eq!(players[0]["age"], 25);
    assert_eq!(players[0]["wage_cents"], 1_000_000);
    assert_eq!(players[0]["years_remaining"], 2);

    let contracts = result["contracts"].as_array().expect("contracts array");
    assert_eq!(contracts.len(), 1);
    assert_eq!(contracts[0]["id"], CONTRACT_A);
    assert_eq!(contracts[0]["active"], true);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn transfers_list_joins_player_and_club_names(pool: PgPool) {
    seed(&pool).await;

    let all = result(request(&pool, "transfers.list", json!({ "world_id": WORLD })).await);
    let transfers = all["transfers"].as_array().expect("transfers array");
    assert_eq!(transfers.len(), 1);
    assert_eq!(transfers[0]["id"], TRANSFER_A);
    assert_eq!(transfers[0]["player_name"], "Ana");
    assert_eq!(transfers[0]["from_club_id"], Value::Null);
    assert_eq!(transfers[0]["from_club_name"], Value::Null);
    assert_eq!(transfers[0]["to_club_id"], CLUB_A);
    assert_eq!(transfers[0]["to_club_name"], "Aguilas");
    assert_eq!(transfers[0]["fee_cents"], 0);

    let filtered = result(
        request(
            &pool,
            "transfers.list",
            json!({ "world_id": WORLD, "season_id": SEASON }),
        )
        .await,
    );
    assert_eq!(filtered["transfers"].as_array().unwrap().len(), 1);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn season_summary_reports_champion_goals_and_counts(pool: PgPool) {
    seed(&pool).await;

    let result = result(
        request(
            &pool,
            "season.summary",
            json!({ "world_id": WORLD, "season_id": SEASON }),
        )
        .await,
    );

    assert_eq!(result["season"]["id"], SEASON);
    assert_eq!(result["champion"]["club_id"], CLUB_A);
    assert_eq!(result["champion"]["club_name"], "Aguilas");
    assert_eq!(result["matches_played"], 2);
    assert_eq!(result["total_goals"], 3);
    assert_eq!(result["counts"]["clubs"], 2);
    assert_eq!(result["counts"]["players"], 3);
    assert_eq!(result["counts"]["fixtures"], 2);
    assert_eq!(result["counts"]["standings"], 2);
    assert_eq!(result["counts"]["transfers"], 1);
    assert_eq!(result["counts"]["results"], 2);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn season_summary_hides_the_champion_until_the_season_is_finished(pool: PgPool) {
    seed(&pool).await;

    sqlx::query(
        "UPDATE world.seasons SET status = 'scheduled'
         WHERE world_id = $1 AND id = $2",
    )
    .bind(WORLD)
    .bind(SEASON)
    .execute(&pool)
    .await
    .unwrap();

    let result = result(
        request(
            &pool,
            "season.summary",
            json!({ "world_id": WORLD, "season_id": SEASON }),
        )
        .await,
    );

    assert_eq!(result["champion"], Value::Null);
    assert_eq!(result["matches_played"], 2);
    assert_eq!(result["counts"]["standings"], 2);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn liguilla_bracket_returns_the_stored_bracket(pool: PgPool) {
    seed(&pool).await;

    let result = result(
        request(
            &pool,
            "liguilla.bracket",
            json!({ "world_id": WORLD, "season_id": SEASON }),
        )
        .await,
    );

    assert_eq!(result["world_id"], WORLD);
    assert_eq!(result["season_id"], SEASON);
    assert_eq!(result["digest"], "bracket-digest");
    assert!(result["created_at"].is_string());

    let bracket = &result["bracket"];
    assert_eq!(bracket["champion"], "Aguilas");
    let rounds = bracket["rounds"].as_array().expect("rounds array");
    assert_eq!(rounds.len(), 1);
    assert_eq!(rounds[0]["name"], "Final");
    let ties = rounds[0]["ties"].as_array().expect("ties array");
    assert_eq!(ties.len(), 1);
    assert_eq!(ties[0]["winner"], "Aguilas");
    assert_eq!(ties[0]["aggregate"]["home"], 3);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn liguilla_bracket_missing_bracket_returns_not_found(pool: PgPool) {
    seed(&pool).await;
    let season_without_bracket = "01JB7Y6Q3M8ZC4R5T9V2K1X0ZZ";

    let result = request(
        &pool,
        "liguilla.bracket",
        json!({ "world_id": WORLD, "season_id": season_without_bracket }),
    )
    .await;
    assert_eq!(error_code(result), "not_found");
}

#[tokio::test]
async fn liguilla_bracket_without_database_returns_database_unavailable() {
    let line = json!({
        "protocol": 0,
        "id": ID,
        "type": "request",
        "body": {
            "name": "liguilla.bracket",
            "args": { "world_id": WORLD, "season_id": SEASON }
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

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn missing_arguments_return_invalid_args(pool: PgPool) {
    seed(&pool).await;

    let code = error_code(request(&pool, "season.list", json!({})).await);
    assert_eq!(code, "invalid_args");

    let code = error_code(request(&pool, "league.table", json!({ "world_id": WORLD })).await);
    assert_eq!(code, "invalid_args");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn unknown_world_or_season_returns_not_found(pool: PgPool) {
    seed(&pool).await;
    let unknown = "01JB7Y6Q3M8ZC4R5T9V2K1X0ZZ";

    let code = error_code(request(&pool, "season.list", json!({ "world_id": unknown })).await);
    assert_eq!(code, "not_found");

    let code = error_code(
        request(
            &pool,
            "league.table",
            json!({ "world_id": WORLD, "season_id": unknown }),
        )
        .await,
    );
    assert_eq!(code, "not_found");
}
