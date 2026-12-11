//! Catalog failure paths for `world.create`.
//!
//! This file is its own test binary, so mutating `OPENGAFFER_CATALOG_DIR` here
//! cannot affect the other integration tests.

use std::fs;
use std::path::PathBuf;

use gaffer_core::protocol::{Message, ResponseBody};
use gaffer_db::Database;
use gaffer_server::transport::stdio::handle_line_async;
use gaffer_server::world_create::CATALOG_DIR_ENV;
use serde_json::{Value, json};
use sqlx::PgPool;

const ID: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";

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

fn temp_dir(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "gaffer-server-world-create-{}-{name}",
        std::process::id()
    ))
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn catalog_problems_are_reported(pool: PgPool) {
    let token = result(
        request(
            &pool,
            "session.create",
            json!({ "display_name": "Memo", "password": "caballo-verde-1" }),
        )
        .await,
    )["token"]
        .as_str()
        .expect("token")
        .to_owned();

    // Missing directory.
    let missing = temp_dir("missing");
    let _ = fs::remove_dir_all(&missing);
    // SAFETY: this test binary runs a single test, so no other thread reads the
    // environment while it is mutated.
    unsafe { std::env::set_var(CATALOG_DIR_ENV, &missing) };

    let code = error_code(
        request(
            &pool,
            "world.create",
            json!({ "name": "Sin catálogo", "token": &token }),
        )
        .await,
    );
    assert_eq!(code, "catalog_missing");

    // Malformed pack.
    let broken = temp_dir("broken");
    let _ = fs::remove_dir_all(&broken);
    fs::create_dir_all(&broken).expect("creates the temp directory");
    fs::write(broken.join("manifest.json"), "{ not json").expect("writes the bad manifest");
    // SAFETY: same single-test process as above.
    unsafe { std::env::set_var(CATALOG_DIR_ENV, &broken) };

    let code = error_code(
        request(
            &pool,
            "world.create",
            json!({ "name": "Catálogo roto", "token": &token }),
        )
        .await,
    );
    assert_eq!(code, "catalog_invalid");

    // No world was left behind by either failed create.
    let worlds: i64 = sqlx::query_scalar("SELECT count(*) FROM control.worlds")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(worlds, 0);

    // SAFETY: same single-test process as above.
    unsafe { std::env::remove_var(CATALOG_DIR_ENV) };
    let _ = fs::remove_dir_all(&broken);
}
