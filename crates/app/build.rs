// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Embeds the icons from `assets/`: resource 1 is the program icon, which
//! Explorer and GPUI's windows show, resource 2 the tray icon for a problem.

use std::path::PathBuf;
use std::{env, fs};

/// Resource ID and file in `assets/`. `tray.rs` loads both by ID.
const ICONS: [(u16, &str); 2] = [(1, "netmorph.ico"), (2, "netmorph-problem.ico")];

fn main() {
    if env::var_os("CARGO_CFG_WINDOWS").is_some() {
        embed_icons();
    }
    println!("cargo:rerun-if-changed=build.rs");
}

fn embed_icons() {
    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("set by Cargo"));
    let assets = manifest_dir
        .parent()
        .and_then(|crates| crates.parent())
        .expect("the crate lies in crates/ of the workspace")
        .join("assets");
    let mut script = String::new();
    for (id, file) in ICONS {
        let path = assets.join(file);
        println!("cargo:rerun-if-changed={}", path.display());
        // The resource compiler takes forward slashes and needs no escaping then.
        let path = path.display().to_string().replace('\\', "/");
        script.push_str(&format!("{id} ICON \"{path}\"\n"));
    }
    let rc = PathBuf::from(env::var_os("OUT_DIR").expect("set by Cargo")).join("icons.rc");
    fs::write(&rc, script).expect("cannot write the resource script");
    embed_resource::compile(&rc, embed_resource::NONE)
        .manifest_required()
        .unwrap_or_else(|error| panic!("cannot embed the icons: {error}"));
}
