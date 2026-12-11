//! Database-backed tests for the Liguilla bracket repository.
//!
//! These tests need `DATABASE_URL` pointing at a PostgreSQL role that can
//! create test databases (the local `admin` superuser works).

use gaffer_db::{Database, NewSeasonBracket};
use serde_json::json;
use sqlx::PgPool;

const WORLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const SEASON: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0E1";
const SEASON_OTHER: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0E2";

async fn seed(pool: &PgPool) {
    sqlx::query("INSERT INTO control.worlds (id, name, status) VALUES ($1, 'Liga MX', 'running')")
        .bind(WORLD)
        .execute(pool)
        .await
        .unwrap();

    sqlx::query(
        "INSERT INTO world.seasons
         (world_id, id, competition_id, edition_id, name, status, seed, starts_on, ends_on)
         VALUES ($1, $2, 'COMP', NULL, 'Apertura 2026', 'finished', 7, '2026-01-10', '2026-05-31'),
                ($1, $3, 'COMP', NULL, 'Apertura 2027', 'finished', 7, '2027-01-10', '2027-05-31')",
    )
    .bind(WORLD)
    .bind(SEASON)
    .bind(SEASON_OTHER)
    .execute(pool)
    .await
    .unwrap();
}

fn bracket(champion: &str) -> serde_json::Value {
    json!({
        "champion": champion,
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
                        "winner": champion,
                        "decided_by": "aggregate"
                    }
                ]
            }
        ]
    })
}

#[sqlx::test(migrations = "./migrations")]
async fn save_and_load_a_season_bracket(pool: PgPool) {
    seed(&pool).await;
    let database = Database::from_pool(pool);

    let saved = database
        .save_season_bracket(
            WORLD,
            &NewSeasonBracket {
                season_id: SEASON.to_owned(),
                bracket_json: bracket("Aguilas"),
                digest: "digest-1".to_owned(),
            },
        )
        .await
        .expect("bracket saves");

    assert_eq!(saved.world_id, WORLD);
    assert_eq!(saved.season_id, SEASON);
    assert_eq!(saved.digest, "digest-1");
    assert_eq!(saved.bracket_json["champion"], "Aguilas");

    let loaded = database
        .load_season_bracket(WORLD, SEASON)
        .await
        .expect("bracket loads")
        .expect("bracket exists");

    assert_eq!(loaded.bracket_json, bracket("Aguilas"));
    assert_eq!(loaded.digest, "digest-1");
    assert_eq!(
        loaded.bracket_json["rounds"][0]["ties"][0]["winner"],
        "Aguilas"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn saving_a_bracket_again_upserts_it(pool: PgPool) {
    seed(&pool).await;
    let database = Database::from_pool(pool.clone());

    database
        .save_season_bracket(
            WORLD,
            &NewSeasonBracket {
                season_id: SEASON.to_owned(),
                bracket_json: bracket("Aguilas"),
                digest: "digest-1".to_owned(),
            },
        )
        .await
        .expect("first save succeeds");

    let updated = database
        .save_season_bracket(
            WORLD,
            &NewSeasonBracket {
                season_id: SEASON.to_owned(),
                bracket_json: bracket("Zorros"),
                digest: "digest-2".to_owned(),
            },
        )
        .await
        .expect("second save succeeds");

    assert_eq!(updated.bracket_json["champion"], "Zorros");
    assert_eq!(updated.digest, "digest-2");

    let rows: i64 =
        sqlx::query_scalar("SELECT count(*) FROM world.season_brackets WHERE world_id = $1")
            .bind(WORLD)
            .fetch_one(&pool)
            .await
            .expect("count runs");
    assert_eq!(rows, 1, "upsert must keep one row per season");

    let loaded = database
        .load_season_bracket(WORLD, SEASON)
        .await
        .expect("bracket loads")
        .expect("bracket exists");
    assert_eq!(loaded.bracket_json["champion"], "Zorros");
    assert_eq!(loaded.digest, "digest-2");
}

#[sqlx::test(migrations = "./migrations")]
async fn brackets_are_scoped_by_season(pool: PgPool) {
    seed(&pool).await;
    let database = Database::from_pool(pool);

    database
        .save_season_bracket(
            WORLD,
            &NewSeasonBracket {
                season_id: SEASON.to_owned(),
                bracket_json: bracket("Aguilas"),
                digest: "digest-1".to_owned(),
            },
        )
        .await
        .expect("first bracket saves");

    assert!(
        database
            .load_season_bracket(WORLD, SEASON_OTHER)
            .await
            .expect("query runs")
            .is_none(),
        "a season without a bracket must return None"
    );

    database
        .save_season_bracket(
            WORLD,
            &NewSeasonBracket {
                season_id: SEASON_OTHER.to_owned(),
                bracket_json: bracket("Zorros"),
                digest: "digest-2".to_owned(),
            },
        )
        .await
        .expect("second bracket saves");

    let first = database
        .load_season_bracket(WORLD, SEASON)
        .await
        .expect("first loads")
        .expect("first exists");
    let second = database
        .load_season_bracket(WORLD, SEASON_OTHER)
        .await
        .expect("second loads")
        .expect("second exists");

    assert_eq!(first.bracket_json["champion"], "Aguilas");
    assert_eq!(second.bracket_json["champion"], "Zorros");
}
