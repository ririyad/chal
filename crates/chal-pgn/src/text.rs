// SPDX-License-Identifier: GPL-3.0-or-later
//! Decoding PGN text. New files are UTF-8, but many older ones, master
//! collections included, were written on Windows in its Western encoding.

/// Windows-1252's characters for bytes 0x80 to 0x9F. The other bytes mean
/// the same as in Unicode; the five unused ones keep their control code.
const HIGH_CONTROLS: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}',
    '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
];

/// `bytes` as UTF-8 or, when they are not valid UTF-8, as Windows-1252
/// (which also covers Latin-1).
pub fn decode(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => bytes.iter().map(|&byte| windows_1252(byte)).collect(),
    }
}

fn windows_1252(byte: u8) -> char {
    match byte {
        0x80..=0x9f => HIGH_CONTROLS[usize::from(byte - 0x80)],
        _ => char::from(byte),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_utf8_and_older_windows_text() {
        assert_eq!(decode("Müller".as_bytes()), "Müller");
        assert_eq!(decode(b"M\xfcller"), "Müller");
        assert_eq!(decode(b"\x8aahovi\xe6 \x96 \x9f"), "Šahoviæ – Ÿ");
        assert_eq!(decode(b"plain"), "plain");
    }
}
