// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! TCP connections and UDP endpoints from `GetExtendedTcpTable` and
//! `GetExtendedUdpTable` of the IP Helper API, one table per protocol and
//! IP version. Needs no administrator rights.

use std::collections::HashMap;
use std::ffi::c_void;
use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV6};

use netmorph_core::connections::{Connection, Protocol, TcpState};
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, NO_ERROR, WIN32_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP_STATE, MIB_TCP_STATE_CLOSE_WAIT,
    MIB_TCP_STATE_CLOSED, MIB_TCP_STATE_CLOSING, MIB_TCP_STATE_DELETE_TCB, MIB_TCP_STATE_ESTAB,
    MIB_TCP_STATE_FIN_WAIT1, MIB_TCP_STATE_FIN_WAIT2, MIB_TCP_STATE_LAST_ACK, MIB_TCP_STATE_LISTEN,
    MIB_TCP_STATE_SYN_RCVD, MIB_TCP_STATE_SYN_SENT, MIB_TCP_STATE_TIME_WAIT, MIB_TCP6ROW_OWNER_PID,
    MIB_TCPROW_OWNER_PID, MIB_UDP6ROW_OWNER_PID, MIB_UDPROW_OWNER_PID, TCP_TABLE_OWNER_PID_ALL,
    UDP_TABLE_OWNER_PID,
};
use windows::Win32::Networking::WinSock::{ADDRESS_FAMILY, AF_INET, AF_INET6};

use super::processes;

/// Size of the first buffer for a table in bytes, and what is added to the
/// size asked for, because a table can grow between two calls.
const BUFFER_SIZE: u32 = 16 * 1024;

pub(crate) fn read() -> io::Result<Vec<Connection>> {
    let mut connections = Vec::new();
    // SAFETY: The row of the TCP table with process IDs for this IP version.
    for row in unsafe { rows::<MIB_TCPROW_OWNER_PID>(tcp_table(AF_INET)) }? {
        connections.push(tcp(
            v4(row.dwLocalAddr, row.dwLocalPort),
            v4(row.dwRemoteAddr, row.dwRemotePort),
            row.dwState,
            row.dwOwningPid,
        ));
    }
    // SAFETY: The row of the TCP table with process IDs for this IP version.
    for row in unsafe { rows::<MIB_TCP6ROW_OWNER_PID>(tcp_table(AF_INET6)) }? {
        connections.push(tcp(
            v6(row.ucLocalAddr, row.dwLocalScopeId, row.dwLocalPort),
            v6(row.ucRemoteAddr, row.dwRemoteScopeId, row.dwRemotePort),
            row.dwState,
            row.dwOwningPid,
        ));
    }
    // SAFETY: The row of the UDP table with process IDs for this IP version.
    for row in unsafe { rows::<MIB_UDPROW_OWNER_PID>(udp_table(AF_INET)) }? {
        connections.push(udp(v4(row.dwLocalAddr, row.dwLocalPort), row.dwOwningPid));
    }
    // SAFETY: The row of the UDP table with process IDs for this IP version.
    for row in unsafe { rows::<MIB_UDP6ROW_OWNER_PID>(udp_table(AF_INET6)) }? {
        connections.push(udp(
            v6(row.ucLocalAddr, row.dwLocalScopeId, row.dwLocalPort),
            row.dwOwningPid,
        ));
    }
    // Read after the tables, so that a process started in between is known.
    let names: HashMap<u32, String> = processes::list()?.into_iter().collect();
    for connection in &mut connections {
        // ID 0 is the idle process; it stands for connections without one.
        if connection.process_id != 0 {
            connection.process = names.get(&connection.process_id).cloned();
        }
    }
    Ok(connections)
}

fn tcp(local: SocketAddr, remote: SocketAddr, state: u32, process_id: u32) -> Connection {
    let state = tcp_state(state);
    Connection {
        protocol: Protocol::Tcp,
        local,
        // The remote address of a listening port has no meaning.
        remote: (state != Some(TcpState::Listening)).then_some(remote),
        state,
        process_id,
        process: None,
    }
}

fn udp(local: SocketAddr, process_id: u32) -> Connection {
    Connection {
        protocol: Protocol::Udp,
        local,
        remote: None,
        state: None,
        process_id,
        process: None,
    }
}

/// An IPv4 address and a port of a row, both in network byte order.
fn v4(address: u32, port: u32) -> SocketAddr {
    (Ipv4Addr::from(address.to_ne_bytes()), host_port(port)).into()
}

/// An IPv6 address, its zone and a port of a row.
fn v6(address: [u8; 16], scope: u32, port: u32) -> SocketAddr {
    SocketAddrV6::new(Ipv6Addr::from(address), host_port(port), 0, scope).into()
}

/// The port stands in network byte order in the first two bytes; the others
/// may hold anything.
fn host_port(port: u32) -> u16 {
    let bytes = port.to_ne_bytes();
    u16::from_be_bytes([bytes[0], bytes[1]])
}

fn tcp_state(state: u32) -> Option<TcpState> {
    Some(match MIB_TCP_STATE(state.cast_signed()) {
        MIB_TCP_STATE_CLOSED => TcpState::Closed,
        MIB_TCP_STATE_LISTEN => TcpState::Listening,
        MIB_TCP_STATE_SYN_SENT => TcpState::SynSent,
        MIB_TCP_STATE_SYN_RCVD => TcpState::SynReceived,
        MIB_TCP_STATE_ESTAB => TcpState::Established,
        MIB_TCP_STATE_FIN_WAIT1 => TcpState::FinWait1,
        MIB_TCP_STATE_FIN_WAIT2 => TcpState::FinWait2,
        MIB_TCP_STATE_CLOSE_WAIT => TcpState::CloseWait,
        MIB_TCP_STATE_CLOSING => TcpState::Closing,
        MIB_TCP_STATE_LAST_ACK => TcpState::LastAck,
        MIB_TCP_STATE_TIME_WAIT => TcpState::TimeWait,
        MIB_TCP_STATE_DELETE_TCB => TcpState::Deleting,
        _ => return None,
    })
}

/// Reads the table of all TCP connections of an IP version into a buffer.
fn tcp_table(family: ADDRESS_FAMILY) -> impl Fn(*mut c_void, *mut u32) -> u32 {
    let family = u32::from(family.0);
    // SAFETY: `rows` passes a buffer and its size in bytes.
    move |buffer, size| unsafe {
        GetExtendedTcpTable(
            Some(buffer),
            size,
            false,
            family,
            TCP_TABLE_OWNER_PID_ALL,
            0,
        )
    }
}

/// Reads the table of all UDP endpoints of an IP version into a buffer.
fn udp_table(family: ADDRESS_FAMILY) -> impl Fn(*mut c_void, *mut u32) -> u32 {
    let family = u32::from(family.0);
    // SAFETY: `rows` passes a buffer and its size in bytes.
    move |buffer, size| unsafe {
        GetExtendedUdpTable(Some(buffer), size, false, family, UDP_TABLE_OWNER_PID, 0)
    }
}

/// The rows of the table that `read` writes into a buffer: their number as
/// a `u32`, then the rows. `read` gets the buffer and its size in bytes,
/// which it replaces by the size needed if the buffer is too small.
///
/// # Safety
///
/// `Row` is the row of the table `read` writes, made of integers only.
unsafe fn rows<Row: Copy>(read: impl Fn(*mut c_void, *mut u32) -> u32) -> io::Result<Vec<Row>> {
    const { assert!(align_of::<Row>() <= align_of::<u32>()) };
    let mut needed = BUFFER_SIZE;
    loop {
        let mut buffer = vec![0_u32; needed.div_ceil(4) as usize];
        let mut size = needed;
        match WIN32_ERROR(read(buffer.as_mut_ptr().cast(), &raw mut size)) {
            NO_ERROR => {
                let (count, table) = buffer.split_at(1);
                let room = size_of_val(table) / size_of::<Row>();
                let count = (count[0] as usize).min(room);
                // SAFETY: The table holds `count` rows after their number,
                // `room` keeps them within the buffer; the alignment is
                // checked above.
                let rows = unsafe { std::slice::from_raw_parts(table.as_ptr().cast(), count) };
                return Ok(rows.to_vec());
            }
            ERROR_INSUFFICIENT_BUFFER => needed = size.saturating_add(BUFFER_SIZE),
            error => return Err(io::Error::from_raw_os_error(error.0.cast_signed())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_and_ports_are_in_network_byte_order() {
        // The upper bytes of the port may hold anything.
        let port = u32::from_ne_bytes([0x01, 0xbb, 0xff, 0xff]);
        let address = u32::from_ne_bytes([192, 168, 0, 20]);
        assert_eq!(v4(address, port), "192.168.0.20:443".parse().unwrap());
        let address = "fe80::1".parse::<Ipv6Addr>().unwrap().octets();
        assert_eq!(v6(address, 12, port), "[fe80::1%12]:443".parse().unwrap());
    }

    #[test]
    fn a_listening_port_has_no_remote_address() {
        let local = v4(0, 0);
        let listening = tcp(local, local, MIB_TCP_STATE_LISTEN.0.cast_unsigned(), 4);
        assert_eq!(listening.remote, None);
        let open = tcp(local, local, MIB_TCP_STATE_ESTAB.0.cast_unsigned(), 4);
        assert_eq!(open.remote, Some(local));
        assert_eq!(tcp(local, local, 100, 4).state, None);
    }

    #[test]
    fn a_table_that_grows_is_read_again() {
        let calls = std::cell::Cell::new(0);
        let wanted = BUFFER_SIZE * 2;
        let read = |buffer: *mut c_void, size: *mut u32| {
            calls.set(calls.get() + 1);
            // SAFETY: `rows` passes a buffer of `size` bytes.
            unsafe {
                if *size < wanted {
                    *size = wanted;
                    return ERROR_INSUFFICIENT_BUFFER.0;
                }
                let table = std::slice::from_raw_parts_mut(buffer.cast::<u32>(), 3);
                table.copy_from_slice(&[2, 7, 8]);
            }
            NO_ERROR.0
        };
        // SAFETY: The table above has rows of one `u32`.
        assert_eq!(unsafe { rows::<u32>(read) }.unwrap(), [7, 8]);
        assert_eq!(calls.get(), 2);
    }
}
