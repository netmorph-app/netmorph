// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! TCP connections and UDP endpoints with their processes, for the
//! connection monitor.
//!
//! Reading needs no administrator rights and takes a few milliseconds.
//! Details in `docs/tools.md#connections`.

use std::io;

use netmorph_core::connections::{Connection, sort};

use crate::imp;

/// All TCP connections, listening TCP ports and UDP endpoints over IPv4
/// and IPv6, in the order of [`sort`].
///
/// On systems without an implementation the error kind is
/// [`io::ErrorKind::Unsupported`].
pub fn read() -> io::Result<Vec<Connection>> {
    let mut connections = imp::connections::read()?;
    sort(&mut connections);
    Ok(connections)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(windows))]
    fn other_systems_are_not_supported() {
        assert_eq!(read().unwrap_err().kind(), io::ErrorKind::Unsupported);
    }

    #[cfg(windows)]
    mod windows {
        use std::net::{
            Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV6, TcpListener, TcpStream, UdpSocket,
        };

        use netmorph_core::connections::{Protocol, TcpState};

        use super::*;

        /// The entry of this process with a local address.
        fn own(
            connections: &[Connection],
            protocol: Protocol,
            local: SocketAddr,
            remote: Option<SocketAddr>,
        ) -> Connection {
            connections
                .iter()
                .find(|connection| {
                    connection.protocol == protocol
                        && connection.local == local
                        && connection.remote == remote
                        && connection.process_id == std::process::id()
                })
                .unwrap_or_else(|| panic!("no {protocol} {local} {remote:?}"))
                .clone()
        }

        fn assert_own_name(connection: &Connection) {
            let program = std::env::current_exe().unwrap();
            assert_eq!(
                connection.process.as_deref(),
                program.file_name().unwrap().to_str()
            );
        }

        #[test]
        fn a_tcp_connection_shows_both_ends_and_the_listening_port() {
            for address in [
                SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
                SocketAddr::from((Ipv6Addr::LOCALHOST, 0)),
            ] {
                let listener = TcpListener::bind(address).unwrap();
                let server = listener.local_addr().unwrap();
                let stream = TcpStream::connect(server).unwrap();
                let client = stream.local_addr().unwrap();
                let (_accepted, _) = listener.accept().unwrap();

                let connections = read().unwrap();
                let listening = own(&connections, Protocol::Tcp, server, None);
                assert_eq!(listening.state, Some(TcpState::Listening));
                assert_own_name(&listening);
                for (local, remote) in [(client, server), (server, client)] {
                    let end = own(&connections, Protocol::Tcp, local, Some(remote));
                    assert_eq!(end.state, Some(TcpState::Established));
                    assert_own_name(&end);
                }
            }
        }

        #[test]
        fn a_udp_endpoint_has_neither_state_nor_remote_address() {
            for address in [
                SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
                SocketAddr::from((Ipv6Addr::LOCALHOST, 0)),
            ] {
                let socket = UdpSocket::bind(address).unwrap();
                let local = socket.local_addr().unwrap();
                let endpoint = own(&read().unwrap(), Protocol::Udp, local, None);
                assert_eq!(endpoint.state, None);
                assert_own_name(&endpoint);
            }
        }

        #[test]
        fn a_link_local_address_shows_its_zone() {
            // The zone is found by trying: binding works only with the index
            // of the interface that has the address.
            let bound = crate::addresses::read()
                .unwrap()
                .into_iter()
                .flat_map(|adapter| adapter.ipv6)
                .map(|(address, _)| address)
                .filter(Ipv6Addr::is_unicast_link_local)
                .find_map(|address| {
                    (1..256).find_map(|zone| {
                        UdpSocket::bind(SocketAddrV6::new(address, 0, 0, zone)).ok()
                    })
                });
            let Some(socket) = bound else {
                eprintln!("skipped: no link-local IPv6 address");
                return;
            };
            let local = socket.local_addr().unwrap();
            assert_ne!(
                match local {
                    SocketAddr::V6(v6) => v6.scope_id(),
                    SocketAddr::V4(_) => 0,
                },
                0
            );
            own(&read().unwrap(), Protocol::Udp, local, None);
        }
    }
}
