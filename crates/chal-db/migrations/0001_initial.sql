-- SPDX-License-Identifier: GPL-3.0-or-later
-- The first schema: games, the position index, stored analyses and sync state.

CREATE TABLE games (
    id            INTEGER PRIMARY KEY,
    source        TEXT    NOT NULL CHECK (source IN ('pgn', 'lichess', 'chesscom')),
    source_id     TEXT,
    white         TEXT    NOT NULL DEFAULT '',
    black         TEXT    NOT NULL DEFAULT '',
    white_elo     INTEGER,
    black_elo     INTEGER,
    result        TEXT    NOT NULL DEFAULT '*',
    date          TEXT    NOT NULL DEFAULT '',
    event         TEXT    NOT NULL DEFAULT '',
    site          TEXT    NOT NULL DEFAULT '',
    round         TEXT    NOT NULL DEFAULT '',
    eco           TEXT    NOT NULL DEFAULT '',
    opening       TEXT    NOT NULL DEFAULT '',
    time_control  TEXT    NOT NULL DEFAULT '',
    termination   TEXT    NOT NULL DEFAULT '',
    ply_count     INTEGER NOT NULL DEFAULT 0,
    pgn           TEXT    NOT NULL,
    imported_at   INTEGER NOT NULL,
    content_hash  TEXT    NOT NULL UNIQUE
);

CREATE UNIQUE INDEX games_source_id ON games (source, source_id) WHERE source_id IS NOT NULL;
CREATE INDEX games_white ON games (white COLLATE NOCASE);
CREATE INDEX games_black ON games (black COLLATE NOCASE);
CREATE INDEX games_date ON games (date);
CREATE INDEX games_eco ON games (eco);

CREATE TABLE positions (
    zobrist    INTEGER NOT NULL,
    game_id    INTEGER NOT NULL REFERENCES games (id) ON DELETE CASCADE,
    ply        INTEGER NOT NULL,
    next_move  TEXT
);

CREATE INDEX positions_zobrist ON positions (zobrist);
CREATE INDEX positions_game ON positions (game_id);

CREATE TABLE analyses (
    game_id         INTEGER NOT NULL REFERENCES games (id) ON DELETE CASCADE,
    ply             INTEGER NOT NULL,
    engine_id       TEXT    NOT NULL,
    depth           INTEGER NOT NULL,
    score_cp        INTEGER,
    score_mate      INTEGER,
    best_move       TEXT,
    pv              TEXT,
    classification  TEXT,
    explanation     TEXT,
    PRIMARY KEY (game_id, ply)
);

CREATE TABLE sync_state (
    source          TEXT    NOT NULL,
    username        TEXT    NOT NULL,
    last_game_time  INTEGER NOT NULL,
    PRIMARY KEY (source, username)
);
