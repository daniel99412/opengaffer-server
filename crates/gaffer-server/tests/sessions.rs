//! Session, seat and lease protocol requests, exercised against a real
//! PostgreSQL database via `#[sqlx::test]`.

use gaffer_core::protocol::{ErrorBody, Message, ResponseBody};
use gaffer_db::Database;
use gaffer_server::transport::stdio::{handle_line, handle_line_async};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;

const ID: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const WORLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
const CLUB_A: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0C1";
const CLUB_B: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0C2";
const MISSING_CLUB: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0C3";
const UNKNOWN_WORLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0ZZ";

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

fn error(body: ResponseBody) -> ErrorBody {
    assert!(!body.ok, "expected failed response, got {:?}", body.result);
    body.error.expect("failed response must carry an error")
}

fn error_code(body: ResponseBody) -> String {
    error(body).code
}

fn sha256_hex(value: &str) -> String {
    hex::encode(Sha256::digest(value.as_bytes()))
}

async fn seed_world(pool: &PgPool) {
    sqlx::query("INSERT INTO control.worlds (id, name, status) VALUES ($1, 'Liga MX', 'lobby')")
        .bind(WORLD)
        .execute(pool)
        .await
        .unwrap();
}

async fn seed_clubs_and_seats(pool: &PgPool) {
    sqlx::query(
        "INSERT INTO world.clubs
         (world_id, id, name, short_name, budget_cents, wage_budget_cents, reputation)
         VALUES ($1, $2, 'Aguilas', 'Agu', 0, 0, 0),
                ($1, $3, 'Zorros', 'Zor', 0, 0, 0)",
    )
    .bind(WORLD)
    .bind(CLUB_A)
    .bind(CLUB_B)
    .execute(pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO world.seats (world_id, club_id, status)
         VALUES ($1, $2, 'ai'), ($1, $3, 'ai')",
    )
    .bind(WORLD)
    .bind(CLUB_A)
    .bind(CLUB_B)
    .execute(pool)
    .await
    .unwrap();
}

async fn create_session(pool: &PgPool, display_name: &str, password: &str) -> Value {
    result(
        request(
            pool,
            "session.create",
            json!({ "display_name": display_name, "password": password }),
        )
        .await,
    )
}

fn token_of(session: &Value) -> String {
    session["token"].as_str().expect("token").to_owned()
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn session_create_resume_and_revoke(pool: PgPool) {
    let created = create_session(&pool, "Memo", "caballo-verde-1").await;

    let session_id = created["session_id"]
        .as_str()
        .expect("session id")
        .to_owned();
    let account_id = created["account"]["id"]
        .as_str()
        .expect("account id")
        .to_owned();
    let token = token_of(&created);

    assert_eq!(created["account"]["display_name"], "Memo");
    assert_eq!(session_id.len(), 26);
    assert_eq!(account_id.len(), 26);
    assert_eq!(token.len(), 64, "32 random bytes hex-encoded");
    assert_ne!(token, session_id);
    assert!(created["expires_at"].is_string());

    let stored_token: String =
        sqlx::query_scalar("SELECT token_hash FROM control.sessions WHERE id = $1")
            .bind(&session_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(stored_token, sha256_hex(&token));
    assert_ne!(stored_token, token, "the plaintext token is never stored");

    let password_hash: String =
        sqlx::query_scalar("SELECT password_hash FROM control.accounts WHERE id = $1")
            .bind(&account_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(password_hash.starts_with("$argon2"));
    assert!(!password_hash.contains("caballo-verde-1"));

    let resumed = result(request(&pool, "session.resume", json!({ "token": token })).await);
    assert_eq!(resumed["session_id"], session_id);
    assert_eq!(resumed["account"]["id"], account_id);
    assert_eq!(resumed["account"]["display_name"], "Memo");

    let revoked = result(request(&pool, "session.revoke", json!({ "token": token })).await);
    assert_eq!(revoked["revoked"], true);

    assert_eq!(
        error_code(request(&pool, "session.resume", json!({ "token": token })).await),
        "unauthorized"
    );
    assert_eq!(
        error_code(request(&pool, "session.revoke", json!({ "token": token })).await),
        "unauthorized"
    );

    // The revoked row is kept for audit; only `revoked_at` is stamped.
    let revoked_at: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("SELECT revoked_at FROM control.sessions WHERE id = $1")
            .bind(&session_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(revoked_at.is_some());
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn session_create_validates_arguments_and_email(pool: PgPool) {
    assert_eq!(
        error_code(request(&pool, "session.create", json!({})).await),
        "invalid_args"
    );
    assert_eq!(
        error_code(request(&pool, "session.create", json!({ "display_name": "Memo" })).await),
        "invalid_args"
    );
    assert_eq!(
        error_code(
            request(
                &pool,
                "session.create",
                json!({ "display_name": "Memo", "password": "short" }),
            )
            .await
        ),
        "invalid_args"
    );
    assert_eq!(
        error_code(
            request(
                &pool,
                "session.create",
                json!({
                    "display_name": "Memo",
                    "password": "caballo-verde-1",
                    "email": "not-an-email",
                }),
            )
            .await
        ),
        "invalid_args"
    );

    let first = result(
        request(
            &pool,
            "session.create",
            json!({
                "display_name": "Memo",
                "password": "caballo-verde-1",
                "email": "memo@example.com",
            }),
        )
        .await,
    );
    assert_eq!(first["account"]["display_name"], "Memo");

    let duplicate = error(
        request(
            &pool,
            "session.create",
            json!({
                "display_name": "Otro",
                "password": "caballo-verde-2",
                "email": "MEMO@example.com",
            }),
        )
        .await,
    );
    assert_eq!(duplicate.code, "conflict");
    assert_eq!(duplicate.details.unwrap()["email"], "memo@example.com");

    assert_eq!(
        error_code(request(&pool, "session.resume", json!({})).await),
        "unauthorized"
    );
    assert_eq!(
        error_code(request(&pool, "session.resume", json!({ "token": "nope" })).await),
        "unauthorized"
    );
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn join_consumes_invite_and_returns_world_info(pool: PgPool) {
    seed_world(&pool).await;
    seed_clubs_and_seats(&pool).await;

    let host = create_session(&pool, "Host", "caballo-verde-1").await;
    let host_token = token_of(&host);

    result(
        request(
            &pool,
            "host.acquire",
            json!({ "world_id": WORLD, "token": host_token }),
        )
        .await,
    );

    let invite = result(
        request(
            &pool,
            "session.invite",
            json!({
                "world_id": WORLD,
                "token": host_token,
                "role": "manager",
                "max_uses": 1,
            }),
        )
        .await,
    );
    let code = invite["code"].as_str().expect("invite code").to_owned();
    assert_eq!(code.len(), 64, "32 random bytes hex-encoded");

    let joiner = create_session(&pool, "Jugador", "caballo-verde-2").await;
    let joined = result(
        request(
            &pool,
            "session.join",
            json!({ "invite_code": code, "token": token_of(&joiner) }),
        )
        .await,
    );

    assert_eq!(joined["session_id"], joiner["session_id"]);
    assert_eq!(joined["world"]["id"], WORLD);
    assert_eq!(joined["world"]["name"], "Liga MX");
    assert_eq!(joined["world"]["status"], "lobby");
    assert_eq!(joined["role"], "manager");
    assert_eq!(joined["invite"]["uses"], 1);
    assert!(
        joined.get("token").is_none(),
        "existing sessions keep their token"
    );

    assert_eq!(
        error_code(
            request(
                &pool,
                "session.join",
                json!({ "invite_code": code, "token": token_of(&joiner) }),
            )
            .await
        ),
        "invite_exhausted"
    );

    // Joining without a token creates an account and session, returning the
    // token exactly once.
    let second = result(
        request(
            &pool,
            "session.invite",
            json!({
                "world_id": WORLD,
                "token": host_token,
                "max_uses": 2,
            }),
        )
        .await,
    );
    let second_code = second["code"].as_str().expect("invite code");
    let joined = result(
        request(
            &pool,
            "session.join",
            json!({
                "invite_code": second_code,
                "display_name": "Nuevo",
                "password": "caballo-verde-3",
            }),
        )
        .await,
    );
    assert_eq!(joined["account"]["display_name"], "Nuevo");
    assert_eq!(joined["token"].as_str().expect("issued token").len(), 64);

    assert_eq!(
        error_code(
            request(
                &pool,
                "session.join",
                json!({ "invite_code": "unknown-code", "token": host_token }),
            )
            .await
        ),
        "not_found"
    );
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn expired_invite_returns_invite_expired(pool: PgPool) {
    seed_world(&pool).await;

    sqlx::query(
        "INSERT INTO control.invites
         (id, world_id, code_hash, role, max_uses, expires_at, created_at)
         VALUES ($1, $2, $3, 'manager', 5, now() - interval '1 hour', now() - interval '2 hours')",
    )
    .bind("01JB7Y6Q3M8ZC4R5T9V2K1X0I1")
    .bind(WORLD)
    .bind(sha256_hex("expired-code"))
    .execute(&pool)
    .await
    .unwrap();

    let session = create_session(&pool, "Jugador", "caballo-verde-1").await;
    assert_eq!(
        error_code(
            request(
                &pool,
                "session.join",
                json!({ "invite_code": "expired-code", "token": token_of(&session) }),
            )
            .await
        ),
        "invite_expired"
    );
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn claim_seat_reports_optimistic_conflicts(pool: PgPool) {
    seed_world(&pool).await;
    seed_clubs_and_seats(&pool).await;

    let first = create_session(&pool, "Memo", "caballo-verde-1").await;
    let second = create_session(&pool, "Otro", "caballo-verde-2").await;

    let seats = result(request(&pool, "world.seats", json!({ "world_id": WORLD })).await);
    let seats = seats["seats"].as_array().expect("seats array");
    assert_eq!(seats.len(), 2);
    assert_eq!(seats[0]["club_id"], CLUB_A);
    assert_eq!(seats[0]["club_name"], "Aguilas");
    assert_eq!(seats[0]["club_short_name"], "Agu");
    assert_eq!(seats[1]["club_name"], "Zorros");
    assert_eq!(seats[1]["club_short_name"], "Zor");
    assert_eq!(seats[0]["status"], "ai");
    assert_eq!(seats[0]["version"], 1);
    assert_eq!(seats[0]["manager_account_id"], Value::Null);
    assert_eq!(seats[0]["manager_session_id"], Value::Null);

    let claimed = result(
        request(
            &pool,
            "clubs.claim",
            json!({
                "world_id": WORLD,
                "club_id": CLUB_A,
                "expected_version": 1,
                "token": token_of(&first),
            }),
        )
        .await,
    );
    assert_eq!(claimed["seat"]["club_id"], CLUB_A);
    assert_eq!(claimed["seat"]["club_name"], "Aguilas");
    assert_eq!(claimed["seat"]["club_short_name"], "Agu");
    assert_eq!(claimed["seat"]["status"], "human");
    assert_eq!(claimed["seat"]["version"], 2);
    assert_eq!(
        claimed["seat"]["manager_account_id"],
        first["account"]["id"]
    );
    assert_eq!(claimed["seat"]["manager_session_id"], first["session_id"]);

    // Re-claiming a club owned by the same account is idempotent, even with a
    // stale expected_version: no new version bump.
    let again = result(
        request(
            &pool,
            "clubs.claim",
            json!({
                "world_id": WORLD,
                "club_id": CLUB_A,
                "expected_version": 1,
                "token": token_of(&first),
            }),
        )
        .await,
    );
    assert_eq!(again["seat"]["version"], 2);
    assert_eq!(again["seat"]["manager_account_id"], first["account"]["id"]);

    let taken = error(
        request(
            &pool,
            "clubs.claim",
            json!({
                "world_id": WORLD,
                "club_id": CLUB_A,
                "expected_version": 2,
                "token": token_of(&second),
            }),
        )
        .await,
    );
    assert_eq!(taken.code, "conflict");
    let details = taken.details.expect("conflict details");
    assert_eq!(details["current_version"], 2);
    assert_eq!(details["current_status"], "human");
    assert_eq!(details["manager_account_id"], first["account"]["id"]);
    assert_eq!(details["manager_session_id"], first["session_id"]);

    assert_eq!(
        error_code(
            request(
                &pool,
                "clubs.claim",
                json!({
                    "world_id": WORLD,
                    "club_id": MISSING_CLUB,
                    "expected_version": 1,
                    "token": token_of(&first),
                }),
            )
            .await
        ),
        "not_found"
    );
    assert_eq!(
        error_code(
            request(
                &pool,
                "clubs.claim",
                json!({
                    "world_id": UNKNOWN_WORLD,
                    "club_id": CLUB_A,
                    "expected_version": 1,
                    "token": token_of(&first),
                }),
            )
            .await
        ),
        "not_found"
    );
    assert_eq!(
        error_code(
            request(
                &pool,
                "clubs.claim",
                json!({ "world_id": WORLD, "club_id": CLUB_A, "token": token_of(&first) }),
            )
            .await
        ),
        "invalid_args"
    );
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn lease_acquire_renew_release_and_stale_owner(pool: PgPool) {
    seed_world(&pool).await;

    let first = create_session(&pool, "Host", "caballo-verde-1").await;
    let second = create_session(&pool, "Rival", "caballo-verde-2").await;
    let first_token = token_of(&first);
    let second_token = token_of(&second);

    let acquired = result(
        request(
            &pool,
            "host.acquire",
            json!({ "world_id": WORLD, "token": first_token, "ttl_seconds": 60 }),
        )
        .await,
    );
    assert_eq!(acquired["epoch"], 1);
    assert_eq!(acquired["owner_session_id"], first["session_id"]);
    assert!(acquired["expires_at"].is_string());

    let held = error(
        request(
            &pool,
            "host.acquire",
            json!({ "world_id": WORLD, "token": second_token }),
        )
        .await,
    );
    assert_eq!(held.code, "lease_held");
    let details = held.details.expect("lease details");
    assert_eq!(details["epoch"], 1);
    assert_eq!(details["owner_session_id"], first["session_id"]);

    let renewed = result(
        request(
            &pool,
            "host.renew",
            json!({ "world_id": WORLD, "token": first_token, "ttl_seconds": 90 }),
        )
        .await,
    );
    assert_eq!(renewed["epoch"], 2);
    assert_eq!(renewed["owner_session_id"], first["session_id"]);

    assert_eq!(
        error_code(
            request(
                &pool,
                "host.renew",
                json!({ "world_id": WORLD, "token": second_token }),
            )
            .await
        ),
        "lease_held"
    );

    let released = result(
        request(
            &pool,
            "host.release",
            json!({ "world_id": WORLD, "token": first_token }),
        )
        .await,
    );
    assert_eq!(released["released"], true);

    let taken = result(
        request(
            &pool,
            "host.acquire",
            json!({ "world_id": WORLD, "token": second_token }),
        )
        .await,
    );
    assert_eq!(taken["epoch"], 1);
    assert_eq!(taken["owner_session_id"], second["session_id"]);

    // The old owner is stale: renew and release are rejected.
    assert_eq!(
        error_code(
            request(
                &pool,
                "host.renew",
                json!({ "world_id": WORLD, "token": first_token }),
            )
            .await
        ),
        "lease_held"
    );
    assert_eq!(
        error_code(
            request(
                &pool,
                "host.release",
                json!({ "world_id": WORLD, "token": first_token }),
            )
            .await
        ),
        "lease_held"
    );

    let released = result(
        request(
            &pool,
            "host.release",
            json!({ "world_id": WORLD, "token": second_token }),
        )
        .await,
    );
    assert_eq!(released["released"], true);

    assert_eq!(
        error_code(
            request(
                &pool,
                "host.release",
                json!({ "world_id": WORLD, "token": second_token }),
            )
            .await
        ),
        "not_found"
    );
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn expired_lease_cannot_be_renewed_but_can_be_stolen(pool: PgPool) {
    seed_world(&pool).await;

    let owner = create_session(&pool, "Host", "caballo-verde-1").await;
    let rival = create_session(&pool, "Rival", "caballo-verde-2").await;
    let owner_token = token_of(&owner);
    let rival_token = token_of(&rival);

    result(
        request(
            &pool,
            "host.acquire",
            json!({ "world_id": WORLD, "token": owner_token }),
        )
        .await,
    );

    sqlx::query(
        "UPDATE control.world_leases
         SET expires_at = now() - interval '1 minute',
             updated_at = now() - interval '2 minutes'
         WHERE world_id = $1",
    )
    .bind(WORLD)
    .execute(&pool)
    .await
    .unwrap();

    let stale = error(
        request(
            &pool,
            "host.renew",
            json!({ "world_id": WORLD, "token": owner_token }),
        )
        .await,
    );
    assert_eq!(stale.code, "lease_held");
    assert_eq!(stale.details.expect("details")["epoch"], 1);

    let stolen = result(
        request(
            &pool,
            "host.acquire",
            json!({ "world_id": WORLD, "token": rival_token }),
        )
        .await,
    );
    assert_eq!(stolen["epoch"], 2);
    assert_eq!(stolen["owner_session_id"], rival["session_id"]);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn invite_creation_requires_the_host_lease(pool: PgPool) {
    seed_world(&pool).await;

    let host = create_session(&pool, "Host", "caballo-verde-1").await;
    let host_token = token_of(&host);

    assert_eq!(
        error_code(
            request(
                &pool,
                "session.invite",
                json!({ "world_id": WORLD, "token": host_token }),
            )
            .await
        ),
        "unauthorized"
    );

    result(
        request(
            &pool,
            "host.acquire",
            json!({ "world_id": WORLD, "token": host_token }),
        )
        .await,
    );

    let invite = result(
        request(
            &pool,
            "session.invite",
            json!({ "world_id": WORLD, "token": host_token, "max_uses": 3 }),
        )
        .await,
    );
    assert_eq!(invite["invite"]["role"], "manager");
    assert_eq!(invite["invite"]["max_uses"], 3);
    assert_eq!(invite["invite"]["uses"], 0);

    let invites = result(request(&pool, "world.invites", json!({ "world_id": WORLD })).await);
    let invites = invites["invites"].as_array().expect("invites array");
    assert_eq!(invites.len(), 1);
    assert!(invites[0].get("code").is_none());
    assert!(invites[0].get("code_hash").is_none());

    // A rival cannot read the lease away, nor mint invites for it once it
    // holds the lease.
    let rival = create_session(&pool, "Rival", "caballo-verde-2").await;
    assert_eq!(
        error_code(
            request(
                &pool,
                "session.invite",
                json!({ "world_id": WORLD, "token": token_of(&rival) }),
            )
            .await
        ),
        "lease_held"
    );
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn seat_and_invite_reads_reject_unknown_worlds(pool: PgPool) {
    seed_world(&pool).await;

    assert_eq!(
        error_code(request(&pool, "world.seats", json!({ "world_id": UNKNOWN_WORLD })).await),
        "not_found"
    );
    assert_eq!(
        error_code(request(&pool, "world.invites", json!({ "world_id": UNKNOWN_WORLD })).await),
        "not_found"
    );
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn session_login_returns_a_new_session_and_errors_are_classified(pool: PgPool) {
    let created = create_session(&pool, "Memo", "caballo-verde-1").await;
    let account_id = created["account"]["id"].as_str().expect("account id");

    let duplicate = error(
        request(
            &pool,
            "session.create",
            json!({ "display_name": " memo ", "password": "caballo-verde-2" }),
        )
        .await,
    );
    assert_eq!(duplicate.code, "conflict");
    assert_eq!(duplicate.details.unwrap()["display_name"], "memo");

    // Different display names are fine.
    let other = create_session(&pool, "Otro", "caballo-verde-3").await;
    assert_ne!(other["account"]["id"], account_id);

    let wrong = error(
        request(
            &pool,
            "session.login",
            json!({ "display_name": "Memo", "password": "caballo-verde-2" }),
        )
        .await,
    );
    assert_eq!(wrong.code, "unauthorized");

    let unknown = error(
        request(
            &pool,
            "session.login",
            json!({ "display_name": "Nadie", "password": "caballo-verde-1" }),
        )
        .await,
    );
    assert_eq!(unknown.code, "not_found");

    let logged_in = result(
        request(
            &pool,
            "session.login",
            json!({ "display_name": "  MEMO ", "password": "caballo-verde-1" }),
        )
        .await,
    );
    assert_eq!(logged_in["account"]["id"], account_id);
    assert_eq!(logged_in["account"]["display_name"], "Memo");
    assert_ne!(logged_in["session_id"], created["session_id"]);
    assert_ne!(logged_in["token"], created["token"]);
    assert_eq!(
        logged_in["token"].as_str().expect("token").len(),
        64,
        "token is 32 random bytes hex-encoded"
    );
    assert!(logged_in["expires_at"].is_string());
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn account_keeps_club_after_session_revocation_and_login(pool: PgPool) {
    seed_world(&pool).await;
    seed_clubs_and_seats(&pool).await;

    let first = create_session(&pool, "Memo", "caballo-verde-1").await;
    let account_id = first["account"]["id"].clone();
    let first_token = token_of(&first);

    let claimed = result(
        request(
            &pool,
            "clubs.claim",
            json!({
                "world_id": WORLD,
                "club_id": CLUB_A,
                "expected_version": 1,
                "token": first_token,
            }),
        )
        .await,
    );
    assert_eq!(claimed["seat"]["manager_account_id"], account_id);
    assert_eq!(claimed["seat"]["manager_session_id"], first["session_id"]);

    result(request(&pool, "session.revoke", json!({ "token": first_token })).await);

    let logged_in = result(
        request(
            &pool,
            "session.login",
            json!({ "display_name": "Memo", "password": "caballo-verde-1" }),
        )
        .await,
    );
    assert_eq!(logged_in["account"]["id"], account_id);
    assert_ne!(logged_in["session_id"], first["session_id"]);
    let second_token = token_of(&logged_in);

    let seats = result(request(&pool, "world.seats", json!({ "world_id": WORLD })).await);
    let seat_a = seats["seats"]
        .as_array()
        .unwrap()
        .iter()
        .find(|seat| seat["club_id"] == CLUB_A)
        .expect("club A seat");
    assert_eq!(seat_a["status"], "human");
    assert_eq!(seat_a["manager_account_id"], account_id);
    assert_eq!(seat_a["manager_session_id"], first["session_id"]);

    // The new session of the same account can act for the club without
    // re-claiming. Passing the auth gate reaches the later validation error.
    let eleven: Vec<String> = (0..11).map(|i| format!("player-{i}")).collect();
    let tactics = error(
        request(
            &pool,
            "tactics.set",
            json!({
                "world_id": WORLD,
                "club_id": CLUB_A,
                "formation": "4-4-2",
                "player_ids": eleven,
                "token": second_token,
            }),
        )
        .await,
    );
    assert_eq!(tactics.code, "invalid_args");

    let transfer = error(
        request(
            &pool,
            "transfers.sign",
            json!({
                "world_id": WORLD,
                "player_id": "01JB7Y6Q3M8ZC4R5T9V2K1X0P1",
                "to_club_id": CLUB_A,
                "fee_cents": 0,
                "wage_cents": 1,
                "years": 1,
                "token": second_token,
            }),
        )
        .await,
    );
    assert_ne!(transfer.code, "not_your_club");
    assert_ne!(transfer.code, "lease_required");

    let contract = error(
        request(
            &pool,
            "contracts.release",
            json!({
                "world_id": WORLD,
                "club_id": CLUB_A,
                "player_id": "01JB7Y6Q3M8ZC4R5T9V2K1X0P1",
                "token": second_token,
            }),
        )
        .await,
    );
    assert_eq!(contract.code, "not_found");

    // Another account cannot act for the club.
    let rival = create_session(&pool, "Rival", "caballo-verde-2").await;
    let rival_token = token_of(&rival);

    let rival_tactics = error(
        request(
            &pool,
            "tactics.set",
            json!({
                "world_id": WORLD,
                "club_id": CLUB_A,
                "formation": "4-4-2",
                "player_ids": eleven,
                "token": rival_token,
            }),
        )
        .await,
    );
    assert_eq!(rival_tactics.code, "not_your_club");

    let rival_transfer = error(
        request(
            &pool,
            "transfers.sign",
            json!({
                "world_id": WORLD,
                "player_id": "01JB7Y6Q3M8ZC4R5T9V2K1X0P1",
                "to_club_id": CLUB_A,
                "fee_cents": 0,
                "wage_cents": 1,
                "years": 1,
                "token": rival_token,
            }),
        )
        .await,
    );
    assert_eq!(rival_transfer.code, "not_your_club");

    let rival_contract = error(
        request(
            &pool,
            "contracts.release",
            json!({
                "world_id": WORLD,
                "club_id": CLUB_A,
                "player_id": "01JB7Y6Q3M8ZC4R5T9V2K1X0P1",
                "token": rival_token,
            }),
        )
        .await,
    );
    assert_eq!(rival_contract.code, "not_your_club");

    // Claiming is still idempotent for the same account from the new session
    // and still conflicts for the rival.
    let claim_again = result(
        request(
            &pool,
            "clubs.claim",
            json!({
                "world_id": WORLD,
                "club_id": CLUB_A,
                "expected_version": 1,
                "token": second_token,
            }),
        )
        .await,
    );
    assert_eq!(claim_again["seat"]["version"], 2);
    assert_eq!(claim_again["seat"]["manager_account_id"], account_id);

    let rival_claim = error(
        request(
            &pool,
            "clubs.claim",
            json!({
                "world_id": WORLD,
                "club_id": CLUB_A,
                "expected_version": 2,
                "token": rival_token,
            }),
        )
        .await,
    );
    assert_eq!(rival_claim.code, "conflict");
    let details = rival_claim.details.expect("conflict details");
    assert_eq!(details["manager_account_id"], account_id);
}

#[sqlx::test(migrations = "../gaffer-db/migrations")]
async fn world_list_returns_your_clubs_for_a_valid_token(pool: PgPool) {
    seed_world(&pool).await;
    seed_clubs_and_seats(&pool).await;

    let memo = create_session(&pool, "Memo", "caballo-verde-1").await;
    let memo_token = token_of(&memo);
    for (club, version) in [(CLUB_A, 1), (CLUB_B, 1)] {
        result(
            request(
                &pool,
                "clubs.claim",
                json!({
                    "world_id": WORLD,
                    "club_id": club,
                    "expected_version": version,
                    "token": memo_token,
                }),
            )
            .await,
        );
    }

    let listed = result(request(&pool, "world.list", json!({ "token": memo_token })).await);
    let world = listed["worlds"]
        .as_array()
        .unwrap()
        .iter()
        .find(|world| world["id"] == WORLD)
        .expect("world");
    assert_eq!(
        world["your_clubs"],
        json!([
            { "club_id": CLUB_A, "club_name": "Aguilas", "club_short_name": "Agu" },
            { "club_id": CLUB_B, "club_name": "Zorros", "club_short_name": "Zor" },
        ])
    );

    // Without a token, or with an invalid/revoked token, the method still
    // succeeds and returns empty lists.
    for args in [
        json!({}),
        json!({ "token": "nope" }),
        json!({ "token": 123 }),
    ] {
        let listed = result(request(&pool, "world.list", args).await);
        let world = listed["worlds"]
            .as_array()
            .unwrap()
            .iter()
            .find(|world| world["id"] == WORLD)
            .expect("world");
        assert_eq!(world["your_clubs"], json!([]));
    }

    result(request(&pool, "session.revoke", json!({ "token": memo_token })).await);
    let listed = result(request(&pool, "world.list", json!({ "token": memo_token })).await);
    let world = listed["worlds"]
        .as_array()
        .unwrap()
        .iter()
        .find(|world| world["id"] == WORLD)
        .expect("world");
    assert_eq!(world["your_clubs"], json!([]));
}

#[test]
fn session_requests_without_a_database_return_database_unavailable() {
    for (name, args) in [
        (
            "session.create",
            json!({ "display_name": "Memo", "password": "caballo-verde-1" }),
        ),
        ("session.resume", json!({ "token": "nope" })),
        (
            "host.acquire",
            json!({ "world_id": WORLD, "token": "nope" }),
        ),
    ] {
        let line = json!({
            "protocol": 0,
            "id": ID,
            "type": "request",
            "body": { "name": name, "args": args }
        })
        .to_string();

        let envelope = handle_line(&line);
        envelope.validate().expect("response must be valid");

        let body = match envelope.message {
            Message::Response { body } => body,
            other => panic!("expected response, got {other:?}"),
        };
        assert_eq!(error_code(body), "database_unavailable", "method {name}");
    }
}
