//! `players.search`, exercised against a real PostgreSQL database.

use chrono::NaiveDate;
use gaffer_core::protocol::{Message, ResponseBody};
use gaffer_db::{Database, NewClub, NewContract, NewPlayer, NewSeason};
use gaffer_server::transport::stdio::handle_line_async;
use serde_json::{Value, json};
use sqlx::PgPool;

const ID: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const WORLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const SEASON: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0E1";
const COMPETITION: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0J1";

/// The season kicks off on this date; ages are measured against it.
fn season_start() -> NaiveDate {
    date(2026, 6, 1)
}

fn date(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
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

fn player_id(n: usize) -> String {
    id('P', n)
}

fn contract_id(n: usize) -> String {
    id('K', n)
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

fn players(value: &Value) -> &[Value] {
    value["players"]
        .as_array()
        .expect("players must be an array")
        .as_slice()
}

fn player_ids(value: &Value) -> Vec<String> {
    players(value)
        .iter()
        .map(|player| player["player_id"].as_str().expect("player id").to_owned())
        .collect()
}

/// Mirrors `market::wage_cents_for`: `max(ability, 40)² * 800_000`.
fn expected_wage(ability: i16) -> i64 {
    let ability = i64::from(ability.max(40));
    ability * ability * 800_000
}

/// A player seed. `club` is `None` for a player with no contract at all;
/// inactive contracts are seeded for `Some(club)` with `active = false`.
struct PlayerSpec {
    n: usize,
    name: &'static str,
    position: &'static str,
    ability: i16,
    potential: i16,
    birth: NaiveDate,
    club: Option<usize>,
    active: bool,
}

fn specs() -> Vec<PlayerSpec> {
    vec![
        PlayerSpec {
            n: 1,
            name: "Ana Lopez",
            position: "defender",
            ability: 80,
            potential: 85,
            birth: date(1996, 6, 1),
            club: Some(0),
            active: true,
        },
        PlayerSpec {
            n: 2,
            name: "Beto Ruiz",
            position: "defender",
            ability: 62,
            potential: 70,
            birth: date(2006, 6, 1),
            club: Some(0),
            active: true,
        },
        PlayerSpec {
            n: 3,
            name: "Carla Diaz",
            position: "midfielder",
            ability: 90,
            potential: 95,
            birth: date(1990, 6, 1),
            club: Some(0),
            active: true,
        },
        PlayerSpec {
            n: 4,
            name: "Diego Soto",
            position: "forward",
            ability: 70,
            potential: 99,
            birth: date(2004, 6, 1),
            club: Some(1),
            active: true,
        },
        PlayerSpec {
            n: 5,
            name: "Elena Paz",
            position: "goalkeeper",
            ability: 55,
            potential: 60,
            birth: date(2008, 6, 1),
            club: Some(1),
            active: true,
        },
        PlayerSpec {
            n: 6,
            name: "Fabio Gil",
            position: "defender",
            ability: 62,
            potential: 65,
            birth: date(1998, 6, 1),
            club: Some(1),
            active: true,
        },
        // No contract at all: a free agent.
        PlayerSpec {
            n: 7,
            name: "Gina Mora",
            position: "forward",
            ability: 75,
            potential: 80,
            birth: date(2000, 6, 1),
            club: None,
            active: false,
        },
        // Released: an inactive contract leaves the player unattached.
        PlayerSpec {
            n: 8,
            name: "Hugo Leon",
            position: "goalkeeper",
            ability: 50,
            potential: 55,
            birth: date(2003, 6, 1),
            club: Some(0),
            active: false,
        },
        PlayerSpec {
            n: 9,
            name: "Ana Ruiz",
            position: "defender",
            ability: 55,
            potential: 60,
            birth: date(2012, 6, 1),
            club: Some(0),
            active: true,
        },
        PlayerSpec {
            n: 10,
            name: "Ivan Cruz",
            position: "forward",
            ability: 88,
            potential: 90,
            birth: date(1995, 6, 1),
            club: Some(1),
            active: true,
        },
        PlayerSpec {
            n: 11,
            name: "Julia Nava",
            position: "midfielder",
            ability: 60,
            potential: 98,
            birth: date(2001, 6, 1),
            club: Some(0),
            active: true,
        },
        PlayerSpec {
            n: 12,
            name: "Ana Cruz",
            position: "defender",
            ability: 80,
            potential: 82,
            birth: date(1997, 6, 1),
            club: Some(1),
            active: true,
        },
        PlayerSpec {
            n: 13,
            name: "Rosa Mena",
            position: "defender",
            ability: 65,
            potential: 70,
            birth: date(2006, 6, 1),
            club: Some(0),
            active: true,
        },
    ]
}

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
            starts_on: season_start(),
            ends_on: date(2026, 12, 31),
        },
    )
    .await
    .unwrap();

    for (index, (name, short_name)) in [("Aguilas", "Agu"), ("Zorros", "Zor")]
        .into_iter()
        .enumerate()
    {
        db.insert_club(
            WORLD,
            &NewClub {
                id: club_id(index),
                name: name.to_owned(),
                short_name: short_name.to_owned(),
                budget_cents: 10_000_000,
                wage_budget_cents: 5_000_000,
                reputation: 60,
            },
        )
        .await
        .unwrap();
    }

    for spec in specs() {
        db.insert_player(
            WORLD,
            &NewPlayer {
                id: player_id(spec.n),
                name: spec.name.to_owned(),
                birth_date: spec.birth,
                position: spec.position.to_owned(),
                ability: spec.ability,
                potential: spec.potential,
            },
        )
        .await
        .unwrap();

        if let Some(club) = spec.club {
            db.insert_contract(
                WORLD,
                &NewContract {
                    id: contract_id(spec.n),
                    player_id: player_id(spec.n),
                    club_id: club_id(club),
                    wage_cents: 100_000,
                    years_remaining: 2,
                    signed_on: date(2026, 1, 1),
                    expires_on: date(2028, 1, 1),
                    active: spec.active,
                },
            )
            .await
            .unwrap();
        }
    }
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn players_search_filters_by_position_ability_name_and_potential(pool: PgPool) {
    seed(&pool).await;

    // Position filter: every defender with an active contract.
    let body = result(
        request(
            &pool,
            "players.search",
            json!({ "world_id": WORLD, "position": "defender" }),
        )
        .await,
    );
    assert_eq!(body["total"], 6);
    assert_eq!(
        player_ids(&body),
        vec![
            player_id(1),
            player_id(12),
            player_id(13),
            player_id(2),
            player_id(6),
            player_id(9),
        ]
    );
    assert!(
        players(&body)
            .iter()
            .all(|player| player["position"] == "defender")
    );

    // Ability range narrows the same position.
    let body = result(
        request(
            &pool,
            "players.search",
            json!({
                "world_id": WORLD,
                "position": "defender",
                "min_ability": 60,
                "max_ability": 80,
            }),
        )
        .await,
    );
    assert_eq!(body["total"], 5);
    assert_eq!(
        player_ids(&body),
        vec![
            player_id(1),
            player_id(12),
            player_id(13),
            player_id(2),
            player_id(6),
        ]
    );

    // Case-insensitive substring on the name.
    let body = result(
        request(
            &pool,
            "players.search",
            json!({ "world_id": WORLD, "query": "ANA" }),
        )
        .await,
    );
    assert_eq!(body["total"], 3);
    assert_eq!(
        player_ids(&body),
        vec![player_id(1), player_id(12), player_id(9)]
    );

    // A `%` in the query is a literal, not a wildcard.
    let body = result(
        request(
            &pool,
            "players.search",
            json!({ "world_id": WORLD, "query": "An%" }),
        )
        .await,
    );
    assert_eq!(body["total"], 0);

    // Potential filter.
    let body = result(
        request(
            &pool,
            "players.search",
            json!({ "world_id": WORLD, "min_potential": 95 }),
        )
        .await,
    );
    assert_eq!(body["total"], 3);
    assert_eq!(
        player_ids(&body),
        vec![player_id(3), player_id(4), player_id(11)]
    );
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn players_search_filters_by_age_and_club_and_combines_them(pool: PgPool) {
    seed(&pool).await;

    // Age at the season kickoff: 20, 18, 14 and 20.
    let body = result(
        request(
            &pool,
            "players.search",
            json!({ "world_id": WORLD, "max_age": 20 }),
        )
        .await,
    );
    assert_eq!(body["total"], 4);
    assert_eq!(
        player_ids(&body),
        vec![player_id(13), player_id(2), player_id(5), player_id(9)]
    );
    assert_eq!(body["players"][0]["age"], 20);
    assert_eq!(body["players"][3]["age"], 14);

    // Club filter: only Aguilas' contracted players.
    let body = result(
        request(
            &pool,
            "players.search",
            json!({ "world_id": WORLD, "club_id": club_id(0) }),
        )
        .await,
    );
    assert_eq!(body["total"], 6);
    assert!(
        players(&body)
            .iter()
            .all(|player| player["club_id"] == club_id(0))
    );

    // Combined: Aguilas defenders able 60..=80.
    let body = result(
        request(
            &pool,
            "players.search",
            json!({
                "world_id": WORLD,
                "club_id": club_id(0),
                "position": "defender",
                "min_ability": 60,
            }),
        )
        .await,
    );
    assert_eq!(body["total"], 3);
    assert_eq!(
        player_ids(&body),
        vec![player_id(1), player_id(13), player_id(2)]
    );

    // Combined: Zorros forwards.
    let body = result(
        request(
            &pool,
            "players.search",
            json!({
                "world_id": WORLD,
                "club_id": club_id(1),
                "position": "forward",
            }),
        )
        .await,
    );
    assert_eq!(body["total"], 2);
    assert_eq!(player_ids(&body), vec![player_id(10), player_id(4)]);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn players_search_paginates_and_reports_the_full_total(pool: PgPool) {
    seed(&pool).await;

    let first = result(
        request(
            &pool,
            "players.search",
            json!({ "world_id": WORLD, "limit": 3 }),
        )
        .await,
    );
    assert_eq!(first["total"], 11);
    assert_eq!(
        player_ids(&first),
        vec![player_id(3), player_id(10), player_id(1)]
    );

    let second = result(
        request(
            &pool,
            "players.search",
            json!({ "world_id": WORLD, "limit": 3, "offset": 3 }),
        )
        .await,
    );
    assert_eq!(second["total"], 11);
    assert_eq!(
        player_ids(&second),
        vec![player_id(12), player_id(4), player_id(13)]
    );

    let past_end = result(
        request(
            &pool,
            "players.search",
            json!({ "world_id": WORLD, "limit": 3, "offset": 20 }),
        )
        .await,
    );
    assert_eq!(past_end["total"], 11);
    assert!(players(&past_end).is_empty());

    // limit 50 is the allowed maximum.
    let body = result(
        request(
            &pool,
            "players.search",
            json!({ "world_id": WORLD, "limit": 50 }),
        )
        .await,
    );
    assert_eq!(body["total"], 11);
    assert_eq!(players(&body).len(), 11);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn players_search_sorts_by_ability_age_and_name_with_a_stable_tiebreaker(pool: PgPool) {
    seed(&pool).await;

    // Ability ascending; the 55 tie breaks on player id (5 < 9).
    let body = result(
        request(
            &pool,
            "players.search",
            json!({ "world_id": WORLD, "sort": "ability", "order": "asc", "limit": 4 }),
        )
        .await,
    );
    assert_eq!(
        player_ids(&body),
        vec![player_id(5), player_id(9), player_id(11), player_id(2)]
    );

    // Same tie, descending puts the higher id first.
    let body = result(
        request(
            &pool,
            "players.search",
            json!({ "world_id": WORLD, "sort": "ability", "order": "desc", "limit": 4 }),
        )
        .await,
    );
    assert_eq!(
        player_ids(&body),
        vec![player_id(3), player_id(10), player_id(1), player_id(12)]
    );

    // Age ascending; the age-20 tie breaks on player id (2 < 13).
    let body = result(
        request(
            &pool,
            "players.search",
            json!({ "world_id": WORLD, "sort": "age", "order": "asc", "limit": 5 }),
        )
        .await,
    );
    assert_eq!(
        player_ids(&body),
        vec![
            player_id(9),
            player_id(5),
            player_id(2),
            player_id(13),
            player_id(4),
        ]
    );

    // Age descending.
    let body = result(
        request(
            &pool,
            "players.search",
            json!({ "world_id": WORLD, "sort": "age", "order": "desc", "limit": 3 }),
        )
        .await,
    );
    assert_eq!(
        player_ids(&body),
        vec![player_id(3), player_id(10), player_id(1)]
    );

    // Name ascending.
    let body = result(
        request(
            &pool,
            "players.search",
            json!({ "world_id": WORLD, "sort": "name", "order": "asc", "limit": 3 }),
        )
        .await,
    );
    assert_eq!(
        player_ids(&body),
        vec![player_id(12), player_id(1), player_id(9)]
    );
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn players_search_free_agents_are_opt_in(pool: PgPool) {
    seed(&pool).await;

    // Default: only actively contracted players.
    let body = result(
        request(
            &pool,
            "players.search",
            json!({ "world_id": WORLD, "limit": 50 }),
        )
        .await,
    );
    assert_eq!(body["total"], 11);
    let ids = player_ids(&body);
    assert!(!ids.contains(&player_id(7)));
    assert!(!ids.contains(&player_id(8)));
    assert!(
        players(&body)
            .iter()
            .all(|player| player["free_agent"] == false)
    );

    // free_agents=true: the no-contract player and the released one.
    let body = result(
        request(
            &pool,
            "players.search",
            json!({ "world_id": WORLD, "free_agents": true }),
        )
        .await,
    );
    assert_eq!(body["total"], 2);
    assert_eq!(player_ids(&body), vec![player_id(7), player_id(8)]);
    for player in players(&body) {
        assert_eq!(player["free_agent"], true);
        assert!(player["club_id"].is_null());
        assert!(player["club_name"].is_null());
        assert!(player["wage_cents"].is_null());
        assert!(player["years_remaining"].is_null());
        assert!(
            player["asking_price_cents"].as_i64().unwrap() > 0,
            "free agents still expose an asking price"
        );
    }
    assert_eq!(body["players"][0]["ability"], 75);
    assert_eq!(body["players"][0]["asking_price_cents"], 1_078_000_000i64);

    // A position filter still applies to free agents.
    let body = result(
        request(
            &pool,
            "players.search",
            json!({ "world_id": WORLD, "free_agents": true, "position": "forward" }),
        )
        .await,
    );
    assert_eq!(body["total"], 1);
    assert_eq!(player_ids(&body), vec![player_id(7)]);

    // A club filter cannot match a player without an active contract.
    let body = result(
        request(
            &pool,
            "players.search",
            json!({ "world_id": WORLD, "free_agents": true, "club_id": club_id(0) }),
        )
        .await,
    );
    assert_eq!(body["total"], 0);
    assert!(players(&body).is_empty());
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn players_search_reports_expected_market_wages(pool: PgPool) {
    seed(&pool).await;

    // Contracted players expose the deterministic market wage for their ability.
    let body = result(
        request(
            &pool,
            "players.search",
            json!({ "world_id": WORLD, "limit": 50 }),
        )
        .await,
    );
    let contracted = |n: usize| {
        players(&body)
            .iter()
            .find(|player| player["player_id"] == player_id(n))
            .unwrap_or_else(|| panic!("player {n} must be returned"))
            .clone()
    };
    assert_eq!(contracted(3)["ability"], 90);
    assert_eq!(contracted(3)["expected_wage_cents"], expected_wage(90));
    assert_eq!(contracted(3)["expected_wage_cents"], 6_480_000_000i64);
    assert_eq!(contracted(5)["ability"], 55);
    assert_eq!(contracted(5)["expected_wage_cents"], expected_wage(55));
    assert_eq!(contracted(5)["expected_wage_cents"], 2_420_000_000i64);

    // Free agents expose the same field, floored at ability 40.
    let db = Database::from_pool(pool.clone());
    db.insert_player(
        WORLD,
        &NewPlayer {
            id: player_id(99),
            name: "Low Ability".to_owned(),
            birth_date: date(2000, 1, 1),
            position: "defender".to_owned(),
            ability: 30,
            potential: 30,
        },
    )
    .await
    .unwrap();

    let body = result(
        request(
            &pool,
            "players.search",
            json!({ "world_id": WORLD, "free_agents": true, "limit": 50 }),
        )
        .await,
    );
    let free = |n: usize| {
        players(&body)
            .iter()
            .find(|player| player["player_id"] == player_id(n))
            .unwrap_or_else(|| panic!("free agent {n} must be returned"))
            .clone()
    };
    assert_eq!(free(7)["ability"], 75);
    assert_eq!(free(7)["expected_wage_cents"], expected_wage(75));
    assert_eq!(free(7)["expected_wage_cents"], 4_500_000_000i64);
    assert_eq!(free(99)["ability"], 30);
    assert_eq!(free(99)["expected_wage_cents"], 1_280_000_000i64);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn players_search_rejects_bad_arguments_and_unknown_ids(pool: PgPool) {
    seed(&pool).await;

    let unknown_world = error_code(
        request(
            &pool,
            "players.search",
            json!({ "world_id": "01JB7Y6Q3M8ZC4R5T9V2K1X0ZZ" }),
        )
        .await,
    );
    assert_eq!(unknown_world, "not_found");

    let unknown_club = error_code(
        request(
            &pool,
            "players.search",
            json!({ "world_id": WORLD, "club_id": "01JB7Y6Q3M8ZC4R5T9V2K1X0ZZ" }),
        )
        .await,
    );
    assert_eq!(unknown_club, "not_found");

    let cases = [
        json!({}),
        json!({ "world_id": WORLD, "position": "sweeper" }),
        json!({ "world_id": WORLD, "min_ability": 0 }),
        json!({ "world_id": WORLD, "max_ability": 101 }),
        json!({ "world_id": WORLD, "min_potential": 0 }),
        json!({ "world_id": WORLD, "max_age": 13 }),
        json!({ "world_id": WORLD, "max_age": 51 }),
        json!({ "world_id": WORLD, "limit": 0 }),
        json!({ "world_id": WORLD, "limit": 51 }),
        json!({ "world_id": WORLD, "offset": -1 }),
        json!({ "world_id": WORLD, "sort": "wage" }),
        json!({ "world_id": WORLD, "order": "up" }),
        json!({ "world_id": WORLD, "query": 7 }),
        json!({ "world_id": WORLD, "free_agents": "yes" }),
        json!({ "world_id": WORLD, "min_ability": 80, "max_ability": 60 }),
    ];
    for args in cases {
        let code = error_code(request(&pool, "players.search", args.clone()).await);
        assert_eq!(code, "invalid_args", "args {args}");
    }
}

#[tokio::test]
async fn players_search_without_a_database_returns_database_unavailable() {
    let line = json!({
        "protocol": 0,
        "id": ID,
        "type": "request",
        "body": {
            "name": "players.search",
            "args": { "world_id": WORLD }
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
