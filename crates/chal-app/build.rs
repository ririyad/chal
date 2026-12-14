// SPDX-License-Identifier: GPL-3.0-or-later

fn main() {
    slint_build::compile("ui/app.slint").expect("failed to compile ui/app.slint");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_windows_icon();
    }
}

/// Puts the icon into chal.exe. A missing resource compiler only costs the
/// icon, so it warns instead of failing the build.
#[cfg(windows)]
fn embed_windows_icon() {
    let mut resource = winresource::WindowsResource::new();
    resource.set_icon("icons/chal.ico");
    if let Err(error) = resource.compile() {
        println!("cargo:warning=could not embed the app icon: {error}");
    }
}

#[cfg(not(windows))]
fn embed_windows_icon() {}
