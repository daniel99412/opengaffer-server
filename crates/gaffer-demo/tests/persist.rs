//! Database-backed persistence tests for the demo.
//!
//! These tests need `DATABASE_URL` pointing at a PostgreSQL role that can
//! create test databases (the local `admin` superuser works).

use gaffer_db::Database;
use gaffer_demo::{ContractKind, DemoConfig, persist_season, run_career};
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
    assert_eq!(summary.seats, 8);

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
        ("world.seats", summary.seats),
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

    // Every club has an AI seat that a manager can claim.
    let seats: Vec<(String, i64, Option<String>)> = sqlx::query_as(
        "SELECT status, version, manager_session_id FROM world.seats WHERE world_id = $1",
    )
    .bind(&summary.world_id)
    .fetch_all(&pool)
    .await
    .expect("seats load");
    assert_eq!(seats.len(), 8);
    assert!(
        seats
            .iter()
            .all(|(status, version, manager)| status == "ai" && *version == 1 && manager.is_none()),
        "seats should start as unclaimed AI seats"
    );

    // The world row must exist so foreign keys hold.
    let world: String = sqlx::query_scalar("SELECT id FROM control.worlds WHERE id = $1")
        .bind(&summary.world_id)
        .fetch_one(&pool)
        .await
        .expect("world row exists");
    assert_eq!(world, summary.world_id);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn persist_writes_a_two_season_career(pool: PgPool) {
    let database = Database::from_pool(pool.clone());
    let config = DemoConfig {
        seed: 7,
        clubs: 8,
        seasons: 2,
    };
    let summary = persist_season(&database, config, None)
        .await
        .expect("career persists");

    assert_eq!(summary.planned_seasons, 2);
    assert_eq!(summary.persisted_seasons, 2);
    assert_eq!(summary.seasons.len(), 2);
    assert_eq!(summary.seats, 8);
    assert_ne!(summary.seasons[0].season_id, summary.seasons[1].season_id);
    assert_eq!(summary.season_id, summary.seasons[0].season_id);

    // Two season rows, each with its own fixtures, results and table.
    let season_rows: i64 =
        sqlx::query_scalar("SELECT count(*) FROM world.seasons WHERE world_id = $1")
            .bind(&summary.world_id)
            .fetch_one(&pool)
            .await
            .expect("season count runs");
    assert_eq!(season_rows, 2);

    assert_eq!(summary.fixtures, 2 * 42);
    assert_eq!(summary.match_results, 2 * 42);
    assert_eq!(summary.standings, 2 * 8);

    let fixtures_per_season: Vec<(String, i64)> = sqlx::query_as(
        "SELECT season_id, count(*) FROM world.fixtures WHERE world_id = $1 GROUP BY season_id",
    )
    .bind(&summary.world_id)
    .fetch_all(&pool)
    .await
    .expect("fixture counts run");
    assert_eq!(fixtures_per_season.len(), 2);
    assert!(
        fixtures_per_season.iter().all(|(_, count)| *count == 42),
        "each season must keep its own 42 fixtures: {fixtures_per_season:?}"
    );

    let standings_per_season: Vec<(String, i64)> = sqlx::query_as(
        "SELECT season_id, count(*) FROM world.standings WHERE world_id = $1 GROUP BY season_id",
    )
    .bind(&summary.world_id)
    .fetch_all(&pool)
    .await
    .expect("standings counts run");
    assert_eq!(standings_per_season.len(), 2);
    assert!(
        standings_per_season.iter().all(|(_, count)| *count == 8),
        "each season must keep its own table: {standings_per_season:?}"
    );

    // The offseason ran between the two seasons: abilities, contracts and
    // budgets were updated, and youth players were inserted.
    assert!(summary.seasons[0].player_updates > 0, "abilities updated");
    assert!(summary.seasons[0].contract_updates > 0, "contracts updated");
    assert_eq!(summary.seasons[0].budget_updates, 8);
    assert!(
        summary
            .seasons
            .iter()
            .any(|season| season.players_inserted > 0),
        "youth or free agents inserted"
    );

    let base_players = 8 * 20 + 28;
    assert!(
        summary.players > base_players,
        "youth intake should grow the roster beyond {base_players}, got {}",
        summary.players
    );

    for (table, expected) in [
        ("world.clubs", summary.clubs),
        ("world.players", summary.players),
        ("world.contracts", summary.contracts),
        ("world.fixtures", summary.fixtures),
        ("world.match_results", summary.match_results),
        ("world.standings", summary.standings),
        ("world.transfers", summary.transfers),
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

    // Every season stores exactly one Liguilla bracket.
    assert_eq!(summary.brackets, 2, "one bracket per persisted season");
    let bracket_rows: i64 =
        sqlx::query_scalar("SELECT count(*) FROM world.season_brackets WHERE world_id = $1")
            .bind(&summary.world_id)
            .fetch_one(&pool)
            .await
            .expect("bracket count runs");
    assert_eq!(bracket_rows, 2);

    // Cross-check the stored state against the deterministic career report.
    let career = run_career(config).expect("career runs in memory");
    let last = &career.seasons[1];

    // Stored brackets match the simulated bracket of their season.
    for (summary_season, report) in summary.seasons.iter().zip(&career.seasons) {
        let bracket = database
            .load_season_bracket(&summary.world_id, &summary_season.season_id)
            .await
            .expect("bracket loads")
            .expect("bracket exists");

        assert!(!bracket.digest.is_empty(), "bracket digest is set");
        assert_eq!(
            bracket.bracket_json["champion"].as_str(),
            report.champion.as_deref(),
            "champion for season {} should match the career",
            report.season
        );

        let rounds = bracket.bracket_json["rounds"]
            .as_array()
            .expect("bracket rounds array");
        assert_eq!(rounds.len(), 3, "quarter-finals, semi-finals and final");
        assert_eq!(
            rounds
                .iter()
                .map(|round| round["ties"].as_array().unwrap().len())
                .sum::<usize>(),
            7,
            "seven ties per eight-club Liguilla"
        );
    }

    // Club budgets match the last offseason's finances.
    for finance in &last.finances {
        let budget: i64 = sqlx::query_scalar(
            "SELECT budget_cents FROM world.clubs WHERE world_id = $1 AND name = $2",
        )
        .bind(&summary.world_id)
        .bind(&finance.club)
        .fetch_one(&pool)
        .await
        .expect("club exists");
        assert_eq!(
            budget,
            finance.budget * 100_000,
            "budget for {} should match the last offseason",
            finance.club
        );
    }

    // Every development change from the last offseason is stored.
    assert!(!last.development.is_empty(), "expected development events");
    for change in &last.development {
        let ability: i16 = sqlx::query_scalar(
            "SELECT ability FROM world.players WHERE world_id = $1 AND name = $2",
        )
        .bind(&summary.world_id)
        .bind(&change.player)
        .fetch_one(&pool)
        .await
        .expect("developed player exists");
        assert_eq!(
            ability,
            i16::from(change.to),
            "ability for {} should match the last offseason",
            change.player
        );
    }

    // Players renewed or signed in the last offseason hold an active contract.
    assert!(!last.contracts.is_empty(), "expected contract events");
    for event in &last.contracts {
        if event.kind == ContractKind::Released {
            continue;
        }
        let active: i64 = sqlx::query_scalar(
            "SELECT count(*)
             FROM world.contracts contract
             JOIN world.players player
               ON player.world_id = contract.world_id
              AND player.id = contract.player_id
             WHERE contract.world_id = $1 AND player.name = $2 AND contract.active",
        )
        .bind(&summary.world_id)
        .bind(&event.player)
        .fetch_one(&pool)
        .await
        .expect("contract query runs");
        assert!(
            active >= 1,
            "{} should hold an active contract after {}",
            event.player,
            event.kind.label()
        );
    }
}
