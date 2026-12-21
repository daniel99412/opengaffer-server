//! Multiplayer persistence: accounts, login sessions, invites, seats and
//! world leases.
//!
//! The flow is:
//!
//! 1. `create_account` stores a credential row; `create_session` issues a
//!    hashed token with an expiry.
//! 2. `create_invite` grants a world-scoped role; `consume_invite` atomically
//!    spends one use and rejects exhausted or expired codes.
//! 3. `claim_seat` assigns a club to a session using the seat `version` for
//!    optimistic concurrency; `release_seat` hands it back to the AI.
//! 4. `acquire_lease`/`renew_lease`/`release_lease` coordinate one writer per
//!    world and return a monotonically increasing `epoch` that fences stale
//!    writers out.
//!
//! Queries are runtime (`sqlx::query` / `query_as`) rather than compile-time
//! macros so the crate does not need `SQLX_OFFLINE` data.

use chrono::{DateTime, Duration, Utc};

use crate::{Database, DbError};

/// An account in `control.accounts`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Account {
    /// Account ULID.
    pub id: String,
    /// Login email (stored as given; normalization is the caller's job).
    pub email: String,
    /// Human-readable display name.
    pub display_name: String,
    /// Opaque password hash (never a plaintext password).
    pub password_hash: String,
    /// Creation timestamp.
    pub created_at: DateTime<Utc>,
}

/// A login session in `control.sessions`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Session {
    /// Session ULID.
    pub id: String,
    /// Account the session belongs to.
    pub account_id: String,
    /// Hash of the bearer token (never the token itself).
    pub token_hash: String,
    /// Creation timestamp.
    pub created_at: DateTime<Utc>,
    /// Expiry timestamp.
    pub expires_at: DateTime<Utc>,
    /// Revocation timestamp; `None` while the session is live.
    pub revoked_at: Option<DateTime<Utc>>,
}

/// An invite in `control.invites`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Invite {
    /// Invite ULID.
    pub id: String,
    /// World the invite grants access to.
    pub world_id: String,
    /// Hash of the invite code (never the code itself).
    pub code_hash: String,
    /// Role granted on consumption.
    pub role: String,
    /// Maximum number of consumptions.
    pub max_uses: i32,
    /// Consumptions so far.
    pub uses: i32,
    /// Expiry timestamp.
    pub expires_at: DateTime<Utc>,
    /// Creation timestamp.
    pub created_at: DateTime<Utc>,
}

/// A club seat in `world.seats`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Seat {
    /// Owning world.
    pub world_id: String,
    /// Club the seat represents.
    pub club_id: String,
    /// Account that owns the seat; `None` while AI-controlled or legacy rows.
    pub manager_account_id: Option<String>,
    /// Session that last claimed the seat; retained for compatibility/display.
    pub manager_session_id: Option<String>,
    /// `ai`, `human` or `reserved`.
    pub status: String,
    /// Claim timestamp, if claimed.
    pub claimed_at: Option<DateTime<Utc>>,
    /// Optimistic concurrency version.
    pub version: i64,
}

/// A club owned by an account, joined with its display names.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct OwnedClub {
    /// Owning world.
    pub world_id: String,
    /// Club the seat represents.
    pub club_id: String,
    /// Club display name.
    pub club_name: String,
    /// Club short name.
    pub club_short_name: String,
}

/// A world write lease in `control.world_leases`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct WorldLease {
    /// Leased world.
    pub world_id: String,
    /// Session that currently owns the lease.
    pub owner_session_id: String,
    /// Fencing token, bumped on every acquire/renew.
    pub epoch: i64,
    /// Lease expiry timestamp.
    pub expires_at: DateTime<Utc>,
    /// Last acquire/renew timestamp.
    pub updated_at: DateTime<Utc>,
}

const ACCOUNT_COLUMNS: &str = "id, email, display_name, password_hash, created_at";

const SESSION_COLUMNS: &str = "id, account_id, token_hash, created_at, expires_at, revoked_at";

const INVITE_COLUMNS: &str =
    "id, world_id, code_hash, role, max_uses, uses, expires_at, created_at";

const SEAT_COLUMNS: &str =
    "world_id, club_id, manager_account_id, manager_session_id, status, claimed_at, version";

const LEASE_COLUMNS: &str = "world_id, owner_session_id, epoch, expires_at, updated_at";

impl Database {
    // ── accounts ───────────────────────────────────────────────────────────

    /// Creates an account and returns the stored row.
    pub async fn create_account(
        &self,
        email: &str,
        display_name: &str,
        password_hash: &str,
    ) -> Result<Account, DbError> {
        let id = ulid::Ulid::new().to_string();
        let sql = format!(
            "INSERT INTO control.accounts (id, email, display_name, password_hash)
             VALUES ($1, $2, $3, $4)
             RETURNING {ACCOUNT_COLUMNS}"
        );

        let account = sqlx::query_as::<_, Account>(&sql)
            .bind(&id)
            .bind(email)
            .bind(display_name)
            .bind(password_hash)
            .fetch_one(self.pool())
            .await?;

        Ok(account)
    }

    /// Loads an account by email, if it exists.
    pub async fn load_account_by_email(&self, email: &str) -> Result<Option<Account>, DbError> {
        let sql = format!("SELECT {ACCOUNT_COLUMNS} FROM control.accounts WHERE email = $1");

        let account = sqlx::query_as::<_, Account>(&sql)
            .bind(email)
            .fetch_optional(self.pool())
            .await?;

        Ok(account)
    }

    /// Lists accounts whose display name matches case-insensitively after
    /// trimming, oldest first.
    ///
    /// Multiple rows are possible for legacy databases created before display
    /// names became unique; callers can try each stored password hash.
    pub async fn list_accounts_by_display_name(
        &self,
        display_name: &str,
    ) -> Result<Vec<Account>, DbError> {
        let sql = format!(
            "SELECT {ACCOUNT_COLUMNS} FROM control.accounts
             WHERE lower(btrim(display_name)) = lower(btrim($1))
             ORDER BY created_at, id"
        );

        let accounts = sqlx::query_as::<_, Account>(&sql)
            .bind(display_name)
            .fetch_all(self.pool())
            .await?;

        Ok(accounts)
    }

    // ── sessions ───────────────────────────────────────────────────────────

    /// Creates a login session for an account.
    ///
    /// `token_hash` must be the hash of the bearer token; the token itself never
    /// reaches the database.
    pub async fn create_session(
        &self,
        account_id: &str,
        token_hash: &str,
        expires_at: DateTime<Utc>,
    ) -> Result<Session, DbError> {
        let id = ulid::Ulid::new().to_string();
        let sql = format!(
            "INSERT INTO control.sessions (id, account_id, token_hash, expires_at)
             VALUES ($1, $2, $3, $4)
             RETURNING {SESSION_COLUMNS}"
        );

        let session = sqlx::query_as::<_, Session>(&sql)
            .bind(&id)
            .bind(account_id)
            .bind(token_hash)
            .bind(expires_at)
            .fetch_one(self.pool())
            .await?;

        Ok(session)
    }

    /// Loads a session by token hash.
    ///
    /// The row is returned even when expired or revoked so callers can inspect
    /// `expires_at`/`revoked_at` and make the final authorization decision.
    pub async fn load_session_by_token_hash(
        &self,
        token_hash: &str,
    ) -> Result<Option<Session>, DbError> {
        let sql = format!("SELECT {SESSION_COLUMNS} FROM control.sessions WHERE token_hash = $1");

        let session = sqlx::query_as::<_, Session>(&sql)
            .bind(token_hash)
            .fetch_optional(self.pool())
            .await?;

        Ok(session)
    }

    /// Revokes a live session by stamping `revoked_at`.
    ///
    /// Returns [`DbError::NotFound`] when the session is missing or already
    /// revoked.
    pub async fn revoke_session(&self, session_id: &str) -> Result<Session, DbError> {
        let sql = format!(
            "UPDATE control.sessions
             SET revoked_at = now()
             WHERE id = $1 AND revoked_at IS NULL
             RETURNING {SESSION_COLUMNS}"
        );

        sqlx::query_as::<_, Session>(&sql)
            .bind(session_id)
            .fetch_optional(self.pool())
            .await?
            .ok_or_else(|| DbError::NotFound {
                entity: "live session",
                id: session_id.to_owned(),
            })
    }

    /// Deletes sessions that expired before `now`, returning the row count.
    pub async fn delete_expired_sessions(&self) -> Result<u64, DbError> {
        let result = sqlx::query("DELETE FROM control.sessions WHERE expires_at <= now()")
            .execute(self.pool())
            .await?;

        Ok(result.rows_affected())
    }

    // ── invites ────────────────────────────────────────────────────────────

    /// Creates a world invite.
    pub async fn create_invite(
        &self,
        world_id: &str,
        code_hash: &str,
        role: &str,
        max_uses: i32,
        expires_at: DateTime<Utc>,
    ) -> Result<Invite, DbError> {
        let id = ulid::Ulid::new().to_string();
        let sql = format!(
            "INSERT INTO control.invites (id, world_id, code_hash, role, max_uses, expires_at)
             VALUES ($1, $2, $3, $4, $5, $6)
             RETURNING {INVITE_COLUMNS}"
        );

        let invite = sqlx::query_as::<_, Invite>(&sql)
            .bind(&id)
            .bind(world_id)
            .bind(code_hash)
            .bind(role)
            .bind(max_uses)
            .bind(expires_at)
            .fetch_one(self.pool())
            .await?;

        Ok(invite)
    }

    /// Atomically consumes one use of an invite.
    ///
    /// The `uses < max_uses` and `expires_at > now()` conditions run in the same
    /// UPDATE, so concurrent consumers cannot overspend the invite. Returns
    /// [`DbError::Conflict`] when the code exists but is exhausted or expired,
    /// and [`DbError::NotFound`] when it does not exist.
    pub async fn consume_invite(&self, code_hash: &str) -> Result<Invite, DbError> {
        let sql = format!(
            "UPDATE control.invites
             SET uses = uses + 1
             WHERE code_hash = $1 AND expires_at > now() AND uses < max_uses
             RETURNING {INVITE_COLUMNS}"
        );

        let consumed = sqlx::query_as::<_, Invite>(&sql)
            .bind(code_hash)
            .fetch_optional(self.pool())
            .await?;

        if let Some(invite) = consumed {
            return Ok(invite);
        }

        let existing: Option<String> =
            sqlx::query_scalar("SELECT id FROM control.invites WHERE code_hash = $1")
                .bind(code_hash)
                .fetch_optional(self.pool())
                .await?;

        match existing {
            Some(id) => Err(DbError::Conflict {
                entity: "invite",
                id,
            }),
            None => Err(DbError::NotFound {
                entity: "invite",
                id: code_hash.to_owned(),
            }),
        }
    }

    /// Lists a world's invites, oldest first.
    pub async fn list_invites(&self, world_id: &str) -> Result<Vec<Invite>, DbError> {
        let sql = format!(
            "SELECT {INVITE_COLUMNS} FROM control.invites
             WHERE world_id = $1
             ORDER BY created_at, id"
        );

        let invites = sqlx::query_as::<_, Invite>(&sql)
            .bind(world_id)
            .fetch_all(self.pool())
            .await?;

        Ok(invites)
    }

    // ── seats ──────────────────────────────────────────────────────────────

    /// Lists a world's seats, ordered by club.
    pub async fn list_seats(&self, world_id: &str) -> Result<Vec<Seat>, DbError> {
        let sql = format!(
            "SELECT {SEAT_COLUMNS} FROM world.seats
             WHERE world_id = $1
             ORDER BY club_id"
        );

        let seats = sqlx::query_as::<_, Seat>(&sql)
            .bind(world_id)
            .fetch_all(self.pool())
            .await?;

        Ok(seats)
    }

    /// Creates an `ai` seat for every club of a world that does not have one.
    ///
    /// Idempotent: existing seats are left untouched (`ON CONFLICT DO NOTHING`),
    /// so calling this when a world is (re)seeded never resets a claim. Returns
    /// the number of seats actually inserted.
    pub async fn ensure_seats_for_world(&self, world_id: &str) -> Result<u64, DbError> {
        let result = sqlx::query(
            "INSERT INTO world.seats (world_id, club_id, status, version)
             SELECT world_id, id, 'ai', 1
             FROM world.clubs
             WHERE world_id = $1
             ON CONFLICT (world_id, club_id) DO NOTHING",
        )
        .bind(world_id)
        .execute(self.pool())
        .await?;

        Ok(result.rows_affected())
    }

    /// Lists the clubs an account owns (`status = 'human'` seats), ordered by
    /// world and club id.
    pub async fn list_clubs_owned_by_account(
        &self,
        account_id: &str,
    ) -> Result<Vec<OwnedClub>, DbError> {
        let clubs = sqlx::query_as::<_, OwnedClub>(
            "SELECT s.world_id, s.club_id, c.name AS club_name, c.short_name AS club_short_name
             FROM world.seats s
             JOIN world.clubs c ON c.world_id = s.world_id AND c.id = s.club_id
             WHERE s.status = 'human' AND s.manager_account_id = $1
             ORDER BY s.world_id, s.club_id",
        )
        .bind(account_id)
        .fetch_all(self.pool())
        .await?;

        Ok(clubs)
    }

    /// Claims a seat for an account/session using optimistic concurrency.
    ///
    /// Stores the owning account in `manager_account_id` and the claiming
    /// session in `manager_session_id`. The UPDATE only matches when
    /// `expected_version` still equals the stored `version` and the seat is not
    /// already human-controlled. A successful claim bumps `version`. Returns
    /// [`DbError::Conflict`] on a stale version or an already-claimed seat, and
    /// [`DbError::NotFound`] when the seat does not exist.
    pub async fn claim_seat(
        &self,
        world_id: &str,
        club_id: &str,
        manager_account_id: &str,
        manager_session_id: &str,
        expected_version: i64,
    ) -> Result<Seat, DbError> {
        let sql = format!(
            "UPDATE world.seats
             SET manager_account_id = $3,
                 manager_session_id = $4,
                 status = 'human',
                 claimed_at = now(),
                 version = version + 1
             WHERE world_id = $1
               AND club_id = $2
               AND version = $5
               AND status <> 'human'
             RETURNING {SEAT_COLUMNS}"
        );

        let claimed = sqlx::query_as::<_, Seat>(&sql)
            .bind(world_id)
            .bind(club_id)
            .bind(manager_account_id)
            .bind(manager_session_id)
            .bind(expected_version)
            .fetch_optional(self.pool())
            .await?;

        if let Some(seat) = claimed {
            return Ok(seat);
        }

        let existing: Option<String> = sqlx::query_scalar(
            "SELECT club_id FROM world.seats WHERE world_id = $1 AND club_id = $2",
        )
        .bind(world_id)
        .bind(club_id)
        .fetch_optional(self.pool())
        .await?;

        match existing {
            Some(id) => Err(DbError::Conflict { entity: "seat", id }),
            None => Err(DbError::NotFound {
                entity: "seat",
                id: format!("{world_id}/{club_id}"),
            }),
        }
    }

    /// Releases a seat back to the AI and bumps its version.
    ///
    /// Returns [`DbError::NotFound`] when the seat does not exist.
    pub async fn release_seat(&self, world_id: &str, club_id: &str) -> Result<Seat, DbError> {
        let sql = format!(
            "UPDATE world.seats
             SET manager_account_id = NULL,
                 manager_session_id = NULL,
                 status = 'ai',
                 claimed_at = NULL,
                 version = version + 1
             WHERE world_id = $1 AND club_id = $2
             RETURNING {SEAT_COLUMNS}"
        );

        sqlx::query_as::<_, Seat>(&sql)
            .bind(world_id)
            .bind(club_id)
            .fetch_optional(self.pool())
            .await?
            .ok_or_else(|| DbError::NotFound {
                entity: "seat",
                id: format!("{world_id}/{club_id}"),
            })
    }

    // ── world leases ───────────────────────────────────────────────────────

    /// Acquires (or steals an expired) world lease and returns it with the new
    /// epoch.
    ///
    /// An unexpired lease owned by another session yields
    /// [`DbError::Conflict`]. The same session re-acquiring keeps ownership and
    /// bumps `epoch`.
    pub async fn acquire_lease(
        &self,
        world_id: &str,
        session_id: &str,
        ttl: Duration,
    ) -> Result<WorldLease, DbError> {
        let expires_at = Utc::now() + ttl;
        let sql = format!(
            "INSERT INTO control.world_leases
             (world_id, owner_session_id, epoch, expires_at, updated_at)
             VALUES ($1, $2, 1, $3, now())
             ON CONFLICT (world_id) DO UPDATE
             SET owner_session_id = EXCLUDED.owner_session_id,
                 epoch = control.world_leases.epoch + 1,
                 expires_at = EXCLUDED.expires_at,
                 updated_at = now()
             WHERE control.world_leases.owner_session_id = EXCLUDED.owner_session_id
                OR control.world_leases.expires_at <= now()
             RETURNING {LEASE_COLUMNS}"
        );

        let lease = sqlx::query_as::<_, WorldLease>(&sql)
            .bind(world_id)
            .bind(session_id)
            .bind(expires_at)
            .fetch_optional(self.pool())
            .await?;

        lease.ok_or_else(|| DbError::Conflict {
            entity: "world lease",
            id: world_id.to_owned(),
        })
    }

    /// Extends a lease still owned by `session_id`, bumping the epoch.
    ///
    /// Expired leases cannot be renewed; callers must acquire a fresh one.
    pub async fn renew_lease(
        &self,
        world_id: &str,
        session_id: &str,
        ttl: Duration,
    ) -> Result<WorldLease, DbError> {
        let expires_at = Utc::now() + ttl;
        let sql = format!(
            "UPDATE control.world_leases
             SET epoch = epoch + 1, expires_at = $3, updated_at = now()
             WHERE world_id = $1 AND owner_session_id = $2 AND expires_at > now()
             RETURNING {LEASE_COLUMNS}"
        );

        let lease = sqlx::query_as::<_, WorldLease>(&sql)
            .bind(world_id)
            .bind(session_id)
            .bind(expires_at)
            .fetch_optional(self.pool())
            .await?;

        lease.ok_or_else(|| DbError::Conflict {
            entity: "world lease",
            id: world_id.to_owned(),
        })
    }

    /// Releases a lease owned by `session_id`.
    ///
    /// A stale or wrong owner gets [`DbError::Conflict`]; a missing lease gets
    /// [`DbError::NotFound`].
    pub async fn release_lease(&self, world_id: &str, session_id: &str) -> Result<(), DbError> {
        let result = sqlx::query(
            "DELETE FROM control.world_leases WHERE world_id = $1 AND owner_session_id = $2",
        )
        .bind(world_id)
        .bind(session_id)
        .execute(self.pool())
        .await?;

        if result.rows_affected() == 1 {
            return Ok(());
        }

        let exists: Option<String> =
            sqlx::query_scalar("SELECT world_id FROM control.world_leases WHERE world_id = $1")
                .bind(world_id)
                .fetch_optional(self.pool())
                .await?;

        match exists {
            Some(id) => Err(DbError::Conflict {
                entity: "world lease",
                id,
            }),
            None => Err(DbError::NotFound {
                entity: "world lease",
                id: world_id.to_owned(),
            }),
        }
    }

    /// Deletes leases that expired before `now`, returning the row count.
    pub async fn delete_expired_leases(&self) -> Result<u64, DbError> {
        let result = sqlx::query("DELETE FROM control.world_leases WHERE expires_at <= now()")
            .execute(self.pool())
            .await?;

        Ok(result.rows_affected())
    }

    /// Loads the current lease for a world, if any.
    pub async fn load_lease(&self, world_id: &str) -> Result<Option<WorldLease>, DbError> {
        let sql = format!("SELECT {LEASE_COLUMNS} FROM control.world_leases WHERE world_id = $1");

        let lease = sqlx::query_as::<_, WorldLease>(&sql)
            .bind(world_id)
            .fetch_optional(self.pool())
            .await?;

        Ok(lease)
    }
}

/// Rejects ids that are not 26-character ULIDs when constructing test fixtures.
///
/// Kept private to the tests below so the migration `CHAR(26)` contract is
/// exercised with realistic identifiers.
#[cfg(test)]
fn assert_ulid_shaped(ids: &[&str]) {
    let mut seen = std::collections::HashSet::new();
    for id in ids {
        assert_eq!(id.len(), 26, "id {id} is not 26 chars");
        assert!(
            id.chars().all(|c| c.is_ascii_alphanumeric()),
            "id {id} is not alphanumeric"
        );
        assert!(seen.insert(*id), "duplicate fixture id {id}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::PgPool;

    const WORLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
    const WORLD_B: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AC";
    const CLUB_A: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0C1";
    const CLUB_B: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0C2";
    const MISSING_CLUB: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0C3";
    const ACCOUNT: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0A1";
    const SESSION_A: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0S1";
    const SESSION_B: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0S2";

    fn future(hours: i64) -> DateTime<Utc> {
        Utc::now() + Duration::hours(hours)
    }

    async fn seed_world(pool: &PgPool, world: &str) {
        sqlx::query(
            "INSERT INTO control.worlds (id, name, status) VALUES ($1, 'Liga MX', 'lobby')",
        )
        .bind(world)
        .execute(pool)
        .await
        .unwrap();
    }

    async fn seed_club(pool: &PgPool, world: &str, club: &str, name: &str) {
        sqlx::query(
            "INSERT INTO world.clubs
             (world_id, id, name, short_name, budget_cents, wage_budget_cents, reputation)
             VALUES ($1, $2, $3, $4, 0, 0, 0)",
        )
        .bind(world)
        .bind(club)
        .bind(name)
        .bind(&name[..3])
        .execute(pool)
        .await
        .unwrap();
    }

    /// Inserts a seat directly: seats are normally created when a world is
    /// seeded, and no repository method creates one.
    async fn seed_seat(pool: &PgPool, world: &str, club: &str) {
        sqlx::query("INSERT INTO world.seats (world_id, club_id, status) VALUES ($1, $2, 'ai')")
            .bind(world)
            .bind(club)
            .execute(pool)
            .await
            .unwrap();
    }

    async fn account_with_session(db: &Database, email: &str, token: &str) -> (Account, Session) {
        let account = db
            .create_account(email, "Memo", "argon2-hash")
            .await
            .unwrap();
        let session = db
            .create_session(&account.id, token, future(24))
            .await
            .unwrap();
        (account, session)
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn account_and_session_create_load_and_revoke(pool: PgPool) {
        assert_ulid_shaped(&[ACCOUNT, SESSION_A, SESSION_B]);
        let db = Database::from_pool(pool);

        let account = db
            .create_account("memo@example.com", "Memo", "argon2-hash")
            .await
            .unwrap();
        assert_eq!(account.id.len(), 26);
        assert_eq!(account.email, "memo@example.com");
        assert_eq!(account.display_name, "Memo");
        assert_eq!(account.password_hash, "argon2-hash");

        let loaded = db
            .load_account_by_email("memo@example.com")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(loaded.id, account.id);
        assert!(
            db.load_account_by_email("nobody@example.com")
                .await
                .unwrap()
                .is_none()
        );

        let session = db
            .create_session(&account.id, "token-hash-a", future(24))
            .await
            .unwrap();
        assert_eq!(session.account_id, account.id);
        assert_eq!(session.token_hash, "token-hash-a");
        assert!(session.revoked_at.is_none());
        assert!(session.expires_at > session.created_at);

        let loaded = db
            .load_session_by_token_hash("token-hash-a")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(loaded.id, session.id);
        assert!(
            db.load_session_by_token_hash("missing")
                .await
                .unwrap()
                .is_none()
        );

        let revoked = db.revoke_session(&session.id).await.unwrap();
        assert!(revoked.revoked_at.is_some());
        assert!(db.revoke_session(&session.id).await.is_err());
        assert!(db.revoke_session(SESSION_B).await.is_err());

        // Cleanup removes expired sessions but keeps the live one.
        let expired = db
            .create_session(&account.id, "token-hash-b", future(1))
            .await
            .unwrap();
        sqlx::query(
            "UPDATE control.sessions
             SET created_at = now() - interval '2 hours',
                 expires_at = now() - interval '1 hour'
             WHERE id = $1",
        )
        .bind(&expired.id)
        .execute(db.pool())
        .await
        .unwrap();

        let purged = db.delete_expired_sessions().await.unwrap();
        assert_eq!(purged, 1);
        assert!(
            db.load_session_by_token_hash("token-hash-a")
                .await
                .unwrap()
                .is_some()
        );
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn accounts_can_be_listed_by_display_name_case_insensitively(pool: PgPool) {
        let db = Database::from_pool(pool);

        let first = db
            .create_account("memo1@example.com", "Memo", "hash-1")
            .await
            .unwrap();
        let legacy = db
            .create_account("memo2@example.com", " memo ", "hash-2")
            .await
            .unwrap();
        db.create_account("otro@example.com", "Otro", "hash-3")
            .await
            .unwrap();

        let matches = db.list_accounts_by_display_name("  MEMO ").await.unwrap();
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0].id, first.id);
        assert_eq!(matches[0].password_hash, "hash-1");
        assert_eq!(matches[1].id, legacy.id);
        assert_eq!(matches[1].password_hash, "hash-2");

        assert!(
            db.list_accounts_by_display_name("Nadie")
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn account_email_and_session_token_hash_are_unique(pool: PgPool) {
        let db = Database::from_pool(pool);

        let account = db
            .create_account("memo@example.com", "Memo", "hash-1")
            .await
            .unwrap();
        assert!(
            db.create_account("memo@example.com", "Otro", "hash-2")
                .await
                .is_err()
        );

        db.create_session(&account.id, "same-token", future(1))
            .await
            .unwrap();
        assert!(
            db.create_session(&account.id, "same-token", future(2))
                .await
                .is_err()
        );

        // Unknown account violates the FK.
        assert!(
            db.create_session(ACCOUNT, "orphan-token", future(1))
                .await
                .is_err()
        );
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn invite_consumes_once_then_rejects_exhausted_and_expired(pool: PgPool) {
        assert_ulid_shaped(&[WORLD, CLUB_A, CLUB_B]);
        let db = Database::from_pool(pool);
        seed_world(db.pool(), WORLD).await;

        let invite = db
            .create_invite(WORLD, "code-hash-1", "manager", 1, future(24))
            .await
            .unwrap();
        assert_eq!(invite.uses, 0);
        assert_eq!(invite.max_uses, 1);

        let consumed = db.consume_invite("code-hash-1").await.unwrap();
        assert_eq!(consumed.id, invite.id);
        assert_eq!(consumed.uses, 1);

        let exhausted = db.consume_invite("code-hash-1").await.unwrap_err();
        assert!(matches!(
            exhausted,
            DbError::Conflict {
                entity: "invite",
                ..
            }
        ));

        assert!(matches!(
            db.consume_invite("unknown-code").await.unwrap_err(),
            DbError::NotFound { .. }
        ));

        // A second invite that expires in the future is burned by moving both
        // timestamps into the past.
        let expiring = db
            .create_invite(WORLD, "code-hash-2", "spectator", 5, future(2))
            .await
            .unwrap();
        sqlx::query(
            "UPDATE control.invites
             SET created_at = now() - interval '2 hours',
                 expires_at = now() - interval '1 hour'
             WHERE id = $1",
        )
        .bind(&expiring.id)
        .execute(db.pool())
        .await
        .unwrap();

        assert!(matches!(
            db.consume_invite("code-hash-2").await.unwrap_err(),
            DbError::Conflict { .. }
        ));

        let invites = db.list_invites(WORLD).await.unwrap();
        assert_eq!(invites.len(), 2);
        assert!(db.list_invites(WORLD_B).await.unwrap().is_empty());

        // Unknown world violates the FK and duplicate codes the UNIQUE.
        assert!(
            db.create_invite(WORLD_B, "code-hash-3", "manager", 1, future(1))
                .await
                .is_err()
        );
        assert!(
            db.create_invite(WORLD, "code-hash-1", "manager", 1, future(1))
                .await
                .is_err()
        );
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn seat_claim_optimistic_conflict_and_release(pool: PgPool) {
        let db = Database::from_pool(pool);
        seed_world(db.pool(), WORLD).await;
        seed_club(db.pool(), WORLD, CLUB_A, "Aguilas").await;
        seed_club(db.pool(), WORLD, CLUB_B, "Zorros").await;
        seed_seat(db.pool(), WORLD, CLUB_A).await;
        seed_seat(db.pool(), WORLD, CLUB_B).await;

        let (account, session) = account_with_session(&db, "memo@example.com", "token-a").await;

        assert_eq!(db.list_seats(WORLD).await.unwrap().len(), 2);

        let claimed = db
            .claim_seat(WORLD, CLUB_A, &account.id, &session.id, 1)
            .await
            .unwrap();
        assert_eq!(claimed.status, "human");
        assert_eq!(
            claimed.manager_account_id.as_deref(),
            Some(account.id.as_str())
        );
        assert_eq!(
            claimed.manager_session_id.as_deref(),
            Some(session.id.as_str())
        );
        assert_eq!(claimed.version, 2);
        assert!(claimed.claimed_at.is_some());

        // Replaying the same expected version is a stale write.
        let conflict = db
            .claim_seat(WORLD, CLUB_A, &account.id, &session.id, 1)
            .await;
        assert!(matches!(conflict.unwrap_err(), DbError::Conflict { .. }));

        // A different account/session cannot steal an already human seat even
        // with the current version.
        let (other_account, other_session) =
            account_with_session(&db, "otro@example.com", "token-b").await;
        let stolen = db
            .claim_seat(WORLD, CLUB_A, &other_account.id, &other_session.id, 2)
            .await;
        assert!(matches!(stolen.unwrap_err(), DbError::Conflict { .. }));

        // Unknown seat is a NotFound, not a conflict.
        assert!(matches!(
            db.claim_seat(WORLD, MISSING_CLUB, &account.id, &session.id, 1)
                .await
                .unwrap_err(),
            DbError::NotFound { .. }
        ));

        let owned = db.list_clubs_owned_by_account(&account.id).await.unwrap();
        assert_eq!(owned.len(), 1);
        assert_eq!(owned[0].world_id, WORLD);
        assert_eq!(owned[0].club_id, CLUB_A);
        assert_eq!(owned[0].club_name, "Aguilas");
        assert_eq!(owned[0].club_short_name, "Agu");
        assert!(
            db.list_clubs_owned_by_account(&other_account.id)
                .await
                .unwrap()
                .is_empty()
        );

        let released = db.release_seat(WORLD, CLUB_A).await.unwrap();
        assert_eq!(released.status, "ai");
        assert!(released.manager_account_id.is_none());
        assert!(released.manager_session_id.is_none());
        assert!(released.claimed_at.is_none());
        assert_eq!(released.version, 3);
        assert!(
            db.list_clubs_owned_by_account(&account.id)
                .await
                .unwrap()
                .is_empty()
        );

        // The released seat can be claimed again with its new version.
        let reclaimed = db
            .claim_seat(WORLD, CLUB_A, &other_account.id, &other_session.id, 3)
            .await
            .unwrap();
        assert_eq!(reclaimed.version, 4);
        assert_eq!(
            reclaimed.manager_account_id.as_deref(),
            Some(other_account.id.as_str())
        );
        assert_eq!(
            reclaimed.manager_session_id.as_deref(),
            Some(other_session.id.as_str())
        );

        assert!(db.release_seat(WORLD, SESSION_A).await.is_err());
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn ensure_seats_for_world_creates_ai_seats_idempotently(pool: PgPool) {
        let db = Database::from_pool(pool);
        seed_world(db.pool(), WORLD).await;
        seed_club(db.pool(), WORLD, CLUB_A, "Aguilas").await;
        seed_club(db.pool(), WORLD, CLUB_B, "Zorros").await;

        let inserted = db.ensure_seats_for_world(WORLD).await.unwrap();
        assert_eq!(inserted, 2);

        let seats = db.list_seats(WORLD).await.unwrap();
        assert_eq!(seats.len(), 2);
        assert!(seats.iter().all(|seat| {
            seat.status == "ai"
                && seat.version == 1
                && seat.manager_account_id.is_none()
                && seat.manager_session_id.is_none()
        }));

        // A freshly seeded seat can be claimed at version 1.
        let (account, session) = account_with_session(&db, "memo@example.com", "token-a").await;
        let claimed = db
            .claim_seat(WORLD, CLUB_A, &account.id, &session.id, 1)
            .await
            .unwrap();
        assert_eq!(claimed.status, "human");
        assert_eq!(
            claimed.manager_account_id.as_deref(),
            Some(account.id.as_str())
        );

        // Re-seeding is idempotent and never resets the claim.
        assert_eq!(db.ensure_seats_for_world(WORLD).await.unwrap(), 0);
        let seats = db.list_seats(WORLD).await.unwrap();
        assert_eq!(seats.len(), 2);
        let still_claimed = seats.iter().find(|seat| seat.club_id == CLUB_A).unwrap();
        assert_eq!(still_claimed.status, "human");
        assert_eq!(still_claimed.version, 2);

        // A world with no clubs gets no seats.
        assert_eq!(db.ensure_seats_for_world(WORLD_B).await.unwrap(), 0);
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn seat_and_lease_foreign_keys_are_enforced(pool: PgPool) {
        let db = Database::from_pool(pool);
        seed_world(db.pool(), WORLD).await;
        seed_club(db.pool(), WORLD, CLUB_A, "Aguilas").await;
        let (account, session) = account_with_session(&db, "memo@example.com", "token-a").await;

        // A seat must reference a club of the same world.
        assert!(
            sqlx::query(
                "INSERT INTO world.seats (world_id, club_id, status) VALUES ($1, $2, 'ai')",
            )
            .bind(WORLD)
            .bind(CLUB_B)
            .execute(db.pool())
            .await
            .is_err()
        );

        seed_club(db.pool(), WORLD, CLUB_B, "Zorros").await;
        seed_seat(db.pool(), WORLD, CLUB_A).await;

        // Claiming with an unknown account or session violates the FK.
        assert!(
            db.claim_seat(WORLD, CLUB_A, SESSION_A, &session.id, 1)
                .await
                .is_err()
        );
        assert!(
            db.claim_seat(WORLD, CLUB_A, &account.id, SESSION_A, 1)
                .await
                .is_err()
        );

        // Lease requires a known world and session.
        assert!(
            db.acquire_lease(WORLD_B, &session.id, Duration::hours(1))
                .await
                .is_err()
        );
        assert!(
            db.acquire_lease(WORLD, SESSION_B, Duration::hours(1))
                .await
                .is_err()
        );
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn lease_acquire_renew_release_and_stale_owner_rejection(pool: PgPool) {
        let db = Database::from_pool(pool);
        seed_world(db.pool(), WORLD).await;
        let (_, owner) = account_with_session(&db, "memo@example.com", "token-a").await;
        let (_, rival) = account_with_session(&db, "otro@example.com", "token-b").await;

        let first = db
            .acquire_lease(WORLD, &owner.id, Duration::minutes(30))
            .await
            .unwrap();
        assert_eq!(first.owner_session_id, owner.id);
        assert_eq!(first.epoch, 1);

        // A different session cannot take an unexpired lease.
        assert!(matches!(
            db.acquire_lease(WORLD, &rival.id, Duration::minutes(30))
                .await
                .unwrap_err(),
            DbError::Conflict { .. }
        ));

        // Renew bumps the epoch and rejects the rival.
        let renewed = db
            .renew_lease(WORLD, &owner.id, Duration::minutes(45))
            .await
            .unwrap();
        assert_eq!(renewed.epoch, 2);
        assert!(renewed.expires_at > first.expires_at);

        assert!(matches!(
            db.renew_lease(WORLD, &rival.id, Duration::minutes(45))
                .await
                .unwrap_err(),
            DbError::Conflict { .. }
        ));

        // Release is owner-only.
        assert!(matches!(
            db.release_lease(WORLD, &rival.id).await.unwrap_err(),
            DbError::Conflict { .. }
        ));
        db.release_lease(WORLD, &owner.id).await.unwrap();
        assert!(db.load_lease(WORLD).await.unwrap().is_none());

        // Once released, the rival can acquire it with a fresh epoch sequence.
        let taken = db
            .acquire_lease(WORLD, &rival.id, Duration::minutes(10))
            .await
            .unwrap();
        assert_eq!(taken.epoch, 1);
        assert_eq!(taken.owner_session_id, rival.id);

        // An expired lease can be stolen and is purged by cleanup.
        sqlx::query(
            "UPDATE control.world_leases
             SET updated_at = now() - interval '2 hours',
                 expires_at = now() - interval '1 hour'
             WHERE world_id = $1",
        )
        .bind(WORLD)
        .execute(db.pool())
        .await
        .unwrap();

        assert!(matches!(
            db.renew_lease(WORLD, &rival.id, Duration::minutes(10))
                .await
                .unwrap_err(),
            DbError::Conflict { .. }
        ));

        let stolen = db
            .acquire_lease(WORLD, &owner.id, Duration::minutes(10))
            .await
            .unwrap();
        assert_eq!(stolen.owner_session_id, owner.id);
        assert_eq!(stolen.epoch, 2);

        sqlx::query(
            "UPDATE control.world_leases
             SET updated_at = now() - interval '2 hours',
                 expires_at = now() - interval '1 hour'
             WHERE world_id = $1",
        )
        .bind(WORLD)
        .execute(db.pool())
        .await
        .unwrap();

        assert_eq!(db.delete_expired_leases().await.unwrap(), 1);
        assert!(db.load_lease(WORLD).await.unwrap().is_none());
        assert!(matches!(
            db.release_lease(WORLD, &owner.id).await.unwrap_err(),
            DbError::NotFound { .. }
        ));
    }
}
