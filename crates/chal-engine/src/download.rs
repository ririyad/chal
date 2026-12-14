// SPDX-License-Identifier: GPL-3.0-or-later
//! Downloads Stockfish from its official GitHub releases, unpacks the
//! engine into Chal's data folder and checks it answers `uci` like any
//! other engine Chal finds.
//!
//! The release is pinned, so every user of a Chal version gets the same,
//! known engine; a later Chal can move the pin forward. Stockfish's
//! "universal" builds pick the best code for the CPU when they start, so one
//! file per operating system and architecture is enough.

use std::fs::File;
use std::io::{self, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use thiserror::Error;

use crate::{FoundEngine, VerifyError, verify};

/// The Stockfish release Chal downloads unless the user picks a newer one
/// (see [`latest_stockfish_release`]).
pub const STOCKFISH_RELEASE: &str = "sf_19";

/// The GitHub API's answer for Stockfish's latest release.
const LATEST_URL: &str =
    "https://api.github.com/repos/official-stockfish/Stockfish/releases/latest";

/// Where the release files live; `{release}` and `{file}` are filled in.
const RELEASE_URL: &str = "https://github.com/official-stockfish/Stockfish/releases/download";

/// The release file for one platform and the engine inside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StockfishAsset {
    /// File name on the release page.
    pub archive: &'static str,
    /// The engine's file name inside the archive's `stockfish/` folder.
    pub binary: &'static str,
}

impl StockfishAsset {
    /// The asset for `os` and `arch` as Rust names them
    /// (`std::env::consts::OS` and `ARCH`), if Stockfish publishes one.
    pub fn for_platform(os: &str, arch: &str) -> Option<Self> {
        let (archive, binary) = match (os, arch) {
            ("macos", "aarch64" | "x86_64") => (
                "stockfish-macos-universal.tar.gz",
                "stockfish-macos-universal",
            ),
            ("windows", "x86_64") => (
                "stockfish-windows-x86-64-universal.zip",
                "stockfish-windows-x86-64-universal.exe",
            ),
            ("windows", "aarch64") => (
                "stockfish-windows-arm64-universal.zip",
                "stockfish-windows-arm64-universal.exe",
            ),
            ("linux", "x86_64") => (
                "stockfish-linux-x86-64-universal.tar.gz",
                "stockfish-linux-x86-64-universal",
            ),
            ("linux", "aarch64") => (
                "stockfish-linux-arm64-universal.tar.gz",
                "stockfish-linux-arm64-universal",
            ),
            _ => return None,
        };
        Some(Self { archive, binary })
    }

    /// The asset for the computer Chal runs on.
    pub fn for_this_computer() -> Option<Self> {
        Self::for_platform(std::env::consts::OS, std::env::consts::ARCH)
    }

    /// Where this asset of `release` (a tag such as `sf_19`) is downloaded.
    pub fn url(&self, release: &str) -> String {
        format!("{RELEASE_URL}/{release}/{}", self.archive)
    }
}

#[derive(Debug, Error)]
pub enum DownloadError {
    #[error("Stockfish has no download for this computer ({0})")]
    NoAssetForPlatform(String),
    #[error("could not download Stockfish: {0}")]
    Http(String),
    #[error("could not save Stockfish: {0}")]
    Io(#[from] io::Error),
    #[error("the download did not contain {0}")]
    MissingBinary(String),
    #[error("the downloaded engine does not work: {0}")]
    Verify(#[from] VerifyError),
    #[error("GitHub's answer about the latest Stockfish was not understood")]
    BadRelease,
}

impl From<ureq::Error> for DownloadError {
    fn from(error: ureq::Error) -> Self {
        DownloadError::Http(error.to_string())
    }
}

/// Asks GitHub for the tag of Stockfish's latest release, such as `sf_19`.
pub fn latest_stockfish_release() -> Result<String, DownloadError> {
    let mut response = agent()
        .get(LATEST_URL)
        .header("Accept", "application/vnd.github+json")
        .call()?;
    let text = response
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .read_to_string()?;
    release_tag(&text).ok_or(DownloadError::BadRelease)
}

#[derive(serde::Deserialize)]
struct Release {
    tag_name: String,
}

/// The tag in a GitHub release answer, if it looks like a Stockfish
/// release (`sf_` and a version), since it ends up in a URL and a folder.
fn release_tag(json: &str) -> Option<String> {
    let release: Release = serde_json::from_str(json).ok()?;
    release_version(&release.tag_name).map(|_| release.tag_name)
}

/// The version numbers of a release tag: `sf_17.1` gives `[17, 1]`.
pub fn release_version(tag: &str) -> Option<Vec<u32>> {
    let numbers = tag.strip_prefix("sf_")?;
    numbers.split('.').map(|part| part.parse().ok()).collect()
}

/// The version numbers in an engine's `id name`, such as "Stockfish 17.1"
/// or "Stockfish 18 by the Stockfish developers"; `None` for development
/// builds, whose names carry a date instead.
pub fn engine_version(name: &str) -> Option<Vec<u32>> {
    let version = name.strip_prefix("Stockfish ")?.split_whitespace().next()?;
    version.split('.').map(|part| part.parse().ok()).collect()
}

/// Downloads, unpacks and verifies Stockfish `release` (a tag such as
/// `sf_19`) into `engines_dir`, replacing an earlier download of the same
/// release. `progress` gets the bytes received so far and the total when
/// the server says it.
pub fn download_stockfish(
    engines_dir: &Path,
    release: &str,
    mut progress: impl FnMut(u64, Option<u64>),
) -> Result<FoundEngine, DownloadError> {
    if release_version(release).is_none() {
        return Err(DownloadError::BadRelease);
    }
    let asset = StockfishAsset::for_this_computer().ok_or_else(|| {
        DownloadError::NoAssetForPlatform(format!(
            "{} {}",
            std::env::consts::OS,
            std::env::consts::ARCH
        ))
    })?;
    let folder = engines_dir.join(format!("stockfish-{release}"));
    std::fs::create_dir_all(&folder)?;
    let archive = folder.join(format!("{}.part", asset.archive));
    fetch(&asset.url(release), &archive, &mut progress)?;
    let unpacked = unpack(&archive, &asset, &folder);
    // The archive is only needed until the engine is out of it.
    let _ = std::fs::remove_file(&archive);
    Ok(verify(&unpacked?)?)
}

fn fetch(
    url: &str,
    to: &Path,
    progress: &mut impl FnMut(u64, Option<u64>),
) -> Result<(), DownloadError> {
    let response = agent().get(url).call()?;
    let total = response
        .headers()
        .get("content-length")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse().ok());
    let mut body = response.into_body();
    let mut reader = body
        .with_config()
        // Stockfish archives are about 80 MB; the default cap is 10 MB.
        .limit(512 * 1024 * 1024)
        .reader();
    let mut file = File::create(to)?;
    let mut buffer = vec![0; 64 * 1024];
    let mut received = 0;
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        file.write_all(&buffer[..read])?;
        received += read as u64;
        progress(received, total);
    }
    file.flush()?;
    Ok(())
}

// rustls deprecates ring's provider because it lacks post-quantum key
// exchange. That protects secrets for decades; this fetches a public file,
// and aws-lc-rs (which has it) needs CMake and NASM on Windows.
#[allow(deprecated)]
fn agent() -> ureq::Agent {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .unversioned_rustls_crypto_provider(provider)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .user_agent(concat!(
            "Chal/",
            env!("CARGO_PKG_VERSION"),
            " (+https://github.com/ririyad/chal)"
        ))
        .build()
        .new_agent()
}

/// Takes the engine (and Stockfish's licence, which belongs with it) out of
/// the archive into `folder`, and returns the engine's path.
fn unpack(archive: &Path, asset: &StockfishAsset, folder: &Path) -> Result<PathBuf, DownloadError> {
    let binary = folder.join(asset.binary);
    let wanted = [
        (format!("stockfish/{}", asset.binary), binary.clone()),
        (
            "stockfish/Copying.txt".to_owned(),
            folder.join("Copying.txt"),
        ),
    ];
    let file = BufReader::new(File::open(archive)?);
    if asset.archive.ends_with(".zip") {
        unpack_zip(file, &wanted)?;
    } else {
        unpack_tar_gz(file, &wanted)?;
    }
    if !binary.is_file() {
        return Err(DownloadError::MissingBinary(asset.binary.to_owned()));
    }
    make_executable(&binary)?;
    Ok(binary)
}

fn unpack_tar_gz(source: impl Read, wanted: &[(String, PathBuf)]) -> Result<(), DownloadError> {
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(source));
    for entry in archive.entries()? {
        let mut entry = entry?;
        let name = entry.path()?.to_string_lossy().into_owned();
        if let Some((_, to)) = wanted.iter().find(|(path, _)| *path == name) {
            io::copy(&mut entry, &mut File::create(to)?)?;
        }
    }
    Ok(())
}

fn unpack_zip(
    source: impl Read + io::Seek,
    wanted: &[(String, PathBuf)],
) -> Result<(), DownloadError> {
    let mut archive = zip::ZipArchive::new(source).map_err(zip_error)?;
    for (name, to) in wanted {
        match archive.by_name(name) {
            Ok(mut entry) => {
                io::copy(&mut entry, &mut File::create(to)?)?;
            }
            Err(zip::result::ZipError::FileNotFound) => {}
            Err(error) => return Err(zip_error(error)),
        }
    }
    Ok(())
}

fn zip_error(error: zip::result::ZipError) -> DownloadError {
    DownloadError::Io(io::Error::other(error))
}

#[cfg(unix)]
fn make_executable(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAKE: StockfishAsset = StockfishAsset {
        archive: "stockfish-test.tar.gz",
        binary: "stockfish-test",
    };

    fn wanted(dir: &Path) -> Vec<(String, PathBuf)> {
        vec![
            (
                "stockfish/stockfish-test".to_owned(),
                dir.join("stockfish-test"),
            ),
            ("stockfish/Copying.txt".to_owned(), dir.join("Copying.txt")),
        ]
    }

    fn tar_gz(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        for (name, data) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append_data(&mut header, name, *data).unwrap();
        }
        builder.into_inner().unwrap().finish().unwrap()
    }

    fn zip_file(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
        for (name, data) in files {
            writer
                .start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn reads_the_latest_release_tag() {
        let json = r#"{"url":"x","tag_name":"sf_17.1","name":"Stockfish 17.1","assets":[]}"#;
        assert_eq!(release_tag(json).as_deref(), Some("sf_17.1"));
        assert_eq!(release_tag(r#"{"tag_name":"../evil"}"#), None);
        assert_eq!(release_tag(r#"{"tag_name":"stockfish-dev"}"#), None);
        assert_eq!(release_tag("not json"), None);
    }

    #[test]
    fn compares_release_and_engine_versions() {
        assert_eq!(release_version("sf_19"), Some(vec![19]));
        assert_eq!(release_version("sf_17.1"), Some(vec![17, 1]));
        assert_eq!(release_version("sf_"), None);
        assert_eq!(engine_version("Stockfish 17.1"), Some(vec![17, 1]));
        assert_eq!(
            engine_version("Stockfish 16 by the Stockfish developers"),
            Some(vec![16])
        );
        assert_eq!(engine_version("Stockfish dev-20240101-abcdef"), None);
        assert_eq!(engine_version("Komodo 14"), None);
        assert!(release_version("sf_19") > engine_version("Stockfish 17.1"));
        assert!(release_version("sf_17.1") > engine_version("Stockfish 17"));
    }

    #[test]
    fn picks_the_universal_build_for_each_platform() {
        let mac = StockfishAsset::for_platform("macos", "aarch64").unwrap();
        assert_eq!(mac.archive, "stockfish-macos-universal.tar.gz");
        let windows = StockfishAsset::for_platform("windows", "x86_64").unwrap();
        assert_eq!(windows.binary, "stockfish-windows-x86-64-universal.exe");
        assert_eq!(
            windows.url(STOCKFISH_RELEASE),
            "https://github.com/official-stockfish/Stockfish/releases/download/sf_19/stockfish-windows-x86-64-universal.zip"
        );
        assert!(StockfishAsset::for_platform("linux", "aarch64").is_some());
        assert_eq!(StockfishAsset::for_platform("freebsd", "x86_64"), None);
    }

    #[test]
    fn unpacks_only_the_engine_and_licence_from_a_tar_gz() {
        let dir = tempfile::tempdir().unwrap();
        let data = tar_gz(&[
            ("stockfish/README.md", b"readme"),
            ("stockfish/stockfish-test", b"engine"),
            ("stockfish/Copying.txt", b"GPL"),
        ]);
        unpack_tar_gz(data.as_slice(), &wanted(dir.path())).unwrap();
        assert_eq!(
            std::fs::read(dir.path().join("stockfish-test")).unwrap(),
            b"engine"
        );
        assert_eq!(
            std::fs::read(dir.path().join("Copying.txt")).unwrap(),
            b"GPL"
        );
        assert!(!dir.path().join("README.md").exists());
    }

    #[test]
    fn unpacks_a_zip() {
        let dir = tempfile::tempdir().unwrap();
        let data = zip_file(&[
            ("stockfish/stockfish-test", b"engine"),
            ("stockfish/src/x.cpp", b""),
        ]);
        unpack_zip(io::Cursor::new(data), &wanted(dir.path())).unwrap();
        assert_eq!(
            std::fs::read(dir.path().join("stockfish-test")).unwrap(),
            b"engine"
        );
    }

    #[test]
    fn reports_an_archive_without_the_engine() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("x.tar.gz");
        std::fs::write(&archive, tar_gz(&[("stockfish/README.md", b"readme")])).unwrap();
        let error = unpack(&archive, &FAKE, dir.path()).unwrap_err();
        assert!(matches!(error, DownloadError::MissingBinary(_)), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn the_unpacked_engine_can_run() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("x.tar.gz");
        std::fs::write(
            &archive,
            tar_gz(&[("stockfish/stockfish-test", b"#!/bin/sh\n")]),
        )
        .unwrap();
        let binary = unpack(&archive, &FAKE, dir.path()).unwrap();
        let mode = std::fs::metadata(binary).unwrap().permissions().mode();
        assert_eq!(mode & 0o111, 0o111);
    }
}
