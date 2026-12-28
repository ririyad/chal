# Changelog

Each section is used as the notes of the GitHub release with the same version: the Release workflow copies it into the release when the release is published.

## 2.5.2

**Masters** is now **Reference games**. Keep games you collect for study separate from **My games**. Your existing games and reviews appear under the new name automatically.

When you paste a PGN, the save button shows the database you had selected when you opened **Paste PGN…**. Use the arrow to change the destination, then click **Save to My games** or **Save to Reference games**. For a game opened from a file or entered by hand, choose a database first.

Reviews and side lines stay with the saved game. Chal checks for duplicates only in the chosen database and preserves existing edits.

## 2.5.1

On the Database page, choose **Paste PGN…** to open a game directly on the board. Paste a full PGN or just the moves, then click **Open game**. Chal keeps comments, variations and custom starting positions. If the game cannot be opened, the text stays in the editor so you can correct it.

To browse a PGN file without importing it, choose **Open file…** in the same dialog. **Import into My games…** and **Import into Masters…** still add games to the selected database.

## 2.5.0

Chal can now review all your games by itself, tell you whether you are getting better, and show how a resigned game would have ended.

### Review many games in one go

On the Database page, tick some games and press "Review", or press "Review all" for every listed game that has no review yet. Chal works through them in the background, several at a time, and shows the progress and the time left. Each game is saved as it finishes, so Reports soon have plenty to count. Stop whenever you like, or close Chal: "Go on" picks up where it left off. Reviews wait while you use live analysis.

### Progress over time

Reports has a third page that answers "am I getting better?". It compares your last month, 3 months or 6 months with the time before: serious errors per 100 moves, accuracy, blunder-free games and rating, with a chart by month, your accuracy by phase and what goes wrong. It says "Better" or "Worse" only when the change is larger than luck would explain and both periods have at least 20 reviewed games. Each speed is counted on its own, and so is each site's rating.

### Play it out

Masters resign long before the mate. When a game ended that way, press "Play it out" under its moves and Stockfish plays both sides on to the finish, usually within half a minute. Step through the added moves with an explanation for each, or try your own. They are violet, under their own heading, and never become part of the saved game; "Remove" takes them away.

### Also new

- **Choose your board colour.** Settings now offers Blue, Green, Brown, Purple, Grey and Teal. The choice changes every board in Chal at once and is remembered.
- **Get removed games back.** A sync leaves out games you removed, but Chal did not say so and there was no way back, even after removing the username. Now a sync that finds nothing new says how many games it left out, and Settings has "Bring back" beside your username: press it, then Sync now. Removing the username and adding it again starts afresh too.
- "Sync now" on the Database page switches to My games, where synced games always go, also when Masters was listed.
- The game table keeps its columns readable in narrower windows: the small board beside it now appears only where there is room for both.

## 2.1.0

A roomier Chal: every part of the app now has the whole window.

### Five pages

- **Game, Database, Openings, Reports and Settings** are full pages at the top of the window. Going to another page and back keeps your place, and live analysis pauses while you are away from the Game page.
- **On first start** Chal shows the three things to begin with: import a PGN file, get Stockfish, or play some moves.

### Database

- **A real table** with a column each for players, ratings, result, date, opening and moves. Click a heading to sort by it.
- **Look before you open.** One click shows a game on a small board beside the list, with its comment and buttons to step through it. Double-click or Enter opens it.
- **One search box** finds players, events, openings and years. The other filters are behind "More filters".
- **Reviewed and Not reviewed** list only those games.
- Tick boxes are always there, so removing or exporting several games no longer starts with "Select games".

### Openings

- **Its own page and board.** Play through an opening without touching your open game. Moves show your score beside the masters', with the games that reached the position below.
- Choose whose games to count, and with which colour.
- "Show in Database" lists the games that reach the position.

### Reports

- **No second window.** Choose a player and how many games to count at the top; Chal remembers the player and uses it in Openings too.
- Errors are listed blunders first, and one click shows the position and the explanation. "Open on the board" goes to that move in the game.

### Game

- The evaluation graph is now beside the board, so the board uses the full height of the window.
- Before a review, Chal says about how long it will take. You can also review a game again, for example with a deeper search.
- A comment before the first move is shown with the explanations.
- A review keeps running while you use the other pages.

### Downloads

| System | File |
| --- | --- |
| Windows | `.msi` or `-setup.exe` (or the Microsoft Store, once listed) |
| macOS (Apple Silicon) | `.dmg` or `.app.zip` |
| Linux | `.deb` or `.AppImage` |

The macOS build is not signed or notarized. On first launch, right-click Chal and choose Open, or run `xattr -cr /Applications/Chal.app`. Windows may show a SmartScreen warning for the same reason: choose More info, then Run anyway.

## 2.0.0

Copy your Lichess and Chess.com games into Chal, if you want to.

### Your Lichess and Chess.com games (optional)

- **Chal is still an offline app.** It never goes online by itself, and if you don't use sync nothing changes.
- **Add your username in Settings** to use it. No password is needed.
- **Sync now** then appears on the Database page and copies your finished standard games into My games. The next sync only adds newer games and marks them "New". You can stop at any time; it goes on from there.
- Games you already imported as PGN are recognised, not added twice, and games you removed are not brought back.
- **Reports** use your usernames as "you" when the Player box is empty.

### Also new

- Correspondence games from Lichess are now filed under correspondence in the speed filter.
- The number boxes, lists and labels in Settings are dark on every system, so "Play move sounds" can be read again.
- Settings scrolls when the window is short.

### Downloads

| System | File |
| --- | --- |
| Windows | `.msi` or `-setup.exe` (or the Microsoft Store, once listed) |
| macOS (Apple Silicon) | `.dmg` or `.app.zip` |
| Linux | `.deb` or `.AppImage` |

The macOS build is not signed or notarized. On first launch, right-click Chal and choose Open, or run `xattr -cr /Applications/Chal.app`. Windows may show a SmartScreen warning for the same reason: choose More info, then Run anyway.

## 1.3.0

Keep the moves you try out, and take your games to other chess programs.

### Side lines

- **Your own moves are saved with the game.** Play a different move in a game from My games or Masters and it stays there, with no button to press. The game as it was played never changes, so reviews and reports are unaffected.
- **Save game** puts a game from a PGN file, or moves you played on an empty board, into My games. A review you already ran goes with it.
- **Delete from here** removes a side line from the current move on (Delete or Backspace does the same), and **Undo** brings it back. Moves of the game itself can't be deleted.

### Export

- **Export…** under the move list writes the game to a PGN file. On the Database page, "Select games" and "Export…" write all the ticked games to one file.
- You choose whether to include side lines, comments and clock times, and Chal's review marks and evaluations.

### Opening files

- **Double-click a `.pgn` file to open it in Chal.** If another program opens your `.pgn` files now, choose Chal once with "Open with".

### Downloads

| System | File |
| --- | --- |
| Windows | `.msi` or `-setup.exe` (or the Microsoft Store, once listed) |
| macOS (Apple Silicon) | `.dmg` or `.app.zip` |
| Linux | `.deb` or `.AppImage` |

The macOS build is not signed or notarized. On first launch, right-click Chal and choose Open, or run `xattr -cr /Applications/Chal.app`. Windows may show a SmartScreen warning for the same reason: choose More info, then Run anyway.

## 1.2.2

Fixes for importing games and for live analysis.

### Importing

- **A large Masters import no longer fails when you search during it.** Searching Masters or looking at Openings while an import ran could stop it with "database is locked".
- **Games with unusual side variations are kept.** A null move (`--`) or an illegal move in a variation used to skip the whole game. Now the variation's moves up to there stay, and the rest becomes a comment. An illegal move in the game itself still skips it.
- **Names and comments from older PGN files read correctly.** Files that are not UTF-8 are read as Windows Western text, so "Müller" is no longer "M�ller". Games imported before keep the damaged names: remove them and import the file again.

### Game page

- **Live analysis at checkmate and stalemate** shows the result instead of "Thinking…", and carries on when you step back. If analysis stops or can't start, the engine card says why.
- **The columns keep their width.** Long engine lines no longer squeeze the move list and its buttons.

### Downloads

| System | File |
| --- | --- |
| Windows | `.msi` or `-setup.exe` (or the Microsoft Store, once listed) |
| macOS (Apple Silicon) | `.dmg` or `.app.zip` |
| Linux | `.deb` or `.AppImage` |

The macOS build is not signed or notarized. On first launch, right-click Chal and choose Open, or run `xattr -cr /Applications/Chal.app`. Windows may show a SmartScreen warning for the same reason: choose More info, then Run anyway.

## 1.2.1

Remove the games you no longer want from your databases.

### Database

- **Remove games.** "Select games" on the Database page puts a tick box on every game: click to tick, Shift-click for a range, or tick all the games listed. "Remove" then asks in your system's own dialog before anything goes. Without ticking, Delete or Backspace removes the highlighted game, after the same question. Saved reviews go with their games, and a removed game can be imported again.

### Downloads

| System | File |
| --- | --- |
| Windows | `.msi` or `-setup.exe` (or the Microsoft Store, once listed) |
| macOS (Apple Silicon) | `.dmg` or `.app.zip` |
| Linux | `.deb` or `.AppImage` |

The macOS build is not signed or notarized. On first launch, right-click Chal and choose Open, or run `xattr -cr /Applications/Chal.app`. Windows may show a SmartScreen warning for the same reason: choose More info, then Run anyway.

## 1.2.0

Sounds and Chess.com-style review marks on the board.

### Board

- **Move sounds.** Every move on the board plays a wooden click, and captures a heavier one (Lichess's standard sounds), when you play, step through or click a move. "Play move sounds" in Settings turns them off.
- **Review marks on the board.** After a review, the last move's two squares take the colour of its judgement, red for a blunder and green for the best move, as on Chess.com, and a badge with its symbol (★, !!, !, ?!, ?, ??) sits on the corner of the square the piece went to. Unjudged moves keep the usual yellow highlight.

### Downloads

| System | File |
| --- | --- |
| Windows | `.msi` or `-setup.exe` (or the Microsoft Store, once listed) |
| macOS (Apple Silicon) | `.dmg` or `.app.zip` |
| Linux | `.deb` or `.AppImage` |

The macOS build is not signed or notarized. On first launch, right-click Chal and choose Open, or run `xattr -cr /Applications/Chal.app`. Windows may show a SmartScreen warning for the same reason: choose More info, then Run anyway.

## 1.1.0

A new Game page: less empty space, more of the game in view, and the details that matter set out as chips.

### Game page

- **A top bar** holds the Game, Database and Settings tabs, the game's event, site, date, opening and result as chips, and Reports.
- **The board grows** to fill the height of the window, and two columns sit beside it: the engine, the current move's explanation and the review on one side, and the moves on the other, using the full height. Most games fit in the move list without scrolling.
- **Player bars** carry chips for rating, review accuracy, material lead and whose move it is (or check, mate, stalemate), with a solid score badge for the result.
- **The engine card** has one Analyse/Stop button, a depth chip, a large evaluation and score chips for each line (light when White is better, dark when Black is). When analysis is off it keeps its size and says how to start it.
- **The explanation card** shows the move's judgement, the move, its accuracy after a review, the explanation and the engine line. Long explanations scroll inside the card.
- **The review table** counts brilliant, great and best moves, inaccuracies, mistakes and blunders for each side. The three lines of review text are gone.
- **Navigation**, Flip and New board sit in one row under the moves. Choosing an engine file stays in Settings.
- Nothing changes size while you step through a game, review it or run the engine.

### Downloads

| System | File |
| --- | --- |
| Windows | `.msi` or `-setup.exe` (or the Microsoft Store, once listed) |
| macOS (Apple Silicon) | `.dmg` or `.app.zip` |
| Linux | `.deb` or `.AppImage` |

The macOS build is not signed or notarized. On first launch, right-click Chal and choose Open, or run `xattr -cr /Applications/Chal.app`. Windows may show a SmartScreen warning for the same reason: choose More info, then Run anyway.

## 1.0.1 (2026-12-16)

Two small fixes to the side panel, and the Microsoft Store package now carries Chal's own publisher details.

### Fixes

- The move list no longer jumps up and down while live analysis is on. The engine panel above it used to empty on every move and grow again as Stockfish found each line; it now keeps one height, with a row for each line in "Lines in live analysis" that fills in as the engine reports.
- Player names in the game list are readable again. A wide details column squeezed them down to "…".

### Microsoft Store

- The Store package (`.msix`) uses Chal's identity and publisher name from Partner Center, so it can be submitted as is.

### Downloads

| System | File |
| --- | --- |
| Windows | `.msi` or `-setup.exe` (or the Microsoft Store, once listed) |
| macOS (Apple Silicon) | `.dmg` or `.app.zip` |
| Linux | `.deb` or `.AppImage` |

The macOS build is not signed or notarized. On first launch, right-click Chal and choose Open, or run `xattr -cr /Applications/Chal.app`. Windows may show a SmartScreen warning for the same reason: choose More info, then Run anyway.

## 1.0.0 (2026-12-15)

Chal 1.0. Nothing in the app changes from 0.5.1: this release gives Chal a version number the Microsoft Store accepts, and it is the first version made for the Store.

- Chal can be published on the **Microsoft Store**. Each release now also builds a Store package (`.msix`), which Microsoft signs and installs from the Store.
- A [privacy policy](https://github.com/ririyad/chal/blob/main/docs/privacy.md): Chal collects nothing and only goes online when you ask it to download or update Stockfish.
- Syncing your Lichess and Chess.com games is still to come, in a 1.x update.

### Downloads

| System | File |
| --- | --- |
| Windows | `.msi` or `-setup.exe` (or the Microsoft Store, once listed) |
| macOS (Apple Silicon) | `.dmg` or `.app.zip` |
| Linux | `.deb` or `.AppImage` |

## 0.5.1 (2026-12-15)

Game review learns two new words: **Brilliant** and **Great**, as on Chess.com. The explanation card under the move list is also easier to read, and the side panel no longer jumps around while you step through a game.

### Game review

- Game review now finds **Brilliant** (!!) and **Great** (!) moves, as Chess.com's review does. A move is brilliant when it is the best move, or very nearly, and gives up a piece the opponent can take, yet the engine says it is sound, and you were not already winning easily. A move is great when it is the engine's choice and every other move would have been a mistake. Both show in the move list, the explanation panel, the eval graph and the review summary, and the explanation says what was sacrificed.
- To spot "only moves", the review now asks Stockfish for its two best lines in each position. With the default 1 second per move this takes no longer, but the search can end a little shallower.
- Databases are upgraded to store the second line. Earlier Chal versions can't open a database once this version has opened it. Games reviewed before this version show no Great moves until you review them again.

### Look and feel

- The explanation under the move list is easier to read: larger, brighter text on a lighter card, with a bar and a badge in the colour of the move's judgement.
- Stepping through a game no longer makes the side panel jump: the explanation card keeps one height, the move list changes only the cells that differ, and it scrolls by itself to keep the current move in view.

### Fixes

- On macOS, the file picker for Import PGN, Open PGN and the engine's Choose… now drops down from the top of Chal's window as a sheet. It used to open as a loose, half-drawn window over the board.

### Downloads

| System | File |
| --- | --- |
| Windows | `.msi` or `-setup.exe` |
| macOS (Apple Silicon) | `.dmg` or `.app.zip` |
| Linux | `.deb` or `.AppImage` |

The macOS build is not signed or notarized. On first launch, right-click Chal and choose Open, or run `xattr -cr /Applications/Chal.app`. Windows may show a SmartScreen warning for the same reason: choose More info, then Run anyway.

## 0.5.0 (2026-12-14)

Chal gets its own look and a Settings page: a new icon and a blue board, engine arrows on the board, control over how hard Stockfish works, and a way to update Stockfish from inside the app.

### Look and feel

- A new app icon: a white knight on a blue tile. It shows in the window, the taskbar or Dock, and the installers. On Windows it is also built into `chal.exe`.
- The board now has cream and dark blue squares to match the icon.
- The Game page uses the same dark buttons as the rest of the side panel.

### Engine

- During live analysis, the engine's moves are drawn on the board as arrows: green for the best move, light blue for the other lines. They follow Flip.
- **Check for a newer Stockfish** (in Settings) asks GitHub for the latest Stockfish release and offers to download it when it is newer than the one you use.

### Settings

- A new **Settings** tab beside Game and Database:
  - **Engine:** threads (default half your cores), hash table size (default 128 MB) and lines shown in live analysis (default 3).
  - **Game review:** depth per move (default 18) and time per move (default 1 s). A review stops at whichever comes first.
- Changes are saved at once, and a running analysis restarts with them.

### About and licences

- **About Chal and licences…** (in Settings) shows the version, the GPL licence, the source link and credits.
- A searchable **Licenses** page lists all 500 libraries built into Chal, with their licence texts.

### Building from source

- Chal now requires Rust 1.97 or newer. An older Rust stops with one clear message instead of a wall of errors; update with `rustup update stable`.

### Downloads

| System | File |
| --- | --- |
| Windows | `.msi` or `-setup.exe` |
| macOS (Apple Silicon) | `.dmg` or `.app.zip` |
| Linux | `.deb` or `.AppImage` |

The macOS build is not signed or notarized. On first launch, right-click Chal and choose Open, or run `xattr -cr /Applications/Chal.app`. Windows may show a SmartScreen warning for the same reason: choose More info, then Run anyway.

### Not in this release yet

Lichess and Chess.com sync is planned for a later release.

## 0.4.0 (2026-12-14)

Chal now reports on your play: where you make mistakes, what your style looks like and how your openings score against the masters. Reviews are saved, Stockfish downloads with one click, and the whole app has a cleaner look.

### Reports

- **Reports…** opens a window with two tabs. They read the player named in the Player filter box, so type your name there first.
- **Errors** lists every inaccuracy, mistake and blunder from your last 50 reviewed games, with counts by game phase, colour, clock time left and what went wrong (a missed or allowed tactic or mate, a piece left hanging). Click an entry to open that game at the move.
- **Style** measures how you win, checks and captures per game, castling side, game length, opening variety, sound sacrifices and accuracy by phase, each with a short plain-English reading.
- **Openings** (beside My games and Masters) shows a tree for the board's position: each move with your games and the masters' games, score bars, and the opponents' average rating. Click a move to play it.

### Game review

- A finished review of a game from a database is saved. Opening the game again shows the review straight away, without running the engine.

### Engine

- No Stockfish installed? **Download Stockfish** fetches the official Stockfish 19 build for your computer, checks it and uses it. The engine line now shows just its name, not the file path.

### Look and feel

- Player bars above and below the board show each side's name, rating, result and whose move it is, and follow Flip.
- The side panel has **Game** and **Database** pages. The moves show in numbered White and Black columns, with solid navigation buttons.
- The game list shows both players with colour discs and ratings, a result badge and a **Reviewed** mark. Sort by clicking the Players, Rating and Date headers. Filters fold away behind "Filters (N on)" with a Clear button. Source buttons show game counts, and imports show a progress bar.
- On the Database page, Up and Down move through the list and Enter opens the game.

### Fixes

- On Windows, the installed app no longer opens an empty console window beside Chal.

### Downloads

| System | File |
| --- | --- |
| Windows | `.msi` or `-setup.exe` |
| macOS (Apple Silicon) | `.dmg` or `.app.zip` |
| Linux | `.deb` or `.AppImage` |

The macOS build is not signed or notarized. On first launch, right-click Chal and choose Open, or run `xattr -cr /Applications/Chal.app`. Windows may show a SmartScreen warning for the same reason: choose More info, then Run anyway.

Building from source needs Rust 1.97 or newer (`rustup update stable`).

### Not in this release yet

Lichess and Chess.com sync is planned for a later release.

## 0.3.0 (2026-12-14)

Chal now keeps your games in databases, and game review can show you the whole game at a glance.

### Game databases

- Two databases are created on first start: **My games** and **Masters**. The side panel shows how many games each one holds.
- **Import into My games…** or **Import into Masters…** adds a PGN file in the background. It shows progress and can be stopped. Games already in the database are skipped, and broken games are listed in `import-errors.log` beside the databases.
- Large master collections import fast: about 6,000 games a second in our tests, so a million games take a few minutes.
- The game list switches between My games, Masters and an opened PGN file. Filter by player (and the colour they played), result, date range, ECO code and speed (bullet, blitz, rapid, classical, correspondence), and sort by date, player, rating, ECO or import order. Click a game to load it.
- **Find the board position** lists the games that reach the position on the board, whatever the move order. It searches the first 30 moves of each game.

### Game review

- After a review, an evaluation graph under the board shows how the game swung. Dots mark inaccuracies, mistakes and blunders; click the graph to jump to that move.
- The explanation panel shows the move's label (for example "?! Inaccuracy"), the explanation and the engine's line.
- Explanations name tactics: forks, pins, skewers, discovered attacks and back-rank mates, both for moves played and for the better moves the engine suggests.

### Downloads

| System | File |
| --- | --- |
| Windows | `.msi` or `-setup.exe` |
| macOS (Apple Silicon) | `.dmg` or `.app.zip` |
| Linux | `.deb` or `.AppImage` |

The macOS build is not signed or notarized. On first launch, right-click Chal and choose Open, or run `xattr -cr /Applications/Chal.app`. Windows may show a SmartScreen warning for the same reason: choose More info, then Run anyway.

### Not in this release yet

Lichess and Chess.com sync, reports (errors, style, openings), and one-click Stockfish download are planned for later releases.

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

The game database, Lichess and Chess.com sync, reports (errors, style, openings), and one-click Stockfish download are planned for later releases.
