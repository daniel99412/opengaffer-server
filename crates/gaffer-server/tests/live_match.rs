//! Interactive match requests (`match.start`, `match.resume`), exercised against
//! a real PostgreSQL database.

use chrono::NaiveDate;
use gaffer_core::protocol::{Message, ResponseBody};
use gaffer_db::{Database, NewClub, NewContract, NewFixture, NewPlayer, NewSeason};
use gaffer_server::transport::stdio::handle_line_async;
use serde_json::{Value, json};
use sqlx::PgPool;

const ID: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const WORLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const SEASON: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0E1";
const COMPETITION: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0J1";

/// Clubs per seeded world.
const CLUBS: usize = 8;
/// Players per seeded club: a full XI plus three bench players.
const SQUAD: usize = 14;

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
    "defender",
    "midfielder",
    "forward",
];

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 1, day).unwrap()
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

fn player_id(index: usize) -> String {
    id('P', index)
}

fn contract_id(index: usize) -> String {
    id('K', index)
}

fn fixture_id(index: usize) -> String {
    id('F', index)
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

async fn assign_seat(pool: &PgPool, session_id: &str, club: usize) {
    sqlx::query(
        "UPDATE world.seats
         SET manager_session_id = $1, status = 'human', claimed_at = now(),
             version = version + 1
         WHERE world_id = $2 AND club_id = $3",
    )
    .bind(session_id)
    .bind(WORLD)
    .bind(club_id(club))
    .execute(pool)
    .await
    .unwrap();
}

/// Seeds an 8-club world with an active XI plus a three-player bench per club
/// and a single matchday of four fixtures.
async fn seed(pool: &PgPool) {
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
        let club_id = club_id(club);
        db.insert_club(
            WORLD,
            &NewClub {
                id: club_id.clone(),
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
            let index = club * SQUAD + slot;
            let player_id = player_id(index);
            // Bench players are deliberately weaker so the engine's best XI
            // keeps exactly slots 0..11 and leaves 11..14 on the bench.
            let ability = if slot < 11 {
                70 + i16::try_from(slot).unwrap()
            } else {
                40 + i16::try_from(slot).unwrap()
            };
            db.insert_player(
                WORLD,
                &NewPlayer {
                    id: player_id.clone(),
                    name: format!("Player {club}-{slot}"),
                    birth_date: date(1),
                    position: (*role).to_owned(),
                    ability,
                    potential: 90,
                },
            )
            .await
            .unwrap();
            db.insert_contract(
                WORLD,
                &NewContract {
                    id: contract_id(index),
                    player_id,
                    club_id: club_id.clone(),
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

    for (index, (home, away)) in [(0, 1), (2, 3), (4, 5), (6, 7)].iter().enumerate() {
        db.insert_fixture(
            WORLD,
            &NewFixture {
                id: fixture_id(index),
                season_id: SEASON.to_owned(),
                round: 1,
                leg: 1,
                home_club_id: club_id(*home),
                away_club_id: club_id(*away),
                match_date: date(10),
                status: "scheduled".to_owned(),
            },
        )
        .await
        .unwrap();
    }

    db.ensure_seats_for_world(WORLD).await.unwrap();
}

fn start_args(token: &str, fixture: usize) -> Value {
    json!({
        "world_id": WORLD,
        "fixture_id": fixture_id(fixture),
        "token": token,
    })
}

fn resume_args(token: &str, fixture: usize, extra: Value) -> Value {
    let mut args = json!({
        "world_id": WORLD,
        "fixture_id": fixture_id(fixture),
        "token": token,
    });
    if let (Some(object), Value::Object(extra)) = (args.as_object_mut(), extra) {
        object.extend(extra);
    }
    args
}

fn key_event(event: &Value) -> bool {
    matches!(
        event["kind"].as_str(),
        Some("goal" | "penalty" | "own_goal" | "red_card" | "injury")
    )
}

async fn live_count(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM world.live_matches WHERE world_id = $1")
        .bind(WORLD)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn result_count(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM world.match_results WHERE world_id = $1")
        .bind(WORLD)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn match_start_returns_kickoff_and_is_idempotent(pool: PgPool) {
    seed(&pool).await;
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    let started = result(request(&pool, "match.start", start_args(&token, 0)).await);

    assert_eq!(started["status"], "in_play");
    assert_eq!(started["minute"], 0);
    assert_eq!(started["home_goals"], 0);
    assert_eq!(started["away_goals"], 0);
    assert_eq!(started["home_lineup"].as_array().unwrap().len(), 11);
    assert_eq!(started["away_lineup"].as_array().unwrap().len(), 11);
    assert_eq!(started["bench"].as_array().unwrap().len(), 3);
    assert_eq!(started["subs_left"], 3);
    assert_eq!(started["subs_used"], 0);
    assert_eq!(started["controlled_side"], "home");
    assert_eq!(started["controlled_club_id"], club_id(0));
    assert_eq!(started["formation"], "4-4-2");
    assert_eq!(started["mentality"], "balanced");
    assert_eq!(started["home_formation"], "4-4-2");
    assert_eq!(started["away_formation"], "4-4-2");
    assert_eq!(started["home_mentality"], "balanced");
    assert_eq!(started["away_mentality"], "balanced");
    assert_eq!(started["events"], json!([]));
    assert_eq!(started["new_events"], json!([]));
    assert!(started["home_club_name"].is_string());
    assert!(started["away_club_name"].is_string());
    assert_eq!(live_count(&pool).await, 1);

    let again = result(request(&pool, "match.start", start_args(&token, 0)).await);
    assert_eq!(again["status"], "in_play");
    assert_eq!(again["minute"], 0);
    assert_eq!(live_count(&pool).await, 1);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn match_start_uses_stored_formation(pool: PgPool) {
    seed(&pool).await;
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    let starters: Vec<String> = (0..11).map(player_id).collect();
    result(
        request(
            &pool,
            "tactics.set",
            json!({
                "world_id": WORLD,
                "club_id": club_id(0),
                "formation": "3-5-2",
                "player_ids": starters,
                "token": &token,
            }),
        )
        .await,
    );

    let started = result(request(&pool, "match.start", start_args(&token, 0)).await);
    assert_eq!(started["formation"], "3-5-2");
    assert_eq!(started["mentality"], "balanced");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn resume_chunks_accumulate_and_finish(pool: PgPool) {
    seed(&pool).await;
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    result(request(&pool, "match.start", start_args(&token, 0)).await);

    let mut previous_minute = 0;
    let mut previous_events = 0;
    let mut saw_pause = false;
    let mut finished = false;

    for _ in 0..12 {
        let body = result(
            request(
                &pool,
                "match.resume",
                resume_args(&token, 0, json!({ "minutes": 10 })),
            )
            .await,
        );

        let minute = body["minute"].as_u64().unwrap();
        assert!(minute > u64::from(previous_minute), "minute must advance");
        assert!(minute <= u64::from(previous_minute) + 10);
        previous_minute = u8::try_from(minute).unwrap();

        let events = body["events"].as_array().unwrap();
        assert!(events.len() >= previous_events);
        previous_events = events.len();

        let new_events = body["new_events"].as_array().unwrap();
        if let Some(key) = new_events.iter().find(|event| key_event(event)) {
            let key_minute = key["minute"].as_u64().unwrap();
            if body["status"] == "in_play" {
                assert_eq!(
                    minute, key_minute,
                    "a key event must pause the segment at its minute"
                );
                saw_pause = true;
            }
        }

        if body["status"] == "finished" {
            finished = true;
            assert_eq!(minute, 90);
            assert!(body["report"]["trace_hash"].as_str().unwrap().len() == 64);
            assert_eq!(live_count(&pool).await, 0);
            assert_eq!(result_count(&pool).await, 1);
            break;
        }
    }

    assert!(finished, "the match must finish within 12 chunks");
    assert!(saw_pause, "expected at least one key-event pause");

    let body = request(
        &pool,
        "match.resume",
        resume_args(&token, 0, json!({ "minutes": 5 })),
    )
    .await;
    assert_eq!(error_code(body), "conflict");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn formation_and_subs_apply_at_a_mid_match_pause(pool: PgPool) {
    seed(&pool).await;
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    result(request(&pool, "match.start", start_args(&token, 0)).await);
    let first = result(
        request(
            &pool,
            "match.resume",
            resume_args(&token, 0, json!({ "minutes": 5 })),
        )
        .await,
    );

    let sent_off: Vec<&str> = first["sent_off"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let outs: Vec<String> = first["home_lineup"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|player| player["player_id"].as_str())
        .filter(|id| !sent_off.contains(id))
        .take(3)
        .map(str::to_owned)
        .collect();
    let ins: Vec<String> = first["bench"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|player| player["player_id"].as_str())
        .take(3)
        .map(str::to_owned)
        .collect();
    assert_eq!(outs.len(), 3);
    assert_eq!(ins.len(), 3);

    let substitutions: Vec<Value> = outs
        .iter()
        .zip(ins.iter())
        .map(|(out, incoming)| json!({ "out_player_id": out, "in_player_id": incoming }))
        .collect();

    let body = result(
        request(
            &pool,
            "match.resume",
            resume_args(
                &token,
                0,
                json!({
                    "minutes": 5,
                    "substitutions": substitutions,
                    "formation": "4-3-3",
                    "mentality": "attacking",
                }),
            ),
        )
        .await,
    );

    assert_eq!(body["formation"], "4-3-3");
    assert_eq!(body["mentality"], "attacking");
    assert_eq!(body["controlled_side"], "home");
    assert_eq!(body["home_formation"], "4-3-3");
    assert_eq!(body["away_formation"], "4-4-2");
    assert_eq!(body["subs_left"], 0);
    assert_eq!(body["subs_used"], 3);

    let lineup: Vec<&str> = body["home_lineup"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|player| player["player_id"].as_str())
        .collect();
    for incoming in &ins {
        assert!(
            lineup.contains(&incoming.as_str()),
            "incoming player {incoming} must be on the pitch"
        );
    }

    // The change is persisted in the live state for the next segment.
    let state: Value = sqlx::query_scalar(
        "SELECT state_json FROM world.live_matches WHERE world_id = $1 AND fixture_id = $2",
    )
    .bind(WORLD)
    .bind(fixture_id(0))
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(state["home_tactics"]["formation"], "4-3-3");
    assert_eq!(state["home_tactics"]["mentality"], "attacking");
    assert_eq!(state["home_subs_used"], 3);
    assert_eq!(state["away_subs_used"], 0);
    assert_eq!(state["version"], 2);
    assert!(state.get("controlled_club_id").is_none());
    assert!(state.get("subs_used").is_none());
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn a_formation_change_without_subs_is_accepted(pool: PgPool) {
    seed(&pool).await;
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    result(request(&pool, "match.start", start_args(&token, 0)).await);
    let body = result(
        request(
            &pool,
            "match.resume",
            resume_args(&token, 0, json!({ "minutes": 5, "formation": "5-3-2" })),
        )
        .await,
    );

    assert_eq!(body["status"], "in_play");
    assert_eq!(body["formation"], "5-3-2");
    assert_eq!(body["subs_used"], 0);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn invalid_substitutions_are_rejected(pool: PgPool) {
    seed(&pool).await;
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    let started = result(request(&pool, "match.start", start_args(&token, 0)).await);
    let xi: Vec<String> = started["home_lineup"]
        .as_array()
        .unwrap()
        .iter()
        .map(|player| player["player_id"].as_str().unwrap().to_owned())
        .collect();
    let bench: Vec<String> = started["bench"]
        .as_array()
        .unwrap()
        .iter()
        .map(|player| player["player_id"].as_str().unwrap().to_owned())
        .collect();

    let four: Vec<Value> = (0..4)
        .map(|index| {
            json!({
                "out_player_id": xi[index],
                "in_player_id": bench[0],
            })
        })
        .collect();
    assert_eq!(
        error_code(
            request(
                &pool,
                "match.resume",
                resume_args(&token, 0, json!({ "substitutions": four })),
            )
            .await,
        ),
        "invalid_args"
    );

    for substitutions in [
        // Incoming player is not on the bench.
        json!([{ "out_player_id": xi[0], "in_player_id": xi[1] }]),
        // Outgoing player is not in the eleven.
        json!([{ "out_player_id": bench[0], "in_player_id": bench[1] }]),
        // Duplicate outgoing player.
        json!([
            { "out_player_id": xi[0], "in_player_id": bench[0] },
            { "out_player_id": xi[0], "in_player_id": bench[1] },
        ]),
        // Duplicate incoming player.
        json!([
            { "out_player_id": xi[0], "in_player_id": bench[0] },
            { "out_player_id": xi[1], "in_player_id": bench[0] },
        ]),
    ] {
        assert_eq!(
            error_code(
                request(
                    &pool,
                    "match.resume",
                    resume_args(&token, 0, json!({ "substitutions": substitutions })),
                )
                .await,
            ),
            "invalid_args"
        );
    }

    // Invalid attempts never destroyed the live match.
    assert_eq!(live_count(&pool).await, 1);
    let body = result(
        request(
            &pool,
            "match.resume",
            resume_args(&token, 0, json!({ "minutes": 5 })),
        )
        .await,
    );
    assert_eq!(body["status"], "in_play");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn invalid_formation_and_minutes_are_rejected(pool: PgPool) {
    seed(&pool).await;
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;
    result(request(&pool, "match.start", start_args(&token, 0)).await);

    for extra in [
        json!({ "formation": "9-9-9" }),
        json!({ "minutes": 0 }),
        json!({ "minutes": 16 }),
        json!({ "mentality": "ultra" }),
        json!({ "pause_on_events": "no" }),
        json!({ "pause_on_events": 0 }),
    ] {
        assert_eq!(
            error_code(request(&pool, "match.resume", resume_args(&token, 0, extra),).await,),
            "invalid_args"
        );
    }
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn match_auth_requires_a_seat_or_lease(pool: PgPool) {
    seed(&pool).await;
    let token = login(&pool, "Fan", "caballo-verde-1").await;
    let session: String = sqlx::query_scalar(
        "SELECT s.id FROM control.sessions s
         JOIN control.accounts a ON a.id = s.account_id
         WHERE a.display_name = 'Fan'
         ORDER BY s.created_at DESC LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    // No seat, no lease.
    assert_eq!(
        error_code(request(&pool, "match.start", start_args(&token, 0)).await),
        "lease_required"
    );

    // A seat on a club that is not in this fixture.
    assign_seat(&pool, &session, 2).await;
    assert_eq!(
        error_code(request(&pool, "match.start", start_args(&token, 0)).await),
        "not_your_club"
    );

    // The home club's seat is enough.
    assign_seat(&pool, &session, 0).await;
    let body = result(request(&pool, "match.start", start_args(&token, 0)).await);
    assert_eq!(body["status"], "in_play");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn finishing_persists_the_result_and_advance_completes_the_round(pool: PgPool) {
    seed(&pool).await;
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    result(request(&pool, "match.start", start_args(&token, 0)).await);

    let mut finished = None;
    for _ in 0..12 {
        let body = result(
            request(
                &pool,
                "match.resume",
                resume_args(&token, 0, json!({ "minutes": 15 })),
            )
            .await,
        );
        if body["status"] == "finished" {
            finished = Some(body);
            break;
        }
    }
    let finished = finished.expect("the interactive match must finish");
    let home_goals = finished["home_goals"].as_i64().unwrap();
    let away_goals = finished["away_goals"].as_i64().unwrap();
    assert_eq!(finished["minute"], 90);
    assert_eq!(live_count(&pool).await, 0);
    assert_eq!(result_count(&pool).await, 1);

    let advance = result(
        request(
            &pool,
            "world.advance",
            json!({ "world_id": WORLD, "season_id": SEASON, "token": token }),
        )
        .await,
    );

    assert_eq!(advance["rounds"], json!([1]));
    assert_eq!(advance["results"].as_array().unwrap().len(), 3);

    let standings = advance["standings"].as_array().unwrap();
    assert_eq!(standings.len(), CLUBS);
    let home_row = standings
        .iter()
        .find(|row| row["club_id"] == club_id(0))
        .expect("home club row");
    assert_eq!(home_row["played"], 1);
    assert_eq!(home_row["goals_for"], home_goals);
    assert_eq!(home_row["goals_against"], away_goals);

    let stored: (i16, i16) = sqlx::query_as(
        "SELECT home_goals, away_goals FROM world.match_results
         WHERE world_id = $1 AND fixture_id = $2",
    )
    .bind(WORLD)
    .bind(fixture_id(0))
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(i64::from(stored.0), home_goals);
    assert_eq!(i64::from(stored.1), away_goals);

    // A played fixture cannot be started again.
    assert_eq!(
        error_code(request(&pool, "match.start", start_args(&token, 0)).await),
        "conflict"
    );
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn advance_is_blocked_while_a_live_match_is_open(pool: PgPool) {
    seed(&pool).await;
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    result(request(&pool, "match.start", start_args(&token, 0)).await);

    let body = request(
        &pool,
        "world.advance",
        json!({ "world_id": WORLD, "season_id": SEASON, "token": token }),
    )
    .await;

    assert_eq!(error_code(body), "conflict");
    assert_eq!(live_count(&pool).await, 1);
    assert_eq!(result_count(&pool).await, 0);
}

fn assert_pitch_shape(pitch: &Value, expected_minute: u64) {
    assert_eq!(pitch["minute"].as_u64(), Some(expected_minute));
    assert!(matches!(
        pitch["possession"].as_str(),
        Some("home" | "away")
    ));
    for coordinate in [&pitch["ball"]["x"], &pitch["ball"]["y"]] {
        let value = coordinate.as_f64().expect("ball coordinate");
        assert!(value.is_finite());
        assert!((0.0..=100.0).contains(&value));
    }

    let players = pitch["players"].as_array().expect("pitch players");
    assert!(players.len() <= 22);
    let mut home_count = 0;
    let mut away_count = 0;
    let mut ids = std::collections::HashSet::new();
    for player in players {
        let id = player["player_id"].as_str().expect("player_id");
        assert!(ids.insert(id.to_owned()), "duplicate pitch player {id}");
        match player["team"].as_str() {
            Some("home") => home_count += 1,
            Some("away") => away_count += 1,
            other => panic!("unexpected team {other:?}"),
        }
        assert!(matches!(
            player["role"].as_str(),
            Some("gk" | "def" | "mid" | "fwd")
        ));
        for coordinate in [&player["x"], &player["y"]] {
            let value = coordinate.as_f64().expect("player coordinate");
            assert!(value.is_finite());
            assert!((0.0..=100.0).contains(&value));
        }
    }
    assert!(home_count <= 11);
    assert!(away_count <= 11);
}

fn assert_pitch_excludes_unavailable(pitch: &Value, response: &Value) {
    let unavailable: Vec<&str> = ["sent_off", "injured"]
        .iter()
        .flat_map(|key| {
            response[*key]
                .as_array()
                .expect("discipline and injury lists")
                .iter()
                .filter_map(Value::as_str)
        })
        .collect();
    for player in pitch["players"].as_array().expect("pitch players") {
        let id = player["player_id"].as_str().expect("player_id");
        assert!(
            !unavailable.contains(&id),
            "unavailable player {id} must not appear on the pitch"
        );
    }
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn pause_on_events_false_simulates_the_full_segment(pool: PgPool) {
    seed(&pool).await;
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    let mut saw_early_key_event = false;
    for fixture in 0..4 {
        result(request(&pool, "match.start", start_args(&token, fixture)).await);
        let body = result(
            request(
                &pool,
                "match.resume",
                resume_args(
                    &token,
                    fixture,
                    json!({ "minutes": 15, "pause_on_events": false }),
                ),
            )
            .await,
        );

        assert_eq!(body["status"], "in_play");
        assert_eq!(
            body["minute"], 15,
            "continuous play must not stop early on events"
        );
        assert_pitch_shape(&body["pitch"], 15);
        assert_pitch_excludes_unavailable(&body["pitch"], &body);

        let new_events = body["new_events"].as_array().unwrap();
        if new_events
            .iter()
            .any(|event| key_event(event) && event["minute"].as_u64().unwrap() < 15)
        {
            saw_early_key_event = true;
        }
    }

    assert!(
        saw_early_key_event,
        "expected a goal/card/injury before minute 15 in the seeded fixtures"
    );
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn pitch_is_present_from_kickoff_and_moves_until_finished(pool: PgPool) {
    seed(&pool).await;
    let token = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    let started = result(request(&pool, "match.start", start_args(&token, 0)).await);
    assert_pitch_shape(&started["pitch"], 0);
    let players = started["pitch"]["players"].as_array().unwrap();
    assert_eq!(players.len(), 22);
    assert_eq!(
        players
            .iter()
            .filter(|player| player["team"] == "home")
            .count(),
        11
    );
    assert_eq!(
        players
            .iter()
            .filter(|player| player["team"] == "away")
            .count(),
        11
    );

    let restarted = result(request(&pool, "match.start", start_args(&token, 0)).await);
    assert_eq!(
        started["pitch"], restarted["pitch"],
        "starting again must return the same deterministic snapshot"
    );

    let mut previous_pitch = started["pitch"].clone();
    for expected_minute in [15u64, 30, 45, 60, 75, 90] {
        let body = result(
            request(
                &pool,
                "match.resume",
                resume_args(
                    &token,
                    0,
                    json!({ "minutes": 15, "pause_on_events": false }),
                ),
            )
            .await,
        );
        assert_eq!(body["minute"], expected_minute);
        assert_pitch_shape(&body["pitch"], expected_minute);
        assert_pitch_excludes_unavailable(&body["pitch"], &body);
        assert_ne!(
            body["pitch"], previous_pitch,
            "the pitch must move as the match advances"
        );
        previous_pitch = body["pitch"].clone();

        if expected_minute < 90 {
            assert_eq!(body["status"], "in_play");
        } else {
            assert_eq!(body["status"], "finished");
            assert_eq!(body["pitch"]["minute"], 90);
        }
    }

    assert_eq!(live_count(&pool).await, 0);
    assert_eq!(result_count(&pool).await, 1);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn both_managers_receive_the_same_pitch_snapshot(pool: PgPool) {
    seed(&pool).await;
    let home_token = login(&pool, "Memo", "caballo-verde-1").await;
    let away_token = login(&pool, "Visitante", "caballo-verde-1").await;
    let away_session: String = sqlx::query_scalar(
        "SELECT s.id FROM control.sessions s
         JOIN control.accounts a ON a.id = s.account_id
         WHERE a.display_name = 'Visitante'
         ORDER BY s.created_at DESC LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assign_seat(&pool, &away_session, 1).await;
    acquire_host(&pool, &home_token).await;

    let first = result(request(&pool, "match.start", start_args(&home_token, 0)).await);
    let second = result(request(&pool, "match.start", start_args(&away_token, 0)).await);

    assert_eq!(first["status"], "in_play");
    assert_eq!(second["status"], "in_play");
    assert_eq!(first["minute"], second["minute"]);
    assert_eq!(first["pitch"], second["pitch"]);
    assert_eq!(first["controlled_side"], "home");
    assert_eq!(second["controlled_side"], "away");
    assert_pitch_shape(&first["pitch"], 0);
}

#[tokio::test]
async fn live_requests_without_a_database_return_database_unavailable() {
    let line = json!({
        "protocol": 0,
        "id": ID,
        "type": "request",
        "body": {
            "name": "match.start",
            "args": { "world_id": WORLD, "fixture_id": fixture_id(0), "token": "whatever" }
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
