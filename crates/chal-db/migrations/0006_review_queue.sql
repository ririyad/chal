-- Games waiting to be reviewed one after another. AUTOINCREMENT never gives
-- a place twice, so a run cannot mistake a game added under a removed game's
-- id for the one it is reviewing.
CREATE TABLE review_queue (
    place   INTEGER PRIMARY KEY AUTOINCREMENT,
    game_id INTEGER NOT NULL UNIQUE REFERENCES games (id) ON DELETE CASCADE,
    -- Why the game could not be reviewed; NULL while it waits.
    problem TEXT
);
