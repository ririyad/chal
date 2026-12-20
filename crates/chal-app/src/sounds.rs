// SPDX-License-Identifier: GPL-3.0-or-later
//! Move sounds, as on Lichess and Chess.com: a wooden click for a move and a
//! heavier one for a capture. Sounds play on their own thread, which opens
//! the audio device the first time a sound is asked for; without a device
//! Chal stays silent.

use std::cell::Cell;
use std::num::NonZero;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, OnceLock};

use rodio::buffer::SamplesBuffer;

const MOVE_WAV: &[u8] = include_bytes!("../sounds/move.wav");
const CAPTURE_WAV: &[u8] = include_bytes!("../sounds/capture.wav");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sound {
    Move,
    Capture,
}

impl Sound {
    /// The sound for a move written in SAN: captures (including a capture
    /// that gives check) get the capture sound, everything else the move one.
    pub fn for_san(san: &str) -> Self {
        if san.contains('x') {
            Self::Capture
        } else {
            Self::Move
        }
    }
}

thread_local! {
    static ENABLED: Cell<bool> = Cell::new(crate::settings::Settings::load().sounds);
}

/// Turns move sounds on or off, as Settings says.
pub fn set_enabled(enabled: bool) {
    ENABLED.with(|cell| cell.set(enabled));
}

/// Plays `sound` unless sounds are off. Never blocks.
pub fn play(sound: Sound) {
    if ENABLED.with(Cell::get) {
        // The player thread has gone only if the audio device failed;
        // silence is then the right outcome.
        let _ = player().send(sound);
    }
}

fn player() -> &'static Sender<Sound> {
    static PLAYER: OnceLock<Sender<Sound>> = OnceLock::new();
    PLAYER.get_or_init(|| {
        let (send, receive) = channel::<Sound>();
        std::thread::spawn(move || {
            let Ok(mut sink) = rodio::DeviceSinkBuilder::open_default_sink() else {
                return;
            };
            sink.log_on_drop(false);
            let move_sound = Clip::decode(MOVE_WAV);
            let capture_sound = Clip::decode(CAPTURE_WAV);
            for sound in receive {
                let clip = match sound {
                    Sound::Move => &move_sound,
                    Sound::Capture => &capture_sound,
                };
                if let Some(clip) = clip {
                    sink.mixer().add(clip.buffer());
                }
            }
        });
        send
    })
}

/// A decoded sound, ready to play as often as needed.
#[derive(Debug, PartialEq)]
struct Clip {
    channels: NonZero<u16>,
    sample_rate: NonZero<u32>,
    samples: Arc<[f32]>,
}

impl Clip {
    fn buffer(&self) -> SamplesBuffer {
        SamplesBuffer::new(self.channels, self.sample_rate, self.samples.to_vec())
    }

    /// Reads a 16-bit PCM WAV file, the only kind Chal ships.
    fn decode(wav: &[u8]) -> Option<Self> {
        if wav.get(0..4)? != b"RIFF" || wav.get(8..12)? != b"WAVE" {
            return None;
        }
        let mut format = None;
        let mut rest = wav.get(12..)?;
        while rest.len() >= 8 {
            let id = rest.get(0..4)?;
            let size =
                usize::try_from(u32::from_le_bytes(rest.get(4..8)?.try_into().ok()?)).ok()?;
            let body = rest.get(8..8 + size)?;
            match id {
                b"fmt " => {
                    let le16 = |at: usize| {
                        Some(u16::from_le_bytes(body.get(at..at + 2)?.try_into().ok()?))
                    };
                    let pcm = le16(0)? == 1 && le16(14)? == 16;
                    let channels = NonZero::new(le16(2)?)?;
                    let rate = NonZero::new(u32::from_le_bytes(body.get(4..8)?.try_into().ok()?))?;
                    format = pcm.then_some((channels, rate));
                }
                b"data" => {
                    let (channels, sample_rate) = format?;
                    let (pairs, _) = body.as_chunks::<2>();
                    let samples = pairs
                        .iter()
                        .map(|&pair| f32::from(i16::from_le_bytes(pair)) / 32768.0)
                        .collect();
                    return Some(Self {
                        channels,
                        sample_rate,
                        samples,
                    });
                }
                _ => {}
            }
            // Chunks are padded to an even length.
            rest = rest.get(8 + size + size % 2..)?;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_sounds_decode() {
        for wav in [MOVE_WAV, CAPTURE_WAV] {
            let clip = Clip::decode(wav).unwrap();
            assert_eq!(clip.channels.get(), 1);
            assert_eq!(clip.sample_rate.get(), 44_100);
            assert!(clip.samples.len() > 4_000);
        }
    }

    #[test]
    fn rejects_what_is_not_a_wav() {
        assert_eq!(Clip::decode(b"not a sound"), None);
        assert_eq!(Clip::decode(&MOVE_WAV[..40]), None);
    }

    #[test]
    fn captures_get_the_capture_sound() {
        assert_eq!(Sound::for_san("Nxe5+"), Sound::Capture);
        assert_eq!(Sound::for_san("exd8=Q#"), Sound::Capture);
        assert_eq!(Sound::for_san("O-O"), Sound::Move);
        assert_eq!(Sound::for_san("e8=Q+"), Sound::Move);
    }
}
