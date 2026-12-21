-- Account-owned club seats.
--
-- Seats were tied to a 24h login session, so a manager lost their club when the
-- session expired or was revoked. Ownership now belongs to the account:
-- `manager_account_id` is the source of truth and `manager_session_id` stays
-- for compatibility/display, updated to the session that claimed the seat.

ALTER TABLE world.seats
    ADD COLUMN manager_account_id CHAR(26)
        REFERENCES control.accounts (id) ON DELETE SET NULL;

-- Backfill existing human seats from the account that owned their session.
UPDATE world.seats s
SET manager_account_id = ses.account_id
FROM control.sessions ses
WHERE s.manager_session_id = ses.id
  AND s.manager_account_id IS NULL;

CREATE INDEX seats_manager_account_idx
    ON world.seats (manager_account_id)
    WHERE manager_account_id IS NOT NULL;
