//! Session, seat and world-lease requests backed by PostgreSQL.
//!
//! These methods are the authenticated side of protocol v0: a client creates a
//! session, presents the returned bearer token, joins a world through an invite,
//! claims a club and coordinates writes with the world lease. Plaintext tokens
//! and passwords never reach the database: tokens are stored as SHA-256 hashes
//! and passwords as Argon2id hashes.

use argon2::Argon2;
use argon2::password_hash::rand_core::{OsRng, RngCore};
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use chrono::{DateTime, Duration, Utc};
use std::collections::HashMap;

use gaffer_db::{Account, Club, Database, DbError, Invite, Seat, Session as StoredSession};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use ulid::Ulid;

use crate::service::RequestError;

/// Session token lifetime.
const TOKEN_TTL_HOURS: i64 = 24;
/// Default world-lease lifetime.
const DEFAULT_LEASE_TTL_SECONDS: i64 = 30;
/// Minimum accepted world-lease lifetime.
const MIN_LEASE_TTL_SECONDS: i64 = 5;
/// Maximum accepted world-lease lifetime.
const MAX_LEASE_TTL_SECONDS: i64 = 300;
/// Default invite lifetime (one day).
const DEFAULT_INVITE_TTL_SECONDS: i64 = 86_400;
/// Minimum accepted invite lifetime.
const MIN_INVITE_TTL_SECONDS: i64 = 60;
/// Maximum accepted invite lifetime (seven days).
const MAX_INVITE_TTL_SECONDS: i64 = 604_800;

/// Request methods served by this module.
pub const METHODS: &[&str] = &[
    "session.create",
    "session.login",
    "session.resume",
    "session.revoke",
    "session.join",
    "session.invite",
    "world.seats",
    "world.invites",
    "clubs.claim",
    "host.acquire",
    "host.renew",
    "host.release",
];

/// Returns whether `name` is a session, seat or lease request method.
pub fn is_method(name: &str) -> bool {
    METHODS.contains(&name)
}

/// Answers a session, seat or lease request.
pub async fn handle(db: &Database, name: &str, args: &Value) -> Result<Value, RequestError> {
    match name {
        "session.create" => session_create(db, args).await,
        "session.login" => session_login(db, args).await,
        "session.resume" => session_resume(db, args).await,
        "session.revoke" => session_revoke(db, args).await,
        "session.join" => session_join(db, args).await,
        "session.invite" => session_invite(db, args).await,
        "world.seats" => world_seats(db, args).await,
        "world.invites" => world_invites(db, args).await,
        "clubs.claim" => clubs_claim(db, args).await,
        "host.acquire" => host_acquire(db, args).await,
        "host.renew" => host_renew(db, args).await,
        "host.release" => host_release(db, args).await,
        other => Err(RequestError::Internal(format!(
            "request method not routed: {other}"
        ))),
    }
}

// ── session handlers ───────────────────────────────────────────────────────

async fn session_create(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let (account, session, token) = create_account_session(db, args).await?;

    Ok(session_response(&account, &session, token))
}

async fn session_login(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let display_name = required_str(args, "display_name")?.trim().to_owned();
    let password = required_str(args, "password")?;

    let accounts = db.list_accounts_by_display_name(&display_name).await?;
    if accounts.is_empty() {
        return Err(RequestError::not_found(format!(
            "account not found: {display_name}"
        )));
    }

    let Some(account) = accounts
        .into_iter()
        .find(|account| verify_password(password, &account.password_hash))
    else {
        return Err(RequestError::unauthorized("invalid credentials"));
    };

    let (session, token) = issue_session(db, &account.id).await?;
    Ok(session_response(&account, &session, token))
}

async fn session_resume(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let (session, account) = authenticate(db, token_arg(args)?).await?;

    Ok(json!({
        "session_id": session.id,
        "created_at": session.created_at,
        "expires_at": session.expires_at,
        "account": account_value(&account),
    }))
}

async fn session_revoke(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let (session, _account) = authenticate(db, token_arg(args)?).await?;

    match db.revoke_session(&session.id).await {
        Ok(_) => Ok(json!({ "revoked": true })),
        Err(DbError::NotFound { .. }) => {
            Err(RequestError::unauthorized("session is already revoked"))
        }
        Err(error) => Err(error.into()),
    }
}

async fn session_join(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let invite_code = required_str(args, "invite_code")?;
    let token = optional_token(args);

    let (session, account, issued_token) = match token {
        Some(token) => {
            let (session, account) = authenticate(db, token).await?;
            (session, account, None)
        }
        None => {
            // Joining without a session creates one from name and password.
            let (account, session, token) = create_account_session(db, args).await?;
            (session, account, Some(token))
        }
    };

    let code_hash = sha256_hex(invite_code);
    let invite = match db.consume_invite(&code_hash).await {
        Ok(invite) => invite,
        Err(DbError::NotFound { .. }) => {
            return Err(RequestError::not_found("invite not found"));
        }
        Err(DbError::Conflict { .. }) => return Err(classify_invite(db, &code_hash).await?),
        Err(error) => return Err(error.into()),
    };

    let world = load_world(db, &invite.world_id).await?;
    let mut result = json!({
        "session_id": session.id,
        "expires_at": session.expires_at,
        "account": account_value(&account),
        "world": {
            "id": world.id,
            "name": world.name,
            "status": world.status,
        },
        "role": invite.role,
        "invite": invite_value(&invite),
    });

    if let Some(token) = issued_token {
        result["token"] = json!(token);
    }

    Ok(result)
}

async fn session_invite(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_str(args, "world_id")?;
    let (session, _account) = authenticate(db, token_arg(args)?).await?;
    let world = load_world(db, world_id).await?;

    ensure_host_lease(db, &world.id, &session.id).await?;

    let role = optional_str(args, "role")?.unwrap_or("manager");
    if role.is_empty() || role.len() > 32 {
        return Err(RequestError::invalid_args(
            "`role` must be a non-empty string of at most 32 characters",
        ));
    }

    let max_uses = optional_i64(args, "max_uses")?.unwrap_or(1);
    if !(1..=100).contains(&max_uses) {
        return Err(RequestError::invalid_args(
            "`max_uses` must be between 1 and 100",
        ));
    }

    let ttl_seconds = optional_i64(args, "ttl_seconds")?.unwrap_or(DEFAULT_INVITE_TTL_SECONDS);
    if !(MIN_INVITE_TTL_SECONDS..=MAX_INVITE_TTL_SECONDS).contains(&ttl_seconds) {
        return Err(RequestError::invalid_args(format!(
            "`ttl_seconds` must be between {MIN_INVITE_TTL_SECONDS} and {MAX_INVITE_TTL_SECONDS}"
        )));
    }

    let code = random_hex();
    let code_hash = sha256_hex(&code);
    let expires_at = Utc::now() + Duration::seconds(ttl_seconds);

    let invite = db
        .create_invite(&world.id, &code_hash, role, max_uses as i32, expires_at)
        .await?;

    Ok(json!({
        "code": code,
        "invite": invite_value(&invite),
    }))
}

// ── seat and lease handlers ────────────────────────────────────────────────

async fn world_seats(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_str(args, "world_id")?;
    let world = load_world(db, world_id).await?;
    let seats = db.list_seats(&world.id).await?;
    let clubs: HashMap<String, Club> = db
        .list_clubs(&world.id)
        .await?
        .into_iter()
        .map(|club| (club.id.clone(), club))
        .collect();

    Ok(json!({
        "world_id": world.id,
        "seats": seats
            .iter()
            .map(|seat| seat_value(seat, clubs.get(&seat.club_id)))
            .collect::<Vec<_>>(),
    }))
}

async fn world_invites(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_str(args, "world_id")?;
    let world = load_world(db, world_id).await?;
    let invites = db.list_invites(&world.id).await?;

    Ok(json!({
        "world_id": world.id,
        "invites": invites.iter().map(invite_value).collect::<Vec<_>>(),
    }))
}

async fn clubs_claim(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_str(args, "world_id")?;
    let club_id = required_str(args, "club_id")?;
    let expected_version = required_i64(args, "expected_version")?;
    let (session, account) = authenticate(db, token_arg(args)?).await?;
    let world = load_world(db, world_id).await?;

    // A club already owned by the same account is returned idempotently, even
    // from a fresh session, without bumping the version or emitting an event.
    if let Some(existing) = db
        .list_seats(&world.id)
        .await?
        .into_iter()
        .find(|seat| seat.club_id == club_id)
    {
        if seat_owned_by(&existing, &account.id, &session.id) {
            let club = db.load_club(&world.id, &existing.club_id).await?;
            return Ok(json!({
                "world_id": world.id,
                "seat": seat_value(&existing, club.as_ref()),
            }));
        }
        if existing.status == "human" {
            return Err(seat_conflict(&world.id, &existing));
        }
    }

    match db
        .claim_seat(
            &world.id,
            club_id,
            &account.id,
            &session.id,
            expected_version,
        )
        .await
    {
        Ok(seat) => {
            crate::events::emit(
                db,
                &world.id,
                "club.claimed",
                json!({
                    "club_id": &seat.club_id,
                    "session_id": &session.id,
                    "account_id": &account.id,
                    "version": seat.version,
                }),
            )
            .await;

            let club = db.load_club(&world.id, &seat.club_id).await?;

            Ok(json!({
                "world_id": world.id,
                "seat": seat_value(&seat, club.as_ref()),
            }))
        }
        Err(DbError::Conflict { .. }) => match load_seat(db, &world.id, club_id).await? {
            Some(seat) => Err(seat_conflict_row(&world.id, &seat)),
            None => Err(RequestError::not_found(format!(
                "seat not found: {}/{club_id}",
                world.id
            ))),
        },
        Err(DbError::NotFound { .. }) => Err(RequestError::not_found(format!(
            "seat not found: {}/{club_id}",
            world.id
        ))),
        Err(error) => Err(error.into()),
    }
}

async fn host_acquire(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_str(args, "world_id")?;
    let ttl = lease_ttl(args)?;
    let (session, _account) = authenticate(db, token_arg(args)?).await?;
    let world = load_world(db, world_id).await?;

    match db
        .acquire_lease(&world.id, &session.id, Duration::seconds(ttl))
        .await
    {
        Ok(lease) => {
            crate::events::emit(
                db,
                &world.id,
                "host.acquired",
                json!({
                    "owner_session_id": &lease.owner_session_id,
                    "epoch": lease.epoch,
                    "expires_at": lease.expires_at,
                }),
            )
            .await;

            Ok(lease_value(&lease))
        }
        Err(DbError::Conflict { .. }) => Err(lease_error(db, &world.id).await?),
        Err(error) => Err(error.into()),
    }
}

async fn host_renew(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_str(args, "world_id")?;
    let ttl = lease_ttl(args)?;
    let (session, _account) = authenticate(db, token_arg(args)?).await?;
    let world = load_world(db, world_id).await?;

    let lease = db
        .load_lease(&world.id)
        .await?
        .ok_or_else(|| RequestError::not_found(format!("world lease not found: {}", world.id)))?;

    if lease.owner_session_id != session.id {
        return Err(lease_held(&lease));
    }
    if lease.expires_at <= Utc::now() {
        return Err(RequestError::lease_held(
            "world lease expired; acquire a new one",
            lease_details(&lease),
        ));
    }

    match db
        .renew_lease(&world.id, &session.id, Duration::seconds(ttl))
        .await
    {
        Ok(lease) => Ok(lease_value(&lease)),
        Err(DbError::Conflict { .. }) => Err(lease_error(db, &world.id).await?),
        Err(error) => Err(error.into()),
    }
}

async fn host_release(db: &Database, args: &Value) -> Result<Value, RequestError> {
    let world_id = required_str(args, "world_id")?;
    let (session, _account) = authenticate(db, token_arg(args)?).await?;
    let world = load_world(db, world_id).await?;

    let lease = db
        .load_lease(&world.id)
        .await?
        .ok_or_else(|| RequestError::not_found(format!("world lease not found: {}", world.id)))?;

    if lease.owner_session_id != session.id {
        return Err(lease_held(&lease));
    }

    match db.release_lease(&world.id, &session.id).await {
        Ok(()) => {
            crate::events::emit(
                db,
                &world.id,
                "host.released",
                json!({ "owner_session_id": &session.id }),
            )
            .await;

            Ok(json!({ "released": true }))
        }
        Err(DbError::Conflict { .. }) => Err(lease_error(db, &world.id).await?),
        Err(DbError::NotFound { .. }) => Err(RequestError::not_found(format!(
            "world lease not found: {}",
            world.id
        ))),
        Err(error) => Err(error.into()),
    }
}

// ── authentication ─────────────────────────────────────────────────────────

/// Loads and validates a live session for `token`.
pub(crate) async fn authenticate(
    db: &Database,
    token: &str,
) -> Result<(StoredSession, Account), RequestError> {
    let token_hash = sha256_hex(token);
    let session = db
        .load_session_by_token_hash(&token_hash)
        .await?
        .ok_or_else(|| RequestError::unauthorized("invalid session token"))?;

    if session.revoked_at.is_some() {
        return Err(RequestError::unauthorized("session has been revoked"));
    }
    if session.expires_at <= Utc::now() {
        return Err(RequestError::unauthorized("session has expired"));
    }

    let account = load_account_by_id(db, &session.account_id)
        .await?
        .ok_or_else(|| RequestError::unauthorized("session account no longer exists"))?;

    Ok((session, account))
}

/// Creates an account and a session, returning the plaintext token once.
async fn create_account_session(
    db: &Database,
    args: &Value,
) -> Result<(Account, StoredSession, String), RequestError> {
    let display_name = required_str(args, "display_name")?.trim().to_owned();
    if display_name.is_empty() || display_name.len() > 64 {
        return Err(RequestError::invalid_args(
            "`display_name` must be between 1 and 64 characters",
        ));
    }

    let password = required_str(args, "password")?;
    if password.len() < 8 || password.len() > 256 {
        return Err(RequestError::invalid_args(
            "`password` must be between 8 and 256 characters",
        ));
    }

    let email = match optional_str(args, "email")? {
        Some(email) => {
            let email = email.trim().to_lowercase();
            if !email.contains('@') {
                return Err(RequestError::invalid_args("`email` must contain `@`"));
            }
            email
        }
        None => format!("player-{}@sessions.opengaffer.local", Ulid::new()),
    };

    if !db
        .list_accounts_by_display_name(&display_name)
        .await?
        .is_empty()
    {
        return Err(RequestError::conflict(
            "display name is already taken",
            json!({ "display_name": &display_name }),
        ));
    }

    if db.load_account_by_email(&email).await?.is_some() {
        return Err(RequestError::conflict(
            "email is already registered",
            json!({ "email": email }),
        ));
    }

    let password_hash = hash_password(password)?;
    let account = db
        .create_account(&email, &display_name, &password_hash)
        .await?;

    let (session, token) = issue_session(db, &account.id).await?;

    Ok((account, session, token))
}

/// Creates a new login session for `account_id`, returning its plaintext token
/// exactly once.
async fn issue_session(
    db: &Database,
    account_id: &str,
) -> Result<(StoredSession, String), RequestError> {
    let token = random_hex();
    let token_hash = sha256_hex(&token);
    let expires_at = Utc::now() + Duration::hours(TOKEN_TTL_HOURS);
    let session = db
        .create_session(account_id, &token_hash, expires_at)
        .await?;
    Ok((session, token))
}

// ── helpers ────────────────────────────────────────────────────────────────

fn hash_password(password: &str) -> Result<String, RequestError> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|error| RequestError::Internal(format!("password hashing failed: {error}")))
}

fn verify_password(password: &str, password_hash: &str) -> bool {
    PasswordHash::new(password_hash).ok().is_some_and(|parsed| {
        Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok()
    })
}

fn session_response(account: &Account, session: &StoredSession, token: String) -> Value {
    json!({
        "session_id": &session.id,
        "token": token,
        "expires_at": session.expires_at,
        "account": account_value(account),
    })
}

/// Returns whether `seat` is owned by `account_id` (or, for legacy seats
/// without an account, by `session_id`).
pub(crate) fn seat_owned_by(seat: &Seat, account_id: &str, session_id: &str) -> bool {
    if seat.status != "human" {
        return false;
    }
    match seat.manager_account_id.as_deref() {
        Some(owner) => owner == account_id,
        None => seat.manager_session_id.as_deref() == Some(session_id),
    }
}

fn seat_conflict(world_id: &str, seat: &Seat) -> RequestError {
    RequestError::conflict(
        "seat is already claimed or changed",
        json!({
            "world_id": world_id,
            "club_id": seat.club_id,
            "current_version": seat.version,
            "current_status": seat.status,
            "manager_session_id": seat.manager_session_id,
            "manager_account_id": seat.manager_account_id,
        }),
    )
}

fn seat_conflict_row(world_id: &str, seat: &SeatRow) -> RequestError {
    RequestError::conflict(
        "seat is already claimed or changed",
        json!({
            "world_id": world_id,
            "club_id": seat.club_id,
            "current_version": seat.version,
            "current_status": seat.status,
            "manager_session_id": seat.manager_session_id,
            "manager_account_id": seat.manager_account_id,
        }),
    )
}

fn sha256_hex(value: &str) -> String {
    hex::encode(Sha256::digest(value.as_bytes()))
}

fn random_hex() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

fn account_value(account: &Account) -> Value {
    json!({
        "id": &account.id,
        "display_name": &account.display_name,
    })
}

fn seat_value(seat: &Seat, club: Option<&Club>) -> Value {
    json!({
        "world_id": &seat.world_id,
        "club_id": &seat.club_id,
        "club_name": club.map(|club| club.name.as_str()),
        "club_short_name": club.map(|club| club.short_name.as_str()),
        "status": &seat.status,
        "manager_account_id": seat.manager_account_id,
        "manager_session_id": seat.manager_session_id,
        "claimed_at": seat.claimed_at,
        "version": seat.version,
    })
}

fn invite_value(invite: &Invite) -> Value {
    json!({
        "id": &invite.id,
        "world_id": &invite.world_id,
        "role": &invite.role,
        "max_uses": invite.max_uses,
        "uses": invite.uses,
        "expires_at": invite.expires_at,
        "created_at": invite.created_at,
    })
}

fn lease_value(lease: &gaffer_db::WorldLease) -> Value {
    json!({
        "world_id": &lease.world_id,
        "owner_session_id": &lease.owner_session_id,
        "epoch": lease.epoch,
        "expires_at": lease.expires_at,
    })
}

fn lease_details(lease: &gaffer_db::WorldLease) -> Value {
    json!({
        "world_id": &lease.world_id,
        "owner_session_id": &lease.owner_session_id,
        "epoch": lease.epoch,
        "expires_at": lease.expires_at,
    })
}

fn lease_held(lease: &gaffer_db::WorldLease) -> RequestError {
    RequestError::lease_held(
        "world lease is held by another session",
        lease_details(lease),
    )
}

fn required_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, RequestError> {
    match args.get(key).and_then(Value::as_str) {
        Some(value) if !value.is_empty() => Ok(value),
        _ => Err(RequestError::invalid_args(format!(
            "`{key}` must be a non-empty string"
        ))),
    }
}

fn optional_str<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, RequestError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if !value.is_empty() => Ok(Some(value)),
        Some(_) => Err(RequestError::invalid_args(format!(
            "`{key}` must be a non-empty string when present"
        ))),
    }
}

fn required_i64(args: &Value, key: &str) -> Result<i64, RequestError> {
    match args.get(key).and_then(Value::as_i64) {
        Some(value) => Ok(value),
        None => Err(RequestError::invalid_args(format!(
            "`{key}` must be an integer"
        ))),
    }
}

fn optional_i64(args: &Value, key: &str) -> Result<Option<i64>, RequestError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_i64()
            .map(Some)
            .ok_or_else(|| RequestError::invalid_args(format!("`{key}` must be an integer"))),
    }
}

fn token_arg(args: &Value) -> Result<&str, RequestError> {
    match optional_token(args) {
        Some(token) => Ok(token),
        None => Err(RequestError::unauthorized("a session token is required")),
    }
}

fn optional_token(args: &Value) -> Option<&str> {
    args.get("token")
        .and_then(Value::as_str)
        .filter(|token| !token.trim().is_empty())
}

fn lease_ttl(args: &Value) -> Result<i64, RequestError> {
    let ttl = optional_i64(args, "ttl_seconds")?.unwrap_or(DEFAULT_LEASE_TTL_SECONDS);
    if !(MIN_LEASE_TTL_SECONDS..=MAX_LEASE_TTL_SECONDS).contains(&ttl) {
        return Err(RequestError::invalid_args(format!(
            "`ttl_seconds` must be between {MIN_LEASE_TTL_SECONDS} and {MAX_LEASE_TTL_SECONDS}"
        )));
    }
    Ok(ttl)
}

/// Ensures `session_id` owns an unexpired lease on `world_id`.
pub(crate) async fn ensure_host_lease(
    db: &Database,
    world_id: &str,
    session_id: &str,
) -> Result<(), RequestError> {
    let lease = db
        .load_lease(world_id)
        .await?
        .ok_or_else(|| RequestError::unauthorized("the host lease is required"))?;

    if lease.owner_session_id != session_id {
        return Err(lease_held(&lease));
    }
    if lease.expires_at <= Utc::now() {
        return Err(RequestError::lease_held(
            "world lease expired; acquire a new one",
            lease_details(&lease),
        ));
    }

    Ok(())
}

async fn lease_error(db: &Database, world_id: &str) -> Result<RequestError, RequestError> {
    match db.load_lease(world_id).await? {
        Some(lease) => Ok(lease_held(&lease)),
        None => Ok(RequestError::conflict(
            "world lease is unavailable",
            json!({ "world_id": world_id }),
        )),
    }
}

async fn classify_invite(db: &Database, code_hash: &str) -> Result<RequestError, RequestError> {
    let state = sqlx::query_as::<_, InviteState>(
        "SELECT expires_at, uses, max_uses
         FROM control.invites
         WHERE code_hash = $1",
    )
    .bind(code_hash)
    .fetch_optional(db.pool())
    .await?;

    Ok(match state {
        Some(state) if state.expires_at <= Utc::now() => {
            RequestError::invite_expired("invite has expired")
        }
        Some(state) if state.uses >= state.max_uses => {
            RequestError::invite_exhausted("invite has no uses left")
        }
        Some(_) => {
            RequestError::conflict("invite could not be consumed", json!({ "invite": "busy" }))
        }
        None => RequestError::not_found("invite not found"),
    })
}

async fn load_world(db: &Database, world_id: &str) -> Result<WorldRow, RequestError> {
    sqlx::query_as::<_, WorldRow>("SELECT id, name, status FROM control.worlds WHERE id = $1")
        .bind(world_id)
        .fetch_optional(db.pool())
        .await?
        .ok_or_else(|| RequestError::not_found(format!("world not found: {world_id}")))
}

async fn load_seat(
    db: &Database,
    world_id: &str,
    club_id: &str,
) -> Result<Option<SeatRow>, RequestError> {
    let seat = sqlx::query_as::<_, SeatRow>(
        "SELECT club_id, status, manager_account_id, manager_session_id, version
         FROM world.seats
         WHERE world_id = $1 AND club_id = $2",
    )
    .bind(world_id)
    .bind(club_id)
    .fetch_optional(db.pool())
    .await?;

    Ok(seat)
}

async fn load_account_by_id(
    db: &Database,
    account_id: &str,
) -> Result<Option<Account>, RequestError> {
    let account = sqlx::query_as::<_, Account>(
        "SELECT id, email, display_name, password_hash, created_at
         FROM control.accounts
         WHERE id = $1",
    )
    .bind(account_id)
    .fetch_optional(db.pool())
    .await?;

    Ok(account)
}

// ── row types ──────────────────────────────────────────────────────────────

#[derive(Debug, sqlx::FromRow)]
struct WorldRow {
    id: String,
    name: String,
    status: String,
}

#[derive(Debug, sqlx::FromRow)]
struct SeatRow {
    club_id: String,
    status: String,
    manager_account_id: Option<String>,
    manager_session_id: Option<String>,
    version: i64,
}

#[derive(Debug, sqlx::FromRow)]
struct InviteState {
    expires_at: DateTime<Utc>,
    uses: i32,
    max_uses: i32,
}
