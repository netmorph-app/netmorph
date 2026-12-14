// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The addresses an adapter has right now, as the network info at the tray
//! shows them: also addresses obtained through DHCP, unlike the stored
//! configuration that [`crate::ipv4`] reads and writes.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use crate::adapter::AdapterId;

/// Current addresses of one network interface.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AdapterAddresses {
    /// ID of the adapter, to find it in the adapter list.
    pub id: Option<AdapterId>,
    /// Name of the interface, e.g. "Ethernet".
    pub name: String,
    /// Whether IPv4 is configured through DHCP.
    pub dhcp: bool,
    /// IPv4 addresses with prefix length.
    pub ipv4: Vec<(Ipv4Addr, u8)>,
    /// IPv6 addresses with prefix length, link-local ones included.
    pub ipv6: Vec<(Ipv6Addr, u8)>,
    /// Default gateways.
    pub gateways: Vec<IpAddr>,
    /// DNS servers in the order the system uses them.
    pub dns_servers: Vec<IpAddr>,
}

/// Whether an IPv6 address is link-local (`fe80::/10`). Every interface
/// with IPv6 has one; the network info leaves them out.
pub fn is_link_local_v6(address: &Ipv6Addr) -> bool {
    address.segments()[0] & 0xffc0 == 0xfe80
}

/// Whether a DNS server is one of the outdated site-local placeholders
/// `fec0:0:0:ffff::1` to `::3` that Windows reports for interfaces without
/// IPv6 DNS servers.
pub fn is_placeholder_dns(address: &IpAddr) -> bool {
    match address {
        IpAddr::V6(address) => {
            let segments = address.segments();
            segments[..7] == [0xfec0, 0, 0, 0xffff, 0, 0, 0] && (1..=3).contains(&segments[7])
        }
        IpAddr::V4(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_local_addresses_are_recognised() {
        let address = |text: &str| text.parse::<Ipv6Addr>().unwrap();
        assert!(is_link_local_v6(&address("fe80::1")));
        assert!(is_link_local_v6(&address("febf::1")));
        assert!(!is_link_local_v6(&address("fec0::1")));
        assert!(!is_link_local_v6(&address("2001:db8::1")));
    }

    #[test]
    fn placeholder_dns_servers_are_recognised() {
        let address = |text: &str| text.parse::<IpAddr>().unwrap();
        for text in ["fec0:0:0:ffff::1", "fec0:0:0:ffff::2", "fec0:0:0:ffff::3"] {
            assert!(is_placeholder_dns(&address(text)), "{text}");
        }
        for text in ["fec0:0:0:ffff::4", "fec0::1", "192.168.0.1", "2001:db8::53"] {
            assert!(!is_placeholder_dns(&address(text)), "{text}");
        }
    }
}
