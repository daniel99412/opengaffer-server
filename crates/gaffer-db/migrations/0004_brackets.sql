-- OpenGaffer Liguilla brackets.
--
-- A season's bracket is one JSONB document instead of normalized ties/legs.
-- The bracket is written once when the season finishes and always read as a
-- whole, so a document keeps the engine's authoritative shape (rounds, ties,
-- legs, aggregate, penalties, winners and champion) without a join per tie.
-- Keying by (world_id, season_id) lets every season keep its own bracket and
-- makes the read of a live bracket a single primary-key lookup.

CREATE TABLE world.season_brackets (
    world_id     CHAR(26) NOT NULL REFERENCES control.worlds (id) ON DELETE CASCADE,
    season_id    CHAR(26) NOT NULL,
    bracket_json JSONB NOT NULL,
    digest       TEXT NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (world_id, season_id),
    FOREIGN KEY (world_id, season_id) REFERENCES world.seasons (world_id, id) ON DELETE CASCADE
);
