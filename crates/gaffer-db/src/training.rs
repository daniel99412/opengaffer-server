//! Atomic persistence for one weekly training cycle.
//!
//! `world.train` plans every ability/potential change in memory, then hands the
//! whole batch to [`Database::apply_training_cycle`], which writes the cycle
//! summary, the per-player audit rows and the new player values inside a single
//! transaction. A failure anywhere leaves the world exactly as it was.

use crate::{Database, DbError};

/// The new ability/potential of one player after a training cycle.
#[derive(Debug, Clone)]
pub struct TrainingPlayerUpdate {
    /// Player ULID (scoped to the world).
    pub player_id: String,
    /// Ability to persist.
    pub ability: i16,
    /// Potential to persist.
    pub potential: i16,
}

/// One `world.player_progress` audit row.
#[derive(Debug, Clone)]
pub struct NewPlayerProgress {
    /// Season the cycle belongs to.
    pub season_id: String,
    /// Played-week index of the cycle.
    pub week: i32,
    /// Player the row describes.
    pub player_id: String,
    /// Club holding the player's active contract during the cycle.
    pub club_id: String,
    /// Ability before the cycle.
    pub old_ability: i16,
    /// Ability after the cycle.
    pub new_ability: i16,
    /// Potential before the cycle.
    pub old_potential: i16,
    /// Potential after the cycle.
    pub new_potential: i16,
}

/// The aggregate `world.training_sessions` row for one cycle.
#[derive(Debug, Clone)]
pub struct NewTrainingSession {
    /// Season the cycle belongs to.
    pub season_id: String,
    /// Played-week index of the cycle.
    pub week: i32,
    /// Players processed (active contracts).
    pub players: i32,
    /// Players whose ability rose.
    pub improved: i32,
    /// Players whose ability fell.
    pub declined: i32,
    /// Players whose ability stayed the same.
    pub unchanged: i32,
}

impl Database {
    /// Returns whether a training cycle already exists for `(world, season, week)`.
    pub async fn training_session_exists(
        &self,
        world_id: &str,
        season_id: &str,
        week: i32,
    ) -> Result<bool, DbError> {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1 FROM world.training_sessions
                 WHERE world_id = $1 AND season_id = $2 AND week = $3
             )",
        )
        .bind(world_id)
        .bind(season_id)
        .bind(week)
        .fetch_one(self.pool())
        .await?;

        Ok(exists)
    }

    /// Persists one training cycle atomically.
    ///
    /// Inserts the aggregate session row, every audit row and every player
    /// update inside a single transaction. The caller is responsible for the
    /// idempotency check; a duplicate `(world, season, week)` surfaces as a
    /// constraint error that rolls the transaction back.
    pub async fn apply_training_cycle(
        &self,
        world_id: &str,
        session: &NewTrainingSession,
        updates: &[TrainingPlayerUpdate],
        progress: &[NewPlayerProgress],
    ) -> Result<(), DbError> {
        let mut tx = self.pool().begin().await?;

        sqlx::query(
            "INSERT INTO world.training_sessions
             (world_id, season_id, week, players, improved, declined, unchanged)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(world_id)
        .bind(&session.season_id)
        .bind(session.week)
        .bind(session.players)
        .bind(session.improved)
        .bind(session.declined)
        .bind(session.unchanged)
        .execute(&mut *tx)
        .await?;

        for row in progress {
            sqlx::query(
                "INSERT INTO world.player_progress
                 (world_id, season_id, week, player_id, club_id,
                  old_ability, new_ability, old_potential, new_potential)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
            )
            .bind(world_id)
            .bind(&row.season_id)
            .bind(row.week)
            .bind(&row.player_id)
            .bind(&row.club_id)
            .bind(row.old_ability)
            .bind(row.new_ability)
            .bind(row.old_potential)
            .bind(row.new_potential)
            .execute(&mut *tx)
            .await?;
        }

        for update in updates {
            sqlx::query(
                "UPDATE world.players SET ability = $3, potential = $4
                 WHERE world_id = $1 AND id = $2",
            )
            .bind(world_id)
            .bind(&update.player_id)
            .bind(update.ability)
            .bind(update.potential)
            .execute(&mut *tx)
            .await?;
        }

        tx.commit().await?;
        Ok(())
    }
}
