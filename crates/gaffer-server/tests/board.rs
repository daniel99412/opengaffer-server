//! Board objectives (`world.create`, `world.offseason`, `clubs.board`),
//! exercised against a real PostgreSQL database.

use chrono::NaiveDate;
use gaffer_core::protocol::{Message, ResponseBody};
use gaffer_db::{
    Database, NewBoardObjective, NewClub, NewContract, NewFixture, NewMatchResult, NewPlayer,
    NewSeason,
};
use gaffer_rules::{Legs, TeamId, round_robin};
use gaffer_server::transport::stdio::handle_line_async;
use serde_json::{Value, json};
use sqlx::PgPool;

const ID: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const WORLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const SEASON: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0E1";
const COMPETITION: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0J1";

/// Clubs in the controlled offseason world.
const CLUBS: usize = 9;
/// Clubs that actually play the closed season (club 8 has no standings).
const PLAYING_CLUBS: usize = 8;
/// Players per seeded club.
const SQUAD: usize = 16;

const POSITIONS: [&str; SQUAD] = [
    "goalkeeper",
    "goalkeeper",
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
];

fn date(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

fn start_date() -> NaiveDate {
    date(2026, 1, 1)
}

fn end_date() -> NaiveDate {
    date(2026, 5, 31)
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
    id('P', club * SQUAD + slot)
}

fn contract_id(club: usize, slot: usize) -> String {
    id('K', club * SQUAD + slot)
}

fn fixture_id(index: usize) -> String {
    id('F', index)
}

fn expected_tier(rank: usize) -> (&'static str, i32) {
    match rank {
        1..=2 => ("title", 1),
        3..=6 => ("top4", 4),
        7..=12 => ("top8", 8),
        _ => ("survive", 15),
    }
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

async fn login(pool: &PgPool, display_name: &str, password: &str) -> String {
    result(
        request(
            pool,
            "session.create",
            json!({ "display_name": display_name, "password": password }),
        )
        .await,
    )["token"]
        .as_str()
        .expect("token")
        .to_owned()
}

async fn acquire_host(pool: &PgPool, world: &str, token: &str) {
    result(
        request(
            pool,
            "host.acquire",
            json!({ "world_id": world, "token": token }),
        )
        .await,
    );
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn world_create_assigns_tiered_objectives_at_confidence_60(pool: PgPool) {
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    let created = result(
        request(
            &pool,
            "world.create",
            json!({ "name": "Liga MX de prueba", "seed": 7, "token": token }),
        )
        .await,
    );

    let world_id = created["world_id"].as_str().expect("world_id").to_owned();
    let season_id = created["season_id"].as_str().expect("season_id").to_owned();
    assert_eq!(created["clubs"], json!(18));
    assert_eq!(created["objectives"], json!(18));

    let rows: Vec<(String, String, i32, i32, String, i32)> = sqlx::query_as(
        "SELECT objective.club_id, objective.expectation, objective.target_position,
                objective.confidence, objective.status, club.reputation
         FROM world.board_objectives objective
         JOIN world.clubs club
           ON club.world_id = objective.world_id
          AND club.id = objective.club_id
         WHERE objective.world_id = $1 AND objective.season_id = $2
         ORDER BY club.reputation DESC, club.id ASC",
    )
    .bind(&world_id)
    .bind(&season_id)
    .fetch_all(&pool)
    .await
    .unwrap();

    assert_eq!(rows.len(), 18);

    let mut tier_counts = std::collections::HashMap::new();
    for (index, (club_id, expectation, target, confidence, status, _)) in rows.iter().enumerate() {
        let (expected_expectation, expected_target) = expected_tier(index + 1);
        assert_eq!(
            expectation,
            expected_expectation,
            "club {club_id} rank {}",
            index + 1
        );
        assert_eq!(
            *target,
            expected_target,
            "club {club_id} rank {}",
            index + 1
        );
        assert_eq!(*confidence, 60, "club {club_id} starts at 60");
        assert_eq!(status, "pending", "club {club_id} starts pending");
        *tier_counts.entry(expectation.as_str()).or_insert(0usize) += 1;
    }

    assert_eq!(tier_counts.get("title"), Some(&2));
    assert_eq!(tier_counts.get("top4"), Some(&4));
    assert_eq!(tier_counts.get("top8"), Some(&6));
    assert_eq!(tier_counts.get("survive"), Some(&6));
}

/// Seeds a world with `CLUBS` clubs. Only the first `PLAYING_CLUBS` play a
/// completed round-robin so the last club has no standings row.
///
/// Results are deterministic: the lower club id always wins, so the final table
/// is exactly club 0, 1, ..., 7.
async fn seed_offseason(pool: &PgPool) {
    let db = Database::from_pool(pool.clone());
    db.create_world_if_missing(WORLD, "Liga MX").await.unwrap();
    db.create_season(
        WORLD,
        &NewSeason {
            id: SEASON.to_owned(),
            competition_id: COMPETITION.to_owned(),
            edition_id: None,
            name: "Apertura 2026".to_owned(),
            status: "scheduled".to_owned(),
            seed: 7,
            starts_on: start_date(),
            ends_on: end_date(),
        },
    )
    .await
    .unwrap();

    for club in 0..CLUBS {
        let club_id = club_id(club);
        db.insert_club(
            WORLD,
            &NewClub {
                id: club_id.clone(),
                name: format!("Club {club}"),
                short_name: format!("C{club}"),
                budget_cents: 5_000_000,
                wage_budget_cents: 20_000_000,
                reputation: 100 - i32::try_from(club).unwrap() * 5,
            },
        )
        .await
        .unwrap();

        for (slot, role) in POSITIONS.iter().enumerate() {
            let player = player_id(club, slot);
            let (birth_date, ability, potential) = match slot {
                0..=5 => (date(2007, 1, 1), 60, 95),
                6..=11 => (date(1998, 1, 1), 70, 85),
                _ => (date(1987, 1, 1), 65, 85),
            };
            db.insert_player(
                WORLD,
                &NewPlayer {
                    id: player.clone(),
                    name: format!("Player {club}-{slot}"),
                    birth_date,
                    position: (*role).to_owned(),
                    ability: ability + i16::try_from(club % 5).unwrap(),
                    potential,
                },
            )
            .await
            .unwrap();
            db.insert_contract(
                WORLD,
                &NewContract {
                    id: contract_id(club, slot),
                    player_id: player,
                    club_id: club_id.clone(),
                    wage_cents: 100_000,
                    years_remaining: if slot == 0 || slot == 15 { 1 } else { 2 },
                    signed_on: start_date(),
                    expires_on: date(2026, 12, 31),
                    active: true,
                },
            )
            .await
            .unwrap();
        }
    }

    let mut teams: Vec<TeamId> = (0..PLAYING_CLUBS)
        .map(|club| TeamId::new(club_id(club)))
        .collect();
    teams.sort_by(|left, right| left.as_str().cmp(right.as_str()));
    let schedule = round_robin(&teams, Legs::Single).unwrap();

    for (index, fixture) in schedule.iter().enumerate() {
        let fixture_id = fixture_id(index);
        let round = i32::try_from(fixture.round).unwrap();
        db.insert_fixture(
            WORLD,
            &NewFixture {
                id: fixture_id.clone(),
                season_id: SEASON.to_owned(),
                round,
                leg: i16::from(fixture.leg),
                home_club_id: fixture.home.as_str().to_owned(),
                away_club_id: fixture.away.as_str().to_owned(),
                match_date: start_date()
                    .checked_add_days(chrono::Days::new(
                        u64::try_from(round.saturating_sub(1)).unwrap() * 7,
                    ))
                    .unwrap(),
                status: "scheduled".to_owned(),
            },
        )
        .await
        .unwrap();

        // The lower id always wins, so final positions follow club index.
        let home_wins = fixture.home.as_str() < fixture.away.as_str();
        let (home_goals, away_goals) = if home_wins { (2, 0) } else { (0, 2) };
        db.record_match_result(
            WORLD,
            &NewMatchResult {
                fixture_id,
                home_goals,
                away_goals,
                report_json: json!({ "events": [] }),
                digest: format!("digest-{index}"),
            },
        )
        .await
        .unwrap();
    }

    // First-season objectives with hand-picked targets so both outcomes and
    // both confidence clamps are exercised.
    let first_season = [
        // club, expectation, target, confidence
        (0usize, "title", 1, 60),
        (1, "title", 1, 25),
        (2, "top4", 4, 85),
        (3, "top4", 4, 60),
        (4, "top4", 4, 50),
        (5, "top8", 8, 60),
        (6, "top8", 8, 35),
        (7, "top8", 8, 60),
        (8, "top8", 8, 80),
    ];

    for (club, expectation, target, confidence) in first_season {
        db.insert_board_objective(
            WORLD,
            &NewBoardObjective {
                season_id: SEASON.to_owned(),
                club_id: club_id(club),
                expectation: expectation.to_owned(),
                target_position: target,
                confidence,
                status: "pending".to_owned(),
            },
        )
        .await
        .unwrap();
    }

    db.ensure_seats_for_world(WORLD).await.unwrap();
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn offseason_marks_objectives_and_carries_confidence(pool: PgPool) {
    seed_offseason(&pool).await;
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, WORLD, &token).await;

    let body = result(
        request(
            &pool,
            "world.offseason",
            json!({ "world_id": WORLD, "season_id": SEASON, "token": token }),
        )
        .await,
    );

    let next_season_id = body["next_season"]["id"]
        .as_str()
        .expect("next id")
        .to_owned();
    assert_eq!(body["objectives"], json!(CLUBS));

    // Closed season: statuses follow final position vs target; the club without
    // standings fails.
    let closed: Vec<(String, String, i32, i32, Option<i32>)> = sqlx::query_as(
        "SELECT objective.club_id, objective.status, objective.target_position,
                objective.confidence, standing.\"position\"
         FROM world.board_objectives objective
         LEFT JOIN world.standings standing
           ON standing.world_id = objective.world_id
          AND standing.season_id = objective.season_id
          AND standing.club_id = objective.club_id
         WHERE objective.world_id = $1 AND objective.season_id = $2
         ORDER BY objective.club_id",
    )
    .bind(WORLD)
    .bind(SEASON)
    .fetch_all(&pool)
    .await
    .unwrap();

    assert_eq!(closed.len(), CLUBS);

    let mut next_confidence: std::collections::HashMap<String, i32> =
        std::collections::HashMap::new();
    for (club, status, target, confidence, position) in &closed {
        let met = position.is_some_and(|position| position <= *target);
        let expected_status = if met { "met" } else { "failed" };
        assert_eq!(status, expected_status, "closed status for {club}");

        let expected_confidence = match position {
            Some(_) => (confidence + if met { 10 } else { -10 }).clamp(20, 90),
            None => 60,
        };
        next_confidence.insert(club.clone(), expected_confidence);
    }

    // The deterministic table makes the clamps explicit.
    assert_eq!(next_confidence[&club_id(1)], 20, "failed 25 clamps to 20");
    assert_eq!(next_confidence[&club_id(2)], 90, "met 85 clamps to 90");
    assert_eq!(
        next_confidence[&club_id(8)],
        60,
        "no standings resets to 60"
    );
    assert_eq!(
        closed
            .iter()
            .find(|(club, ..)| *club == club_id(8))
            .map(|(_, status, ..)| status.as_str()),
        Some("failed")
    );

    // Next season: one pending objective per club, tiered by reputation, with
    // the carried confidence.
    let next: Vec<(String, String, i32, i32, String, i32)> = sqlx::query_as(
        "SELECT objective.club_id, objective.expectation, objective.target_position,
                objective.confidence, objective.status, club.reputation
         FROM world.board_objectives objective
         JOIN world.clubs club
           ON club.world_id = objective.world_id
          AND club.id = objective.club_id
         WHERE objective.world_id = $1 AND objective.season_id = $2
         ORDER BY club.reputation DESC, club.id ASC",
    )
    .bind(WORLD)
    .bind(&next_season_id)
    .fetch_all(&pool)
    .await
    .unwrap();

    assert_eq!(next.len(), CLUBS);
    for (index, (club, expectation, target, confidence, status, _)) in next.iter().enumerate() {
        let (expected_expectation, expected_target) = expected_tier(index + 1);
        assert_eq!(expectation, expected_expectation, "next tier for {club}");
        assert_eq!(*target, expected_target, "next target for {club}");
        assert_eq!(status, "pending", "next status for {club}");
        assert_eq!(
            *confidence, next_confidence[club],
            "carried confidence for {club}"
        );
    }
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn clubs_board_returns_current_objective_and_history(pool: PgPool) {
    seed_offseason(&pool).await;
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, WORLD, &token).await;

    let body = result(
        request(
            &pool,
            "world.offseason",
            json!({ "world_id": WORLD, "season_id": SEASON, "token": token }),
        )
        .await,
    );
    let next_season_id = body["next_season"]["id"]
        .as_str()
        .expect("next id")
        .to_owned();

    // Defaults to the newest season (the one just created).
    let board = result(
        request(
            &pool,
            "clubs.board",
            json!({ "world_id": WORLD, "club_id": club_id(0) }),
        )
        .await,
    );
    assert_eq!(board["world_id"], json!(WORLD));
    assert_eq!(board["club_id"], json!(club_id(0)));
    assert_eq!(board["club_name"], json!("Club 0"));
    assert_eq!(board["season_id"], json!(next_season_id));
    assert_eq!(board["objective"]["expectation"], json!("title"));
    assert_eq!(board["objective"]["target_position"], json!(1));
    assert_eq!(board["objective"]["confidence"], json!(70));
    assert_eq!(board["objective"]["status"], json!("pending"));
    assert!(board["objective"]["updated_at"].is_string());

    let history = board["history"].as_array().expect("history array");
    assert_eq!(history.len(), 2, "two seasons of history");
    assert_eq!(history[0]["season_id"], json!(next_season_id));
    assert_eq!(history[1]["season_id"], json!(SEASON));
    assert_eq!(history[1]["status"], json!("met"));

    // Respects an explicit older season and trims future history.
    let old = result(
        request(
            &pool,
            "clubs.board",
            json!({ "world_id": WORLD, "club_id": club_id(1), "season_id": SEASON }),
        )
        .await,
    );
    assert_eq!(old["season_id"], json!(SEASON));
    assert_eq!(old["objective"]["expectation"], json!("title"));
    assert_eq!(old["objective"]["target_position"], json!(1));
    assert_eq!(old["objective"]["confidence"], json!(25));
    assert_eq!(old["objective"]["status"], json!("failed"));
    assert_eq!(
        old["history"].as_array().expect("history").len(),
        1,
        "history stops at the requested season"
    );

    // Unknown world, club and season are not found.
    assert_eq!(
        error_code(
            request(
                &pool,
                "clubs.board",
                json!({ "world_id": "01JB7Y6Q3M8ZC4R5T9V2K1X0ZZ", "club_id": club_id(0) }),
            )
            .await
        ),
        "not_found"
    );
    assert_eq!(
        error_code(
            request(
                &pool,
                "clubs.board",
                json!({ "world_id": WORLD, "club_id": "01JB7Y6Q3M8ZC4R5T9V2K1X0ZZ" }),
            )
            .await
        ),
        "not_found"
    );
    assert_eq!(
        error_code(
            request(
                &pool,
                "clubs.board",
                json!({ "world_id": WORLD, "club_id": club_id(0), "season_id": "01JB7Y6Q3M8ZC4R5T9V2K1X0ZZ" }),
            )
            .await
        ),
        "not_found"
    );
    assert_eq!(
        error_code(request(&pool, "clubs.board", json!({})).await),
        "invalid_args"
    );
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn clubs_board_is_null_for_a_club_without_an_objective(pool: PgPool) {
    let db = Database::from_pool(pool.clone());
    db.create_world_if_missing(WORLD, "Liga MX").await.unwrap();
    db.create_season(
        WORLD,
        &NewSeason {
            id: SEASON.to_owned(),
            competition_id: COMPETITION.to_owned(),
            edition_id: None,
            name: "Apertura 2026".to_owned(),
            status: "scheduled".to_owned(),
            seed: 7,
            starts_on: start_date(),
            ends_on: end_date(),
        },
    )
    .await
    .unwrap();
    db.insert_club(
        WORLD,
        &NewClub {
            id: club_id(0),
            name: "Club 0".to_owned(),
            short_name: "C0".to_owned(),
            budget_cents: 0,
            wage_budget_cents: 0,
            reputation: 50,
        },
    )
    .await
    .unwrap();

    let board = result(
        request(
            &pool,
            "clubs.board",
            json!({ "world_id": WORLD, "club_id": club_id(0) }),
        )
        .await,
    );
    assert_eq!(board["season_id"], json!(SEASON));
    assert!(board["objective"].is_null());
    assert_eq!(board["history"].as_array().expect("history").len(), 0);
}

#[tokio::test]
async fn clubs_board_without_database_returns_database_unavailable() {
    let line = json!({
        "protocol": 0,
        "id": ID,
        "type": "request",
        "body": {
            "name": "clubs.board",
            "args": { "world_id": WORLD, "club_id": club_id(0) }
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
