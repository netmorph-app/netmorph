// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The addresses the interfaces have right now, for the network info at the
//! tray icon. Reading needs no administrator rights.

use std::io;

use netmorph_core::addresses::AdapterAddresses;

use crate::imp;

/// Current addresses, gateways and DNS servers of all interfaces the system
/// knows, also those without a network adapter in [`crate::adapters::list`]
/// such as the loopback interface. On systems without an implementation the
/// error kind is [`io::ErrorKind::Unsupported`].
pub fn read() -> io::Result<Vec<AdapterAddresses>> {
    imp::addresses::read()
}

#[cfg(test)]
mod tests {
    #[test]
    #[cfg(windows)]
    fn loopback_has_its_address() {
        let interfaces = super::read().unwrap();
        assert!(
            interfaces.iter().any(|interface| interface
                .ipv4
                .iter()
                .any(|(address, prefix)| { address.is_loopback() && *prefix == 8 })),
            "{interfaces:?}"
        );
    }

    #[test]
    #[cfg(not(windows))]
    fn unsupported_on_other_systems() {
        assert_eq!(
            super::read().unwrap_err().kind(),
            std::io::ErrorKind::Unsupported
        );
    }
}
