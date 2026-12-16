// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The network scanner in the area "Tools": the form of a scan, the hosts
//! that answered with a filter, the favorites, the free addresses of the
//! range and the vendor list.
//!
//! The application runs the scan ([`ScanRequest`]) and hands the events
//! back. Details in `docs/tools.md#network-scanner`.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr};

use netmorph_core::adapter::MacAddress;
use netmorph_core::oui::{Vendors, is_locally_administered};
use netmorph_core::scanner::{
    DEFAULT_TIMEOUT_MS, Favorite, Host, HostRow, MAX_TIMEOUT_MS, RangeError, ScanEnding, ScanEvent,
    ScanRange, ScanRequest, ScanSource, TextFormat, free_ranges, hosts_text, merge,
};
use netmorph_i18n::tr;

/// What a scan asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScanMethod {
    /// Every address of the range in the field.
    #[default]
    Range,
    /// The neighbors in the cache of the system.
    Neighbors,
}

impl ScanMethod {
    /// Both, in the order of the form.
    pub const ALL: [Self; 2] = [Self::Range, Self::Neighbors];

    /// Text of the choice.
    pub fn label(self) -> &'static str {
        match self {
            Self::Range => tr!("scanner.address-range"),
            Self::Neighbors => tr!("scanner.neighbor-cache"),
        }
    }
}

/// What the list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScannerView {
    /// The hosts that answered.
    #[default]
    Hosts,
    /// The addresses of the range nobody answered from.
    Free,
}

impl ScannerView {
    /// Both, in the order of the form.
    pub const ALL: [Self; 2] = [Self::Hosts, Self::Free];

    /// Text of the choice.
    pub fn label(self) -> &'static str {
        match self {
            Self::Hosts => tr!("scanner.hosts"),
            Self::Free => tr!("scanner.free-addresses"),
        }
    }
}

/// A text field of the form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ScannerField {
    /// The range.
    Range,
    /// Time an echo request waits, in milliseconds.
    Timeout,
    /// The filter of the list.
    Filter,
}

impl ScannerField {
    /// Every field, for creating the inputs.
    pub const ALL: [Self; 3] = [Self::Range, Self::Timeout, Self::Filter];

    /// Text in the empty field.
    pub fn placeholder(self) -> &'static str {
        match self {
            Self::Range => tr!("scanner.192-168-0-1-254"),
            Self::Timeout => "1000 ms",
            Self::Filter => tr!("scanner.filter-by-address-name-mac"),
        }
    }
}

/// The vendor list.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum VendorList {
    /// Not read yet.
    #[default]
    Unknown,
    /// Being read from the file.
    Reading,
    /// Never loaded.
    Missing,
    /// Loaded.
    Loaded(Vendors),
    /// The file cannot be read.
    Failed(String),
}

/// A row of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannerRow {
    /// The host, of a favorite that did not answer only what is known.
    pub host: Host,
    /// Its vendor from the vendor list, or a note on a locally
    /// administered address.
    pub vendor: Option<String>,
    /// Whether it is a favorite.
    pub favorite: bool,
    /// Whether it answered in the last scan.
    pub online: bool,
}

impl ScannerRow {
    /// The shares as text: their names, or why there are none.
    pub fn shares_text(&self) -> String {
        match &self.host.shares {
            Some(Ok(names)) if names.is_empty() => tr!("scanner.none").to_owned(),
            Some(Ok(names)) => names.join(", "),
            Some(Err(error)) => error.clone(),
            None => String::new(),
        }
    }
}

/// State behind the network scanner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scanner {
    method: ScanMethod,
    texts: BTreeMap<ScannerField, String>,
    names: bool,
    shares: bool,
    view: ScannerView,
    favorites_only: bool,
    hosts: BTreeMap<IpAddr, Host>,
    favorites: Vec<Favorite>,
    selected: Option<IpAddr>,
    /// The range of the scan that runs or ran last; `None` for the
    /// neighbor cache.
    scanned: Option<ScanRange>,
    running: bool,
    stopping: bool,
    progress: (usize, usize),
    ending: Option<Result<ScanEnding, String>>,
    vendors: VendorList,
    downloading: bool,
    download_error: Option<String>,
    notice: Option<String>,
}

impl Default for Scanner {
    fn default() -> Self {
        Self {
            method: ScanMethod::Range,
            texts: BTreeMap::new(),
            names: true,
            shares: false,
            view: ScannerView::Hosts,
            favorites_only: false,
            hosts: BTreeMap::new(),
            favorites: Vec::new(),
            selected: None,
            scanned: None,
            running: false,
            stopping: false,
            progress: (0, 0),
            ending: None,
            vendors: VendorList::Unknown,
            downloading: false,
            download_error: None,
            notice: None,
        }
    }
}

impl Scanner {
    /// The scanner with the favorites of the preferences.
    pub fn with_favorites(favorites: Vec<Favorite>) -> Self {
        Self {
            favorites,
            ..Self::default()
        }
    }

    /// What a scan asks.
    pub fn method(&self) -> ScanMethod {
        self.method
    }

    /// Chooses what a scan asks.
    pub fn set_method(&mut self, method: ScanMethod) {
        self.method = method;
    }

    /// The text of a field as typed.
    pub fn value(&self, field: ScannerField) -> &str {
        self.texts.get(&field).map_or("", String::as_str)
    }

    /// Takes the text of a field.
    pub fn set_value(&mut self, field: ScannerField, text: &str) {
        if text.is_empty() {
            self.texts.remove(&field);
        } else {
            self.texts.insert(field, text.to_owned());
        }
    }

    /// Whether names are looked up.
    pub fn names(&self) -> bool {
        self.names
    }

    /// Switches looking up names on or off for the next scan.
    pub fn set_names(&mut self, on: bool) {
        self.names = on;
    }

    /// Whether shares are read.
    pub fn shares(&self) -> bool {
        self.shares
    }

    /// Switches reading shares on or off for the next scan.
    pub fn set_shares(&mut self, on: bool) {
        self.shares = on;
    }

    /// The range in the field.
    fn range(&self) -> Result<ScanRange, RangeError> {
        ScanRange::parse(self.value(ScannerField::Range))
    }

    /// The timeout in the field; the default without one.
    fn timeout(&self) -> Result<u32, String> {
        let text = self.value(ScannerField::Timeout).trim();
        if text.is_empty() {
            return Ok(DEFAULT_TIMEOUT_MS);
        }
        match text.parse::<u32>() {
            Ok(ms) if (1..=MAX_TIMEOUT_MS).contains(&ms) => Ok(ms),
            Ok(_) => Err(tr!(
                "scanner.the-timeout-is-from-1",
                max_timeout_ms = MAX_TIMEOUT_MS
            )),
            Err(_) => Err(tr!("scanner.the-timeout-is-not-a").to_owned()),
        }
    }

    /// What is wrong with a field, to mark it. An empty range is not
    /// marked; [`Self::problem`] asks for it.
    pub fn field_error(&self, field: ScannerField) -> Option<String> {
        match field {
            ScannerField::Range if self.method == ScanMethod::Range => match self.range() {
                Err(RangeError::Empty) | Ok(_) => None,
                Err(error) => Some(error.to_string()),
            },
            ScannerField::Timeout => self.timeout().err(),
            ScannerField::Range | ScannerField::Filter => None,
        }
    }

    /// Why "Scan" cannot start, first the range.
    pub fn problem(&self) -> Option<String> {
        if self.method == ScanMethod::Range
            && let Err(error) = self.range()
        {
            return Some(error.to_string());
        }
        self.timeout().err()
    }

    /// Whether "Scan" would start.
    pub fn can_start(&self) -> bool {
        !self.running && self.problem().is_none()
    }

    /// "Scan": empties the list and returns the scan to run. `None` while
    /// one runs or the form makes none.
    pub fn start(&mut self) -> Option<ScanRequest> {
        if !self.can_start() {
            return None;
        }
        let source = match self.method {
            ScanMethod::Range => ScanSource::Range(self.range().ok()?),
            ScanMethod::Neighbors => ScanSource::Neighbors,
        };
        self.scanned = match source {
            ScanSource::Range(range) => Some(range),
            ScanSource::Neighbors => None,
        };
        if self.scanned.is_none() {
            self.view = ScannerView::Hosts;
        }
        self.hosts.clear();
        self.selected = None;
        self.running = true;
        self.stopping = false;
        self.progress = (0, 0);
        self.ending = None;
        self.notice = None;
        Some(ScanRequest {
            source,
            timeout_ms: self.timeout().ok()?,
            names: self.names,
            shares: self.shares,
        })
    }

    /// Whether a scan runs.
    pub fn is_running(&self) -> bool {
        self.running
    }

    /// Whether the running scan was asked to stop.
    pub fn is_stopping(&self) -> bool {
        self.stopping
    }

    /// "Stop": returns whether the running scan has to be told.
    pub fn stop(&mut self) -> bool {
        let stop = self.running && !self.stopping;
        self.stopping |= stop;
        stop
    }

    /// Takes an event of the running scan. Returns the favorites if a
    /// favorite was found with a new address or name, to save them.
    pub fn add(&mut self, event: ScanEvent) -> Option<Vec<Favorite>> {
        if !self.running {
            return None;
        }
        match event {
            ScanEvent::Progress { done, total } => {
                self.progress = (done, total);
                None
            }
            ScanEvent::Host(host) => {
                let address = host.address;
                merge(&mut self.hosts, host);
                let host = self.hosts.get(&address)?;
                let mut changed = false;
                for favorite in &mut self.favorites {
                    if favorite.is(host) {
                        let updated = favorite.updated(host);
                        changed |= updated != *favorite;
                        *favorite = updated;
                    }
                }
                changed.then(|| self.favorites.clone())
            }
        }
    }

    /// The scan ended, or could not start.
    pub fn ended(&mut self, result: Result<ScanEnding, String>) {
        if !self.running {
            return;
        }
        self.running = false;
        self.stopping = false;
        self.ending = Some(result);
    }

    /// A sentence about the scan: how far it is, how it ended.
    pub fn status(&self) -> Option<String> {
        let (done, total) = self.progress;
        let found = match self.hosts.len() {
            1 => tr!("scanner.1-host").to_owned(),
            count => tr!("scanner.count-hosts", count),
        };
        if self.running {
            return Some(if self.stopping {
                tr!("scanner.stopping-so-far", found)
            } else if total == 0 {
                tr!("scanner.starting-the-scan").to_owned()
            } else {
                tr!("scanner.of-addresses-asked", done, total, found)
            });
        }
        Some(match self.ending.as_ref()? {
            Ok(ScanEnding::Finished) => tr!("scanner.of-addresses", found, total),
            Ok(ScanEnding::Stopped) => {
                tr!("scanner.stopped-after-of-addresses", done, total, found)
            }
            Err(error) => tr!("scanner.the-scan-failed", error),
        })
    }

    /// What the list shows.
    pub fn view(&self) -> ScannerView {
        self.view
    }

    /// Shows the hosts or the free addresses.
    pub fn set_view(&mut self, view: ScannerView) {
        self.view = view;
    }

    /// Whether the list shows only the favorites, also those that did not
    /// answer.
    pub fn favorites_only(&self) -> bool {
        self.favorites_only
    }

    /// Shows only the favorites or all hosts.
    pub fn set_favorites_only(&mut self, on: bool) {
        self.favorites_only = on;
    }

    /// The favorites, in the order marked.
    pub fn favorites(&self) -> &[Favorite] {
        &self.favorites
    }

    fn is_favorite(&self, host: &Host) -> bool {
        self.favorites.iter().any(|favorite| favorite.is(host))
    }

    /// The vendor of a host, or a note on a locally administered address.
    fn vendor(&self, mac: Option<MacAddress>) -> Option<String> {
        let mac = mac?;
        if is_locally_administered(mac) {
            return Some(tr!("scanner.locally-administered").to_owned());
        }
        match &self.vendors {
            VendorList::Loaded(vendors) => vendors.lookup(mac).map(str::to_owned),
            _ => None,
        }
    }

    fn row(&self, host: &Host, online: bool) -> ScannerRow {
        ScannerRow {
            vendor: self.vendor(host.mac),
            favorite: self.is_favorite(host),
            online,
            host: host.clone(),
        }
    }

    /// The rows the filter lets through, by address. With "Favorites" the
    /// favorites, those that did not answer with what is known of them.
    pub fn rows(&self) -> Vec<ScannerRow> {
        let mut rows: Vec<ScannerRow> = if self.favorites_only {
            let mut rows: Vec<ScannerRow> = self
                .favorites
                .iter()
                .map(
                    |favorite| match self.hosts.values().find(|host| favorite.is(host)) {
                        Some(host) => self.row(host, true),
                        None => {
                            let host = Host {
                                name: favorite.name.clone(),
                                mac: favorite.mac,
                                ..Host::new(favorite.address)
                            };
                            self.row(&host, false)
                        }
                    },
                )
                .collect();
            rows.sort_by_key(|row| row.host.address);
            rows.dedup_by_key(|row| row.host.address);
            rows
        } else {
            self.hosts
                .values()
                .map(|host| self.row(host, true))
                .collect()
        };
        let filter = self.value(ScannerField::Filter).trim().to_lowercase();
        if !filter.is_empty() {
            rows.retain(|row| {
                let host = &row.host;
                [
                    Some(host.address.to_string()),
                    host.name.clone(),
                    host.mac.map(|mac| mac.to_string()),
                    row.vendor.clone(),
                    Some(row.shares_text()),
                ]
                .into_iter()
                .flatten()
                .any(|text| text.to_lowercase().contains(&filter))
            });
        }
        rows
    }

    /// Number of hosts that answered.
    pub fn host_count(&self) -> usize {
        self.hosts.len()
    }

    /// Marks a host as favorite or takes the mark away. Returns the
    /// favorites to save.
    pub fn toggle_favorite(&mut self, address: IpAddr) -> Vec<Favorite> {
        let host = self.hosts.get(&address).cloned().or_else(|| {
            self.favorites
                .iter()
                .find(|favorite| favorite.address == address)
                .map(|favorite| Host {
                    name: favorite.name.clone(),
                    mac: favorite.mac,
                    ..Host::new(favorite.address)
                })
        });
        if let Some(host) = host {
            let before = self.favorites.len();
            self.favorites.retain(|favorite| !favorite.is(&host));
            if self.favorites.len() == before {
                self.favorites.push(Favorite::of(&host));
            }
        }
        self.favorites.clone()
    }

    /// The selected row.
    pub fn selected(&self) -> Option<IpAddr> {
        self.selected
    }

    /// Selects a row, a second click on it takes the selection away.
    pub fn select(&mut self, address: IpAddr) {
        self.selected = (self.selected != Some(address)).then_some(address);
    }

    /// The selected row, as the list shows it.
    pub fn selected_row(&self) -> Option<ScannerRow> {
        let selected = self.selected?;
        self.rows()
            .into_iter()
            .find(|row| row.host.address == selected)
    }

    /// The MAC address Wake-on-LAN sends to for a row.
    pub fn wake_mac(&self, address: IpAddr) -> Option<MacAddress> {
        self.rows()
            .into_iter()
            .find(|row| row.host.address == address)
            .and_then(|row| row.host.mac)
    }

    /// Shows what happened to an action of a row, e.g. Wake-on-LAN, until
    /// the next scan.
    pub fn set_notice(&mut self, notice: String) {
        self.notice = Some(notice);
    }

    /// What happened to the last action of a row.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// The free addresses of the range scanned last, joined into ranges,
    /// with their number; `None` without a scan of a range.
    pub fn free(&self) -> Option<(Vec<ScanRange>, u64)> {
        let range = self.scanned?;
        let used: BTreeSet<Ipv4Addr> = self
            .hosts
            .keys()
            .filter_map(|address| match address {
                IpAddr::V4(v4) => Some(*v4),
                IpAddr::V6(_) => None,
            })
            .collect();
        let free = free_ranges(&range, &used);
        let count = free.iter().map(ScanRange::len).sum();
        Some((free, count))
    }

    /// A sentence above the free addresses: how sure they are.
    pub fn free_status(&self) -> String {
        match (&self.scanned, self.running, &self.ending) {
            (None, _, _) => tr!("scanner.scan-an-address-range-to").to_owned(),
            (Some(_), true, _) => tr!("scanner.the-scan-runs-the-list").to_owned(),
            (Some(range), false, Some(Ok(ScanEnding::Finished))) => {
                tr!("scanner.nobody-answered-from-these-addresses", range)
            }
            (Some(_), false, _) => tr!("scanner.the-scan-did-not-finish").to_owned(),
        }
    }

    /// The rows shown as text with a header line, `None` without rows.
    pub fn export(&self, format: TextFormat) -> Option<String> {
        let rows = self.rows();
        if rows.is_empty() {
            return None;
        }
        let table: Vec<HostRow<'_>> = rows
            .iter()
            .map(|row| HostRow {
                host: &row.host,
                vendor: row.vendor.as_deref(),
                favorite: row.favorite,
            })
            .collect();
        Some(hosts_text(&table, format))
    }

    /// The free addresses as text, one range per line.
    pub fn free_text(&self) -> Option<String> {
        let (free, _) = self.free()?;
        (!free.is_empty()).then(|| {
            free.iter()
                .map(|range| format!("{range}\r\n"))
                .collect::<String>()
        })
    }

    /// The vendor list.
    pub fn vendors(&self) -> &VendorList {
        &self.vendors
    }

    /// Whether the vendor list still has to be read from its file; marks
    /// it as being read.
    pub fn take_vendor_read(&mut self) -> bool {
        let read = self.vendors == VendorList::Unknown;
        if read {
            self.vendors = VendorList::Reading;
        }
        read
    }

    /// The vendor list read from its file.
    pub fn vendors_read(&mut self, result: Result<Option<Vendors>, String>) {
        // A download that ended first has the newer list.
        if matches!(self.vendors, VendorList::Loaded(_)) {
            return;
        }
        self.vendors = match result {
            Ok(Some(vendors)) => VendorList::Loaded(vendors),
            Ok(None) => VendorList::Missing,
            Err(error) => VendorList::Failed(error),
        };
    }

    /// Whether the vendor list is being downloaded.
    pub fn is_downloading(&self) -> bool {
        self.downloading
    }

    /// "Load vendor list": returns whether to start the download.
    pub fn start_download(&mut self) -> bool {
        let start = !self.downloading;
        self.downloading = true;
        self.download_error = None;
        start
    }

    /// The download ended.
    pub fn downloaded(&mut self, result: Result<Vendors, String>) {
        self.downloading = false;
        match result {
            Ok(vendors) => self.vendors = VendorList::Loaded(vendors),
            Err(error) => self.download_error = Some(error),
        }
    }

    /// A sentence about the vendor list.
    pub fn vendor_status(&self) -> String {
        if self.downloading {
            return tr!("scanner.loading-the-vendor-list").to_owned();
        }
        if let Some(error) = &self.download_error {
            return tr!("scanner.the-vendor-list-was-not", error);
        }
        match &self.vendors {
            VendorList::Unknown | VendorList::Reading => {
                tr!("scanner.reading-the-vendor-list").to_owned()
            }
            VendorList::Missing => tr!("scanner.without-the-vendor-list-of").to_owned(),
            VendorList::Loaded(vendors) => {
                tr!("scanner.vendor-list-with-entries", count = vendors.len())
            }
            VendorList::Failed(error) => tr!("scanner.the-vendor-list-cannot-be", error),
        }
    }
}

#[cfg(test)]
mod tests {
    use netmorph_core::scanner::DEFAULT_TIMEOUT_MS;

    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    fn mac(last: u8) -> MacAddress {
        MacAddress::new([0x00, 0x11, 0x22, 0x33, 0x44, last])
    }

    fn host(address: &str, last: Option<u8>) -> Host {
        Host {
            mac: last.map(mac),
            ..Host::new(ip(address))
        }
    }

    fn scanner(range: &str) -> Scanner {
        let mut scanner = Scanner::default();
        scanner.set_value(ScannerField::Range, range);
        scanner
    }

    fn running(range: &str) -> Scanner {
        let mut scanner = scanner(range);
        scanner.start().unwrap();
        scanner
    }

    #[test]
    fn the_form_asks_for_a_range() {
        let scanner = Scanner::default();
        assert!(!scanner.can_start());
        assert_eq!(scanner.problem().unwrap(), RangeError::Empty.to_string());
        assert_eq!(scanner.field_error(ScannerField::Range), None);

        let wrong = self::scanner("192.168.0.300");
        assert!(wrong.field_error(ScannerField::Range).is_some());
        let mut neighbors = Scanner::default();
        neighbors.set_method(ScanMethod::Neighbors);
        assert!(neighbors.can_start());
        assert_eq!(neighbors.field_error(ScannerField::Range), None);
    }

    #[test]
    fn the_timeout_is_checked() {
        let mut scanner = scanner("10.0.0.1-10");
        for (text, valid) in [
            ("", true),
            ("500", true),
            ("0", false),
            ("10001", false),
            ("x", false),
        ] {
            scanner.set_value(ScannerField::Timeout, text);
            assert_eq!(
                scanner.field_error(ScannerField::Timeout).is_none(),
                valid,
                "{text}"
            );
            assert_eq!(scanner.can_start(), valid, "{text}");
        }
    }

    #[test]
    fn a_scan_runs_and_ends() {
        let mut scanner = scanner("10.0.0.1-10");
        scanner.set_shares(true);
        let request = scanner.start().unwrap();
        assert_eq!(
            request,
            ScanRequest {
                source: ScanSource::Range(ScanRange::parse("10.0.0.1-10").unwrap()),
                timeout_ms: DEFAULT_TIMEOUT_MS,
                names: true,
                shares: true,
            }
        );
        assert!(scanner.is_running());
        assert!(scanner.start().is_none());
        assert_eq!(scanner.status().unwrap(), "Starting the scan…");
        scanner.add(ScanEvent::Progress { done: 4, total: 10 });
        scanner.add(ScanEvent::Host(host("10.0.0.2", Some(2))));
        assert_eq!(scanner.status().unwrap(), "4 of 10 addresses asked, 1 host");
        assert!(scanner.stop());
        assert!(!scanner.stop());
        scanner.add(ScanEvent::Progress { done: 6, total: 10 });
        scanner.ended(Ok(ScanEnding::Stopped));
        assert!(!scanner.is_running());
        assert_eq!(
            scanner.status().unwrap(),
            "Stopped after 6 of 10 addresses, 1 host"
        );
        // A late event of the ended scan is dropped.
        scanner.add(ScanEvent::Host(host("10.0.0.3", None)));
        assert_eq!(scanner.host_count(), 1);
        // The next scan starts with an empty list.
        scanner.start().unwrap();
        assert_eq!(scanner.host_count(), 0);
        scanner.ended(Err("no table".to_owned()));
        assert_eq!(scanner.status().unwrap(), "The scan failed: no table");
    }

    #[test]
    fn the_filter_looks_at_every_column() {
        let mut scanner = running("10.0.0.1-10");
        scanner.vendors_read(Ok(Some(Vendors::from_text("001122\tAcme Devices\n"))));
        let mut nas = host("10.0.0.5", Some(5));
        nas.name = Some("NAS.home".to_owned());
        nas.shares = Some(Ok(vec!["Photos".to_owned()]));
        scanner.add(ScanEvent::Host(nas));
        scanner.add(ScanEvent::Host(host("10.0.0.9", None)));
        let local = Host {
            mac: Some(MacAddress::new([0x2a, 0, 0, 0, 0, 1])),
            ..Host::new(ip("10.0.0.7"))
        };
        scanner.add(ScanEvent::Host(local));
        let shown = |scanner: &Scanner| -> Vec<String> {
            scanner
                .rows()
                .iter()
                .map(|row| row.host.address.to_string())
                .collect()
        };
        assert_eq!(shown(&scanner), ["10.0.0.5", "10.0.0.7", "10.0.0.9"]);
        assert_eq!(scanner.rows()[0].vendor.as_deref(), Some("Acme Devices"));
        assert_eq!(
            scanner.rows()[1].vendor.as_deref(),
            Some("Locally administered")
        );
        assert_eq!(scanner.rows()[0].shares_text(), "Photos");
        for (filter, expected) in [
            ("nas", vec!["10.0.0.5"]),
            ("acme", vec!["10.0.0.5"]),
            ("photos", vec!["10.0.0.5"]),
            ("00-11-22", vec!["10.0.0.5"]),
            ("0.0.9", vec!["10.0.0.9"]),
            ("nothing", vec![]),
        ] {
            scanner.set_value(ScannerField::Filter, filter);
            assert_eq!(shown(&scanner), expected, "{filter}");
        }
    }

    #[test]
    fn favorites_stay_when_they_do_not_answer() {
        let mut scanner = running("10.0.0.1-10");
        scanner.add(ScanEvent::Host(host("10.0.0.5", Some(5))));
        let favorites = scanner.toggle_favorite(ip("10.0.0.5"));
        assert_eq!(favorites.len(), 1);
        assert!(scanner.rows()[0].favorite);
        scanner.ended(Ok(ScanEnding::Finished));

        // The next scan does not find it; only "Favorites" shows it.
        scanner.start().unwrap();
        scanner.add(ScanEvent::Host(host("10.0.0.2", None)));
        assert_eq!(scanner.rows().len(), 1);
        scanner.set_favorites_only(true);
        let rows = scanner.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].host.address, ip("10.0.0.5"));
        assert!(!rows[0].online);
        assert_eq!(scanner.wake_mac(ip("10.0.0.5")), Some(mac(5)));

        // Found under another address, the favorite moves along.
        let saved = scanner
            .add(ScanEvent::Host(host("10.0.0.8", Some(5))))
            .unwrap();
        assert_eq!(saved[0].address, ip("10.0.0.8"));
        assert!(scanner.rows()[0].online);
        assert!(
            scanner
                .add(ScanEvent::Host(host("10.0.0.8", Some(5))))
                .is_none()
        );

        // Taken away also when it did not answer.
        let mut offline = Scanner::with_favorites(saved);
        assert!(offline.toggle_favorite(ip("10.0.0.8")).is_empty());
    }

    #[test]
    fn a_row_is_selected_and_unselected() {
        let mut scanner = running("10.0.0.1-10");
        scanner.add(ScanEvent::Host(host("10.0.0.5", Some(5))));
        scanner.select(ip("10.0.0.5"));
        assert_eq!(scanner.selected_row().unwrap().host.address, ip("10.0.0.5"));
        scanner.select(ip("10.0.0.5"));
        assert_eq!(scanner.selected(), None);
    }

    #[test]
    fn free_addresses_are_those_without_an_answer() {
        let mut scanner = Scanner::default();
        assert_eq!(scanner.free(), None);
        assert!(scanner.free_status().starts_with("Scan an address range"));
        scanner.set_value(ScannerField::Range, "10.0.0.1-10");
        scanner.start().unwrap();
        scanner.set_view(ScannerView::Free);
        scanner.add(ScanEvent::Host(host("10.0.0.1", Some(1))));
        scanner.add(ScanEvent::Host(host("10.0.0.4", None)));
        assert!(scanner.free_status().starts_with("The scan runs"));
        scanner.ended(Ok(ScanEnding::Finished));
        let (free, count) = scanner.free().unwrap();
        assert_eq!(count, 8);
        assert_eq!(
            free.iter().map(ToString::to_string).collect::<Vec<_>>(),
            ["10.0.0.2-10.0.0.3", "10.0.0.5-10.0.0.10"]
        );
        assert!(scanner.free_status().contains("of 10.0.0.1-10.0.0.10"));
        assert_eq!(
            scanner.free_text().unwrap(),
            "10.0.0.2-10.0.0.3\r\n10.0.0.5-10.0.0.10\r\n"
        );
        // The neighbor cache has no range.
        scanner.set_method(ScanMethod::Neighbors);
        scanner.start().unwrap();
        assert_eq!(scanner.view(), ScannerView::Hosts);
        assert_eq!(scanner.free(), None);
    }

    #[test]
    fn the_export_has_the_rows_shown() {
        let mut scanner = running("10.0.0.1-10");
        assert_eq!(scanner.export(TextFormat::Csv), None);
        scanner.add(ScanEvent::Host(host("10.0.0.5", Some(5))));
        scanner.add(ScanEvent::Host(host("10.0.0.6", None)));
        scanner.set_value(ScannerField::Filter, "0.0.6");
        let text = scanner.export(TextFormat::Csv).unwrap();
        assert_eq!(text.lines().count(), 2, "{text}");
        assert!(text.contains("10.0.0.6"), "{text}");
    }

    #[test]
    fn the_vendor_list_is_read_once_and_a_download_replaces_it() {
        let mut scanner = Scanner::default();
        assert!(scanner.take_vendor_read());
        assert!(!scanner.take_vendor_read());
        scanner.vendors_read(Ok(None));
        assert!(
            scanner
                .vendor_status()
                .starts_with("Without the vendor list")
        );
        assert!(scanner.start_download());
        assert!(!scanner.start_download());
        scanner.downloaded(Err("status 403".to_owned()));
        assert_eq!(
            scanner.vendor_status(),
            "The vendor list was not loaded: status 403"
        );
        assert!(scanner.start_download());
        scanner.downloaded(Ok(Vendors::from_text("001122\tAcme\n")));
        assert_eq!(scanner.vendor_status(), "Vendor list with 1 entries");
        // A slow read of the old file does not replace the new list.
        scanner.vendors_read(Ok(None));
        assert!(matches!(scanner.vendors(), VendorList::Loaded(_)));
    }
}
