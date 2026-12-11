//! Card-driven bans and availability-aware lineups, exercised against a real
//! PostgreSQL database.

use chrono::NaiveDate;
use gaffer_core::protocol::{Message, ResponseBody};
use gaffer_db::{
    Database, LineupPlayer, NewClub, NewContract, NewFixture, NewMatchResult, NewPlayer,
    NewPlayerAvailability, NewSeason, RoundCardTally,
};
use gaffer_server::transport::stdio::handle_line_async;
use serde_json::{Value, json};
use sqlx::PgPool;

const ID: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const WORLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const SEASON: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0E1";
const COMPETITION: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0J1";

/// Clubs seeded per world.
const CLUBS: usize = 4;
/// Players per club; one more than a legal eleven so a ban always leaves one.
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

fn tally(player_id: &str, yellows: i32, reds: i32) -> RoundCardTally {
    RoundCardTally {
        player_id: player_id.to_owned(),
        yellows,
        reds,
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

/// Writes a stored result whose only incident is a red card for `player`.
async fn store_red_card_result(pool: &PgPool, fixture_id: &str, player: &str, team: &str) {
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
                "injuries": [],
                "cards": [
                    {
                        "player_id": player,
                        "player_name": "Crafted",
                        "team": team,
                        "minute": 12,
                        "kind": "red"
                    }
                ],
                "trace_hash": "crafted-red-card"
            }),
            digest: "crafted-red-card".to_owned(),
        },
    )
    .await
    .unwrap();
}

/// Saves a tactics eleven made of the first `SQUAD - 1` players at a club.
async fn save_eleven(db: &Database, club: usize) {
    let players = db.list_players(WORLD, &club_id(club)).await.unwrap();
    let lineup: Vec<LineupPlayer> = players
        .iter()
        .take(SQUAD - 1)
        .map(|player| LineupPlayer {
            player_id: player.id.clone(),
            player_name: player.name.clone(),
            position: player.position.clone(),
        })
        .collect();
    db.save_club_tactics(WORLD, &club_id(club), "4-4-2", &lineup)
        .await
        .unwrap();
}

async fn ban_for(pool: &PgPool, player: &str) -> Option<(i32, String)> {
    sqlx::query_as(
        "SELECT matches_remaining, reason FROM world.player_bans
         WHERE world_id = $1 AND season_id = $2 AND player_id = $3",
    )
    .bind(WORLD)
    .bind(SEASON)
    .bind(player)
    .fetch_optional(pool)
    .await
    .unwrap()
}

async fn card_totals(pool: &PgPool, player: &str) -> (i32, i32) {
    sqlx::query_as(
        "SELECT yellows, reds FROM world.player_card_totals
         WHERE world_id = $1 AND season_id = $2 AND player_id = $3",
    )
    .bind(WORLD)
    .bind(SEASON)
    .bind(player)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn red_card_bans_for_the_next_round_and_clears_after_it(pool: PgPool) {
    seed(&pool, 3).await;
    let db = Database::from_pool(pool.clone());

    let banned = player_id(0, 3);
    let fixtures = db.list_fixtures(WORLD, SEASON).await.unwrap();
    let first = fixtures
        .iter()
        .find(|fixture| fixture.round == 1 && fixture.home_club_id == club_id(0))
        .expect("round-one home fixture");
    store_red_card_result(&pool, &first.id, &banned, "home").await;

    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    // Round 1 also plays the second fixture; the whole round's cards settle.
    let body = result(
        request(
            &pool,
            "world.advance",
            json!({ "world_id": WORLD, "season_id": SEASON, "token": &token }),
        )
        .await,
    );
    assert_eq!(body["rounds"], json!([1]));

    assert_eq!(
        ban_for(&pool, &banned).await,
        Some((1, "red card".to_owned()))
    );
    assert_eq!(card_totals(&pool, &banned).await, (0, 1));

    // The ban must remove the player from the eleven round 2 builds.
    let club = db.load_club(WORLD, &club_id(0)).await.unwrap().unwrap();
    let snapshot = gaffer_server::advance::build_team_snapshot(&db, WORLD, SEASON, &club)
        .await
        .unwrap();
    assert!(
        snapshot.players.iter().all(|player| player.id != banned),
        "banned player must not be selected"
    );
    assert_eq!(snapshot.players.len(), SQUAD - 1);

    // `clubs.squad` exposes the pending ban for the newest season.
    let squad = result(
        request(
            &pool,
            "clubs.squad",
            json!({ "world_id": WORLD, "club_id": club_id(0) }),
        )
        .await,
    );
    let row = squad["players"]
        .as_array()
        .unwrap()
        .iter()
        .find(|player| player["id"] == json!(banned))
        .expect("banned player in squad");
    assert_eq!(row["banned_matches"], 1);

    // Round 2 is served: the ban is decremented to zero and deleted.
    result(
        request(
            &pool,
            "world.advance",
            json!({ "world_id": WORLD, "season_id": SEASON, "token": &token }),
        )
        .await,
    );
    assert_eq!(ban_for(&pool, &banned).await, None);

    // Round 3 is free again.
    let snapshot = gaffer_server::advance::build_team_snapshot(&db, WORLD, SEASON, &club)
        .await
        .unwrap();
    assert!(snapshot.players.iter().any(|player| player.id == banned));

    // A simulated injury from an earlier round may legitimately keep another
    // player out; this test only proves the ban itself expired.
    let injured = db
        .list_unavailable_players(WORLD, &club_id(0))
        .await
        .unwrap();
    assert_eq!(snapshot.players.len(), SQUAD - injured.len());
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn yellow_thresholds_ban_at_three_and_again_at_six(pool: PgPool) {
    seed(&pool, 0).await;
    let db = Database::from_pool(pool.clone());
    let player = player_id(0, 0);

    // Two yellows are below the first threshold.
    db.apply_round_discipline(WORLD, SEASON, &[], &[tally(&player, 2, 0)])
        .await
        .unwrap();
    assert_eq!(ban_for(&pool, &player).await, None);
    assert_eq!(card_totals(&pool, &player).await, (2, 0));

    // The third yellow crosses 3 and bans one match.
    db.apply_round_discipline(WORLD, SEASON, &[], &[tally(&player, 1, 0)])
        .await
        .unwrap();
    assert_eq!(
        ban_for(&pool, &player).await,
        Some((1, "3 yellow cards".to_owned()))
    );
    assert_eq!(card_totals(&pool, &player).await, (3, 0));

    // Next round the club plays (serving the ban) and three more yellows
    // cross the second threshold at 6.
    db.apply_round_discipline(WORLD, SEASON, &[club_id(0)], &[tally(&player, 3, 0)])
        .await
        .unwrap();
    assert_eq!(
        ban_for(&pool, &player).await,
        Some((1, "6 yellow cards".to_owned()))
    );
    assert_eq!(card_totals(&pool, &player).await, (6, 0));
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn a_second_red_card_extends_the_existing_ban(pool: PgPool) {
    seed(&pool, 0).await;
    let db = Database::from_pool(pool.clone());
    let player = player_id(0, 0);

    db.apply_round_discipline(WORLD, SEASON, &[], &[tally(&player, 0, 1)])
        .await
        .unwrap();
    assert_eq!(
        ban_for(&pool, &player).await,
        Some((1, "red card".to_owned()))
    );

    db.apply_round_discipline(WORLD, SEASON, &[], &[tally(&player, 0, 1)])
        .await
        .unwrap();
    assert_eq!(
        ban_for(&pool, &player).await,
        Some((2, "red card".to_owned()))
    );
    assert_eq!(card_totals(&pool, &player).await, (0, 2));
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn stored_eleven_with_a_banned_starter_falls_back_to_the_squad(pool: PgPool) {
    seed(&pool, 2).await;
    let db = Database::from_pool(pool.clone());
    save_eleven(&db, 0).await;

    let banned = player_id(0, 0);
    db.apply_round_discipline(WORLD, SEASON, &[], &[tally(&banned, 0, 1)])
        .await
        .unwrap();

    let club = db.load_club(WORLD, &club_id(0)).await.unwrap().unwrap();
    let snapshot = gaffer_server::advance::build_team_snapshot(&db, WORLD, SEASON, &club)
        .await
        .unwrap();
    assert!(
        snapshot.players.iter().all(|player| player.id != banned),
        "the stale saved eleven must not field a banned starter"
    );
    assert!(
        snapshot
            .players
            .iter()
            .any(|player| player.id == player_id(0, SQUAD - 1)),
        "the replacement must come from the available squad"
    );

    // `world.advance` still succeeds with the stale saved eleven in place.
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;
    let body = result(
        request(
            &pool,
            "world.advance",
            json!({ "world_id": WORLD, "season_id": SEASON, "token": token }),
        )
        .await,
    );
    assert_eq!(body["results"].as_array().unwrap().len(), 2);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn stored_eleven_with_an_injured_starter_falls_back_to_the_squad(pool: PgPool) {
    seed(&pool, 1).await;
    let db = Database::from_pool(pool.clone());
    save_eleven(&db, 0).await;

    let injured = player_id(0, 5);
    db.set_player_availability(
        WORLD,
        &NewPlayerAvailability {
            player_id: injured.clone(),
            kind: "injury".to_owned(),
            reason: "knock".to_owned(),
            matches_remaining: 1,
        },
    )
    .await
    .unwrap();

    let club = db.load_club(WORLD, &club_id(0)).await.unwrap().unwrap();
    let snapshot = gaffer_server::advance::build_team_snapshot(&db, WORLD, SEASON, &club)
        .await
        .unwrap();
    assert!(
        snapshot.players.iter().all(|player| player.id != injured),
        "the stale saved eleven must not field an injured starter"
    );
    assert!(
        snapshot
            .players
            .iter()
            .any(|player| player.id == player_id(0, SQUAD - 1)),
        "the replacement must come from the available squad"
    );
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn clubs_squad_reports_banned_matches(pool: PgPool) {
    seed(&pool, 0).await;
    let db = Database::from_pool(pool.clone());
    let banned = player_id(0, 4);
    let free = player_id(0, 5);

    db.apply_round_discipline(WORLD, SEASON, &[], &[tally(&banned, 0, 1)])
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

    let banned_row = players
        .iter()
        .find(|player| player["id"] == json!(banned))
        .expect("banned player");
    assert_eq!(banned_row["banned_matches"], 1);

    let free_row = players
        .iter()
        .find(|player| player["id"] == json!(free))
        .expect("free player");
    assert_eq!(free_row["banned_matches"], 0);
    // Every pre-existing field survives.
    assert!(free_row["ability"].is_number());
    assert!(free_row["potential"].is_number());
    assert!(free_row["created_at"].is_string());
}
