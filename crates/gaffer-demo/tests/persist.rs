//! Database-backed persistence tests for the demo.
//!
//! These tests need `DATABASE_URL` pointing at a PostgreSQL role that can
//! create test databases (the local `admin` superuser works).

use gaffer_db::Database;
use gaffer_demo::{DemoConfig, persist_season};
use sqlx::PgPool;

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn persist_writes_a_complete_season(pool: PgPool) {
    let database = Database::from_pool(pool.clone());
    let summary = persist_season(
        &database,
        DemoConfig {
            seed: 7,
            clubs: 8,
            seasons: 1,
        },
        None,
    )
    .await
    .expect("season persists");

    assert_eq!(summary.world_id.len(), 26);
    assert_eq!(summary.clubs, 8);
    assert_eq!(summary.players, 8 * 20 + 28);
    assert_eq!(summary.fixtures, 28 + 14);
    assert_eq!(summary.match_results, 28 + 14);
    assert_eq!(summary.standings, 8);

    let clubs = database
        .list_clubs(&summary.world_id)
        .await
        .expect("clubs load");
    assert_eq!(clubs.len(), 8);

    let standings = database
        .list_standings(&summary.world_id, &summary.season_id)
        .await
        .expect("standings load");
    assert_eq!(standings.len(), 8);
    assert_eq!(standings[0].position, 1);
    assert_eq!(standings.iter().map(|row| row.played).sum::<i32>(), 56);
    assert!(
        standings
            .iter()
            .all(|row| row.points == row.won * 3 + row.drawn),
        "points match wins and draws"
    );
    assert!(
        standings
            .windows(2)
            .all(|pair| pair[0].points >= pair[1].points),
        "standings are ordered by points"
    );

    let fixtures = database
        .list_fixtures(&summary.world_id, &summary.season_id)
        .await
        .expect("fixtures load");
    assert_eq!(fixtures.len(), 42);

    let first = database
        .load_match_result(&summary.world_id, &fixtures[0].id)
        .await
        .expect("result loads")
        .expect("result exists");
    assert!(!first.digest.is_empty());
    assert!(first.report_json.get("home_goals").is_some());

    for (table, expected) in [
        ("world.clubs", summary.clubs),
        ("world.players", summary.players),
        ("world.contracts", summary.contracts),
        ("world.fixtures", summary.fixtures),
        ("world.match_results", summary.match_results),
        ("world.standings", summary.standings),
        ("world.transfers", summary.transfers),
        ("world.player_availability", summary.availability),
    ] {
        let count: i64 =
            sqlx::query_scalar(&format!("SELECT count(*) FROM {table} WHERE world_id = $1"))
                .bind(&summary.world_id)
                .fetch_one(&pool)
                .await
                .expect("count query runs");
        assert_eq!(
            usize::try_from(count).expect("count fits usize"),
            expected,
            "row count mismatch for {table}"
        );
    }

    // The world row must exist so foreign keys hold.
    let world: String = sqlx::query_scalar("SELECT id FROM control.worlds WHERE id = $1")
        .bind(&summary.world_id)
        .fetch_one(&pool)
        .await
        .expect("world row exists");
    assert_eq!(world, summary.world_id);
}
