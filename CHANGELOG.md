# Changelog

Each section is used as the notes of the GitHub release with the same version: the Release workflow copies it into the release when the release is published.

## 0.2.0 (2026-12-14)

The first preview build of Chal, a free and open-source chess database and analysis app. It opens PGN files, analyses positions with Stockfish and reviews whole games with plain-English explanations of every move.

### Board

- Move pieces by clicking or dragging; only legal moves are allowed, with hints for where the selected piece can go.
- Pieces slide smoothly between squares, as on chess.com.
- Promotion picker, check and last-move highlights, coordinates.
- Flip the board with the Flip button or the F key.

### Games and PGN

- Open a PGN file and pick a game from its list. Broken games are skipped and reported, so one bad game never stops the file from opening.
- Move list with variations and comments. Step through with the arrow keys, Home and End, or the buttons, or click any move.
- Moves you play on the board are added as variations.

### Engine

- Finds an installed Stockfish automatically, or pick the engine file yourself. Stockfish is not bundled; install it first, for example with `brew install stockfish` on macOS.
- Live analysis (Analyse button or Space): eval bar, evaluation, depth and the engine's three best lines, following every position you look at.

### Game review

- Review game analyses every move of the main line in the background (depth 18 or 1 second per move) and can be cancelled.
- Each move is marked Best, Good, Inaccuracy, Mistake or Blunder, with an accuracy score per player.
- Every move gets a plain-English explanation: what it did (captures, checks, castling, development, pawn breaks, threats, passed pawns) and what it changed (material, pieces left hanging).
- For inaccuracies, mistakes and blunders the explanation adds the opponent's best answer, any missed mate, and the better move and why.

### Downloads

| System | File |
| --- | --- |
| Windows | `.msi` or `-setup.exe` |
| macOS (Apple Silicon) | `.dmg` or `.app.zip` |
| Linux | `.deb` or `.AppImage` |

The macOS build is not signed or notarized. On first launch, right-click Chal and choose Open, or run `xattr -cr /Applications/Chal.app`. Windows may show a SmartScreen warning for the same reason: choose More info, then Run anyway.

### Not in this release yet

The game database, Lichess and Chess.com sync, reports (errors, style, openings), one-click Stockfish download and Blunderbook export are planned for later releases.
