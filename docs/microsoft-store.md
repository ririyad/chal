# Publishing Chal on the Microsoft Store

Chal goes to the Store as an MSIX package. The Store signs MSIX packages and
hosts them for free, so Chal needs no code-signing certificate for it. (A plain
`.msi` or `.exe` could be listed too, but only if it is signed with a
certificate from a trusted authority, which costs money every year.)

## One-time setup

1. **Open a developer account** at <https://storedeveloper.microsoft.com>
   as an individual developer, with your personal Microsoft account. It is
   free; Microsoft checks your identity with a photo of a government ID and
   a selfie.
2. **Reserve the name**: in Partner Center, Apps and games > New product >
   MSIX or PWA app, name "Chal" (if it is taken, choose another such as
   "Chal Chess").
3. **Copy the identity**: open the app, then Product management > Product
   identity. Put its three values into `packaging/msix/identity.json`:
   - `Package/Identity/Name` -> `name`
   - `Package/Identity/Publisher` (starts with `CN=`) -> `publisher`
   - `Package/Properties/PublisherDisplayName` -> `publisher_display_name`

   These values are public (they are part of every Store package), so they
   are committed to the repository.

## Each release

1. Publish the GitHub release as usual. The Release workflow's Windows job
   also builds `Chal-<version>-x64.msix`.
2. Open the workflow run (Actions > Release) and download the
   **chal-Microsoft-Store** artifact. Unzip it to get the `.msix`.
3. In Partner Center, start a new submission for Chal and upload the
   `.msix` under Packages. The Store needs a package version whose first
   part is at least 1, so the package adds one to Chal's first number and
   ends in `.0`: Chal 0.5.1 is package 1.5.1.0, Chal 1.0.0 will be 2.0.0.0.
   The app's About box still shows Chal's own version.
4. Submit. Certification usually takes from a few hours to three working
   days.

## First submission: what Partner Center asks for

- **Pricing and availability**: Free; all markets, or the ones you want.
- **Properties**: category Games > Board, or Utilities & tools. Privacy
  policy URL:
  <https://github.com/ririyad/chal/blob/main/docs/privacy.md>. Website
  and support: <https://github.com/ririyad/chal>.
- **Age ratings**: the IARC questionnaire. Chal has no violence, no user
  communication and no purchases, so it should come out as suitable for all
  ages.
- **Packages**: the `.msix`. Partner Center asks why the app needs the
  restricted capability `runFullTrust`. Suggested answer: "Chal is a
  desktop (Win32) app written in Rust. runFullTrust is required for every
  packaged Win32 app. It also starts the Stockfish chess engine as a
  separate process to analyse games."
- **Store listing** (English): a description (the README's first part works),
  at least one screenshot of 1366 x 768 or larger (`docs/screenshot.png`
  or new ones), and short features such as "Game review that explains every
  move", "Personal and master game databases", "Opening statistics".
- **Notes for certification**: "Chal does not bundle a chess engine. To try
  analysis, open Settings and click Download Stockfish: it fetches the
  official release from github.com/official-stockfish. The app works
  without it for viewing and importing PGN games."

## Things to know

- Inside the Store package, Windows keeps Chal's settings and databases in
  the package's private copy of the AppData folder. A Store install
  therefore starts with its own data even when the `.msi` build is also
  installed; uninstalling the Store app deletes that data.
- Downloading Stockfish is done only when the user clicks, and Stockfish is
  a separate program (GPLv3) that is not part of Chal's code, which is what
  the Store's rules on downloaded code expect. If certification objects,
  the fallback is to point users to install Stockfish themselves, or with
  `winget install Stockfish.Stockfish`.
- The package is x64 only. Windows on Arm runs it through emulation; a
  native arm64 package can be added later.
- To regenerate the tile images after changing the icon, run
  `python3 scripts/msix_assets.py` (needs `pip install cairosvg`).
