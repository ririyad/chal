-- SPDX-License-Identifier: GPL-3.0-or-later
-- Synced games the user removed, so that the next sync does not bring them
-- back.

CREATE TABLE removed_games (
    source     TEXT NOT NULL,
    source_id  TEXT NOT NULL,
    PRIMARY KEY (source, source_id)
) WITHOUT ROWID;

-- When each account was last synced to the end, in Unix seconds.
CREATE TABLE synced_accounts (
    source     TEXT    NOT NULL,
    username   TEXT    NOT NULL,
    synced_at  INTEGER NOT NULL,
    PRIMARY KEY (source, username)
) WITHOUT ROWID;

-- Lichess writes correspondence time controls as "3 days per move". Same
-- rule as `Speed::from_time_control`.
UPDATE games SET speed = 'correspondence' WHERE time_control LIKE '%per move';
