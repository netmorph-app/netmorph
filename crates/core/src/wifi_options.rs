// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Options for the Wi-Fi adapters that work while the app runs: Wi-Fi off
//! while a LAN adapter is connected, moving to the strongest access point
//! of the network and a log of what the adapters do.
//!
//! Only the rules are here; the app reads the adapters and carries out
//! what the rules ask for. Details in
//! `docs/wifi.md#wi-fi-options`.
//!
//! Times are milliseconds of any monotonic clock the application chooses;
//! the functions only compare them.

use std::collections::BTreeSet;

use netmorph_i18n::tr;
use serde_json::{Map, Value};

use crate::adapter::{AdapterId, AdapterKind, AdapterStatus, MacAddress, NetworkAdapter};
use crate::wifi::AccessPoint;

/// How long no LAN adapter must be connected before Wi-Fi is switched on
/// again. A LAN adapter that restarts, e.g. for a driver property, is gone
/// for a few seconds only.
pub const LAN_LOSS_DELAY_MS: u64 = 5000;

/// How much stronger another access point of the network must be received
/// before the adapter moves to it, in dB. Keeps an adapter between two
/// access points from moving back and forth.
pub const ROAM_MARGIN_DB: i32 = 10;

/// Name of the property with the adapters netmorph switched off.
const SWITCHED_OFF: &str = "switchedOff";

/// What the user chose for the Wi-Fi adapters. Everything is off by
/// default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WifiOptions {
    /// Switch Wi-Fi off while a LAN adapter is connected and on again
    /// without one.
    pub off_with_lan: bool,
    /// Move to the strongest access point of the connected network.
    pub roam_to_strongest: bool,
    /// Write what the Wi-Fi adapters do to a log.
    pub log: bool,
}

impl WifiOptions {
    /// Whether any option needs the adapters to be watched.
    pub fn any(self) -> bool {
        self.off_with_lan || self.roam_to_strongest || self.log
    }
}

/// Whether the radio of a Wi-Fi adapter is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Radio {
    /// On.
    On,
    /// Switched off in Windows; a program can switch it on.
    Off,
    /// Switched off by a switch of the device; no program can switch it on.
    HardwareOff,
}

/// A Wi-Fi adapter with its radio and what it is connected to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiLink {
    /// The adapter.
    pub id: AdapterId,
    /// Description of the adapter, the name of its device.
    pub description: String,
    /// Its radio.
    pub radio: Radio,
    /// Name of the WLAN profile it is connected with.
    pub profile: Option<String>,
    /// The access point it is connected with, if Windows names it.
    pub bssid: Option<MacAddress>,
}

impl WifiLink {
    /// What the adapter does now, for the first entry of the log.
    pub fn describe(&self) -> String {
        let state = match (&self.radio, &self.profile) {
            (Radio::Off, _) => tr!("common.switched-off").to_owned(),
            (Radio::HardwareOff, _) => tr!("wifi-options.switched-off-at-the-device").to_owned(),
            (Radio::On, Some(profile)) => connected_text(profile, self.bssid),
            (Radio::On, None) => tr!("common.not-connected").to_owned(),
        };
        format!("{}: {state}", self.description)
    }
}

fn connected_text(profile: &str, bssid: Option<MacAddress>) -> String {
    match bssid {
        Some(bssid) => tr!("wifi-options.connected-with-over", profile, bssid),
        None => tr!("wifi-options.connected-with", profile),
    }
}

/// What changed between two readings of the Wi-Fi adapters, one line per
/// change, for the log.
pub fn changes(before: &[WifiLink], after: &[WifiLink]) -> Vec<String> {
    let mut lines = Vec::new();
    for old in before {
        if !after.iter().any(|new| new.id == old.id) {
            lines.push(tr!(
                "wifi-options.adapter-removed",
                description = old.description
            ));
        }
    }
    for new in after {
        let name = &new.description;
        let Some(old) = before.iter().find(|old| old.id == new.id) else {
            lines.push(tr!("wifi-options.adapter-found", name));
            lines.push(new.describe());
            continue;
        };
        if old.radio != new.radio {
            lines.push(match new.radio {
                Radio::On => tr!("wifi-options.switched-on", name),
                Radio::Off => tr!("wifi-options.switched-off", name),
                Radio::HardwareOff => tr!("wifi-options.adapter-switched-off-at-the-device", name),
            });
        }
        match (&old.profile, &new.profile) {
            (None, None) => {}
            (Some(profile), None) => {
                lines.push(tr!("wifi-options.disconnected-from", name, profile))
            }
            (None, Some(profile)) => {
                lines.push(format!("{name}: {}", connected_text(profile, new.bssid)));
            }
            (Some(left), Some(profile)) if left != profile => lines.push(tr!(
                "wifi-options.instead-of",
                name,
                bssid = connected_text(profile, new.bssid),
                left
            )),
            (Some(_), Some(profile)) => match (old.bssid, new.bssid) {
                (Some(from), Some(to)) if from != to => lines.push(tr!(
                    "wifi-options.moved-from-access-point-to",
                    name,
                    from,
                    to,
                    profile
                )),
                (None, Some(to)) => {
                    lines.push(format!("{name}: {}", connected_text(profile, Some(to))));
                }
                _ => {}
            },
        }
    }
    lines
}

/// Whether a LAN adapter is connected. Adapters the user hid do not count,
/// so that a virtual or test adapter of the type LAN can be left out.
pub fn lan_connected(adapters: &[NetworkAdapter], hidden: &BTreeSet<AdapterId>) -> bool {
    adapters.iter().any(|adapter| {
        adapter.kind == AdapterKind::Lan
            && adapter.status == AdapterStatus::Connected
            && !hidden.contains(&adapter.id)
    })
}

/// What [`LanSwitch`] asks the application to do with a radio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RadioAction {
    /// Switch the radio of this adapter off.
    Off(AdapterId),
    /// Switch the radio of this adapter on.
    On(AdapterId),
}

/// Switches Wi-Fi off while a LAN adapter is connected and on again
/// without one.
///
/// It acts when the LAN connection changes, not all the time: Wi-Fi the
/// user switches on beside the LAN connection stays on. Only radios it
/// switched off itself are switched on again; they are remembered in a file
/// so that this also works after a restart.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LanSwitch {
    /// Whether a LAN adapter counts as connected, `None` before the first
    /// step.
    lan: Option<bool>,
    lost_at: Option<u64>,
    switched_off: BTreeSet<AdapterId>,
}

impl LanSwitch {
    /// A switch that remembers the adapters switched off earlier.
    pub fn new(switched_off: BTreeSet<AdapterId>) -> Self {
        Self {
            switched_off,
            ..Self::default()
        }
    }

    /// The adapters it switched off and has not switched on again.
    pub fn switched_off(&self) -> &BTreeSet<AdapterId> {
        &self.switched_off
    }

    /// A reading at time `now`. Returns what to do with the radios.
    pub fn step(&mut self, now: u64, lan_connected: bool, links: &[WifiLink]) -> Vec<RadioAction> {
        if lan_connected {
            self.lost_at = None;
            if self.lan == Some(true) {
                return Vec::new();
            }
            self.lan = Some(true);
            let on: Vec<AdapterId> = links
                .iter()
                .filter(|link| link.radio == Radio::On)
                .map(|link| link.id)
                .collect();
            self.switched_off.extend(&on);
            return on.into_iter().map(RadioAction::Off).collect();
        }
        match self.lan {
            Some(false) => Vec::new(),
            Some(true) => {
                let lost_at = *self.lost_at.get_or_insert(now);
                if now.saturating_sub(lost_at) < LAN_LOSS_DELAY_MS {
                    return Vec::new();
                }
                self.switch_on(links)
            }
            // The LAN connection ended while the program did not run.
            None => self.switch_on(links),
        }
    }

    /// The option was switched off: the radios it holds off go on again.
    pub fn release(&mut self, links: &[WifiLink]) -> Vec<RadioAction> {
        let actions = self.switch_on(links);
        self.lan = None;
        actions
    }

    fn switch_on(&mut self, links: &[WifiLink]) -> Vec<RadioAction> {
        self.lan = Some(false);
        self.lost_at = None;
        let actions = links
            .iter()
            .filter(|link| link.radio == Radio::Off && self.switched_off.contains(&link.id))
            .map(|link| RadioAction::On(link.id))
            .collect();
        // An adapter that is not there now is left to the user as well.
        self.switched_off.clear();
        actions
    }
}

/// The remembered adapters as JSON with a final line break.
pub fn switched_off_to_json(adapters: &BTreeSet<AdapterId>) -> String {
    let mut root = Map::new();
    root.insert(
        SWITCHED_OFF.to_owned(),
        adapters
            .iter()
            .map(|id| Value::String(id.to_string()))
            .collect(),
    );
    let mut text = serde_json::to_string_pretty(&Value::Object(root))
        .expect("a JSON tree can always be written");
    text.push('\n');
    text
}

/// Reads the remembered adapters. Never fails: whatever cannot be read is
/// left out.
pub fn switched_off_from_json(text: &str) -> BTreeSet<AdapterId> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(root)) => match root.get(SWITCHED_OFF) {
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(Value::as_str)
                .filter_map(|id| id.parse().ok())
                .collect(),
            _ => BTreeSet::new(),
        },
        _ => BTreeSet::new(),
    }
}

/// The access point a connected adapter should move to: the strongest one
/// of the same network with the same security, if it is received at least
/// [`ROAM_MARGIN_DB`] stronger than the one the adapter is connected with.
/// `None` if the adapter stays, also when its own access point is not in
/// the list.
pub fn roam_target<'a>(
    link: &WifiLink,
    access_points: &'a [AccessPoint],
) -> Option<&'a AccessPoint> {
    let bssid = link.bssid?;
    link.profile.as_ref()?;
    let current = access_points
        .iter()
        .find(|access_point| access_point.interface == link.id && access_point.bssid == bssid)?;
    if current.ssid.is_empty() {
        return None;
    }
    access_points
        .iter()
        .filter(|candidate| {
            candidate.interface == link.id
                && candidate.bssid != bssid
                && candidate.ssid == current.ssid
                && candidate.security == current.security
        })
        .max_by_key(|candidate| candidate.rssi_dbm)
        .filter(|best| best.rssi_dbm >= current.rssi_dbm + ROAM_MARGIN_DB)
}

/// Line of the log for a move to a stronger access point.
pub fn roam_text(link: &WifiLink, current_dbm: Option<i32>, target: &AccessPoint) -> String {
    let before = match current_dbm {
        Some(dbm) => tr!("wifi-options.instead-of-dbm", dbm),
        None => String::new(),
    };
    tr!(
        "wifi-options.moving-to-the-stronger-access",
        description = link.description,
        bssid = target.bssid,
        ssid_text = target.ssid_text(),
        dbm = target.rssi_dbm,
        before
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wifi::{Security, Standard};

    const WLAN: u128 = 1;
    const OTHER: u128 = 2;

    fn mac(last: u8) -> MacAddress {
        MacAddress::new([0x02, 0x1a, 0x2b, 0x3c, 0x4d, last])
    }

    fn link(id: u128, radio: Radio, profile: Option<&str>, bssid: Option<u8>) -> WifiLink {
        WifiLink {
            id: AdapterId::from_u128(id),
            description: format!("Wi-Fi {id}"),
            radio,
            profile: profile.map(str::to_owned),
            bssid: bssid.map(mac),
        }
    }

    fn access_point(id: u128, ssid: &str, last: u8, rssi_dbm: i32) -> AccessPoint {
        AccessPoint {
            interface: AdapterId::from_u128(id),
            ssid: ssid.to_owned(),
            bssid: mac(last),
            signal_quality: 50,
            rssi_dbm,
            frequency_khz: 2_412_000,
            standard: Standard::of_elements(&[]),
            security: Security::of_beacon(false, &[]),
            connected: false,
        }
    }

    fn adapter(id: u128, kind: AdapterKind, status: AdapterStatus) -> NetworkAdapter {
        NetworkAdapter {
            id: AdapterId::from_u128(id),
            name: format!("Adapter {id}"),
            description: String::new(),
            kind,
            status,
            mac_address: None,
            permanent_mac_address: None,
        }
    }

    #[test]
    fn the_state_of_an_adapter_is_described() {
        assert_eq!(
            link(WLAN, Radio::On, Some("Plant"), Some(1)).describe(),
            "Wi-Fi 1: connected with Plant over 02-1A-2B-3C-4D-01"
        );
        assert_eq!(
            link(WLAN, Radio::On, Some("Plant"), None).describe(),
            "Wi-Fi 1: connected with Plant"
        );
        assert_eq!(
            link(WLAN, Radio::On, None, None).describe(),
            "Wi-Fi 1: not connected"
        );
        assert_eq!(
            link(WLAN, Radio::Off, None, None).describe(),
            "Wi-Fi 1: switched off"
        );
        assert_eq!(
            link(WLAN, Radio::HardwareOff, None, None).describe(),
            "Wi-Fi 1: switched off at the device"
        );
    }

    #[test]
    fn changes_name_connection_access_point_and_radio() {
        let connected = link(WLAN, Radio::On, Some("Plant"), Some(1));
        assert_eq!(
            changes(
                std::slice::from_ref(&connected),
                std::slice::from_ref(&connected)
            ),
            Vec::<String>::new()
        );
        assert_eq!(
            changes(
                &[link(WLAN, Radio::On, None, None)],
                std::slice::from_ref(&connected)
            ),
            ["Wi-Fi 1: connected with Plant over 02-1A-2B-3C-4D-01"]
        );
        assert_eq!(
            changes(
                std::slice::from_ref(&connected),
                &[link(WLAN, Radio::On, Some("Plant"), Some(2))]
            ),
            ["Wi-Fi 1: moved from access point 02-1A-2B-3C-4D-01 to 02-1A-2B-3C-4D-02 of Plant"]
        );
        assert_eq!(
            changes(
                std::slice::from_ref(&connected),
                &[link(WLAN, Radio::On, Some("Office"), Some(3))]
            ),
            ["Wi-Fi 1: connected with Office over 02-1A-2B-3C-4D-03 instead of Plant"]
        );
        assert_eq!(
            changes(
                std::slice::from_ref(&connected),
                &[link(WLAN, Radio::Off, None, None)]
            ),
            ["Wi-Fi 1: switched off", "Wi-Fi 1: disconnected from Plant"]
        );
        assert_eq!(
            changes(
                &[link(WLAN, Radio::Off, None, None)],
                &[link(WLAN, Radio::On, None, None)]
            ),
            ["Wi-Fi 1: switched on"]
        );
        // Windows names the access point a moment after the connection.
        assert_eq!(
            changes(
                &[link(WLAN, Radio::On, Some("Plant"), None)],
                std::slice::from_ref(&connected)
            ),
            ["Wi-Fi 1: connected with Plant over 02-1A-2B-3C-4D-01"]
        );
    }

    #[test]
    fn changes_name_adapters_that_come_and_go() {
        let first = link(WLAN, Radio::On, None, None);
        let second = link(OTHER, Radio::Off, None, None);
        assert_eq!(
            changes(
                std::slice::from_ref(&first),
                &[first.clone(), second.clone()]
            ),
            ["Wi-Fi 2: adapter found", "Wi-Fi 2: switched off"]
        );
        assert_eq!(
            changes(&[first.clone(), second], &[first]),
            ["Wi-Fi 2: adapter removed"]
        );
    }

    #[test]
    fn only_connected_lan_adapters_that_are_shown_count() {
        let hidden = BTreeSet::new();
        let lan = adapter(10, AdapterKind::Lan, AdapterStatus::Connected);
        assert!(lan_connected(std::slice::from_ref(&lan), &hidden));
        assert!(!lan_connected(
            &[
                adapter(10, AdapterKind::Lan, AdapterStatus::Disconnected),
                adapter(11, AdapterKind::Wlan, AdapterStatus::Connected),
                adapter(12, AdapterKind::Virtual, AdapterStatus::Connected),
                adapter(13, AdapterKind::Vpn, AdapterStatus::Connected),
            ],
            &hidden
        ));
        assert!(!lan_connected(
            std::slice::from_ref(&lan),
            &BTreeSet::from([lan.id])
        ));
        assert!(!lan_connected(&[], &hidden));
    }

    #[test]
    fn wifi_goes_off_with_lan_and_on_again_without() {
        let id = AdapterId::from_u128(WLAN);
        let on = [link(WLAN, Radio::On, Some("Plant"), Some(1))];
        let off = [link(WLAN, Radio::Off, None, None)];
        let mut switch = LanSwitch::default();

        // Without LAN nothing happens.
        assert_eq!(switch.step(0, false, &on), []);
        assert_eq!(switch.step(2000, true, &on), [RadioAction::Off(id)]);
        assert_eq!(switch.switched_off(), &BTreeSet::from([id]));
        // It acts once, not with every reading.
        assert_eq!(switch.step(4000, true, &off), []);

        // The cable is pulled: on again after the delay.
        assert_eq!(switch.step(6000, false, &off), []);
        assert_eq!(switch.step(8000, false, &off), []);
        assert_eq!(switch.step(11_000, false, &off), [RadioAction::On(id)]);
        assert!(switch.switched_off().is_empty());
        assert_eq!(switch.step(13_000, false, &on), []);
    }

    #[test]
    fn a_short_loss_of_the_lan_connection_changes_nothing() {
        let off = [link(WLAN, Radio::Off, None, None)];
        let mut switch = LanSwitch::default();
        switch.step(0, true, &[link(WLAN, Radio::On, None, None)]);
        assert_eq!(switch.step(2000, false, &off), []);
        assert_eq!(switch.step(4000, true, &off), []);
        // The delay starts anew with the next loss.
        assert_eq!(switch.step(6000, false, &off), []);
        assert_eq!(switch.step(10_000, false, &off), []);
        assert_eq!(
            switch.step(11_000, false, &off),
            [RadioAction::On(AdapterId::from_u128(WLAN))]
        );
    }

    #[test]
    fn wifi_the_user_switched_is_left_alone() {
        let mut switch = LanSwitch::default();
        // Already off when the LAN connection comes: not netmorph's.
        let off = [link(WLAN, Radio::Off, None, None)];
        assert_eq!(switch.step(0, true, &off), []);
        assert_eq!(switch.step(2000, false, &off), []);
        assert_eq!(switch.step(8000, false, &off), []);

        // Switched on by the user beside the LAN connection: stays on.
        let on = [link(WLAN, Radio::On, None, None)];
        let mut switch = LanSwitch::default();
        assert_eq!(switch.step(0, true, &on).len(), 1);
        assert_eq!(switch.step(2000, true, &on), []);
        assert_eq!(switch.step(4000, false, &on), []);
        assert_eq!(switch.step(10_000, false, &on), []);
        assert!(switch.switched_off().is_empty());

        // A radio switched off at the device cannot be switched.
        let hardware = [link(WLAN, Radio::HardwareOff, None, None)];
        let mut switch = LanSwitch::default();
        assert_eq!(switch.step(0, true, &hardware), []);
    }

    #[test]
    fn remembered_adapters_go_on_after_a_restart_without_lan() {
        let id = AdapterId::from_u128(WLAN);
        let links = [
            link(WLAN, Radio::Off, None, None),
            link(OTHER, Radio::Off, None, None),
        ];
        let mut switch = LanSwitch::new(BTreeSet::from([id]));
        assert_eq!(switch.step(0, false, &links), [RadioAction::On(id)]);

        // With LAN still connected they stay off and remembered.
        let mut switch = LanSwitch::new(BTreeSet::from([id]));
        assert_eq!(switch.step(0, true, &links), []);
        assert_eq!(switch.switched_off(), &BTreeSet::from([id]));
    }

    #[test]
    fn switching_the_option_off_releases_the_radios() {
        let id = AdapterId::from_u128(WLAN);
        let mut switch = LanSwitch::default();
        switch.step(0, true, &[link(WLAN, Radio::On, None, None)]);
        let off = [link(WLAN, Radio::Off, None, None)];
        assert_eq!(switch.release(&off), [RadioAction::On(id)]);
        assert!(switch.switched_off().is_empty());
        // Switched on again, it starts as new.
        assert_eq!(
            switch.step(1000, true, &[link(WLAN, Radio::On, None, None)]),
            [RadioAction::Off(id)]
        );
    }

    #[test]
    fn remembered_adapters_round_trip() {
        let adapters = BTreeSet::from([AdapterId::from_u128(WLAN), AdapterId::from_u128(OTHER)]);
        let text = switched_off_to_json(&adapters);
        assert!(text.starts_with("{\n  \"switchedOff\": ["), "{text}");
        assert_eq!(switched_off_from_json(&text), adapters);
        for broken in [
            "",
            "[]",
            "{\"switchedOff\": 3}",
            "{\"switchedOff\": [\"x\", 1]}",
        ] {
            assert!(switched_off_from_json(broken).is_empty(), "{broken}");
        }
    }

    #[test]
    fn the_adapter_moves_to_a_clearly_stronger_access_point() {
        let connected = link(WLAN, Radio::On, Some("Plant"), Some(1));
        let list = [
            access_point(WLAN, "Plant", 1, -75),
            access_point(WLAN, "Plant", 2, -60),
            access_point(WLAN, "Plant", 3, -68),
            // Stronger, but another network or another adapter.
            access_point(WLAN, "Office", 4, -40),
            access_point(OTHER, "Plant", 5, -40),
        ];
        assert_eq!(
            roam_target(&connected, &list).map(|ap| ap.bssid),
            Some(mac(2))
        );
        assert_eq!(
            roam_text(&connected, Some(-75), &list[1]),
            "Wi-Fi 1: moving to the stronger access point 02-1A-2B-3C-4D-02 of Plant \
             (-60 dBm instead of -75 dBm)"
        );
    }

    #[test]
    fn the_adapter_stays_without_a_clear_gain() {
        let connected = link(WLAN, Radio::On, Some("Plant"), Some(1));
        // Less than the margin.
        let close = [
            access_point(WLAN, "Plant", 1, -70),
            access_point(WLAN, "Plant", 2, -61),
        ];
        assert_eq!(roam_target(&connected, &close), None);
        // Its own access point is not in the list.
        assert_eq!(roam_target(&connected, &close[1..]), None);
        // Not connected, or Windows names no access point.
        assert_eq!(
            roam_target(&link(WLAN, Radio::On, None, None), &close),
            None
        );
        assert_eq!(
            roam_target(&link(WLAN, Radio::On, Some("Plant"), None), &close),
            None
        );
        // Another security is another network.
        let mut other = access_point(WLAN, "Plant", 2, -40);
        other.security = Security::of_beacon(true, &[]);
        assert_eq!(roam_target(&connected, &[close[0].clone(), other]), None);
        // A hidden network has no name to compare.
        let hidden = [
            access_point(WLAN, "", 1, -70),
            access_point(WLAN, "", 2, -40),
        ];
        assert_eq!(roam_target(&connected, &hidden), None);
    }

    #[test]
    fn options_need_watching_only_when_one_is_on() {
        assert!(!WifiOptions::default().any());
        assert!(
            WifiOptions {
                log: true,
                ..WifiOptions::default()
            }
            .any()
        );
    }
}
