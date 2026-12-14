// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Vendors of network devices by the first three bytes of the MAC address
//! (OUI), from the public list of the IEEE registration authority.
//!
//! The list is not shipped: the user loads it on request
//! ([`VENDOR_LIST_URL`]), the app keeps it in a compact form
//! ([`Vendors::to_text`]). Details in `docs/tools.md#vendors`.

use std::collections::HashMap;
use std::fmt;

use crate::adapter::MacAddress;

/// Where the list of the large blocks (MA-L) of the IEEE is published.
pub const VENDOR_LIST_URL: &str = "https://standards-oui.ieee.org/oui/oui.csv";

/// First line of the published list.
const CSV_HEADER: &str = "Registry,Assignment,Organization Name";

/// Fewest entries a published list has; less is a truncated download or
/// another file.
const MIN_ENTRIES: usize = 1000;

/// Vendors by the first three bytes of the MAC address.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Vendors {
    names: HashMap<[u8; 3], String>,
}

/// A text that is not the list of the IEEE.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VendorListError(String);

impl fmt::Display for VendorListError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for VendorListError {}

impl Vendors {
    /// Reads the list as the IEEE publishes it: CSV with the columns
    /// registry, assignment, organization name and address. Only the
    /// blocks of the type MA-L count.
    pub fn from_csv(text: &str) -> Result<Self, VendorListError> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        if !text.starts_with(CSV_HEADER) {
            return Err(VendorListError(
                "the file is not the vendor list of the IEEE".to_owned(),
            ));
        }
        let mut names = HashMap::new();
        for record in csv_records(text).skip(1) {
            let [registry, assignment, name, ..] = record.as_slice() else {
                continue;
            };
            if registry != "MA-L" {
                continue;
            }
            if let (Some(prefix), name) = (prefix(assignment), name.trim())
                && !name.is_empty()
            {
                names.insert(prefix, name.to_owned());
            }
        }
        if names.len() < MIN_ENTRIES {
            return Err(VendorListError(format!(
                "the vendor list has only {} entries",
                names.len()
            )));
        }
        Ok(Self { names })
    }

    /// Reads the compact form of [`Self::to_text`]. Lines that do not fit
    /// are skipped.
    pub fn from_text(text: &str) -> Self {
        let names = text
            .lines()
            .filter_map(|line| {
                let (assignment, name) = line.split_once('\t')?;
                Some((prefix(assignment)?, name.to_owned()))
            })
            .collect();
        Self { names }
    }

    /// The list in a compact form, one line per block: six hex digits, a
    /// tab and the name, sorted.
    pub fn to_text(&self) -> String {
        let mut entries: Vec<_> = self.names.iter().collect();
        entries.sort();
        let mut text = String::new();
        for ([a, b, c], name) in entries {
            text.push_str(&format!("{a:02X}{b:02X}{c:02X}\t{name}\n"));
        }
        text
    }

    /// Number of blocks.
    pub fn len(&self) -> usize {
        self.names.len()
    }

    /// Whether the list is empty.
    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// The vendor of a MAC address. A locally administered address, such
    /// as the random ones of phones, has none.
    pub fn lookup(&self, mac: MacAddress) -> Option<&str> {
        if is_locally_administered(mac) {
            return None;
        }
        let [a, b, c, ..] = mac.bytes();
        self.names.get(&[a, b, c]).map(String::as_str)
    }
}

/// Whether a MAC address is locally administered instead of assigned by a
/// vendor, e.g. a random address of a phone or one of a virtual adapter.
pub fn is_locally_administered(mac: MacAddress) -> bool {
    mac.bytes()[0] & 0x02 != 0
}

/// Six hex digits, the first three bytes of a MAC address.
fn prefix(text: &str) -> Option<[u8; 3]> {
    let text = text.trim();
    if text.len() != 6 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |index: usize| u8::from_str_radix(&text[index..index + 2], 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

/// The records of a CSV text (RFC 4180): fields separated by commas, in
/// double quotes with doubled quotes inside and line breaks allowed.
fn csv_records(text: &str) -> impl Iterator<Item = Vec<String>> + '_ {
    let mut chars = text.chars().peekable();
    std::iter::from_fn(move || {
        chars.peek()?;
        let mut record = Vec::new();
        let mut field = String::new();
        let mut quoted = false;
        while let Some(c) = chars.next() {
            match c {
                '"' if quoted && chars.peek() == Some(&'"') => {
                    chars.next();
                    field.push('"');
                }
                '"' => quoted = !quoted,
                ',' if !quoted => record.push(std::mem::take(&mut field)),
                '\r' if !quoted => {}
                '\n' if !quoted => break,
                _ => field.push(c),
            }
        }
        record.push(field);
        Some(record)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mac(text: &str) -> MacAddress {
        text.parse().unwrap()
    }

    /// A list as the IEEE publishes it, with enough filler entries.
    fn published(entries: &str) -> String {
        let mut text = format!("{CSV_HEADER},Organization Address\r\n{entries}");
        for index in 0..MIN_ENTRIES {
            text.push_str(&format!("MA-L,FF{index:04X},Filler {index},Street\r\n"));
        }
        text
    }

    #[test]
    fn the_published_list_is_read() {
        let text = published(concat!(
            "MA-L,286FB9,\"Nokia Shanghai Bell Co., Ltd.\",\"No.388 Ning Qiao Road\r\nShanghai\"\r\n",
            "MA-L,38E2CA,Katun Corporation,7760 France Ave S \r\n",
            "MA-L,00000C,\"Cisco \"\"Systems\"\"\",Somewhere\r\n",
            "MA-M,001BC5000,Medium block,Street\r\n",
            "MA-L,XYZ,Broken,Street\r\n",
        ));
        let vendors = Vendors::from_csv(&text).unwrap();
        assert_eq!(vendors.len(), MIN_ENTRIES + 3);
        assert_eq!(
            vendors.lookup(mac("28-6F-B9-01-02-03")),
            Some("Nokia Shanghai Bell Co., Ltd.")
        );
        assert_eq!(
            vendors.lookup(mac("38:e2:ca:00:00:01")),
            Some("Katun Corporation")
        );
        assert_eq!(
            vendors.lookup(mac("00-00-0C-00-00-01")),
            Some("Cisco \"Systems\"")
        );
        assert_eq!(vendors.lookup(mac("00-1B-C5-00-00-01")), None);
    }

    #[test]
    fn other_files_are_refused() {
        assert!(Vendors::from_csv("<html>Forbidden</html>").is_err());
        let short = format!("{CSV_HEADER},Organization Address\nMA-L,286FB9,Nokia,Street\n");
        assert_eq!(
            Vendors::from_csv(&short).unwrap_err().to_string(),
            "the vendor list has only 1 entries"
        );
    }

    #[test]
    fn the_compact_form_round_trips() {
        let vendors = Vendors::from_csv(&published("MA-L,286FB9,Nokia,Street\n")).unwrap();
        let text = vendors.to_text();
        assert!(text.starts_with("286FB9\tNokia\n"), "{text}");
        assert_eq!(Vendors::from_text(&text), vendors);
        assert_eq!(
            Vendors::from_text("bad line\n286FB9\tNokia\n").lookup(mac("28-6F-B9-00-00-00")),
            Some("Nokia")
        );
    }

    #[test]
    fn locally_administered_addresses_have_no_vendor() {
        let vendors = Vendors::from_text("2A6FB9\tNobody\n");
        assert!(is_locally_administered(mac("2A-6F-B9-00-00-01")));
        assert!(!is_locally_administered(mac("28-6F-B9-00-00-01")));
        assert_eq!(vendors.lookup(mac("2A-6F-B9-00-00-01")), None);
    }
}
