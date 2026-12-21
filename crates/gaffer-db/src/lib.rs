//! PostgreSQL infrastructure for OpenGaffer.

use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;

mod board;
mod events;
mod game;
mod ledger;
mod live;
mod repo;
mod session;
mod training;
mod transfer;

pub use board::{BoardHistoryEntry, BoardObjective, NewBoardObjective};
pub use events::{
    EVENT_CHANNEL, EVENTS_READ_LIMIT, GENESIS_HASH, WorldEvent, event_hash, event_id,
};
pub use game::{
    Club, ClubTactics, Contract, ContractChange, Fixture, LineupPlayer, MatchResult, NewClub,
    NewContract, NewFixture, NewMatchResult, NewPlayer, NewPlayerAvailability, NewSeason,
    NewSeasonBracket, NewStanding, NewTransfer, Player, PlayerAvailability, PlayerBan,
    PlayerCardTotals, RoundCardTally, Season, SeasonBracket, SeasonResult, Standing, Transfer,
    UnavailablePlayer,
};
pub use ledger::{BudgetDelta, LedgerEntry, LedgerTotal, NewLedgerEntry, ledger_entry_id};
pub use live::{LiveMatch, Matchday};
pub use repo::{
    CompetitionEdition, CompetitionEditionWithRules, NewCompetitionEdition, NewRuleSet, RuleSet,
    World, WorldRuleSet,
};
pub use session::{Account, Invite, OwnedClub, Seat, Session, WorldLease};
pub use training::{NewPlayerProgress, NewTrainingSession, TrainingPlayerUpdate};
pub use transfer::{NewSigning, SigningRecord};

/// Errors produced by the database layer.
#[derive(Debug, thiserror::Error)]
pub enum DbError {
    /// `DATABASE_URL` is not present in the environment.
    #[error("DATABASE_URL is not set")]
    MissingDatabaseUrl,

    /// A requested row does not exist (or is not in the required state).
    #[error("{entity} not found: {id}")]
    NotFound {
        /// Kind of row that was requested, e.g. `published rule set`.
        entity: &'static str,
        /// Identifier that could not be resolved.
        id: String,
    },

    /// A row exists but is not in a state that allows the operation
    /// (e.g. an already-used invite, a stale seat version or a lease held by
    /// another session).
    #[error("{entity} conflict: {id}")]
    Conflict {
        /// Kind of row that caused the conflict.
        entity: &'static str,
        /// Identifier involved in the conflict.
        id: String,
    },

    /// A query or connection failed.
    #[error(transparent)]
    Sqlx(#[from] sqlx::Error),

    /// A migration failed.
    #[error(transparent)]
    Migrate(#[from] sqlx::migrate::MigrateError),
}

/// Returns the migrations embedded from `crates/gaffer-db/migrations`.
///
/// The server calls this at startup so a fresh database is ready before it
/// serves requests. Tests use it to assert which migrations ship with the
/// crate.
pub fn embedded_migrator() -> sqlx::migrate::Migrator {
    sqlx::migrate!("./migrations")
}

/// Applies every embedded migration to `pool` and returns how many were applied.
///
/// Running it against an already-migrated database applies nothing and returns
/// `0`; running it against an empty database applies the whole set. The count
/// only covers rows in `_sqlx_migrations`, so it matches what the server logs
/// at startup.
pub async fn run_embedded_migrations(pool: &PgPool) -> Result<u64, DbError> {
    let migrator = embedded_migrator();
    let before = applied_migration_count(pool).await;

    migrator.run(pool).await?;

    let after = applied_migration_count(pool).await;
    Ok(after.saturating_sub(before))
}

/// Counts successful rows in `_sqlx_migrations`, or `0` when the table does not
/// exist yet (an empty database).
async fn applied_migration_count(pool: &PgPool) -> u64 {
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM _sqlx_migrations WHERE success")
        .fetch_one(pool)
        .await
        .unwrap_or(0);

    u64::try_from(count).unwrap_or(0)
}

/// Thin wrapper around a PostgreSQL connection pool.
#[derive(Clone)]
pub struct Database {
    pool: PgPool,
}

impl Database {
    /// Connects to PostgreSQL using a connection URL.
    pub async fn connect(database_url: &str) -> Result<Self, DbError> {
        let pool = PgPoolOptions::new()
            .max_connections(5)
            .connect(database_url)
            .await?;

        Ok(Self { pool })
    }

    /// Connects using `DATABASE_URL`.
    pub async fn connect_from_env() -> Result<Self, DbError> {
        let url = std::env::var("DATABASE_URL").map_err(|_| DbError::MissingDatabaseUrl)?;
        Self::connect(&url).await
    }

    /// Builds a `Database` from an existing pool. Useful in tests.
    pub fn from_pool(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Applies every embedded migration.
    pub async fn migrate(&self) -> Result<(), DbError> {
        run_embedded_migrations(&self.pool).await?;
        Ok(())
    }

    /// Applies every embedded migration and returns how many were applied.
    pub async fn migrate_and_count(&self) -> Result<u64, DbError> {
        run_embedded_migrations(&self.pool).await
    }

    /// Checks that the connection is alive.
    pub async fn ping(&self) -> Result<(), DbError> {
        sqlx::query_scalar::<_, i32>("SELECT 1")
            .fetch_one(&self.pool)
            .await?;
        Ok(())
    }

    /// Returns the underlying pool.
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }
}

#[cfg(test)]
mod tests {
    use sqlx::PgPool;

    const WORLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
    const RULE_SET: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AC";
    const COMPETITION: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AD";
    const WORLD_RULE_SET: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AE";
    const EDITION: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AF";

    #[sqlx::test(migrations = "./migrations")]
    async fn migrations_create_the_core_schemas_and_tables(pool: PgPool) {
        let schemas: i64 = sqlx::query_scalar(
            "SELECT count(*)
             FROM information_schema.schemata
             WHERE schema_name IN ('control', 'catalog', 'world')",
        )
        .fetch_one(&pool)
        .await
        .unwrap();

        let tables: i64 = sqlx::query_scalar(
            "SELECT count(*)
             FROM information_schema.tables
             WHERE table_schema IN ('control', 'catalog', 'world')",
        )
        .fetch_one(&pool)
        .await
        .unwrap();

        assert_eq!(schemas, 3);
        assert_eq!(tables, 31);
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn a_world_can_pin_a_versioned_rule_set(pool: PgPool) {
        sqlx::query("INSERT INTO control.worlds (id, name, status) VALUES ($1, 'Test', 'lobby')")
            .bind(WORLD)
            .execute(&pool)
            .await
            .unwrap();

        sqlx::query(
            "INSERT INTO catalog.rule_sets
             (id, competition_id, version, schema_version, engine_version, rules_json, rules_hash, status)
             VALUES ($1, $2, 1, 1, 1, $3::jsonb, 'hash', 'published')",
        )
        .bind(RULE_SET)
        .bind(COMPETITION)
        .bind(r#"{"format":"league"}"#)
        .execute(&pool)
        .await
        .unwrap();

        sqlx::query(
            "INSERT INTO world.world_rule_sets
             (world_id, id, source_rule_set_id, rules_json, rules_hash, schema_version, engine_version)
             VALUES ($1, $2, $3, $4::jsonb, 'hash', 1, 1)",
        )
        .bind(WORLD)
        .bind(WORLD_RULE_SET)
        .bind(RULE_SET)
        .bind(r#"{"format":"league"}"#)
        .execute(&pool)
        .await
        .unwrap();

        sqlx::query(
            "INSERT INTO world.competition_editions
             (world_id, id, competition_id, name, ruleset_id)
             VALUES ($1, $2, $3, 'Apertura 2026', $4)",
        )
        .bind(WORLD)
        .bind(EDITION)
        .bind(COMPETITION)
        .bind(WORLD_RULE_SET)
        .execute(&pool)
        .await
        .unwrap();

        let name: String = sqlx::query_scalar(
            "SELECT edition.name
             FROM world.competition_editions edition
             JOIN world.world_rule_sets ruleset
               ON ruleset.world_id = edition.world_id
              AND ruleset.id = edition.ruleset_id
             WHERE edition.world_id = $1 AND edition.id = $2",
        )
        .bind(WORLD)
        .bind(EDITION)
        .fetch_one(&pool)
        .await
        .unwrap();

        assert_eq!(name, "Apertura 2026");
    }
}
