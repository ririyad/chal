-- SPDX-License-Identifier: GPL-3.0-or-later
-- The engine's score for the second-best move of each reviewed position
-- (MultiPV 2), so a review can tell when the move played was the only good
-- one ("Great"). From White's side, like score_cp and score_mate.

ALTER TABLE analyses ADD COLUMN second_cp INTEGER;
ALTER TABLE analyses ADD COLUMN second_mate INTEGER;
