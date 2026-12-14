// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! What the conditions of the automatic activation read from Windows: the
//! MAC addresses of the default gateways from the neighbor table of the IP
//! Helper API, the connected VPN connections of Windows, a ping through
//! `IcmpSendEcho`, the local time and the user. Nothing needs administrator
//! rights.

use std::io;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use netmorph_core::adapter::MacAddress;
use netmorph_core::condition::{LocalTime, TimeOfDay, Weekday};
use windows::Win32::Foundation::{ERROR_MORE_DATA, HANDLE, NO_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{
    GetIpNetEntry2, ICMP_ECHO_REPLY, ICMPV6_ECHO_REPLY_LH, IF_TYPE_PPP, IP_ADAPTER_ADDRESSES_LH,
    Icmp6CreateFile, Icmp6SendEcho2, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho, MIB_IPNET_ROW2,
    ResolveIpNetEntry2,
};
use windows::Win32::NetworkManagement::Ndis::{IfOperStatusUp, NET_LUID_LH};
use windows::Win32::Networking::WinSock::{
    AF_INET, AF_INET6, IN_ADDR, IN_ADDR_0, IN6_ADDR, IN6_ADDR_0, NlnsDelay, NlnsPermanent,
    NlnsProbe, NlnsReachable, NlnsStale, SOCKADDR_IN, SOCKADDR_IN6, SOCKADDR_IN6_0,
};
use windows::Win32::Security::Authentication::Identity::{GetUserNameExW, NameSamCompatible};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::core::PWSTR;

use super::addresses::{friendly_name, socket_address, walk};
use super::util::io_error;

/// Status of an echo reply that arrived from the host asked.
const IP_SUCCESS: u32 = 0;

/// Bytes sent with an echo request.
const ECHO_DATA: &[u8; 8] = b"netmorph";

/// Room for an echo reply: the structure, the data, an ICMP error message
/// and the status block the documentation of the functions asks for.
const REPLY_BYTES: usize = 256;

/// The default gateways of one interface that is up.
struct Gateways {
    luid: NET_LUID_LH,
    addresses: Vec<IpAddr>,
}

fn is_up(adapter: &IP_ADAPTER_ADDRESSES_LH) -> bool {
    adapter.OperStatus == IfOperStatusUp
}

/// The MAC addresses of the default gateways of all interfaces that are
/// up, each once. A gateway that does not answer has none.
pub(crate) fn gateway_macs() -> io::Result<Vec<MacAddress>> {
    let interfaces = walk(|adapter| {
        let mut addresses = Vec::new();
        let mut gateway = adapter.FirstGatewayAddress;
        while !gateway.is_null() {
            // SAFETY: A list entry in the buffer, linked by the system.
            let entry = unsafe { &*gateway };
            addresses.extend(socket_address(&entry.Address));
            gateway = entry.Next;
        }
        is_up(adapter).then_some(Gateways {
            luid: adapter.Luid,
            addresses,
        })
    })?;
    let mut macs = Vec::new();
    for interface in interfaces.into_iter().flatten() {
        for address in interface.addresses {
            if let Some(mac) = neighbor_mac(interface.luid, address)
                && !macs.contains(&mac)
            {
                macs.push(mac);
            }
        }
    }
    Ok(macs)
}

/// The MAC address of a neighbor of an interface: from the neighbor table,
/// and if it is not there, asked for with ARP or neighbor discovery, which
/// takes up to a few seconds without an answer.
fn neighbor_mac(luid: NET_LUID_LH, address: IpAddr) -> Option<MacAddress> {
    let mut row = MIB_IPNET_ROW2 {
        InterfaceLuid: luid,
        ..MIB_IPNET_ROW2::default()
    };
    match address {
        IpAddr::V4(address) => {
            row.Address.Ipv4 = SOCKADDR_IN {
                sin_family: AF_INET,
                sin_addr: IN_ADDR {
                    S_un: IN_ADDR_0 {
                        S_addr: u32::from_ne_bytes(address.octets()),
                    },
                },
                ..SOCKADDR_IN::default()
            };
        }
        IpAddr::V6(address) => {
            row.Address.Ipv6 = SOCKADDR_IN6 {
                sin6_family: AF_INET6,
                sin6_addr: IN6_ADDR {
                    u: IN6_ADDR_0 {
                        Byte: address.octets(),
                    },
                },
                ..SOCKADDR_IN6::default()
            };
        }
    }
    // SAFETY: `row` is a valid, writable row with interface and address
    // set, as the function asks for.
    let known = unsafe { GetIpNetEntry2(&raw mut row) } == NO_ERROR;
    if let Some(mac) = known.then(|| row_mac(&row)).flatten() {
        return Some(mac);
    }
    // SAFETY: As above; no source address is given.
    let resolved = unsafe { ResolveIpNetEntry2(&raw mut row, None) } == NO_ERROR;
    resolved.then(|| row_mac(&row)).flatten()
}

/// The MAC address of a row of the neighbor table whose neighbor answered.
fn row_mac(row: &MIB_IPNET_ROW2) -> Option<MacAddress> {
    let answered = [
        NlnsReachable,
        NlnsStale,
        NlnsDelay,
        NlnsProbe,
        NlnsPermanent,
    ]
    .contains(&row.State);
    let bytes: [u8; 6] = row.PhysicalAddress[..6].try_into().ok()?;
    let mac = MacAddress::new(bytes);
    (answered && row.PhysicalAddressLength == 6 && !mac.is_zero()).then_some(mac)
}

/// The names of the connected VPN and dial-up connections of Windows:
/// the interfaces of the type PPP that are up.
pub(crate) fn vpn_connections() -> io::Result<Vec<String>> {
    let names = walk(|adapter| {
        (adapter.IfType == IF_TYPE_PPP && is_up(adapter)).then(|| friendly_name(adapter))
    })?;
    Ok(names.into_iter().flatten().collect())
}

/// A handle of the ICMP functions, closed when dropped.
struct IcmpHandle(HANDLE);

impl Drop for IcmpHandle {
    fn drop(&mut self) {
        // SAFETY: The handle came from IcmpCreateFile or Icmp6CreateFile
        // and is closed once.
        let _ = unsafe { IcmpCloseHandle(self.0) };
    }
}

/// Sends one echo request and waits up to `timeout` for the answer of the
/// host itself. An answer of a router that the host cannot be reached does
/// not count.
pub(crate) fn ping(target: SocketAddr, timeout: Duration) -> io::Result<bool> {
    let timeout = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
    // u64 elements keep the buffer aligned for the reply structures.
    let mut reply = [0u64; REPLY_BYTES / 8];
    match target {
        SocketAddr::V4(target) => {
            // SAFETY: No preconditions.
            let handle = IcmpHandle(unsafe { IcmpCreateFile() }.map_err(io_error)?);
            // SAFETY: The handle is open; the request data and the reply
            // buffer are valid for the sizes given and alive for the call.
            let replies = unsafe {
                IcmpSendEcho(
                    handle.0,
                    u32::from_ne_bytes(target.ip().octets()),
                    ECHO_DATA.as_ptr().cast(),
                    ECHO_DATA.len() as u16,
                    None,
                    reply.as_mut_ptr().cast(),
                    REPLY_BYTES as u32,
                    timeout,
                )
            };
            // SAFETY: The buffer is aligned and larger than the structure;
            // with at least one reply the system filled the first one.
            let status = unsafe { (*reply.as_ptr().cast::<ICMP_ECHO_REPLY>()).Status };
            Ok(replies > 0 && status == IP_SUCCESS)
        }
        SocketAddr::V6(target) => {
            let source = SOCKADDR_IN6 {
                sin6_family: AF_INET6,
                ..SOCKADDR_IN6::default()
            };
            let destination = SOCKADDR_IN6 {
                sin6_family: AF_INET6,
                sin6_addr: IN6_ADDR {
                    u: IN6_ADDR_0 {
                        Byte: target.ip().octets(),
                    },
                },
                Anonymous: SOCKADDR_IN6_0 {
                    sin6_scope_id: target.scope_id(),
                },
                ..SOCKADDR_IN6::default()
            };
            // SAFETY: No preconditions.
            let handle = IcmpHandle(unsafe { Icmp6CreateFile() }.map_err(io_error)?);
            // SAFETY: The handle is open; both addresses, the request data
            // and the reply buffer are valid for the sizes given and alive
            // for the call, which is synchronous without event and routine.
            let replies = unsafe {
                Icmp6SendEcho2(
                    handle.0,
                    None,
                    None,
                    None,
                    &raw const source,
                    &raw const destination,
                    ECHO_DATA.as_ptr().cast(),
                    ECHO_DATA.len() as u16,
                    None,
                    reply.as_mut_ptr().cast(),
                    REPLY_BYTES as u32,
                    timeout,
                )
            };
            // SAFETY: As for IPv4, with the reply structure of IPv6.
            let status = unsafe { (*reply.as_ptr().cast::<ICMPV6_ECHO_REPLY_LH>()).Status };
            Ok(replies > 0 && status == IP_SUCCESS)
        }
    }
}

/// Day and time in the time zone of the computer.
pub(crate) fn local_time() -> Option<LocalTime> {
    // SAFETY: No preconditions.
    let now = unsafe { GetLocalTime() };
    Some(LocalTime {
        weekday: Weekday::from_days_since_sunday(u32::from(now.wDayOfWeek)),
        time: TimeOfDay::new(now.wHour, now.wMinute)?,
    })
}

/// The user of this process, written `DOMAIN\name`; without a domain the
/// name of the computer stands in front.
pub(crate) fn user_name() -> io::Result<String> {
    let mut buffer = [0u16; 512];
    let mut length = buffer.len() as u32;
    // SAFETY: The buffer is writable for `length` characters; `length`
    // receives the number of characters written.
    let ok = unsafe {
        GetUserNameExW(
            NameSamCompatible,
            Some(PWSTR(buffer.as_mut_ptr())),
            &raw mut length,
        )
    };
    if !ok {
        let error = io::Error::last_os_error();
        return Err(
            if error.raw_os_error() == Some(ERROR_MORE_DATA.0.cast_signed()) {
                io::Error::other("the name of the user is too long")
            } else {
                error
            },
        );
    }
    Ok(String::from_utf16_lossy(&buffer[..length as usize]))
}
