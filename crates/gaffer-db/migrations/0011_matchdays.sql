-- Active world matchday.
--
-- A world has at most one matchday in progress at a time. The row records which
-- league round is open so the server knows to block `world.advance` and to close
-- the round (simulating AI fixtures, rebuilding standings and settling
-- discipline, injuries and finances) once the last live match finishes.
--
-- The row is deleted when the matchday closes. It cascades with its world and
-- season so a deleted world or season can never leave an orphaned matchday.

CREATE TABLE world.matchdays (
    world_id   CHAR(26) PRIMARY KEY REFERENCES control.worlds (id) ON DELETE CASCADE,
    season_id  CHAR(26) NOT NULL,
    "round"    INTEGER NOT NULL CHECK ("round" >= 0),
    started_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    FOREIGN KEY (world_id, season_id)
        REFERENCES world.seasons (world_id, id) ON DELETE CASCADE
);
