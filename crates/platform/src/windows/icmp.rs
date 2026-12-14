// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Echo requests (ping) through `IcmpSendEcho` and `Icmp6SendEcho2`, for
//! the conditions of the automatic activation and the network scanner.
//! They need no administrator rights.

use std::io;
use std::net::SocketAddr;
use std::time::Duration;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::IpHelper::{
    ICMP_ECHO_REPLY, ICMPV6_ECHO_REPLY_LH, Icmp6CreateFile, Icmp6SendEcho2, IcmpCloseHandle,
    IcmpCreateFile, IcmpSendEcho,
};
use windows::Win32::Networking::WinSock::{
    AF_INET6, IN6_ADDR, IN6_ADDR_0, SOCKADDR_IN6, SOCKADDR_IN6_0,
};

use super::util::io_error;

/// Status of an echo reply that arrived from the host asked.
const IP_SUCCESS: u32 = 0;

/// Bytes sent with an echo request.
const ECHO_DATA: &[u8; 8] = b"netmorph";

/// Room for an echo reply: the structure, the data, an ICMP error message
/// and the status block the documentation of the functions asks for.
const REPLY_BYTES: usize = 256;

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
/// host itself: its round trip in milliseconds, `None` without one. An
/// answer of a router that the host cannot be reached does not count.
pub(crate) fn echo(target: SocketAddr, timeout: Duration) -> io::Result<Option<u32>> {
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
            let first = unsafe { &*reply.as_ptr().cast::<ICMP_ECHO_REPLY>() };
            Ok((replies > 0 && first.Status == IP_SUCCESS).then_some(first.RoundTripTime))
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
            let first = unsafe { &*reply.as_ptr().cast::<ICMPV6_ECHO_REPLY_LH>() };
            Ok((replies > 0 && first.Status == IP_SUCCESS).then_some(first.RoundTripTime))
        }
    }
}
