//! Season awards aggregation exposed by `season.summary`.
//!
//! Each test seeds its own world, fixtures and stored match reports, then
//! exercises the awards block against a real PostgreSQL database via
//! `#[sqlx::test]`.

use gaffer_core::protocol::{Message, ResponseBody};
use gaffer_db::Database;
use gaffer_server::transport::stdio::handle_line_async;
use serde_json::{Value, json};
use sqlx::PgPool;

const ID: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const WORLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const SEASON: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0E1";
const CLUB_A: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0C1";
const CLUB_B: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0C2";
const P1: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0D1";
const P2: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0D2";
const P3: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0D3";
const P4: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0D4";
const P5: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0D5";
const P6: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0D6";
const P7: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0D7";
const P8: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0D8";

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

async fn season_summary(pool: &PgPool) -> Value {
    result(
        request(
            pool,
            "season.summary",
            json!({ "world_id": WORLD, "season_id": SEASON }),
        )
        .await,
    )
}

async fn seed_world(pool: &PgPool) {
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
    .bind(CLUB_A)
    .bind(CLUB_B)
    .execute(pool)
    .await
    .unwrap();

    for (id, name) in [
        (P1, "Uno"),
        (P2, "Dos"),
        (P3, "Tres"),
        (P4, "Cuatro"),
        (P5, "Cinco"),
        (P6, "Seis"),
        (P7, "Siete DB"),
        (P8, "Ocho"),
    ] {
        sqlx::query(
            "INSERT INTO world.players
             (world_id, id, name, birth_date, \"position\", ability, potential)
             VALUES ($1, $2, $3, '2000-06-15', 'forward', 70, 85)",
        )
        .bind(WORLD)
        .bind(id)
        .bind(name)
        .execute(pool)
        .await
        .unwrap();
    }

    sqlx::query(
        "INSERT INTO world.seasons
         (world_id, id, competition_id, edition_id, name, status, seed, starts_on, ends_on)
         VALUES ($1, $2, '01JB7Y6Q3M8ZC4R5T9V2K1X0J1', NULL,
                 'Apertura 2026', 'finished', 42, '2026-01-01', '2026-05-31')",
    )
    .bind(WORLD)
    .bind(SEASON)
    .execute(pool)
    .await
    .unwrap();
}

fn scorer(player_id: &str, player_name: &str, minute: u8, penalty: bool) -> Value {
    json!({
        "player_id": player_id,
        "player_name": player_name,
        "minute": minute,
        "penalty": penalty,
    })
}

fn assist(player_id: &str, player_name: &str, team: &str, minute: u8) -> Value {
    json!({
        "player_id": player_id,
        "player_name": player_name,
        "team": team,
        "minute": minute,
    })
}

fn report(
    home_scorers: Vec<Value>,
    away_scorers: Vec<Value>,
    assists: Option<Vec<Value>>,
) -> Value {
    let mut report = json!({
        "home_goals": home_scorers.len(),
        "away_goals": away_scorers.len(),
        "events": [],
        "home_scorers": home_scorers,
        "away_scorers": away_scorers,
        "injuries": [],
        "cards": [],
        "trace_hash": "test-trace",
    });
    if let Some(assists) = assists {
        report["assists"] = json!(assists);
    }
    report
}

struct Played {
    fixture_id: &'static str,
    round: i32,
    home: &'static str,
    away: &'static str,
    date: &'static str,
    home_goals: i16,
    away_goals: i16,
    report: Value,
}

async fn insert_played(pool: &PgPool, played: Played) {
    sqlx::query(
        "INSERT INTO world.fixtures
         (world_id, id, season_id, \"round\", leg, home_club_id, away_club_id,
          match_date, status)
         VALUES ($1, $2, $3, $4, 1, $5, $6, $7::date, 'played')",
    )
    .bind(WORLD)
    .bind(played.fixture_id)
    .bind(SEASON)
    .bind(played.round)
    .bind(played.home)
    .bind(played.away)
    .bind(played.date)
    .execute(pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO world.match_results
         (world_id, fixture_id, home_goals, away_goals, report_json, digest)
         VALUES ($1, $2, $3, $4, $5::jsonb, 'test-digest')",
    )
    .bind(WORLD)
    .bind(played.fixture_id)
    .bind(played.home_goals)
    .bind(played.away_goals)
    .bind(played.report.to_string())
    .execute(pool)
    .await
    .unwrap();
}

fn awards(summary: &Value) -> &Value {
    summary.get("awards").expect("summary must include awards")
}

fn list_field<'a>(list: &'a Value, field: &str) -> Vec<&'a str> {
    list.as_array()
        .expect("awards list must be an array")
        .iter()
        .map(|entry| entry[field].as_str().expect("field must be a string"))
        .collect()
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn aggregates_goals_assists_clubs_and_sorts_ties_stably(pool: PgPool) {
    seed_world(&pool).await;

    insert_played(
        &pool,
        Played {
            fixture_id: "01JB7Y6Q3M8ZC4R5T9V2K1X0F1",
            round: 1,
            home: CLUB_A,
            away: CLUB_B,
            date: "2026-01-10",
            home_goals: 3,
            away_goals: 1,
            report: report(
                vec![
                    scorer(P1, "Uno", 5, false),
                    scorer(P1, "Uno", 40, false),
                    scorer(P2, "Dos", 70, true),
                ],
                vec![scorer(P3, "Tres", 88, false)],
                Some(vec![
                    assist(P4, "Cuatro", "home", 5),
                    assist(P5, "Cinco", "away", 88),
                ]),
            ),
        },
    )
    .await;

    insert_played(
        &pool,
        Played {
            fixture_id: "01JB7Y6Q3M8ZC4R5T9V2K1X0F2",
            round: 2,
            home: CLUB_B,
            away: CLUB_A,
            date: "2026-01-17",
            home_goals: 2,
            away_goals: 2,
            report: report(
                vec![scorer(P3, "Tres", 12, false), scorer(P6, "Seis", 55, false)],
                vec![scorer(P1, "Uno", 20, false), scorer(P7, "", 78, false)],
                Some(vec![
                    assist(P5, "Cinco", "home", 12),
                    assist(P8, "Ocho", "away", 20),
                ]),
            ),
        },
    )
    .await;

    let summary = season_summary(&pool).await;

    // Existing fields stay untouched.
    assert_eq!(summary["season"]["id"], SEASON);
    assert_eq!(summary["champion"], Value::Null);
    assert_eq!(summary["matches_played"], 2);
    assert_eq!(summary["total_goals"], 8);
    assert_eq!(summary["counts"]["clubs"], 2);
    assert_eq!(summary["counts"]["players"], 8);
    assert_eq!(summary["counts"]["fixtures"], 2);
    assert_eq!(summary["counts"]["results"], 2);

    let awards = awards(&summary);

    // Goals, descending, with ties broken by ascending player_id.
    assert_eq!(
        list_field(&awards["top_scorers"], "player_id"),
        [P1, P3, P2, P6, P7]
    );
    let scorers = awards["top_scorers"].as_array().unwrap();
    assert_eq!(scorers[0]["goals"], 3);
    assert_eq!(scorers[0]["player_name"], "Uno");
    assert_eq!(scorers[0]["club_id"], CLUB_A);
    assert_eq!(scorers[0]["club_name"], "Aguilas");
    assert_eq!(scorers[1]["goals"], 2);
    assert_eq!(scorers[1]["club_id"], CLUB_B);
    assert_eq!(scorers[1]["club_name"], "Zorros");
    // Report name is empty, so the players table supplies the fallback.
    assert_eq!(scorers[4]["player_name"], "Siete DB");
    assert_eq!(scorers[4]["club_id"], CLUB_A);

    // Assists sampled from both fixture sides.
    assert_eq!(
        list_field(&awards["top_assists"], "player_id"),
        [P5, P4, P8]
    );
    let assists = awards["top_assists"].as_array().unwrap();
    assert_eq!(assists[0]["assists"], 2);
    assert_eq!(assists[0]["club_id"], CLUB_B);
    assert_eq!(assists[1]["assists"], 1);
    assert_eq!(assists[1]["club_id"], CLUB_A);

    // MVP = goals * 3 + assists * 2.
    assert_eq!(awards["mvp"]["player_id"], P1);
    assert_eq!(awards["mvp"]["goals"], 3);
    assert_eq!(awards["mvp"]["assists"], 0);
    assert_eq!(awards["mvp"]["score"], 9);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn truncates_both_lists_to_the_top_five(pool: PgPool) {
    seed_world(&pool).await;

    let all = [P1, P2, P3, P4, P5, P6, P7];
    insert_played(
        &pool,
        Played {
            fixture_id: "01JB7Y6Q3M8ZC4R5T9V2K1X0F1",
            round: 1,
            home: CLUB_A,
            away: CLUB_B,
            date: "2026-01-10",
            home_goals: 7,
            away_goals: 0,
            report: report(
                all.iter()
                    .enumerate()
                    .map(|(index, id)| {
                        scorer(id, "Jugador", u8::try_from(index + 1).unwrap(), false)
                    })
                    .collect(),
                vec![],
                Some(
                    all[..6]
                        .iter()
                        .enumerate()
                        .map(|(index, id)| {
                            assist(id, "Jugador", "home", u8::try_from(index + 1).unwrap())
                        })
                        .collect(),
                ),
            ),
        },
    )
    .await;

    let summary = season_summary(&pool).await;
    let awards = awards(&summary);

    assert_eq!(
        list_field(&awards["top_scorers"], "player_id"),
        [P1, P2, P3, P4, P5]
    );
    assert_eq!(
        list_field(&awards["top_assists"], "player_id"),
        [P1, P2, P3, P4, P5]
    );
    // Six players tie on score, goals and assists; the smallest id wins.
    assert_eq!(awards["mvp"]["player_id"], P1);
    assert_eq!(awards["mvp"]["score"], 5);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn old_reports_without_assists_still_aggregate_goals(pool: PgPool) {
    seed_world(&pool).await;

    insert_played(
        &pool,
        Played {
            fixture_id: "01JB7Y6Q3M8ZC4R5T9V2K1X0F1",
            round: 1,
            home: CLUB_A,
            away: CLUB_B,
            date: "2026-01-10",
            home_goals: 1,
            away_goals: 0,
            report: report(vec![scorer(P3, "Tres", 33, false)], vec![], None),
        },
    )
    .await;

    let summary = season_summary(&pool).await;
    let awards = awards(&summary);

    assert_eq!(list_field(&awards["top_scorers"], "player_id"), [P3]);
    assert_eq!(awards["top_scorers"][0]["goals"], 1);
    assert_eq!(awards["top_assists"], json!([]));
    assert_eq!(awards["mvp"]["player_id"], P3);
    assert_eq!(awards["mvp"]["assists"], 0);
    assert_eq!(awards["mvp"]["score"], 3);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn empty_season_returns_empty_awards(pool: PgPool) {
    seed_world(&pool).await;

    let summary = season_summary(&pool).await;
    let awards = awards(&summary);

    assert_eq!(summary["matches_played"], 0);
    assert_eq!(summary["total_goals"], 0);
    assert_eq!(awards["top_scorers"], json!([]));
    assert_eq!(awards["top_assists"], json!([]));
    assert_eq!(awards["mvp"], Value::Null);
}
