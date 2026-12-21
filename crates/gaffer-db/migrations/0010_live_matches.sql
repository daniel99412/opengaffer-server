-- Live, interactively managed matches.
--
-- A row exists only while a fixture is paused between halves under human
-- management. The complete resumable state (lineups, bench, score, discipline,
-- first-half report and tactics) lives in `state_json` so the server can finish
-- the match without rebuilding anything from the world tables. Finishing a
-- match moves the result to `world.match_results` and deletes the row.
--
-- Rows cascade with their world and fixture: a deleted world or fixture can
-- never leave an orphaned live match behind.

CREATE TABLE world.live_matches (
    world_id    CHAR(26) NOT NULL REFERENCES control.worlds (id) ON DELETE CASCADE,
    fixture_id  CHAR(26) NOT NULL,
    state_json  JSONB NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (world_id, fixture_id),
    FOREIGN KEY (world_id, fixture_id)
        REFERENCES world.fixtures (world_id, id) ON DELETE CASCADE
);

CREATE INDEX live_matches_world_updated_idx
    ON world.live_matches (world_id, updated_at);
