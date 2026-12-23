-- SPDX-License-Identifier: GPL-3.0-or-later
-- The game with the user's own side lines, once they have added any. `pgn`
-- keeps the game as it was imported, which reports and reviews go by.

ALTER TABLE games ADD COLUMN edited_pgn TEXT;
