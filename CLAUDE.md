# CLAUDE.md: Chal

Chal (চাল, Bangla for "a chess move") is an open-source, cross-platform desktop
chess database and analysis app in the spirit of ChessBase. This file is the
spec and the working agreement for anyone (human or Claude Code) building it.

Read this whole file before starting work. Work one slice at a time (see
Milestones), one branch and one pull request per slice.

## How to read this file

- **Decided** marks a decision the owner (Rashed) made. Do not change it
  without asking him.
- **Proposal** marks a choice written into this spec that he has not confirmed
  yet. Follow it, but flag it in the PR if you find a reason to change it. When
  he confirms or replaces one, change the marker to Decided.

## Product decisions (Decided)

1. Open source, licensed **GPLv3**.
2. Cross-platform desktop app. Primary platforms: **macOS on Apple Silicon** and
   **Windows**, both used daily by the owner. Linux should build but is
   best-effort.
3. Compiled, self-drawn UI. **No Electron, no webview.**
4. Language: **Rust**. UI toolkit: **Slint** (chosen over GPUI).
5. Name: **Chal**.
6. Stockfish is **not bundled**. Chal finds an installed Stockfish
   (auto-detect) or downloads one on a single click from the user.
7. v1 scope:
   - Personal game database.
   - **Lichess and Chess.com sync** of the user's own games.
   - Own games and a master database, both through **PGN import**.
   - **Error/blunder report**, **style profile**, **opening stats**.
   - **Line-by-line explanation of every move** of a game, like Chess.com's
     game review, but with **no animated character**.
8. The owner works on Chal about 10 hours a week and builds it mostly with
   Claude Code from this file, so slices must be small and self-contained.
9. **Offline first** (2026-12-23): Chal is an offline app. It goes online only
   when the user presses a button that says so, never at startup, on a timer
   or in the background. **Sync is optional**: until the user adds a username
   in Settings there is no sync button outside Settings and no nagging, and
   everything else works without it.
10. **2.0 scope** (chosen 2026-12-23):
   - **Lichess and Chess.com sync**, moved here from v1.
   - **Review many games in one go**, so that reports have reviewed games to
     count.
   - **Progress over time**: a report on whether the user is getting better.
   - **Play it out**: Stockfish finishes a resigned game from its final
     position.

   The owner had 2.0.0 released with sync alone (2026-12-23); the other three
   follow in 2.x releases.

## Out of scope for v1 (Proposal)

Online play, engine-vs-human play, opening-book training, tablebases beyond
what Stockfish does itself, cloud sync of the database, mobile, Bangla UI
(English first), LLM-written explanations, code signing and notarization.

## Architecture

A Cargo workspace. Chess logic lives in library crates; the app crate only
wires the UI to them. Crates are added in the milestone that first needs them;
the starter contains `chal-app` only.

```
crates/
  chal-core      Domain types: Game, Move, Position, tags, results, ECO.
  chal-pgn       PGN read/write, including comments, NAGs, variations, %eval.
  chal-db        Game database storage, search, position index.
  chal-engine    UCI bridge: find, download and run Stockfish; analysis jobs.
  chal-sync      Lichess and Chess.com clients; incremental sync.
  chal-analysis  Move classification, explanations, reports, style profile,
                 opening stats.
  chal-app       Slint UI (binary `chal`). No chess logic here.
```

Dependency direction: `chal-app` -> everything; `chal-analysis` -> `chal-core`,
`chal-db`, `chal-engine`, `chal-pgn`; `chal-sync` -> `chal-core`, `chal-pgn`; `chal-db` ->
`chal-core`, `chal-pgn`; `chal-pgn` -> `chal-core`. No cycles. Only `chal-app`
depends on Slint.

### chal-core (Proposal: built on `shakmaty`)

- Use `shakmaty` for move generation, legality, SAN/UCI, FEN and Zobrist
  hashing. It is GPL-3.0-or-later, which fits Chal's license.
- Own types wrap it: `Game { tags, start: Position, moves: Vec<MoveNode> }`
  where a `MoveNode` holds the move, comment, NAGs, `%eval`/`%clk` data and
  child variations.

### chal-pgn (Proposal: built on `pgn-reader`)

- Streaming reader (`pgn-reader`, GPL-3.0-or-later) so that multi-gigabyte
  master PGN files import without loading into memory.
- Writer that round-trips everything Chal reads: tags, comments, NAGs,
  variations, `[%eval ...]` and `[%clk ...]` commands.
- Tolerant: a broken game is reported (file, game number, reason) and skipped;
  it never aborts a whole import.

### chal-db (Proposal: SQLite through `rusqlite` with the bundled feature)

- One SQLite file per database, like ChessBase's separate databases. Default
  databases: **My games** (imports and sync) and **Masters** (master PGN
  imports). Users can create more.
- Sketch of tables:
  - `games`: id, source (`pgn`, `lichess`, `chesscom`), source_id, white,
    black, white_elo, black_elo, result, date, event, site, round, eco,
    opening, time_control, termination, ply_count, pgn (full annotated text),
    imported_at, content_hash (unique, for de-duplication).
  - `positions`: zobrist, game_id, ply, next_move. Powers opening stats and
    position search. Built for the first N plies (Proposal: 30) by default.
  - `analyses`: game_id, ply, engine_id, depth, score_cp, score_mate,
    best_move, pv, classification, explanation.
  - `sync_state`: source (a stream of games, such as
    `lichess-correspondence`), username, last_game_time.
  - `removed_games`: source, source_id of synced games the user removed.
  - `review_queue`: place, game_id, problem. Games waiting for a review;
    `problem` says why one could not be reviewed.
- Schema migrations are numbered SQL files applied at startup.
- Imports use batched transactions. Target (Proposal): 1 million master games
  imported in under 10 minutes on an M-series Mac, position index included.

### chal-engine

- **Find**: look in PATH, common install locations (Homebrew on macOS, typical
  Windows folders) and Chal's own data folder. The user can also pick a file.
  A candidate counts only if it answers `uci` with `id name Stockfish`.
- **Download** (only when the user clicks): fetch the latest release from the
  official Stockfish GitHub releases, pick the asset for the OS, architecture
  and CPU features, unpack into Chal's data folder, then run the same `uci`
  check. Show the version and source to the user. Chal pins a release
  (`STOCKFISH_RELEASE`); Settings can check GitHub for a newer one and
  download it.
- **Run**: one engine process per analysis job, driven over stdin/stdout on a
  worker thread. Own small UCI parser (Proposal) for `id`, `uciok`,
  `readyok`, `info` (depth, score cp/mate, multipv, pv, nodes, nps) and
  `bestmove`.
- Settings: threads, hash size, MultiPV, per-move time or depth for game
  review (Proposal default: depth 18 or 1 s per move, whichever comes first).

### chal-sync (Proposal: blocking HTTP with `ureq` and rustls)

- **Lichess**: export a user's games as PGN from the public games export API,
  oldest first in pages of 300, with `since` for incremental sync, clocks,
  evals and opening included, variants left out. No API token: without one
  Lichess sends about 25 games a second. Make one request at a time; on HTTP
  429 wait at least a minute. Lichess lists games by when they started, so
  each sync looks back a day, and a year for correspondence games, to find
  those that have finished since.
- **Chess.com**: the public PubAPI. List the user's monthly archives, then
  download each month as JSON (it carries each game's PGN, address and rules;
  only standard chess is kept). Only re-download the month of the last sync
  and newer ones. Requests run one at a time. The API can be up to 12 to 24
  hours behind the site.
- Send a generic User-Agent such as `Chal/<version> (+https://github.com/ririyad/chal)`.
  Never put the user's email or other personal data in requests.
- Sync is incremental and idempotent: games are de-duplicated by source and
  source id, then by content hash. Each batch is saved together with how far
  the sync got, so a stopped sync goes on from there. A synced game the user
  removed is not brought back (`removed_games`) until they press "Bring back"
  in Settings or remove the username (`Database::sync_afresh`).
- No network access in tests: store recorded responses as fixtures.

### chal-analysis

**Move classification** (Proposal: Lichess-style win-percentage model)

- Convert engine scores to win percentage:
  `win% = 50 + 50 * (2 / (1 + exp(-0.00368208 * cp)) - 1)`, with mate scores
  mapped to 0 or 100.
- Classify each move by the drop in the mover's win percentage compared with
  the best move: inaccuracy at 5 points or more, mistake at 10, blunder at 15.
  Also mark "best" (the engine's top move) and "good".
- Per-move accuracy: `103.1668 * exp(-0.04354 * drop) - 3.1669`, clamped to
  0..100; game accuracy is the mean.

**Move explanations** (Proposal: deterministic and rule-based in v1)

Each move gets one or two plain-English sentences built from the engine data
and features of the position, for example:

- What the move did: capture, check, castling, promotion, development, pawn
  break.
- What changed: material balance, a piece left hanging (attacked and not
  defended enough), king safety, a passed pawn created.
- For a mistake or blunder: what the opponent can now do (the engine's refutation,
  in SAN), and what the best move was and why (wins material, mates in N,
  stops a threat).
- Missed chances: a mate or winning tactic the player did not take.
- Simple tactic tags from attack maps: fork, pin, skewer, discovered attack,
  back-rank weakness.

Templates live in one module so wording can be improved without touching the
logic. The UI shows the explanation beside the move list with the
classification icon and the engine line. No animated character.

**Reports**

- **Error report**: across a selection of games (Proposal default: the user's
  last 50), count inaccuracies, mistakes and blunders by game phase (opening,
  middlegame, endgame), by tactic tag, by colour and by time left on the clock
  when clocks exist. Link every entry to its position.
- **Style profile** (Proposal: the first set of measures): share of games won
  by attack vs. endgame, checks and captures per game, sacrifices (material
  given up that the engine still rates as sound), how often the king castles
  and to which side, average game length, opening repertoire breadth, accuracy
  by phase. Each measure shows the number and a short plain-English reading.
- **Opening stats**: a tree from any position built from the `positions`
  index: moves played, games, score, average opponent rating, and the user's
  own results in that line compared with the Masters database.

- **Progress over time** (Proposal, from the prototype the owner saw): the
  last 1, 3 or 6 months against the same length of time before, for one speed
  at a time.
  - Measures: mistakes and blunders per 100 of the user's moves (the main
    one), mean accuracy, share of games without a blunder, and mean rating.
    Rating is kept separate per site and speed. Win rate is left out: sites
    pair players so that it stays near 50%.
  - Only reviewed games count, except for rating.
  - "Better" or "Worse" needs at least 20 games in both periods and a change
    of more than 2 standard errors (for rating, 50 points). Otherwise it says
    "Too few games" or "No clear change".
  - Also accuracy by phase and errors per 100 moves by tag, now and before.

**Play it out** (behaviour from the prototype the owner liked; the numbers are
Proposals)

- For a game with a winner whose last position is not checkmate, Stockfish
  plays both sides from that position, about 0.5 s a move, until mate, a draw
  or 100 added moves. If there is no mate, Chal says so.
- Send the engine `position fen ... moves ...`, not only the current FEN, so
  that it sees repetitions. With a FEN alone, a test on 45 great games had one
  won game drift into a threefold repetition; the other 44 reached mate.
- The added moves are the engine's, never part of the game: shown under their
  own heading in their own colour, not saved, not counted in reviews or
  reports, and cleared by "Remove".

### chal-app (Slint UI)

- Five pages, each using the whole window (Decided, from a prototype the owner
  approved on 2026-12-23): Game (board, move list, engine, explanation,
  evaluation graph, review), Database (table with search and filters beside a
  small board), Openings (its own board and the opening tree), Reports (Errors
  and Style) and Settings (engine, review, board colour, sounds, accounts to sync, About).
  Chal starts on Database. No page may waste space or look cramped, from
  900 x 620 up; the owner's window is about 1288 x 710.
- Board (Proposal): self-drawn in Slint with the cburnett SVG piece set (also
  used by Lichess; licensed under GPL among others), move by click or drag,
  last-move and check highlights, arrows for engine lines, flip.
- Threading: the Slint event loop owns the main thread. Imports, engine runs
  and sync run on worker threads and send results back with
  `slint::invoke_from_event_loop` or `Weak::upgrade_in_event_loop`. Never block
  the UI thread.
- `.slint` files hold layout and bindings only. Logic stays in Rust.
- Settings stored as TOML (Proposal: `serde` + `toml`) in the platform config
  folder; databases and downloaded engines in the platform data folder
  (Proposal: the `directories` crate).

## Milestones

Each slice is meant to fit in a few hours and land as one pull request. Keep
the app building and runnable after every slice. Mark a slice done here when it
lands.

**M0: Skeleton**
- [x] 0.1 Workspace, `chal-app` crate, window with a placeholder board, GPLv3
  license, README, this file.
- [x] 0.2 CI on GitHub Actions: fmt, clippy, test, build on macOS and Windows.

**M1: Board and PGN viewer**
- [x] 1.1 `chal-core` with `shakmaty`; position to 64-square view model.
- [x] 1.2 Proper board component: SVG pieces, coordinates, flip.
- [x] 1.3 Click and drag to move, legal moves only, promotion dialog.
- [x] 1.4 `chal-pgn` reader: open a PGN file, list its games.
- [x] 1.5 Move list with variations and comments; step through with keys.
- [x] 1.6 PGN writer with round-trip tests.

**M2: Database**
- [x] 2.1 `chal-db` schema, migrations, open and create a database file.
- [x] 2.2 Streaming PGN import with progress and error log.
- [x] 2.3 Game list with sorting and filters (player, colour, result, date,
  ECO, time control).
- [x] 2.4 Position index and "find this position".
- [x] 2.5 Masters database: import a large PGN in the background.

**M3: Engine**
- [x] 3.1 `chal-engine` UCI parser and process runner with tests against a fake
  engine script.
- [x] 3.2 Auto-detect Stockfish; pick a file manually.
- [x] 3.3 One-click download from official releases, verified with `uci`.
- [x] 3.4 Live analysis panel: eval bar, MultiPV lines, depth.

**M4: Game review**
- [x] 4.1 Analyse a whole game in the background; store in `analyses`.
  (Reviews of database games are saved in `analyses` since M6 began.)
- [x] 4.2 Win-percentage model, classification, accuracy.
- [x] 4.3 Explanation engine: move facts and material/hanging-piece rules.
- [x] 4.4 Explanations for mistakes: refutation and best move.
- [x] 4.5 Tactic tags (fork, pin, skewer, discovered attack, back rank).
- [x] 4.6 Review screen: move list with icons, explanation panel, eval graph.

**M6: Reports**
- [x] 6.1 Opening stats tree with My games vs Masters comparison.
- [x] 6.2 Error report across a selection of games.
- [x] 6.3 Style profile.

**M7: Release**
- [x] 7.1 App icon, About box, licenses screen for dependencies.
- [ ] 7.2 macOS `.app` (Apple Silicon) and Windows build artifacts from CI.
- [x] 7.3 v1.0 release notes.

### 2.0

Build in this order. M10 does not depend on the others and can move earlier.
Show the owner a prototype before building a new screen; M9 and M10 have one.

**M5: Sync**
- [x] 5.1 Lichess client in `chal-sync` with fixtures.
- [x] 5.2 Chess.com client with fixtures.
- [x] 5.3 Store synced games: source and source id, incremental state in
  `sync_state`, de-duplication (also against games imported as PGN).
- [x] 5.4 Accounts in Settings, "Sync now" with progress and Stop. The
  reports use the account names as "you" when the Player box is empty.

**M8: Review many games**
- [x] 8.1 Review queue: review a list of database games one after another in
  the background, saving each as it finishes; skips games already reviewed,
  can be stopped, and one failed game does not end the run.
- [x] 8.2 Database page: "Review" for the ticked games or for every listed game
  not reviewed yet, with progress, time left and Stop.
- [x] 8.3 The queue is remembered, so a run continues after Chal is closed,
  when the user presses "Go on".

**M9: Progress over time**
- [x] 9.1 Measures by month and period in `chal-analysis`, with tests.
- [x] 9.2 "Better", "Worse", "No clear change" and "Too few games", by the
  rules under Reports.
- [x] 9.3 "Progress" beside Errors and Style on the Reports page: speed and
  period switches, the four measures and the summary sentence.
- [x] 9.4 Chart by month, accuracy by phase and errors by tag.

**M10: Play it out**
- [x] 10.1 `chal-engine`: search from a start position plus moves.
- [x] 10.2 The playout itself: both sides, stop at mate, draw or 100 moves,
  cancellable, tested with the fake engine.
- [x] 10.3 Game page: "X resigned here" with "Play it out", Stop and Remove;
  the added moves under "Stockfish's finish, not part of the game", with
  stepping and explanations.

**M11: Release 2.0**
- [x] 11.1 README, privacy policy (sync contacts Lichess and Chess.com),
  changelog and version 2.0.0. Released before M8 to M10, which follow in 2.x.

## Coding conventions

- Rust stable, edition 2024. Workspace lints in the root `Cargo.toml`.
- Before every commit: `cargo fmt`, `cargo clippy --all-targets -- -D warnings`
  and `cargo test` all pass.
- Library crates: no `unwrap`/`expect` outside tests; errors are typed with
  `thiserror` (Proposal). The app crate may use `anyhow` (Proposal).
- Logging with `tracing` (Proposal); no `println!` in library code.
- Generated Slint code is included inside a `mod ui` with lint exceptions; do
  not relax lints anywhere else without a comment explaining why.
- Tests: unit tests next to the code; PGN and API fixtures in
  `crates/<crate>/tests/fixtures/`. Tests never touch the network or a real
  Stockfish (use a scripted fake engine).
- Every new dependency must have a GPLv3-compatible license. Check before
  adding it. Slint is used under its GPLv3 option.
- Every source file starts with `// SPDX-License-Identifier: GPL-3.0-or-later`
  (Proposal: "or later" rather than "only").
- Keep functions small and names plain. Prefer clear code over comments;
  comment the why, not the what.
- Commit messages: imperative mood, one slice per PR, PR description says
  what a user would see before and after.

## Building and running

```
cargo run --bin chal          # debug build and run
cargo test                    # all tests
cargo clippy --all-targets -- -D warnings
cargo fmt
```

Linux needs fontconfig, xkbcommon and X11 or Wayland development libraries for
Slint's default backend, and ALSA (`libasound2-dev`) for move sounds. macOS and Windows need nothing beyond Rust.

## Status

- 2026-12-13: M0.1 done (starter window with placeholder board).
- 2026-12-13: M0.2 done (CI: fmt on Linux; clippy, test and release build on
  macOS and Windows). Changed 2026-12-14 at the owner's request: every push
  runs fmt, clippy and tests on Linux only; macOS and Windows are built only
  when a release is published.
- 2026-12-13: M1.1 done (`chal-core` with `Position` and `BoardView`; the
  starter board now reads from it).
- 2026-12-13: M1.2 done (cburnett SVG pieces, coordinates, check highlight,
  flip with a button or the F key).
- 2026-12-13: M1.3 done (click or drag to move, legal-move hints, last-move
  highlight, promotion picker, status line, New board).
- 2026-12-13: M1.4 done (`chal-pgn` summaries; Open PGN lists a file's games
  on a worker thread and reports skipped games).
- 2026-12-13: M1.5 done (`Game` move tree in `chal-core`; clicking a listed
  game loads it; move list with variations and comments; arrow keys, Home/End
  and buttons to step; moves played on the board become variations).
- 2026-12-13: M1.6 done (`write_game` with variations, comments, NAGs and
  `[%eval]`/`[%clk]`, which are now parsed into `MoveNode` fields;
  round-trip tests over the fixtures).
- 2026-12-14: M3.1 done (`chal-engine`: UCI line parser, `Engine` process
  runner with handshake, options, go/stop/analyse; tests drive a fake engine
  binary, `chal-fake-engine`).
- 2026-12-14: M3.2 done (Stockfish auto-detect in PATH, install folders and
  Chal's data folder, verified by `id name`; Choose… picks a file; the choice
  is saved in `settings.toml` in the config folder).
- 2026-12-14: M3.4 done (Analyse/Space toggles live analysis: worker thread
  runs Stockfish with MultiPV 3 on the board position, eval bar, eval, depth
  and three SAN lines, updated every 150 ms; follows every position change).
- 2026-12-14: M4.1 done (`chal-analysis::review_game` over the main line with
  an `Evaluator` trait; Review game runs it on a worker thread at depth 18 or
  1 s per position, shows progress, can be cancelled, and writes evals into
  the move list).
- 2026-12-14: M4.2 done (`judge_moves`: Best/Good/Inaccuracy/Mistake/Blunder
  by the mover's win-% drop, per-move accuracy and per-colour summary; the
  move list colours judged moves and the review shows accuracy and counts).
- 2026-12-14: M4.3 done (`chal-analysis` move facts: capture, check, mate,
  castling, promotion, development, pawn break, threats, new passed pawns,
  material and newly hanging pieces (cheapest legal capture, so pins count);
  wording in `templates.rs`; the current move's explanation shows under the
  move list, with or without a review).
- 2026-12-14: M4.4 done (after a review, inaccuracies, mistakes and blunders
  add the opponent's best answer and why it hurts (wins material, mates in
  N), a missed mate, and the engine's better move and why (mates, wins
  material, stops the mate, keeps pieces protected, attacks a piece)).
- 2026-12-14: Pieces slide between squares (160 ms, ease-out) when a move
  is clicked, stepped through or reviewed, as on chess.com: pieces are
  long-lived sprites matched to each new position; a dragged piece drops
  in place, captured pieces vanish and reappear when stepping back, and
  flipping stays instant. Owner's request.
- 2026-12-14: Release workflow (part of M7.2, plus Linux): each published release
  gets Windows `.msi` and `-setup.exe`, macOS `.dmg` and zipped `.app` (not
  notarized) and Linux `.deb` and `.AppImage`, built by cargo-packager.
  Version 0.2.0 is the first release.
- 2026-12-14: M4.5 done (`chal-analysis::tactics`: fork (not by a piece
  that can simply be taken), pin, skewer, discovered attack or check and
  back-rank mate, read from attack maps after the move; stored in
  `MoveFacts::tactics` for reports; explanations name them, and refutations
  and better moves use them as their reason).
- 2026-12-14: M4.6 done (after a review, an eval graph of White's win
  percentage sits under the board with dots for inaccuracies, mistakes and
  blunders and a line at the current move; clicking it jumps to that move.
  The explanation panel shows the move's classification, the explanation
  and the engine's line; the move list marks judged moves with ?!, ? and ??).
- 2026-12-14: M2.1 done (`chal-db`: SQLite through `rusqlite` (bundled),
  `games`, `positions`, `analyses` and `sync_state` tables in numbered
  migrations tracked by `user_version`, WAL mode, foreign keys; a database
  from a newer Chal is refused. The app opens or creates My games and
  Masters in the data folder's `databases/` at startup and shows their game
  counts).
- 2026-12-14: M2.2 done (`Database::import_pgn` streams games in 500-game
  transactions, de-duplicates by an FNV-1a content hash of players, date,
  start position and main-line moves, stores tags and the full annotated
  PGN, reports progress by bytes read and can be stopped. Import PGN… in
  the app imports into My games on a worker thread with a percentage and
  a Stop button; skipped games go to `import-errors.log` beside the
  databases).
- 2026-12-14: M2.3 done (`Database::find_games` with `GameFilter` (player
  in any case, their colour, result, date range by prefix, ECO prefix,
  speed) and `SortBy`; migration 0002 adds a `speed` column from
  TimeControl by Lichess's base + 40 × increment rule. The game list has
  My games / Masters / PGN file buttons, filter boxes and a sort box;
  searches run on a worker, show the first 1000 rows and the total, and a
  clicked game loads from the database. The list starts on My games).
- 2026-12-14: M2.4 done (`Position::zobrist` (shakmaty Zobrist64, en
  passant only when capturable); each imported game indexes its start and
  first 30 main-line positions with the next move in `positions`;
  `GameFilter::position` finds games reaching a position by any move
  order. "Find the board position" above the game list keeps the board's
  position as a filter until clicked again).
- 2026-12-14: M2.5 done (Import goes to the listed database, "Import into
  Masters…" or "Import into My games…". Masters imports use
  `import_pgn_bulk`, which drops the position index and rebuilds it once at
  the end (restored on open if an import is cut short); WAL with
  `synchronous=NORMAL` and a 64 MB cache. `cargo run --release -p chal-db
  --example import_bench -- 300000` measured about 6,200 games/s on a
  Linux container, so 1 million games take about 3 minutes; 200,000 games
  imported in the app in under a minute).
- 2026-12-14: Blunderbook interop removed from the plan at the owner's
  request (he is planning it as a separate app); the old M7 is gone and
  Release is now M7.
- 2026-12-14: M3.3 done (`chal-engine::download_stockfish` fetches the
  pinned official release (`STOCKFISH_RELEASE`, now `sf_19`) universal build
  for the OS and architecture (macOS, Windows and Linux on x86-64 and arm64)
  with `ureq` (rustls with ring, the OS's certificates), unpacks only the
  engine and its `Copying.txt` from the `.zip` or `.tar.gz` into
  `engines/stockfish-sf_19/` in the data folder, and verifies it with `uci`.
  When no engine is found, a Download Stockfish button shows progress in MB,
  then names the version and source and saves the path. Updating the pin
  from Settings is still to do).
- 2026-12-14: Reviews saved (groundwork for M6). A finished review of a
  game opened from a database is saved in its `analyses` rows (eval, best
  line in SAN, depth, engine name, classification and explanation per
  main-line ply), replacing any earlier review, but only while the board's
  main line still matches the stored game. Opening that game again shows
  the saved review (judgements, graph, evals, summary) without the engine.
- 2026-12-14: M6.1 done (`Database::opening_moves` groups the position
  index by next move for a Zobrist hash, with games, White wins, draws,
  Black wins and mean ratings, under a `GameFilter`. An "Openings" button
  beside My games and Masters turns the game list into a tree for the
  board's position: each move with My games (following the filter boxes)
  and Masters (all games), scored for the side to move with the opponents'
  mean rating; your moves first, then the masters'. Clicking a move plays
  it and the tree follows the board. It covers the indexed 30 plies).
- 2026-12-14: M6.2 done (`chal-analysis::error_report` reads the newest
  50 reviewed games matching a `GameFilter` (new `reviewed` flag) from
  their saved reviews and lists each inaccuracy, mistake and blunder with
  its phase (endgame at 26 or less of piece material, opening up to move
  10), what went wrong (allowed or missed a mate or tactic, left a piece
  hanging, or no simple tactic) and the clock when the PGN has one; counts
  by phase, colour, clock band and tag. With a name in the Player box only
  that player's moves count. "Error report…" opens a second window for My
  games; clicking an entry opens that game on the board at the error.
  `Database::game` reads a stored game).
- 2026-12-14: M6.3 done (`chal-analysis::style_profile` reads the newest
  50 games in My games of the player named in the Player box (with the
  other filters) and measures how they win (endgame or earlier, by mate),
  checks and captures per game, castling side, average length, opening
  variety (distinct first two moves), and from reviewed games sound
  sacrifices (2+ material down after their next move, by a move judged
  best or good) and accuracy by phase, each with a plain-English reading.
  "Error report…" became "Reports…": one window with Errors and Style).
- 2026-12-14: UI polish at the owner's request: no "Chal" heading; player
  bars above and below the board (colour disc, name, rating, score from the
  result, a marker for the side to move; they follow Flip); the side panel
  has Game and Database pages (clicking a game opens the Game page); the
  main line shows as numbered White/Black columns with shaded rows; solid
  drawn navigation buttons; the engine line shows only the engine's name.
- 2026-12-14: Database page polish at the owner's request: dark source
  buttons with game counts; filters fold away behind "Filters (N on)" with
  Clear; game rows show colour discs, names and ratings on two lines, a
  result badge and a Reviewed mark (no id number); sorting by clicking the
  Players, Rating and Date headers; score bars (White/draw/Black) in the
  opening tree; an import progress bar; Up/Down move through the list and
  Enter opens the game.
- 2026-12-14: M7.1 done (app icon: the cburnett knight on a blue tile,
  `icons/chal.svg` rendered to PNGs for the window and installers, and
  `chal.ico` embedded in `chal.exe` by `winresource` on Windows. "About"
  opens a window with Chal's version, licence, source link and credits,
  and a Licenses page listing the 500 crates built in on macOS, Windows
  and Linux with their licence texts, searchable. The list is
  `licenses/third-party.toml`, written by
  `scripts/third_party_licenses.py`; CI fails when it is out of date).
- 2026-12-14: Settings page (part of M7 polish): a Settings tab beside
  Game and Database with the engine (status, Choose…, Download), threads
  (default half the cores), hash (default 128 MB), lines in live analysis
  (default 3), and the review's depth (default 18) and time per move
  (default 1 s), saved in `settings.toml` (clamped when read) and applied
  at once (a running analysis restarts). About moved into Settings, and the
  Game page uses the dark buttons too.
- 2026-12-14: Stockfish updates from Settings ("Check for a newer
  Stockfish" asks the GitHub API for the latest release tag, compares it
  with the engine's `id name` version and offers "Download sf_N";
  `download_stockfish` now takes the release tag). This completes M3.3's
  "updating the pin from Settings".
- 2026-12-14: Engine arrows: during live analysis the first move of each
  engine line is drawn on the board as an arrow (green for the best move,
  fainter blue for the others), following Flip. Arrow paths are built in
  `arrows.rs` in board units for both orientations.
- 2026-12-14: Board colours match the app icon at the owner's request:
  cream light squares #eae9d4 and dark blue #547296 (from his reference
  screenshot; was Lichess brown); secondary engine arrows are light blue
  #81c7ed, the best move stays green.
- 2026-12-15: The explanation panel under the move list stands out more
  (owner's request): a lighter card with a bar and a badge in the
  judgement's colour, 15 px text in near-white, and the engine line in
  lighter grey.
- 2026-12-15: Steady move list (owner's request): the list's rows are
  updated in place instead of rebuilt on every move, the explanation card
  has a fixed height (172 px, always shown), and the list scrolls with
  `ensure-row-visible` to keep the current move in view (back to the top
  at the start position).
- 2026-12-15: Brilliant and Great moves, as in Chess.com's game review, at
  the owner's request. Brilliant (!!): the best move or within 2 points of
  it that leaves a knight or better where the opponent can win it, when the
  mover was at most 90% to win before and at least 45% after. Great (!):
  the engine's move when its second choice (the review now runs MultiPV 2)
  would drop the mover 10 points or more to 60% or less; not mates or plain
  recaptures. Migration 0003 stores the second line's score in `analyses`;
  reviews saved before it show no Great moves until reviewed again.
- 2026-12-15: Microsoft Store package (owner's request): the Release
  workflow's Windows job also builds an unsigned `.msix` with
  `scripts/make_msix.ps1` (makeappx and makepri from the Windows SDK; the
  Store signs it), kept as the `chal-Microsoft-Store` workflow artifact.
  Identity from `packaging/msix/identity.json` (copied from Partner
  Center); package version is Chal's plus `.0`. The Store refuses a
  leading 0, so the owner chose to call the next release 1.0 (sync comes
  in a 1.x update). Tile images from `scripts/msix_assets.py`.
  Steps in `docs/microsoft-store.md`; privacy policy in `docs/privacy.md`.
- 2026-12-15: The move list no longer jumps during live analysis (owner's
  request): the engine panel always shows as many line rows as "Lines in
  live analysis" (blank until the engine fills them) at a fixed height, and
  the eval and depth row has a fixed height too.
- 2026-12-16: Game page redesign for 1.1.0 (owner's request, from an HTML
  prototype he approved, with a slightly bigger board): a top bar with page
  tabs, game chips (event, site, date, ECO and opening, result) and
  Reports; the board fills the height (`board-size` in `app.slint`, from
  the body's size; the body's children are placed, not laid out, to avoid a
  binding loop); beside it an engine card, an explanation card and a review
  table (`ReviewRow` counts per side), and a full-height move list with
  navigation, Flip and New board under it. Player bars show rating, review
  accuracy, material lead and the side to move's state as chips.
- 2026-12-20: Move sounds and review marks on the board (owner's request,
  like Chess.com). Each move shown on the board plays Lichess's standard
  move or capture sound (AGPL v3 or later, in `crates/chal-app/sounds/`),
  also when stepping back; played by `rodio` on its own thread, silent
  without an audio device; "Play move sounds" in Settings turns it off.
  After a review, the last move's two squares take the judgement's colour
  (red for a blunder, green for best, ...) and a round badge with its
  symbol (★, !!, !, ?!, ?, ??) sits on the destination's corner. Linux
  builds need `libasound2-dev`.
- 2026-12-22: Remove games (owner's request): "Select games" on the
  Database page shows tick boxes (Shift-click for a range, "Select all" for
  the listed rows) and "Remove N games…"; Delete or Backspace removes the
  highlighted game. Both ask first in a native dialog (`rfd`).
  `Database::remove_games` deletes in one transaction, and `positions` and
  `analyses` cascade. Ids can be reused after a removal, so the open game and the
  report entries let go of removed ones. Not possible during an import.
- 2026-12-23: 1.2.2 fixes. `Database::open` restores a missing position
  index, so only startup may use it; every other connection uses
  `Database::open_another`, which leaves the index to a running bulk import.
  `chal-pgn` keeps a game whose variation has a null or illegal move, with
  the rest of that variation as a comment, and reads text that is not UTF-8
  as Windows-1252. Live analysis shows the result at checkmate and stalemate
  without asking the engine. The Game page's columns have fixed shares.
- 2026-12-23: 1.3.0, owner's request: side lines, export and double-clicking
  a `.pgn`. Moves added on the board save by themselves in a database game:
  migration 0004's `games.edited_pgn` holds the game with them, and `pgn`
  stays as imported, so reports, reviews and the content hash go by the game
  as it was played. `BoardState` knows where that game ends (`played_game`);
  moves after it, or beside the main line, are the user's and can be deleted
  ("Delete from here", one-step Undo). A save that meets a running import
  waits in `side_lines.rs` and is tried again. "Save game" adds a game from a
  file or an empty board to My games. "Export…" (Game page, and ticked games
  on the Database page) uses `chal-analysis::export_game`, with ticks for
  side lines, comments and review marks; moves after the game's end are
  written as a side line. File associations: `[package.metadata.packager]`
  for macOS, Linux and `-setup.exe`, `packaging/wix/pgn.wxs` for the `.msi`
  (cargo-packager 0.11 leaves them out there) and the MSIX manifest. macOS
  sends files as `application:openURLs:`, which `open_files.rs` adds to
  winit's delegate class, the only `unsafe` code in Chal.
- 2026-12-23: 2.0 planned with the owner: sync (M5, moved from v1), reviewing many games in one go (M8), Progress
  over time (M9) and Play it out (M10). Nothing built yet.
- 2026-12-23: M5.1 to M5.3 done, not yet reachable from the app. `chal-sync`:
  `sync_account` downloads one account's games in batches through a `Net`
  trait (`Web` is the real one; tests use made-up games in the sites'
  formats). `cargo run -p chal-sync --example sync_check -- lichess NAME`
  tries a client against the real site; both worked on 2026-12-23. `chal-db`: `Database::add_synced` saves a batch
  and its sync point in one transaction, recognises games already imported as
  PGN and leaves out removed ones (migration 0005). "3 days per move" now
  counts as correspondence.
- 2026-12-23: M5.4 done, strictly opt-in at the owner's request (Decided 9).
  Settings has "Lichess and Chess.com (optional)": a username per site
  (a pasted profile address works too), saved in `settings.toml`. With one
  added, "Sync now" / "Stop sync" shows there and on the Database page.
  `chal-app/src/sync.rs` is the only place that starts a sync; its test
  `only_the_buttons_go_online` checks that nothing else in the app goes
  online. A failing site does not keep the other from its turn. Games from
  later syncs are marked "New" until the next sync or restart
  (`synced_accounts` tells a first sync from a later one). With the Player
  box empty, reports count the moves of the added usernames
  (`GameFilter::names`, whole names). Settings scrolls, and the ready-made
  controls are always dark.
- 2026-12-23: Version 2.0.0 (owner's request): 1.3.0 plus sync.
- 2026-12-23: README screenshots retaken from 2.0.0 at double resolution (the
  50 great games in My games, one week of The Week in Chess in Masters).
- 2026-12-23: Version 2.1.0, the UI overhaul (owner's request, from an HTML
  prototype he approved): the side panel's pages and the Reports window became
  five full pages (see chal-app above). Shared looks are in `widgets.slint`,
  and `preview.slint` with `preview.rs` is the small board of Database and
  Reports. `people.rs` holds whose games Openings and Reports count: usernames
  from Settings, everyone, or any player in My games, saved as `player` in
  `settings.toml`. Openings has its own line, apart from the open game.
  `GameFilter` gained free text (`text`) and "not reviewed", and
  `Database::players` lists the players of a database. Live analysis pauses
  off the Game page (`PAUSED` in `main.rs`). After a drop-down closes,
  `list-closing` in `app.slint` gives the keyboard back to the page, or the
  arrow keys would change the drop-down.
- 2026-12-24: Removed games can be synced again (owner's report: games removed
  after a sync never came back, not even after removing the username).
  `Database::sync_afresh` forgets a site's removed games and how far the
  username's sync got; "Bring back" in Settings and removing a username call
  it. Neither goes online: the next "Sync now" downloads the games. A sync
  that adds nothing says how many games it left out, and one started while
  Masters or a file is listed switches the list to My games.
- 2026-12-24: M8.1 done, not yet reachable from the app.
  `chal-analysis::review_queue` reviews the games in the database's
  `review_queue` table (migration 0006), newest first or in the order given,
  and saves each as it finishes. It runs several engines with one thread
  each, a game per engine: on a 4-core container that took 0.24 s a position
  against 0.69 s for one engine with 4 threads, to the same depth. So the
  app should pass the Threads setting as the number of engines and share the
  hash size among them. A game that fails twice is noted and passed over;
  three such games in a row, or an engine that does not start, end the run
  and leave the games waiting. Queue places are never reused, so a review is
  not saved for another game that got a removed game's id. A search with a
  movetime now gives up 30 s after it. `cargo run --release -p chal-analysis
  --example review_queue -- STOCKFISH GAMES.pgn NEW.sqlite` tries it with a
  real engine.
- 2026-12-24: Board colour in Settings (owner's request, from a prototype he
  approved): Blue (the default), Green, Brown, Purple, Grey and Teal, saved by
  name as `board_colour` in `settings.toml`; an unknown name means Blue.
  `board_colours.rs` holds the shades and sets `BoardColors`, which every
  board reads. Highlights, review marks and arrows keep their colours, so the
  shades are picked for those to stand out.
- 2026-12-24: M10 done, Play it out (owner's go-ahead, from the prototype he
  liked). `Engine::analyse_after` sends the start position and the moves;
  `chal-analysis::play_out` plays both sides with it. `chal-app/play_out.rs`
  runs it from the bar above "Not saved in My games" (0.5 s or depth 30 a
  move, whichever comes first), offered for a game with a winner that did not
  end in mate; "resigned" is assumed unless the Termination tag says
  otherwise. The added moves are nodes in the board's game listed in
  `BoardState::finish`; saving and exporting use `BoardState::kept_game`,
  which leaves them out. On the 50 great games, all 45 that ended without
  mate were mated by the player who won (17 moves in the middle, 79 at most).
- 2026-12-24: M8.2 and M8.3 done, reviewing many games from the Database page
  (from a prototype shown to the owner). `chal-app/review_many.rs`: "Review N
  games" for the ticked games and "Review all N" for the listed ones not
  reviewed yet, each with the longest it can take; a card above the list with
  progress, time left and Stop; a mark per row (`GameListing.queued`), and a
  chip in the top bar on the other pages. More games can be added during a
  run. After closing Chal, or Stop, the card offers "Go on" and "Forget
  them"; nothing starts by itself. Threads in Settings is the number of
  engines, and they share the hash size. The engines rest (`PAUSED`) while
  the Game page analyses, reviews or plays out a game. The small board now
  needs a window 1140 wide: from 940 it cut off names and the marks.
- 2026-12-24: M9 done, Progress over time (owner's go-ahead, from the prototype
  he saw). `chal-analysis::progress_games` reads one player's games once (816
  games took 0.35 s), and `ProgressGames::report` compares periods without the
  database. Periods are calendar months and end with the month of the newest
  game of that speed, not today, so older collections work too. A player with
  games on both sites gets a rating tile for each (`GameListing::played_on`).
  Blunder-free games use Agresti and Coull's error, so 20 alike games do not
  count as certain. A phase is called the weakest only when it is 2 points
  below the next. Months with fewer than 5 games show no range. The page is
  `progress.slint` with `progress.rs`; Reports now counts only the report on
  show, and the others when they are chosen.
- 2026-12-24: Version 2.5.0 (owner's request): 2.1.0 plus the sync fix, board
  colours, M8, M9 and M10. A 2.1.1 with only the sync fix was prepared but
  never released; the owner chose one bigger release instead.
