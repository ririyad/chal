# Chal

Chal (চাল, Bangla for "a chess move") is a free, open-source chess database and
analysis app for macOS, Windows and Linux. Keep your games in your own
database, let Stockfish review them, and get every move explained in plain
English, all on your own computer, with no account and no subscription.

Chal is a native app written in Rust with a [Slint](https://slint.dev) UI: no
browser engine inside.

![A reviewed game in Chal: the game's chips in the top bar, the board with engine arrows and the evaluation graph, the engine's lines, the explanation of the current move, the review table, and the move list with each move judged](docs/screenshot.png)

## What it does

- **Review your games.** Stockfish checks every move and marks it Best, Good,
  Inaccuracy, Mistake or Blunder. Each move gets a plain-English explanation:
  what it did, what it changed, the tactic you missed and the better move.
- **Keep a database.** Import PGN files into **My games** and a separate
  **Masters** database. Filter by player, result, date, opening or speed, and
  find every game that reaches the position on the board.
- **See your patterns.** Reports list your recurring errors, describe your
  playing style and score your openings against the masters.
- **Analyse live.** An eval bar, the engine's best lines and arrows on the
  board follow every position you look at.

## Install

Download the file for your system from the
[latest release](https://github.com/ririyad/chal/releases/latest):

| System | File |
| --- | --- |
| Windows | `.msi` or `-setup.exe` |
| macOS (Apple Silicon) | `.dmg` or `.app.zip` |
| Linux | `.deb` or `.AppImage` |

The builds are not signed yet, so your system will warn you the first time:

- **macOS:** right-click Chal and choose Open, or run
  `xattr -cr /Applications/Chal.app`.
- **Windows:** if SmartScreen appears, choose More info, then Run anyway.

## Your first ten minutes

1. **Get Stockfish.** Chal finds an installed Stockfish on its own. If you do
   not have one, click **Download Stockfish** and Chal fetches the official
   build for you. (Stockfish is not bundled with Chal.)
2. **Bring in your games.** Export your games as a PGN file (Lichess and
   Chess.com both offer this on your profile), then choose
   **Import into My games…** on the Database page. Big files import in the
   background.
3. **Open a game.** Click it in the game list. Step through the moves with the
   arrow keys, or click any move. **F** flips the board.
4. **Review it.** Click **Review game**. When it finishes, read the
   explanation beside each move, and click the evaluation graph under the
   board to jump to the turning points. The review is saved, so it opens
   instantly next time.
5. **Find your habits.** Open **Filters** on the Database page, type your
   name in the **Player** box, then open **Reports…** to see your errors and
   your style. **Openings** shows how your moves score against the masters.

Want a quick look at a position instead? Play the moves on the board and press
**Space** (or **Analyse**) for live analysis. Engine strength and review depth are in
**Settings**.

## Build from source

You need Rust 1.97 or newer ([rustup.rs](https://rustup.rs); update with
`rustup update stable`).

```
git clone https://github.com/ririyad/chal
cd chal
cargo run --release --bin chal
```

On Linux, install the fontconfig, xkbcommon, X11 or Wayland and ALSA
(`libasound2-dev`) development packages first.

What changed in each version is in [CHANGELOG.md](CHANGELOG.md). Lichess and
Chess.com sync is planned for a later release.

## License

Chal is licensed under the GNU General Public License v3.0 or later. See
[LICENSE](LICENSE).
