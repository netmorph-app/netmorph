// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Everything the system tells about a network adapter, for looking it up
//! and for copying it as text: IDs, link, the IP configuration in effect
//! with the data of DHCP, the driver with its settings and the bound
//! protocols.
//!
//! The platform fills [`AdapterDetails`], [`AdapterDetails::sections`]
//! turns it into titled rows for the app and the command line, [`text`]
//! into plain text. Details in `docs/tools.md#adapter-details`.

use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::{Duration, SystemTime};

use netmorph_i18n::{decimal_separator, tr};

use crate::adapter::{AdapterStatus, NetworkAdapter};
use crate::addresses::is_placeholder_dns;
use crate::bindings::Binding;
use crate::driver::DriverProperty;
use crate::timestamp;

/// A part that is read on its own: the values, or why they could not be
/// read. One failing part does not hide the others.
pub type Part<T> = Result<T, String>;

/// A network adapter with all its details.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterDetails {
    /// The adapter as the adapter list shows it.
    pub adapter: NetworkAdapter,
    /// Further IDs of the adapter and its device.
    pub ids: InterfaceIds,
    /// Speed and MTU.
    pub link: Link,
    /// The driver.
    pub driver: DriverInfo,
    /// The IP configuration in effect; `None` if the system has no IP
    /// interface for the adapter, as for a disabled one.
    pub ip: Part<Option<IpDetails>>,
    /// The settings the driver offers, with their values.
    pub driver_settings: Part<Vec<DriverProperty>>,
    /// Protocols and services with whether they are bound to the adapter.
    pub bindings: Part<Vec<Binding>>,
}

impl AdapterDetails {
    /// The adapter without further details.
    pub fn new(adapter: NetworkAdapter) -> Self {
        Self {
            adapter,
            ids: InterfaceIds::default(),
            link: Link::default(),
            driver: DriverInfo::default(),
            ip: Ok(None),
            driver_settings: Ok(Vec::new()),
            bindings: Ok(Vec::new()),
        }
    }
}

/// IDs of an adapter besides its GUID and MAC address.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InterfaceIds {
    /// Index of the interface, as `route` and `netsh` take it.
    pub index: Option<u32>,
    /// Locally unique ID of the interface (NET_LUID).
    pub luid: Option<u64>,
    /// Name of the interface inside the system, e.g. `ethernet_32779`.
    pub interface_name: String,
    /// ID of the device, e.g. `PCI\VEN_8086&DEV_15BB…`.
    pub device_id: String,
    /// ID of the component, the hardware ID the driver was installed for.
    pub component_id: String,
}

/// Link of an adapter.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Link {
    /// Speed of sending in bits per second.
    pub transmit_speed: Option<u64>,
    /// Speed of receiving in bits per second.
    pub receive_speed: Option<u64>,
    /// Largest packet in bytes.
    pub mtu: Option<u32>,
}

/// Driver of an adapter.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DriverInfo {
    /// Name of the driver.
    pub description: String,
    /// Who provides it.
    pub provider: String,
    /// Version, e.g. `12.19.2.45`.
    pub version: String,
    /// Date, `yyyy-MM-dd`.
    pub date: String,
    /// File of the driver.
    pub file: String,
    /// Version of NDIS the driver was written for, major and minor.
    pub ndis_version: Option<(u8, u8)>,
}

/// Where an address comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressOrigin {
    /// Entered by hand.
    Manual,
    /// From a DHCP server.
    Dhcp,
    /// From the prefix a router announces.
    RouterAdvertisement,
    /// The link-local address the system gives itself.
    LinkLocal,
    /// Anything else.
    Other,
}

impl AddressOrigin {
    /// Text behind an address; none where it tells nothing.
    fn label(self) -> Option<&'static str> {
        match self {
            Self::Manual => Some(tr!("common.manual-lower")),
            Self::Dhcp => Some("DHCP"),
            Self::RouterAdvertisement => Some(tr!("adapter-details.router-advertisement")),
            Self::LinkLocal => Some(tr!("adapter-details.link-local")),
            Self::Other => None,
        }
    }
}

/// The IP configuration an adapter has right now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IpDetails {
    /// IPv4 addresses with prefix length.
    pub ipv4: Vec<(Ipv4Addr, u8)>,
    /// IPv6 addresses with prefix length and origin.
    pub ipv6: Vec<(Ipv6Addr, u8, AddressOrigin)>,
    /// Default gateways of both families.
    pub gateways: Vec<IpAddr>,
    /// DNS servers of both families in the order the system uses them.
    pub dns_servers: Vec<IpAddr>,
    /// DNS suffix of the connection.
    pub dns_suffix: String,
    /// WINS servers.
    pub wins_servers: Vec<Ipv4Addr>,
    /// Whether IPv4 is configured through DHCP.
    pub dhcp: bool,
    /// The DHCP server the IPv4 configuration comes from.
    pub dhcp_server: Option<Ipv4Addr>,
    /// When the lease of the IPv4 address was obtained.
    pub lease_obtained: Option<SystemTime>,
    /// When the lease of the IPv4 address expires.
    pub lease_expires: Option<SystemTime>,
    /// The DHCPv6 server the IPv6 configuration comes from.
    pub dhcpv6_server: Option<Ipv6Addr>,
    /// Identity association ID of the adapter as DHCPv6 client.
    pub dhcpv6_iaid: Option<u32>,
    /// DUID of the computer as DHCPv6 client.
    pub dhcpv6_duid: Vec<u8>,
}

/// A labelled row of values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetailRow {
    /// What the values are, e.g. "DNS server".
    pub label: String,
    /// The values, one per line.
    pub values: Vec<String>,
}

/// A titled group of rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetailSection {
    /// Title, e.g. "IPv4".
    pub title: &'static str,
    /// The rows; rows without value are left out.
    pub rows: Vec<DetailRow>,
    /// A sentence instead of or below the rows, e.g. why a part could not
    /// be read.
    pub note: Option<String>,
    /// Whether the labels are names the system gives, which can be long,
    /// with short values.
    pub long_labels: bool,
}

/// Collects the rows of one section.
#[derive(Debug)]
struct Rows(Vec<DetailRow>);

impl Rows {
    fn new() -> Self {
        Self(Vec::new())
    }

    /// Adds a row unless it has no values.
    fn many(&mut self, label: &str, values: Vec<String>) {
        if !values.is_empty() {
            self.0.push(DetailRow {
                label: label.to_owned(),
                values,
            });
        }
    }

    /// Adds a row unless the value is empty.
    fn one(&mut self, label: &str, value: impl Into<String>) {
        let value = value.into();
        if !value.is_empty() {
            self.many(label, vec![value]);
        }
    }

    fn section(self, title: &'static str, note: Option<String>) -> DetailSection {
        DetailSection {
            title,
            rows: self.0,
            note,
            long_labels: false,
        }
    }

    /// A section whose labels are names the system gives.
    fn named_section(self, title: &'static str, note: Option<String>) -> DetailSection {
        DetailSection {
            long_labels: true,
            ..self.section(title, note)
        }
    }
}

impl AdapterDetails {
    /// The details as titled rows. Times are shown shifted from UTC by
    /// `utc_offset_minutes`.
    pub fn sections(&self, utc_offset_minutes: i32) -> Vec<DetailSection> {
        let mut sections = vec![self.adapter_section(), self.id_section()];
        match &self.ip {
            Ok(Some(ip)) => {
                sections.push(ipv4_section(ip, utc_offset_minutes));
                sections.push(ipv6_section(ip));
            }
            Ok(None) => sections.push(
                Rows::new().section(
                    tr!("adapter-details.ip-configuration"),
                    Some(
                        if self.adapter.status == AdapterStatus::Disabled {
                            tr!("adapter-details.none-while-the-adapter-is")
                        } else {
                            tr!("adapter-details.the-system-reports-none-for")
                        }
                        .to_owned(),
                    ),
                ),
            ),
            Err(error) => sections.push(Rows::new().section(
                tr!("adapter-details.ip-configuration"),
                Some(tr!("adapter-details.cannot-be-read", error)),
            )),
        }
        sections.push(self.driver_section());
        sections.push(self.driver_settings_section());
        sections.push(self.protocol_section());
        sections
    }

    fn adapter_section(&self) -> DetailSection {
        let mut rows = Rows::new();
        rows.one(tr!("common.description"), self.adapter.description.as_str());
        rows.one(tr!("common.type"), self.adapter.kind.to_string());
        rows.one(tr!("common.status"), self.adapter.status.to_string());
        if self.adapter.status == AdapterStatus::Connected {
            rows.one(tr!("adapter-details.speed"), self.link.speed_text());
        }
        rows.one(
            "MTU",
            self.link
                .mtu
                .map(|mtu| tr!("adapter-details.bytes", mtu))
                .unwrap_or_default(),
        );
        rows.section(tr!("common.adapter"), None)
    }

    fn id_section(&self) -> DetailSection {
        let number = |value: Option<u64>| value.map(|value| value.to_string()).unwrap_or_default();
        let mut rows = Rows::new();
        rows.one("GUID", format!("{{{}}}", self.adapter.id).to_uppercase());
        rows.one(
            tr!("adapter-details.interface-index"),
            number(self.ids.index.map(u64::from)),
        );
        rows.one("LUID", number(self.ids.luid));
        rows.one(
            tr!("adapter-details.interface-name"),
            self.ids.interface_name.as_str(),
        );
        rows.one(
            tr!("common.mac-address"),
            self.adapter
                .mac_address
                .map(|address| address.to_string())
                .unwrap_or_default(),
        );
        if self.adapter.permanent_mac_address != self.adapter.mac_address {
            rows.one(
                tr!("adapter-details.permanent-mac"),
                self.adapter
                    .permanent_mac_address
                    .map(|address| address.to_string())
                    .unwrap_or_default(),
            );
        }
        rows.one(
            tr!("adapter-details.device-id"),
            self.ids.device_id.as_str(),
        );
        rows.one(
            tr!("adapter-details.component-id"),
            self.ids.component_id.as_str(),
        );
        rows.section("IDs", None)
    }

    fn driver_section(&self) -> DetailSection {
        let driver = &self.driver;
        let mut rows = Rows::new();
        rows.one(tr!("common.name"), driver.description.as_str());
        rows.one(tr!("adapter-details.provider"), driver.provider.as_str());
        rows.one(tr!("adapter-details.version"), driver.version.as_str());
        rows.one(tr!("adapter-details.date"), driver.date.as_str());
        rows.one(tr!("adapter-details.file"), driver.file.as_str());
        rows.one(
            tr!("adapter-details.ndis-version"),
            driver
                .ndis_version
                .map(|(major, minor)| format!("{major}.{minor}"))
                .unwrap_or_default(),
        );
        let note = rows
            .0
            .is_empty()
            .then(|| tr!("adapter-details.the-system-reports-no-driver").to_owned());
        rows.section(tr!("adapter-details.driver"), note)
    }

    fn driver_settings_section(&self) -> DetailSection {
        let mut rows = Rows::new();
        let note = match &self.driver_settings {
            Ok(settings) => {
                let mut settings: Vec<&DriverProperty> = settings.iter().collect();
                settings.sort_by_cached_key(|setting| setting.name.to_lowercase());
                for setting in settings {
                    let value = setting
                        .current()
                        .map(|value| setting.show(value))
                        .filter(|value| !value.is_empty())
                        .unwrap_or_else(|| "-".to_owned());
                    rows.one(&setting.name, value);
                }
                rows.0
                    .is_empty()
                    .then(|| tr!("adapter-details.the-driver-offers-none").to_owned())
            }
            Err(error) => Some(tr!("adapter-details.cannot-be-read", error)),
        };
        rows.named_section(tr!("adapter-details.driver-settings"), note)
    }

    fn protocol_section(&self) -> DetailSection {
        let mut rows = Rows::new();
        let note = match &self.bindings {
            Ok(bindings) => {
                let mut bindings: Vec<&Binding> = bindings.iter().collect();
                bindings.sort_by_cached_key(|binding| binding.name.to_lowercase());
                for binding in bindings {
                    let state = if binding.enabled {
                        tr!("common.on")
                    } else {
                        tr!("common.off")
                    };
                    rows.one(&binding.name, format!("{state} ({})", binding.component));
                }
                rows.0
                    .is_empty()
                    .then(|| tr!("adapter-details.none").to_owned())
            }
            Err(error) => Some(tr!("adapter-details.cannot-be-read", error)),
        };
        rows.named_section(tr!("adapter-details.protocols"), note)
    }
}

impl Link {
    /// The speed as text, e.g. `1 Gbit/s`; both directions if they differ.
    /// Empty without a speed.
    pub fn speed_text(&self) -> String {
        let known = |speed: Option<u64>| speed.filter(|speed| *speed > 0 && *speed < u64::MAX);
        match (known(self.receive_speed), known(self.transmit_speed)) {
            (Some(receive), Some(transmit)) if receive != transmit => {
                tr!(
                    "adapter-details.receive-and-transmit",
                    receive = speed_text(receive),
                    transmit = speed_text(transmit)
                )
            }
            (Some(speed), _) | (None, Some(speed)) => speed_text(speed),
            (None, None) => String::new(),
        }
    }
}

/// Bits per second with a unit, at most one decimal: `2.5 Gbit/s`.
fn speed_text(bits_per_second: u64) -> String {
    let (divisor, unit) = match bits_per_second {
        1_000_000_000.. => (1_000_000_000, "Gbit/s"),
        1_000_000.. => (1_000_000, "Mbit/s"),
        1_000.. => (1_000, "kbit/s"),
        _ => return format!("{bits_per_second} bit/s"),
    };
    let tenths = (bits_per_second + divisor / 20) / (divisor / 10);
    if tenths.is_multiple_of(10) {
        format!("{} {unit}", tenths / 10)
    } else {
        let separator = decimal_separator();
        format!("{}{separator}{} {unit}", tenths / 10, tenths % 10)
    }
}

fn ipv4_section(ip: &IpDetails, utc_offset_minutes: i32) -> DetailSection {
    let mut rows = Rows::new();
    rows.many(
        tr!("common.address"),
        ip.ipv4
            .iter()
            .map(|(address, prefix)| format!("{address}/{prefix}"))
            .collect(),
    );
    rows.many(tr!("common.gateway"), family(&ip.gateways, false));
    rows.many(tr!("common.dns-server"), family(&ip.dns_servers, false));
    rows.one(tr!("common.dns-suffix"), ip.dns_suffix.as_str());
    rows.many(
        tr!("common.wins-server"),
        ip.wins_servers.iter().map(Ipv4Addr::to_string).collect(),
    );
    rows.one(
        "DHCP",
        if ip.dhcp {
            tr!("common.on")
        } else {
            tr!("common.off")
        },
    );
    if ip.dhcp {
        rows.one(
            tr!("adapter-details.dhcp-server"),
            ip.dhcp_server
                .map(|server| server.to_string())
                .unwrap_or_default(),
        );
        let time = |time: Option<SystemTime>| {
            time.and_then(|time| local_time(time, utc_offset_minutes))
                .unwrap_or_default()
        };
        rows.one(
            tr!("adapter-details.lease-obtained"),
            time(ip.lease_obtained),
        );
        rows.one(tr!("adapter-details.lease-expires"), time(ip.lease_expires));
    }
    rows.section("IPv4", None)
}

fn ipv6_section(ip: &IpDetails) -> DetailSection {
    let mut rows = Rows::new();
    rows.many(
        tr!("common.address"),
        ip.ipv6
            .iter()
            .map(|(address, prefix, origin)| match origin.label() {
                Some(origin) => format!("{address}/{prefix} ({origin})"),
                None => format!("{address}/{prefix}"),
            })
            .collect(),
    );
    rows.many(tr!("common.gateway"), family(&ip.gateways, true));
    rows.many(tr!("common.dns-server"), family(&ip.dns_servers, true));
    rows.one(
        tr!("adapter-details.dhcpv6-server"),
        ip.dhcpv6_server
            .map(|server| server.to_string())
            .unwrap_or_default(),
    );
    rows.one(
        "DHCPv6 IAID",
        ip.dhcpv6_iaid
            .map(|iaid| iaid.to_string())
            .unwrap_or_default(),
    );
    rows.one(
        "DHCPv6 DUID",
        ip.dhcpv6_duid
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect::<Vec<_>>()
            .join("-"),
    );
    let note = ip
        .ipv6
        .is_empty()
        .then(|| tr!("adapter-details.no-address").to_owned());
    rows.section("IPv6", note)
}

/// The addresses of one family as text, without the placeholders Windows
/// reports for interfaces without IPv6 DNS servers.
fn family(addresses: &[IpAddr], v6: bool) -> Vec<String> {
    addresses
        .iter()
        .filter(|address| address.is_ipv6() == v6 && !is_placeholder_dns(address))
        .map(IpAddr::to_string)
        .collect()
}

/// A time as `yyyy-MM-dd HH:mm:ss`, shifted from UTC by
/// `utc_offset_minutes`.
fn local_time(time: SystemTime, utc_offset_minutes: i32) -> Option<String> {
    let shift = Duration::from_secs(u64::from(utc_offset_minutes.unsigned_abs()) * 60);
    let local = if utc_offset_minutes >= 0 {
        time.checked_add(shift)?
    } else {
        time.checked_sub(shift)?
    };
    let text = timestamp::format_millis(local);
    Some(format!("{} {}", &text[..10], &text[11..19]))
}

/// Space between the longest label and the values in [`text`].
const LABEL_GAP: usize = 2;

/// The details of the adapters as plain text, as "Copy" puts it on the
/// clipboard and `netmorph adapters --details` prints it: per adapter its
/// name, below it the sections with their rows, the values of a section
/// below each other, a blank line between adapters.
pub fn text<'a>(
    details: impl IntoIterator<Item = &'a AdapterDetails>,
    utc_offset_minutes: i32,
) -> String {
    let mut text = String::new();
    for adapter in details {
        if !text.is_empty() {
            text.push('\n');
        }
        let _ = writeln!(text, "{}", adapter.adapter.name);
        for section in &adapter.sections(utc_offset_minutes) {
            let width = section
                .rows
                .iter()
                .map(|row| row.label.chars().count())
                .max()
                .unwrap_or(0)
                + LABEL_GAP;
            let _ = writeln!(text, "  {}", section.title);
            for row in &section.rows {
                for (index, value) in row.values.iter().enumerate() {
                    let label = if index == 0 { row.label.as_str() } else { "" };
                    let _ = writeln!(text, "    {label:<width$}{value}");
                }
            }
            if let Some(note) = &section.note {
                let _ = writeln!(text, "    {note}");
            }
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::{AdapterKind, MacAddress};
    use crate::driver::{Choice, ValueRange};
    use std::time::UNIX_EPOCH;

    fn adapter() -> NetworkAdapter {
        NetworkAdapter {
            id: "2b3c4d5e-0000-4000-8000-000000000001".parse().unwrap(),
            name: "Ethernet".to_owned(),
            description: "Example Gigabit Adapter".to_owned(),
            kind: AdapterKind::Lan,
            status: AdapterStatus::Connected,
            mac_address: Some(MacAddress::new([0x02, 0x11, 0x22, 0x33, 0x44, 0x55])),
            permanent_mac_address: Some(MacAddress::new([0x00, 0x11, 0x22, 0x33, 0x44, 0x55])),
        }
    }

    fn full() -> AdapterDetails {
        AdapterDetails {
            ids: InterfaceIds {
                index: Some(12),
                luid: Some(1_689_399_800_627_200),
                interface_name: "ethernet_32779".to_owned(),
                device_id: "PCI\\VEN_8086&DEV_15BB".to_owned(),
                component_id: "pci\\ven_8086&dev_15bb".to_owned(),
            },
            link: Link {
                transmit_speed: Some(1_000_000_000),
                receive_speed: Some(1_000_000_000),
                mtu: Some(1500),
            },
            driver: DriverInfo {
                description: "Example Gigabit Adapter".to_owned(),
                provider: "Example Corp.".to_owned(),
                version: "12.19.2.45".to_owned(),
                date: "2026-06-29".to_owned(),
                file: "\\SystemRoot\\System32\\drivers\\example.sys".to_owned(),
                ndis_version: Some((6, 85)),
            },
            ip: Ok(Some(IpDetails {
                ipv4: vec![
                    ("192.168.0.10".parse().unwrap(), 24),
                    ("192.168.1.10".parse().unwrap(), 24),
                ],
                ipv6: vec![
                    (
                        "2001:db8::10".parse().unwrap(),
                        64,
                        AddressOrigin::RouterAdvertisement,
                    ),
                    ("fe80::1".parse().unwrap(), 64, AddressOrigin::LinkLocal),
                ],
                gateways: vec!["192.168.0.1".parse().unwrap(), "fe80::ff".parse().unwrap()],
                dns_servers: vec![
                    "192.168.0.1".parse().unwrap(),
                    "fec0:0:0:ffff::1".parse().unwrap(),
                    "2001:db8::53".parse().unwrap(),
                ],
                dns_suffix: "example.test".to_owned(),
                wins_servers: Vec::new(),
                dhcp: true,
                dhcp_server: Some("192.168.0.1".parse().unwrap()),
                lease_obtained: Some(UNIX_EPOCH + Duration::from_secs(1_796_889_600)),
                lease_expires: Some(UNIX_EPOCH + Duration::from_secs(1_796_976_000)),
                dhcpv6_server: None,
                dhcpv6_iaid: Some(101_191_715),
                dhcpv6_duid: vec![0x00, 0x01, 0xAB],
            })),
            driver_settings: Ok(vec![
                DriverProperty {
                    keyword: "*SpeedDuplex".to_owned(),
                    name: "Speed & Duplex".to_owned(),
                    value: Some("0".to_owned()),
                    default: Some("0".to_owned()),
                    range: ValueRange::Choice(vec![Choice {
                        value: "0".to_owned(),
                        name: "Auto Negotiation".to_owned(),
                    }]),
                },
                DriverProperty {
                    keyword: "*JumboPacket".to_owned(),
                    name: "Jumbo Packet".to_owned(),
                    value: None,
                    default: Some("1514".to_owned()),
                    range: ValueRange::Text,
                },
            ]),
            bindings: Ok(vec![
                Binding {
                    component: "ms_tcpip".to_owned(),
                    name: "Internet Protocol Version 4 (TCP/IPv4)".to_owned(),
                    enabled: true,
                },
                Binding {
                    component: "ms_tcpip6".to_owned(),
                    name: "Internet Protocol Version 6 (TCP/IPv6)".to_owned(),
                    enabled: false,
                },
            ]),
            ..AdapterDetails::new(adapter())
        }
    }

    fn row<'a>(sections: &'a [DetailSection], title: &str, label: &str) -> Option<&'a [String]> {
        sections
            .iter()
            .find(|section| section.title == title)?
            .rows
            .iter()
            .find(|row| row.label == label)
            .map(|row| row.values.as_slice())
    }

    fn one(sections: &[DetailSection], title: &str, label: &str) -> String {
        let values = row(sections, title, label).unwrap_or_else(|| panic!("{title}/{label}"));
        assert_eq!(values.len(), 1, "{title}/{label}");
        values[0].clone()
    }

    #[test]
    fn sections_come_in_a_fixed_order() {
        let titles: Vec<_> = full()
            .sections(0)
            .iter()
            .map(|section| section.title)
            .collect();
        assert_eq!(
            titles,
            [
                "Adapter",
                "IDs",
                "IPv4",
                "IPv6",
                "Driver",
                "Driver settings",
                "Protocols"
            ]
        );
    }

    #[test]
    fn adapter_and_ids_are_shown() {
        let sections = full().sections(0);
        assert_eq!(one(&sections, "Adapter", "Type"), "LAN");
        assert_eq!(one(&sections, "Adapter", "Speed"), "1 Gbit/s");
        assert_eq!(one(&sections, "Adapter", "MTU"), "1500 bytes");
        assert_eq!(
            one(&sections, "IDs", "GUID"),
            "{2B3C4D5E-0000-4000-8000-000000000001}"
        );
        assert_eq!(one(&sections, "IDs", "Interface index"), "12");
        assert_eq!(one(&sections, "IDs", "LUID"), "1689399800627200");
        assert_eq!(one(&sections, "IDs", "MAC address"), "02-11-22-33-44-55");
        assert_eq!(one(&sections, "IDs", "Permanent MAC"), "00-11-22-33-44-55");
        assert_eq!(one(&sections, "IDs", "Device ID"), "PCI\\VEN_8086&DEV_15BB");
    }

    #[test]
    fn permanent_mac_is_left_out_when_it_is_the_current_one() {
        let mut details = full();
        details.adapter.permanent_mac_address = details.adapter.mac_address;
        assert_eq!(row(&details.sections(0), "IDs", "Permanent MAC"), None);
    }

    #[test]
    fn speed_is_shown_only_while_connected() {
        let mut details = full();
        details.adapter.status = AdapterStatus::Disconnected;
        assert_eq!(row(&details.sections(0), "Adapter", "Speed"), None);
    }

    #[test]
    fn ipv4_shows_addresses_and_the_lease_in_local_time() {
        let sections = full().sections(60);
        assert_eq!(
            row(&sections, "IPv4", "Address").unwrap(),
            ["192.168.0.10/24", "192.168.1.10/24"]
        );
        assert_eq!(one(&sections, "IPv4", "Gateway"), "192.168.0.1");
        assert_eq!(one(&sections, "IPv4", "DNS server"), "192.168.0.1");
        assert_eq!(one(&sections, "IPv4", "DNS suffix"), "example.test");
        assert_eq!(row(&sections, "IPv4", "WINS server"), None);
        assert_eq!(one(&sections, "IPv4", "DHCP"), "On");
        assert_eq!(one(&sections, "IPv4", "DHCP server"), "192.168.0.1");
        assert_eq!(
            one(&sections, "IPv4", "Lease obtained"),
            "2026-12-10 09:00:00"
        );
        assert_eq!(
            one(&sections, "IPv4", "Lease expires"),
            "2026-12-11 09:00:00"
        );
    }

    #[test]
    fn static_ipv4_shows_no_lease() {
        let mut details = full();
        if let Ok(Some(ip)) = &mut details.ip {
            ip.dhcp = false;
        }
        let sections = details.sections(0);
        assert_eq!(one(&sections, "IPv4", "DHCP"), "Off");
        assert_eq!(row(&sections, "IPv4", "DHCP server"), None);
        assert_eq!(row(&sections, "IPv4", "Lease obtained"), None);
    }

    #[test]
    fn ipv6_shows_origins_and_leaves_out_placeholder_dns() {
        let sections = full().sections(0);
        assert_eq!(
            row(&sections, "IPv6", "Address").unwrap(),
            [
                "2001:db8::10/64 (router advertisement)",
                "fe80::1/64 (link-local)"
            ]
        );
        assert_eq!(one(&sections, "IPv6", "Gateway"), "fe80::ff");
        assert_eq!(one(&sections, "IPv6", "DNS server"), "2001:db8::53");
        assert_eq!(row(&sections, "IPv6", "DHCPv6 server"), None);
        assert_eq!(one(&sections, "IPv6", "DHCPv6 IAID"), "101191715");
        assert_eq!(one(&sections, "IPv6", "DHCPv6 DUID"), "00-01-AB");
    }

    #[test]
    fn missing_ip_configuration_is_explained() {
        let mut details = full();
        details.ip = Ok(None);
        details.adapter.status = AdapterStatus::Disabled;
        let sections = details.sections(0);
        let section = sections
            .iter()
            .find(|section| section.title == "IP configuration")
            .unwrap();
        assert!(section.rows.is_empty());
        assert_eq!(
            section.note.as_deref(),
            Some("None while the adapter is disabled.")
        );
        assert!(!sections.iter().any(|section| section.title == "IPv4"));

        details.ip = Err("access denied".to_owned());
        let sections = details.sections(0);
        assert_eq!(
            sections[2].note.as_deref(),
            Some("Cannot be read: access denied")
        );
    }

    #[test]
    fn driver_settings_and_protocols_are_listed() {
        let sections = full().sections(0);
        assert_eq!(one(&sections, "Driver", "Version"), "12.19.2.45");
        assert_eq!(one(&sections, "Driver", "NDIS version"), "6.85");
        let settings = &sections[5];
        assert!(settings.long_labels && sections[6].long_labels);
        assert!(!sections[4].long_labels);
        // Sorted by name, a choice by its name, a missing value by the
        // default.
        assert_eq!(settings.rows[0].label, "Jumbo Packet");
        assert_eq!(settings.rows[0].values, ["1514"]);
        assert_eq!(settings.rows[1].values, ["Auto Negotiation"]);
        assert_eq!(
            one(
                &sections,
                "Protocols",
                "Internet Protocol Version 6 (TCP/IPv6)"
            ),
            "Off (ms_tcpip6)"
        );
    }

    #[test]
    fn parts_that_failed_or_are_empty_carry_a_note() {
        let mut details = AdapterDetails::new(adapter());
        details.bindings = Err("not found".to_owned());
        let sections = details.sections(0);
        let note = |title: &str| {
            sections
                .iter()
                .find(|section| section.title == title)
                .and_then(|section| section.note.clone())
        };
        assert_eq!(
            note("Driver").as_deref(),
            Some("The system reports no driver.")
        );
        assert_eq!(
            note("Driver settings").as_deref(),
            Some("The driver offers none.")
        );
        assert_eq!(
            note("Protocols").as_deref(),
            Some("Cannot be read: not found")
        );
    }

    #[test]
    fn speeds_are_rounded_to_one_decimal() {
        assert_eq!(speed_text(1_000_000_000), "1 Gbit/s");
        assert_eq!(speed_text(2_500_000_000), "2.5 Gbit/s");
        assert_eq!(speed_text(866_700_000), "866.7 Mbit/s");
        assert_eq!(speed_text(100_000_000), "100 Mbit/s");
        assert_eq!(speed_text(54_000_000), "54 Mbit/s");
        assert_eq!(speed_text(9_600), "9.6 kbit/s");
        assert_eq!(speed_text(300), "300 bit/s");
        let link = |receive, transmit| Link {
            receive_speed: receive,
            transmit_speed: transmit,
            mtu: None,
        };
        assert_eq!(
            link(Some(866_700_000), Some(433_300_000)).speed_text(),
            "866.7 Mbit/s down, 433.3 Mbit/s up"
        );
        assert_eq!(link(None, Some(10_000_000)).speed_text(), "10 Mbit/s");
        assert_eq!(link(Some(0), Some(u64::MAX)).speed_text(), "");
    }

    #[test]
    fn text_aligns_the_values_of_a_section() {
        let mut second = AdapterDetails::new(NetworkAdapter {
            name: "WLAN".to_owned(),
            status: AdapterStatus::Disabled,
            ..adapter()
        });
        second.adapter.permanent_mac_address = second.adapter.mac_address;
        let text = text([&full(), &second], 0);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "Ethernet");
        assert_eq!(lines[1], "  Adapter");
        assert_eq!(lines[2], "    Description  Example Gigabit Adapter");
        let address = lines
            .iter()
            .position(|line| line.trim_start().starts_with("Address"))
            .unwrap();
        assert_eq!(lines[address], "    Address         192.168.0.10/24");
        assert_eq!(lines[address + 1], "                    192.168.1.10/24");
        // A blank line, then the second adapter.
        let second = lines.iter().position(|line| *line == "WLAN").unwrap();
        assert_eq!(lines[second - 1], "");
        assert_eq!(
            lines[second + 2],
            "    Description  Example Gigabit Adapter"
        );
        assert!(text.contains("  IP configuration\n    None while the adapter is disabled.\n"));
        assert!(text.ends_with("  Protocols\n    None.\n"));
    }
}
