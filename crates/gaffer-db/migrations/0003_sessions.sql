-- OpenGaffer multiplayer and session persistence.
--
-- Accounts, login sessions, invites and per-world lease coordination live in
-- `control`. Seat ownership lives in `world` next to the clubs it refers to so a
-- seat can never point at a club from another world. Every table cascades from
-- `control.worlds` (directly or through `world.clubs`).

-- ── accounts ───────────────────────────────────────────────────────────────

CREATE TABLE control.accounts (
    id            CHAR(26) PRIMARY KEY,
    email         TEXT NOT NULL UNIQUE,
    display_name  TEXT NOT NULL,
    password_hash TEXT NOT NULL,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- ── sessions ───────────────────────────────────────────────────────────────

CREATE TABLE control.sessions (
    id         CHAR(26) PRIMARY KEY,
    account_id CHAR(26) NOT NULL REFERENCES control.accounts (id) ON DELETE CASCADE,
    token_hash TEXT NOT NULL UNIQUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL,
    revoked_at TIMESTAMPTZ,
    CHECK (expires_at > created_at)
);

CREATE INDEX sessions_account_idx ON control.sessions (account_id);

-- ── invites ────────────────────────────────────────────────────────────────

CREATE TABLE control.invites (
    id         CHAR(26) PRIMARY KEY,
    world_id   CHAR(26) NOT NULL REFERENCES control.worlds (id) ON DELETE CASCADE,
    code_hash  TEXT NOT NULL UNIQUE,
    role       TEXT NOT NULL,
    max_uses   INTEGER NOT NULL CHECK (max_uses >= 1),
    uses       INTEGER NOT NULL DEFAULT 0 CHECK (uses >= 0),
    expires_at TIMESTAMPTZ NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK (uses <= max_uses),
    CHECK (expires_at > created_at)
);

CREATE INDEX invites_world_idx ON control.invites (world_id);

-- ── seats ──────────────────────────────────────────────────────────────────

CREATE TABLE world.seats (
    world_id           CHAR(26) NOT NULL REFERENCES control.worlds (id) ON DELETE CASCADE,
    club_id            CHAR(26) NOT NULL,
    manager_session_id CHAR(26) REFERENCES control.sessions (id) ON DELETE SET NULL,
    status             TEXT NOT NULL DEFAULT 'ai'
        CHECK (status IN ('ai', 'human', 'reserved')),
    claimed_at         TIMESTAMPTZ,
    version            BIGINT NOT NULL DEFAULT 1 CHECK (version >= 1),
    PRIMARY KEY (world_id, club_id),
    FOREIGN KEY (world_id, club_id) REFERENCES world.clubs (world_id, id) ON DELETE CASCADE
);

CREATE INDEX seats_world_status_idx ON world.seats (world_id, status);

-- ── world leases ───────────────────────────────────────────────────────────
--
-- At most one live "who may mutate this world" lease per world. `epoch` fences
-- out stale writers: every successful acquire/renew bumps it.

CREATE TABLE control.world_leases (
    world_id         CHAR(26) PRIMARY KEY REFERENCES control.worlds (id) ON DELETE CASCADE,
    owner_session_id CHAR(26) NOT NULL REFERENCES control.sessions (id) ON DELETE CASCADE,
    epoch            BIGINT NOT NULL DEFAULT 1 CHECK (epoch >= 1),
    expires_at       TIMESTAMPTZ NOT NULL,
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX world_leases_expiry_idx ON control.world_leases (expires_at);
