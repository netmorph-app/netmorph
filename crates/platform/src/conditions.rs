// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! What the conditions of the automatic activation need from the system
//! besides the adapter list: Wi-Fi networks, the networks Windows
//! identified, the MAC addresses of the gateways, VPN connections, pings,
//! the local time and the user.
//!
//! Everything is read in the process of the user without the service and
//! without administrator rights. [`observe`] reads only what the conditions
//! ask for ([`Needs`]). Details in `docs/automation.md#condition-types`.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::net::ToSocketAddrs as _;
use std::time::Duration;

use netmorph_core::adapter::MacAddress;
use netmorph_core::condition::{LocalTime, Needs, Observed, WifiSeen};
use netmorph_core::network_category::NetworkProfile;
use netmorph_core::wifi::ScanError;
use netmorph_core::wifi_profile::ProfileError;
use netmorph_i18n::tr;

use crate::imp;

/// How long one echo request waits for its answer.
pub const PING_TIMEOUT: Duration = Duration::from_secs(1);

/// Echo requests sent before a host counts as not answering, so that one
/// lost packet does not switch profiles.
pub const PING_TRIES: u32 = 3;

/// The MAC addresses of the default gateways of all connected interfaces.
/// A gateway missing in the neighbor table is asked for, which takes up to
/// a few seconds if it does not answer.
///
/// On systems without an implementation the error kind is
/// [`io::ErrorKind::Unsupported`], as for the other functions here.
pub fn gateway_macs() -> io::Result<Vec<MacAddress>> {
    imp::conditions::gateway_macs()
}

/// The names of the connected VPN and dial-up connections of Windows.
/// Adapters of VPN clients are in [`crate::adapters::list`] instead.
pub fn vpn_connections() -> io::Result<Vec<String>> {
    imp::conditions::vpn_connections()
}

/// The networks Windows identified at all connected adapters.
pub fn networks() -> io::Result<Vec<NetworkProfile>> {
    imp::network_category::read_all()
}

/// Day and time in the time zone of the computer, `None` where it cannot
/// be read.
pub fn local_time() -> Option<LocalTime> {
    imp::conditions::local_time()
}

/// The user of this process, written `DOMAIN\name`.
pub fn user_name() -> io::Result<String> {
    imp::conditions::user_name()
}

/// Whether a host answers a ping: its name is resolved and up to
/// [`PING_TRIES`] echo requests are sent to its first address. A name that
/// cannot be resolved does not answer.
pub fn ping(host: &str) -> bool {
    let Some(target) = (host.trim(), 0)
        .to_socket_addrs()
        .ok()
        .and_then(|mut addresses| addresses.next())
    else {
        return false;
    };
    (0..PING_TRIES).any(|_| imp::conditions::ping(target, PING_TIMEOUT).unwrap_or(false))
}

/// Pings the hosts at the same time and returns who answered, by host.
pub fn ping_all(hosts: &BTreeSet<String>) -> BTreeMap<String, bool> {
    std::thread::scope(|scope| {
        let pings: Vec<_> = hosts
            .iter()
            .map(|host| (host, scope.spawn(|| ping(host))))
            .collect();
        pings
            .into_iter()
            .map(|(host, answer)| (host.clone(), answer.join().unwrap_or(false)))
            .collect()
    })
}

/// Reads what the conditions need, without the pings. With `scan` and
/// conditions on the range of a Wi-Fi network the Wi-Fi adapters scan
/// first, which takes a few seconds. What cannot be read stays unknown and
/// is named in [`Observed::problems`].
pub fn observe(needs: &Needs, scan: bool) -> Observed {
    let mut observed = Observed::default();
    if needs.wifi {
        match wifi(needs.wifi_scan, scan) {
            Ok(seen) => observed.wifi = Some(seen),
            Err(reason) => observed
                .problems
                .push(tr!("conditions.wi-fi-networks-cannot-be", reason)),
        }
    }
    if needs.networks {
        match networks() {
            Ok(networks) => observed.networks = Some(networks),
            Err(error) => observed.problems.push(tr!(
                "conditions.the-networks-windows-identified-cannot",
                error
            )),
        }
    }
    if needs.gateways {
        match gateway_macs() {
            Ok(gateways) => observed.gateways = Some(gateways),
            Err(error) => observed
                .problems
                .push(tr!("conditions.the-gateways-cannot-be-read", error)),
        }
    }
    if needs.vpn {
        match vpn_connections() {
            Ok(connections) => observed.vpn = Some(connections),
            Err(error) => observed
                .problems
                .push(tr!("conditions.the-vpn-connections-cannot-be", error)),
        }
    }
    observed
}

/// The Wi-Fi adapters and the access points. A computer without Wi-Fi
/// adapter has neither; without the list of access points, which conditions
/// on a connection do not need, the adapters stand alone.
fn wifi(needs_list: bool, scan: bool) -> Result<WifiSeen, String> {
    let links = match crate::wifi_options::links() {
        Ok(links) => links,
        Err(ProfileError::NoAdapter) => return Ok(WifiSeen::default()),
        Err(error) => return Err(error.to_string()),
    };
    if links.is_empty() {
        return Ok(WifiSeen::default());
    }
    let access_points = if needs_list && scan {
        crate::wifi::scan(crate::wifi::SCAN_TIMEOUT)
    } else {
        crate::wifi::access_points()
    };
    match access_points {
        Ok(access_points) => Ok(WifiSeen {
            links,
            access_points,
        }),
        Err(ScanError::NoAdapter) => Ok(WifiSeen {
            links,
            access_points: Vec::new(),
        }),
        Err(_) if !needs_list => Ok(WifiSeen {
            links,
            access_points: Vec::new(),
        }),
        Err(error) => Err(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_read_without_need() {
        assert_eq!(observe(&Needs::default(), true), Observed::default());
    }

    #[test]
    #[cfg(not(windows))]
    fn other_systems_report_what_they_cannot_read() {
        let needs = Needs {
            wifi: true,
            networks: true,
            gateways: true,
            vpn: true,
            ..Needs::default()
        };
        let observed = observe(&needs, false);
        assert_eq!(observed.problems.len(), 4);
        assert_eq!(observed.wifi, None);
        assert_eq!(observed.gateways, None);
        assert_eq!(local_time(), None);
        assert_eq!(user_name().unwrap_err().kind(), io::ErrorKind::Unsupported);
        assert!(!ping("127.0.0.1"));
    }

    #[test]
    #[cfg(windows)]
    fn the_computer_answers_its_own_ping() {
        assert!(ping("127.0.0.1"));
        assert!(ping(" ::1 "));
        assert!(ping("localhost"));
        // A name that cannot be resolved does not answer.
        assert!(!ping("no-such-host.invalid"));
        let hosts = BTreeSet::from(["127.0.0.1".to_owned(), "no-such-host.invalid".to_owned()]);
        assert_eq!(
            ping_all(&hosts),
            BTreeMap::from([
                ("127.0.0.1".to_owned(), true),
                ("no-such-host.invalid".to_owned(), false)
            ])
        );
    }

    #[test]
    #[cfg(windows)]
    fn time_user_and_network_are_read() {
        let now = local_time().unwrap();
        assert!(now.time.minutes() < 24 * 60);
        let user = user_name().unwrap();
        let (domain, name) = user.split_once('\\').unwrap();
        assert!(!domain.is_empty() && !name.is_empty(), "{user}");
        // Reading works on any computer, whatever is connected.
        let needs = Needs {
            networks: true,
            gateways: true,
            vpn: true,
            ..Needs::default()
        };
        let observed = observe(&needs, false);
        assert_eq!(observed.problems, Vec::<String>::new());
        assert!(observed.networks.is_some());
        assert!(observed.gateways.is_some());
        assert!(observed.vpn.is_some());
    }
}
