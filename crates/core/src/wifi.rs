// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Wi-Fi access points in range: what a scan reports about each of them,
//! the notes of the user and the export of the list.
//!
//! The operating system delivers the raw values of a beacon; channel, band,
//! standard and security are worked out here, so that this is tested
//! without a radio. Details in `docs/wifi.md#scan-and-network-list`.

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::path::Path;

use serde_json::{Map, Value};

use crate::adapter::{AdapterId, MacAddress};

/// Frequency band of an access point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Band {
    /// 2.4 GHz.
    Ghz2_4,
    /// 5 GHz.
    Ghz5,
    /// 6 GHz.
    Ghz6,
}

impl Band {
    /// The band of a center frequency in MHz, `None` outside the Wi-Fi
    /// bands.
    pub fn of_mhz(mhz: u32) -> Option<Self> {
        match mhz {
            2401..=2495 => Some(Self::Ghz2_4),
            5150..=5895 => Some(Self::Ghz5),
            5925..=7125 => Some(Self::Ghz6),
            _ => None,
        }
    }
}

impl fmt::Display for Band {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Ghz2_4 => "2.4 GHz",
            Self::Ghz5 => "5 GHz",
            Self::Ghz6 => "6 GHz",
        })
    }
}

/// The channel number of a center frequency in MHz, `None` if the frequency
/// is no channel of a Wi-Fi band.
pub fn channel_of_mhz(mhz: u32) -> Option<u32> {
    match Band::of_mhz(mhz)? {
        Band::Ghz2_4 if mhz == 2484 => Some(14),
        Band::Ghz2_4 => step(mhz, 2407).filter(|channel| (1..=13).contains(channel)),
        Band::Ghz5 => step(mhz, 5000),
        Band::Ghz6 if mhz == 5935 => Some(2),
        Band::Ghz6 => step(mhz, 5950),
    }
}

/// Channel of a band whose channels lie 5 MHz apart above `base`.
fn step(mhz: u32, base: u32) -> Option<u32> {
    let offset = mhz.checked_sub(base)?;
    (offset > 0 && offset.is_multiple_of(5)).then_some(offset / 5)
}

/// The newest Wi-Fi standard an access point announces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Standard {
    /// 802.11a, b or g: none of the newer capabilities is announced.
    Legacy,
    /// 802.11n, Wi-Fi 4.
    N,
    /// 802.11ac, Wi-Fi 5.
    Ac,
    /// 802.11ax, Wi-Fi 6, in the 6 GHz band Wi-Fi 6E.
    Ax,
    /// 802.11be, Wi-Fi 7.
    Be,
}

impl Standard {
    /// The standard the information elements of a beacon announce.
    pub fn of_elements(elements: &[u8]) -> Self {
        let mut standard = Self::Legacy;
        for (id, data) in Elements(elements) {
            let found = match (id, data.first()) {
                (ELEMENT_HT_CAPABILITIES, _) => Self::N,
                (ELEMENT_VHT_CAPABILITIES, _) => Self::Ac,
                (ELEMENT_EXTENSION, Some(&EXTENSION_HE_CAPABILITIES)) => Self::Ax,
                (ELEMENT_EXTENSION, Some(&EXTENSION_EHT_CAPABILITIES)) => Self::Be,
                _ => continue,
            };
            standard = standard.max(found);
        }
        standard
    }

    /// Name as shown, e.g. `Wi-Fi 6E (802.11ax)`; the band tells 802.11a
    /// from b/g and Wi-Fi 6 from 6E.
    pub fn label(self, band: Option<Band>) -> &'static str {
        match (self, band) {
            (Self::Legacy, Some(Band::Ghz2_4)) => "802.11b/g",
            (Self::Legacy, Some(_)) => "802.11a",
            (Self::Legacy, None) => "802.11",
            (Self::N, _) => "Wi-Fi 4 (802.11n)",
            (Self::Ac, _) => "Wi-Fi 5 (802.11ac)",
            (Self::Ax, Some(Band::Ghz6)) => "Wi-Fi 6E (802.11ax)",
            (Self::Ax, _) => "Wi-Fi 6 (802.11ax)",
            (Self::Be, _) => "Wi-Fi 7 (802.11be)",
        }
    }
}

/// A way an access point lets stations in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Protocol {
    /// No encryption.
    Open,
    /// Encryption without password (Opportunistic Wireless Encryption).
    Owe,
    /// WEP.
    Wep,
    /// WPA with a shared key.
    WpaPersonal,
    /// WPA with 802.1X.
    WpaEnterprise,
    /// WPA2 with a shared key.
    Wpa2Personal,
    /// WPA2 with 802.1X.
    Wpa2Enterprise,
    /// WPA3 with a password (SAE).
    Wpa3Personal,
    /// WPA3 with 802.1X.
    Wpa3Enterprise,
    /// WPA3 with 802.1X in 192-bit mode.
    Wpa3Enterprise192,
    /// A key management this program does not know.
    Unknown,
}

impl fmt::Display for Protocol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Open => "Open",
            Self::Owe => "OWE",
            Self::Wep => "WEP",
            Self::WpaPersonal => "WPA-Personal",
            Self::WpaEnterprise => "WPA-Enterprise",
            Self::Wpa2Personal => "WPA2-Personal",
            Self::Wpa2Enterprise => "WPA2-Enterprise",
            Self::Wpa3Personal => "WPA3-Personal",
            Self::Wpa3Enterprise => "WPA3-Enterprise",
            Self::Wpa3Enterprise192 => "WPA3-Enterprise 192-bit",
            Self::Unknown => "Unknown",
        })
    }
}

/// A cipher for the data between station and access point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Cipher {
    /// WEP with a 40 bit key.
    Wep40,
    /// WEP with a 104 bit key.
    Wep104,
    /// TKIP.
    Tkip,
    /// CCMP with a 128 bit key (AES).
    Ccmp,
    /// GCMP with a 128 bit key.
    Gcmp,
    /// CCMP with a 256 bit key.
    Ccmp256,
    /// GCMP with a 256 bit key.
    Gcmp256,
    /// A cipher this program does not know.
    Unknown,
}

impl Cipher {
    /// The cipher of a suite type of the standard, `None` for types that
    /// are no cipher for data, such as "use the group cipher".
    fn of_suite_type(suite_type: u8) -> Option<Self> {
        match suite_type {
            0 | 6 | 7 | 11..=13 => None,
            1 => Some(Self::Wep40),
            2 => Some(Self::Tkip),
            4 => Some(Self::Ccmp),
            5 => Some(Self::Wep104),
            8 => Some(Self::Gcmp),
            9 => Some(Self::Gcmp256),
            10 => Some(Self::Ccmp256),
            _ => Some(Self::Unknown),
        }
    }
}

impl fmt::Display for Cipher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Wep40 => "WEP-40",
            Self::Wep104 => "WEP-104",
            Self::Tkip => "TKIP",
            Self::Ccmp => "CCMP",
            Self::Gcmp => "GCMP",
            Self::Ccmp256 => "CCMP-256",
            Self::Gcmp256 => "GCMP-256",
            Self::Unknown => "Unknown",
        })
    }
}

/// How an access point secures its network.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Security {
    /// The ways in the access point offers, sorted, without doubles, never
    /// empty. An access point in a transition mode offers several.
    pub protocols: Vec<Protocol>,
    /// The ciphers for data it offers, sorted, without doubles. Empty for
    /// open networks and for WEP, whose key length a beacon does not tell.
    pub ciphers: Vec<Cipher>,
}

impl Security {
    /// The security a beacon announces: `privacy` is the bit of the same
    /// name of its capabilities, `elements` are its information elements.
    pub fn of_beacon(privacy: bool, elements: &[u8]) -> Self {
        let mut protocols = Vec::new();
        let mut ciphers = Vec::new();
        for (id, data) in Elements(elements) {
            if id == ELEMENT_RSN {
                read_rsn(data, &mut protocols, &mut ciphers);
            } else if id == ELEMENT_VENDOR
                && let Some(body) = data.strip_prefix(&WPA_ELEMENT)
            {
                read_wpa(body, &mut protocols, &mut ciphers);
            }
        }
        if protocols.is_empty() {
            protocols.push(if privacy {
                Protocol::Wep
            } else {
                Protocol::Open
            });
        }
        protocols.sort_unstable();
        protocols.dedup();
        ciphers.sort_unstable();
        ciphers.dedup();
        Self { protocols, ciphers }
    }

    /// The ways in as text, e.g. `WPA2-Personal, WPA3-Personal`.
    pub fn protocol_text(&self) -> String {
        join(&self.protocols)
    }

    /// The ciphers as text, e.g. `CCMP`, empty without any.
    pub fn cipher_text(&self) -> String {
        join(&self.ciphers)
    }
}

fn join<T: fmt::Display>(items: &[T]) -> String {
    items
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

/// IDs of the information elements read here.
const ELEMENT_HT_CAPABILITIES: u8 = 45;
const ELEMENT_RSN: u8 = 48;
const ELEMENT_VHT_CAPABILITIES: u8 = 191;
const ELEMENT_VENDOR: u8 = 221;
const ELEMENT_EXTENSION: u8 = 255;

/// Extension IDs, the first byte of an element with [`ELEMENT_EXTENSION`].
const EXTENSION_HE_CAPABILITIES: u8 = 35;
const EXTENSION_EHT_CAPABILITIES: u8 = 108;

/// Start of the vendor element of WPA: OUI of Microsoft, type 1.
const WPA_ELEMENT: [u8; 4] = [0x00, 0x50, 0xF2, 0x01];

/// OUI of the suites of the standard in an RSN element.
const RSN_OUI: [u8; 3] = [0x00, 0x0F, 0xAC];

/// OUI of the suites in the vendor element of WPA.
const WPA_OUI: [u8; 3] = [0x00, 0x50, 0xF2];

/// Bit "management frame protection required" of the RSN capabilities.
const RSN_MFP_REQUIRED: u16 = 0x0040;

/// The information elements of a beacon as pairs of ID and content. Ends at
/// the first element that is cut off.
struct Elements<'a>(&'a [u8]);

impl<'a> Iterator for Elements<'a> {
    type Item = (u8, &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        let (&[id, length], rest) = self.0.split_first_chunk::<2>()?;
        let (data, rest) = rest.split_at_checked(usize::from(length))?;
        self.0 = rest;
        Some((id, data))
    }
}

/// Reads fields from the front of an element.
struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn u16(&mut self) -> Option<u16> {
        let (bytes, rest) = self.0.split_first_chunk::<2>()?;
        self.0 = rest;
        Some(u16::from_le_bytes(*bytes))
    }

    /// A suite selector: OUI and type.
    fn suite(&mut self) -> Option<([u8; 3], u8)> {
        let (&[a, b, c, suite_type], rest) = self.0.split_first_chunk::<4>()?;
        self.0 = rest;
        Some(([a, b, c], suite_type))
    }

    /// A counted list of suite selectors. A list that is cut off gives the
    /// suites that are complete.
    fn suites(&mut self) -> Vec<([u8; 3], u8)> {
        let count = self.u16().unwrap_or(0);
        (0..count).map_while(|_| self.suite()).collect()
    }
}

/// Reads an RSN element (WPA2 and WPA3).
fn read_rsn(data: &[u8], protocols: &mut Vec<Protocol>, ciphers: &mut Vec<Cipher>) {
    let mut reader = Reader(data);
    if reader.u16() != Some(1) {
        return;
    }
    // Without the optional fields the defaults of the standard apply: CCMP
    // and 802.1X.
    let Some(_group) = reader.suite() else {
        protocols.push(Protocol::Wpa2Enterprise);
        ciphers.push(Cipher::Ccmp);
        return;
    };
    let pairwise = reader.suites();
    let key_management = reader.suites();
    let mfp_required = reader
        .u16()
        .is_some_and(|capabilities| capabilities & RSN_MFP_REQUIRED != 0);
    if pairwise.is_empty() {
        ciphers.push(Cipher::Ccmp);
    }
    for (oui, suite_type) in pairwise {
        if oui != RSN_OUI {
            ciphers.push(Cipher::Unknown);
        } else if let Some(cipher) = Cipher::of_suite_type(suite_type) {
            ciphers.push(cipher);
        }
    }
    if key_management.is_empty() {
        protocols.push(Protocol::Wpa2Enterprise);
    }
    for (oui, suite_type) in key_management {
        protocols.push(match (oui == RSN_OUI, suite_type) {
            // 802.1X, with fast transition.
            (true, 1 | 3) => Protocol::Wpa2Enterprise,
            // 802.1X with SHA-256: WPA3 if protected management frames are
            // required, else WPA2 with optional protection.
            (true, 5) if mfp_required => Protocol::Wpa3Enterprise,
            (true, 5) => Protocol::Wpa2Enterprise,
            // Shared key, with fast transition, with SHA-256.
            (true, 2 | 4 | 6) => Protocol::Wpa2Personal,
            // SAE, with fast transition, with a hash chosen by the group.
            (true, 8 | 9 | 24 | 25) => Protocol::Wpa3Personal,
            // Suite B.
            (true, 11) => Protocol::Wpa3Enterprise,
            // Suite B 192 bit, with fast transition.
            (true, 12 | 13) => Protocol::Wpa3Enterprise192,
            (true, 18) => Protocol::Owe,
            _ => Protocol::Unknown,
        });
    }
}

/// Reads the vendor element of WPA after its OUI and type.
fn read_wpa(data: &[u8], protocols: &mut Vec<Protocol>, ciphers: &mut Vec<Cipher>) {
    let mut reader = Reader(data);
    if reader.u16() != Some(1) {
        return;
    }
    // Without the optional fields the defaults of WPA apply: TKIP and
    // 802.1X.
    let Some(_group) = reader.suite() else {
        protocols.push(Protocol::WpaEnterprise);
        ciphers.push(Cipher::Tkip);
        return;
    };
    let pairwise = reader.suites();
    let key_management = reader.suites();
    if pairwise.is_empty() {
        ciphers.push(Cipher::Tkip);
    }
    for (oui, suite_type) in pairwise {
        if oui != WPA_OUI {
            ciphers.push(Cipher::Unknown);
        } else if let Some(cipher) = Cipher::of_suite_type(suite_type) {
            ciphers.push(cipher);
        }
    }
    if key_management.is_empty() {
        protocols.push(Protocol::WpaEnterprise);
    }
    for (oui, suite_type) in key_management {
        protocols.push(match (oui == WPA_OUI, suite_type) {
            (true, 1) => Protocol::WpaEnterprise,
            (true, 2) => Protocol::WpaPersonal,
            _ => Protocol::Unknown,
        });
    }
}

/// An access point a Wi-Fi adapter received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessPoint {
    /// The adapter that received it.
    pub interface: AdapterId,
    /// Name of the network. Empty if the access point hides it. Bytes that
    /// are not UTF-8 are replaced.
    pub ssid: String,
    /// MAC address of the access point.
    pub bssid: MacAddress,
    /// Signal quality in percent, 0 to 100.
    pub signal_quality: u8,
    /// Received signal strength in dBm.
    pub rssi_dbm: i32,
    /// Center frequency of the channel in kHz.
    pub frequency_khz: u32,
    /// The newest standard it announces.
    pub standard: Standard,
    /// How it secures the network.
    pub security: Security,
    /// Whether the adapter is connected to it.
    pub connected: bool,
}

impl AccessPoint {
    /// Name of the network as shown, `(hidden)` without one.
    pub fn ssid_text(&self) -> &str {
        if self.ssid.is_empty() {
            "(hidden)"
        } else {
            &self.ssid
        }
    }

    /// Band of the channel, `None` for a frequency outside the Wi-Fi bands.
    pub fn band(&self) -> Option<Band> {
        Band::of_mhz(self.frequency_khz / 1000)
    }

    /// Number of the channel, `None` for a frequency that is no channel.
    pub fn channel(&self) -> Option<u32> {
        channel_of_mhz(self.frequency_khz / 1000)
    }

    /// Name of the standard as shown.
    pub fn standard_text(&self) -> &'static str {
        self.standard.label(self.band())
    }

    /// Signal as shown, e.g. `82 % (-58 dBm)`.
    pub fn signal_text(&self) -> String {
        format!("{} % ({} dBm)", self.signal_quality, self.rssi_dbm)
    }
}

/// Sorts access points for a first display: strongest signal first, then by
/// name and address.
pub fn sort_by_signal(access_points: &mut [AccessPoint]) {
    access_points.sort_by(|a, b| {
        b.signal_quality
            .cmp(&a.signal_quality)
            .then_with(|| b.rssi_dbm.cmp(&a.rssi_dbm))
            .then_with(|| a.ssid.cmp(&b.ssid))
            .then_with(|| a.bssid.cmp(&b.bssid))
    });
}

/// Why the access points cannot be listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanError {
    /// The service WLAN AutoConfig (`WlanSvc`) does not run.
    ServiceNotRunning,
    /// Windows denies the access: since Windows 11 24H2 a program needs the
    /// location permission to see access points.
    LocationDenied,
    /// The computer has no Wi-Fi adapter, or Wi-Fi is not installed.
    NoAdapter,
    /// Any other error, as text.
    Other(String),
}

impl fmt::Display for ScanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ServiceNotRunning => f.write_str(
                "The Windows service \"WLAN AutoConfig\" (WlanSvc) is not running. \
                 Start it to see the access points.",
            ),
            Self::LocationDenied => f.write_str(
                "Windows does not let netmorph see the access points. Turn on \
                 \"Location services\" and \"Let desktop apps access your location\" \
                 in the Windows settings under Privacy & security, Location.",
            ),
            Self::NoAdapter => f.write_str("This computer has no Wi-Fi adapter."),
            Self::Other(text) => f.write_str(text),
        }
    }
}

impl std::error::Error for ScanError {}

/// A color the user marks an access point with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MarkColor {
    /// Red.
    Red,
    /// Orange.
    Orange,
    /// Yellow.
    Yellow,
    /// Green.
    Green,
    /// Blue.
    Blue,
    /// Purple.
    Purple,
}

impl MarkColor {
    /// All colors in the order they are offered.
    pub const ALL: [Self; 6] = [
        Self::Red,
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Blue,
        Self::Purple,
    ];

    /// Name in the notes file and as shown.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Red => "red",
            Self::Orange => "orange",
            Self::Yellow => "yellow",
            Self::Green => "green",
            Self::Blue => "blue",
            Self::Purple => "purple",
        }
    }

    /// The color with the given name.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|color| color.name() == name)
    }

    /// Red, green and blue of the color. Shown mixed with the background,
    /// so that text stays readable on it.
    pub const fn rgb(self) -> (u8, u8, u8) {
        match self {
            Self::Red => (0xE5, 0x48, 0x4D),
            Self::Orange => (0xF7, 0x6B, 0x15),
            Self::Yellow => (0xE2, 0xB1, 0x0B),
            Self::Green => (0x30, 0xA4, 0x6C),
            Self::Blue => (0x3E, 0x82, 0xF7),
            Self::Purple => (0x8E, 0x4E, 0xC6),
        }
    }
}

/// What the user noted about an access point.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Note {
    /// Free text, e.g. where the access point hangs.
    pub description: String,
    /// Color of its line.
    pub color: Option<MarkColor>,
}

impl Note {
    fn is_empty(&self) -> bool {
        self.description.is_empty() && self.color.is_none()
    }
}

/// Name of the property with the notes, an object with the address of the
/// access point as key.
const ACCESS_POINTS: &str = "accessPoints";
const DESCRIPTION: &str = "description";
const COLOR: &str = "color";

/// Most characters of a description.
pub const MAX_DESCRIPTION_LEN: usize = 200;

/// The notes of a user about access points, by their address.
///
/// The file is read leniently like the preferences: entries that cannot be
/// read are left out, unknown properties of a newer program are kept.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Notes {
    notes: BTreeMap<MacAddress, Note>,
    /// Properties this program does not know, kept for a newer one.
    other: Map<String, Value>,
}

impl Notes {
    /// The note about an access point, if there is one.
    pub fn get(&self, bssid: MacAddress) -> Option<&Note> {
        self.notes.get(&bssid)
    }

    /// Number of access points with a note.
    pub fn len(&self) -> usize {
        self.notes.len()
    }

    /// Whether there is no note.
    pub fn is_empty(&self) -> bool {
        self.notes.is_empty()
    }

    /// Sets the description of an access point, shortened to
    /// [`MAX_DESCRIPTION_LEN`] characters. Returns whether this changed
    /// anything.
    pub fn set_description(&mut self, bssid: MacAddress, description: &str) -> bool {
        let description: String = description
            .chars()
            .filter(|c| !c.is_control())
            .take(MAX_DESCRIPTION_LEN)
            .collect();
        self.change(bssid, |note| note.description = description)
    }

    /// Sets or removes the color of an access point. Returns whether this
    /// changed anything.
    pub fn set_color(&mut self, bssid: MacAddress, color: Option<MarkColor>) -> bool {
        self.change(bssid, |note| note.color = color)
    }

    fn change(&mut self, bssid: MacAddress, change: impl FnOnce(&mut Note)) -> bool {
        let before = self.notes.get(&bssid).cloned().unwrap_or_default();
        let mut note = before.clone();
        change(&mut note);
        if note == before {
            return false;
        }
        if note.is_empty() {
            self.notes.remove(&bssid);
        } else {
            self.notes.insert(bssid, note);
        }
        true
    }

    /// Reads the notes from JSON. Never fails: whatever cannot be read is
    /// left out.
    pub fn from_json(text: &str) -> Self {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let Ok(Value::Object(mut other)) = serde_json::from_str(text) else {
            return Self::default();
        };
        let mut notes = BTreeMap::new();
        if let Some(Value::Object(entries)) = other.remove(ACCESS_POINTS) {
            for (key, value) in entries {
                let Ok(bssid) = key.parse::<MacAddress>() else {
                    continue;
                };
                let note = Note {
                    description: value
                        .get(DESCRIPTION)
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    color: value
                        .get(COLOR)
                        .and_then(Value::as_str)
                        .and_then(MarkColor::from_name),
                };
                if !note.is_empty() {
                    notes.insert(bssid, note);
                }
            }
        }
        Self { notes, other }
    }

    /// Writes the notes as indented JSON with a final line break.
    pub fn to_json(&self) -> String {
        let mut root = self.other.clone();
        let entries: Map<String, Value> = self
            .notes
            .iter()
            .map(|(bssid, note)| {
                let mut entry = Map::new();
                if !note.description.is_empty() {
                    entry.insert(
                        DESCRIPTION.to_owned(),
                        Value::String(note.description.clone()),
                    );
                }
                if let Some(color) = note.color {
                    entry.insert(COLOR.to_owned(), Value::String(color.name().to_owned()));
                }
                (bssid.to_string(), Value::Object(entry))
            })
            .collect();
        root.insert(ACCESS_POINTS.to_owned(), Value::Object(entries));
        let mut text = serde_json::to_string_pretty(&Value::Object(root))
            .expect("a JSON tree can always be written");
        text.push('\n');
        text
    }

    /// Reads the notes file. A missing or unreadable file gives no notes.
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .map(|text| Self::from_json(&text))
            .unwrap_or_default()
    }

    /// Writes the notes file, creating its folder if needed. The file is
    /// replaced at once, so a crash leaves the old or the new content.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let mut temporary = path.as_os_str().to_owned();
        temporary.push(".tmp");
        std::fs::write(&temporary, self.to_json())?;
        std::fs::rename(&temporary, path)
    }
}

/// File format of an exported list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExportFormat {
    /// Comma separated values.
    Csv,
    /// An HTML page with a table.
    Html,
    /// Text in columns.
    Text,
}

impl ExportFormat {
    /// All formats in the order they are offered.
    pub const ALL: [Self; 3] = [Self::Csv, Self::Html, Self::Text];

    /// Extension of the file without dot.
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Html => "html",
            Self::Text => "txt",
        }
    }

    /// Name as shown.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Html => "HTML",
            Self::Text => "Text",
        }
    }

    /// The format of a file name by its extension, case ignored.
    pub fn of_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        match extension.as_str() {
            "csv" => Some(Self::Csv),
            "html" | "htm" => Some(Self::Html),
            "txt" => Some(Self::Text),
            _ => None,
        }
    }

    /// Name of the file an export is saved as by default.
    pub fn default_file_name(self) -> String {
        format!("access-points.{}", self.extension())
    }
}

/// Headings of the columns of a list, in the order of [`columns`].
pub const COLUMNS: [&str; 10] = [
    "SSID",
    "BSSID",
    "Signal %",
    "RSSI dBm",
    "Channel",
    "Band",
    "Standard",
    "Security",
    "Cipher",
    "Description",
];

/// The values of an access point for a list, in the order of [`COLUMNS`].
pub fn columns(access_point: &AccessPoint, note: Option<&Note>) -> [String; 10] {
    [
        access_point.ssid_text().to_owned(),
        access_point.bssid.to_string(),
        access_point.signal_quality.to_string(),
        access_point.rssi_dbm.to_string(),
        access_point
            .channel()
            .map(|channel| channel.to_string())
            .unwrap_or_default(),
        access_point
            .band()
            .map(|band| band.to_string())
            .unwrap_or_default(),
        access_point.standard_text().to_owned(),
        access_point.security.protocol_text(),
        access_point.security.cipher_text(),
        note.map(|note| note.description.clone())
            .unwrap_or_default(),
    ]
}

/// The list of access points as the text of a file. The notes give the
/// description and, in HTML, the color of a line.
pub fn export(access_points: &[AccessPoint], notes: &Notes, format: ExportFormat) -> String {
    let rows: Vec<(Option<MarkColor>, [String; 10])> = access_points
        .iter()
        .map(|access_point| {
            let note = notes.get(access_point.bssid);
            (
                note.and_then(|note| note.color),
                columns(access_point, note),
            )
        })
        .collect();
    match format {
        ExportFormat::Csv => csv(&rows),
        ExportFormat::Html => html(&rows),
        ExportFormat::Text => text_table(rows.iter().map(|(_, row)| row)),
    }
}

/// Lines of values separated by tabs with the headings first, for the
/// clipboard: spreadsheets take it as cells.
pub fn tab_separated<'a>(rows: impl IntoIterator<Item = &'a [String; 10]>) -> String {
    let mut text = COLUMNS.join("\t");
    text.push_str("\r\n");
    for row in rows {
        let cells: Vec<String> = row.iter().map(|cell| cell.replace('\t', " ")).collect();
        text.push_str(&cells.join("\t"));
        text.push_str("\r\n");
    }
    text
}

/// CSV after RFC 4180 with a byte order mark, so that spreadsheets read it
/// as UTF-8.
fn csv(rows: &[(Option<MarkColor>, [String; 10])]) -> String {
    fn line(text: &mut String, cells: impl Iterator<Item = impl AsRef<str>>) {
        for (index, cell) in cells.enumerate() {
            if index > 0 {
                text.push(',');
            }
            let cell = cell.as_ref();
            if cell.contains([',', '"', '\r', '\n']) {
                text.push('"');
                text.push_str(&cell.replace('"', "\"\""));
                text.push('"');
            } else {
                text.push_str(cell);
            }
        }
        text.push_str("\r\n");
    }
    let mut text = String::from("\u{feff}");
    line(&mut text, COLUMNS.iter());
    for (_, row) in rows {
        line(&mut text, row.iter());
    }
    text
}

fn html(rows: &[(Option<MarkColor>, [String; 10])]) -> String {
    fn escape(text: &str) -> String {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    }
    let mut text = String::from(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <title>Access points</title>\n<style>\n\
         body { font-family: sans-serif; }\n\
         table { border-collapse: collapse; }\n\
         th, td { border: 1px solid #999; padding: 2px 8px; text-align: left; }\n\
         </style>\n</head>\n<body>\n<table>\n<tr>",
    );
    for heading in COLUMNS {
        text.push_str(&format!("<th>{}</th>", escape(heading)));
    }
    text.push_str("</tr>\n");
    for (color, row) in rows {
        match color {
            Some(color) => {
                let (red, green, blue) = color.rgb();
                text.push_str(&format!(
                    "<tr style=\"background: rgba({red}, {green}, {blue}, 0.3)\">"
                ));
            }
            None => text.push_str("<tr>"),
        }
        for cell in row {
            text.push_str(&format!("<td>{}</td>", escape(cell)));
        }
        text.push_str("</tr>\n");
    }
    text.push_str("</table>\n</body>\n</html>\n");
    text
}

/// Text in columns padded with spaces, headings first, one line per row.
pub fn text_table<'a>(rows: impl IntoIterator<Item = &'a [String; 10]>) -> String {
    let headings = COLUMNS.map(str::to_owned);
    let mut all: Vec<&[String; 10]> = vec![&headings];
    for row in rows {
        all.push(row);
    }
    let rows = all;
    let mut widths = [0; 10];
    for row in &rows {
        for (width, cell) in widths.iter_mut().zip(row.iter()) {
            *width = (*width).max(cell.chars().count());
        }
    }
    let mut text = String::new();
    for row in rows {
        let mut line = String::new();
        for (cell, width) in row.iter().zip(widths) {
            line.push_str(cell);
            line.push_str(&" ".repeat(width - cell.chars().count() + 2));
        }
        text.push_str(line.trim_end());
        text.push('\n');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds information elements from pairs of ID and content.
    fn elements(list: &[(u8, &[u8])]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for (id, data) in list {
            bytes.push(*id);
            bytes.push(u8::try_from(data.len()).unwrap());
            bytes.extend_from_slice(data);
        }
        bytes
    }

    /// An RSN element with CCMP as group cipher.
    fn rsn(pairwise: &[u8], key_management: &[u8], capabilities: u16) -> Vec<u8> {
        let mut data = vec![1, 0, 0x00, 0x0F, 0xAC, 4];
        for suites in [pairwise, key_management] {
            data.extend_from_slice(&u16::try_from(suites.len()).unwrap().to_le_bytes());
            for suite in suites {
                data.extend_from_slice(&[0x00, 0x0F, 0xAC, *suite]);
            }
        }
        data.extend_from_slice(&capabilities.to_le_bytes());
        data
    }

    /// The vendor element of WPA with TKIP as group cipher.
    fn wpa(pairwise: &[u8], key_management: &[u8]) -> Vec<u8> {
        let mut data = vec![0x00, 0x50, 0xF2, 0x01, 1, 0, 0x00, 0x50, 0xF2, 2];
        for suites in [pairwise, key_management] {
            data.extend_from_slice(&u16::try_from(suites.len()).unwrap().to_le_bytes());
            for suite in suites {
                data.extend_from_slice(&[0x00, 0x50, 0xF2, *suite]);
            }
        }
        data
    }

    fn security(privacy: bool, list: &[(u8, &[u8])]) -> (String, String) {
        let security = Security::of_beacon(privacy, &elements(list));
        (security.protocol_text(), security.cipher_text())
    }

    fn access_point(ssid: &str, last_byte: u8, quality: u8, mhz: u32) -> AccessPoint {
        AccessPoint {
            interface: "2b3c4d5e-0000-4000-8000-000000000001".parse().unwrap(),
            ssid: ssid.to_owned(),
            bssid: MacAddress::new([0, 0x11, 0x22, 0x33, 0x44, last_byte]),
            signal_quality: quality,
            rssi_dbm: i32::from(quality) / 2 - 100,
            frequency_khz: mhz * 1000,
            standard: Standard::Ax,
            security: Security::of_beacon(true, &elements(&[(48, &rsn(&[4], &[2], 0))])),
            connected: false,
        }
    }

    #[test]
    fn channels_follow_the_frequency() {
        assert_eq!(channel_of_mhz(2412), Some(1));
        assert_eq!(channel_of_mhz(2437), Some(6));
        assert_eq!(channel_of_mhz(2472), Some(13));
        assert_eq!(channel_of_mhz(2484), Some(14));
        assert_eq!(channel_of_mhz(5180), Some(36));
        assert_eq!(channel_of_mhz(5825), Some(165));
        assert_eq!(channel_of_mhz(5935), Some(2));
        assert_eq!(channel_of_mhz(5955), Some(1));
        assert_eq!(channel_of_mhz(6115), Some(33));
        assert_eq!(channel_of_mhz(7115), Some(233));
        // Between two channels, outside the bands.
        assert_eq!(channel_of_mhz(2413), None);
        assert_eq!(channel_of_mhz(2477), None);
        assert_eq!(channel_of_mhz(900), None);
        assert_eq!(channel_of_mhz(0), None);
    }

    #[test]
    fn bands_follow_the_frequency() {
        assert_eq!(Band::of_mhz(2412), Some(Band::Ghz2_4));
        assert_eq!(Band::of_mhz(5500), Some(Band::Ghz5));
        assert_eq!(Band::of_mhz(5955), Some(Band::Ghz6));
        assert_eq!(Band::of_mhz(60_480), None);
        assert_eq!(Band::Ghz2_4.to_string(), "2.4 GHz");
        assert_eq!(Band::Ghz6.to_string(), "6 GHz");
    }

    #[test]
    fn the_newest_announced_standard_counts() {
        let of = |list: &[(u8, &[u8])]| Standard::of_elements(&elements(list));
        assert_eq!(of(&[(0, b"net"), (1, &[0x82, 0x84])]), Standard::Legacy);
        assert_eq!(of(&[(45, &[0; 26])]), Standard::N);
        assert_eq!(of(&[(45, &[0; 26]), (191, &[0; 12])]), Standard::Ac);
        assert_eq!(of(&[(255, &[35, 0, 0]), (45, &[0; 26])]), Standard::Ax);
        assert_eq!(of(&[(255, &[35, 0]), (255, &[108, 0])]), Standard::Be);
        // Other extensions and an empty extension element say nothing.
        assert_eq!(of(&[(255, &[36, 0]), (255, &[])]), Standard::Legacy);
    }

    #[test]
    fn standards_are_named_with_their_generation() {
        assert_eq!(Standard::Legacy.label(Some(Band::Ghz2_4)), "802.11b/g");
        assert_eq!(Standard::Legacy.label(Some(Band::Ghz5)), "802.11a");
        assert_eq!(Standard::Ax.label(Some(Band::Ghz5)), "Wi-Fi 6 (802.11ax)");
        assert_eq!(Standard::Ax.label(Some(Band::Ghz6)), "Wi-Fi 6E (802.11ax)");
        assert_eq!(Standard::Be.label(Some(Band::Ghz6)), "Wi-Fi 7 (802.11be)");
    }

    #[test]
    fn networks_without_security_elements_are_open_or_wep() {
        assert_eq!(security(false, &[]), ("Open".to_owned(), String::new()));
        assert_eq!(security(true, &[]), ("WEP".to_owned(), String::new()));
    }

    #[test]
    fn rsn_element_tells_wpa2_from_wpa3() {
        let of = |pairwise: &[u8], key_management: &[u8], capabilities: u16| {
            security(true, &[(48, &rsn(pairwise, key_management, capabilities))])
        };
        assert_eq!(
            of(&[4], &[2], 0),
            ("WPA2-Personal".to_owned(), "CCMP".to_owned())
        );
        assert_eq!(
            of(&[4], &[1], 0),
            ("WPA2-Enterprise".to_owned(), "CCMP".to_owned())
        );
        assert_eq!(
            of(&[4], &[8], 0x00C0),
            ("WPA3-Personal".to_owned(), "CCMP".to_owned())
        );
        // Transition mode: shared key and SAE.
        assert_eq!(
            of(&[4], &[2, 8], 0x0080),
            ("WPA2-Personal, WPA3-Personal".to_owned(), "CCMP".to_owned())
        );
        // Wi-Fi 7: SAE with a hash chosen by the group and GCMP-256.
        assert_eq!(
            of(&[4, 9], &[8, 24], 0x00C0),
            ("WPA3-Personal".to_owned(), "CCMP, GCMP-256".to_owned())
        );
        // 802.1X with SHA-256 is WPA3 only if protection is required.
        assert_eq!(of(&[4], &[5], 0x0080).0, "WPA2-Enterprise");
        assert_eq!(of(&[4], &[5], 0x00C0).0, "WPA3-Enterprise");
        assert_eq!(
            of(&[9], &[12], 0x00C0),
            ("WPA3-Enterprise 192-bit".to_owned(), "GCMP-256".to_owned())
        );
        assert_eq!(of(&[4], &[18], 0x00C0).0, "OWE");
        assert_eq!(of(&[4], &[99], 0).0, "Unknown");
    }

    #[test]
    fn wpa_and_rsn_elements_add_up() {
        assert_eq!(
            security(true, &[(221, &wpa(&[2], &[2]))]),
            ("WPA-Personal".to_owned(), "TKIP".to_owned())
        );
        assert_eq!(
            security(
                true,
                &[(221, &wpa(&[2], &[2])), (48, &rsn(&[2, 4], &[2], 0))]
            ),
            (
                "WPA-Personal, WPA2-Personal".to_owned(),
                "TKIP, CCMP".to_owned()
            )
        );
        assert_eq!(
            security(true, &[(221, &wpa(&[2], &[1]))]).0,
            "WPA-Enterprise"
        );
        // Another vendor element is not WPA.
        assert_eq!(
            security(false, &[(221, &[0x00, 0x50, 0xF2, 0x02, 1, 1])]).0,
            "Open"
        );
    }

    #[test]
    fn short_and_broken_elements_are_read_as_far_as_they_go() {
        // Only the version: defaults of the standard.
        assert_eq!(
            security(true, &[(48, &[1, 0])]),
            ("WPA2-Enterprise".to_owned(), "CCMP".to_owned())
        );
        // Unknown version: ignored, the privacy bit decides.
        assert_eq!(security(true, &[(48, &[2, 0])]).0, "WEP");
        // The list of key managements is cut off after its count.
        let mut cut = rsn(&[4], &[2], 0);
        cut.truncate(cut.len() - 6);
        assert_eq!(
            security(true, &[(48, &cut)]),
            ("WPA2-Enterprise".to_owned(), "CCMP".to_owned())
        );
        // An element longer than the rest ends the reading.
        let mut bytes = elements(&[(48, &rsn(&[4], &[8], 0))]);
        bytes.extend_from_slice(&[221, 40, 0x00, 0x50]);
        assert_eq!(
            Security::of_beacon(true, &bytes).protocol_text(),
            "WPA3-Personal"
        );
        assert_eq!(Standard::of_elements(&[45]), Standard::Legacy);
    }

    #[test]
    fn access_point_shows_its_values() {
        let mut point = access_point("Plant", 0x55, 82, 5955);
        assert_eq!(point.ssid_text(), "Plant");
        assert_eq!(point.channel(), Some(1));
        assert_eq!(point.band(), Some(Band::Ghz6));
        assert_eq!(point.standard_text(), "Wi-Fi 6E (802.11ax)");
        assert_eq!(point.signal_text(), "82 % (-59 dBm)");
        point.ssid.clear();
        point.frequency_khz = 1_000_000;
        assert_eq!(point.ssid_text(), "(hidden)");
        assert_eq!(point.channel(), None);
        assert_eq!(point.band(), None);
    }

    #[test]
    fn strongest_signal_comes_first() {
        let mut points = vec![
            access_point("B", 2, 40, 2412),
            access_point("A", 3, 90, 2412),
            access_point("A", 1, 40, 2412),
        ];
        sort_by_signal(&mut points);
        let order: Vec<_> = points.iter().map(|point| point.bssid.bytes()[5]).collect();
        assert_eq!(order, [3, 1, 2]);
    }

    #[test]
    fn notes_round_trip_and_drop_empty_entries() {
        let a = MacAddress::new([0, 0x11, 0x22, 0x33, 0x44, 0x55]);
        let b = MacAddress::new([0, 0x11, 0x22, 0x33, 0x44, 0x66]);
        let mut notes = Notes::default();
        assert!(notes.set_description(a, "Hall 3, north"));
        assert!(!notes.set_description(a, "Hall 3, north"));
        assert!(notes.set_color(a, Some(MarkColor::Green)));
        assert!(notes.set_color(b, Some(MarkColor::Red)));
        let text = notes.to_json();
        assert_eq!(
            text,
            "{\n  \"accessPoints\": {\n    \"00-11-22-33-44-55\": {\n      \
             \"description\": \"Hall 3, north\",\n      \"color\": \"green\"\n    },\n    \
             \"00-11-22-33-44-66\": {\n      \"color\": \"red\"\n    }\n  }\n}\n"
        );
        assert_eq!(Notes::from_json(&text), notes);

        assert!(notes.set_color(b, None));
        assert_eq!(notes.get(b), None);
        assert_eq!(notes.len(), 1);
        assert!(!notes.set_color(b, None));
        assert!(notes.set_description(a, ""));
        assert!(notes.set_color(a, None));
        assert!(notes.is_empty());
    }

    #[test]
    fn descriptions_are_one_line_of_limited_length() {
        let a = MacAddress::new([0, 0x11, 0x22, 0x33, 0x44, 0x55]);
        let mut notes = Notes::default();
        notes.set_description(a, &format!("a\r\nb\t{}", "x".repeat(300)));
        let description = &notes.get(a).unwrap().description;
        assert!(description.starts_with("abx"));
        assert_eq!(description.chars().count(), MAX_DESCRIPTION_LEN);
    }

    #[test]
    fn notes_are_read_leniently_and_keep_unknown_properties() {
        let text = r#"{
            "future": 1,
            "accessPoints": {
                "00:11:22:33:44:55": { "description": "ok", "color": "mauve", "more": true },
                "nonsense": { "description": "x" },
                "00-11-22-33-44-66": 5,
                "00-11-22-33-44-77": { "color": "blue" }
            }
        }"#;
        let notes = Notes::from_json(text);
        assert_eq!(notes.len(), 2);
        let first = notes
            .get(MacAddress::new([0, 0x11, 0x22, 0x33, 0x44, 0x55]))
            .unwrap();
        assert_eq!(first.description, "ok");
        assert_eq!(first.color, None);
        assert!(notes.to_json().contains("\"future\": 1"));
        assert_eq!(Notes::from_json("[]"), Notes::default());
        assert_eq!(Notes::from_json("no json"), Notes::default());
    }

    #[test]
    fn notes_are_saved_and_loaded() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("sub").join("access-points.json");
        assert_eq!(Notes::load(&path), Notes::default());
        let mut notes = Notes::default();
        notes.set_description(MacAddress::new([2, 0, 0, 0, 0, 1]), "Büro");
        notes.save(&path).unwrap();
        assert_eq!(Notes::load(&path), notes);
    }

    #[test]
    fn colors_have_names() {
        for color in MarkColor::ALL {
            assert_eq!(MarkColor::from_name(color.name()), Some(color));
        }
        assert_eq!(MarkColor::from_name("Red"), None);
    }

    fn sample() -> (Vec<AccessPoint>, Notes) {
        let points = vec![
            access_point("Plant, \"north\"", 0x55, 82, 5180),
            access_point("", 0x66, 30, 2437),
        ];
        let mut notes = Notes::default();
        notes.set_description(points[0].bssid, "Hall <3> & office");
        notes.set_color(points[0].bssid, Some(MarkColor::Green));
        (points, notes)
    }

    #[test]
    fn csv_quotes_what_needs_it() {
        let (points, notes) = sample();
        let text = export(&points, &notes, ExportFormat::Csv);
        let lines: Vec<&str> = text.split("\r\n").collect();
        assert_eq!(
            lines[0],
            "\u{feff}SSID,BSSID,Signal %,RSSI dBm,Channel,Band,Standard,Security,Cipher,Description"
        );
        assert_eq!(
            lines[1],
            "\"Plant, \"\"north\"\"\",00-11-22-33-44-55,82,-59,36,5 GHz,\
             Wi-Fi 6 (802.11ax),WPA2-Personal,CCMP,Hall <3> & office"
        );
        assert_eq!(
            lines[2],
            "(hidden),00-11-22-33-44-66,30,-85,6,2.4 GHz,Wi-Fi 6 (802.11ax),WPA2-Personal,CCMP,"
        );
        assert_eq!(lines[3], "");
        assert_eq!(lines.len(), 4);
    }

    #[test]
    fn html_escapes_text_and_colors_marked_lines() {
        let (points, notes) = sample();
        let text = export(&points, &notes, ExportFormat::Html);
        assert!(text.starts_with("<!DOCTYPE html>"));
        assert!(text.contains("<th>SSID</th><th>BSSID</th>"));
        assert!(text.contains(
            "<tr style=\"background: rgba(48, 164, 108, 0.3)\">\
             <td>Plant, &quot;north&quot;</td><td>00-11-22-33-44-55</td>"
        ));
        assert!(text.contains("<td>Hall &lt;3&gt; &amp; office</td></tr>"));
        assert!(text.contains("<tr><td>(hidden)</td>"));
        assert!(text.ends_with("</table>\n</body>\n</html>\n"));
    }

    #[test]
    fn text_is_aligned_in_columns() {
        let (points, notes) = sample();
        let text = export(&points, &notes, ExportFormat::Text);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].starts_with("SSID            BSSID              Signal %"));
        assert!(lines[1].starts_with("Plant, \"north\"  00-11-22-33-44-55  82 "));
        assert!(lines[2].starts_with("(hidden)        00-11-22-33-44-66  30 "));
        assert!(lines.iter().all(|line| !line.ends_with(' ')));
    }

    #[test]
    fn clipboard_text_is_separated_by_tabs() {
        let (points, notes) = sample();
        let rows: Vec<_> = points
            .iter()
            .map(|point| columns(point, notes.get(point.bssid)))
            .collect();
        let text = tab_separated(&rows);
        let lines: Vec<&str> = text.split("\r\n").collect();
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0].split('\t').count(), 10);
        assert!(lines[1].starts_with("Plant, \"north\"\t00-11-22-33-44-55\t82\t-59\t36\t5 GHz\t"));
    }

    #[test]
    fn export_formats_are_found_by_extension() {
        assert_eq!(
            ExportFormat::of_path(Path::new("list.CSV")),
            Some(ExportFormat::Csv)
        );
        assert_eq!(
            ExportFormat::of_path(Path::new("list.htm")),
            Some(ExportFormat::Html)
        );
        assert_eq!(
            ExportFormat::of_path(Path::new("a.b/list.txt")),
            Some(ExportFormat::Text)
        );
        assert_eq!(ExportFormat::of_path(Path::new("list.json")), None);
        assert_eq!(ExportFormat::of_path(Path::new("list")), None);
        assert_eq!(ExportFormat::Html.default_file_name(), "access-points.html");
    }

    #[test]
    fn errors_say_what_to_do() {
        assert!(ScanError::ServiceNotRunning.to_string().contains("WlanSvc"));
        assert!(ScanError::LocationDenied.to_string().contains("Location"));
        assert_eq!(ScanError::Other("boom".to_owned()).to_string(), "boom");
    }
}
