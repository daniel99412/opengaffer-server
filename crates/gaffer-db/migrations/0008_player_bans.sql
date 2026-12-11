-- OpenGaffer disciplinary state: season card totals and match bans.
--
-- `world.player_card_totals` accumulates the yellow and red cards a player has
-- picked up across a season. `world.player_bans` holds the matches a player
-- must still miss; a row only exists while `matches_remaining > 0`.
--
-- Both tables are keyed by `(world_id, season_id, player_id)`: discipline only
-- counts inside the season it happened in, and a new season starts clean.
-- Totals and bans are derived exclusively from the stored match reports, so
-- replaying a round stays deterministic.

CREATE TABLE world.player_card_totals (
    world_id   CHAR(26) NOT NULL REFERENCES control.worlds (id) ON DELETE CASCADE,
    season_id  CHAR(26) NOT NULL,
    player_id  CHAR(26) NOT NULL,
    yellows    INTEGER NOT NULL DEFAULT 0 CHECK (yellows >= 0),
    reds       INTEGER NOT NULL DEFAULT 0 CHECK (reds >= 0),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (world_id, season_id, player_id),
    FOREIGN KEY (world_id, season_id) REFERENCES world.seasons (world_id, id) ON DELETE CASCADE,
    FOREIGN KEY (world_id, player_id) REFERENCES world.players (world_id, id) ON DELETE CASCADE
);

CREATE INDEX player_card_totals_world_season_idx
    ON world.player_card_totals (world_id, season_id);

CREATE TABLE world.player_bans (
    world_id          CHAR(26) NOT NULL REFERENCES control.worlds (id) ON DELETE CASCADE,
    season_id         CHAR(26) NOT NULL,
    player_id         CHAR(26) NOT NULL,
    matches_remaining INTEGER NOT NULL CHECK (matches_remaining > 0),
    reason            TEXT NOT NULL,
    created_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (world_id, season_id, player_id),
    FOREIGN KEY (world_id, season_id) REFERENCES world.seasons (world_id, id) ON DELETE CASCADE,
    FOREIGN KEY (world_id, player_id) REFERENCES world.players (world_id, id) ON DELETE CASCADE
);

CREATE INDEX player_bans_world_season_idx
    ON world.player_bans (world_id, season_id);
