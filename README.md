# Chal

Chal (চাল, Bangla for "a chess move") is a free, open-source chess database and
analysis app for macOS, Windows and Linux. It is a native app written in Rust
with a [Slint](https://slint.dev) UI: no browser engine inside.

> **Status:** early development. The app currently opens a window with a
> placeholder board. See [CLAUDE.md](CLAUDE.md) for the v1 plan.

## Planned for v1

- Your own game database, with PGN import and a separate master database.
- Sync of your games from Lichess and Chess.com.
- Game review with Stockfish: every move classified and explained in plain
  English.
- Reports: your recurring errors, your style profile and your opening stats.
- Annotated PGN export and import, for use with other tools.

Chal uses the Stockfish engine already installed on your computer, or
downloads it for you when you ask. Stockfish is not bundled.

## Build from source

You need Rust 1.97 or newer ([rustup.rs](https://rustup.rs); update with
`rustup update stable`).

```
git clone https://github.com/ririyad/chal
cd chal
cargo run --release --bin chal
```

On Linux, install the fontconfig, xkbcommon and X11 or Wayland development
packages first.

## License

Chal is licensed under the GNU General Public License v3.0 or later. See
[LICENSE](LICENSE).
