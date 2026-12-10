//! Repository-style persistence for versioned rule sets and competition editions.
//!
//! The flow is:
//!
//! 1. `create_draft_rule_set` stores an immutable candidate in `catalog.rule_sets`.
//! 2. `publish_rule_set` marks it usable and stamps `published_at`.
//! 3. `pin_rule_set_into_world` copies the published JSON/hash/versions into
//!    `world.world_rule_sets`, so a world is isolated from later catalog edits.
//! 4. `create_competition_edition` links an edition to that pinned copy.
//! 5. `load_competition_edition` reads the edition together with its pinned rules.

use chrono::{DateTime, NaiveDate, Utc};
use serde_json::Value;

use crate::{Database, DbError};

/// A world row in `control.worlds`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct World {
    /// World ULID.
    pub id: String,
    /// Human-readable name.
    pub name: String,
    /// Lifecycle status (`lobby`, `running`, `paused`, `finished`).
    pub status: String,
    /// Creation timestamp.
    pub created_at: DateTime<Utc>,
}

/// A versioned rule set in `catalog.rule_sets`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct RuleSet {
    /// Rule set ULID.
    pub id: String,
    /// Competition the rules belong to.
    pub competition_id: String,
    /// Monotonic version within the competition.
    pub version: i32,
    /// Version of the JSON schema the rules follow.
    pub schema_version: i32,
    /// Version of the engine that interprets the rules.
    pub engine_version: i32,
    /// Parsed rules document.
    pub rules_json: Value,
    /// Content hash of `rules_json`.
    pub rules_hash: String,
    /// Lifecycle status (`draft`, `published`, `archived`).
    pub status: String,
    /// Creation timestamp.
    pub created_at: DateTime<Utc>,
    /// Publication timestamp, if the rule set has been published.
    pub published_at: Option<DateTime<Utc>>,
}

/// A rule set copy pinned into a world (`world.world_rule_sets`).
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct WorldRuleSet {
    /// Owning world.
    pub world_id: String,
    /// Pinned rule set ULID (scoped to the world).
    pub id: String,
    /// Catalog rule set this copy came from.
    pub source_rule_set_id: Option<String>,
    /// Copied rules document.
    pub rules_json: Value,
    /// Copied content hash.
    pub rules_hash: String,
    /// Copied schema version.
    pub schema_version: i32,
    /// Copied engine version.
    pub engine_version: i32,
    /// Pinning timestamp.
    pub created_at: DateTime<Utc>,
}

/// A competition edition in `world.competition_editions`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct CompetitionEdition {
    /// Owning world.
    pub world_id: String,
    /// Edition ULID (scoped to the world).
    pub id: String,
    /// Competition the edition belongs to.
    pub competition_id: String,
    /// Display name, e.g. `Apertura 2026`.
    pub name: String,
    /// Pinned rule set used by the edition.
    pub ruleset_id: String,
    /// Optional start date.
    pub starts_on: Option<NaiveDate>,
    /// Optional end date.
    pub ends_on: Option<NaiveDate>,
    /// Creation timestamp.
    pub created_at: DateTime<Utc>,
}

/// A competition edition joined with its pinned rule set.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct CompetitionEditionWithRules {
    /// Owning world.
    pub world_id: String,
    /// Edition ULID.
    pub id: String,
    /// Competition the edition belongs to.
    pub competition_id: String,
    /// Display name.
    pub name: String,
    /// Pinned rule set used by the edition.
    pub ruleset_id: String,
    /// Optional start date.
    pub starts_on: Option<NaiveDate>,
    /// Optional end date.
    pub ends_on: Option<NaiveDate>,
    /// Edition creation timestamp.
    pub created_at: DateTime<Utc>,
    /// Pinned rules document.
    pub rules_json: Value,
    /// Pinned content hash.
    pub rules_hash: String,
    /// Pinned schema version.
    pub schema_version: i32,
    /// Pinned engine version.
    pub engine_version: i32,
    /// Catalog rule set the pinned copy came from.
    pub source_rule_set_id: Option<String>,
}

/// Input for [`Database::create_draft_rule_set`].
#[derive(Debug, Clone)]
pub struct NewRuleSet {
    /// Rule set ULID.
    pub id: String,
    /// Competition the rules belong to.
    pub competition_id: String,
    /// Monotonic version within the competition.
    pub version: i32,
    /// Version of the JSON schema the rules follow.
    pub schema_version: i32,
    /// Version of the engine that interprets the rules.
    pub engine_version: i32,
    /// Rules document.
    pub rules_json: Value,
    /// Content hash of `rules_json`.
    pub rules_hash: String,
}

/// Input for [`Database::create_competition_edition`].
#[derive(Debug, Clone)]
pub struct NewCompetitionEdition {
    /// Edition ULID.
    pub id: String,
    /// Competition the edition belongs to.
    pub competition_id: String,
    /// Display name, e.g. `Apertura 2026`.
    pub name: String,
    /// Pinned rule set the edition must use.
    pub ruleset_id: String,
    /// Optional start date.
    pub starts_on: Option<NaiveDate>,
    /// Optional end date.
    pub ends_on: Option<NaiveDate>,
}

const RULE_SET_COLUMNS: &str = "id, competition_id, version, schema_version, engine_version, \
     rules_json, rules_hash, status, created_at, published_at";

const WORLD_RULE_SET_COLUMNS: &str = "world_id, id, source_rule_set_id, rules_json, rules_hash, \
     schema_version, engine_version, created_at";

impl Database {
    /// Creates a world in `lobby` status, or returns the existing world with that id.
    ///
    /// The existing name is preserved when the world already exists.
    pub async fn create_world_if_missing(&self, id: &str, name: &str) -> Result<World, DbError> {
        let world = sqlx::query_as::<_, World>(
            "INSERT INTO control.worlds (id, name, status)
             VALUES ($1, $2, 'lobby')
             ON CONFLICT (id) DO UPDATE SET name = control.worlds.name
             RETURNING id, name, status, created_at",
        )
        .bind(id)
        .bind(name)
        .fetch_one(self.pool())
        .await?;

        Ok(world)
    }

    /// Inserts a new rule set in `draft` status.
    pub async fn create_draft_rule_set(&self, new: &NewRuleSet) -> Result<RuleSet, DbError> {
        let sql = format!(
            "INSERT INTO catalog.rule_sets
             (id, competition_id, version, schema_version, engine_version, rules_json, rules_hash, status)
             VALUES ($1, $2, $3, $4, $5, $6, $7, 'draft')
             RETURNING {RULE_SET_COLUMNS}"
        );

        let rule_set = sqlx::query_as::<_, RuleSet>(&sql)
            .bind(&new.id)
            .bind(&new.competition_id)
            .bind(new.version)
            .bind(new.schema_version)
            .bind(new.engine_version)
            .bind(&new.rules_json)
            .bind(&new.rules_hash)
            .fetch_one(self.pool())
            .await?;

        Ok(rule_set)
    }

    /// Publishes a draft rule set and stamps `published_at`.
    ///
    /// Returns [`DbError::NotFound`] when the id is missing or is not a draft.
    pub async fn publish_rule_set(&self, rule_set_id: &str) -> Result<RuleSet, DbError> {
        let sql = format!(
            "UPDATE catalog.rule_sets
             SET status = 'published', published_at = now()
             WHERE id = $1 AND status = 'draft'
             RETURNING {RULE_SET_COLUMNS}"
        );

        sqlx::query_as::<_, RuleSet>(&sql)
            .bind(rule_set_id)
            .fetch_optional(self.pool())
            .await?
            .ok_or_else(|| DbError::NotFound {
                entity: "draft rule set",
                id: rule_set_id.to_owned(),
            })
    }

    /// Loads the highest published version for a competition, if any.
    pub async fn latest_published_rule_set(
        &self,
        competition_id: &str,
    ) -> Result<Option<RuleSet>, DbError> {
        let sql = format!(
            "SELECT {RULE_SET_COLUMNS}
             FROM catalog.rule_sets
             WHERE competition_id = $1 AND status = 'published'
             ORDER BY version DESC, published_at DESC
             LIMIT 1"
        );

        let rule_set = sqlx::query_as::<_, RuleSet>(&sql)
            .bind(competition_id)
            .fetch_optional(self.pool())
            .await?;

        Ok(rule_set)
    }

    /// Copies a published rule set into a world and returns the pinned rule set id.
    ///
    /// The copy keeps the source JSON, hash, schema version and engine version.
    /// Returns [`DbError::NotFound`] if the source is missing or not published.
    pub async fn pin_rule_set_into_world(
        &self,
        world_id: &str,
        rule_set_id: &str,
    ) -> Result<String, DbError> {
        let pinned_id = ulid::Ulid::new().to_string();

        let row = sqlx::query_scalar::<_, String>(
            "INSERT INTO world.world_rule_sets
             (world_id, id, source_rule_set_id, rules_json, rules_hash, schema_version, engine_version)
             SELECT $1, $2, source.id, source.rules_json, source.rules_hash,
                    source.schema_version, source.engine_version
             FROM catalog.rule_sets source
             WHERE source.id = $3 AND source.status = 'published'
             RETURNING id",
        )
        .bind(world_id)
        .bind(&pinned_id)
        .bind(rule_set_id)
        .fetch_optional(self.pool())
        .await?;

        row.ok_or_else(|| DbError::NotFound {
            entity: "published rule set",
            id: rule_set_id.to_owned(),
        })
    }

    /// Loads a pinned world rule set.
    pub async fn load_world_rule_set(
        &self,
        world_id: &str,
        world_rule_set_id: &str,
    ) -> Result<Option<WorldRuleSet>, DbError> {
        let sql = format!(
            "SELECT {WORLD_RULE_SET_COLUMNS}
             FROM world.world_rule_sets
             WHERE world_id = $1 AND id = $2"
        );

        let rule_set = sqlx::query_as::<_, WorldRuleSet>(&sql)
            .bind(world_id)
            .bind(world_rule_set_id)
            .fetch_optional(self.pool())
            .await?;

        Ok(rule_set)
    }

    /// Creates a competition edition linked to a pinned world rule set.
    pub async fn create_competition_edition(
        &self,
        world_id: &str,
        new: &NewCompetitionEdition,
    ) -> Result<CompetitionEdition, DbError> {
        let edition = sqlx::query_as::<_, CompetitionEdition>(
            "INSERT INTO world.competition_editions
             (world_id, id, competition_id, name, ruleset_id, starts_on, ends_on)
             VALUES ($1, $2, $3, $4, $5, $6, $7)
             RETURNING world_id, id, competition_id, name, ruleset_id,
                       starts_on, ends_on, created_at",
        )
        .bind(world_id)
        .bind(&new.id)
        .bind(&new.competition_id)
        .bind(&new.name)
        .bind(&new.ruleset_id)
        .bind(new.starts_on)
        .bind(new.ends_on)
        .fetch_one(self.pool())
        .await?;

        Ok(edition)
    }

    /// Loads an edition together with its pinned rules JSON and versions.
    pub async fn load_competition_edition(
        &self,
        world_id: &str,
        edition_id: &str,
    ) -> Result<Option<CompetitionEditionWithRules>, DbError> {
        let edition = sqlx::query_as::<_, CompetitionEditionWithRules>(
            "SELECT edition.world_id, edition.id, edition.competition_id, edition.name,
                    edition.ruleset_id, edition.starts_on, edition.ends_on, edition.created_at,
                    ruleset.rules_json, ruleset.rules_hash, ruleset.schema_version,
                    ruleset.engine_version, ruleset.source_rule_set_id
             FROM world.competition_editions edition
             JOIN world.world_rule_sets ruleset
               ON ruleset.world_id = edition.world_id
              AND ruleset.id = edition.ruleset_id
             WHERE edition.world_id = $1 AND edition.id = $2",
        )
        .bind(world_id)
        .bind(edition_id)
        .fetch_optional(self.pool())
        .await?;

        Ok(edition)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::PgPool;

    const WORLD: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AB";
    const COMPETITION: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AD";
    const RULE_SET_V1: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AE";
    const RULE_SET_V2: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AF";
    const RULE_SET_DRAFT: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AG";
    const EDITION: &str = "01JB7Y6Q3M8ZC4R5T9V2K1X0AH";

    fn rules(format: &str) -> Value {
        serde_json::json!({ "format": format })
    }

    fn new_ruleset(id: &str, version: i32, format: &str) -> NewRuleSet {
        NewRuleSet {
            id: id.to_owned(),
            competition_id: COMPETITION.to_owned(),
            version,
            schema_version: 1,
            engine_version: 1,
            rules_json: rules(format),
            rules_hash: format!("hash-{version}"),
        }
    }

    async fn published_rule_set(db: &Database, id: &str, version: i32) -> RuleSet {
        let draft = db
            .create_draft_rule_set(&new_ruleset(id, version, "league"))
            .await
            .unwrap();
        db.publish_rule_set(&draft.id).await.unwrap()
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn create_world_if_missing_is_idempotent(pool: PgPool) {
        let db = Database::from_pool(pool);

        let first = db.create_world_if_missing(WORLD, "Liga MX").await.unwrap();
        assert_eq!(first.id, WORLD);
        assert_eq!(first.name, "Liga MX");
        assert_eq!(first.status, "lobby");

        let second = db
            .create_world_if_missing(WORLD, "Otro nombre")
            .await
            .unwrap();
        assert_eq!(second.id, WORLD);
        assert_eq!(second.name, "Liga MX");
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn draft_rule_set_can_be_created_and_published(pool: PgPool) {
        let db = Database::from_pool(pool);

        let draft = db
            .create_draft_rule_set(&new_ruleset(RULE_SET_V1, 1, "league"))
            .await
            .unwrap();
        assert_eq!(draft.competition_id, COMPETITION);
        assert_eq!(draft.version, 1);
        assert_eq!(draft.status, "draft");
        assert!(draft.published_at.is_none());
        assert_eq!(draft.rules_json["format"].as_str(), Some("league"));

        let published = db.publish_rule_set(&draft.id).await.unwrap();
        assert_eq!(published.status, "published");
        assert!(published.published_at.is_some());

        let err = db.publish_rule_set(&draft.id).await.unwrap_err();
        assert!(matches!(err, DbError::NotFound { .. }));
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn latest_published_rule_set_orders_by_version(pool: PgPool) {
        let db = Database::from_pool(pool);

        assert!(
            db.latest_published_rule_set(COMPETITION)
                .await
                .unwrap()
                .is_none()
        );

        published_rule_set(&db, RULE_SET_V1, 1).await;
        db.create_draft_rule_set(&new_ruleset(RULE_SET_V2, 2, "cup"))
            .await
            .unwrap();

        let latest = db
            .latest_published_rule_set(COMPETITION)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(latest.id, RULE_SET_V1);

        db.publish_rule_set(RULE_SET_V2).await.unwrap();

        let latest = db
            .latest_published_rule_set(COMPETITION)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(latest.id, RULE_SET_V2);
        assert_eq!(latest.version, 2);
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn pinned_rule_set_copies_json_hash_and_versions(pool: PgPool) {
        let db = Database::from_pool(pool);

        db.create_world_if_missing(WORLD, "Liga MX").await.unwrap();
        let source = published_rule_set(&db, RULE_SET_V1, 1).await;

        let pinned_id = db.pin_rule_set_into_world(WORLD, &source.id).await.unwrap();
        assert_eq!(pinned_id.len(), 26);

        let pinned = db
            .load_world_rule_set(WORLD, &pinned_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(pinned.world_id, WORLD);
        assert_eq!(pinned.id, pinned_id);
        assert_eq!(
            pinned.source_rule_set_id.as_deref(),
            Some(source.id.as_str())
        );
        assert_eq!(pinned.rules_json, source.rules_json);
        assert_eq!(pinned.rules_hash, source.rules_hash);
        assert_eq!(pinned.schema_version, source.schema_version);
        assert_eq!(pinned.engine_version, source.engine_version);
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn pinning_a_draft_rule_set_fails(pool: PgPool) {
        let db = Database::from_pool(pool);

        db.create_world_if_missing(WORLD, "Liga MX").await.unwrap();
        let draft = db
            .create_draft_rule_set(&new_ruleset(RULE_SET_DRAFT, 1, "league"))
            .await
            .unwrap();

        let err = db
            .pin_rule_set_into_world(WORLD, &draft.id)
            .await
            .unwrap_err();
        assert!(matches!(err, DbError::NotFound { .. }));
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn competition_edition_is_linked_to_a_pinned_rule_set(pool: PgPool) {
        let db = Database::from_pool(pool);

        db.create_world_if_missing(WORLD, "Liga MX").await.unwrap();
        let source = published_rule_set(&db, RULE_SET_V1, 1).await;
        let pinned_id = db.pin_rule_set_into_world(WORLD, &source.id).await.unwrap();

        let starts_on = NaiveDate::from_ymd_opt(2026, 1, 10).unwrap();
        let ends_on = NaiveDate::from_ymd_opt(2026, 5, 31).unwrap();

        let edition = db
            .create_competition_edition(
                WORLD,
                &NewCompetitionEdition {
                    id: EDITION.to_owned(),
                    competition_id: COMPETITION.to_owned(),
                    name: "Apertura 2026".to_owned(),
                    ruleset_id: pinned_id.clone(),
                    starts_on: Some(starts_on),
                    ends_on: Some(ends_on),
                },
            )
            .await
            .unwrap();

        assert_eq!(edition.world_id, WORLD);
        assert_eq!(edition.id, EDITION);
        assert_eq!(edition.name, "Apertura 2026");
        assert_eq!(edition.ruleset_id, pinned_id);
        assert_eq!(edition.starts_on, Some(starts_on));
        assert_eq!(edition.ends_on, Some(ends_on));
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn edition_loads_with_pinned_rules_and_metadata(pool: PgPool) {
        let db = Database::from_pool(pool);

        db.create_world_if_missing(WORLD, "Liga MX").await.unwrap();
        let source = published_rule_set(&db, RULE_SET_V1, 1).await;
        let pinned_id = db.pin_rule_set_into_world(WORLD, &source.id).await.unwrap();

        db.create_competition_edition(
            WORLD,
            &NewCompetitionEdition {
                id: EDITION.to_owned(),
                competition_id: COMPETITION.to_owned(),
                name: "Apertura 2026".to_owned(),
                ruleset_id: pinned_id.clone(),
                starts_on: None,
                ends_on: None,
            },
        )
        .await
        .unwrap();

        let loaded = db
            .load_competition_edition(WORLD, EDITION)
            .await
            .unwrap()
            .unwrap();

        assert_eq!(loaded.id, EDITION);
        assert_eq!(loaded.competition_id, COMPETITION);
        assert_eq!(loaded.name, "Apertura 2026");
        assert_eq!(loaded.ruleset_id, pinned_id);
        assert_eq!(loaded.rules_json["format"].as_str(), Some("league"));
        assert_eq!(loaded.rules_hash, source.rules_hash);
        assert_eq!(loaded.schema_version, source.schema_version);
        assert_eq!(loaded.engine_version, source.engine_version);
        assert_eq!(
            loaded.source_rule_set_id.as_deref(),
            Some(source.id.as_str())
        );
        assert!(loaded.starts_on.is_none());

        assert!(
            db.load_competition_edition(WORLD, "01JB7Y6Q3M8ZC4R5T9V2K1X0ZZ")
                .await
                .unwrap()
                .is_none()
        );
    }
}
