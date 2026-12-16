// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! State of the list of Wi-Fi access points: the last scan, search, order,
//! selection and the notes of the user.

use std::cmp::Ordering;

use netmorph_core::adapter::{AdapterId, MacAddress};
use netmorph_core::wifi::{
    self, AccessPoint, ExportFormat, MarkColor, Notes, Protocol, ScanError, sort_by_signal,
};
use netmorph_i18n::tr;

/// An access point as one adapter received it. Two adapters list the same
/// access point twice.
pub type AccessPointKey = (AdapterId, MacAddress);

/// A column the list can be ordered by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WifiColumn {
    /// Name of the network; the description of the user stands below it.
    Ssid,
    /// Address of the access point.
    Bssid,
    /// Signal quality.
    Signal,
    /// Channel; the bands follow each other.
    Channel,
    /// Wi-Fi standard.
    Standard,
    /// Security.
    Security,
}

impl WifiColumn {
    /// All columns in the order they are shown.
    pub const ALL: [Self; 6] = [
        Self::Ssid,
        Self::Bssid,
        Self::Signal,
        Self::Channel,
        Self::Standard,
        Self::Security,
    ];

    /// Heading of the column.
    pub fn label(self) -> &'static str {
        match self {
            Self::Ssid => "SSID",
            Self::Bssid => "BSSID",
            Self::Signal => tr!("wifi-list.signal"),
            Self::Channel => tr!("common.channel"),
            Self::Standard => tr!("common.standard"),
            Self::Security => tr!("common.security"),
        }
    }

    /// Whether the first click on the heading orders downwards: for the
    /// signal the strongest comes first.
    const fn descends_first(self) -> bool {
        matches!(self, Self::Signal)
    }
}

/// A line of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiRow {
    /// Which access point on which adapter.
    pub key: AccessPointKey,
    /// Name of the network, `(hidden)` without one.
    pub ssid: String,
    /// Address of the access point.
    pub bssid: String,
    /// Signal quality in percent, for a bar.
    pub quality: u8,
    /// Signal as text, e.g. `82 % (-58 dBm)`.
    pub signal: String,
    /// Channel and band, e.g. `36 (5 GHz)`.
    pub channel: String,
    /// Standard, e.g. `Wi-Fi 6 (802.11ax)`.
    pub standard: String,
    /// Security with the ciphers, e.g. `WPA2-Personal (CCMP)`.
    pub security: String,
    /// Description of the user.
    pub description: String,
    /// Color the user marked the access point with.
    pub color: Option<MarkColor>,
    /// Whether the adapter is connected to it.
    pub connected: bool,
    /// Whether the line is selected.
    pub selected: bool,
}

/// The ways into a network in one short text: ways of the same kind share
/// its name, e.g. `WPA2/WPA3-Personal`.
fn short_protocols(protocols: &[Protocol]) -> String {
    let names: Vec<String> = protocols.iter().map(ToString::to_string).collect();
    for kind in ["-Personal", "-Enterprise"] {
        let versions: Vec<&str> = names
            .iter()
            .filter_map(|name| name.strip_suffix(kind))
            .collect();
        if versions.len() == names.len() && versions.len() > 1 {
            return format!("{}{kind}", versions.join("/"));
        }
    }
    names.join(", ")
}

/// State behind the list of access points.
#[derive(Debug, Clone, PartialEq)]
pub struct WifiList {
    access_points: Vec<AccessPoint>,
    loaded: bool,
    scanning: bool,
    error: Option<ScanError>,
    notes: Notes,
    save_error: Option<String>,
    search: String,
    sort: WifiColumn,
    descending: bool,
    selected: Option<AccessPointKey>,
}

impl Default for WifiList {
    fn default() -> Self {
        Self::new(Notes::default())
    }
}

impl WifiList {
    /// An empty list, waiting for the first scan, with the saved notes of
    /// the user.
    pub fn new(notes: Notes) -> Self {
        Self {
            access_points: Vec::new(),
            loaded: false,
            scanning: false,
            error: None,
            notes,
            save_error: None,
            search: String::new(),
            sort: WifiColumn::Signal,
            descending: true,
            selected: None,
        }
    }

    /// Notes that a scan starts. Returns `false` if one is running already.
    pub fn start_scan(&mut self) -> bool {
        !std::mem::replace(&mut self.scanning, true)
    }

    /// Whether a scan is running.
    pub fn is_scanning(&self) -> bool {
        self.scanning
    }

    /// Takes the result of a scan. After an error the list is empty: access
    /// points of an earlier scan would pass for current ones.
    pub fn set_result(&mut self, result: Result<Vec<AccessPoint>, ScanError>) {
        self.scanning = false;
        self.loaded = true;
        match result {
            Ok(mut access_points) => {
                sort_by_signal(&mut access_points);
                self.access_points = access_points;
                self.error = None;
            }
            Err(error) => {
                self.access_points.clear();
                self.error = Some(error);
            }
        }
    }

    /// Shows what the system knows from its last scan while a new scan
    /// runs. Fills only a list that is still empty; an error is left to
    /// the scan.
    pub fn set_known(&mut self, result: Result<Vec<AccessPoint>, ScanError>) {
        if let Ok(mut access_points) = result
            && self.access_points.is_empty()
            && !access_points.is_empty()
        {
            sort_by_signal(&mut access_points);
            self.access_points = access_points;
            self.loaded = true;
            self.error = None;
        }
    }

    /// Takes a reading without a scan, asked for after connecting to show
    /// the access point in use. Right after connecting the system may know
    /// no access points for a moment; an empty reading or an error leaves
    /// the list as it is.
    pub fn set_reading(&mut self, result: Result<Vec<AccessPoint>, ScanError>) {
        if let Ok(mut access_points) = result
            && !access_points.is_empty()
        {
            sort_by_signal(&mut access_points);
            self.access_points = access_points;
            self.loaded = true;
            self.error = None;
        }
    }

    /// All access points of the last scan.
    pub fn access_points(&self) -> &[AccessPoint] {
        &self.access_points
    }

    /// Why the last scan failed.
    pub fn error(&self) -> Option<&ScanError> {
        self.error.as_ref()
    }

    /// Whether the list offers to open the location settings of Windows.
    pub fn offers_location_settings(&self) -> bool {
        self.error == Some(ScanError::LocationDenied)
    }

    /// The search text.
    pub fn search(&self) -> &str {
        &self.search
    }

    /// Sets the search text. Every word of it must occur in a line, case
    /// ignored.
    pub fn set_search(&mut self, text: &str) {
        text.trim().clone_into(&mut self.search);
    }

    /// The column the list is ordered by and whether downwards.
    pub fn sort(&self) -> (WifiColumn, bool) {
        (self.sort, self.descending)
    }

    /// A click on a heading: orders by this column, a second click turns
    /// the order around.
    pub fn sort_by(&mut self, column: WifiColumn) {
        if self.sort == column {
            self.descending = !self.descending;
        } else {
            self.sort = column;
            self.descending = column.descends_first();
        }
    }

    fn description(&self, access_point: &AccessPoint) -> &str {
        self.notes
            .get(access_point.bssid)
            .map_or("", |note| note.description.as_str())
    }

    fn matches(&self, access_point: &AccessPoint) -> bool {
        if self.search.is_empty() {
            return true;
        }
        let mut text = wifi::columns(access_point, self.notes.get(access_point.bssid)).join("\n");
        if access_point.connected {
            text.push('\n');
            text.push_str(tr!("common.connected-lower"));
        }
        let text = text.to_lowercase();
        self.search
            .to_lowercase()
            .split_whitespace()
            .all(|word| text.contains(word))
    }

    fn compare(&self, a: &AccessPoint, b: &AccessPoint) -> Ordering {
        let text = |a: &str, b: &str| a.to_lowercase().cmp(&b.to_lowercase());
        match self.sort {
            WifiColumn::Ssid => text(&a.ssid, &b.ssid),
            WifiColumn::Bssid => a.bssid.cmp(&b.bssid),
            WifiColumn::Signal => a
                .signal_quality
                .cmp(&b.signal_quality)
                .then_with(|| a.rssi_dbm.cmp(&b.rssi_dbm)),
            WifiColumn::Channel => a.frequency_khz.cmp(&b.frequency_khz),
            WifiColumn::Standard => a.standard.cmp(&b.standard),
            WifiColumn::Security => a.security.protocols.cmp(&b.security.protocols),
        }
    }

    /// The access points to show: those the search finds, in the chosen
    /// order. Equal ones keep the order strongest signal first.
    fn shown(&self) -> Vec<&AccessPoint> {
        let mut shown: Vec<&AccessPoint> = self
            .access_points
            .iter()
            .filter(|access_point| self.matches(access_point))
            .collect();
        shown.sort_by(|a, b| {
            let order = self.compare(a, b);
            if self.descending {
                order.reverse()
            } else {
                order
            }
        });
        shown
    }

    /// The lines to show.
    pub fn rows(&self) -> Vec<WifiRow> {
        self.shown()
            .into_iter()
            .map(|access_point| {
                let key = (access_point.interface, access_point.bssid);
                let note = self.notes.get(access_point.bssid);
                let channel = match (access_point.channel(), access_point.band()) {
                    (Some(channel), Some(band)) => format!("{channel} ({band})"),
                    (None, Some(band)) => band.to_string(),
                    _ => format!("{} MHz", access_point.frequency_khz / 1000),
                };
                let ciphers = access_point.security.cipher_text();
                let protocols = short_protocols(&access_point.security.protocols);
                let security = if ciphers.is_empty() {
                    protocols
                } else {
                    format!("{protocols} ({ciphers})")
                };
                WifiRow {
                    key,
                    ssid: access_point.ssid_text().to_owned(),
                    bssid: access_point.bssid.to_string(),
                    quality: access_point.signal_quality,
                    signal: access_point.signal_text(),
                    channel,
                    standard: access_point.standard_text().to_owned(),
                    security,
                    description: note
                        .map(|note| note.description.clone())
                        .unwrap_or_default(),
                    color: note.and_then(|note| note.color),
                    connected: access_point.connected,
                    selected: self.selected == Some(key),
                }
            })
            .collect()
    }

    /// How many access points are shown, e.g. `3 of 12 access points`.
    pub fn count_label(&self) -> String {
        let all = self.access_points.len();
        let shown = self.shown().len();
        let unit = if all == 1 {
            tr!("wifi-list.access-point")
        } else {
            tr!("wifi-list.access-points")
        };
        if shown == all {
            format!("{all} {unit}")
        } else {
            tr!("wifi-list.of", shown, all, unit)
        }
    }

    /// Selects a line; a click on the selected line removes the selection.
    pub fn select(&mut self, key: AccessPointKey) {
        self.selected = (self.selected != Some(key)).then_some(key);
    }

    /// The selected access point, if the last scan found it and the search
    /// shows it.
    pub fn selected(&self) -> Option<&AccessPoint> {
        let key = self.selected?;
        self.shown()
            .into_iter()
            .find(|access_point| (access_point.interface, access_point.bssid) == key)
    }

    /// Description and color of the selected access point.
    pub fn selected_note(&self) -> Option<(&str, Option<MarkColor>)> {
        let selected = self.selected()?;
        Some((
            self.description(selected),
            self.notes.get(selected.bssid).and_then(|note| note.color),
        ))
    }

    /// Sets the description of the selected access point. Returns the notes
    /// to save, or `None` if nothing changed.
    pub fn set_description(&mut self, description: &str) -> Option<&Notes> {
        let bssid = self.selected()?.bssid;
        self.notes
            .set_description(bssid, description.trim())
            .then_some(&self.notes)
    }

    /// Sets or removes the color of the selected access point. Returns the
    /// notes to save, or `None` if nothing changed.
    pub fn set_color(&mut self, color: Option<MarkColor>) -> Option<&Notes> {
        let bssid = self.selected()?.bssid;
        self.notes.set_color(bssid, color).then_some(&self.notes)
    }

    /// The notes of the user, to save them.
    pub fn notes(&self) -> &Notes {
        &self.notes
    }

    /// Takes the result of saving the notes.
    pub fn notes_saved(&mut self, result: Result<(), String>) {
        self.save_error = result
            .err()
            .map(|error| tr!("wifi-list.the-notes-were-not-saved", error));
    }

    /// Text for the clipboard, with tabs between the values: the selected
    /// line, without a selection all lines shown. `None` if there is none.
    pub fn copy_text(&self) -> Option<String> {
        let shown = match self.selected() {
            Some(selected) => vec![selected],
            None => self.shown(),
        };
        if shown.is_empty() {
            return None;
        }
        let rows: Vec<_> = shown
            .into_iter()
            .map(|access_point| wifi::columns(access_point, self.notes.get(access_point.bssid)))
            .collect();
        Some(wifi::tab_separated(&rows))
    }

    /// The lines shown as the text of a file and their number. `None` if
    /// there is none.
    pub fn export_text(&self, format: ExportFormat) -> Option<(String, usize)> {
        let shown: Vec<AccessPoint> = self.shown().into_iter().cloned().collect();
        (!shown.is_empty()).then(|| (wifi::export(&shown, &self.notes, format), shown.len()))
    }

    /// Message instead of or below the list: scanning, error or empty
    /// list.
    pub fn message(&self) -> Option<String> {
        if let Some(error) = &self.save_error {
            return Some(error.clone());
        }
        if let Some(error) = &self.error {
            return Some(error.to_string());
        }
        if !self.loaded {
            return Some(tr!("wifi-list.scanning-for-access-points").to_owned());
        }
        if self.access_points.is_empty() {
            return Some(tr!("wifi-list.no-access-points-found").to_owned());
        }
        if self.shown().is_empty() {
            return Some(tr!("wifi-list.no-access-point-matches-the").to_owned());
        }
        None
    }

    /// Whether the message is an error.
    pub fn has_error(&self) -> bool {
        self.error.is_some() || self.save_error.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use netmorph_core::wifi::{Security, Standard};

    const LAN_A: &str = "2b3c4d5e-0000-4000-8000-000000000001";
    const LAN_B: &str = "3c4d5e6f-0000-4000-8000-000000000001";

    fn point(ssid: &str, last_byte: u8, quality: u8, mhz: u32) -> AccessPoint {
        AccessPoint {
            interface: LAN_A.parse().unwrap(),
            ssid: ssid.to_owned(),
            bssid: MacAddress::new([0, 0x11, 0x22, 0x33, 0x44, last_byte]),
            signal_quality: quality,
            rssi_dbm: i32::from(quality) / 2 - 100,
            frequency_khz: mhz * 1000,
            standard: Standard::Ax,
            security: Security::of_beacon(false, &[]),
            connected: false,
        }
    }

    fn sample() -> Vec<AccessPoint> {
        let mut office = point("Office", 2, 90, 5180);
        office.connected = true;
        vec![
            point("plant", 1, 40, 2412),
            office,
            point("", 3, 60, 5955),
            point("Plant", 4, 70, 2437),
        ]
    }

    fn list() -> WifiList {
        let mut list = WifiList::default();
        list.set_result(Ok(sample()));
        list
    }

    fn order(list: &WifiList) -> Vec<String> {
        list.rows()
            .iter()
            .map(|row| row.bssid[15..].to_owned())
            .collect()
    }

    #[test]
    fn list_waits_for_the_first_scan() {
        let mut list = WifiList::default();
        assert!(list.message().unwrap().starts_with("Scanning"));
        assert!(list.start_scan());
        assert!(!list.start_scan());
        assert!(list.is_scanning());
        list.set_result(Ok(Vec::new()));
        assert!(!list.is_scanning());
        assert_eq!(list.message().as_deref(), Some("No access points found."));
        assert_eq!(list.count_label(), "0 access points");
        list.set_result(Ok(sample()));
        assert_eq!(list.message(), None);
        assert_eq!(list.count_label(), "4 access points");
    }

    #[test]
    fn known_access_points_bridge_the_time_of_a_scan() {
        let mut list = WifiList::default();
        list.start_scan();
        list.set_known(Err(ScanError::LocationDenied));
        assert!(!list.has_error());
        list.set_known(Ok(Vec::new()));
        assert!(list.message().unwrap().starts_with("Scanning"));
        list.set_known(Ok(vec![point("plant", 1, 40, 2412)]));
        assert!(list.is_scanning());
        assert_eq!(list.message(), None);
        assert_eq!(list.rows().len(), 1);
        // A list that is shown is replaced only by the scan.
        list.set_known(Ok(sample()));
        assert_eq!(list.rows().len(), 1);
        list.set_result(Ok(sample()));
        assert_eq!(list.rows().len(), 4);
        assert!(!list.is_scanning());
    }

    #[test]
    fn a_reading_never_empties_the_list() {
        let mut list = list();
        list.set_reading(Ok(Vec::new()));
        assert_eq!(list.rows().len(), 4);
        list.set_reading(Err(ScanError::NoAdapter));
        assert_eq!(list.rows().len(), 4);
        assert!(!list.has_error());
        list.set_reading(Ok(vec![point("plant", 1, 40, 2412)]));
        assert_eq!(list.rows().len(), 1);
    }

    #[test]
    fn strongest_signal_is_first_until_a_heading_is_clicked() {
        let mut list = list();
        assert_eq!(list.sort(), (WifiColumn::Signal, true));
        assert_eq!(order(&list), ["02", "04", "03", "01"]);
        list.sort_by(WifiColumn::Signal);
        assert_eq!(order(&list), ["01", "03", "04", "02"]);
        // Names without regard to case; equal names keep the stronger
        // signal first.
        list.sort_by(WifiColumn::Ssid);
        assert_eq!(list.sort(), (WifiColumn::Ssid, false));
        assert_eq!(order(&list), ["03", "02", "04", "01"]);
        list.sort_by(WifiColumn::Channel);
        assert_eq!(order(&list), ["01", "04", "02", "03"]);
        list.sort_by(WifiColumn::Channel);
        assert_eq!(order(&list), ["03", "02", "04", "01"]);
        list.sort_by(WifiColumn::Bssid);
        assert_eq!(order(&list), ["01", "02", "03", "04"]);
    }

    #[test]
    fn rows_show_the_values_of_an_access_point() {
        let list = list();
        let rows = list.rows();
        assert_eq!(rows[0].ssid, "Office");
        assert_eq!(rows[0].bssid, "00-11-22-33-44-02");
        assert_eq!(rows[0].signal, "90 % (-55 dBm)");
        assert_eq!(rows[0].channel, "36 (5 GHz)");
        assert_eq!(rows[0].standard, "Wi-Fi 6 (802.11ax)");
        assert_eq!(rows[0].security, "Open");
        assert!(rows[0].connected);
        assert_eq!(rows[2].ssid, "(hidden)");
        assert_eq!(rows[2].channel, "1 (6 GHz)");
        assert_eq!(rows[2].standard, "Wi-Fi 6E (802.11ax)");

        let mut secured = point("Secured", 9, 50, 1_000);
        secured.security = Security::of_beacon(
            true,
            &[
                48, 20, 1, 0, 0, 0x0F, 0xAC, 4, 1, 0, 0, 0x0F, 0xAC, 4, 1, 0, 0, 0x0F, 0xAC, 8,
                0xC0, 0,
            ],
        );
        let mut list = WifiList::default();
        list.set_result(Ok(vec![secured]));
        assert_eq!(list.rows()[0].security, "WPA3-Personal (CCMP)");
        assert_eq!(list.rows()[0].channel, "1000 MHz");
    }

    #[test]
    fn ways_of_the_same_kind_are_shown_together() {
        use Protocol::{Open, Wpa2Enterprise, Wpa2Personal, Wpa3Personal, WpaPersonal};
        assert_eq!(short_protocols(&[Wpa2Personal]), "WPA2-Personal");
        assert_eq!(
            short_protocols(&[Wpa2Personal, Wpa3Personal]),
            "WPA2/WPA3-Personal"
        );
        assert_eq!(
            short_protocols(&[WpaPersonal, Wpa2Personal, Wpa3Personal]),
            "WPA/WPA2/WPA3-Personal"
        );
        assert_eq!(
            short_protocols(&[Wpa2Personal, Wpa2Enterprise]),
            "WPA2-Personal, WPA2-Enterprise"
        );
        assert_eq!(short_protocols(&[Open]), "Open");
    }

    #[test]
    fn search_needs_every_word_in_a_line() {
        let mut list = list();
        list.set_search("  PLANT ");
        assert_eq!(order(&list), ["04", "01"]);
        assert_eq!(list.count_label(), "2 of 4 access points");
        list.set_search("plant 2.4 44-01");
        assert_eq!(order(&list), ["01"]);
        list.set_search("connected");
        assert_eq!(order(&list), ["02"]);
        list.set_search("wi-fi 6e");
        assert_eq!(order(&list), ["03"]);
        list.set_search("nothing");
        assert!(list.rows().is_empty());
        assert_eq!(
            list.message().as_deref(),
            Some("No access point matches the search.")
        );
        list.set_search("");
        assert_eq!(list.rows().len(), 4);
    }

    #[test]
    fn notes_belong_to_the_selected_access_point() {
        let mut list = list();
        assert_eq!(list.set_description("nobody"), None);
        let key = list.rows()[1].key;
        list.select(key);
        assert!(list.rows()[1].selected);
        assert_eq!(list.selected_note(), Some(("", None)));

        let saved = list.set_description("  Hall 3 ").cloned().unwrap();
        assert_eq!(saved.get(key.1).unwrap().description, "Hall 3");
        assert_eq!(list.set_description("Hall 3"), None);
        assert!(list.set_color(Some(MarkColor::Blue)).is_some());
        assert_eq!(list.set_color(Some(MarkColor::Blue)), None);
        assert_eq!(
            list.selected_note(),
            Some(("Hall 3", Some(MarkColor::Blue)))
        );
        let row = &list.rows()[1];
        assert_eq!(row.description, "Hall 3");
        assert_eq!(row.color, Some(MarkColor::Blue));

        // The description is searched.
        list.set_search("hall");
        assert_eq!(order(&list), ["04"]);
        list.set_search("");

        // A second click removes the selection.
        list.select(key);
        assert_eq!(list.selected(), None);
        assert_eq!(list.set_color(None), None);
    }

    #[test]
    fn notes_come_from_the_saved_file_and_fit_every_adapter() {
        let mut notes = Notes::default();
        let bssid = MacAddress::new([0, 0x11, 0x22, 0x33, 0x44, 1]);
        notes.set_description(bssid, "Gate");
        let mut list = WifiList::new(notes);
        let mut second = point("plant", 1, 35, 2412);
        second.interface = LAN_B.parse().unwrap();
        list.set_result(Ok(vec![point("plant", 1, 40, 2412), second]));
        let rows = list.rows();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row.description == "Gate"));
        list.select(rows[1].key);
        let rows = list.rows();
        assert!(!rows[0].selected);
        assert!(rows[1].selected);
    }

    #[test]
    fn selection_survives_a_scan_but_hides_with_the_access_point() {
        let mut list = list();
        let key = list.rows()[0].key;
        list.select(key);
        list.set_result(Ok(sample()));
        assert_eq!(list.selected().unwrap().ssid, "Office");
        list.set_search("plant");
        assert_eq!(list.selected(), None);
        list.set_search("");
        list.set_result(Ok(vec![point("plant", 1, 40, 2412)]));
        assert_eq!(list.selected(), None);
        list.set_result(Ok(sample()));
        assert!(list.selected().is_some());
    }

    #[test]
    fn copy_takes_the_selection_or_all_lines_shown() {
        let mut list = list();
        let text = list.copy_text().unwrap();
        assert_eq!(text.split("\r\n").count(), 6);
        assert!(text.starts_with("SSID\tBSSID\t"));
        list.set_search("plant");
        assert_eq!(list.copy_text().unwrap().split("\r\n").count(), 4);
        let key = list.rows()[0].key;
        list.select(key);
        let text = list.copy_text().unwrap();
        let lines: Vec<&str> = text.split("\r\n").collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[1].starts_with("Plant\t00-11-22-33-44-04\t70\t"));
        list.set_search("nothing");
        assert_eq!(list.copy_text(), None);
    }

    #[test]
    fn export_holds_the_lines_shown_in_their_order() {
        let mut list = list();
        list.set_search("plant");
        list.sort_by(WifiColumn::Signal);
        let (text, count) = list.export_text(ExportFormat::Text).unwrap();
        assert_eq!(count, 2);
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[1].starts_with("plant"));
        assert!(lines[2].starts_with("Plant"));
        let (csv, _) = list.export_text(ExportFormat::Csv).unwrap();
        assert!(csv.starts_with("\u{feff}SSID,"));
        list.set_search("nothing");
        assert_eq!(list.export_text(ExportFormat::Html), None);
    }

    #[test]
    fn errors_empty_the_list_and_offer_help() {
        let mut list = list();
        list.set_result(Err(ScanError::LocationDenied));
        assert!(list.rows().is_empty());
        assert!(list.has_error());
        assert!(list.offers_location_settings());
        assert!(list.message().unwrap().contains("Location"));
        list.set_result(Err(ScanError::ServiceNotRunning));
        assert!(!list.offers_location_settings());
        assert!(list.message().unwrap().contains("WLAN AutoConfig"));
        assert_eq!(list.error(), Some(&ScanError::ServiceNotRunning));
        list.set_result(Ok(sample()));
        assert!(!list.has_error());
        assert_eq!(list.access_points().len(), 4);

        list.notes_saved(Err("access denied".to_owned()));
        assert!(list.message().unwrap().contains("access denied"));
        assert!(list.has_error());
        list.notes_saved(Ok(()));
        assert_eq!(list.message(), None);
    }
}
