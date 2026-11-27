// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Maika Namuo

//! Embeds the icon and version information in the Windows executable.

fn main() {
    #[cfg(windows)]
    windows_resources();
}

#[cfg(windows)]
fn windows_resources() {
    const ICON: &str = "packaging/windows/openmeters.ico";
    println!("cargo:rerun-if-changed={ICON}");
    let mut resources = winresource::WindowsResource::new();
    resources
        .set_icon(ICON)
        .set("ProductName", "OpenMeters")
        .set("FileDescription", "OpenMeters")
        .set("OriginalFilename", "openmeters.exe")
        .set(
            "LegalCopyright",
            "Copyright (C) 2026 Maika Namuo. GPL-3.0-or-later.",
        );
    if let Err(err) = resources.compile() {
        // A missing resource compiler only costs the icon, not the build.
        println!("cargo:warning=Windows resources not embedded: {err}");
    }
}
