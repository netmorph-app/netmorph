// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Current addresses of the interfaces from `GetAdaptersAddresses` of the
//! IP Helper API. Needs no administrator rights.

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use netmorph_core::adapter::AdapterId;
use netmorph_core::addresses::AdapterAddresses;
use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_NO_DATA, NO_ERROR, WIN32_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{
    GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_MULTICAST,
    GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH, IP_ADAPTER_DHCP_ENABLED,
};
use windows::Win32::Networking::WinSock::{
    AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6, SOCKET_ADDRESS,
};

/// Size of the first buffer, as the documentation of the function suggests.
const FIRST_BUFFER_SIZE: u32 = 15_000;

pub(crate) fn read() -> io::Result<Vec<AdapterAddresses>> {
    walk(convert)
}

/// Calls `each` for every interface the system knows and returns the
/// results.
pub(crate) fn walk<T>(mut each: impl FnMut(&IP_ADAPTER_ADDRESSES_LH) -> T) -> io::Result<Vec<T>> {
    let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST;
    let mut size = FIRST_BUFFER_SIZE;
    // u64 elements keep the buffer aligned for IP_ADAPTER_ADDRESSES_LH.
    let mut buffer: Vec<u64>;
    loop {
        buffer = vec![0; (size as usize).div_ceil(8)];
        // SAFETY: The buffer has room for `size` bytes and is aligned for
        // the structure; `size` is a valid pointer that receives the size
        // needed when the buffer is too small.
        let result = WIN32_ERROR(unsafe {
            GetAdaptersAddresses(
                u32::from(AF_UNSPEC.0),
                flags,
                None,
                Some(buffer.as_mut_ptr().cast()),
                &raw mut size,
            )
        });
        match result {
            NO_ERROR => break,
            ERROR_NO_DATA => return Ok(Vec::new()),
            // The list grew between two calls.
            ERROR_BUFFER_OVERFLOW => continue,
            error => {
                return Err(io::Error::from_raw_os_error(error.0.cast_signed()));
            }
        }
    }

    let mut interfaces = Vec::new();
    let mut entry = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    while !entry.is_null() {
        // SAFETY: `entry` points into the buffer filled above: the first
        // entry or the `Next` of a previous one, both set by the system.
        let adapter = unsafe { &*entry };
        interfaces.push(each(adapter));
        entry = adapter.Next;
    }
    Ok(interfaces)
}

fn convert(adapter: &IP_ADAPTER_ADDRESSES_LH) -> AdapterAddresses {
    let id = adapter_id(adapter);
    let name = friendly_name(adapter);
    // SAFETY: Both members of the union are a u32 of flags.
    let flags = unsafe { adapter.Anonymous2.Flags };

    let mut addresses = AdapterAddresses {
        id,
        name,
        dhcp: flags & IP_ADAPTER_DHCP_ENABLED != 0,
        ..AdapterAddresses::default()
    };
    let mut unicast = adapter.FirstUnicastAddress;
    while !unicast.is_null() {
        // SAFETY: A list entry in the buffer, linked by the system.
        let entry = unsafe { &*unicast };
        match socket_address(&entry.Address) {
            Some(IpAddr::V4(address)) => addresses.ipv4.push((address, entry.OnLinkPrefixLength)),
            Some(IpAddr::V6(address)) => addresses.ipv6.push((address, entry.OnLinkPrefixLength)),
            None => {}
        }
        unicast = entry.Next;
    }
    let mut gateway = adapter.FirstGatewayAddress;
    while !gateway.is_null() {
        // SAFETY: A list entry in the buffer, linked by the system.
        let entry = unsafe { &*gateway };
        addresses.gateways.extend(socket_address(&entry.Address));
        gateway = entry.Next;
    }
    let mut dns = adapter.FirstDnsServerAddress;
    while !dns.is_null() {
        // SAFETY: A list entry in the buffer, linked by the system.
        let entry = unsafe { &*dns };
        addresses.dns_servers.extend(socket_address(&entry.Address));
        dns = entry.Next;
    }
    addresses
}

/// ID of the adapter behind an interface, none for interfaces without one.
pub(crate) fn adapter_id(adapter: &IP_ADAPTER_ADDRESSES_LH) -> Option<AdapterId> {
    // SAFETY: AdapterName is a NUL-terminated string in the buffer of the
    // list, or null.
    (!adapter.AdapterName.is_null())
        .then(|| unsafe { adapter.AdapterName.to_string() }.ok())
        .flatten()
        .and_then(|name| name.parse().ok())
}

/// Name of an interface as Windows shows it, e.g. "Ethernet".
pub(crate) fn friendly_name(adapter: &IP_ADAPTER_ADDRESSES_LH) -> String {
    // SAFETY: FriendlyName is a NUL-terminated string in the buffer of the
    // list, or null.
    (!adapter.FriendlyName.is_null())
        .then(|| unsafe { adapter.FriendlyName.to_string() }.ok())
        .flatten()
        .unwrap_or_default()
}

/// The IP address of a socket address of the list, `None` for other
/// families.
pub(crate) fn socket_address(address: &SOCKET_ADDRESS) -> Option<IpAddr> {
    if address.lpSockaddr.is_null() {
        return None;
    }
    let length = usize::try_from(address.iSockaddrLength).ok()?;
    // SAFETY: lpSockaddr points to a socket address of iSockaddrLength
    // bytes in the buffer of the list; the family is read first and the
    // structure of that family only if it fits the length.
    unsafe {
        let family = (*address.lpSockaddr).sa_family;
        if family == AF_INET && length >= size_of::<SOCKADDR_IN>() {
            let socket = &*address.lpSockaddr.cast::<SOCKADDR_IN>();
            let octets = socket.sin_addr.S_un.S_un_b;
            Some(IpAddr::V4(Ipv4Addr::new(
                octets.s_b1,
                octets.s_b2,
                octets.s_b3,
                octets.s_b4,
            )))
        } else if family == AF_INET6 && length >= size_of::<SOCKADDR_IN6>() {
            let socket = &*address.lpSockaddr.cast::<SOCKADDR_IN6>();
            Some(IpAddr::V6(Ipv6Addr::from(socket.sin6_addr.u.Byte)))
        } else {
            None
        }
    }
}
