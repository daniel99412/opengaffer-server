-- OpenGaffer weekly training / development cycle.
--
-- `world.train` runs one development cycle per (world, season, week). The week
-- is the number of distinct matchdays that already have results, so a cycle is
-- idempotent per played week. `training_sessions` keeps the aggregate per
-- cycle and doubles as the idempotency key; `player_progress` keeps one audit
-- row per active player with the ability/potential before and after the cycle.
--
-- Both tables cascade from the season (through `training_sessions`) and from
-- their world, so deleting a season or a world never leaves orphan history.

CREATE TABLE world.training_sessions (
    world_id   CHAR(26) NOT NULL REFERENCES control.worlds (id) ON DELETE CASCADE,
    season_id  CHAR(26) NOT NULL,
    week       INTEGER NOT NULL CHECK (week >= 1),
    players    INTEGER NOT NULL CHECK (players >= 0),
    improved   INTEGER NOT NULL CHECK (improved >= 0),
    declined   INTEGER NOT NULL CHECK (declined >= 0),
    unchanged  INTEGER NOT NULL CHECK (unchanged >= 0),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (world_id, season_id, week),
    FOREIGN KEY (world_id, season_id) REFERENCES world.seasons (world_id, id) ON DELETE CASCADE
);

CREATE TABLE world.player_progress (
    world_id      CHAR(26) NOT NULL REFERENCES control.worlds (id) ON DELETE CASCADE,
    season_id     CHAR(26) NOT NULL,
    week          INTEGER NOT NULL CHECK (week >= 1),
    player_id     CHAR(26) NOT NULL,
    club_id       CHAR(26) NOT NULL,
    old_ability   SMALLINT NOT NULL CHECK (old_ability BETWEEN 1 AND 100),
    new_ability   SMALLINT NOT NULL CHECK (new_ability BETWEEN 1 AND 100),
    old_potential SMALLINT NOT NULL CHECK (old_potential BETWEEN 1 AND 100),
    new_potential SMALLINT NOT NULL CHECK (new_potential BETWEEN 1 AND 100),
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (world_id, season_id, week, player_id),
    FOREIGN KEY (world_id, season_id, week)
        REFERENCES world.training_sessions (world_id, season_id, week) ON DELETE CASCADE,
    FOREIGN KEY (world_id, player_id) REFERENCES world.players (world_id, id) ON DELETE CASCADE,
    FOREIGN KEY (world_id, club_id) REFERENCES world.clubs (world_id, id)
);

CREATE INDEX player_progress_world_player_idx
    ON world.player_progress (world_id, player_id);
