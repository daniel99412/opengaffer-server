-- OpenGaffer club money ledger.
--
-- `world.club_ledger` is an append-only, per-club record of every money
-- movement: matchday gates, wages, transfer fees, end-of-season prizes and
-- miscellaneous entries. `amount_cents` is signed (income positive, expense
-- negative) so summing a club's rows produces its net cash flow. The transfer
-- budget (`world.clubs.budget_cents`) stays the authoritative balance; ledger
-- rows explain how it moved and never replace it.
--
-- Row ids are deterministic ULIDs derived from world/fixture/club/kind/content
-- (see `gaffer_db::ledger_entry_id`), so replaying the same round or signing
-- produces the same ids and content instead of depending on wall-clock time.
-- `created_at` is still wall-clock for display ordering; totals never depend on
-- it.
--
-- A ledger row is scoped to a world, a club and a season. `fixture_id` is
-- optional: matchday gates point at the fixture that generated them, while
-- wages, transfers and prizes do not. Every child reference cascades so a
-- deleted world, club, season or fixture never leaves orphan money rows.
--
-- Budgets may now go negative: `world.advance` applies the net of gates minus
-- wages to `budget_cents` and must not clamp it. The old `budget_cents >= 0`
-- check is dropped accordingly.

ALTER TABLE world.clubs DROP CONSTRAINT IF EXISTS clubs_budget_cents_check;

CREATE TABLE world.club_ledger (
    world_id     CHAR(26) NOT NULL REFERENCES control.worlds (id) ON DELETE CASCADE,
    id           CHAR(26) NOT NULL,
    club_id      CHAR(26) NOT NULL,
    season_id    CHAR(26) NOT NULL,
    entry_kind   TEXT NOT NULL
        CHECK (entry_kind IN ('matchday', 'wages', 'transfer', 'prize', 'other')),
    amount_cents BIGINT NOT NULL,
    fixture_id   CHAR(26),
    description  TEXT NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (world_id, id),
    FOREIGN KEY (world_id, club_id) REFERENCES world.clubs (world_id, id) ON DELETE CASCADE,
    FOREIGN KEY (world_id, season_id) REFERENCES world.seasons (world_id, id) ON DELETE CASCADE,
    FOREIGN KEY (world_id, fixture_id) REFERENCES world.fixtures (world_id, id) ON DELETE CASCADE
);

CREATE INDEX club_ledger_world_club_created_idx
    ON world.club_ledger (world_id, club_id, created_at);

CREATE INDEX club_ledger_world_club_season_idx
    ON world.club_ledger (world_id, club_id, season_id);
