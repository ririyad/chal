# Chal

Chal (চাল, pronounced /t͡ʃal/, Bangla for "a chess move") is a free, open-source chess database and
analysis app for macOS, Windows and Linux. Keep your games in your own
database, let Stockfish review them, and get every move explained in plain
English, all on your own computer, with no account and no subscription.

Chal is a native app written in Rust with a [Slint](https://slint.dev) UI: no
browser engine inside.

![A reviewed game in Chal: Morphy's Opera Game at 10.Nxb5, marked brilliant on the board with teal squares and a !! badge, with engine arrows and lines, the explanation of the move, the evaluation graph, the review table and the move list with each move judged](docs/screenshot.png)

## What it does

- **Review your games.** Stockfish checks every move and marks it Brilliant,
  Great, Best, Good, Inaccuracy, Mistake or Blunder. Each move gets a
  plain-English explanation: what it did, what it changed, the tactic you
  missed and the better move.
- **See the verdict on the board.** After a review, the last move's squares
  take its judgement's colour, red for a blunder and green for the best move,
  with a badge (★, !!, !, ?!, ?, ??) on the square the piece went to. Moves and
  captures play a wooden click as you step through a game (switch it off in
  Settings).
- **Keep two databases.** Save games you played in **My games** and games you
  collect for study in **Reference games**. Your previous **Masters** database
  appears under the new name automatically. Search by player, event, opening
  or year, then export or remove one or many games at a time.
- **See how a resigned game would have ended.** Press **Play it out** and
  Stockfish plays both sides to the finish.
- **Study openings.** Compare scores in **My games** and **Reference games**
  at each move and see which of your games reached that position.
- **Work offline.** Your games stay on your computer. If you like, Chal can
  copy your own games from Lichess and Chess.com with one click.
- **See your patterns.** Reports list your recurring errors, blunders first,
  and describe your playing style, for you or any other player.
- **See if you are getting better.** Progress compares your last months with the
  months before, and tells a real change from luck.
- **Analyse live.** An eval bar, the engine's best lines and arrows on the
  board follow every position you look at.

## A closer look

**A blunder explained.** Ding Liren's 55.Rf2 in the last game of the 2024 World
Championship.

![A blunder in Chal: Ding Liren's 55.Rf2 in game 14 of the 2024 World Championship, its squares red with a ?? badge, and the explanation saying that Black's best answer Rxf2 wins the rook and that Ra4 was better](docs/screenshot-blunder.png)

**Your games in one list.** Search, sort and tick them, see which ones are
reviewed, and look at a game without opening it.

![The Database page in Chal: a table of grandmaster games with ratings, results, dates, openings and a tick for each reviewed game, beside a small board showing the chosen game](docs/screenshot-database.png)

**Compare your openings with reference games.** Click a move to go deeper.

![The Openings page after 1.e4 c5 compares personal and reference scores and lists games that reached the position](docs/screenshot-openings.png)

**Reports on your play.** Where the mistakes happen, and how you win. Here are
ten of Magnus Carlsen's games.

| Errors | Style |
| --- | --- |
| ![The error report: counts of inaccuracies, mistakes and blunders by phase, by colour and by what went wrong, beside a list of every error and a board showing the chosen one](docs/screenshot-errors.png) | ![The style profile: how the player wins, checks and captures per game, castling, game length, opening variety, sacrifices and accuracy by phase, each with a sentence explaining it](docs/screenshot-style.png) |

**Your online games, only if you want them.** Chal goes online for this only
when you press Sync now.

<img src="docs/screenshot-sync.png" width="620" alt="The Lichess and Chess.com section in Settings, marked optional, with an empty username box for each site">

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
   Chess.com both offer this on your profile), then click **Import PGN…** on
   the first page. Big files import in the background. Or add your Lichess or Chess.com username in **Settings** and
   press **Sync now**; this is optional, and the only time Chal contacts those
   sites.
3. **Open a game.** Click it in the **Database** to see it beside the list, and
   double-click it to open it. Step through the moves with the arrow keys, or
   click any move. **F** flips the board.
   If you copied a game, select a database, choose **Paste PGN…**, paste
   the full PGN or just the moves, and click **Open game**. Chal remembers
   the selected database as the suggested save destination. You can also
   browse a PGN file with **Open file…**. Opening a game leaves it unsaved.
4. **Review it.** Click **Review game**. When it finishes, read the
   explanation of each move, and click the evaluation graph beside the board
   to jump to the turning points. The review is saved, so it opens instantly
   next time. To review many games in one go, tick them in the **Database**
   and press **Review**, or press **Review all**.
5. **Save a game and try your own ideas.** Check the destination below the
   moves. Use the arrow to change it, or **Choose database…** if you opened
   a file or entered moves by hand. Click **Save to My games** or
   **Save to Reference games** to confirm. Chal keeps new side lines in
   that database automatically. **Export…** writes a PGN file.
6. **Find your habits.** Choose your name at the top of **Reports** to see your
   errors and your style. Chal remembers your selection. **Openings** compares
   your results with those in **Reference games**.

Want a quick look at a position instead? Play the moves on the board of the
**Game** page and press **Space** (or **Live analysis**). Engine strength and
review depth are in **Settings**, and so is the colour of the board.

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

What changed in each version is in [CHANGELOG.md](CHANGELOG.md), and when Chal
goes online is in the [privacy policy](docs/privacy.md): only when you press a
button that says so.

## License

Chal is licensed under the GNU General Public License v3.0 or later. See
[LICENSE](LICENSE).
