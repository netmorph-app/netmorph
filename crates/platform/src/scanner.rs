// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! What the network scanner needs from the system: ARP, echo requests, the
//! neighbor cache, names and shares ([`SystemProber`]), Wake-on-LAN
//! ([`wake`]) and the vendor list ([`load_vendors`], [`download_vendors`]).
//!
//! Everything runs in the process of the user without the service and
//! without administrator rights. Details in `docs/tools.md#network-scanner`.

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::time::Duration;

use netmorph_core::adapter::MacAddress;
use netmorph_core::oui::{VENDOR_LIST_URL, Vendors};
use netmorph_core::scanner::{Arp, Prober, WAKE_PORT, magic_packet};
use netmorph_i18n::tr;

use crate::imp;

/// Port of file sharing (SMB). Shares are read only from hosts that accept
/// a connection to it.
const SMB_PORT: u16 = 445;

/// Time a connection to [`SMB_PORT`] may take; without it, reading the
/// shares of a host without file sharing would wait for half a minute.
const SMB_CONNECT_TIMEOUT: Duration = Duration::from_millis(800);

/// Time the download of the vendor list may wait for an answer.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(60);

/// Largest vendor list taken; the published one has about 4 MiB.
const DOWNLOAD_LIMIT: usize = 32 * 1024 * 1024;

/// The [`Prober`] of this system. On systems without an implementation no
/// address answers and reading the neighbors fails.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemProber;

impl Prober for SystemProber {
    fn arp(&self, address: Ipv4Addr) -> Arp {
        imp::scanner::arp(address)
    }

    fn ping(&self, address: IpAddr, timeout: Duration) -> Option<u32> {
        imp::scanner::ping(SocketAddr::new(address, 0), timeout)
            .ok()
            .flatten()
    }

    fn neighbors(&self) -> Result<Vec<(IpAddr, MacAddress)>, String> {
        imp::scanner::neighbors().map_err(|error| error.to_string())
    }

    fn name(&self, address: IpAddr) -> Option<String> {
        imp::scanner::name(address)
    }

    fn shares(&self, address: IpAddr) -> Option<Result<Vec<String>, String>> {
        TcpStream::connect_timeout(&SocketAddr::new(address, SMB_PORT), SMB_CONNECT_TIMEOUT)
            .ok()?;
        Some(imp::scanner::shares(address).map_err(|error| error.to_string()))
    }
}

/// Sends the packet of Wake-on-LAN for `mac` to every target, port
/// [`WAKE_PORT`]. Succeeds if it went to at least one.
pub fn wake(mac: MacAddress, targets: &[Ipv4Addr]) -> io::Result<()> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    socket.set_broadcast(true)?;
    let packet = magic_packet(mac);
    let mut last_error = None;
    let mut sent = false;
    for &target in targets {
        match socket.send_to(&packet, (target, WAKE_PORT)) {
            Ok(_) => sent = true,
            Err(error) => last_error = Some(error),
        }
    }
    match (sent, last_error) {
        (true, _) => Ok(()),
        (false, Some(error)) => Err(error),
        (false, None) => Err(io::Error::other(tr!("scanner.there-is-no-address-to"))),
    }
}

/// File of the vendor list in the folder of the user, in the compact form
/// of [`Vendors::to_text`].
pub fn vendors_path() -> io::Result<PathBuf> {
    crate::user_data_dir().map(|folder| folder.join("vendors.txt"))
}

/// Reads the vendor list loaded before; `None` if there is none.
pub fn load_vendors() -> io::Result<Option<Vendors>> {
    match std::fs::read_to_string(vendors_path()?) {
        Ok(text) => Ok(Some(Vendors::from_text(&text))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Downloads the vendor list of the IEEE ([`VENDOR_LIST_URL`]) and keeps
/// it in [`vendors_path`]. The file is replaced only by a list that could
/// be read.
pub fn download_vendors() -> io::Result<Vendors> {
    let (host, path) = VENDOR_LIST_URL
        .strip_prefix("https://")
        .and_then(|rest| rest.split_once('/'))
        .ok_or_else(|| io::Error::other(tr!("scanner.the-address-of-the-vendor")))?;
    let body = imp::http::get(host, &format!("/{path}"), DOWNLOAD_TIMEOUT, DOWNLOAD_LIMIT)?;
    let vendors = Vendors::from_csv(&String::from_utf8_lossy(&body))
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let target = vendors_path()?;
    if let Some(folder) = target.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut temporary = target.as_os_str().to_owned();
    temporary.push(".tmp");
    std::fs::write(&temporary, vendors.to_text())?;
    std::fs::rename(&temporary, &target)?;
    Ok(vendors)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wake_on_lan_sends_the_magic_packet() {
        // Port 9 is taken by nobody here; a socket on the loopback address
        // receives it as a target with the port given by WAKE_PORT.
        let receiver = match UdpSocket::bind((Ipv4Addr::LOCALHOST, WAKE_PORT)) {
            Ok(receiver) => receiver,
            Err(error) => {
                eprintln!("skipped: port {WAKE_PORT} is not free: {error}");
                return;
            }
        };
        receiver
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mac = MacAddress::new([0x00, 0x11, 0x22, 0x33, 0x44, 0x55]);
        wake(mac, &[Ipv4Addr::LOCALHOST]).unwrap();
        let mut packet = [0u8; 200];
        let (length, _) = receiver.recv_from(&mut packet).unwrap();
        assert_eq!(packet[..length], magic_packet(mac)[..]);
    }

    #[test]
    fn wake_on_lan_without_targets_fails() {
        let mac = MacAddress::new([0x00, 0x11, 0x22, 0x33, 0x44, 0x55]);
        assert!(wake(mac, &[]).is_err());
    }

    #[test]
    #[cfg(not(windows))]
    fn other_systems_find_nothing() {
        let prober = SystemProber;
        assert_eq!(prober.arp(Ipv4Addr::LOCALHOST), Arp::NotLocal);
        assert_eq!(
            prober.ping(IpAddr::V4(Ipv4Addr::LOCALHOST), Duration::from_secs(1)),
            None
        );
        assert!(prober.neighbors().is_err());
        assert_eq!(
            download_vendors().unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
    }

    #[cfg(windows)]
    mod windows {
        use super::*;

        #[test]
        fn the_loopback_address_answers_an_echo_request() {
            let prober = SystemProber;
            let loopback = IpAddr::V4(Ipv4Addr::LOCALHOST);
            assert!(prober.ping(loopback, Duration::from_secs(2)).is_some());
            // Loopback has no MAC address: found by the echo request alone.
            assert_eq!(prober.arp(Ipv4Addr::LOCALHOST), Arp::NotLocal);
        }

        #[test]
        fn an_own_address_answers_with_the_mac_address_of_its_adapter() {
            let macs: Vec<MacAddress> = crate::adapters::list()
                .unwrap()
                .iter()
                .filter_map(|adapter| adapter.mac_address)
                .collect();
            let own: Vec<Ipv4Addr> = crate::addresses::read()
                .unwrap()
                .iter()
                .filter(|interface| interface.id.is_some())
                .flat_map(|interface| interface.ipv4.iter().map(|(address, _)| *address))
                .filter(|address| !address.is_loopback())
                .collect();
            if own.is_empty() {
                eprintln!("skipped: no adapter with an IPv4 address");
                return;
            }
            assert!(
                own.iter().any(|&address| matches!(
                    SystemProber.arp(address),
                    Arp::Answered(mac) if macs.contains(&mac)
                )),
                "{own:?} {macs:?}"
            );
        }

        #[test]
        fn the_neighbors_have_unicast_mac_addresses() {
            let neighbors = SystemProber.neighbors().unwrap();
            for (address, mac) in &neighbors {
                assert!(mac.bytes()[0] & 1 == 0, "{address} {mac}");
                assert!(
                    !address.is_loopback() && !address.is_multicast(),
                    "{address}"
                );
            }
        }

        #[test]
        fn the_gateway_answers_arp() {
            let gateways: Vec<Ipv4Addr> = crate::addresses::read()
                .unwrap()
                .iter()
                .flat_map(|interface| interface.gateways.clone())
                .filter_map(|gateway| match gateway {
                    IpAddr::V4(v4) if !v4.is_unspecified() => Some(v4),
                    _ => None,
                })
                .collect();
            if gateways.is_empty() {
                eprintln!("skipped: no IPv4 gateway");
                return;
            }
            // The gateway of a VPN may be no neighbor.
            assert!(
                gateways
                    .iter()
                    .any(|&gateway| matches!(SystemProber.arp(gateway), Arp::Answered(_))),
                "{gateways:?}"
            );
        }
    }
}
