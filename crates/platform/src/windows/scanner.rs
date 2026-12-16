// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! What the network scanner asks Windows: ARP through the IP Helper API
//! (`GetBestRoute2`, `ResolveIpNetEntry2`), the neighbor cache
//! (`GetIpNetTable2`), names (`GetNameInfoW`) and shares (`NetShareEnum`).
//! Nothing needs administrator rights.

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Once;
use std::time::Duration;

use netmorph_core::adapter::MacAddress;
use netmorph_core::addresses::is_link_local_v6;
use netmorph_core::scanner::Arp;
use netmorph_i18n::tr;
use windows::Win32::Foundation::{ERROR_BAD_NET_NAME, ERROR_MORE_DATA, NO_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetBestRoute2, GetIpNetTable2, MIB_IPFORWARD_ROW2, MIB_IPNET_ROW2,
    MIB_IPNET_TABLE2, ResolveIpNetEntry2,
};
use windows::Win32::NetworkManagement::NetManagement::{MAX_PREFERRED_LENGTH, NetApiBufferFree};
use windows::Win32::Networking::WinSock::{
    AF_INET, AF_INET6, AF_UNSPEC, GetNameInfoW, IN_ADDR, IN_ADDR_0, IN6_ADDR, IN6_ADDR_0,
    NI_NAMEREQD, SOCKADDR, SOCKADDR_IN, SOCKADDR_IN6, SOCKADDR_INET, WSADATA, WSAStartup,
    socklen_t,
};
use windows::Win32::Storage::FileSystem::{
    NetShareEnum, SHARE_INFO_1, STYPE_DISKTREE, STYPE_MASK, STYPE_PRINTQ, STYPE_SPECIAL,
};
use windows::core::PCWSTR;

use super::addresses::{socket_address, walk};
use super::conditions::row_mac;
use super::icmp;
use super::util::wide;

/// Longest host name `GetNameInfoW` writes (`NI_MAXHOST`).
const MAX_HOST: usize = 1025;

/// One echo request, see [`icmp::echo`].
pub(crate) fn ping(target: SocketAddr, timeout: Duration) -> io::Result<Option<u32>> {
    icmp::echo(target, timeout)
}

/// Asks a local address for its MAC address. The route tells whether the
/// address is in a subnet of an interface; `ResolveIpNetEntry2` then
/// drops a cached entry and asks anew, so that a host that is gone does
/// not count. An own address answers with the MAC address of its
/// interface.
pub(crate) fn arp(address: Ipv4Addr) -> Arp {
    let destination = inet(IpAddr::V4(address));
    let mut route = MIB_IPFORWARD_ROW2::default();
    let mut source = SOCKADDR_INET::default();
    // SAFETY: The destination, the route and the source address are valid
    // for the call; no interface and no source are given.
    let routed = unsafe {
        GetBestRoute2(
            None,
            0,
            None,
            &raw const destination,
            0,
            &raw mut route,
            &raw mut source,
        )
    } == NO_ERROR;
    // SAFETY: For an IPv4 destination both are IPv4 addresses.
    let (next_hop, own) = unsafe {
        (
            route.NextHop.Ipv4.sin_addr.S_un.S_addr,
            source.Ipv4.sin_addr.S_un.S_addr,
        )
    };
    let destination_bits = u32::from_ne_bytes(address.octets());
    if routed && (route.Loopback != 0 || own == destination_bits) {
        return own_mac(IpAddr::V4(address)).map_or(Arp::NotLocal, Arp::Answered);
    }
    if !routed || next_hop != 0 {
        return Arp::NotLocal;
    }
    let mut row = MIB_IPNET_ROW2 {
        InterfaceLuid: route.InterfaceLuid,
        InterfaceIndex: route.InterfaceIndex,
        Address: destination,
        ..MIB_IPNET_ROW2::default()
    };
    // SAFETY: `row` is a valid, writable row with interface and address
    // set; no source address is given.
    let error = unsafe { ResolveIpNetEntry2(&raw mut row, None) };
    if error == NO_ERROR {
        match row_mac(&row).filter(|mac| !is_group(*mac)) {
            Some(mac) => Arp::Answered(mac),
            None => Arp::NoAnswer,
        }
    } else if error == ERROR_BAD_NET_NAME {
        Arp::NoAnswer
    } else {
        // An interface without ARP, e.g. of a VPN: the echo request may
        // still get through.
        Arp::NotLocal
    }
}

/// The MAC address of the interface with an own address; `None` for an
/// interface without one, such as loopback or a VPN.
fn own_mac(address: IpAddr) -> Option<MacAddress> {
    let interfaces = walk(|adapter| {
        let mut unicast = adapter.FirstUnicastAddress;
        let mut has_address = false;
        while !unicast.is_null() {
            // SAFETY: A list entry in the buffer, linked by the system.
            let entry = unsafe { &*unicast };
            has_address |= socket_address(&entry.Address) == Some(address);
            unicast = entry.Next;
        }
        let bytes: Option<[u8; 6]> = adapter.PhysicalAddress[..6].try_into().ok();
        (has_address && adapter.PhysicalAddressLength == 6)
            .then(|| bytes.map(MacAddress::new))
            .flatten()
    })
    .ok()?;
    interfaces.into_iter().flatten().find(|mac| !mac.is_zero())
}

/// Whether a MAC address is a group address (broadcast or multicast).
fn is_group(mac: MacAddress) -> bool {
    mac.bytes()[0] & 0x01 != 0
}

/// The neighbors in the cache of ARP and neighbor discovery that answered,
/// each address once. Left out: group addresses, loopback, link-local IPv6
/// addresses, which would need the zone of the interface.
pub(crate) fn neighbors() -> io::Result<Vec<(IpAddr, MacAddress)>> {
    let mut table: *mut MIB_IPNET_TABLE2 = std::ptr::null_mut();
    // SAFETY: `table` receives a table the system allocates.
    let error = unsafe { GetIpNetTable2(AF_UNSPEC, &raw mut table) };
    if error != NO_ERROR {
        return Err(io::Error::from_raw_os_error(error.0.cast_signed()));
    }
    // SAFETY: On success the table holds NumEntries rows after its header.
    let rows = unsafe {
        std::slice::from_raw_parts(
            (&raw const (*table).Table).cast::<MIB_IPNET_ROW2>(),
            (*table).NumEntries as usize,
        )
    };
    let mut neighbors: Vec<(IpAddr, MacAddress)> = Vec::new();
    for row in rows {
        let Some(mac) = row_mac(row).filter(|mac| !is_group(*mac)) else {
            continue;
        };
        let Some(address) = address(&row.Address) else {
            continue;
        };
        let usable = match address {
            IpAddr::V4(v4) => !(v4.is_loopback() || v4.is_multicast() || v4.is_broadcast()),
            IpAddr::V6(v6) => !(v6.is_loopback() || v6.is_multicast() || is_link_local_v6(&v6)),
        };
        if usable && neighbors.iter().all(|(known, _)| *known != address) {
            neighbors.push((address, mac));
        }
    }
    // SAFETY: The table came from GetIpNetTable2 and is freed once.
    unsafe { FreeMibTable(table.cast()) };
    Ok(neighbors)
}

/// The name of an address from the name resolution of Windows, `None` if
/// it has none.
pub(crate) fn name(address: IpAddr) -> Option<String> {
    start_winsock();
    let socket = inet(address);
    let length = match address {
        IpAddr::V4(_) => size_of::<SOCKADDR_IN>(),
        IpAddr::V6(_) => size_of::<SOCKADDR_IN6>(),
    };
    let mut node = [0u16; MAX_HOST];
    // SAFETY: The socket address is valid for `length` bytes, the buffer is
    // writable; both live for the call.
    let result = unsafe {
        GetNameInfoW(
            (&raw const socket).cast::<SOCKADDR>(),
            socklen_t(length as i32),
            Some(&mut node),
            None,
            NI_NAMEREQD as i32,
        )
    };
    if result != 0 {
        return None;
    }
    let end = node
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(node.len());
    let name = String::from_utf16_lossy(&node[..end]);
    (!name.is_empty() && name != address.to_string()).then_some(name)
}

/// Starts Winsock for `GetNameInfoW` once; it stays for the process.
fn start_winsock() {
    static START: Once = Once::new();
    START.call_once(|| {
        let mut data = WSADATA::default();
        // SAFETY: `data` is writable for the call. Version 2.2.
        let _ = unsafe { WSAStartup(0x0202, &raw mut data) };
    });
}

/// The shares of a host for files and printers, without the special ones
/// such as `C$` and `IPC$`, sorted. The user's credentials are used.
pub(crate) fn shares(address: IpAddr) -> io::Result<Vec<String>> {
    let IpAddr::V4(address) = address else {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            tr!("scanner.shares-are-read-only-for"),
        ));
    };
    let server = wide(format!(r"\\{address}"));
    let mut buffer: *mut u8 = std::ptr::null_mut();
    let (mut read, mut total) = (0u32, 0u32);
    // SAFETY: The server name is NUL-terminated, the outputs are writable;
    // the system allocates the buffer.
    let status = unsafe {
        NetShareEnum(
            PCWSTR(server.as_ptr()),
            1,
            &raw mut buffer,
            MAX_PREFERRED_LENGTH,
            &raw mut read,
            &raw mut total,
            None,
        )
    };
    let result = if status == NO_ERROR.0 || status == ERROR_MORE_DATA.0 {
        let entries: &[SHARE_INFO_1] = if buffer.is_null() {
            &[]
        } else {
            // SAFETY: The buffer holds `read` entries of level 1.
            unsafe { std::slice::from_raw_parts(buffer.cast::<SHARE_INFO_1>(), read as usize) }
        };
        let mut names: Vec<String> = entries
            .iter()
            .filter(|entry| {
                let kind = entry.shi1_type.0 & STYPE_MASK.0;
                (kind == STYPE_DISKTREE.0 || kind == STYPE_PRINTQ.0)
                    && entry.shi1_type.0 & STYPE_SPECIAL.0 == 0
            })
            // SAFETY: The names are NUL-terminated strings in the buffer.
            .filter_map(|entry| unsafe { entry.shi1_netname.to_string() }.ok())
            .filter(|name| !name.ends_with('$'))
            .collect();
        names.sort_by_key(|name| name.to_lowercase());
        Ok(names)
    } else {
        Err(io::Error::from_raw_os_error(status.cast_signed()))
    };
    if !buffer.is_null() {
        // SAFETY: The buffer came from NetShareEnum and is freed once.
        unsafe { NetApiBufferFree(Some(buffer.cast())) };
    }
    result
}

/// A socket address of the IP Helper API.
fn inet(address: IpAddr) -> SOCKADDR_INET {
    let mut socket = SOCKADDR_INET::default();
    match address {
        IpAddr::V4(v4) => {
            socket.Ipv4 = SOCKADDR_IN {
                sin_family: AF_INET,
                sin_addr: IN_ADDR {
                    S_un: IN_ADDR_0 {
                        S_addr: u32::from_ne_bytes(v4.octets()),
                    },
                },
                ..SOCKADDR_IN::default()
            };
        }
        IpAddr::V6(v6) => {
            socket.Ipv6 = SOCKADDR_IN6 {
                sin6_family: AF_INET6,
                sin6_addr: IN6_ADDR {
                    u: IN6_ADDR_0 { Byte: v6.octets() },
                },
                ..SOCKADDR_IN6::default()
            };
        }
    }
    socket
}

/// The IP address of a socket address of the IP Helper API.
fn address(socket: &SOCKADDR_INET) -> Option<IpAddr> {
    // SAFETY: The family tells which member of the union is set.
    unsafe {
        if socket.si_family == AF_INET {
            Some(IpAddr::V4(Ipv4Addr::from(
                socket.Ipv4.sin_addr.S_un.S_addr.to_ne_bytes(),
            )))
        } else if socket.si_family == AF_INET6 {
            Some(IpAddr::V6(Ipv6Addr::from(socket.Ipv6.sin6_addr.u.Byte)))
        } else {
            None
        }
    }
}
