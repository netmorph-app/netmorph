// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Submenu "Wi-Fi" of the tray menu: the WLAN profiles of Windows, to
//! connect with one click.

use netmorph_core::adapter::AdapterId;
use netmorph_core::wifi::AccessPoint;
use netmorph_core::wifi_options::{Radio, WifiLink};
use netmorph_core::wifi_profile::WlanProfile;
use netmorph_i18n::tr;

use crate::command::AppCommand;
use crate::tray::TrayItem;

/// A WLAN profile in the menu.
#[derive(Debug, Clone, PartialEq, Eq)]
struct MenuProfile {
    name: String,
    /// Signal quality of the strongest access point of its network in
    /// range, in percent.
    signal: Option<u8>,
}

/// A Wi-Fi adapter in the menu with its profiles in the order shown.
#[derive(Debug, Clone, PartialEq, Eq)]
struct MenuAdapter {
    id: AdapterId,
    description: String,
    radio: Radio,
    connected: Option<String>,
    profiles: Vec<MenuProfile>,
}

/// What an entry of the submenu asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WifiTarget {
    /// Connect the adapter with this WLAN profile.
    Connect {
        /// The adapter.
        interface: AdapterId,
        /// Name of the profile.
        profile: String,
    },
    /// Disconnect the adapter.
    Disconnect {
        /// The adapter.
        interface: AdapterId,
    },
}

/// The submenu "Wi-Fi" of the tray menu.
///
/// Per adapter the profiles whose network is in range come first,
/// strongest signal first, then the others in the order of Windows. The
/// commands of the entries count the profiles through all adapters, so the
/// menu that was built answers what an entry means.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WifiMenu {
    adapters: Vec<MenuAdapter>,
    /// Name of the profile a connection attempt runs for.
    connecting: Option<String>,
}

impl WifiMenu {
    /// The menu for these adapters, profiles and access points in range.
    pub fn new(
        links: &[WifiLink],
        profiles: &[WlanProfile],
        access_points: &[AccessPoint],
    ) -> Self {
        let adapters = links
            .iter()
            .map(|link| {
                let mut listed: Vec<MenuProfile> = profiles
                    .iter()
                    .filter(|profile| profile.interface == link.id)
                    .map(|profile| MenuProfile {
                        name: profile.name.clone(),
                        signal: signal(profile, access_points),
                    })
                    .collect();
                // Stable: profiles out of range keep the order of Windows.
                listed.sort_by_key(|profile| std::cmp::Reverse(profile.signal));
                MenuAdapter {
                    id: link.id,
                    description: link.description.clone(),
                    radio: link.radio,
                    connected: link.profile.clone(),
                    profiles: listed,
                }
            })
            .collect();
        Self {
            adapters,
            connecting: None,
        }
    }

    /// Whether there is a Wi-Fi adapter; without one the tray menu has no
    /// submenu.
    pub fn is_empty(&self) -> bool {
        self.adapters.is_empty()
    }

    /// A connection attempt for this profile started or, with `None`,
    /// ended. While one runs the entries cannot be chosen.
    pub fn set_connecting(&mut self, profile: Option<String>) {
        self.connecting = profile;
    }

    /// Name of the profile a connection attempt runs for.
    pub fn connecting(&self) -> Option<&str> {
        self.connecting.as_deref()
    }

    /// Whether a connection attempt runs.
    pub fn is_connecting(&self) -> bool {
        self.connecting.is_some()
    }

    /// The entries of the submenu, top to bottom.
    pub fn items(&self) -> Vec<TrayItem> {
        let mut items = Vec::new();
        if let Some(profile) = &self.connecting {
            items.push(TrayItem::Note(tr!("wifi-menu.connecting-with", profile)));
            items.push(TrayItem::Separator);
        }
        let enabled = self.connecting.is_none();
        let mut index = 0u16;
        for (position, adapter) in self.adapters.iter().enumerate() {
            if position > 0 {
                items.push(TrayItem::Separator);
            }
            if self.adapters.len() > 1 {
                items.push(TrayItem::Note(adapter.description.clone()));
            }
            let first = index;
            index = index.saturating_add(u16::try_from(adapter.profiles.len()).unwrap_or(u16::MAX));
            match adapter.radio {
                Radio::Off => {
                    items.push(TrayItem::Note(
                        tr!("wifi-menu.wi-fi-is-switched-off").to_owned(),
                    ));
                    continue;
                }
                Radio::HardwareOff => {
                    items.push(TrayItem::Note(
                        tr!("wifi-menu.wi-fi-is-switched-off-at").to_owned(),
                    ));
                    continue;
                }
                Radio::On => {}
            }
            if adapter.profiles.is_empty() {
                items.push(TrayItem::Note(
                    tr!("wifi-menu.no-wi-fi-profiles").to_owned(),
                ));
            }
            let mut in_range = adapter.profiles.first().is_some_and(|p| p.signal.is_some());
            for (offset, profile) in adapter.profiles.iter().enumerate() {
                if in_range && profile.signal.is_none() {
                    items.push(TrayItem::Separator);
                    in_range = false;
                }
                let Some(number) = u16::try_from(offset)
                    .ok()
                    .and_then(|offset| first.checked_add(offset))
                else {
                    break;
                };
                items.push(TrayItem::Profile {
                    command: AppCommand::ConnectWifi(number),
                    name: match profile.signal {
                        Some(signal) => format!("{} ({signal} %)", profile.name),
                        None => profile.name.clone(),
                    },
                    active: adapter.connected.as_deref() == Some(profile.name.as_str()),
                    enabled,
                });
            }
            if adapter.connected.is_some()
                && let Ok(number) = u16::try_from(position)
            {
                items.push(TrayItem::Separator);
                items.push(TrayItem::Command {
                    command: AppCommand::DisconnectWifi(number),
                    label: tr!("common.disconnect"),
                    enabled,
                });
            }
        }
        items
    }

    /// What an entry of this menu asks for; `None` for a command of
    /// another kind or an entry the menu does not have.
    pub fn target(&self, command: AppCommand) -> Option<WifiTarget> {
        match command {
            AppCommand::ConnectWifi(number) => {
                let mut rest = usize::from(number);
                for adapter in &self.adapters {
                    if let Some(profile) = adapter.profiles.get(rest) {
                        return Some(WifiTarget::Connect {
                            interface: adapter.id,
                            profile: profile.name.clone(),
                        });
                    }
                    rest -= adapter.profiles.len();
                }
                None
            }
            AppCommand::DisconnectWifi(number) => {
                self.adapters
                    .get(usize::from(number))
                    .map(|adapter| WifiTarget::Disconnect {
                        interface: adapter.id,
                    })
            }
            _ => None,
        }
    }
}

/// Signal quality of the strongest access point in range that belongs to
/// the network of a profile, received by the adapter of the profile.
fn signal(profile: &WlanProfile, access_points: &[AccessPoint]) -> Option<u8> {
    let details = profile.details.as_ref()?;
    access_points
        .iter()
        .filter(|access_point| {
            access_point.interface == profile.interface
                && !access_point.ssid.is_empty()
                && details
                    .ssids
                    .iter()
                    .any(|ssid| ssid == access_point.ssid.as_bytes())
        })
        .map(|access_point| access_point.signal_quality)
        .max()
}

/// Puts the submenu "Wi-Fi" into the tray menu, before the commands of the
/// program. Without entries the menu stays as it is.
pub fn with_wifi(mut items: Vec<TrayItem>, wifi: Vec<TrayItem>) -> Vec<TrayItem> {
    if wifi.is_empty() {
        return items;
    }
    let place = items
        .iter()
        .position(|item| {
            matches!(
                item,
                TrayItem::Command {
                    command: AppCommand::ShowWindow,
                    ..
                }
            )
        })
        .unwrap_or(items.len());
    items.splice(
        place..place,
        [
            TrayItem::Group {
                name: tr!("common.wi-fi").to_owned(),
                items: wifi,
            },
            TrayItem::Separator,
        ],
    );
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use netmorph_core::adapter::MacAddress;
    use netmorph_core::wifi::{Security, Standard};
    use netmorph_core::wifi_profile::{
        ProfileDetails, ProfileScope, ProfileSecurity, ProfileSettings,
    };

    const WLAN: u128 = 1;
    const OTHER: u128 = 2;

    fn link(id: u128, radio: Radio, profile: Option<&str>) -> WifiLink {
        WifiLink {
            id: AdapterId::from_u128(id),
            description: format!("Wi-Fi {id}"),
            radio,
            profile: profile.map(str::to_owned),
            bssid: None,
        }
    }

    fn profile(id: u128, name: &str) -> WlanProfile {
        let settings = ProfileSettings {
            name: name.to_owned(),
            ssid: name.to_owned(),
            security: ProfileSecurity::Open,
            ..ProfileSettings::new()
        };
        WlanProfile {
            interface: AdapterId::from_u128(id),
            name: name.to_owned(),
            scope: ProfileScope::AllUsers,
            details: Some(ProfileDetails::parse(&settings.to_xml().unwrap()).unwrap()),
        }
    }

    fn access_point(id: u128, ssid: &str, last: u8, signal_quality: u8) -> AccessPoint {
        AccessPoint {
            interface: AdapterId::from_u128(id),
            ssid: ssid.to_owned(),
            bssid: MacAddress::new([2, 0, 0, 0, 0, last]),
            signal_quality,
            rssi_dbm: -60,
            frequency_khz: 2_412_000,
            standard: Standard::of_elements(&[]),
            security: Security::of_beacon(false, &[]),
            connected: false,
        }
    }

    fn names(items: &[TrayItem]) -> Vec<String> {
        items
            .iter()
            .map(|item| match item {
                TrayItem::Note(text) => format!("note: {text}"),
                TrayItem::Profile { name, active, .. } => {
                    format!("{}{name}", if *active { "* " } else { "" })
                }
                TrayItem::Command { label, .. } => format!("command: {label}"),
                TrayItem::Check { label, .. } => format!("check: {label}"),
                TrayItem::Group { name, .. } => format!("group: {name}"),
                TrayItem::Separator => "-".to_owned(),
            })
            .collect()
    }

    #[test]
    fn profiles_in_range_come_first_with_their_signal() {
        let menu = WifiMenu::new(
            &[link(WLAN, Radio::On, Some("Plant"))],
            &[
                profile(WLAN, "Hotel"),
                profile(WLAN, "Office"),
                profile(WLAN, "Plant"),
                profile(WLAN, "Home"),
            ],
            &[
                access_point(WLAN, "Plant", 1, 40),
                access_point(WLAN, "Plant", 2, 72),
                access_point(WLAN, "Office", 3, 90),
                // Received by another adapter.
                access_point(OTHER, "Hotel", 4, 99),
            ],
        );
        assert!(!menu.is_empty());
        assert_eq!(
            names(&menu.items()),
            [
                "Office (90 %)",
                "* Plant (72 %)",
                "-",
                "Hotel",
                "Home",
                "-",
                "command: Disconnect"
            ]
        );
        assert_eq!(
            menu.target(AppCommand::ConnectWifi(0)),
            Some(WifiTarget::Connect {
                interface: AdapterId::from_u128(WLAN),
                profile: "Office".to_owned()
            })
        );
        assert_eq!(
            menu.target(AppCommand::ConnectWifi(3)),
            Some(WifiTarget::Connect {
                interface: AdapterId::from_u128(WLAN),
                profile: "Home".to_owned()
            })
        );
        assert_eq!(menu.target(AppCommand::ConnectWifi(4)), None);
        assert_eq!(
            menu.target(AppCommand::DisconnectWifi(0)),
            Some(WifiTarget::Disconnect {
                interface: AdapterId::from_u128(WLAN)
            })
        );
        assert_eq!(menu.target(AppCommand::Quit), None);
    }

    #[test]
    fn several_adapters_are_named_and_count_on() {
        let menu = WifiMenu::new(
            &[link(WLAN, Radio::On, None), link(OTHER, Radio::On, None)],
            &[
                profile(WLAN, "Plant"),
                profile(OTHER, "Plant"),
                profile(OTHER, "Office"),
            ],
            &[],
        );
        assert_eq!(
            names(&menu.items()),
            [
                "note: Wi-Fi 1",
                "Plant",
                "-",
                "note: Wi-Fi 2",
                "Plant",
                "Office"
            ]
        );
        assert_eq!(
            menu.target(AppCommand::ConnectWifi(2)),
            Some(WifiTarget::Connect {
                interface: AdapterId::from_u128(OTHER),
                profile: "Office".to_owned()
            })
        );
        assert_eq!(menu.target(AppCommand::DisconnectWifi(2)), None);
    }

    #[test]
    fn an_adapter_switched_off_or_without_profiles_says_so() {
        let menu = WifiMenu::new(
            &[link(WLAN, Radio::Off, None), link(OTHER, Radio::On, None)],
            &[profile(WLAN, "Plant")],
            &[],
        );
        assert_eq!(
            names(&menu.items()),
            [
                "note: Wi-Fi 1",
                "note: Wi-Fi is switched off",
                "-",
                "note: Wi-Fi 2",
                "note: No Wi-Fi profiles"
            ]
        );
        let menu = WifiMenu::new(&[link(WLAN, Radio::HardwareOff, None)], &[], &[]);
        assert_eq!(
            names(&menu.items()),
            ["note: Wi-Fi is switched off at the device"]
        );
        assert!(WifiMenu::default().is_empty());
        assert!(WifiMenu::default().items().is_empty());
    }

    #[test]
    fn a_running_attempt_locks_the_entries() {
        let mut menu = WifiMenu::new(
            &[link(WLAN, Radio::On, Some("Plant"))],
            &[profile(WLAN, "Plant")],
            &[],
        );
        menu.set_connecting(Some("Office".to_owned()));
        assert!(menu.is_connecting());
        let items = menu.items();
        assert_eq!(names(&items)[0], "note: Connecting with \"Office\"…");
        assert!(items.iter().all(|item| match item {
            TrayItem::Profile { enabled, .. } | TrayItem::Command { enabled, .. } => !enabled,
            _ => true,
        }));
        menu.set_connecting(None);
        assert!(menu.items().iter().all(|item| match item {
            TrayItem::Profile { enabled, .. } | TrayItem::Command { enabled, .. } => *enabled,
            _ => true,
        }));
    }

    #[test]
    fn the_submenu_stands_before_the_commands() {
        let command = |command, label| TrayItem::Command {
            command,
            label,
            enabled: true,
        };
        let items = vec![
            TrayItem::Note("No profiles".to_owned()),
            TrayItem::Separator,
            command(AppCommand::ShowWindow, "Open netmorph"),
            command(AppCommand::Quit, "Exit"),
        ];
        assert_eq!(with_wifi(items.clone(), Vec::new()), items);
        let with = with_wifi(items, vec![TrayItem::Note("x".to_owned())]);
        assert_eq!(
            names(&with),
            [
                "note: No profiles",
                "-",
                "group: Wi-Fi",
                "-",
                "command: Open netmorph",
                "command: Exit"
            ]
        );
    }
}
