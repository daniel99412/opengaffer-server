//! Persistent injuries with deterministic recovery, exercised against a real
//! PostgreSQL database.

use chrono::NaiveDate;
use gaffer_core::protocol::{Message, ResponseBody};
use gaffer_db::{
    Database, NewClub, NewContract, NewFixture, NewMatchResult, NewPlayer, NewPlayerAvailability,
    NewSeason,
};
use gaffer_server::transport::stdio::{handle_line, handle_line_async};
use serde_json::{Value, json};
use sqlx::PgPool;

const ID: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const WORLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const SEASON: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0E1";
const COMPETITION: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0J1";

/// Clubs seeded per world.
const CLUBS: usize = 4;
/// Players per club; one more than a legal eleven so an injury always leaves one.
const SQUAD: usize = 12;

const POSITIONS: [&str; SQUAD] = [
    "goalkeeper",
    "defender",
    "defender",
    "defender",
    "defender",
    "midfielder",
    "midfielder",
    "midfielder",
    "midfielder",
    "forward",
    "forward",
    "forward",
];

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 1, day).unwrap()
}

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

fn fixture_id(round: usize, index: usize) -> String {
    id('F', (round - 1) * 2 + index)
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

async fn acquire_host(pool: &PgPool, token: &str) {
    result(
        request(
            pool,
            "host.acquire",
            json!({ "world_id": WORLD, "token": token }),
        )
        .await,
    );
}

async fn advance(pool: &PgPool, token: &str) -> Value {
    result(
        request(
            pool,
            "world.advance",
            json!({ "world_id": WORLD, "season_id": SEASON, "token": token }),
        )
        .await,
    )
}

/// Seeds a world with `rounds` matchdays of two fixtures each.
async fn seed(pool: &PgPool, rounds: usize) {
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
            starts_on: date(1),
            ends_on: date(31),
        },
    )
    .await
    .unwrap();

    for club in 0..CLUBS {
        db.insert_club(
            WORLD,
            &NewClub {
                id: club_id(club),
                name: format!("Club {club}"),
                short_name: format!("C{club}"),
                budget_cents: 0,
                wage_budget_cents: 0,
                reputation: 50,
            },
        )
        .await
        .unwrap();

        for (slot, role) in POSITIONS.iter().enumerate() {
            let player = player_id(club, slot);
            db.insert_player(
                WORLD,
                &NewPlayer {
                    id: player.clone(),
                    name: format!("Player {club}-{slot}"),
                    birth_date: date(1),
                    position: (*role).to_owned(),
                    ability: 60 + i16::try_from(slot).unwrap(),
                    potential: 90,
                },
            )
            .await
            .unwrap();
            db.insert_contract(
                WORLD,
                &NewContract {
                    id: contract_id(club, slot),
                    player_id: player,
                    club_id: club_id(club),
                    wage_cents: 0,
                    years_remaining: 1,
                    signed_on: date(1),
                    expires_on: date(28),
                    active: true,
                },
            )
            .await
            .unwrap();
        }
    }

    let pairings: [[(usize, usize); 2]; 3] = [[(0, 1), (2, 3)], [(0, 2), (1, 3)], [(0, 3), (1, 2)]];
    assert!(rounds <= pairings.len(), "seed only knows three matchdays");

    for (round, matchday) in pairings.iter().enumerate().take(rounds) {
        for (index, (home, away)) in matchday.iter().enumerate() {
            db.insert_fixture(
                WORLD,
                &NewFixture {
                    id: fixture_id(round + 1, index),
                    season_id: SEASON.to_owned(),
                    round: i32::try_from(round + 1).unwrap(),
                    leg: 1,
                    home_club_id: club_id(*home),
                    away_club_id: club_id(*away),
                    match_date: date(10 + u32::try_from(round).unwrap() * 7),
                    status: "scheduled".to_owned(),
                },
            )
            .await
            .unwrap();
        }
    }
}

/// Writes a stored result whose only incident is an injury for `player`.
async fn store_injury_result(pool: &PgPool, fixture_id: &str, player: &str, team: &str) {
    let db = Database::from_pool(pool.clone());
    db.record_match_result(
        WORLD,
        &NewMatchResult {
            fixture_id: fixture_id.to_owned(),
            home_goals: 0,
            away_goals: 0,
            report_json: json!({
                "home_goals": 0,
                "away_goals": 0,
                "events": [],
                "home_scorers": [],
                "away_scorers": [],
                "injuries": [
                    {
                        "player_id": player,
                        "player_name": "Crafted",
                        "team": team,
                        "minute": 23
                    }
                ],
                "cards": [],
                "trace_hash": "crafted-injury"
            }),
            digest: "crafted-injury".to_owned(),
        },
    )
    .await
    .unwrap();
}

async fn injury_for(pool: &PgPool, player: &str) -> Option<(i16, String)> {
    sqlx::query_as(
        "SELECT matches_remaining, reason FROM world.player_availability
         WHERE world_id = $1 AND player_id = $2 AND kind = 'injury'",
    )
    .bind(WORLD)
    .bind(player)
    .fetch_optional(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn injury_blocks_the_next_round_and_expires(pool: PgPool) {
    seed(&pool, 3).await;
    let db = Database::from_pool(pool.clone());

    let injured = player_id(0, 5);
    let fixtures = db.list_fixtures(WORLD, SEASON).await.unwrap();
    let first = fixtures
        .iter()
        .find(|fixture| fixture.round == 1 && fixture.home_club_id == club_id(0))
        .expect("round-one home fixture");
    store_injury_result(&pool, &first.id, &injured, "home").await;

    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;
    let body = advance(&pool, &token).await;
    assert_eq!(body["rounds"], json!([1]));

    let (matches_remaining, reason) = injury_for(&pool, &injured)
        .await
        .expect("injury row must be created from the stored report");
    assert!(
        (1..=4).contains(&matches_remaining),
        "duration must be 1..=4, got {matches_remaining}"
    );
    assert_eq!(reason, "injury (round 1)");

    // The knock applies from round 2: the injured player is not selectable.
    let club = db.load_club(WORLD, &club_id(0)).await.unwrap().unwrap();
    let snapshot = gaffer_server::advance::build_team_snapshot(&db, WORLD, SEASON, &club)
        .await
        .unwrap();
    assert!(
        snapshot.players.iter().all(|player| player.id != injured),
        "injured player must not be selected for round 2"
    );

    // Fast-forward the recovery to its last match; round 2 consumes it.
    sqlx::query(
        "UPDATE world.player_availability SET matches_remaining = 1
         WHERE world_id = $1 AND player_id = $2 AND kind = 'injury'",
    )
    .bind(WORLD)
    .bind(&injured)
    .execute(&pool)
    .await
    .unwrap();

    advance(&pool, &token).await;
    assert_eq!(injury_for(&pool, &injured).await, None);

    // Round 3 finds the player healthy and selectable again.
    let snapshot = gaffer_server::advance::build_team_snapshot(&db, WORLD, SEASON, &club)
        .await
        .unwrap();
    assert!(
        snapshot.players.iter().any(|player| player.id == injured),
        "recovered player must be selectable again"
    );
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn injuries_decrement_for_playing_clubs_and_delete_at_zero(pool: PgPool) {
    seed(&pool, 2).await;
    let db = Database::from_pool(pool.clone());

    let injured = player_id(0, 5);
    db.set_player_availability(
        WORLD,
        &NewPlayerAvailability {
            player_id: injured.clone(),
            kind: "injury".to_owned(),
            reason: "knock".to_owned(),
            matches_remaining: 2,
        },
    )
    .await
    .unwrap();

    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    // Round 1 is missed, so the clock drops from two to one.
    advance(&pool, &token).await;
    assert_eq!(injury_for(&pool, &injured).await.map(|row| row.0), Some(1));

    // Round 2 consumes the last match and the row is deleted.
    advance(&pool, &token).await;
    assert_eq!(injury_for(&pool, &injured).await, None);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn repeated_injuries_extend_via_max(pool: PgPool) {
    seed(&pool, 1).await;
    let db = Database::from_pool(pool.clone());

    let injured = player_id(0, 5);
    let fixtures = db.list_fixtures(WORLD, SEASON).await.unwrap();
    let fixture = fixtures
        .iter()
        .find(|fixture| fixture.round == 1)
        .expect("round-one fixture");
    store_injury_result(&pool, &fixture.id, &injured, "home").await;

    db.apply_round_injuries(WORLD, SEASON, &[], 1)
        .await
        .unwrap();
    let (base, _) = injury_for(&pool, &injured).await.expect("injury row");
    assert!((1..=4).contains(&base));

    // A shorter existing injury is never shortened by a new knock.
    sqlx::query(
        "UPDATE world.player_availability SET matches_remaining = 1
         WHERE world_id = $1 AND player_id = $2 AND kind = 'injury'",
    )
    .bind(WORLD)
    .bind(&injured)
    .execute(&pool)
    .await
    .unwrap();
    db.apply_round_injuries(WORLD, SEASON, &[], 1)
        .await
        .unwrap();
    assert_eq!(
        injury_for(&pool, &injured).await.map(|row| row.0),
        Some(base.max(1))
    );

    // A longer existing injury stays longer than the new roll.
    sqlx::query(
        "UPDATE world.player_availability SET matches_remaining = 10
         WHERE world_id = $1 AND player_id = $2 AND kind = 'injury'",
    )
    .bind(WORLD)
    .bind(&injured)
    .execute(&pool)
    .await
    .unwrap();
    db.apply_round_injuries(WORLD, SEASON, &[], 1)
        .await
        .unwrap();
    assert_eq!(injury_for(&pool, &injured).await.map(|row| row.0), Some(10));
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn clubs_squad_reports_injured_matches(pool: PgPool) {
    seed(&pool, 0).await;
    let db = Database::from_pool(pool.clone());

    let injured = player_id(0, 4);
    let fit = player_id(0, 5);
    db.set_player_availability(
        WORLD,
        &NewPlayerAvailability {
            player_id: injured.clone(),
            kind: "injury".to_owned(),
            reason: "hamstring".to_owned(),
            matches_remaining: 2,
        },
    )
    .await
    .unwrap();

    let body = result(
        request(
            &pool,
            "clubs.squad",
            json!({ "world_id": WORLD, "club_id": club_id(0) }),
        )
        .await,
    );
    let players = body["players"].as_array().expect("players array");

    let injured_row = players
        .iter()
        .find(|player| player["id"] == json!(injured))
        .expect("injured player");
    assert_eq!(injured_row["injured_matches"], 2);
    assert_eq!(injured_row["banned_matches"], 0);

    let fit_row = players
        .iter()
        .find(|player| player["id"] == json!(fit))
        .expect("fit player");
    assert_eq!(fit_row["injured_matches"], 0);
    // The existing fields survive.
    assert!(fit_row["ability"].is_number());
    assert!(fit_row["banned_matches"].is_number());
}

#[test]
fn clubs_squad_without_a_database_returns_database_unavailable() {
    let line = json!({
        "protocol": 0,
        "id": ID,
        "type": "request",
        "body": {
            "name": "clubs.squad",
            "args": { "world_id": WORLD, "club_id": club_id(0) }
        }
    })
    .to_string();

    let envelope = handle_line(&line);
    let body = match envelope.message {
        Message::Response { body } => body,
        other => panic!("expected response, got {other:?}"),
    };

    assert!(!body.ok);
    assert_eq!(body.error.unwrap().code, "database_unavailable");
}
