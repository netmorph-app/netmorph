// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The network scanner in the area "Tools": which addresses of an IPv4
//! range or of the neighbor cache answer, with name, MAC address, response
//! time and shares.
//!
//! [`run`] asks a [`Prober`] of the platform, many addresses at the same
//! time. Besides: the ranges of the adapters ([`subnets`]), the free
//! addresses of a range ([`free_ranges`]), the text for an export
//! ([`hosts_text`]), the packet of Wake-on-LAN ([`magic_packet`]) and the
//! favorites ([`Favorite`]). Details in `docs/tools.md#network-scanner`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use netmorph_i18n::tr;

use crate::adapter::{AdapterId, AdapterStatus, MacAddress, NetworkAdapter};
use crate::addresses::AdapterAddresses;

/// Most addresses one scan of a range asks, a `/16`.
pub const MAX_SCAN_ADDRESSES: u64 = 65_536;

/// Time an echo request waits for its answer without another choice.
pub const DEFAULT_TIMEOUT_MS: u32 = 1000;

/// Longest time an echo request may wait.
pub const MAX_TIMEOUT_MS: u32 = 10_000;

/// Addresses asked at the same time. ARP without an answer takes about
/// four seconds, so a `/24` takes one round.
pub const PARALLEL_PROBES: usize = 256;

/// Stack of a thread of the scan; it only waits for the system.
const PROBE_STACK: usize = 256 * 1024;

/// Port of Wake-on-LAN, the discard service.
pub const WAKE_PORT: u16 = 9;

/// A range of IPv4 addresses, both ends included.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ScanRange {
    first: Ipv4Addr,
    last: Ipv4Addr,
}

/// Why a text is no range that can be scanned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RangeError {
    /// Nothing entered.
    Empty,
    /// The text is no range.
    Invalid(String),
    /// The range ends before it starts.
    Reversed,
    /// More addresses than [`MAX_SCAN_ADDRESSES`].
    TooLarge(u64),
}

impl fmt::Display for RangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str(tr!("scanner.enter-a-range-e-g")),
            Self::Invalid(text) => f.write_str(&tr!("scanner.is-no-ipv4-range-like", text)),
            Self::Reversed => f.write_str(tr!("scanner.the-range-ends-before-it")),
            Self::TooLarge(count) => f.write_str(&tr!(
                "scanner.the-range-has-addresses-at",
                count,
                max_scan_addresses = MAX_SCAN_ADDRESSES
            )),
        }
    }
}

impl std::error::Error for RangeError {}

impl ScanRange {
    /// The range from `first` to `last`.
    pub fn new(first: Ipv4Addr, last: Ipv4Addr) -> Result<Self, RangeError> {
        let range = Self { first, last };
        if first > last {
            return Err(RangeError::Reversed);
        }
        if range.len() > MAX_SCAN_ADDRESSES {
            return Err(RangeError::TooLarge(range.len()));
        }
        Ok(range)
    }

    /// The hosts of a subnet: without the address of the network and the
    /// broadcast address, except for `/31` and `/32`. Any address of the
    /// subnet may stand for it.
    pub fn subnet(address: Ipv4Addr, prefix: u8) -> Result<Self, RangeError> {
        let prefix = prefix.min(32);
        let mask = u32::MAX.checked_shl(32 - u32::from(prefix)).unwrap_or(0);
        let network = u32::from(address) & mask;
        let broadcast = network | !mask;
        let (first, last) = if prefix >= 31 {
            (network, broadcast)
        } else {
            (network + 1, broadcast - 1)
        };
        Self::new(first.into(), last.into())
    }

    /// Reads a range as the user types it: one address, `first-last`,
    /// `first-n` with only the last byte of the end, or a subnet
    /// `address/prefix`.
    pub fn parse(text: &str) -> Result<Self, RangeError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(RangeError::Empty);
        }
        let invalid = || RangeError::Invalid(text.to_owned());
        let address = |part: &str| part.trim().parse::<Ipv4Addr>().map_err(|_| invalid());
        if let Some((address_text, prefix)) = text.split_once('/') {
            let prefix: u8 = prefix.trim().parse().map_err(|_| invalid())?;
            if prefix > 32 {
                return Err(invalid());
            }
            return Self::subnet(address(address_text)?, prefix);
        }
        let Some((first, last)) = text.split_once(['-', '–']) else {
            let single = address(text)?;
            return Self::new(single, single);
        };
        let first = address(first)?;
        let last = last.trim();
        let last = match last.parse::<u8>() {
            Ok(byte) if !last.contains('.') => {
                let [a, b, c, _] = first.octets();
                Ipv4Addr::new(a, b, c, byte)
            }
            _ => address(last)?,
        };
        Self::new(first, last)
    }

    /// First address.
    pub fn first(&self) -> Ipv4Addr {
        self.first
    }

    /// Last address.
    pub fn last(&self) -> Ipv4Addr {
        self.last
    }

    /// Number of addresses, at least 1.
    pub fn len(&self) -> u64 {
        u64::from(u32::from(self.last)) - u64::from(u32::from(self.first)) + 1
    }

    /// Whether the range holds no address; never, a range has its first.
    pub fn is_empty(&self) -> bool {
        false
    }

    /// Whether an address lies in the range.
    pub fn contains(&self, address: Ipv4Addr) -> bool {
        (self.first..=self.last).contains(&address)
    }

    /// The addresses in order.
    pub fn addresses(&self) -> impl Iterator<Item = Ipv4Addr> + use<> {
        (u32::from(self.first)..=u32::from(self.last)).map(Ipv4Addr::from)
    }
}

impl fmt::Display for ScanRange {
    /// `192.168.0.1-192.168.0.254`, one address alone.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.first == self.last {
            write!(f, "{}", self.first)
        } else {
            write!(f, "{}-{}", self.first, self.last)
        }
    }
}

/// What a scan asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanSource {
    /// Every address of a range.
    Range(ScanRange),
    /// The neighbors the system knows from ARP and neighbor discovery.
    Neighbors,
}

/// A scan to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanRequest {
    /// The addresses.
    pub source: ScanSource,
    /// Time an echo request waits for its answer, in milliseconds.
    pub timeout_ms: u32,
    /// Whether the names of the hosts are looked up.
    pub names: bool,
    /// Whether the shares of the hosts are read.
    pub shares: bool,
}

/// A host that answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Host {
    /// Its address.
    pub address: IpAddr,
    /// Name from the name resolution of the system.
    pub name: Option<String>,
    /// MAC address from ARP or the neighbor cache; hosts behind a router
    /// have none.
    pub mac: Option<MacAddress>,
    /// Round trip of an echo request; `None` if the host answered only
    /// ARP or is only in the neighbor cache.
    pub response_ms: Option<u32>,
    /// Shares, if they were read: their names or why there are none.
    pub shares: Option<Result<Vec<String>, String>>,
}

impl Host {
    /// A host of which only the address is known.
    pub fn new(address: IpAddr) -> Self {
        Self {
            address,
            name: None,
            mac: None,
            response_ms: None,
            shares: None,
        }
    }
}

/// What ARP learned about an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arp {
    /// The host answered with its MAC address; an own address with the one
    /// of its interface.
    Answered(MacAddress),
    /// The address is in a local subnet, but nobody answered.
    NoAnswer,
    /// The address is not in a local subnet, or it is an own address of
    /// an interface without a MAC address; only an echo request can find
    /// it.
    NotLocal,
}

/// What a scan needs from the system. Every function blocks; [`run`] calls
/// them from many threads at the same time.
pub trait Prober: Sync {
    /// Asks a local address for its MAC address.
    fn arp(&self, address: Ipv4Addr) -> Arp;

    /// Sends one echo request; the round trip in milliseconds, `None`
    /// without an answer within `timeout`.
    fn ping(&self, address: IpAddr, timeout: Duration) -> Option<u32>;

    /// The neighbors the system knows, with their MAC addresses.
    fn neighbors(&self) -> Result<Vec<(IpAddr, MacAddress)>, String>;

    /// The name of an address, `None` if there is none.
    fn name(&self, address: IpAddr) -> Option<String>;

    /// The shares of a host; `None` if it offers no file sharing.
    fn shares(&self, address: IpAddr) -> Option<Result<Vec<String>, String>>;
}

/// What a scan reports while it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanEvent {
    /// A host answered, or more is known of it: the whole host again, with
    /// name and shares as far as they are read.
    Host(Host),
    /// Addresses done of all.
    Progress {
        /// Addresses asked.
        done: usize,
        /// Addresses to ask.
        total: usize,
    },
}

/// How a scan ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanEnding {
    /// Every address was asked.
    Finished,
    /// The user stopped it.
    Stopped,
}

/// Runs a scan: asks [`PARALLEL_PROBES`] addresses at the same time and
/// reports each host as soon as it answered, again with its name and its
/// shares.
///
/// A local address is asked with ARP; only one that answers gets an echo
/// request for its response time, because without ARP no echo request gets
/// through either. Other addresses get the echo request alone. Setting
/// `stop` lets no further address start; those running end within the
/// timeout or the time of ARP. The error is the one of reading the
/// neighbors.
pub fn run(
    request: &ScanRequest,
    prober: &dyn Prober,
    stop: &AtomicBool,
    report: &mut dyn FnMut(ScanEvent),
) -> Result<ScanEnding, String> {
    let jobs: Vec<(IpAddr, Option<MacAddress>)> = match request.source {
        ScanSource::Range(range) => range
            .addresses()
            .map(|address| (IpAddr::V4(address), None))
            .collect(),
        ScanSource::Neighbors => prober
            .neighbors()?
            .into_iter()
            .map(|(address, mac)| (address, Some(mac)))
            .collect(),
    };
    let total = jobs.len();
    report(ScanEvent::Progress { done: 0, total });
    let timeout = Duration::from_millis(u64::from(request.timeout_ms.clamp(1, MAX_TIMEOUT_MS)));
    let next = AtomicUsize::new(0);
    let (sender, events) = mpsc::channel();
    std::thread::scope(|scope| {
        for _ in 0..PARALLEL_PROBES.min(total) {
            let sender = sender.clone();
            let (jobs, next) = (&jobs, &next);
            let spawned = std::thread::Builder::new()
                .name("netmorph-scan".to_owned())
                .stack_size(PROBE_STACK)
                .spawn_scoped(scope, move || {
                    while !stop.load(Ordering::Relaxed) {
                        let Some(&(address, known)) =
                            jobs.get(next.fetch_add(1, Ordering::Relaxed))
                        else {
                            break;
                        };
                        probe(request, prober, stop, address, known, timeout, &sender);
                        let _ = sender.send(None);
                    }
                });
            // Fewer threads only take longer; without any, nothing is asked.
            if spawned.is_err() {
                break;
            }
        }
        drop(sender);
        let mut done = 0;
        for event in events {
            match event {
                Some(host) => report(ScanEvent::Host(host)),
                None => {
                    done += 1;
                    report(ScanEvent::Progress { done, total });
                }
            }
        }
    });
    Ok(if stop.load(Ordering::Relaxed) {
        ScanEnding::Stopped
    } else {
        ScanEnding::Finished
    })
}

/// Asks one address and sends the host if it answered, then again with
/// what is learned after.
fn probe(
    request: &ScanRequest,
    prober: &dyn Prober,
    stop: &AtomicBool,
    address: IpAddr,
    known: Option<MacAddress>,
    timeout: Duration,
    sender: &mpsc::Sender<Option<Host>>,
) {
    let mut host = Host::new(address);
    let in_cache = known.is_some();
    host.mac = known;
    let arp = match (address, known) {
        (IpAddr::V4(v4), None) => prober.arp(v4),
        _ => Arp::NotLocal,
    };
    match arp {
        Arp::Answered(mac) => host.mac = Some(mac),
        Arp::NoAnswer => return,
        Arp::NotLocal => {}
    }
    host.response_ms = prober.ping(address, timeout);
    let answered = in_cache || host.mac.is_some() || host.response_ms.is_some();
    if !answered {
        return;
    }
    let _ = sender.send(Some(host.clone()));
    let mut more = false;
    if request.names && !stop.load(Ordering::Relaxed) {
        host.name = prober.name(address);
        more |= host.name.is_some();
    }
    if request.shares && !stop.load(Ordering::Relaxed) {
        host.shares = prober.shares(address);
        more |= host.shares.is_some();
    }
    if more {
        let _ = sender.send(Some(host));
    }
}

/// A subnet of an adapter, offered as a range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subnet {
    /// Name of the adapter.
    pub adapter: String,
    /// The own address in it.
    pub address: Ipv4Addr,
    /// Its prefix length.
    pub prefix: u8,
    /// Its hosts.
    pub range: ScanRange,
}

impl Subnet {
    /// What the field takes, e.g. `192.168.0.0/24`.
    pub fn text(&self) -> String {
        let network = u32::from(self.range.first()) & u32::MAX << (32 - u32::from(self.prefix));
        format!("{}/{}", Ipv4Addr::from(network), self.prefix)
    }
}

/// The IPv4 subnets of the connected adapters that the user has not hidden,
/// in the order of the adapter list. Left out: loopback and link-local
/// addresses and subnets with more than [`MAX_SCAN_ADDRESSES`] addresses.
pub fn subnets(
    adapters: &[NetworkAdapter],
    hidden: &BTreeSet<AdapterId>,
    addresses: &[AdapterAddresses],
) -> Vec<Subnet> {
    let mut subnets: Vec<Subnet> = Vec::new();
    for adapter in adapters
        .iter()
        .filter(|adapter| adapter.status == AdapterStatus::Connected)
        .filter(|adapter| !hidden.contains(&adapter.id))
    {
        let Some(current) = addresses
            .iter()
            .find(|current| current.id == Some(adapter.id))
        else {
            continue;
        };
        for &(address, prefix) in &current.ipv4 {
            if address.is_loopback() || address.is_link_local() || prefix < 16 {
                continue;
            }
            let Ok(range) = ScanRange::subnet(address, prefix) else {
                continue;
            };
            if subnets.iter().all(|known| known.range != range) {
                subnets.push(Subnet {
                    adapter: adapter.name.clone(),
                    address,
                    prefix,
                    range,
                });
            }
        }
    }
    subnets
}

/// The broadcast addresses Wake-on-LAN sends to: the one of every IPv4
/// subnet of the interfaces with a prefix up to 30, then the limited
/// broadcast `255.255.255.255`, which Windows sends only through one
/// interface.
pub fn wake_targets(addresses: &[AdapterAddresses]) -> Vec<Ipv4Addr> {
    let mut targets: Vec<Ipv4Addr> = Vec::new();
    for &(address, prefix) in addresses.iter().flat_map(|current| &current.ipv4) {
        if address.is_loopback() || prefix > 30 {
            continue;
        }
        let broadcast = Ipv4Addr::from(u32::from(address) | u32::MAX >> prefix);
        if !targets.contains(&broadcast) {
            targets.push(broadcast);
        }
    }
    targets.push(Ipv4Addr::BROADCAST);
    targets
}

/// The packet of Wake-on-LAN: six bytes `FF`, then the MAC address sixteen
/// times.
pub fn magic_packet(mac: MacAddress) -> Vec<u8> {
    let mut packet = vec![0xff; 6];
    for _ in 0..16 {
        packet.extend_from_slice(&mac.bytes());
    }
    packet
}

/// The addresses of a range that are not in `used`, joined into ranges.
pub fn free_ranges(range: &ScanRange, used: &BTreeSet<Ipv4Addr>) -> Vec<ScanRange> {
    let mut free: Vec<ScanRange> = Vec::new();
    let mut start: Option<Ipv4Addr> = None;
    let mut previous = range.first();
    for address in range.addresses() {
        if used.contains(&address) {
            if let Some(first) = start.take() {
                free.extend(ScanRange::new(first, previous).ok());
            }
        } else {
            start.get_or_insert(address);
        }
        previous = address;
    }
    if let Some(first) = start {
        free.extend(ScanRange::new(first, range.last()).ok());
    }
    free
}

/// A host the user marked, kept across scans and runs of the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Favorite {
    /// Address it had.
    pub address: IpAddr,
    /// MAC address, for Wake-on-LAN and to find it under another address.
    pub mac: Option<MacAddress>,
    /// Name it had.
    pub name: Option<String>,
}

impl Favorite {
    /// The favorite of a host.
    pub fn of(host: &Host) -> Self {
        Self {
            address: host.address,
            mac: host.mac,
            name: host.name.clone(),
        }
    }

    /// Whether a host is this favorite: by the MAC address where both have
    /// one, otherwise by the address.
    pub fn is(&self, host: &Host) -> bool {
        match (self.mac, host.mac) {
            (Some(mine), Some(theirs)) => mine == theirs,
            _ => self.address == host.address,
        }
    }

    /// The favorite with what a newer scan found of the host.
    pub fn updated(&self, host: &Host) -> Self {
        Self {
            address: host.address,
            mac: host.mac.or(self.mac),
            name: host.name.clone().or_else(|| self.name.clone()),
        }
    }
}

/// Columns of [`hosts_text`].
pub fn host_columns() -> [&'static str; 7] {
    [
        tr!("common.address"),
        tr!("common.name"),
        tr!("common.mac-address"),
        tr!("scanner.vendor"),
        tr!("scanner.response-ms"),
        tr!("scanner.shares"),
        tr!("scanner.favorite"),
    ]
}

/// A row of [`hosts_text`].
#[derive(Debug, Clone, Copy)]
pub struct HostRow<'a> {
    /// The host.
    pub host: &'a Host,
    /// Its vendor.
    pub vendor: Option<&'a str>,
    /// Whether it is a favorite.
    pub favorite: bool,
}

/// How [`hosts_text`] separates the values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextFormat {
    /// CSV after RFC 4180 with commas and quotes, for a file.
    Csv,
    /// Values separated by tabs, for pasting into a spreadsheet.
    Tabs,
}

/// The hosts as a table with a header line, lines ending in CRLF.
pub fn hosts_text(rows: &[HostRow<'_>], format: TextFormat) -> String {
    let separator = match format {
        TextFormat::Csv => ",",
        TextFormat::Tabs => "\t",
    };
    let cell = |value: String| match format {
        TextFormat::Csv if value.contains([',', '"', '\n', '\r']) => {
            format!("\"{}\"", value.replace('"', "\"\""))
        }
        TextFormat::Csv => value,
        TextFormat::Tabs => value.replace(['\t', '\r', '\n'], " "),
    };
    let mut text = host_columns().join(separator);
    text.push_str("\r\n");
    for row in rows {
        let host = row.host;
        let shares = match &host.shares {
            Some(Ok(names)) => names.join(" "),
            Some(Err(error)) => error.clone(),
            None => String::new(),
        };
        let values = [
            Some(host.address.to_string()),
            host.name.clone(),
            host.mac.map(|mac| mac.to_string()),
            row.vendor.map(str::to_owned),
            host.response_ms.map(|ms| ms.to_string()),
            Some(shares),
            row.favorite.then(|| tr!("scanner.yes").to_owned()),
        ];
        let line: Vec<String> = values
            .into_iter()
            .map(|value| cell(value.unwrap_or_default()))
            .collect();
        text.push_str(&line.join(separator));
        text.push_str("\r\n");
    }
    text
}

/// The hosts by address, as a scan reports them: a later report of the same
/// address replaces the earlier one but keeps what it knew.
pub fn merge(hosts: &mut BTreeMap<IpAddr, Host>, host: Host) {
    match hosts.get_mut(&host.address) {
        Some(known) => {
            known.mac = host.mac.or(known.mac);
            known.response_ms = host.response_ms.or(known.response_ms);
            if host.name.is_some() {
                known.name = host.name;
            }
            if host.shares.is_some() {
                known.shares = host.shares;
            }
        }
        None => {
            hosts.insert(host.address, host);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::time::Instant;

    use super::*;
    use crate::adapter::{AdapterKind, NetworkAdapter};

    fn v4(text: &str) -> Ipv4Addr {
        text.parse().unwrap()
    }

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    fn mac(last: u8) -> MacAddress {
        MacAddress::new([0x00, 0x11, 0x22, 0x33, 0x44, last])
    }

    fn range(text: &str) -> ScanRange {
        ScanRange::parse(text).unwrap()
    }

    #[test]
    fn ranges_are_read_in_every_form() {
        let expect = |text: &str, first: &str, last: &str| {
            let range = range(text);
            assert_eq!(
                (range.first(), range.last()),
                (v4(first), v4(last)),
                "{text}"
            );
        };
        expect("192.168.0.10", "192.168.0.10", "192.168.0.10");
        expect(
            " 192.168.0.1 - 192.168.0.254 ",
            "192.168.0.1",
            "192.168.0.254",
        );
        expect("192.168.0.1–192.168.1.20", "192.168.0.1", "192.168.1.20");
        expect("192.168.0.20-99", "192.168.0.20", "192.168.0.99");
        expect("192.168.0.0/24", "192.168.0.1", "192.168.0.254");
        expect("10.1.2.77/22", "10.1.0.1", "10.1.3.254");
        expect("10.0.0.6/31", "10.0.0.6", "10.0.0.7");
        expect("10.0.0.6/32", "10.0.0.6", "10.0.0.6");
        expect("172.16.0.0/16", "172.16.0.1", "172.16.255.254");
        assert_eq!(range("192.168.0.0/24").len(), 254);
        assert_eq!(
            range("192.168.0.1-3").to_string(),
            "192.168.0.1-192.168.0.3"
        );
        assert_eq!(range("192.168.0.1").to_string(), "192.168.0.1");
    }

    #[test]
    fn wrong_ranges_are_refused() {
        assert_eq!(ScanRange::parse(" "), Err(RangeError::Empty));
        for text in [
            "host",
            "192.168.0.1-x",
            "192.168.0.0/33",
            "192.168.0.0/",
            "::1",
        ] {
            assert_eq!(
                ScanRange::parse(text),
                Err(RangeError::Invalid(text.to_owned())),
                "{text}"
            );
        }
        assert_eq!(ScanRange::parse("192.168.0.9-1"), Err(RangeError::Reversed));
        assert_eq!(
            ScanRange::parse("10.0.0.0/15"),
            Err(RangeError::TooLarge(131_070))
        );
        assert_eq!(
            ScanRange::parse("10.0.0.0-10.1.0.0"),
            Err(RangeError::TooLarge(65_537))
        );
        assert!(
            RangeError::TooLarge(131_070)
                .to_string()
                .contains("at most 65536")
        );
    }

    /// A network for the tests: who answers ARP, who answers an echo
    /// request after how long, and what is known of them.
    #[derive(Default)]
    struct FakeNetwork {
        local: Option<ScanRange>,
        arp: HashMap<Ipv4Addr, MacAddress>,
        ping: HashMap<IpAddr, u32>,
        neighbors: Vec<(IpAddr, MacAddress)>,
        names: HashMap<IpAddr, String>,
        shares: HashMap<IpAddr, Vec<String>>,
        delay: Duration,
        pinged: Mutex<Vec<IpAddr>>,
    }

    impl Prober for FakeNetwork {
        fn arp(&self, address: Ipv4Addr) -> Arp {
            std::thread::sleep(self.delay);
            if !self.local.is_some_and(|local| local.contains(address)) {
                return Arp::NotLocal;
            }
            self.arp
                .get(&address)
                .map_or(Arp::NoAnswer, |&mac| Arp::Answered(mac))
        }

        fn ping(&self, address: IpAddr, _timeout: Duration) -> Option<u32> {
            self.pinged.lock().unwrap().push(address);
            self.ping.get(&address).copied()
        }

        fn neighbors(&self) -> Result<Vec<(IpAddr, MacAddress)>, String> {
            Ok(self.neighbors.clone())
        }

        fn name(&self, address: IpAddr) -> Option<String> {
            self.names.get(&address).cloned()
        }

        fn shares(&self, address: IpAddr) -> Option<Result<Vec<String>, String>> {
            self.shares.get(&address).cloned().map(Ok)
        }
    }

    fn request(source: ScanSource) -> ScanRequest {
        ScanRequest {
            source,
            timeout_ms: DEFAULT_TIMEOUT_MS,
            names: true,
            shares: true,
        }
    }

    fn scan(
        request: &ScanRequest,
        network: &FakeNetwork,
    ) -> (ScanEnding, BTreeMap<IpAddr, Host>, Vec<ScanEvent>) {
        let mut hosts = BTreeMap::new();
        let mut events = Vec::new();
        let ending = run(request, network, &AtomicBool::new(false), &mut |event| {
            if let ScanEvent::Host(host) = &event {
                merge(&mut hosts, host.clone());
            }
            events.push(event);
        })
        .unwrap();
        (ending, hosts, events)
    }

    #[test]
    fn a_range_finds_hosts_by_arp_and_by_ping() {
        let network = FakeNetwork {
            local: Some(range("192.168.0.0/24")),
            arp: HashMap::from([(v4("192.168.0.1"), mac(1)), (v4("192.168.0.20"), mac(20))]),
            ping: HashMap::from([
                (ip("192.168.0.1"), 2),
                // Not local: found by the echo request alone.
                (ip("192.168.1.5"), 9),
                // Local without ARP: nobody, the echo request is not sent.
                (ip("192.168.0.30"), 1),
            ]),
            names: HashMap::from([(ip("192.168.0.1"), "router.home".to_owned())]),
            shares: HashMap::from([(ip("192.168.0.20"), vec!["Public".to_owned()])]),
            ..FakeNetwork::default()
        };
        let (ending, hosts, events) = scan(
            &request(ScanSource::Range(range("192.168.0.1-192.168.1.10"))),
            &network,
        );
        assert_eq!(ending, ScanEnding::Finished);
        assert_eq!(
            hosts.keys().copied().collect::<Vec<_>>(),
            [ip("192.168.0.1"), ip("192.168.0.20"), ip("192.168.1.5")]
        );
        let router = &hosts[&ip("192.168.0.1")];
        assert_eq!(router.mac, Some(mac(1)));
        assert_eq!(router.response_ms, Some(2));
        assert_eq!(router.name.as_deref(), Some("router.home"));
        let nas = &hosts[&ip("192.168.0.20")];
        assert_eq!(nas.response_ms, None);
        assert_eq!(nas.shares, Some(Ok(vec!["Public".to_owned()])));
        assert_eq!(hosts[&ip("192.168.1.5")].mac, None);
        // Echo requests only to the hosts that answered ARP and to the
        // addresses that are not local.
        let pinged = network.pinged.lock().unwrap();
        assert!(!pinged.contains(&ip("192.168.0.30")));
        // Not local: 192.168.0.255 and 192.168.1.0 to .10.
        assert_eq!(pinged.len(), 2 + 12);
        // Progress for every address, the last one with all done.
        assert_eq!(
            events.last(),
            Some(&ScanEvent::Progress {
                done: 266,
                total: 266
            })
        );
        assert_eq!(
            events.first(),
            Some(&ScanEvent::Progress {
                done: 0,
                total: 266
            })
        );
    }

    #[test]
    fn a_host_is_reported_before_its_name() {
        let network = FakeNetwork {
            ping: HashMap::from([(ip("10.0.0.1"), 1)]),
            names: HashMap::from([(ip("10.0.0.1"), "gateway".to_owned())]),
            ..FakeNetwork::default()
        };
        let (_, _, events) = scan(&request(ScanSource::Range(range("10.0.0.1"))), &network);
        let hosts: Vec<&Host> = events
            .iter()
            .filter_map(|event| match event {
                ScanEvent::Host(host) => Some(host),
                ScanEvent::Progress { .. } => None,
            })
            .collect();
        assert_eq!(hosts.len(), 2);
        assert_eq!(hosts[0].name, None);
        assert_eq!(hosts[1].name.as_deref(), Some("gateway"));
    }

    #[test]
    fn the_neighbor_cache_lists_hosts_that_do_not_answer() {
        let network = FakeNetwork {
            neighbors: vec![(ip("192.168.0.7"), mac(7)), (ip("fd00::7"), mac(7))],
            ping: HashMap::from([(ip("fd00::7"), 3)]),
            ..FakeNetwork::default()
        };
        let mut request = request(ScanSource::Neighbors);
        request.names = false;
        request.shares = false;
        let (_, hosts, _) = scan(&request, &network);
        assert_eq!(hosts.len(), 2);
        assert_eq!(hosts[&ip("192.168.0.7")].mac, Some(mac(7)));
        assert_eq!(hosts[&ip("192.168.0.7")].response_ms, None);
        assert_eq!(hosts[&ip("fd00::7")].response_ms, Some(3));
    }

    #[test]
    fn many_addresses_are_asked_at_the_same_time_and_a_stop_ends_the_scan() {
        let network = FakeNetwork {
            local: Some(range("10.0.0.0/16")),
            delay: Duration::from_millis(20),
            ..FakeNetwork::default()
        };
        let request = request(ScanSource::Range(range("10.0.0.1-10.0.2.0")));
        let start = Instant::now();
        let (ending, hosts, _) = scan(&request, &network);
        assert_eq!(ending, ScanEnding::Finished);
        assert!(hosts.is_empty());
        // 512 addresses one after the other would take 10 s.
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "{:?}",
            start.elapsed()
        );

        let stop = AtomicBool::new(false);
        let mut done = 0;
        let ending = run(&request, &network, &stop, &mut |event| {
            if let ScanEvent::Progress { done: now, .. } = event {
                done = now;
                stop.store(now >= 10, Ordering::Relaxed);
            }
        })
        .unwrap();
        assert_eq!(ending, ScanEnding::Stopped);
        assert!(done < 512, "{done}");
    }

    #[test]
    fn free_ranges_leave_out_used_addresses() {
        let used = BTreeSet::from([v4("192.168.0.1"), v4("192.168.0.5"), v4("192.168.0.6")]);
        let free: Vec<String> = free_ranges(&range("192.168.0.1-10"), &used)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            free,
            ["192.168.0.2-192.168.0.4", "192.168.0.7-192.168.0.10"]
        );
        assert!(
            free_ranges(&range("192.168.0.1"), &BTreeSet::from([v4("192.168.0.1")])).is_empty()
        );
        assert_eq!(
            free_ranges(&range("192.168.0.1-2"), &BTreeSet::new()),
            [range("192.168.0.1-2")]
        );
    }

    fn adapter(name: &str, status: AdapterStatus) -> NetworkAdapter {
        NetworkAdapter {
            id: AdapterId::from_u128(name.len() as u128),
            name: name.to_owned(),
            description: String::new(),
            kind: AdapterKind::Lan,
            status,
            mac_address: None,
            permanent_mac_address: None,
        }
    }

    fn addresses(adapter: &NetworkAdapter, ipv4: &[(&str, u8)]) -> AdapterAddresses {
        AdapterAddresses {
            id: Some(adapter.id),
            name: adapter.name.clone(),
            ipv4: ipv4
                .iter()
                .map(|&(text, prefix)| (v4(text), prefix))
                .collect(),
            ..AdapterAddresses::default()
        }
    }

    #[test]
    fn the_subnets_of_connected_adapters_are_offered() {
        let lan = adapter("LAN", AdapterStatus::Connected);
        let wifi = adapter("Wi-Fi 2", AdapterStatus::Connected);
        let off = adapter("Off", AdapterStatus::Disconnected);
        let current = [
            addresses(
                &lan,
                &[
                    ("192.168.0.10", 24),
                    ("192.168.0.11", 24),
                    ("10.0.0.1", 8),
                    ("169.254.1.1", 16),
                ],
            ),
            addresses(&wifi, &[("172.16.5.9", 20)]),
            addresses(&off, &[("192.168.9.1", 24)]),
        ];
        let adapters = [lan.clone(), wifi.clone(), off];
        let offered = subnets(&adapters, &BTreeSet::new(), &current);
        let texts: Vec<(String, String)> = offered
            .iter()
            .map(|subnet| (subnet.adapter.clone(), subnet.text()))
            .collect();
        assert_eq!(
            texts,
            [
                ("LAN".to_owned(), "192.168.0.0/24".to_owned()),
                ("Wi-Fi 2".to_owned(), "172.16.0.0/20".to_owned()),
            ]
        );
        assert_eq!(offered[0].range, range("192.168.0.1-254"));
        let hidden = BTreeSet::from([lan.id]);
        assert_eq!(subnets(&adapters, &hidden, &current).len(), 1);
    }

    #[test]
    fn wake_on_lan_goes_to_every_subnet() {
        let lan = adapter("LAN", AdapterStatus::Connected);
        let current = [addresses(
            &lan,
            &[
                ("192.168.0.10", 24),
                ("192.168.0.11", 24),
                ("10.1.2.3", 16),
                ("127.0.0.1", 8),
                ("10.9.9.9", 32),
            ],
        )];
        assert_eq!(
            wake_targets(&current),
            [v4("192.168.0.255"), v4("10.1.255.255"), Ipv4Addr::BROADCAST]
        );
        let packet = magic_packet(mac(0xab));
        assert_eq!(packet.len(), 102);
        assert_eq!(packet[..6], [0xff; 6]);
        assert_eq!(packet[6..12], mac(0xab).bytes());
        assert_eq!(packet[96..], mac(0xab).bytes());
    }

    fn host(address: &str, mac: Option<MacAddress>) -> Host {
        Host {
            mac,
            ..Host::new(ip(address))
        }
    }

    #[test]
    fn a_favorite_is_found_by_its_mac_address_under_another_address() {
        let mut nas = host("192.168.0.20", Some(mac(20)));
        nas.name = Some("nas".to_owned());
        let favorite = Favorite::of(&nas);
        assert!(favorite.is(&host("192.168.0.99", Some(mac(20)))));
        assert!(!favorite.is(&host("192.168.0.20", Some(mac(21)))));
        // Behind a router no MAC address is known.
        assert!(favorite.is(&host("192.168.0.20", None)));
        let moved = favorite.updated(&host("192.168.0.99", None));
        assert_eq!(moved.address, ip("192.168.0.99"));
        assert_eq!(moved.mac, Some(mac(20)));
        assert_eq!(moved.name.as_deref(), Some("nas"));
    }

    #[test]
    fn hosts_become_csv_and_tab_separated_text() {
        let mut router = host("192.168.0.1", Some(mac(1)));
        router.name = Some("router, home".to_owned());
        router.response_ms = Some(2);
        router.shares = Some(Ok(vec!["Public".to_owned(), "Print\"er".to_owned()]));
        let other = host("192.168.0.9", None);
        let rows = [
            HostRow {
                host: &router,
                vendor: Some("Vendor \"A\""),
                favorite: true,
            },
            HostRow {
                host: &other,
                vendor: None,
                favorite: false,
            },
        ];
        assert_eq!(
            hosts_text(&rows, TextFormat::Csv),
            concat!(
                "Address,Name,MAC address,Vendor,Response (ms),Shares,Favorite\r\n",
                "192.168.0.1,\"router, home\",00-11-22-33-44-01,\"Vendor \"\"A\"\"\",2,\"Public Print\"\"er\",yes\r\n",
                "192.168.0.9,,,,,,\r\n",
            )
        );
        let tabs = hosts_text(&rows, TextFormat::Tabs);
        assert!(
            tabs.contains("192.168.0.1\trouter, home\t00-11-22-33-44-01\tVendor \"A\"\t2\t"),
            "{tabs}"
        );
    }

    #[test]
    fn a_later_report_keeps_what_was_known() {
        let mut hosts = BTreeMap::new();
        let mut first = host("10.0.0.1", Some(mac(1)));
        first.response_ms = Some(4);
        merge(&mut hosts, first);
        let mut later = host("10.0.0.1", None);
        later.name = Some("gateway".to_owned());
        merge(&mut hosts, later);
        let known = &hosts[&ip("10.0.0.1")];
        assert_eq!(known.mac, Some(mac(1)));
        assert_eq!(known.response_ms, Some(4));
        assert_eq!(known.name.as_deref(), Some("gateway"));
    }
}
