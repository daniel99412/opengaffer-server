//! Club money ledger persistence.
//!
//! `world.club_ledger` records every money movement per club (matchday gates,
//! wages, transfer fees, prizes). The transfer budget in `world.clubs` stays
//! the authoritative balance: [`Database::apply_ledger_and_budgets`] writes the
//! ledger rows and the signed budget deltas inside one transaction, so a round
//! of games (or a signing) can never record money without moving it, or move it
//! without recording it.

use chrono::{DateTime, Utc};
use ulid::Ulid;

use crate::{Database, DbError};

/// A row in `world.club_ledger`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct LedgerEntry {
    /// Owning world.
    pub world_id: String,
    /// Ledger entry ULID (scoped to the world).
    pub id: String,
    /// Club the money belongs to.
    pub club_id: String,
    /// Season the movement happened in.
    pub season_id: String,
    /// `matchday`, `wages`, `transfer`, `prize` or `other`.
    pub entry_kind: String,
    /// Signed amount in cents (income positive, expense negative).
    pub amount_cents: i64,
    /// Fixture that generated the movement, when there is one.
    pub fixture_id: Option<String>,
    /// Human-readable explanation.
    pub description: String,
    /// Creation timestamp.
    pub created_at: DateTime<Utc>,
}

/// Input for [`Database::apply_ledger_and_budgets`].
#[derive(Debug, Clone)]
pub struct NewLedgerEntry {
    /// Deterministic entry ULID (see [`ledger_entry_id`]).
    pub id: String,
    /// Club the money belongs to.
    pub club_id: String,
    /// Season the movement happens in.
    pub season_id: String,
    /// `matchday`, `wages`, `transfer`, `prize` or `other`.
    pub entry_kind: String,
    /// Signed amount in cents (income positive, expense negative).
    pub amount_cents: i64,
    /// Fixture that generated the movement, when there is one.
    pub fixture_id: Option<String>,
    /// Human-readable explanation.
    pub description: String,
}

/// A signed change to a club's transfer budget, applied atomically with the
/// ledger rows that explain it.
#[derive(Debug, Clone)]
pub struct BudgetDelta {
    /// Club whose budget moves.
    pub club_id: String,
    /// Signed change in cents (income positive, expense negative).
    pub amount_cents: i64,
}

/// One `(entry_kind, sum)` bucket produced by [`Database::ledger_totals`].
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct LedgerTotal {
    /// `matchday`, `wages`, `transfer`, `prize` or `other`.
    pub entry_kind: String,
    /// Sum of every matching entry, in cents.
    pub amount_cents: i64,
}

const LEDGER_COLUMNS: &str = "world_id, id, club_id, season_id, entry_kind, amount_cents, \
     fixture_id, description, created_at";

/// Derives a deterministic ULID from a content key.
///
/// The timestamp and the random half both come from FNV-1a hashes of the key,
/// so the same world/fixture/club/kind/content always yields the same 26-char
/// id. Replaying a round or a signing therefore rewrites the same ledger rows
/// instead of depending on the wall clock.
pub fn ledger_entry_id(key: &str) -> String {
    let timestamp_ms = hash64(&format!("{key}|ts")) & 0x0000_ffff_ffff_ffff;
    let high = hash64(&format!("{key}|high"));
    let low = hash64(&format!("{key}|low"));
    let random = (u128::from(high) << 64) | u128::from(low);
    Ulid::from_parts(timestamp_ms, random).to_string()
}

/// FNV-1a 64-bit hash.
fn hash64(value: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in value.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

impl Database {
    /// Inserts ledger rows and applies the signed budget deltas atomically.
    ///
    /// A delta is applied as `budget_cents = budget_cents + delta`, so a
    /// negative delta can push the balance below zero (the ledger is the
    /// explanation, the budget is the balance). A missing club rolls the whole
    /// transaction back.
    pub async fn apply_ledger_and_budgets(
        &self,
        world_id: &str,
        entries: &[NewLedgerEntry],
        deltas: &[BudgetDelta],
    ) -> Result<(), DbError> {
        if entries.is_empty() && deltas.is_empty() {
            return Ok(());
        }

        let mut tx = self.pool().begin().await?;

        for entry in entries {
            sqlx::query(
                "INSERT INTO world.club_ledger
                 (world_id, id, club_id, season_id, entry_kind, amount_cents,
                  fixture_id, description)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            )
            .bind(world_id)
            .bind(&entry.id)
            .bind(&entry.club_id)
            .bind(&entry.season_id)
            .bind(&entry.entry_kind)
            .bind(entry.amount_cents)
            .bind(entry.fixture_id.as_deref())
            .bind(&entry.description)
            .execute(&mut *tx)
            .await?;
        }

        for delta in deltas {
            let result = sqlx::query(
                "UPDATE world.clubs
                 SET budget_cents = budget_cents + $3
                 WHERE world_id = $1 AND id = $2",
            )
            .bind(world_id)
            .bind(&delta.club_id)
            .bind(delta.amount_cents)
            .execute(&mut *tx)
            .await?;

            if result.rows_affected() == 0 {
                return Err(DbError::NotFound {
                    entity: "club",
                    id: delta.club_id.clone(),
                });
            }
        }

        tx.commit().await?;
        Ok(())
    }

    /// Lists a club's ledger entries newest first.
    ///
    /// When `season_id` is `None` entries from every season are returned; the
    /// caller supplies the `limit` (the finances API caps it at 50).
    pub async fn list_ledger_entries(
        &self,
        world_id: &str,
        club_id: &str,
        season_id: Option<&str>,
        limit: i64,
    ) -> Result<Vec<LedgerEntry>, DbError> {
        let sql = format!(
            "SELECT {LEDGER_COLUMNS} FROM world.club_ledger
             WHERE world_id = $1 AND club_id = $2
               AND ($3::text IS NULL OR season_id = $3)
             ORDER BY created_at DESC, id DESC
             LIMIT $4"
        );

        let entries = sqlx::query_as::<_, LedgerEntry>(&sql)
            .bind(world_id)
            .bind(club_id)
            .bind(season_id)
            .bind(limit)
            .fetch_all(self.pool())
            .await?;

        Ok(entries)
    }

    /// Sums a club's ledger entries for one season by entry kind.
    ///
    /// Kinds with no rows are simply absent from the result; the caller defaults
    /// them to zero.
    pub async fn ledger_totals(
        &self,
        world_id: &str,
        club_id: &str,
        season_id: &str,
    ) -> Result<Vec<LedgerTotal>, DbError> {
        let totals = sqlx::query_as::<_, LedgerTotal>(
            "SELECT entry_kind, COALESCE(SUM(amount_cents), 0)::bigint AS amount_cents
             FROM world.club_ledger
             WHERE world_id = $1 AND club_id = $2 AND season_id = $3
             GROUP BY entry_kind
             ORDER BY entry_kind",
        )
        .bind(world_id)
        .bind(club_id)
        .bind(season_id)
        .fetch_all(self.pool())
        .await?;

        Ok(totals)
    }

    /// Number of distinct league rounds in a season, or the total distinct round
    /// count when the season has no league phase. Returns 0 for a season without
    /// fixtures.
    pub async fn season_round_count(
        &self,
        world_id: &str,
        season_id: &str,
    ) -> Result<i64, DbError> {
        let rounds: i64 = sqlx::query_scalar(
            "SELECT COALESCE(
                 NULLIF(COUNT(DISTINCT \"round\") FILTER (WHERE \"round\" < 100), 0),
                 NULLIF(COUNT(DISTINCT \"round\"), 0),
                 0
             )::bigint
             FROM world.fixtures
             WHERE world_id = $1 AND season_id = $2",
        )
        .bind(world_id)
        .bind(season_id)
        .fetch_one(self.pool())
        .await?;

        Ok(rounds)
    }

    /// Sum of a club's active annual wages, in cents.
    pub async fn annual_wage_total(&self, world_id: &str, club_id: &str) -> Result<i64, DbError> {
        let total: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(wage_cents), 0)::bigint
             FROM world.contracts
             WHERE world_id = $1 AND club_id = $2 AND active",
        )
        .bind(world_id)
        .bind(club_id)
        .fetch_one(self.pool())
        .await?;

        Ok(total)
    }
}
