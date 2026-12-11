-- OpenGaffer persistent game state.
--
-- Every table lives in the `world` schema and is keyed by `world_id`. Composite
-- primary/foreign keys include `world_id` so a world can never reference rows
-- owned by another world. All tables cascade from `control.worlds`.

-- ── clubs ──────────────────────────────────────────────────────────────────

CREATE TABLE world.clubs (
    world_id           CHAR(26) NOT NULL REFERENCES control.worlds (id) ON DELETE CASCADE,
    id                 CHAR(26) NOT NULL,
    name               TEXT NOT NULL,
    short_name         TEXT NOT NULL,
    budget_cents       BIGINT NOT NULL CHECK (budget_cents >= 0),
    wage_budget_cents  BIGINT NOT NULL CHECK (wage_budget_cents >= 0),
    reputation         INTEGER NOT NULL DEFAULT 0,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (world_id, id)
);

CREATE INDEX clubs_world_name_idx ON world.clubs (world_id, name);

-- ── players ────────────────────────────────────────────────────────────────

CREATE TABLE world.players (
    world_id   CHAR(26) NOT NULL REFERENCES control.worlds (id) ON DELETE CASCADE,
    id         CHAR(26) NOT NULL,
    name       TEXT NOT NULL,
    birth_date DATE NOT NULL,
    "position" TEXT NOT NULL
        CHECK ("position" IN ('goalkeeper', 'defender', 'midfielder', 'forward')),
    ability    SMALLINT NOT NULL CHECK (ability BETWEEN 1 AND 100),
    potential  SMALLINT NOT NULL CHECK (potential BETWEEN 1 AND 100),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (world_id, id)
);

CREATE INDEX players_world_name_idx ON world.players (world_id, name);

-- ── contracts ──────────────────────────────────────────────────────────────

CREATE TABLE world.contracts (
    world_id        CHAR(26) NOT NULL REFERENCES control.worlds (id) ON DELETE CASCADE,
    id              CHAR(26) NOT NULL,
    player_id       CHAR(26) NOT NULL,
    club_id         CHAR(26) NOT NULL,
    wage_cents      BIGINT NOT NULL CHECK (wage_cents >= 0),
    years_remaining SMALLINT NOT NULL CHECK (years_remaining >= 0),
    signed_on       DATE NOT NULL,
    expires_on      DATE NOT NULL,
    active          BOOLEAN NOT NULL DEFAULT TRUE,
    PRIMARY KEY (world_id, id),
    CHECK (expires_on >= signed_on),
    FOREIGN KEY (world_id, player_id) REFERENCES world.players (world_id, id) ON DELETE CASCADE,
    FOREIGN KEY (world_id, club_id) REFERENCES world.clubs (world_id, id) ON DELETE CASCADE
);

CREATE INDEX contracts_world_club_active_idx
    ON world.contracts (world_id, club_id, active);
CREATE INDEX contracts_world_player_idx
    ON world.contracts (world_id, player_id);

-- ── seasons ────────────────────────────────────────────────────────────────

CREATE TABLE world.seasons (
    world_id       CHAR(26) NOT NULL REFERENCES control.worlds (id) ON DELETE CASCADE,
    id             CHAR(26) NOT NULL,
    competition_id CHAR(26) NOT NULL,
    edition_id     CHAR(26),
    name           TEXT NOT NULL,
    status         TEXT NOT NULL,
    seed           BIGINT NOT NULL,
    starts_on      DATE NOT NULL,
    ends_on        DATE NOT NULL,
    PRIMARY KEY (world_id, id),
    CHECK (ends_on >= starts_on),
    FOREIGN KEY (world_id, edition_id)
        REFERENCES world.competition_editions (world_id, id) ON DELETE SET NULL
);

CREATE INDEX seasons_world_competition_idx
    ON world.seasons (world_id, competition_id);

-- ── fixtures ───────────────────────────────────────────────────────────────

CREATE TABLE world.fixtures (
    world_id     CHAR(26) NOT NULL REFERENCES control.worlds (id) ON DELETE CASCADE,
    id           CHAR(26) NOT NULL,
    season_id    CHAR(26) NOT NULL,
    "round"      INTEGER NOT NULL CHECK ("round" >= 0),
    leg          SMALLINT NOT NULL CHECK (leg >= 1),
    home_club_id CHAR(26) NOT NULL,
    away_club_id CHAR(26) NOT NULL,
    match_date   DATE NOT NULL,
    status       TEXT NOT NULL,
    PRIMARY KEY (world_id, id),
    CHECK (home_club_id <> away_club_id),
    FOREIGN KEY (world_id, season_id) REFERENCES world.seasons (world_id, id) ON DELETE CASCADE,
    FOREIGN KEY (world_id, home_club_id) REFERENCES world.clubs (world_id, id),
    FOREIGN KEY (world_id, away_club_id) REFERENCES world.clubs (world_id, id)
);

CREATE INDEX fixtures_world_season_round_idx
    ON world.fixtures (world_id, season_id, "round", leg);
CREATE INDEX fixtures_world_home_club_idx
    ON world.fixtures (world_id, home_club_id);
CREATE INDEX fixtures_world_away_club_idx
    ON world.fixtures (world_id, away_club_id);

-- ── match results ──────────────────────────────────────────────────────────

CREATE TABLE world.match_results (
    world_id   CHAR(26) NOT NULL REFERENCES control.worlds (id) ON DELETE CASCADE,
    fixture_id CHAR(26) NOT NULL,
    home_goals SMALLINT NOT NULL CHECK (home_goals >= 0),
    away_goals SMALLINT NOT NULL CHECK (away_goals >= 0),
    report_json JSONB NOT NULL,
    digest     TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (world_id, fixture_id),
    FOREIGN KEY (world_id, fixture_id) REFERENCES world.fixtures (world_id, id) ON DELETE CASCADE
);

-- ── transfers ──────────────────────────────────────────────────────────────

CREATE TABLE world.transfers (
    world_id     CHAR(26) NOT NULL REFERENCES control.worlds (id) ON DELETE CASCADE,
    id           CHAR(26) NOT NULL,
    season_id    CHAR(26) NOT NULL,
    player_id    CHAR(26) NOT NULL,
    from_club_id CHAR(26),
    to_club_id   CHAR(26) NOT NULL,
    fee_cents    BIGINT NOT NULL CHECK (fee_cents >= 0),
    wage_cents   BIGINT NOT NULL CHECK (wage_cents >= 0),
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (world_id, id),
    FOREIGN KEY (world_id, season_id) REFERENCES world.seasons (world_id, id) ON DELETE CASCADE,
    FOREIGN KEY (world_id, player_id) REFERENCES world.players (world_id, id) ON DELETE CASCADE,
    FOREIGN KEY (world_id, from_club_id) REFERENCES world.clubs (world_id, id),
    FOREIGN KEY (world_id, to_club_id) REFERENCES world.clubs (world_id, id)
);

CREATE INDEX transfers_world_season_idx
    ON world.transfers (world_id, season_id);
CREATE INDEX transfers_world_player_idx
    ON world.transfers (world_id, player_id);

-- ── standings ──────────────────────────────────────────────────────────────

CREATE TABLE world.standings (
    world_id      CHAR(26) NOT NULL REFERENCES control.worlds (id) ON DELETE CASCADE,
    season_id     CHAR(26) NOT NULL,
    club_id       CHAR(26) NOT NULL,
    played        INTEGER NOT NULL CHECK (played >= 0),
    won           INTEGER NOT NULL CHECK (won >= 0),
    drawn         INTEGER NOT NULL CHECK (drawn >= 0),
    lost          INTEGER NOT NULL CHECK (lost >= 0),
    goals_for     INTEGER NOT NULL CHECK (goals_for >= 0),
    goals_against INTEGER NOT NULL CHECK (goals_against >= 0),
    points        INTEGER NOT NULL CHECK (points >= 0),
    "position"    INTEGER NOT NULL CHECK ("position" >= 1),
    PRIMARY KEY (world_id, season_id, club_id),
    FOREIGN KEY (world_id, season_id) REFERENCES world.seasons (world_id, id) ON DELETE CASCADE,
    FOREIGN KEY (world_id, club_id) REFERENCES world.clubs (world_id, id) ON DELETE CASCADE
);

CREATE INDEX standings_world_season_position_idx
    ON world.standings (world_id, season_id, "position");

-- ── player availability ────────────────────────────────────────────────────

CREATE TABLE world.player_availability (
    world_id          CHAR(26) NOT NULL REFERENCES control.worlds (id) ON DELETE CASCADE,
    id                CHAR(26) NOT NULL,
    player_id         CHAR(26) NOT NULL,
    kind              TEXT NOT NULL CHECK (kind IN ('injury', 'suspension')),
    reason            TEXT NOT NULL,
    matches_remaining SMALLINT NOT NULL CHECK (matches_remaining >= 0),
    created_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (world_id, id),
    UNIQUE (world_id, player_id, kind),
    FOREIGN KEY (world_id, player_id) REFERENCES world.players (world_id, id) ON DELETE CASCADE
);

CREATE INDEX player_availability_world_player_idx
    ON world.player_availability (world_id, player_id);
