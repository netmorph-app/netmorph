// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Embeds the application manifest: the program runs with the rights of the
//! caller (`asInvoker`) and checks administrator rights itself. Embeds the
//! program icon from `assets/` as resource 1.

use std::path::PathBuf;
use std::{env, fs};

use embed_manifest::manifest::{ExecutionLevel, SupportedOS};
use embed_manifest::{embed_manifest, empty_manifest};

fn main() {
    if env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let manifest = empty_manifest()
            .requested_execution_level(ExecutionLevel::AsInvoker)
            .supported_os(SupportedOS::Windows10..=SupportedOS::Windows10);
        embed_manifest(manifest).expect("cannot embed the application manifest");
        embed_icon();
    }
    println!("cargo:rerun-if-changed=build.rs");
}

fn embed_icon() {
    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("set by Cargo"));
    let icon = manifest_dir
        .parent()
        .and_then(|crates| crates.parent())
        .expect("the crate lies in crates/ of the workspace")
        .join("assets")
        .join("netmorph.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    // The resource compiler takes forward slashes and needs no escaping then.
    let icon = icon.display().to_string().replace('\\', "/");
    let rc = PathBuf::from(env::var_os("OUT_DIR").expect("set by Cargo")).join("icon.rc");
    fs::write(&rc, format!("1 ICON \"{icon}\"\n")).expect("cannot write the resource script");
    embed_resource::compile(&rc, embed_resource::NONE)
        .manifest_required()
        .unwrap_or_else(|error| panic!("cannot embed the icon: {error}"));
}
