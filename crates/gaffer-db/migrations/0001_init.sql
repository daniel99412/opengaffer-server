-- OpenGaffer initial schema.
--
-- One PostgreSQL database with three schemas:
--   control  → users, sessions, worlds, leases (expanded later)
--   catalog  → immutable reference data and versioned rule sets
--   world    → per-world mutable state, keyed by world_id

CREATE SCHEMA IF NOT EXISTS control;
CREATE SCHEMA IF NOT EXISTS catalog;
CREATE SCHEMA IF NOT EXISTS world;

-- ── control ────────────────────────────────────────────────────────────────

CREATE TABLE control.worlds (
    id          CHAR(26) PRIMARY KEY,
    name        TEXT NOT NULL,
    status      TEXT NOT NULL CHECK (status IN ('lobby', 'running', 'paused', 'finished')),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- ── catalog ────────────────────────────────────────────────────────────────

CREATE TABLE catalog.rule_sets (
    id              CHAR(26) PRIMARY KEY,
    competition_id  CHAR(26) NOT NULL,
    version         INTEGER NOT NULL CHECK (version > 0),
    schema_version  INTEGER NOT NULL CHECK (schema_version > 0),
    engine_version  INTEGER NOT NULL CHECK (engine_version > 0),
    rules_json      JSONB NOT NULL,
    rules_hash      TEXT NOT NULL,
    status          TEXT NOT NULL CHECK (status IN ('draft', 'published', 'archived')),
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    published_at    TIMESTAMPTZ,
    UNIQUE (competition_id, version)
);

CREATE INDEX rule_sets_competition_status_idx
    ON catalog.rule_sets (competition_id, status);

-- ── world ──────────────────────────────────────────────────────────────────

CREATE TABLE world.world_rule_sets (
    world_id         CHAR(26) NOT NULL REFERENCES control.worlds (id) ON DELETE CASCADE,
    id               CHAR(26) NOT NULL,
    source_rule_set_id CHAR(26),
    rules_json       JSONB NOT NULL,
    rules_hash       TEXT NOT NULL,
    schema_version   INTEGER NOT NULL CHECK (schema_version > 0),
    engine_version   INTEGER NOT NULL CHECK (engine_version > 0),
    created_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (world_id, id)
);

CREATE TABLE world.competition_editions (
    world_id        CHAR(26) NOT NULL REFERENCES control.worlds (id) ON DELETE CASCADE,
    id              CHAR(26) NOT NULL,
    competition_id  CHAR(26) NOT NULL,
    name            TEXT NOT NULL,
    ruleset_id      CHAR(26) NOT NULL,
    starts_on       DATE,
    ends_on         DATE,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (world_id, id),
    FOREIGN KEY (world_id, ruleset_id)
        REFERENCES world.world_rule_sets (world_id, id)
);

CREATE INDEX competition_editions_competition_idx
    ON world.competition_editions (world_id, competition_id);

CREATE TABLE world.commands (
    world_id    CHAR(26) NOT NULL REFERENCES control.worlds (id) ON DELETE CASCADE,
    command_id  CHAR(26) NOT NULL,
    response    JSONB NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (world_id, command_id)
);

CREATE TABLE world.events (
    world_id    CHAR(26) NOT NULL REFERENCES control.worlds (id) ON DELETE CASCADE,
    seq         BIGINT NOT NULL CHECK (seq >= 0),
    event_id    CHAR(26) NOT NULL,
    payload     JSONB NOT NULL,
    prev_hash   TEXT NOT NULL,
    hash        TEXT NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (world_id, seq),
    UNIQUE (world_id, event_id)
);

CREATE INDEX events_world_created_idx
    ON world.events (world_id, created_at);

CREATE TABLE world.snapshots (
    world_id      CHAR(26) NOT NULL REFERENCES control.worlds (id) ON DELETE CASCADE,
    seq           BIGINT NOT NULL CHECK (seq >= 0),
    state         BYTEA NOT NULL,
    state_digest  TEXT NOT NULL,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (world_id, seq)
);
