// SPDX-License-Identifier: GPL-3.0-or-later
//! The About window and its Licenses page. The list of libraries comes from
//! `licenses/third-party.toml`, written by `scripts/third_party_licenses.py`.

use std::cell::RefCell;

use serde::Deserialize;
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::ui::{AboutWindow, LicenseRow};

const THIRD_PARTY: &str = include_str!("../licenses/third-party.toml");

#[derive(Debug, Default, Deserialize)]
struct ThirdParty {
    #[serde(rename = "crate", default)]
    crates: Vec<Library>,
    #[serde(rename = "text", default)]
    texts: Vec<LicenseText>,
}

#[derive(Debug, Deserialize)]
struct Library {
    name: String,
    version: String,
    license: String,
    repository: String,
    texts: Vec<usize>,
}

#[derive(Debug, Deserialize)]
struct LicenseText {
    body: String,
}

thread_local! {
    static WINDOW: RefCell<Option<AboutWindow>> = const { RefCell::new(None) };
    static LIBRARIES: RefCell<ThirdParty> = RefCell::new(ThirdParty::default());
    /// Indexes into the libraries of the rows the search shows.
    static SHOWN: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
}

/// Opens the About window, or brings it back.
pub fn open() {
    let about = WINDOW.with(|window| {
        let mut window = window.borrow_mut();
        if window.is_none() {
            *window = create();
        }
        window.as_ref().map(ComponentHandle::clone_strong)
    });
    if let Some(about) = about {
        let _ = about.show();
    }
}

fn create() -> Option<AboutWindow> {
    let about = AboutWindow::new().ok()?;
    let libraries = toml::from_str::<ThirdParty>(THIRD_PARTY).unwrap_or_default();
    about.set_version(env!("CARGO_PKG_VERSION").into());
    about.set_count(libraries.crates.len().to_string().into());
    LIBRARIES.with(|stored| *stored.borrow_mut() = libraries);
    show_matching(&about);
    let weak = about.as_weak();
    about.on_chosen(move |index| {
        if let Some(about) = weak.upgrade() {
            choose(&about, index);
        }
    });
    let weak = about.as_weak();
    about.on_search_changed(move || {
        if let Some(about) = weak.upgrade() {
            show_matching(&about);
        }
    });
    Some(about)
}

/// Lists the libraries whose name or licence contains the search text.
fn show_matching(about: &AboutWindow) {
    let search = about.get_search().to_lowercase();
    let (shown, rows): (Vec<usize>, Vec<LicenseRow>) = LIBRARIES.with(|libraries| {
        libraries
            .borrow()
            .crates
            .iter()
            .enumerate()
            .filter(|(_, library)| matches(library, &search))
            .map(|(index, library)| (index, row(library)))
            .unzip()
    });
    SHOWN.with(|stored| *stored.borrow_mut() = shown);
    about.set_rows(ModelRc::new(VecModel::from(rows)));
    about.set_selected(-1);
    about.set_license_text("Choose a library to read its licence.".into());
}

fn matches(library: &Library, search: &str) -> bool {
    search.is_empty()
        || library.name.to_lowercase().contains(search)
        || library.license.to_lowercase().contains(search)
}

fn row(library: &Library) -> LicenseRow {
    LicenseRow {
        name: library.name.as_str().into(),
        version: library.version.as_str().into(),
        license: library.license.as_str().into(),
    }
}

fn choose(about: &AboutWindow, index: i32) {
    let text = SHOWN.with(|shown| {
        let shown = shown.borrow();
        let library = usize::try_from(index)
            .ok()
            .and_then(|i| shown.get(i).copied())?;
        LIBRARIES.with(|libraries| {
            let libraries = libraries.borrow();
            let library_entry = libraries.crates.get(library)?;
            Some(license_text(library_entry, &libraries.texts))
        })
    });
    if let Some(text) = text {
        about.set_license_text(text.into());
    }
}

/// The heading for a library and its licence files, or a pointer to the
/// standard text when the package ships none.
fn license_text(library: &Library, texts: &[LicenseText]) -> String {
    let mut out = format!(
        "{} {}\nLicence: {}\n",
        library.name, library.version, library.license
    );
    if !library.repository.is_empty() {
        out.push_str(&format!("Source: {}\n", library.repository));
    }
    let bodies: Vec<&str> = library
        .texts
        .iter()
        .filter_map(|&i| texts.get(i))
        .map(|text| text.body.as_str())
        .collect();
    if bodies.is_empty() {
        out.push_str(
            "\nThis package ships no separate licence file. The standard text of its \
             licence is at https://spdx.org/licenses/.\n",
        );
    }
    for body in bodies {
        out.push('\n');
        out.push_str(body);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundled() -> ThirdParty {
        toml::from_str(THIRD_PARTY).expect("third-party.toml parses")
    }

    #[test]
    fn bundled_list_names_slint_and_shakmaty() {
        let libraries = bundled();
        assert!(libraries.crates.len() > 100);
        for name in ["slint", "shakmaty", "rusqlite"] {
            assert!(
                libraries.crates.iter().any(|library| library.name == name),
                "{name} is listed"
            );
        }
    }

    #[test]
    fn every_text_index_is_valid() {
        let libraries = bundled();
        for library in &libraries.crates {
            for &i in &library.texts {
                assert!(
                    i < libraries.texts.len(),
                    "{} points past the texts",
                    library.name
                );
            }
        }
    }

    #[test]
    fn listed_versions_match_the_lock_file() {
        let lock = include_str!("../../../Cargo.lock");
        for library in bundled().crates {
            let entry = format!(
                "name = \"{}\"\nversion = \"{}\"",
                library.name, library.version
            );
            assert!(lock.contains(&entry), "{entry} is in Cargo.lock");
        }
    }

    #[test]
    fn license_text_points_to_spdx_without_files() {
        let library = Library {
            name: "tiny".into(),
            version: "1.0.0".into(),
            license: "MIT".into(),
            repository: String::new(),
            texts: Vec::new(),
        };
        let text = license_text(&library, &[]);
        assert!(text.starts_with("tiny 1.0.0\nLicence: MIT\n"));
        assert!(text.contains("spdx.org"));
    }

    #[test]
    fn search_matches_name_or_licence() {
        let library = Library {
            name: "Shakmaty".into(),
            version: "0.30.3".into(),
            license: "GPL-3.0-or-later".into(),
            repository: String::new(),
            texts: Vec::new(),
        };
        assert!(matches(&library, ""));
        assert!(matches(&library, "shak"));
        assert!(matches(&library, "gpl"));
        assert!(!matches(&library, "mit"));
    }
}
