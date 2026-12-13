// SPDX-License-Identifier: GPL-3.0-or-later
//! Detection against copies of the fake engine in a temporary folder.

use std::fs;
use std::path::{Path, PathBuf};

use chal_engine::{VerifyError, candidates_in, find_stockfish, verify};

const FAKE: &str = env!("CARGO_BIN_EXE_chal-fake-engine");

fn exe(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

fn copy_fake(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(exe(name));
    fs::copy(FAKE, &path).expect("copy the fake engine");
    path
}

#[test]
fn verify_accepts_stockfish_and_rejects_others() {
    let dir = tempfile::tempdir().unwrap();
    let good = copy_fake(dir.path(), "stockfish");
    let other = copy_fake(dir.path(), "stockfish-other");
    assert_eq!(verify(&good).unwrap().name, "Stockfish 17 (fake)");
    assert!(matches!(
        verify(&other),
        Err(VerifyError::NotStockfish(name)) if name == "Other Engine 1.0"
    ));
    assert!(verify(&dir.path().join("missing")).is_err());
}

#[test]
fn candidates_are_files_named_stockfish_including_one_folder_down() {
    let dir = tempfile::tempdir().unwrap();
    let top = copy_fake(dir.path(), "stockfish");
    let sub = dir.path().join("stockfish-17");
    fs::create_dir(&sub).unwrap();
    let nested = copy_fake(&sub, "stockfish-macos-m1-apple-silicon");
    copy_fake(dir.path(), "crafty");
    fs::write(dir.path().join("stockfish.txt"), "readme").unwrap();

    let found = candidates_in(&[dir.path().to_owned(), dir.path().to_owned()]);
    assert!(found.contains(&top));
    assert!(found.contains(&nested));
    assert!(
        found
            .iter()
            .all(|p| !p.ends_with("crafty") && !p.ends_with(exe("crafty")))
    );
    // Listed once even though the folder was given twice.
    assert_eq!(found.iter().filter(|p| **p == top).count(), 1);
}

#[test]
fn find_prefers_extra_dirs_and_skips_impostors() {
    let dir = tempfile::tempdir().unwrap();
    // Sorted first, but not Stockfish, so it must be skipped.
    copy_fake(dir.path(), "stockfish-a-other");
    let real = copy_fake(dir.path(), "stockfish-b");
    let found = find_stockfish(&[dir.path().to_owned()]).unwrap();
    assert_eq!(found.path, real);
}
