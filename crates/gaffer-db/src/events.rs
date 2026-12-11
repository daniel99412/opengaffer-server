//! Durable world event log.
//!
//! Every successful world mutation appends one row to `world.events`. The rows
//! form a per-world hash chain: `prev_hash` is the previous row's `hash` (or
//! [`GENESIS_HASH`] for the first event) and `hash` is a SHA-256 over the chain
//! link, the event name, the sequence number and the stored payload. A client
//! can therefore replay `world.events` and prove that nothing was rewritten.
//!
//! The append also publishes the event with `pg_notify` on [`EVENT_CHANNEL`]
//! inside the same transaction, so the notification is delivered only if the
//! row commits.

use std::fmt::Write as _;

use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use ulid::Ulid;

use crate::{Database, DbError};

/// PostgreSQL notification channel that carries appended events.
pub const EVENT_CHANNEL: &str = "opengaffer_events";

/// Maximum number of events returned by [`Database::list_events`].
pub const EVENTS_READ_LIMIT: i64 = 200;

/// Largest notification body kept under PostgreSQL's 8000-byte NOTIFY limit.
const NOTIFY_MAX_BYTES: usize = 7900;

/// `prev_hash` of the first event in a world's chain.
pub const GENESIS_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// A row from `world.events`, with the payload split back into name and data.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct WorldEvent {
    /// Owning world.
    pub world_id: String,
    /// Monotonic, per-world sequence number (starts at 1).
    pub seq: i64,
    /// Deterministic event ULID derived from world, sequence, name and payload.
    pub event_id: String,
    /// Namespaced event name, e.g. `round.played`.
    pub name: String,
    /// Event payload body.
    pub data: Value,
    /// Commit timestamp.
    pub created_at: DateTime<Utc>,
}

/// Derives the deterministic ULID of an event.
///
/// The timestamp and random halves both come from a SHA-256 of
/// `(world_id, seq, name, payload)`, so replaying the same event yields the
/// same id while different payloads never collide.
pub fn event_id(world_id: &str, seq: i64, name: &str, payload: &Value) -> String {
    let key = format!("{world_id}|{seq}|{name}|{}", canonical_json(payload));
    let digest = Sha256::digest(key.as_bytes());

    let mut timestamp = [0u8; 8];
    timestamp.copy_from_slice(&digest[..8]);
    let timestamp_ms = u64::from_be_bytes(timestamp) & 0x0000_ffff_ffff_ffff;

    let mut random = [0u8; 16];
    random.copy_from_slice(&digest[8..24]);

    Ulid::from_parts(timestamp_ms, u128::from_be_bytes(random)).to_string()
}

/// Computes the chain hash of one event.
///
/// The material is `prev_hash`, the event `name`, the `seq` and the canonical
/// JSON payload, newline separated, so both the chain link and the event content
/// are covered.
pub fn event_hash(prev_hash: &str, name: &str, seq: i64, payload: &Value) -> String {
    let material = format!("{prev_hash}\n{name}\n{seq}\n{}", canonical_json(payload));
    to_hex(&Sha256::digest(material.as_bytes()))
}

impl Database {
    /// Appends one event to a world's chain inside a transaction.
    ///
    /// The world row is locked first so concurrent appends serialize and every
    /// world gets a gap-free sequence. The event is published with
    /// `pg_notify('opengaffer_events', ...)` in the same transaction, so the
    /// notification is delivered on commit and nowhere else.
    pub async fn append_event(
        &self,
        world_id: &str,
        name: &str,
        data: Value,
    ) -> Result<WorldEvent, DbError> {
        let mut tx = self.pool().begin().await?;

        let locked: Option<String> =
            sqlx::query_scalar("SELECT id FROM control.worlds WHERE id = $1 FOR UPDATE")
                .bind(world_id)
                .fetch_optional(&mut *tx)
                .await?;

        if locked.is_none() {
            return Err(DbError::NotFound {
                entity: "world",
                id: world_id.to_owned(),
            });
        }

        let previous: Option<(i64, String)> = sqlx::query_as(
            "SELECT seq, hash FROM world.events
             WHERE world_id = $1
             ORDER BY seq DESC
             LIMIT 1",
        )
        .bind(world_id)
        .fetch_optional(&mut *tx)
        .await?;

        let (seq, prev_hash) = match previous {
            Some((last_seq, last_hash)) => (last_seq + 1, last_hash),
            None => (1, GENESIS_HASH.to_owned()),
        };

        let payload = json!({ "name": name, "data": data });
        let hash = event_hash(&prev_hash, name, seq, &payload);
        let event_id = event_id(world_id, seq, name, &payload);

        let created_at: DateTime<Utc> = sqlx::query_scalar(
            "INSERT INTO world.events
             (world_id, seq, event_id, payload, prev_hash, hash)
             VALUES ($1, $2, $3, $4::jsonb, $5, $6)
             RETURNING created_at",
        )
        .bind(world_id)
        .bind(seq)
        .bind(&event_id)
        .bind(&payload)
        .bind(&prev_hash)
        .bind(&hash)
        .fetch_one(&mut *tx)
        .await?;

        let notification = json!({
            "world_id": world_id,
            "seq": seq,
            "event_id": &event_id,
            "name": name,
            "data": &data,
            "created_at": created_at.to_rfc3339(),
        });

        // PostgreSQL refuses NOTIFY payloads of 8000 bytes or more. The row keeps
        // the full event either way; an oversized notification degrades to a
        // marker so the append never rolls back for a delivery detail. Clients
        // then fetch the full payload with `world.events`.
        let mut notification_text = notification.to_string();
        if notification_text.len() > NOTIFY_MAX_BYTES {
            notification_text = json!({
                "world_id": world_id,
                "seq": seq,
                "event_id": &event_id,
                "name": name,
                "data": { "truncated": true },
                "created_at": created_at.to_rfc3339(),
            })
            .to_string();
        }

        sqlx::query("SELECT pg_notify($1, $2)")
            .bind(EVENT_CHANNEL)
            .bind(notification_text)
            .execute(&mut *tx)
            .await?;

        tx.commit().await?;

        Ok(WorldEvent {
            world_id: world_id.to_owned(),
            seq,
            event_id,
            name: name.to_owned(),
            data,
            created_at,
        })
    }

    /// Lists a world's events with `seq > after_seq`, oldest first.
    ///
    /// At most [`EVENTS_READ_LIMIT`] rows are returned; callers page by passing
    /// the last returned `seq` as the next `after_seq`.
    pub async fn list_events(
        &self,
        world_id: &str,
        after_seq: i64,
    ) -> Result<Vec<WorldEvent>, DbError> {
        let events = sqlx::query_as::<_, WorldEvent>(
            "SELECT world_id, seq, event_id,
                    payload ->> 'name' AS name,
                    payload -> 'data' AS data,
                    created_at
             FROM world.events
             WHERE world_id = $1 AND seq > $2
             ORDER BY seq
             LIMIT $3",
        )
        .bind(world_id)
        .bind(after_seq)
        .bind(EVENTS_READ_LIMIT)
        .fetch_all(self.pool())
        .await?;

        Ok(events)
    }

    /// Returns the highest event sequence of a world, or `0` when it has none.
    pub async fn latest_event_seq(&self, world_id: &str) -> Result<i64, DbError> {
        let seq: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(seq), 0) FROM world.events WHERE world_id = $1",
        )
        .bind(world_id)
        .fetch_one(self.pool())
        .await?;

        Ok(seq)
    }
}

fn canonical_json(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".to_owned())
}

fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::PgPool;

    const WORLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
    const UNKNOWN: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0ZZ";

    fn database(pool: &PgPool) -> Database {
        Database::from_pool(pool.clone())
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn append_event_builds_a_valid_hash_chain(pool: PgPool) {
        let db = database(&pool);
        db.create_world_if_missing(WORLD, "Liga MX").await.unwrap();

        let first = db
            .append_event(WORLD, "world.created", json!({ "name": "Liga MX" }))
            .await
            .unwrap();
        let second = db
            .append_event(WORLD, "club.claimed", json!({ "club_id": "C1" }))
            .await
            .unwrap();
        let third = db
            .append_event(WORLD, "round.played", json!({ "round": 1 }))
            .await
            .unwrap();

        assert_eq!((first.seq, second.seq, third.seq), (1, 2, 3));

        // Recompute every link from the stored row shape, following the chain.
        let mut prev_hash = GENESIS_HASH.to_owned();
        for event in [&first, &second, &third] {
            let payload = json!({ "name": &event.name, "data": &event.data });
            let expected = event_hash(&prev_hash, &event.name, event.seq, &payload);
            let stored: (String, String) = sqlx::query_as(
                "SELECT prev_hash, hash FROM world.events
                 WHERE world_id = $1 AND seq = $2",
            )
            .bind(WORLD)
            .bind(event.seq)
            .fetch_one(&pool)
            .await
            .unwrap();

            assert_eq!(stored.0, prev_hash, "prev_hash at seq {}", event.seq);
            assert_eq!(stored.1, expected, "hash at seq {}", event.seq);
            assert_eq!(
                event.event_id,
                event_id(WORLD, event.seq, &event.name, &payload)
            );
            prev_hash = expected;
        }
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn list_events_honours_after_seq_and_the_read_limit(pool: PgPool) {
        let db = database(&pool);
        db.create_world_if_missing(WORLD, "Liga MX").await.unwrap();

        for n in 1..=205 {
            db.append_event(WORLD, "round.played", json!({ "round": n }))
                .await
                .unwrap();
        }

        let page = db.list_events(WORLD, 0).await.unwrap();
        assert_eq!(page.len(), EVENTS_READ_LIMIT as usize);
        assert_eq!(page.first().unwrap().seq, 1);
        assert_eq!(page.last().unwrap().seq, EVENTS_READ_LIMIT);

        let next = db.list_events(WORLD, 200).await.unwrap();
        assert_eq!(next.len(), 5);
        assert_eq!(next.first().unwrap().seq, 201);
        assert_eq!(next.last().unwrap().seq, 205);

        assert_eq!(db.latest_event_seq(WORLD).await.unwrap(), 205);
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn append_event_rejects_an_unknown_world(pool: PgPool) {
        let db = database(&pool);

        let error = db
            .append_event(UNKNOWN, "club.claimed", json!({}))
            .await
            .unwrap_err();

        assert!(matches!(
            error,
            DbError::NotFound {
                entity: "world",
                ..
            }
        ));
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn append_event_notifies_listeners_on_commit(pool: PgPool) {
        let db = database(&pool);
        db.create_world_if_missing(WORLD, "Liga MX").await.unwrap();

        let mut listener = sqlx::postgres::PgListener::connect_with(&pool)
            .await
            .unwrap();
        listener.listen(EVENT_CHANNEL).await.unwrap();

        let event = db
            .append_event(WORLD, "club.claimed", json!({ "club_id": "C1" }))
            .await
            .unwrap();

        let notification = listener.recv().await.unwrap();
        assert_eq!(notification.channel(), EVENT_CHANNEL);

        let payload: Value = serde_json::from_str(notification.payload()).unwrap();
        assert_eq!(payload["world_id"], WORLD);
        assert_eq!(payload["seq"], event.seq);
        assert_eq!(payload["event_id"], event.event_id);
        assert_eq!(payload["name"], "club.claimed");
        assert_eq!(payload["data"]["club_id"], "C1");
        assert!(payload["created_at"].is_string());
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn an_oversized_event_keeps_the_row_and_truncates_only_the_notification(pool: PgPool) {
        let db = database(&pool);
        db.create_world_if_missing(WORLD, "Liga MX").await.unwrap();

        let mut listener = sqlx::postgres::PgListener::connect_with(&pool)
            .await
            .unwrap();
        listener.listen(EVENT_CHANNEL).await.unwrap();

        let big = "x".repeat(9_000);
        let event = db
            .append_event(WORLD, "round.played", json!({ "blob": big }))
            .await
            .unwrap();

        let notification = listener.recv().await.unwrap();
        let payload: Value = serde_json::from_str(notification.payload()).unwrap();
        assert_eq!(payload["seq"], event.seq);
        assert_eq!(payload["data"]["truncated"], true);

        let stored = db.list_events(WORLD, 0).await.unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].data["blob"].as_str().unwrap().len(), 9_000);
    }
}
