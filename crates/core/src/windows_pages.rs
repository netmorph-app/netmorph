// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Pages of the Windows settings that the menu "Windows settings" opens.
//! Details in `docs/tools.md#windows-settings`.

use netmorph_i18n::tr;

/// A page of the Windows settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WindowsPage {
    /// The folder with the network connections.
    NetworkConnections,
    /// "Network & internet" in the Settings app.
    NetworkSettings,
    /// Windows Defender Firewall in the Control Panel.
    Firewall,
    /// The Device Manager.
    DeviceManager,
    /// "Proxy" in the Settings app.
    Proxy,
}

/// What opens a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageTarget {
    /// A file in the system folder of Windows.
    SystemFile(&'static str),
    /// An address of the Settings app.
    Address(&'static str),
}

impl WindowsPage {
    /// The pages in the order of the menu.
    pub const ALL: [Self; 5] = [
        Self::NetworkConnections,
        Self::NetworkSettings,
        Self::Firewall,
        Self::DeviceManager,
        Self::Proxy,
    ];

    /// Text of the menu entry.
    pub fn label(self) -> &'static str {
        match self {
            Self::NetworkConnections => tr!("windows-pages.network-connections"),
            Self::NetworkSettings => tr!("windows-pages.network-settings"),
            Self::Firewall => tr!("windows-pages.firewall"),
            Self::DeviceManager => tr!("windows-pages.device-manager"),
            Self::Proxy => tr!("windows-pages.proxy-settings"),
        }
    }

    /// Stable identifier.
    pub fn id(self) -> &'static str {
        match self {
            Self::NetworkConnections => "network-connections",
            Self::NetworkSettings => "network-settings",
            Self::Firewall => "firewall",
            Self::DeviceManager => "device-manager",
            Self::Proxy => "proxy",
        }
    }

    /// The page with the given identifier.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|page| page.id() == id)
    }

    /// What opens the page.
    pub fn target(self) -> PageTarget {
        match self {
            Self::NetworkConnections => PageTarget::SystemFile("ncpa.cpl"),
            Self::NetworkSettings => PageTarget::Address("ms-settings:network"),
            Self::Firewall => PageTarget::SystemFile("firewall.cpl"),
            Self::DeviceManager => PageTarget::SystemFile("devmgmt.msc"),
            Self::Proxy => PageTarget::Address("ms-settings:network-proxy"),
        }
    }

    /// Message for a page that did not open.
    pub fn failure(self, reason: &str) -> String {
        tr!("windows-pages.was-not-opened", value = self.label(), reason)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip() {
        for page in WindowsPage::ALL {
            assert_eq!(WindowsPage::from_id(page.id()), Some(page));
        }
        assert_eq!(WindowsPage::from_id("unknown"), None);
    }

    #[test]
    fn targets_are_plain_file_names_or_addresses_of_the_settings_app() {
        for page in WindowsPage::ALL {
            match page.target() {
                PageTarget::SystemFile(name) => assert!(!name.contains(['/', '\\', ':'])),
                PageTarget::Address(address) => assert!(address.starts_with("ms-settings:")),
            }
        }
    }
}
