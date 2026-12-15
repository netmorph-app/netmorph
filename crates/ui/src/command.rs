// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Commands that reach the application from outside the main window: from the
//! tray icon and from a second start of the program.

use netmorph_core::profile::ItemId;
use netmorph_core::windows_pages::WindowsPage;

/// Prefix of the menu identifier of a profile.
const PROFILE_PREFIX: &str = "profile:";

/// Prefix of the menu identifier of a WLAN profile.
const WIFI_PREFIX: &str = "wifi:";

/// Prefix of the menu identifier of "Disconnect" of a Wi-Fi adapter.
const WIFI_OFF_PREFIX: &str = "wifi-disconnect:";

/// Prefix of the menu identifier of a page of the Windows settings.
const WINDOWS_PREFIX: &str = "windows:";

/// A request to the running application.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppCommand {
    /// Show the main window and bring it to the front.
    ShowWindow,
    /// Show the main window with the area "Settings".
    ShowSettings,
    /// Show or hide the network info.
    ToggleNetworkInfo,
    /// Open a page of the Windows settings.
    OpenWindowsPage(WindowsPage),
    /// Activate the saved profile with this ID.
    Activate(ItemId),
    /// Connect with the WLAN profile that has this number in the submenu
    /// "Wi-Fi" of the tray menu, see [`crate::WifiMenu`].
    ConnectWifi(u16),
    /// Disconnect the Wi-Fi adapter with this number in the submenu.
    DisconnectWifi(u16),
    /// Switch the automatic activation on or off.
    ToggleAutomation,
    /// End the application, tray icon included.
    Quit,
}

impl AppCommand {
    /// Stable identifier, used as the id of the tray menu entry.
    pub fn id(self) -> String {
        match self {
            Self::ShowWindow => "show-window".to_owned(),
            Self::ShowSettings => "settings".to_owned(),
            Self::ToggleNetworkInfo => "network-info".to_owned(),
            Self::OpenWindowsPage(page) => format!("{WINDOWS_PREFIX}{}", page.id()),
            Self::Activate(id) => format!("{PROFILE_PREFIX}{id}"),
            Self::ConnectWifi(number) => format!("{WIFI_PREFIX}{number}"),
            Self::DisconnectWifi(number) => format!("{WIFI_OFF_PREFIX}{number}"),
            Self::ToggleAutomation => "automation".to_owned(),
            Self::Quit => "quit".to_owned(),
        }
    }

    /// The command with the given identifier.
    pub fn from_id(id: &str) -> Option<Self> {
        if let Some(profile) = id.strip_prefix(PROFILE_PREFIX) {
            return profile.parse().ok().map(Self::Activate);
        }
        if let Some(number) = id.strip_prefix(WIFI_PREFIX) {
            return number.parse().ok().map(Self::ConnectWifi);
        }
        if let Some(number) = id.strip_prefix(WIFI_OFF_PREFIX) {
            return number.parse().ok().map(Self::DisconnectWifi);
        }
        if let Some(page) = id.strip_prefix(WINDOWS_PREFIX) {
            return WindowsPage::from_id(page).map(Self::OpenWindowsPage);
        }
        [
            Self::ShowWindow,
            Self::ShowSettings,
            Self::ToggleNetworkInfo,
            Self::ToggleAutomation,
            Self::Quit,
        ]
        .into_iter()
        .find(|command| command.id() == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip() {
        for command in [
            AppCommand::ShowWindow,
            AppCommand::ShowSettings,
            AppCommand::ToggleNetworkInfo,
            AppCommand::OpenWindowsPage(WindowsPage::DeviceManager),
            AppCommand::Activate(ItemId::random()),
            AppCommand::ConnectWifi(12),
            AppCommand::DisconnectWifi(1),
            AppCommand::ToggleAutomation,
            AppCommand::Quit,
        ] {
            assert_eq!(AppCommand::from_id(&command.id()), Some(command));
        }
        assert_eq!(AppCommand::from_id("unknown"), None);
        assert_eq!(AppCommand::from_id("profile:x"), None);
        assert_eq!(AppCommand::from_id("wifi:x"), None);
        assert_eq!(AppCommand::from_id("windows:x"), None);
        assert_eq!(AppCommand::from_id("wifi-disconnect:70000"), None);
    }
}
