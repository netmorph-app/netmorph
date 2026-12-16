// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Network info at the tray icon: the addresses, gateways and DNS servers
//! each adapter has right now, for the info window, its text to copy and
//! the tooltip of the icon.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use netmorph_core::adapter::{AdapterId, AdapterKind, AdapterStatus, NetworkAdapter};
use netmorph_core::addresses::{AdapterAddresses, is_link_local_v6, is_placeholder_dns};
use netmorph_i18n::tr;

/// Width of the labels in the text to copy, e.g. "Gateway  ".
const LABEL_WIDTH: usize = 9;

/// Most UTF-16 units Windows shows in the tooltip of a tray icon.
pub const TOOLTIP_MAX_UNITS: usize = 127;

/// One line of values below the head of an adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoLine {
    /// "IPv4", "IPv6", "Gateway" or "DNS".
    pub label: &'static str,
    /// The values, one per row.
    pub values: Vec<String>,
}

/// An adapter in the network info.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoAdapter {
    /// ID of the adapter.
    pub id: AdapterId,
    /// Name, e.g. "Ethernet".
    pub name: String,
    /// Kind, state and how IPv4 is configured, e.g. "LAN, Connected, DHCP".
    pub summary: String,
    /// Connection state.
    pub status: AdapterStatus,
    /// Whether the adapter is connected.
    pub connected: bool,
    /// Address lines; empty if the adapter has no address.
    pub lines: Vec<InfoLine>,
}

impl InfoAdapter {
    /// Whether the adapter has an IPv4 or IPv6 address to show.
    pub fn has_address(&self) -> bool {
        self.lines
            .iter()
            .any(|line| matches!(line.label, "IPv4" | "IPv6"))
    }

    /// The first IPv4 address, else the first IPv6 address.
    fn first_address(&self) -> Option<(&str, usize)> {
        ["IPv4", "IPv6"].iter().find_map(|label| {
            self.lines
                .iter()
                .find(|line| line.label == *label)
                .and_then(|line| line.values.first().map(|v| (v.as_str(), line.values.len())))
        })
    }
}

/// The network info: adapters with their current addresses.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NetworkInfo {
    adapters: Vec<InfoAdapter>,
    error: Option<String>,
}

impl NetworkInfo {
    /// Joins the adapter list with the current addresses.
    ///
    /// Shown are the adapters the user has not hidden: all connected ones,
    /// LAN and WLAN adapters also disconnected or disabled, so that a
    /// missing cable shows. Connected adapters come first, otherwise the
    /// order of the list stays.
    pub fn new(
        adapters: &[NetworkAdapter],
        hidden: &BTreeSet<AdapterId>,
        addresses: Result<&[AdapterAddresses], &str>,
    ) -> Self {
        let (addresses, error) = match addresses {
            Ok(addresses) => (addresses, None),
            Err(error) => (&[][..], Some(error.to_owned())),
        };
        let mut shown: Vec<InfoAdapter> = adapters
            .iter()
            .filter(|adapter| !hidden.contains(&adapter.id))
            .filter(|adapter| {
                adapter.status == AdapterStatus::Connected
                    || matches!(adapter.kind, AdapterKind::Lan | AdapterKind::Wlan)
                        && matches!(
                            adapter.status,
                            AdapterStatus::Disconnected | AdapterStatus::Disabled
                        )
            })
            .map(|adapter| {
                let current = addresses.iter().find(|a| a.id == Some(adapter.id));
                info_adapter(adapter, current)
            })
            .collect();
        shown.sort_by_key(|adapter| !adapter.connected);
        Self {
            adapters: shown,
            error,
        }
    }

    /// The adapters to show.
    pub fn adapters(&self) -> &[InfoAdapter] {
        &self.adapters
    }

    /// Why the addresses could not be read, if they could not.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The whole info as text, as "Copy all" puts it on the clipboard.
    pub fn copy_text(&self) -> String {
        let mut text = String::new();
        for adapter in &self.adapters {
            let _ = writeln!(text, "{} ({})", adapter.name, adapter.summary);
            if !adapter.has_address() {
                let _ = writeln!(text, "{}", tr!("network-info.no-address-indented"));
            }
            for line in &adapter.lines {
                for (index, value) in line.values.iter().enumerate() {
                    let label = if index == 0 { line.label } else { "" };
                    let _ = writeln!(text, "  {label:<LABEL_WIDTH$}{value}");
                }
            }
        }
        if let Some(error) = &self.error {
            let _ = writeln!(
                text,
                "{}",
                tr!("network-info.the-addresses-cannot-be-read", error)
            );
        }
        text
    }

    /// The info as Markdown for a view whose text can be selected: per
    /// adapter its name in bold with the summary, the values in a block of
    /// fixed width.
    pub fn markdown(&self) -> String {
        let mut text = String::new();
        for adapter in &self.adapters {
            let _ = writeln!(
                text,
                "**{}** · {}\n",
                escape_markdown(&adapter.name),
                adapter.summary
            );
            text.push_str("```text\n");
            if !adapter.has_address() {
                text.push_str(tr!("network-info.no-address-line"));
            }
            for line in &adapter.lines {
                for (index, value) in line.values.iter().enumerate() {
                    let label = if index == 0 { line.label } else { "" };
                    let _ = writeln!(text, "{label:<LABEL_WIDTH$}{value}");
                }
            }
            text.push_str("```\n\n");
        }
        if self.adapters.is_empty() {
            text.push_str(tr!("network-info.no-network-adapters-to-show"));
        }
        if let Some(error) = &self.error {
            let _ = writeln!(
                text,
                "{}",
                tr!(
                    "network-info.the-addresses-cannot-be-read",
                    error = escape_markdown(error)
                )
            );
        }
        text
    }

    /// Number of lines [`Self::markdown`] shows, for the height of a window.
    pub fn line_count(&self) -> usize {
        self.adapters
            .iter()
            .map(|adapter| {
                let values: usize = adapter.lines.iter().map(|line| line.values.len()).sum();
                1 + values.max(1)
            })
            .sum::<usize>()
            .max(1)
            + usize::from(self.error.is_some())
    }

    /// Lines for the tooltip of the tray icon, one per adapter, e.g.
    /// `Ethernet: 192.168.0.10/24 (+1)`.
    pub fn tooltip_lines(&self) -> Vec<String> {
        self.adapters
            .iter()
            .map(|adapter| match adapter.first_address() {
                Some((address, 1)) => format!("{}: {address}", adapter.name),
                Some((address, count)) => {
                    format!("{}: {address} (+{})", adapter.name, count - 1)
                }
                None if adapter.connected => {
                    tr!("network-info.adapter-without-address", name = adapter.name)
                }
                None => format!(
                    "{}: {}",
                    adapter.name,
                    adapter.status.to_string().to_lowercase()
                ),
            })
            .collect()
    }
}

fn info_adapter(adapter: &NetworkAdapter, current: Option<&AdapterAddresses>) -> InfoAdapter {
    let connected = adapter.status == AdapterStatus::Connected;
    let mut summary = format!("{}, {}", adapter.kind, adapter.status);
    let mut lines = Vec::new();
    if let Some(current) = current {
        summary.push_str(if current.dhcp {
            tr!("network-info.dhcp")
        } else {
            tr!("network-info.static")
        });
        let mut add = |label, values: Vec<String>| {
            if !values.is_empty() {
                lines.push(InfoLine { label, values });
            }
        };
        add(
            "IPv4",
            current
                .ipv4
                .iter()
                .map(|(address, prefix)| format!("{address}/{prefix}"))
                .collect(),
        );
        add(
            "IPv6",
            current
                .ipv6
                .iter()
                .filter(|(address, _)| !is_link_local_v6(address))
                .map(|(address, prefix)| format!("{address}/{prefix}"))
                .collect(),
        );
        add(
            tr!("common.gateway"),
            current.gateways.iter().map(ToString::to_string).collect(),
        );
        add(
            "DNS",
            current
                .dns_servers
                .iter()
                .filter(|server| !is_placeholder_dns(server))
                .map(ToString::to_string)
                .collect(),
        );
    }
    InfoAdapter {
        id: adapter.id,
        name: adapter.name.clone(),
        summary,
        status: adapter.status,
        connected,
        lines,
    }
}

/// Masks the characters Markdown would read as formatting.
fn escape_markdown(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        if "\\`*_{}[]<>()#+-.!|~".contains(character) {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

/// Joins the lines of a tooltip and keeps it within
/// [`TOOLTIP_MAX_UNITS`]. Lines that no longer fit are replaced by "…".
pub fn tooltip_text(lines: &[String]) -> String {
    let units = |text: &str| text.encode_utf16().count();
    let mut text = String::new();
    for (index, line) in lines.iter().enumerate() {
        let separator = if text.is_empty() { "" } else { "\n" };
        let is_last = index + 1 == lines.len();
        // Room for "\n…" must stay unless this is the last line.
        let reserve = if is_last { 0 } else { 2 };
        if units(&text) + units(separator) + units(line) + reserve <= TOOLTIP_MAX_UNITS {
            text.push_str(separator);
            text.push_str(line);
        } else {
            let mut cut = String::new();
            if !text.is_empty() {
                cut.push('\n');
            }
            cut.push('…');
            if units(&text) + units(&cut) <= TOOLTIP_MAX_UNITS {
                text.push_str(&cut);
            }
            break;
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use netmorph_core::adapter::MacAddress;
    use std::net::IpAddr;

    fn adapter(index: u8, name: &str, kind: AdapterKind, status: AdapterStatus) -> NetworkAdapter {
        NetworkAdapter {
            id: format!("00000000-0000-0000-0000-0000000000{index:02x}")
                .parse()
                .unwrap(),
            name: name.to_owned(),
            description: format!("{name} adapter"),
            kind,
            status,
            mac_address: Some(MacAddress::new([0, 1, 2, 3, 4, index])),
            permanent_mac_address: None,
        }
    }

    fn addresses(adapter: &NetworkAdapter) -> AdapterAddresses {
        AdapterAddresses {
            id: Some(adapter.id),
            name: adapter.name.clone(),
            dhcp: true,
            ipv4: vec![
                ("192.168.0.10".parse().unwrap(), 24),
                ("10.0.0.5".parse().unwrap(), 8),
            ],
            ipv6: vec![
                ("fe80::1".parse().unwrap(), 64),
                ("2001:db8::10".parse().unwrap(), 64),
            ],
            gateways: vec!["192.168.0.1".parse().unwrap()],
            dns_servers: vec![
                "192.168.0.2".parse().unwrap(),
                "fec0:0:0:ffff::1".parse().unwrap(),
                "10.0.0.1".parse::<IpAddr>().unwrap(),
            ],
        }
    }

    #[test]
    fn shown_adapters_are_filtered_and_connected_come_first() {
        let lan_off = adapter(
            1,
            "Ethernet 2",
            AdapterKind::Lan,
            AdapterStatus::Disconnected,
        );
        let lan = adapter(2, "Ethernet", AdapterKind::Lan, AdapterStatus::Connected);
        let vpn_off = adapter(3, "VPN", AdapterKind::Vpn, AdapterStatus::Disconnected);
        let virtual_on = adapter(
            4,
            "vEthernet",
            AdapterKind::Virtual,
            AdapterStatus::Connected,
        );
        let hidden = adapter(5, "Hidden", AdapterKind::Lan, AdapterStatus::Connected);
        let absent = adapter(6, "USB", AdapterKind::Lan, AdapterStatus::NotPresent);
        let list = [lan_off, lan, vpn_off, virtual_on, hidden.clone(), absent];
        let info = NetworkInfo::new(&list, &BTreeSet::from([hidden.id]), Ok(&[]));
        let names: Vec<&str> = info.adapters().iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["Ethernet", "vEthernet", "Ethernet 2"]);
    }

    #[test]
    fn copy_text_lists_the_values_without_link_local_and_placeholders() {
        let lan = adapter(1, "Ethernet", AdapterKind::Lan, AdapterStatus::Connected);
        let wlan = adapter(2, "WLAN", AdapterKind::Wlan, AdapterStatus::Disabled);
        let current = [addresses(&lan)];
        let info = NetworkInfo::new(&[lan, wlan], &BTreeSet::new(), Ok(&current));
        assert_eq!(
            info.copy_text(),
            "Ethernet (LAN, Connected, DHCP)\n\
             \x20 IPv4     192.168.0.10/24\n\
             \x20          10.0.0.5/8\n\
             \x20 IPv6     2001:db8::10/64\n\
             \x20 Gateway  192.168.0.1\n\
             \x20 DNS      192.168.0.2\n\
             \x20          10.0.0.1\n\
             WLAN (WLAN, Disabled)\n\
             \x20 No address\n"
        );
    }

    #[test]
    fn markdown_has_a_block_per_adapter_and_masks_names() {
        let lan = adapter(
            1,
            "LAN_1 *main*",
            AdapterKind::Lan,
            AdapterStatus::Connected,
        );
        let wlan = adapter(2, "WLAN", AdapterKind::Wlan, AdapterStatus::Disconnected);
        let current = [addresses(&lan)];
        let info = NetworkInfo::new(&[lan, wlan], &BTreeSet::new(), Ok(&current));
        let text = info.markdown();
        assert!(
            text.starts_with(
                "**LAN\\_1 \\*main\\*** · LAN, Connected, DHCP\n\n```text\nIPv4     192.168.0.10/24\n"
            ),
            "{text}"
        );
        assert!(
            text.contains("**WLAN** · WLAN, Disconnected\n\n```text\nNo address\n```"),
            "{text}"
        );
        assert_eq!(info.line_count(), 1 + 6 + 1 + 1);
        assert_eq!(
            NetworkInfo::default().markdown(),
            "No network adapters to show.\n"
        );
    }

    #[test]
    fn static_configuration_and_read_errors_are_shown() {
        let lan = adapter(1, "Ethernet", AdapterKind::Lan, AdapterStatus::Connected);
        let mut current = addresses(&lan);
        current.dhcp = false;
        let info = NetworkInfo::new(std::slice::from_ref(&lan), &BTreeSet::new(), Ok(&[current]));
        assert_eq!(info.adapters()[0].summary, "LAN, Connected, Static");

        let info = NetworkInfo::new(&[lan], &BTreeSet::new(), Err("access denied"));
        assert_eq!(info.error(), Some("access denied"));
        assert!(!info.adapters()[0].has_address());
        assert!(
            info.copy_text()
                .ends_with("The addresses cannot be read: access denied\n")
        );
    }

    #[test]
    fn tooltip_lines_show_the_first_address_and_the_count_of_the_others() {
        let lan = adapter(1, "Ethernet", AdapterKind::Lan, AdapterStatus::Connected);
        let wifi = adapter(2, "Wi-Fi", AdapterKind::Wlan, AdapterStatus::Connected);
        let cable = adapter(
            3,
            "Ethernet 2",
            AdapterKind::Lan,
            AdapterStatus::Disconnected,
        );
        let mut single = addresses(&wifi);
        single.ipv4.truncate(1);
        let current = [addresses(&lan), single];
        let info = NetworkInfo::new(&[lan, wifi, cable], &BTreeSet::new(), Ok(&current));
        assert_eq!(
            info.tooltip_lines(),
            [
                "Ethernet: 192.168.0.10/24 (+1)",
                "Wi-Fi: 192.168.0.10/24",
                "Ethernet 2: disconnected",
            ]
        );
    }

    #[test]
    fn tooltip_is_cut_at_the_limit_of_windows() {
        let lines: Vec<String> = (0..10)
            .map(|index| format!("Ethernet {index}: 192.168.100.{index}/24"))
            .collect();
        let text = tooltip_text(&lines);
        assert!(text.encode_utf16().count() <= TOOLTIP_MAX_UNITS, "{text}");
        assert!(text.ends_with("\n…"), "{text}");
        assert!(text.starts_with("Ethernet 0: 192.168.100.0/24\n"));

        let short = ["netmorph".to_owned(), "Ethernet: 10.0.0.1/8".to_owned()];
        assert_eq!(tooltip_text(&short), "netmorph\nEthernet: 10.0.0.1/8");
    }
}
