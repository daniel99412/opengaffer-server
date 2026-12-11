//! Board objectives: per-club, per-season expectations and confidence.
//!
//! A world stores one row per `(world, season, club)` in
//! `world_board_objectives`. The row lives with the world, so every read and
//! write is scoped by `world_id`. Queries are runtime `sqlx` queries like the
//! rest of the crate, so the build needs no `SQLX_OFFLINE` data.

use chrono::{DateTime, NaiveDate, Utc};

use crate::{Database, DbError};

const BOARD_COLUMNS: &str = "world_id, season_id, club_id, expectation, target_position, \
     confidence, status, created_at, updated_at";

/// A board objective in `world.board_objectives`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct BoardObjective {
    /// Owning world.
    pub world_id: String,
    /// Season the objective applies to.
    pub season_id: String,
    /// Club the objective belongs to.
    pub club_id: String,
    /// Expectation tier: `title`, `top4`, `top8` or `survive`.
    pub expectation: String,
    /// Position the club must finish at or above.
    pub target_position: i32,
    /// Board confidence in `0..=100`.
    pub confidence: i32,
    /// Lifecycle status: `pending`, `met` or `failed`.
    pub status: String,
    /// Creation timestamp.
    pub created_at: DateTime<Utc>,
    /// Last status update.
    pub updated_at: DateTime<Utc>,
}

/// Fields required to insert (or replace) one board objective.
#[derive(Debug, Clone)]
pub struct NewBoardObjective {
    /// Season the objective applies to.
    pub season_id: String,
    /// Club the objective belongs to.
    pub club_id: String,
    /// Expectation tier.
    pub expectation: String,
    /// Position the club must finish at or above.
    pub target_position: i32,
    /// Board confidence in `0..=100`.
    pub confidence: i32,
    /// Initial status.
    pub status: String,
}

/// One objective joined with its season name, used by the club history feed.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct BoardHistoryEntry {
    /// Season the objective applies to.
    pub season_id: String,
    /// Display name of the season.
    pub season_name: String,
    /// Expectation tier.
    pub expectation: String,
    /// Position the club must finish at or above.
    pub target_position: i32,
    /// Board confidence in `0..=100`.
    pub confidence: i32,
    /// Lifecycle status.
    pub status: String,
}

impl Database {
    // ── board objectives ───────────────────────────────────────────────────

    /// Inserts a board objective, replacing an existing row for the same
    /// `(world, season, club)`.
    pub async fn insert_board_objective(
        &self,
        world_id: &str,
        new: &NewBoardObjective,
    ) -> Result<BoardObjective, DbError> {
        let sql = format!(
            "INSERT INTO world.board_objectives
             (world_id, season_id, club_id, expectation, target_position, confidence, status)
             VALUES ($1, $2, $3, $4, $5, $6, $7)
             ON CONFLICT (world_id, season_id, club_id) DO UPDATE
             SET expectation = EXCLUDED.expectation,
                 target_position = EXCLUDED.target_position,
                 confidence = EXCLUDED.confidence,
                 status = EXCLUDED.status,
                 updated_at = now()
             RETURNING {BOARD_COLUMNS}"
        );

        let objective = sqlx::query_as::<_, BoardObjective>(&sql)
            .bind(world_id)
            .bind(&new.season_id)
            .bind(&new.club_id)
            .bind(&new.expectation)
            .bind(new.target_position)
            .bind(new.confidence)
            .bind(&new.status)
            .fetch_one(self.pool())
            .await?;

        Ok(objective)
    }

    /// Loads one club's objective for a season.
    pub async fn load_board_objective(
        &self,
        world_id: &str,
        season_id: &str,
        club_id: &str,
    ) -> Result<Option<BoardObjective>, DbError> {
        let sql = format!(
            "SELECT {BOARD_COLUMNS} FROM world.board_objectives
             WHERE world_id = $1 AND season_id = $2 AND club_id = $3"
        );

        let objective = sqlx::query_as::<_, BoardObjective>(&sql)
            .bind(world_id)
            .bind(season_id)
            .bind(club_id)
            .fetch_optional(self.pool())
            .await?;

        Ok(objective)
    }

    /// Lists a season's objectives, ordered by target position and club.
    pub async fn list_board_objectives(
        &self,
        world_id: &str,
        season_id: &str,
    ) -> Result<Vec<BoardObjective>, DbError> {
        let sql = format!(
            "SELECT {BOARD_COLUMNS} FROM world.board_objectives
             WHERE world_id = $1 AND season_id = $2
             ORDER BY target_position, club_id"
        );

        let objectives = sqlx::query_as::<_, BoardObjective>(&sql)
            .bind(world_id)
            .bind(season_id)
            .fetch_all(self.pool())
            .await?;

        Ok(objectives)
    }

    /// Lists a club's objective history, newest season first.
    ///
    /// When `max_starts_on` is set, seasons that start after that date are
    /// excluded; the board view of an old season never shows future rows.
    /// `limit` caps the number of rows returned.
    pub async fn list_club_board_history(
        &self,
        world_id: &str,
        club_id: &str,
        max_starts_on: Option<NaiveDate>,
        limit: i64,
    ) -> Result<Vec<BoardHistoryEntry>, DbError> {
        let entries = sqlx::query_as::<_, BoardHistoryEntry>(
            "SELECT objective.season_id AS season_id,
                    season.name AS season_name,
                    objective.expectation AS expectation,
                    objective.target_position AS target_position,
                    objective.confidence AS confidence,
                    objective.status AS status
             FROM world.board_objectives objective
             JOIN world.seasons season
               ON season.world_id = objective.world_id
              AND season.id = objective.season_id
             WHERE objective.world_id = $1
               AND objective.club_id = $2
               AND ($3::date IS NULL OR season.starts_on <= $3)
             ORDER BY season.starts_on DESC, season.id DESC
             LIMIT $4",
        )
        .bind(world_id)
        .bind(club_id)
        .bind(max_starts_on)
        .bind(limit)
        .fetch_all(self.pool())
        .await?;

        Ok(entries)
    }
}
