// SPDX-License-Identifier: GPL-3.0-or-later
//! Native file pickers attached to Chal's window.
//!
//! A blocking picker runs its own modal loop inside a Slint callback. On
//! macOS that loop fights winit's event loop, so the panel can open as a
//! loose, half-drawn window over the board. The async picker with a parent
//! window opens as a sheet on Chal's window instead (owner-modal on
//! Windows), and Slint keeps drawing while it is open.

use std::path::PathBuf;

use rfd::AsyncFileDialog;
use slint::ComponentHandle;

use crate::ui::MainWindow;

/// A picker for PGN files.
pub fn pgn_dialog() -> AsyncFileDialog {
    AsyncFileDialog::new()
        .add_filter("PGN files", &["pgn"])
        .add_filter("All files", &["*"])
}

/// Shows `dialog` on `window` and calls `chosen` with the picked file, if
/// any, once the picker closes.
pub fn pick_file(
    window: &MainWindow,
    dialog: AsyncFileDialog,
    chosen: impl FnOnce(&MainWindow, PathBuf) + 'static,
) {
    let dialog = dialog.set_parent(&window.window().window_handle());
    let weak = window.as_weak();
    // Fails only when no event loop runs, and pickers open from callbacks,
    // which always run inside it.
    let _ = slint::spawn_local(async move {
        let Some(file) = dialog.pick_file().await else {
            return;
        };
        if let Some(window) = weak.upgrade() {
            chosen(&window, file.path().to_path_buf());
        }
    });
}

/// Shows `dialog` as a save panel on `window` and calls `chosen` with where
/// to save, if the user says. The panel itself asks before replacing a file.
pub fn pick_save(
    window: &MainWindow,
    dialog: AsyncFileDialog,
    chosen: impl FnOnce(&MainWindow, PathBuf) + 'static,
) {
    let dialog = dialog.set_parent(&window.window().window_handle());
    let weak = window.as_weak();
    // As in `pick_file`, this always runs inside the event loop.
    let _ = slint::spawn_local(async move {
        let Some(file) = dialog.save_file().await else {
            return;
        };
        if let Some(window) = weak.upgrade() {
            chosen(&window, file.path().to_path_buf());
        }
    });
}
