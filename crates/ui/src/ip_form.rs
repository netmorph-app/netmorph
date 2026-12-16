// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The setting `ipv4` or `ipv6` as text fields, for the cards "Addresses"
//! and "DNS servers" of its family.
//!
//! The form keeps what the user typed, also text that is no valid value yet,
//! and the static entries while a part is automatic, so that they are back
//! when the user switches to static again. Only the entries of the static
//! parts become the setting ([`IpForm::to_ipv4`], [`IpForm::to_ipv6`]);
//! rows left completely empty are ignored.

use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::str::FromStr;

use netmorph_core::ipv4::{self, Ipv4Setting, MAX_GATEWAY_METRIC, MAX_WINS_SERVERS};
use netmorph_core::ipv6::{self, Ipv6Setting, MAX_PREFIX_LENGTH};
use netmorph_core::setting::{SettingIssue, SettingKind};
use netmorph_i18n::tr;

/// Key of a row, stable while other rows are added and removed.
pub type RowKey = u64;

/// The address family of a form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IpFamily {
    /// The setting `ipv4`.
    V4,
    /// The setting `ipv6`.
    V6,
}

impl IpFamily {
    /// Both families in the order the editor shows them.
    pub const ALL: [Self; 2] = [Self::V4, Self::V6];
}

impl fmt::Display for IpFamily {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::V4 => "IPv4",
            Self::V6 => "IPv6",
        })
    }
}

/// One text field of the form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    /// Address of an address row.
    Address(RowKey),
    /// Prefix length, for IPv4 also a subnet mask, of an address row.
    Prefix(RowKey),
    /// Address of a gateway row.
    Gateway(RowKey),
    /// Metric of a gateway row.
    Metric(RowKey),
    /// A DNS server.
    DnsServer(RowKey),
    /// A WINS server, only IPv4.
    WinsServer(RowKey),
}

/// A list of rows of the form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RowList {
    /// Static addresses.
    Addresses,
    /// Default gateways.
    Gateways,
    /// Static DNS servers.
    DnsServers,
    /// WINS servers, only IPv4.
    WinsServers,
}

/// A static address with its prefix length or subnet mask, as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressRow {
    /// Key of the row.
    pub key: RowKey,
    /// The address.
    pub address: String,
    /// Prefix length (`24`), for IPv4 also a subnet mask (`255.255.255.0`).
    pub prefix: String,
}

/// A gateway with its metric, as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayRow {
    /// Key of the row.
    pub key: RowKey,
    /// The address.
    pub address: String,
    /// The metric, empty for automatic.
    pub metric: String,
}

/// A DNS or WINS server, as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerRow {
    /// Key of the row.
    pub key: RowKey,
    /// The address.
    pub address: String,
}

/// A field whose text is no valid value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldError {
    /// The field.
    pub field: Field,
    /// Name of the field for messages, e.g. `Address 2` or
    /// `IPv6 address 2`.
    pub label: String,
    /// What is wrong, e.g. `Not a valid IPv4 address`.
    pub message: String,
}

/// The parts of a setting the form shows, in one shape for both families.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Content<A> {
    static_addresses: bool,
    addresses: Vec<(A, u8)>,
    gateways: Vec<(A, Option<u16>)>,
    static_dns: bool,
    dns_servers: Vec<A>,
    wins_servers: Vec<A>,
}

impl Content<Ipv4Addr> {
    fn of_ipv4(setting: &Ipv4Setting) -> Self {
        Self {
            static_addresses: setting.address_mode == ipv4::Mode::Static,
            addresses: setting
                .addresses
                .iter()
                .map(|entry| (entry.address, entry.prefix_length))
                .collect(),
            gateways: setting
                .gateways
                .iter()
                .map(|gateway| (gateway.address, gateway.metric))
                .collect(),
            static_dns: setting.dns_mode == ipv4::Mode::Static,
            dns_servers: setting.dns_servers.clone(),
            wins_servers: setting.wins_servers.clone(),
        }
    }

    fn into_ipv4(self) -> Ipv4Setting {
        let mode = |static_part| {
            if static_part {
                ipv4::Mode::Static
            } else {
                ipv4::Mode::Dhcp
            }
        };
        Ipv4Setting {
            address_mode: mode(self.static_addresses),
            addresses: self
                .addresses
                .into_iter()
                .map(|(address, prefix)| ipv4::AddressEntry::new(address, prefix))
                .collect(),
            gateways: self
                .gateways
                .into_iter()
                .map(|(address, metric)| ipv4::Gateway { address, metric })
                .collect(),
            dns_mode: mode(self.static_dns),
            dns_servers: self.dns_servers,
            wins_servers: self.wins_servers,
        }
    }
}

impl Content<Ipv6Addr> {
    fn of_ipv6(setting: &Ipv6Setting) -> Self {
        Self {
            static_addresses: setting.address_mode == ipv6::Mode::Static,
            addresses: setting
                .addresses
                .iter()
                .map(|entry| (entry.address, entry.prefix_length))
                .collect(),
            gateways: setting
                .gateways
                .iter()
                .map(|gateway| (gateway.address, gateway.metric))
                .collect(),
            static_dns: setting.dns_mode == ipv6::Mode::Static,
            dns_servers: setting.dns_servers.clone(),
            wins_servers: Vec::new(),
        }
    }

    fn into_ipv6(self) -> Ipv6Setting {
        let mode = |static_part| {
            if static_part {
                ipv6::Mode::Static
            } else {
                ipv6::Mode::Automatic
            }
        };
        Ipv6Setting {
            address_mode: mode(self.static_addresses),
            addresses: self
                .addresses
                .into_iter()
                .map(|(address, prefix)| ipv6::AddressEntry::new(address, prefix))
                .collect(),
            gateways: self
                .gateways
                .into_iter()
                .map(|(address, metric)| ipv6::Gateway { address, metric })
                .collect(),
            dns_mode: mode(self.static_dns),
            dns_servers: self.dns_servers,
        }
    }
}

/// The cards "Addresses" and "DNS servers" of one family: the content of one
/// setting `ipv4` or `ipv6`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IpForm {
    family: IpFamily,
    apply: bool,
    static_addresses: bool,
    addresses: Vec<AddressRow>,
    gateways: Vec<GatewayRow>,
    static_dns: bool,
    dns_servers: Vec<ServerRow>,
    wins_servers: Vec<ServerRow>,
    next_key: RowKey,
}

impl IpForm {
    /// An empty form of the family: automatic, not applied.
    pub fn new(family: IpFamily) -> Self {
        Self {
            family,
            apply: false,
            static_addresses: false,
            addresses: Vec::new(),
            gateways: Vec::new(),
            static_dns: false,
            dns_servers: Vec::new(),
            wins_servers: Vec::new(),
            next_key: 0,
        }
    }

    /// The form for the content of a setting `ipv4` and its `apply` flag.
    pub fn ipv4(setting: &Ipv4Setting, apply: bool) -> Self {
        let mut form = Self::new(IpFamily::V4);
        form.apply = apply;
        form.fill(Content::of_ipv4(setting));
        form
    }

    /// The form for the content of a setting `ipv6` and its `apply` flag.
    pub fn ipv6(setting: &Ipv6Setting, apply: bool) -> Self {
        let mut form = Self::new(IpFamily::V6);
        form.apply = apply;
        form.fill(Content::of_ipv6(setting));
        form
    }

    /// The family of the form.
    pub fn family(&self) -> IpFamily {
        self.family
    }

    /// Replaces the content with that of a setting of the family and keeps
    /// the `apply` flag. Static entries kept while a part is automatic are
    /// replaced too. Returns false, changing nothing, for a setting of
    /// another kind.
    pub fn set_content(&mut self, kind: &SettingKind) -> bool {
        match (self.family, kind) {
            (IpFamily::V4, SettingKind::Ipv4(setting)) => self.fill(Content::of_ipv4(setting)),
            (IpFamily::V6, SettingKind::Ipv6(setting)) => self.fill(Content::of_ipv6(setting)),
            _ => return false,
        }
        true
    }

    fn fill<A: ToString>(&mut self, content: Content<A>) {
        self.static_addresses = content.static_addresses;
        self.static_dns = content.static_dns;
        self.addresses = Vec::new();
        for (address, prefix) in content.addresses {
            let key = self.key();
            self.addresses.push(AddressRow {
                key,
                address: address.to_string(),
                prefix: prefix.to_string(),
            });
        }
        self.gateways = Vec::new();
        for (address, metric) in content.gateways {
            let key = self.key();
            self.gateways.push(GatewayRow {
                key,
                address: address.to_string(),
                metric: metric.map(|metric| metric.to_string()).unwrap_or_default(),
            });
        }
        self.dns_servers = content
            .dns_servers
            .iter()
            .map(|server| ServerRow {
                key: self.key(),
                address: server.to_string(),
            })
            .collect();
        self.wins_servers = content
            .wins_servers
            .iter()
            .map(|server| ServerRow {
                key: self.key(),
                address: server.to_string(),
            })
            .collect();
    }

    fn key(&mut self) -> RowKey {
        self.next_key += 1;
        self.next_key
    }

    /// Whether an activation applies the setting.
    pub fn apply(&self) -> bool {
        self.apply
    }

    /// Turns the setting on or off for activations. The content stays.
    pub fn set_apply(&mut self, apply: bool) {
        self.apply = apply;
    }

    /// Whether the addresses are static rather than from DHCP (IPv4) or
    /// automatic (IPv6).
    pub fn static_addresses(&self) -> bool {
        self.static_addresses
    }

    /// Switches between static and automatic addresses. Switching to static
    /// without rows adds an empty one to type into.
    pub fn set_static_addresses(&mut self, static_addresses: bool) {
        self.static_addresses = static_addresses;
        if static_addresses && self.addresses.is_empty() {
            self.add_row(RowList::Addresses);
        }
    }

    /// Whether the DNS servers are static rather than automatic.
    pub fn static_dns(&self) -> bool {
        self.static_dns
    }

    /// Switches between automatic and static DNS servers. Switching to
    /// static without rows adds an empty one to type into.
    pub fn set_static_dns(&mut self, static_dns: bool) {
        self.static_dns = static_dns;
        if static_dns && self.dns_servers.is_empty() {
            self.add_row(RowList::DnsServers);
        }
    }

    /// The address rows.
    pub fn addresses(&self) -> &[AddressRow] {
        &self.addresses
    }

    /// The gateway rows.
    pub fn gateways(&self) -> &[GatewayRow] {
        &self.gateways
    }

    /// The DNS server rows.
    pub fn dns_servers(&self) -> &[ServerRow] {
        &self.dns_servers
    }

    /// The WINS server rows, always empty for IPv6.
    pub fn wins_servers(&self) -> &[ServerRow] {
        &self.wins_servers
    }

    /// Whether the family has WINS servers.
    pub fn has_wins(&self) -> bool {
        self.family == IpFamily::V4
    }

    /// Whether another row can be added to the list. WINS takes at most
    /// [`MAX_WINS_SERVERS`], IPv6 none.
    pub fn can_add(&self, list: RowList) -> bool {
        list != RowList::WinsServers
            || (self.has_wins() && self.wins_servers.len() < MAX_WINS_SERVERS)
    }

    /// Adds an empty row at the end of the list and returns its key, `None`
    /// if the list is full.
    pub fn add_row(&mut self, list: RowList) -> Option<RowKey> {
        if !self.can_add(list) {
            return None;
        }
        let key = self.key();
        match list {
            RowList::Addresses => self.addresses.push(AddressRow {
                key,
                address: String::new(),
                prefix: String::new(),
            }),
            RowList::Gateways => self.gateways.push(GatewayRow {
                key,
                address: String::new(),
                metric: String::new(),
            }),
            RowList::DnsServers => self.dns_servers.push(ServerRow {
                key,
                address: String::new(),
            }),
            RowList::WinsServers => self.wins_servers.push(ServerRow {
                key,
                address: String::new(),
            }),
        }
        Some(key)
    }

    /// Removes the row with the key from the list.
    pub fn remove_row(&mut self, list: RowList, key: RowKey) {
        match list {
            RowList::Addresses => self.addresses.retain(|row| row.key != key),
            RowList::Gateways => self.gateways.retain(|row| row.key != key),
            RowList::DnsServers => self.dns_servers.retain(|row| row.key != key),
            RowList::WinsServers => self.wins_servers.retain(|row| row.key != key),
        }
    }

    /// Text of a field, `None` if the row does not exist.
    pub fn value(&self, field: Field) -> Option<&str> {
        let text = match field {
            Field::Address(key) => &self.address_row(key)?.address,
            Field::Prefix(key) => &self.address_row(key)?.prefix,
            Field::Gateway(key) => &self.gateway_row(key)?.address,
            Field::Metric(key) => &self.gateway_row(key)?.metric,
            Field::DnsServer(key) => &server_row(&self.dns_servers, key)?.address,
            Field::WinsServer(key) => &server_row(&self.wins_servers, key)?.address,
        };
        Some(text)
    }

    /// Sets the text of a field. Returns whether the field exists.
    pub fn set_value(&mut self, field: Field, text: &str) -> bool {
        let target = match field {
            Field::Address(key) => self
                .addresses
                .iter_mut()
                .find(|row| row.key == key)
                .map(|row| &mut row.address),
            Field::Prefix(key) => self
                .addresses
                .iter_mut()
                .find(|row| row.key == key)
                .map(|row| &mut row.prefix),
            Field::Gateway(key) => self
                .gateways
                .iter_mut()
                .find(|row| row.key == key)
                .map(|row| &mut row.address),
            Field::Metric(key) => self
                .gateways
                .iter_mut()
                .find(|row| row.key == key)
                .map(|row| &mut row.metric),
            Field::DnsServer(key) => self
                .dns_servers
                .iter_mut()
                .find(|row| row.key == key)
                .map(|row| &mut row.address),
            Field::WinsServer(key) => self
                .wins_servers
                .iter_mut()
                .find(|row| row.key == key)
                .map(|row| &mut row.address),
        };
        match target {
            Some(target) => {
                text.clone_into(target);
                true
            }
            None => false,
        }
    }

    fn address_row(&self, key: RowKey) -> Option<&AddressRow> {
        self.addresses.iter().find(|row| row.key == key)
    }

    fn gateway_row(&self, key: RowKey) -> Option<&GatewayRow> {
        self.gateways.iter().find(|row| row.key == key)
    }

    /// The fields with invalid text, in the order of the form. Fields of an
    /// automatic part are not checked, because they are not saved.
    pub fn errors(&self) -> Vec<FieldError> {
        match self.to_kind() {
            Ok(_) => Vec::new(),
            Err(errors) => errors,
        }
    }

    /// The error of one field, if it has one.
    pub fn error(&self, field: Field) -> Option<FieldError> {
        self.errors().into_iter().find(|error| error.field == field)
    }

    /// The setting `ipv4` the form describes, or the fields with invalid
    /// text. For an IPv6 form every address is invalid.
    pub fn to_ipv4(&self) -> Result<Ipv4Setting, Vec<FieldError>> {
        self.parse::<Ipv4Addr>(parse_prefix).map(Content::into_ipv4)
    }

    /// The setting `ipv6` the form describes, or the fields with invalid
    /// text. For an IPv4 form every address is invalid.
    pub fn to_ipv6(&self) -> Result<Ipv6Setting, Vec<FieldError>> {
        self.parse::<Ipv6Addr>(parse_ipv6_prefix)
            .map(Content::into_ipv6)
    }

    /// The setting of the family the form describes, or the fields with
    /// invalid text.
    pub fn to_kind(&self) -> Result<SettingKind, Vec<FieldError>> {
        match self.family {
            IpFamily::V4 => self.to_ipv4().map(SettingKind::Ipv4),
            IpFamily::V6 => self.to_ipv6().map(SettingKind::Ipv6),
        }
    }

    /// Whether the form describes the default setting of its family:
    /// automatic addresses and DNS without WINS servers.
    pub fn is_default(&self) -> bool {
        match self.family {
            IpFamily::V4 => self.to_ipv4() == Ok(Ipv4Setting::default()),
            IpFamily::V6 => self.to_ipv6() == Ok(Ipv6Setting::default()),
        }
    }

    /// Errors and warnings of the setting the form describes, see
    /// [`SettingKind::validate`]. Empty while a field is invalid.
    pub fn issues(&self) -> Vec<SettingIssue> {
        self.to_kind()
            .map(|kind| kind.validate())
            .unwrap_or_default()
    }

    /// A field label: `Address 1` for IPv4, `IPv6 address 1` for IPv6.
    fn label(&self, what: &str, number: usize) -> String {
        match self.family {
            IpFamily::V4 => {
                let mut chars = what.chars();
                let first = chars.next().map(|c| c.to_uppercase().to_string());
                format!("{}{} {number}", first.unwrap_or_default(), chars.as_str())
            }
            IpFamily::V6 => format!("IPv6 {what} {number}"),
        }
    }

    /// Label of the second field of a row: `Prefix of address 1` or
    /// `Prefix of IPv6 address 1`.
    fn inner_label(&self, part: &str, what: &str, number: usize) -> String {
        match self.family {
            IpFamily::V4 => tr!("ip-form.of", part, what, number),
            IpFamily::V6 => tr!("ip-form.of-ipv6", part, what, number),
        }
    }

    fn parse<A: FromStr>(
        &self,
        prefix: fn(&str) -> Result<u8, String>,
    ) -> Result<Content<A>, Vec<FieldError>> {
        let mut errors = Vec::new();
        let mut content = Content {
            static_addresses: self.static_addresses,
            addresses: Vec::new(),
            gateways: Vec::new(),
            static_dns: self.static_dns,
            dns_servers: Vec::new(),
            wins_servers: Vec::new(),
        };
        if self.static_addresses {
            for (position, row) in self.addresses.iter().enumerate() {
                let number = position + 1;
                if row.address.trim().is_empty() && row.prefix.trim().is_empty() {
                    continue;
                }
                let address = self
                    .parse_address(&row.address)
                    .map_err(|message| FieldError {
                        field: Field::Address(row.key),
                        label: self.label(tr!("common.address-lower"), number),
                        message,
                    });
                let prefix = prefix(&row.prefix).map_err(|message| FieldError {
                    field: Field::Prefix(row.key),
                    label: self.inner_label(
                        tr!("ip-form.prefix"),
                        tr!("common.address-lower"),
                        number,
                    ),
                    message,
                });
                match (address, prefix) {
                    (Ok(address), Ok(prefix)) => content.addresses.push((address, prefix)),
                    (address, prefix) => {
                        errors.extend(address.err());
                        errors.extend(prefix.err());
                    }
                }
            }
            for (position, row) in self.gateways.iter().enumerate() {
                let number = position + 1;
                if row.address.trim().is_empty() && row.metric.trim().is_empty() {
                    continue;
                }
                let address = self
                    .parse_address(&row.address)
                    .map_err(|message| FieldError {
                        field: Field::Gateway(row.key),
                        label: self.label(tr!("common.gateway-lower"), number),
                        message,
                    });
                let metric = parse_metric(&row.metric).map_err(|message| FieldError {
                    field: Field::Metric(row.key),
                    label: self.inner_label(
                        tr!("common.metric"),
                        tr!("common.gateway-lower"),
                        number,
                    ),
                    message,
                });
                match (address, metric) {
                    (Ok(address), Ok(metric)) => content.gateways.push((address, metric)),
                    (address, metric) => {
                        errors.extend(address.err());
                        errors.extend(metric.err());
                    }
                }
            }
        }
        if self.static_dns {
            content.dns_servers = self.parse_servers(
                &self.dns_servers,
                Field::DnsServer,
                tr!("common.dns-server"),
                &mut errors,
            );
        }
        content.wins_servers = self.parse_servers(
            &self.wins_servers,
            Field::WinsServer,
            tr!("common.wins-server"),
            &mut errors,
        );
        if errors.is_empty() {
            Ok(content)
        } else {
            Err(errors)
        }
    }

    fn parse_servers<A: FromStr>(
        &self,
        rows: &[ServerRow],
        field: fn(RowKey) -> Field,
        name: &str,
        errors: &mut Vec<FieldError>,
    ) -> Vec<A> {
        let mut servers = Vec::new();
        for (position, row) in rows.iter().enumerate() {
            if row.address.trim().is_empty() {
                continue;
            }
            match self.parse_address(&row.address) {
                Ok(address) => servers.push(address),
                Err(message) => errors.push(FieldError {
                    field: field(row.key),
                    label: self.label(name, position + 1),
                    message,
                }),
            }
        }
        servers
    }

    /// An address as the profile file reads it.
    fn parse_address<A: FromStr>(&self, text: &str) -> Result<A, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err(tr!("ip-form.enter-an-address").to_owned());
        }
        text.parse()
            .map_err(|_| tr!("ip-form.not-a-valid-address", family = self.family))
    }
}

fn server_row(rows: &[ServerRow], key: RowKey) -> Option<&ServerRow> {
    rows.iter().find(|row| row.key == key)
}

/// A prefix length from 1 to 32 or a subnet mask such as 255.255.255.0.
pub fn parse_prefix(text: &str) -> Result<u8, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err(tr!("ip-form.enter-a-prefix-length-or").to_owned());
    }
    if text.contains('.') {
        return text
            .parse()
            .ok()
            .and_then(ipv4::prefix_from_mask)
            .filter(|prefix| *prefix > 0)
            .ok_or_else(|| tr!("ip-form.not-a-valid-subnet-mask").to_owned());
    }
    text.parse()
        .ok()
        .filter(|prefix| (1..=32).contains(prefix))
        .ok_or_else(|| tr!("ip-form.enter-a-prefix-length-from").to_owned())
}

/// A prefix length from 1 to 128.
fn parse_ipv6_prefix(text: &str) -> Result<u8, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err(tr!("ip-form.enter-a-prefix-length").to_owned());
    }
    text.parse()
        .ok()
        .filter(|prefix| (1..=MAX_PREFIX_LENGTH).contains(prefix))
        .ok_or_else(|| {
            tr!(
                "ip-form.enter-a-prefix-length-from-to",
                max_prefix_length = MAX_PREFIX_LENGTH
            )
        })
}

/// A metric from 1 to [`MAX_GATEWAY_METRIC`], empty for automatic.
fn parse_metric(text: &str) -> Result<Option<u16>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    text.parse()
        .ok()
        .filter(|metric| (1..=MAX_GATEWAY_METRIC).contains(metric))
        .map(Some)
        .ok_or_else(|| {
            tr!(
                "ip-form.enter-a-metric-from-1",
                max_gateway_metric = MAX_GATEWAY_METRIC
            )
        })
}

#[cfg(test)]
mod tests {
    use netmorph_core::ipv4::{AddressEntry, Gateway, Mode};

    use super::*;

    fn ip(text: &str) -> Ipv4Addr {
        text.parse().unwrap()
    }

    fn ip6(text: &str) -> Ipv6Addr {
        text.parse().unwrap()
    }

    fn static_setting() -> Ipv4Setting {
        Ipv4Setting {
            address_mode: Mode::Static,
            addresses: vec![
                AddressEntry::new(ip("192.168.0.10"), 24),
                AddressEntry::new(ip("10.0.0.10"), 8),
            ],
            gateways: vec![Gateway {
                address: ip("192.168.0.1"),
                metric: Some(50),
            }],
            dns_mode: Mode::Static,
            dns_servers: vec![ip("192.168.0.1")],
            wins_servers: vec![ip("192.168.0.5")],
        }
    }

    fn static_ipv6() -> Ipv6Setting {
        Ipv6Setting {
            address_mode: ipv6::Mode::Static,
            addresses: vec![ipv6::AddressEntry::new(ip6("fd00::10"), 64)],
            gateways: vec![ipv6::Gateway {
                address: ip6("fe80::1"),
                metric: Some(20),
            }],
            dns_mode: ipv6::Mode::Static,
            dns_servers: vec![ip6("fd00::53")],
        }
    }

    #[test]
    fn setting_round_trips_through_the_form() {
        let form = IpForm::ipv4(&static_setting(), true);
        assert!(form.apply());
        assert_eq!(form.family(), IpFamily::V4);
        assert_eq!(form.addresses()[1].prefix, "8");
        assert_eq!(form.gateways()[0].metric, "50");
        assert_eq!(form.to_ipv4(), Ok(static_setting()));
        assert_eq!(form.to_kind(), Ok(SettingKind::Ipv4(static_setting())));
        assert!(form.issues().is_empty());
    }

    #[test]
    fn ipv6_setting_round_trips_through_the_form() {
        let form = IpForm::ipv6(&static_ipv6(), false);
        assert_eq!(form.family(), IpFamily::V6);
        assert!(!form.has_wins());
        assert_eq!(form.addresses()[0].prefix, "64");
        assert_eq!(form.to_ipv6(), Ok(static_ipv6()));
        assert_eq!(form.to_kind(), Ok(SettingKind::Ipv6(static_ipv6())));
        assert!(form.issues().is_empty());
        assert!(!form.is_default());
        assert!(IpForm::new(IpFamily::V6).is_default());
    }

    #[test]
    fn rows_have_their_own_keys() {
        let mut form = IpForm::ipv4(&static_setting(), true);
        let keys: Vec<RowKey> = form
            .addresses()
            .iter()
            .map(|row| row.key)
            .chain(form.gateways().iter().map(|row| row.key))
            .chain(form.dns_servers().iter().map(|row| row.key))
            .collect();
        let mut unique = keys.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(keys.len(), unique.len());
        let first = form.addresses()[0].key;
        form.remove_row(RowList::Addresses, first);
        let added = form.add_row(RowList::Addresses).unwrap();
        assert_ne!(added, first);
        assert_eq!(form.addresses().len(), 2);
    }

    #[test]
    fn automatic_keeps_static_entries_but_does_not_save_them() {
        let mut form = IpForm::ipv4(&static_setting(), true);
        form.set_static_addresses(false);
        form.set_static_dns(false);
        let setting = form.to_ipv4().unwrap();
        assert!(setting.addresses.is_empty());
        assert!(setting.gateways.is_empty());
        assert!(setting.dns_servers.is_empty());
        assert_eq!(setting.wins_servers, vec![ip("192.168.0.5")]);
        assert_eq!(form.addresses().len(), 2);
        form.set_static_addresses(true);
        form.set_static_dns(true);
        assert_eq!(form.to_ipv4(), Ok(static_setting()));

        let mut form = IpForm::ipv6(&static_ipv6(), true);
        form.set_static_addresses(false);
        form.set_static_dns(false);
        assert_eq!(form.to_ipv6(), Ok(Ipv6Setting::default()));
        form.set_static_addresses(true);
        form.set_static_dns(true);
        assert_eq!(form.to_ipv6(), Ok(static_ipv6()));
    }

    #[test]
    fn invalid_static_fields_are_reported_but_ignored_when_automatic() {
        let mut form = IpForm::ipv4(&static_setting(), true);
        let key = form.addresses()[0].key;
        assert!(form.set_value(Field::Address(key), "192.168.0."));
        let errors = form.errors();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].field, Field::Address(key));
        assert_eq!(errors[0].label, "Address 1");
        assert_eq!(errors[0].message, "Not a valid IPv4 address");
        assert!(form.error(Field::Address(key)).is_some());
        assert!(form.issues().is_empty());
        form.set_static_addresses(false);
        assert!(form.errors().is_empty());
    }

    #[test]
    fn ipv6_fields_name_their_family() {
        let mut form = IpForm::ipv6(&static_ipv6(), true);
        let address = form.addresses()[0].key;
        let gateway = form.gateways()[0].key;
        let dns = form.dns_servers()[0].key;
        form.set_value(Field::Address(address), "192.168.0.10");
        form.set_value(Field::Prefix(address), "255.255.255.0");
        form.set_value(Field::Metric(gateway), "0");
        form.set_value(Field::DnsServer(dns), "fe80::1%12");
        let errors: Vec<(String, String)> = form
            .errors()
            .into_iter()
            .map(|error| (error.label, error.message))
            .collect();
        assert_eq!(
            errors,
            [
                (
                    "IPv6 address 1".to_owned(),
                    "Not a valid IPv6 address".to_owned()
                ),
                (
                    "Prefix of IPv6 address 1".to_owned(),
                    "Enter a prefix length from 1 to 128".to_owned()
                ),
                (
                    "Metric of IPv6 gateway 1".to_owned(),
                    "Enter a metric from 1 to 9999 or leave it empty".to_owned()
                ),
                (
                    "IPv6 DNS server 1".to_owned(),
                    "Not a valid IPv6 address".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn empty_rows_are_ignored() {
        let mut form = IpForm::new(IpFamily::V4);
        form.set_static_addresses(true);
        assert_eq!(form.addresses().len(), 1);
        form.add_row(RowList::Gateways);
        form.add_row(RowList::WinsServers);
        let setting = form.to_ipv4().unwrap();
        assert!(setting.addresses.is_empty());
        assert!(setting.gateways.is_empty());
        // The setting itself reports the missing address.
        assert!(form.issues().iter().any(SettingIssue::is_error));
    }

    #[test]
    fn half_filled_rows_name_the_missing_field() {
        let mut form = IpForm::new(IpFamily::V4);
        form.set_static_addresses(true);
        let key = form.addresses()[0].key;
        form.set_value(Field::Address(key), "192.168.0.10");
        assert_eq!(
            form.errors()[0].message,
            "Enter a prefix length or subnet mask"
        );
        form.set_value(Field::Prefix(key), "255.255.255.0");
        assert_eq!(
            form.to_ipv4().unwrap().addresses,
            vec![AddressEntry::new(ip("192.168.0.10"), 24)]
        );
    }

    #[test]
    fn prefix_takes_length_or_mask() {
        assert_eq!(parse_prefix(" 24 "), Ok(24));
        assert_eq!(parse_prefix("255.255.0.0"), Ok(16));
        assert_eq!(parse_prefix("255.255.255.255"), Ok(32));
        assert!(parse_prefix("0").is_err());
        assert!(parse_prefix("33").is_err());
        assert!(parse_prefix("0.0.0.0").is_err());
        assert!(parse_prefix("255.0.255.0").is_err());
        assert!(parse_prefix("abc").is_err());
        assert_eq!(parse_ipv6_prefix(" 64 "), Ok(64));
        assert_eq!(parse_ipv6_prefix("128"), Ok(128));
        assert!(parse_ipv6_prefix("0").is_err());
        assert!(parse_ipv6_prefix("129").is_err());
        assert!(parse_ipv6_prefix("").is_err());
    }

    #[test]
    fn metric_is_optional_and_bounded() {
        assert_eq!(parse_metric(""), Ok(None));
        assert_eq!(parse_metric("50"), Ok(Some(50)));
        assert!(parse_metric("0").is_err());
        assert!(parse_metric("10000").is_err());
    }

    #[test]
    fn addresses_follow_the_strict_file_rules() {
        let form = IpForm::new(IpFamily::V4);
        assert!(form.parse_address::<Ipv4Addr>("010.0.0.1").is_err());
        assert!(form.parse_address::<Ipv4Addr>("10.1").is_err());
        assert_eq!(
            form.parse_address::<Ipv4Addr>(" 10.0.0.1 "),
            Ok(ip("10.0.0.1"))
        );
        let form = IpForm::new(IpFamily::V6);
        assert_eq!(
            form.parse_address::<Ipv6Addr>(" FD00::10 "),
            Ok(ip6("fd00::10"))
        );
        assert!(form.parse_address::<Ipv6Addr>("fe80::1%12").is_err());
    }

    #[test]
    fn wins_takes_at_most_two_rows_and_none_for_ipv6() {
        let mut form = IpForm::new(IpFamily::V4);
        assert!(form.add_row(RowList::WinsServers).is_some());
        assert!(form.add_row(RowList::WinsServers).is_some());
        assert!(!form.can_add(RowList::WinsServers));
        assert_eq!(form.add_row(RowList::WinsServers), None);
        let mut form = IpForm::new(IpFamily::V6);
        assert!(!form.can_add(RowList::WinsServers));
        assert_eq!(form.add_row(RowList::WinsServers), None);
    }

    #[test]
    fn warnings_of_the_setting_are_passed_on() {
        let mut setting = static_setting();
        setting.gateways[0].address = ip("172.16.0.1");
        let form = IpForm::ipv4(&setting, true);
        let issues = form.issues();
        assert_eq!(issues.len(), 1);
        assert!(!issues[0].is_error());
    }

    #[test]
    fn set_content_keeps_apply_and_checks_the_kind() {
        let mut form = IpForm::new(IpFamily::V4);
        form.set_apply(true);
        assert!(form.set_content(&SettingKind::Ipv4(static_setting())));
        assert!(form.apply());
        assert_eq!(form.to_ipv4(), Ok(static_setting()));
        assert!(!form.set_content(&SettingKind::Ipv6(static_ipv6())));
        assert_eq!(form.to_ipv4(), Ok(static_setting()));
        assert!(!form.set_value(Field::Address(9999), "x"));
        assert_eq!(form.value(Field::Address(9999)), None);
    }
}
