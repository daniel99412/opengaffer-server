-- OpenGaffer club tactics and starting lineups.
--
-- One saved lineup per club in a world. `lineup_json` stores the ordered
-- eleven as objects `{player_id, player_name, position}`; name and position
-- are captured at save time so a read never depends on the current roster.
-- The match engine re-validates the ids against active contracts before using
-- them, so a stale lineup can never field a player who left the club.
--
-- Keying by (world_id, club_id) lets every club keep its own plan and makes a
-- tactics read a single primary-key lookup.

CREATE TABLE world.club_tactics (
    world_id    CHAR(26) NOT NULL REFERENCES control.worlds (id) ON DELETE CASCADE,
    club_id     CHAR(26) NOT NULL,
    formation   TEXT NOT NULL
        CHECK (formation IN ('4-4-2', '4-3-3', '3-5-2', '4-2-3-1', '5-3-2')),
    lineup_json JSONB NOT NULL,
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (world_id, club_id),
    FOREIGN KEY (world_id, club_id) REFERENCES world.clubs (world_id, id) ON DELETE CASCADE
);
