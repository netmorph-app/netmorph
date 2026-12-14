// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Everything the system tells about the network adapters: IDs, link, the
//! IP configuration in effect with the data of DHCP, the driver with its
//! settings and the bound protocols.
//!
//! Reading needs no administrator rights and takes a moment, so the app
//! reads on a thread of its own. Details in
//! `docs/tools.md#adapter-details`.

use std::io;

use netmorph_core::adapter_details::AdapterDetails;

use crate::imp;

/// The details of all adapters of [`crate::adapters::list`], in its order.
///
/// The IP configuration, the driver settings and the bindings are read on
/// their own; one of them failing leaves its error in that part and the
/// rest readable. On systems without an implementation the error kind is
/// [`io::ErrorKind::Unsupported`].
pub fn read() -> io::Result<Vec<AdapterDetails>> {
    imp::adapter_details::read(crate::adapters::list()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(windows))]
    fn other_systems_are_not_supported() {
        assert_eq!(read().unwrap_err().kind(), io::ErrorKind::Unsupported);
    }

    #[test]
    #[cfg(windows)]
    fn every_adapter_of_the_list_has_details() {
        use netmorph_core::adapter::AdapterStatus;

        // Other tests restart the test adapter; caught in between, it is
        // connected without an IP interface.
        let _lock = crate::test_adapter::hold();
        let adapters = crate::adapters::list().unwrap();
        let details = read().unwrap();
        // An adapter may come or go between the two readings; the test
        // computers have a fixed set.
        assert_eq!(
            details
                .iter()
                .map(|details| details.adapter.id)
                .collect::<Vec<_>>(),
            adapters
                .iter()
                .map(|adapter| adapter.id)
                .collect::<Vec<_>>()
        );
        for adapter in &details {
            let name = &adapter.adapter.name;
            assert!(adapter.ids.index.is_some(), "{name}: {adapter:?}");
            assert!(adapter.ids.luid.is_some(), "{name}: {adapter:?}");
            let ip = adapter.ip.as_ref().unwrap();
            let settings = adapter.driver_settings.as_ref().unwrap();
            let bindings = adapter.bindings.as_ref().unwrap();
            // An adapter without IPv4 and IPv6 bound, such as the virtual
            // function of a synthetic adapter on Azure, has no IP interface.
            let ip_bound = bindings.iter().any(|binding| {
                binding.enabled && matches!(binding.component.as_str(), "ms_tcpip" | "ms_tcpip6")
            });
            if adapter.adapter.status == AdapterStatus::Connected && ip_bound {
                let ip = ip.as_ref().unwrap_or_else(|| panic!("{name} has no IP"));
                assert!(!ip.ipv4.is_empty() || !ip.ipv6.is_empty(), "{name}: {ip:?}");
                assert!(!bindings.is_empty(), "{name}");
            }
            for setting in settings {
                assert!(!setting.keyword.is_empty(), "{name}: {setting:?}");
            }
            // Every section can be shown.
            assert!(adapter.sections(0).len() >= 6, "{name}");
        }
    }
}
