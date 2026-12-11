//! Durable event log: `world.events` against a real PostgreSQL database.

use gaffer_core::protocol::{Message, ResponseBody};
use gaffer_db::Database;
use gaffer_server::transport::stdio::handle_line_async;
use serde_json::{Value, json};
use sqlx::PgPool;

const ID: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const WORLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AK";
const UNKNOWN: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0ZZ";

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

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn world_events_returns_events_in_order_and_respects_after_seq(pool: PgPool) {
    let db = Database::from_pool(pool.clone());
    db.create_world_if_missing(WORLD, "Liga MX").await.unwrap();
    db.append_event(WORLD, "world.created", json!({ "name": "Liga MX" }))
        .await
        .unwrap();
    db.append_event(WORLD, "club.claimed", json!({ "club_id": "C1" }))
        .await
        .unwrap();
    db.append_event(WORLD, "round.played", json!({ "round": 1 }))
        .await
        .unwrap();

    let body = result(request(&pool, "world.events", json!({ "world_id": WORLD })).await);
    assert_eq!(body["world_id"], WORLD);
    assert_eq!(body["latest_seq"], 3);

    let events = body["events"].as_array().expect("events array");
    assert_eq!(events.len(), 3);
    assert_eq!(events[0]["seq"], 1);
    assert_eq!(events[0]["name"], "world.created");
    assert!(events[0]["event_id"].is_string());
    assert!(events[0]["created_at"].is_string());
    assert_eq!(events[1]["name"], "club.claimed");
    assert_eq!(events[2]["data"]["round"], 1);

    let body = result(
        request(
            &pool,
            "world.events",
            json!({ "world_id": WORLD, "after_seq": 1 }),
        )
        .await,
    );
    let events = body["events"].as_array().expect("events array");
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["seq"], 2);
    assert_eq!(events[1]["seq"], 3);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn world_events_rejects_an_unknown_world(pool: PgPool) {
    let body = request(&pool, "world.events", json!({ "world_id": UNKNOWN })).await;

    assert_eq!(error_code(body), "not_found");
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn world_events_rejects_bad_arguments(pool: PgPool) {
    assert_eq!(
        error_code(request(&pool, "world.events", json!({})).await),
        "invalid_args"
    );
    assert_eq!(
        error_code(
            request(
                &pool,
                "world.events",
                json!({ "world_id": WORLD, "after_seq": -1 }),
            )
            .await
        ),
        "invalid_args"
    );
}

#[tokio::test]
async fn world_events_without_database_returns_database_unavailable() {
    let line = json!({
        "protocol": 0,
        "id": ID,
        "type": "request",
        "body": { "name": "world.events", "args": { "world_id": WORLD } }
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
