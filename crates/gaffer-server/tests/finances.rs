//! Round finances, the club ledger and `clubs.finances`, exercised against a
//! real PostgreSQL database.

use chrono::NaiveDate;
use gaffer_core::protocol::{Message, ResponseBody};
use gaffer_db::{
    Database, NewClub, NewContract, NewFixture, NewLedgerEntry, NewPlayer, NewSeason,
    ledger_entry_id,
};
use gaffer_server::transport::stdio::handle_line_async;
use serde_json::{Value, json};
use sqlx::PgPool;

const ID: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const WORLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const SEASON: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0E1";
const COMPETITION: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0J1";

/// Clubs per seeded world.
const CLUBS: usize = 8;
/// Players per seeded club (a full XI).
const SQUAD: usize = 11;
/// Annual wage per seeded player, in cents.
const SEED_WAGE: i64 = 100_000;

/// Two-club market fixture.
const BUYER_INDEX: usize = 0;
const SELLER_INDEX: usize = 1;
const MARKET_SQUAD: usize = 17;
const BUYER_BUDGET: i64 = 5_000_000;
const SELLER_BUDGET: i64 = 1_000_000;
/// Market wage for ability 65 (`65² * 800_000`), the market fixture's rating.
const MARKET_WAGE: i64 = 3_380_000_000;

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

async fn login(pool: &PgPool, display_name: &str, password: &str) -> (String, String) {
    let body = result(
        request(
            pool,
            "session.create",
            json!({ "display_name": display_name, "password": password }),
        )
        .await,
    );
    let session_id = body["session_id"].as_str().expect("session id").to_owned();
    let token = body["token"].as_str().expect("token").to_owned();
    (session_id, token)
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

/// Seeds an 8-club world with an active XI per club, `rounds` matchdays and
/// non-zero wages so both ledger sides are exercised.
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
    ];

    for club in 0..CLUBS {
        db.insert_club(
            WORLD,
            &NewClub {
                id: club_id(club),
                name: format!("Club {club}"),
                short_name: format!("C{club}"),
                budget_cents: 0,
                wage_budget_cents: 50_000_000,
                reputation: 50,
            },
        )
        .await
        .unwrap();

        for (player, role) in POSITIONS.iter().enumerate() {
            let index = club * SQUAD + player;
            db.insert_player(
                WORLD,
                &NewPlayer {
                    id: player_id(index),
                    name: format!("Player {club}-{player}"),
                    birth_date: date(1),
                    position: (*role).to_owned(),
                    ability: 62 + (player as i16 % 15),
                    potential: 90,
                },
            )
            .await
            .unwrap();
            db.insert_contract(
                WORLD,
                &NewContract {
                    id: contract_id(index),
                    player_id: player_id(index),
                    club_id: club_id(club),
                    wage_cents: SEED_WAGE,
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

    let pairings: [[(usize, usize); 4]; 3] = [
        [(0, 1), (2, 3), (4, 5), (6, 7)],
        [(1, 2), (3, 4), (5, 6), (7, 0)],
        [(0, 2), (1, 3), (4, 6), (5, 7)],
    ];
    assert!(rounds <= pairings.len(), "seed only knows three matchdays");

    for (round, matchday) in pairings.iter().enumerate().take(rounds) {
        for (index, (home, away)) in matchday.iter().enumerate() {
            db.insert_fixture(
                WORLD,
                &NewFixture {
                    id: fixture_id(round * 8 + index),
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

/// Seeds a two-club world used by the transfer-ledger test.
async fn seed_market(pool: &PgPool) {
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

    // 2 goalkeepers + 15 outfield players so both sides keep a legal squad.
    let mut positions = vec!["goalkeeper"; 2];
    positions.extend(["defender"; 7]);
    positions.extend(["midfielder"; 5]);
    positions.extend(["forward"; 3]);

    for club in [BUYER_INDEX, SELLER_INDEX] {
        let budget = if club == BUYER_INDEX {
            BUYER_BUDGET
        } else {
            SELLER_BUDGET
        };
        db.insert_club(
            WORLD,
            &NewClub {
                id: club_id(club),
                name: format!("Club {club}"),
                short_name: format!("C{club}"),
                budget_cents: budget,
                wage_budget_cents: 10_000_000_000,
                reputation: 50,
            },
        )
        .await
        .unwrap();

        for (slot, role) in positions.iter().enumerate() {
            let index = club * MARKET_SQUAD + slot;
            db.insert_player(
                WORLD,
                &NewPlayer {
                    id: player_id(index),
                    name: format!("Player {club}-{slot}"),
                    birth_date: date(1),
                    position: (*role).to_owned(),
                    ability: 65,
                    potential: 85,
                },
            )
            .await
            .unwrap();
            db.insert_contract(
                WORLD,
                &NewContract {
                    id: contract_id(index),
                    player_id: player_id(index),
                    club_id: club_id(club),
                    wage_cents: SEED_WAGE,
                    years_remaining: 2,
                    signed_on: date(1),
                    expires_on: date(28),
                    active: true,
                },
            )
            .await
            .unwrap();
        }
    }

    db.ensure_seats_for_world(WORLD).await.unwrap();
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

async fn budget(pool: &PgPool, club: &str) -> i64 {
    sqlx::query_scalar("SELECT budget_cents FROM world.clubs WHERE world_id = $1 AND id = $2")
        .bind(WORLD)
        .bind(club)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn ledger_sum(pool: &PgPool, club: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT COALESCE(SUM(amount_cents), 0)::bigint
         FROM world.club_ledger WHERE world_id = $1 AND club_id = $2",
    )
    .bind(WORLD)
    .bind(club)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn kind_sum(pool: &PgPool, club: &str, kind: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT COALESCE(SUM(amount_cents), 0)::bigint
         FROM world.club_ledger
         WHERE world_id = $1 AND club_id = $2 AND entry_kind = $3",
    )
    .bind(WORLD)
    .bind(club)
    .bind(kind)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn advance_writes_matchday_and_wages_and_applies_the_net(pool: PgPool) {
    seed(&pool, 3).await;
    let (_session, token) = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    result(
        request(
            &pool,
            "world.advance",
            json!({ "world_id": WORLD, "season_id": SEASON, "token": token }),
        )
        .await,
    );

    // Every club that played gets one matchday and one wages row for round 1.
    for club in 0..CLUBS {
        let club = club_id(club);
        let entries: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM world.club_ledger
             WHERE world_id = $1 AND club_id = $2",
        )
        .bind(WORLD)
        .bind(&club)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(
            entries, 2,
            "club {club} must have a matchday and a wages row"
        );

        let matchday = kind_sum(&pool, &club, "matchday").await;
        let wages = kind_sum(&pool, &club, "wages").await;
        assert!(matchday > 0, "matchday income must be positive");
        assert!(wages < 0, "wages must be an expense");

        // Starting budget is zero, so the balance equals the ledger net.
        assert_eq!(budget(&pool, &club).await, matchday + wages);
        assert_eq!(ledger_sum(&pool, &club).await, matchday + wages);
    }

    // The host out-earns the visitor for the same fixture.
    let fixture = fixture_id(0);
    let home = sqlx::query_scalar::<_, i64>(
        "SELECT amount_cents FROM world.club_ledger
         WHERE world_id = $1 AND fixture_id = $2 AND club_id = $3",
    )
    .bind(WORLD)
    .bind(&fixture)
    .bind(club_id(0))
    .fetch_one(&pool)
    .await
    .unwrap();
    let away = sqlx::query_scalar::<_, i64>(
        "SELECT amount_cents FROM world.club_ledger
         WHERE world_id = $1 AND fixture_id = $2 AND club_id = $3",
    )
    .bind(WORLD)
    .bind(&fixture)
    .bind(club_id(1))
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(home > away, "home {home} must beat away {away}");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn wages_expense_is_annual_wage_total_over_round_count(pool: PgPool) {
    seed(&pool, 3).await;
    let (_session, token) = login(&pool, "Memo", "caballo-verde-1").await;
    acquire_host(&pool, &token).await;

    result(
        request(
            &pool,
            "world.advance",
            json!({ "world_id": WORLD, "season_id": SEASON, "token": token }),
        )
        .await,
    );

    // Three matchdays exist, so each round pays a third of the annual wages.
    let annual = (SQUAD as i64) * SEED_WAGE;
    let expected = annual / 3;
    let wages = kind_sum(&pool, &club_id(0), "wages").await;
    assert_eq!(wages, -expected);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn transfers_sign_writes_buyer_and_seller_ledger_rows(pool: PgPool) {
    seed_market(&pool).await;
    let (session_id, token) = login(&pool, "Memo", "caballo-verde-1").await;
    assign_seat(&pool, &session_id, BUYER_INDEX).await;

    // A forward from the seller, so the seller keeps 2 goalkeepers and 16 players.
    let player = player_id(SELLER_INDEX * MARKET_SQUAD + 16);
    let fee = 1_000_000;
    let body = result(
        request(
            &pool,
            "transfers.sign",
            json!({
                "world_id": WORLD,
                "season_id": SEASON,
                "player_id": player,
                "to_club_id": club_id(BUYER_INDEX),
                "from_club_id": club_id(SELLER_INDEX),
                "fee_cents": fee,
                "wage_cents": MARKET_WAGE,
                "years": 2,
                "token": token,
            }),
        )
        .await,
    );
    assert_eq!(body["transfer"]["fee_cents"], fee);

    assert_eq!(
        kind_sum(&pool, &club_id(BUYER_INDEX), "transfer").await,
        -fee
    );
    assert_eq!(
        kind_sum(&pool, &club_id(SELLER_INDEX), "transfer").await,
        fee
    );

    let buyer_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM world.club_ledger
         WHERE world_id = $1 AND club_id = $2 AND entry_kind = 'transfer'",
    )
    .bind(WORLD)
    .bind(club_id(BUYER_INDEX))
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(buyer_rows, 1);

    // The budget update stays authoritative and matches the ledger.
    assert_eq!(
        budget(&pool, &club_id(BUYER_INDEX)).await,
        BUYER_BUDGET - fee
    );
    assert_eq!(
        budget(&pool, &club_id(SELLER_INDEX)).await,
        SELLER_BUDGET + fee
    );
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn finances_returns_entries_totals_and_respects_the_season_filter(pool: PgPool) {
    let db = Database::from_pool(pool.clone());
    db.create_world_if_missing(WORLD, "Liga MX").await.unwrap();
    let season_a = SEASON.to_owned();
    let season_b = "01JB7Y6Q3M8ZC4R5T9V2K1X0E2".to_owned();
    for (id, starts_on) in [(&season_a, date(1)), (&season_b, date(20))] {
        db.create_season(
            WORLD,
            &NewSeason {
                id: id.clone(),
                competition_id: COMPETITION.to_owned(),
                edition_id: None,
                name: format!("Season {id}"),
                status: "scheduled".to_owned(),
                seed: 7,
                starts_on,
                ends_on: date(31),
            },
        )
        .await
        .unwrap();
    }

    db.insert_club(
        WORLD,
        &NewClub {
            id: club_id(0),
            name: "Aguilas".to_owned(),
            short_name: "Agu".to_owned(),
            budget_cents: 0,
            wage_budget_cents: 0,
            reputation: 50,
        },
    )
    .await
    .unwrap();

    let entry = |key: &str, club: &str, season: &str, kind: &str, amount: i64| NewLedgerEntry {
        id: ledger_entry_id(key),
        club_id: club.to_owned(),
        season_id: season.to_owned(),
        entry_kind: kind.to_owned(),
        amount_cents: amount,
        fixture_id: None,
        description: format!("{kind} entry"),
    };
    let club = club_id(0);
    db.apply_ledger_and_budgets(
        WORLD,
        &[
            entry("a-matchday", &club, &season_a, "matchday", 1_000),
            entry("a-wages", &club, &season_a, "wages", -500),
            entry("b-prize", &club, &season_b, "prize", 2_000),
        ],
        &[],
    )
    .await
    .unwrap();

    // Without a filter: totals cover the newest season, entries span both.
    let body = result(
        request(
            &pool,
            "clubs.finances",
            json!({ "world_id": WORLD, "club_id": club }),
        )
        .await,
    );
    assert_eq!(body["season_id"], season_b);
    assert_eq!(body["totals"]["prize"], 2_000);
    assert_eq!(body["totals"]["matchday"], 0);
    assert_eq!(body["totals"]["net"], 2_000);
    assert_eq!(body["entries"].as_array().unwrap().len(), 3);

    // With a filter: totals and entries are scoped to that season.
    let body = result(
        request(
            &pool,
            "clubs.finances",
            json!({ "world_id": WORLD, "club_id": club, "season_id": season_a }),
        )
        .await,
    );
    assert_eq!(body["season_id"], Value::String(season_a.clone()));
    assert_eq!(body["totals"]["matchday"], 1_000);
    assert_eq!(body["totals"]["wages"], -500);
    assert_eq!(body["totals"]["prize"], 0);
    assert_eq!(body["totals"]["net"], 500);
    let entries = body["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    let mut kinds: Vec<&str> = entries
        .iter()
        .map(|entry| entry["entry_kind"].as_str().unwrap())
        .collect();
    kinds.sort_unstable();
    assert_eq!(kinds, ["matchday", "wages"]);
    for entry in entries {
        assert!(entry["description"].is_string());
        assert!(entry["created_at"].is_string());
        assert_eq!(entry["fixture_id"], Value::Null);
    }

    // Unknown club or season is not_found.
    let code = error_code(
        request(
            &pool,
            "clubs.finances",
            json!({ "world_id": WORLD, "club_id": "01JB7Y6Q3M8ZC4R5T9V2K1X0ZZ" }),
        )
        .await,
    );
    assert_eq!(code, "not_found");

    let code = error_code(
        request(
            &pool,
            "clubs.finances",
            json!({
                "world_id": WORLD,
                "club_id": club,
                "season_id": "01JB7Y6Q3M8ZC4R5T9V2K1X0ZZ",
            }),
        )
        .await,
    );
    assert_eq!(code, "not_found");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn finances_missing_arguments_are_invalid_args(pool: PgPool) {
    seed(&pool, 1).await;

    let code = error_code(request(&pool, "clubs.finances", json!({})).await);
    assert_eq!(code, "invalid_args");

    let code = error_code(
        request(
            &pool,
            "clubs.finances",
            json!({ "world_id": WORLD, "club_id": club_id(0), "season_id": 7 }),
        )
        .await,
    );
    assert_eq!(code, "invalid_args");
}

#[tokio::test]
async fn finances_without_database_returns_database_unavailable() {
    let line = json!({
        "protocol": 0,
        "id": ID,
        "type": "request",
        "body": {
            "name": "clubs.finances",
            "args": { "world_id": WORLD, "club_id": "01JB7Y6Q3M8ZC4R5T9V2K1X0C1" }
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
