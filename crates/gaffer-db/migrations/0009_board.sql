-- Per-club, per-season board objectives.
--
-- The board of every club sets one expectation for the season (title, top4,
-- top8 or survive) plus a target position and a confidence in `0..=100`.
-- Confidence carries between seasons: a met objective raises it, a failed one
-- lowers it. Rows cascade with their world, season and club.

CREATE TABLE world.board_objectives (
    world_id        CHAR(26) NOT NULL REFERENCES control.worlds (id) ON DELETE CASCADE,
    season_id       CHAR(26) NOT NULL,
    club_id         CHAR(26) NOT NULL,
    expectation     TEXT NOT NULL
        CHECK (expectation IN ('title', 'top4', 'top8', 'survive')),
    target_position INTEGER NOT NULL CHECK (target_position >= 1),
    confidence      INTEGER NOT NULL CHECK (confidence BETWEEN 0 AND 100),
    status          TEXT NOT NULL
        CHECK (status IN ('pending', 'met', 'failed')),
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (world_id, season_id, club_id),
    FOREIGN KEY (world_id, season_id)
        REFERENCES world.seasons (world_id, id) ON DELETE CASCADE,
    FOREIGN KEY (world_id, club_id)
        REFERENCES world.clubs (world_id, id) ON DELETE CASCADE
);

CREATE INDEX board_objectives_world_club_idx
    ON world.board_objectives (world_id, club_id);
