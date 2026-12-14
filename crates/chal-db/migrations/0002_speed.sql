-- SPDX-License-Identifier: GPL-3.0-or-later
-- A game's speed (bullet, blitz, rapid, classical, correspondence) from its
-- TimeControl tag, for filtering. Same rule as `Speed::from_time_control`:
-- base seconds plus 40 times the increment, as Lichess estimates it.

ALTER TABLE games ADD COLUMN speed TEXT NOT NULL DEFAULT '';

UPDATE games SET speed = (
    WITH parts AS (
        SELECT
            instr(time_control, '+') AS plus,
            time_control AS tc
    ),
    seconds AS (
        SELECT CASE
            WHEN plus > 0 THEN CAST(substr(tc, 1, plus - 1) AS INTEGER)
                + 40 * CAST(substr(tc, plus + 1) AS INTEGER)
            ELSE CAST(tc AS INTEGER)
        END AS estimate, tc
        FROM parts
    )
    SELECT CASE
        WHEN tc LIKE '%/%' THEN 'correspondence'
        WHEN tc = '' OR tc GLOB '*[^0-9+]*' THEN ''
        WHEN estimate < 180 THEN 'bullet'
        WHEN estimate < 480 THEN 'blitz'
        WHEN estimate < 1500 THEN 'rapid'
        ELSE 'classical'
    END
    FROM seconds
);

CREATE INDEX games_speed ON games (speed);
