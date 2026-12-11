//! Embedded migration runner tests.
//!
//! These tests need `DATABASE_URL` pointing at a PostgreSQL role that can
//! create scratch databases, the same requirement as the other integration
//! tests in this crate.

use gaffer_db::{embedded_migrator, run_embedded_migrations};
use sqlx::PgPool;

#[test]
fn embedded_migrator_contains_migrations_0001_to_0008() {
    let migrator = embedded_migrator();

    for version in 1..=8 {
        assert!(
            migrator.version_exists(version),
            "embedded migrator is missing version {version}"
        );
    }

    assert!(
        migrator.iter().count() >= 8,
        "embedded migrator has {} migrations",
        migrator.iter().count()
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn already_migrated_database_is_a_noop(pool: PgPool) {
    let applied = run_embedded_migrations(&pool)
        .await
        .expect("running the embedded migrator on a migrated database must succeed");

    assert_eq!(applied, 0, "an already-migrated database applies nothing");
}

// `migrations = false`: `sqlx::test` hands us a fresh, empty database.
#[sqlx::test(migrations = false)]
async fn empty_database_applies_every_embedded_migration(pool: PgPool) {
    let applied = run_embedded_migrations(&pool)
        .await
        .expect("running the embedded migrator on an empty database must succeed");

    assert_eq!(
        applied as usize,
        embedded_migrator().iter().count(),
        "a fresh database applies every embedded migration"
    );

    // A second run is a no-op.
    let again = run_embedded_migrations(&pool).await.unwrap();
    assert_eq!(again, 0);
}
