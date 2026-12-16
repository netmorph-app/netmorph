// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Core of netmorph: profile model, profile store, activation engine and
//! network adapter model.
//!
//! This crate is platform neutral. Everything that touches the operating
//! system lives in `netmorph-platform`.

#![forbid(unsafe_code)]

pub mod activation;
pub mod adapter;
pub mod adapter_details;
pub mod adapter_state;
pub mod addresses;
pub mod administration;
pub mod automation;
pub mod bindings;
pub mod capture;
pub mod central;
pub mod cipher;
pub mod clipboard;
pub mod command_line;
pub mod computer_settings;
pub mod condition;
pub mod connections;
pub mod console;
pub mod default_printer;
pub mod deployment;
pub mod dns;
pub mod driver;
pub mod exchange;
pub mod format;
pub mod hosts;
pub mod interface_metric;
pub mod ipv4;
pub mod ipv6;
pub mod log;
pub mod mac_address;
pub mod netbios;
pub mod network_category;
pub mod network_drives;
pub mod oui;
pub mod preferences;
pub mod profile;
pub mod programs;
pub mod proxy;
pub mod routes;
pub mod scanner;
pub mod script;
pub mod setting;
pub mod signature;
pub mod statistics;
pub mod store;
mod timestamp;
pub mod tree;
pub mod update;
pub mod wifi;
pub mod wifi_connection;
pub mod wifi_options;
pub mod wifi_profile;
pub mod windows_pages;

/// Name of the product as shown to users.
pub const PRODUCT_NAME: &str = "netmorph";

/// Version of netmorph. All programs of the workspace share it.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Copyright and license notice that every program shows with `--version`.
pub const LICENSE_NOTICE: &str = "\
Copyright (C) 2026 Christopher Anders
License GPL-2.0-or-later <https://www.gnu.org/licenses/old-licenses/gpl-2.0.html>
This is free software: you are free to change and redistribute it.
There is NO WARRANTY, to the extent permitted by law.";

/// Text for `--version`: version followed by the license notice.
pub fn long_version() -> String {
    format!("{VERSION}\n{LICENSE_NOTICE}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_has_three_numeric_parts() {
        let parts: Vec<&str> = VERSION.split('.').collect();
        assert_eq!(parts.len(), 3, "unexpected version {VERSION}");
        for part in parts {
            assert!(part.parse::<u32>().is_ok(), "unexpected version {VERSION}");
        }
    }

    #[test]
    fn long_version_starts_with_version_and_names_license() {
        let text = long_version();
        assert!(text.starts_with(VERSION));
        assert!(text.contains("GPL-2.0-or-later"));
    }
}
