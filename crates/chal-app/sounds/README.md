# Move sounds

`move.wav` and `capture.wav` are the "standard" move and capture sounds of
[Lichess](https://github.com/lichess-org/lila) (`public/sound/standard/Move.mp3`
and `Capture.mp3`), converted to 16-bit mono WAV at 44.1 kHz with
`ffmpeg -i Move.mp3 -ac 1 -ar 44100 -sample_fmt s16 move.wav`.

They are licensed under the GNU Affero General Public License, version 3 or
later, like the rest of Lichess's sounds that its COPYING.md does not list
separately. Section 13 of the GPLv3 allows Chal to include them; they keep
their AGPL terms.
