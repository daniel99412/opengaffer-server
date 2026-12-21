//! Persistence for live, interactively managed matches.
//!
//! A live match is a fixture paused between halves. Its entire resumable state
//! is a JSON document; finishing it writes the ordinary match result and
//! removes the live row in one transaction.

use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::Database;
use crate::DbError;
use crate::game::{MatchResult, NewMatchResult};

/// A live match row in `world.live_matches`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct LiveMatch {
    /// Owning world.
    pub world_id: String,
    /// Fixture being managed.
    pub fixture_id: String,
    /// Complete resumable state.
    pub state_json: Value,
    /// When the live match was created.
    pub created_at: DateTime<Utc>,
    /// When the live match was last updated.
    pub updated_at: DateTime<Utc>,
}

/// An active matchday row in `world.matchdays`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Matchday {
    /// Owning world.
    pub world_id: String,
    /// Season whose round is being played.
    pub season_id: String,
    /// League round currently in progress.
    pub round: i32,
    /// When the matchday was opened.
    pub started_at: DateTime<Utc>,
}

const LIVE_MATCH_COLUMNS: &str = "world_id, fixture_id, state_json, created_at, updated_at";

const MATCHDAY_COLUMNS: &str = "world_id, season_id, \"round\" AS \"round\", started_at";

const MATCH_RESULT_COLUMNS: &str = "world_id, fixture_id, home_goals, away_goals, \
     report_json, digest, created_at";

impl Database {
    /// Loads the live match for a fixture, if one exists.
    pub async fn load_live_match(
        &self,
        world_id: &str,
        fixture_id: &str,
    ) -> Result<Option<LiveMatch>, DbError> {
        let sql = format!(
            "SELECT {LIVE_MATCH_COLUMNS} FROM world.live_matches
             WHERE world_id = $1 AND fixture_id = $2"
        );

        let live = sqlx::query_as::<_, LiveMatch>(&sql)
            .bind(world_id)
            .bind(fixture_id)
            .fetch_optional(self.pool())
            .await?;

        Ok(live)
    }

    /// Inserts or replaces the live state for a fixture.
    pub async fn save_live_match(
        &self,
        world_id: &str,
        fixture_id: &str,
        state: &Value,
    ) -> Result<LiveMatch, DbError> {
        let sql = format!(
            "INSERT INTO world.live_matches (world_id, fixture_id, state_json)
             VALUES ($1, $2, $3)
             ON CONFLICT (world_id, fixture_id) DO UPDATE
             SET state_json = EXCLUDED.state_json,
                 updated_at = now()
             RETURNING {LIVE_MATCH_COLUMNS}"
        );

        let live = sqlx::query_as::<_, LiveMatch>(&sql)
            .bind(world_id)
            .bind(fixture_id)
            .bind(state)
            .fetch_one(self.pool())
            .await?;

        Ok(live)
    }

    /// Deletes the live match for a fixture, if present.
    pub async fn delete_live_match(&self, world_id: &str, fixture_id: &str) -> Result<(), DbError> {
        sqlx::query("DELETE FROM world.live_matches WHERE world_id = $1 AND fixture_id = $2")
            .bind(world_id)
            .bind(fixture_id)
            .execute(self.pool())
            .await?;

        Ok(())
    }

    /// Lists every live match of a world, ordered by fixture id.
    pub async fn list_live_matches(&self, world_id: &str) -> Result<Vec<LiveMatch>, DbError> {
        let sql = format!(
            "SELECT {LIVE_MATCH_COLUMNS} FROM world.live_matches
             WHERE world_id = $1
             ORDER BY fixture_id"
        );

        let live = sqlx::query_as::<_, LiveMatch>(&sql)
            .bind(world_id)
            .fetch_all(self.pool())
            .await?;

        Ok(live)
    }

    // ── matchdays ──────────────────────────────────────────────────────────

    /// Loads the active matchday of a world, if any.
    pub async fn load_matchday(&self, world_id: &str) -> Result<Option<Matchday>, DbError> {
        let sql = format!("SELECT {MATCHDAY_COLUMNS} FROM world.matchdays WHERE world_id = $1");

        let matchday = sqlx::query_as::<_, Matchday>(&sql)
            .bind(world_id)
            .fetch_optional(self.pool())
            .await?;

        Ok(matchday)
    }

    /// Opens the active matchday of a world.
    ///
    /// Returns [`DbError::Conflict`] when a matchday is already open, so two
    /// concurrent requests cannot both start one.
    pub async fn create_matchday(
        &self,
        world_id: &str,
        season_id: &str,
        round: i32,
    ) -> Result<Matchday, DbError> {
        let sql = format!(
            "INSERT INTO world.matchdays (world_id, season_id, \"round\")
             VALUES ($1, $2, $3)
             ON CONFLICT (world_id) DO NOTHING
             RETURNING {MATCHDAY_COLUMNS}"
        );

        let matchday = sqlx::query_as::<_, Matchday>(&sql)
            .bind(world_id)
            .bind(season_id)
            .bind(round)
            .fetch_optional(self.pool())
            .await?;

        matchday.ok_or_else(|| DbError::Conflict {
            entity: "matchday",
            id: world_id.to_owned(),
        })
    }

    /// Closes the active matchday of a world, if present.
    pub async fn delete_matchday(&self, world_id: &str) -> Result<(), DbError> {
        sqlx::query("DELETE FROM world.matchdays WHERE world_id = $1")
            .bind(world_id)
            .execute(self.pool())
            .await?;

        Ok(())
    }

    /// Finishes an interactive match atomically: records the result and removes
    /// the live state in one transaction.
    pub async fn finish_live_match(
        &self,
        world_id: &str,
        fixture_id: &str,
        new: &NewMatchResult,
    ) -> Result<MatchResult, DbError> {
        let mut tx = self.pool().begin().await?;

        let sql = format!(
            "INSERT INTO world.match_results
             (world_id, fixture_id, home_goals, away_goals, report_json, digest)
             VALUES ($1, $2, $3, $4, $5, $6)
             ON CONFLICT (world_id, fixture_id) DO UPDATE
             SET home_goals = EXCLUDED.home_goals,
                 away_goals = EXCLUDED.away_goals,
                 report_json = EXCLUDED.report_json,
                 digest = EXCLUDED.digest,
                 created_at = now()
             RETURNING {MATCH_RESULT_COLUMNS}"
        );

        let result = sqlx::query_as::<_, MatchResult>(&sql)
            .bind(world_id)
            .bind(fixture_id)
            .bind(new.home_goals)
            .bind(new.away_goals)
            .bind(&new.report_json)
            .bind(&new.digest)
            .fetch_one(&mut *tx)
            .await?;

        sqlx::query("DELETE FROM world.live_matches WHERE world_id = $1 AND fixture_id = $2")
            .bind(world_id)
            .bind(fixture_id)
            .execute(&mut *tx)
            .await?;

        tx.commit().await?;

        Ok(result)
    }
}
