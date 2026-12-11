//! Database-backed persistence tests for the demo.
//!
//! These tests need `DATABASE_URL` pointing at a PostgreSQL role that can
//! create test databases (the local `admin` superuser works).

use gaffer_db::Database;
use gaffer_demo::{ContractKind, DemoConfig, create_world, persist_season, run_career};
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

const FRESH_WORLD_A: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const FRESH_WORLD_B: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AC";

/// Reads the `(round, home name, away name)` schedule signature of a world.
async fn schedule_signature(
    database: &Database,
    world_id: &str,
    season_id: &str,
) -> Vec<(i32, String, String)> {
    let clubs: std::collections::HashMap<String, String> = database
        .list_clubs(world_id)
        .await
        .expect("clubs load")
        .into_iter()
        .map(|club| (club.id, club.name))
        .collect();
    let mut signature: Vec<(i32, String, String)> = database
        .list_fixtures(world_id, season_id)
        .await
        .expect("fixtures load")
        .into_iter()
        .map(|fixture| {
            (
                fixture.round,
                clubs
                    .get(&fixture.home_club_id)
                    .cloned()
                    .unwrap_or_default(),
                clubs
                    .get(&fixture.away_club_id)
                    .cloned()
                    .unwrap_or_default(),
            )
        })
        .collect();
    signature.sort();
    signature
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn create_world_writes_an_unplayed_schedule(pool: PgPool) {
    let database = Database::from_pool(pool.clone());
    let summary = create_world(
        &database,
        DemoConfig {
            seed: 42,
            clubs: 8,
            seasons: 1,
        },
        None,
    )
    .await
    .expect("world created");

    assert_eq!(summary.world_id.len(), 26);
    assert_eq!(summary.clubs, 8);
    assert_eq!(summary.players, 8 * 20 + 28);
    assert_eq!(summary.contracts, 8 * 20);
    assert_eq!(summary.fixtures, 28);
    assert_eq!(summary.seats, 8);

    // The season exists, is scheduled and groups the whole round robin.
    let season = database
        .load_season(&summary.world_id, &summary.season_id)
        .await
        .expect("season loads")
        .expect("season exists");
    assert_eq!(season.name, "Apertura 2026");
    assert_eq!(season.status, "scheduled");

    let fixtures = database
        .list_fixtures(&summary.world_id, &summary.season_id)
        .await
        .expect("fixtures load");
    assert_eq!(fixtures.len(), 28);
    assert!(
        fixtures.iter().all(|fixture| fixture.status == "scheduled"),
        "every fixture starts unplayed"
    );
    assert_eq!(
        fixtures
            .iter()
            .map(|fixture| fixture.round)
            .max()
            .expect("fixtures exist"),
        7,
        "an eight-club single round robin has seven matchdays"
    );

    // Every pair of clubs meets exactly once.
    let mut pairs: std::collections::HashSet<(String, String)> = std::collections::HashSet::new();
    for fixture in &fixtures {
        let pair = if fixture.home_club_id < fixture.away_club_id {
            (fixture.home_club_id.clone(), fixture.away_club_id.clone())
        } else {
            (fixture.away_club_id.clone(), fixture.home_club_id.clone())
        };
        assert!(pairs.insert(pair), "duplicate pairing in the schedule");
    }
    assert_eq!(pairs.len(), 28);

    // Nothing has been played: no results, no standings, all fixtures unplayed.
    let unplayed = database
        .list_unplayed_fixtures(&summary.world_id, &summary.season_id)
        .await
        .expect("unplayed fixtures load");
    assert_eq!(unplayed.len(), 28);

    let results: i64 =
        sqlx::query_scalar("SELECT count(*) FROM world.match_results WHERE world_id = $1")
            .bind(&summary.world_id)
            .fetch_one(&pool)
            .await
            .expect("result count runs");
    assert_eq!(results, 0);

    let standings = database
        .list_standings(&summary.world_id, &summary.season_id)
        .await
        .expect("standings load");
    assert!(standings.is_empty(), "a fresh world has no standing rows");

    // Every generated player holds an active contract with their club.
    let active_contracts: i64 =
        sqlx::query_scalar("SELECT count(*) FROM world.contracts WHERE world_id = $1 AND active")
            .bind(&summary.world_id)
            .fetch_one(&pool)
            .await
            .expect("contract count runs");
    assert_eq!(active_contracts, 160);

    // Every club has a legal XI available for the simulation engine.
    let clubs = database
        .list_clubs(&summary.world_id)
        .await
        .expect("clubs load");
    assert_eq!(clubs.len(), 8);
    for club in &clubs {
        let players = database
            .list_players(&summary.world_id, &club.id)
            .await
            .expect("squad loads");
        assert!(
            players.len() >= 11,
            "club {} has only {} players",
            club.name,
            players.len()
        );
    }

    // Every club has an unclaimed AI seat.
    let seats = database
        .list_seats(&summary.world_id)
        .await
        .expect("seats load");
    assert_eq!(seats.len(), 8);
    let club_ids: std::collections::HashSet<&String> = clubs.iter().map(|club| &club.id).collect();
    assert!(
        seats
            .iter()
            .all(|seat| seat.status == "ai" && seat.manager_session_id.is_none()),
        "seats should start as unclaimed AI seats"
    );
    assert!(
        seats.iter().all(|seat| club_ids.contains(&seat.club_id)),
        "every club needs a seat"
    );

    let status: String = sqlx::query_scalar("SELECT status FROM control.worlds WHERE id = $1")
        .bind(&summary.world_id)
        .fetch_one(&pool)
        .await
        .expect("world row exists");
    assert_eq!(status, "lobby");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn create_world_twice_with_distinct_world_ids(pool: PgPool) {
    let database = Database::from_pool(pool.clone());
    let config = DemoConfig {
        seed: 42,
        clubs: 8,
        seasons: 1,
    };

    let first = create_world(&database, config, None)
        .await
        .expect("first world created");
    let second = create_world(&database, config, None)
        .await
        .expect("second world created");

    assert_ne!(first.world_id, second.world_id);
    assert_ne!(first.season_id, second.season_id);

    for summary in [&first, &second] {
        let fixtures = database
            .list_fixtures(&summary.world_id, &summary.season_id)
            .await
            .expect("fixtures load");
        assert_eq!(fixtures.len(), 28);
        assert_eq!(summary.seats, 8);
    }
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn same_seed_produces_stable_world_content(pool: PgPool) {
    let database = Database::from_pool(pool.clone());
    let config = DemoConfig {
        seed: 42,
        clubs: 8,
        seasons: 1,
    };

    let first = create_world(&database, config, Some(FRESH_WORLD_A.to_owned()))
        .await
        .expect("first world created");
    let second = create_world(&database, config, Some(FRESH_WORLD_B.to_owned()))
        .await
        .expect("second world created");

    let mut first_clubs: Vec<String> = database
        .list_clubs(&first.world_id)
        .await
        .expect("clubs load")
        .into_iter()
        .map(|club| club.name)
        .collect();
    let mut second_clubs: Vec<String> = database
        .list_clubs(&second.world_id)
        .await
        .expect("clubs load")
        .into_iter()
        .map(|club| club.name)
        .collect();
    first_clubs.sort();
    second_clubs.sort();
    assert_eq!(first_clubs, second_clubs, "same seed, same clubs");

    let mut first_players: Vec<String> =
        sqlx::query_scalar("SELECT name FROM world.players WHERE world_id = $1 ORDER BY id")
            .bind(&first.world_id)
            .fetch_all(&pool)
            .await
            .expect("players load");
    let mut second_players: Vec<String> =
        sqlx::query_scalar("SELECT name FROM world.players WHERE world_id = $1 ORDER BY id")
            .bind(&second.world_id)
            .fetch_all(&pool)
            .await
            .expect("players load");
    first_players.sort();
    second_players.sort();
    assert_eq!(first_players, second_players, "same seed, same players");

    assert_eq!(
        schedule_signature(&database, &first.world_id, &first.season_id).await,
        schedule_signature(&database, &second.world_id, &second.season_id).await,
        "same seed, same round-robin pairings"
    );
}
