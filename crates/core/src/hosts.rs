// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Setting `hosts`: entries of the hosts file of the computer.
//!
//! netmorph keeps its entries in one block of the hosts file between the
//! lines [`BEGIN_MARKER`] and [`END_MARKER`]. An applied setting replaces the
//! block with its entries; an applied empty setting removes it. Lines
//! outside the block stay as they are, byte for byte. After a change the
//! DNS cache is cleared.
//!
//! - [`HostsSetting`] lists the entries, [`HostsSetting::validate`] finds
//!   errors.
//! - [`rewrite`] turns the content of the hosts file into the content with
//!   the block of the setting.
//! - [`apply`] reads and writes the file through a [`HostsFile`].
//!
//! Design: `docs/network.md#setting-hosts`.

use std::fmt;
use std::net::IpAddr;

use netmorph_i18n::tr;
use serde::{Deserialize, Serialize};

use crate::activation::StepOutcome;
use crate::dns::{check_name, same_name};
use crate::setting::{Plan, SettingIssue, Written, apply_changes};

/// Start of the first line of the block of netmorph.
pub const BEGIN_MARKER: &str = "# BEGIN netmorph";

/// Last line of the block of netmorph.
pub const END_MARKER: &str = "# END netmorph";

/// First line of the block as netmorph writes it.
const BEGIN_LINE: &str = "# BEGIN netmorph - written on activation, changes here are overwritten";

/// Most names Windows reads from one line of the hosts file; further names
/// of the line are ignored. Longer entries are written as several lines.
pub const MAX_NAMES_PER_LINE: usize = 9;

/// The setting kind `hosts`: the entries netmorph keeps in the hosts file of
/// the computer. In the file:
///
/// ```json
/// { "kind": "hosts", "entries": [
///     { "address": "192.168.0.10", "names": ["plc1", "plc1.plant.example"],
///       "comment": "line 1" },
///     { "address": "fd00::10", "names": ["hmi1"] }
///   ], "apply": true }
/// ```
///
/// Without `entries` an activation removes the block of netmorph.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostsSetting {
    /// The entries in the order they are written.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entries: Vec<HostsEntry>,
}

/// One entry: an address with its names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostsEntry {
    /// The address the names resolve to, IPv4 or IPv6.
    pub address: IpAddr,
    /// Host names, at least one.
    pub names: Vec<String>,
    /// Comment written behind the entry; empty for none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comment: String,
}

impl HostsEntry {
    /// An entry without comment.
    pub fn new(address: IpAddr, names: &[&str]) -> Self {
        Self {
            address,
            names: names.iter().map(|&name| name.to_owned()).collect(),
            comment: String::new(),
        }
    }

    /// The lines of the entry, without line ends: at most
    /// [`MAX_NAMES_PER_LINE`] names a line, the comment on the first.
    fn lines(&self) -> Vec<String> {
        self.names
            .chunks(MAX_NAMES_PER_LINE)
            .enumerate()
            .map(|(index, names)| {
                let mut line = format!("{}\t{}", self.address, names.join(" "));
                if index == 0 && !self.comment.is_empty() {
                    line.push_str("\t# ");
                    line.push_str(&self.comment);
                }
                line
            })
            .collect()
    }
}

fn family(address: IpAddr) -> &'static str {
    match address {
        IpAddr::V4(_) => "IPv4",
        IpAddr::V6(_) => "IPv6",
    }
}

impl HostsSetting {
    /// Title of the step, e.g. `Hosts file, 3 entries`.
    pub fn describe(&self) -> String {
        match self.entries.len() {
            0 => tr!("hosts.hosts-file-without-entries-of").to_owned(),
            1 => tr!("hosts.hosts-file-1-entry").to_owned(),
            count => tr!("hosts.hosts-file-entries", count),
        }
    }

    /// Errors of the setting: an entry without name, an invalid name, a
    /// comment with a line break, a name listed twice for one family.
    pub fn validate(&self) -> Vec<SettingIssue> {
        let mut issues = Vec::new();
        let mut seen: Vec<(bool, &str)> = Vec::new();
        let mut twice: Vec<(bool, &str)> = Vec::new();
        for (index, entry) in self.entries.iter().enumerate() {
            let number = index + 1;
            if entry.names.is_empty() {
                issues.push(SettingIssue::error(tr!(
                    "hosts.hosts-entry-has-no-name",
                    number,
                    address = entry.address
                )));
            }
            for name in &entry.names {
                if let Err(error) = check_name(name) {
                    issues.push(SettingIssue::error(tr!("hosts.hosts-entry", number, error)));
                    continue;
                }
                let key = (entry.address.is_ipv4(), name.as_str());
                let known = |list: &[(bool, &str)]| {
                    list.iter()
                        .any(|(v4, other)| *v4 == key.0 && same_name(other, key.1))
                };
                if !known(&seen) {
                    seen.push(key);
                } else if !known(&twice) {
                    twice.push(key);
                    issues.push(SettingIssue::error(tr!(
                        "hosts.hosts-is-listed-twice-for",
                        name,
                        address = family(entry.address)
                    )));
                }
            }
            if entry.comment.chars().any(char::is_control) {
                issues.push(SettingIssue::error(tr!(
                    "hosts.hosts-entry-the-comment-contains",
                    number
                )));
            }
        }
        issues
    }

    /// The setting for the block of netmorph in the hosts file; empty if
    /// there is none. Lines of the block that are no valid entry are left
    /// out with a warning. A line that continues the names of the line
    /// before, with the same address and without comment, joins its entry.
    pub fn from_file(content: &[u8]) -> Result<(Self, Vec<String>), String> {
        check_encoding(content)?;
        let lines = split_lines(content);
        let blocks = find_blocks(&lines)?;
        let mut entries: Vec<HostsEntry> = Vec::new();
        let mut dropped = Vec::new();
        // Names on the last line read, to see whether the next continues it.
        let mut last_line_full = false;
        for &(begin, end) in &blocks {
            for raw in &lines[begin + 1..end] {
                let text = line_text(raw);
                let Some(line) = HostsLine::parse(&text) else {
                    if !is_blank_or_comment(&text) {
                        dropped.push(tr!("hosts.hosts-line-left-out", text = text.trim()));
                    }
                    last_line_full = false;
                    continue;
                };
                let mut names = Vec::new();
                for name in line.names {
                    if let Err(error) = check_name(&name) {
                        dropped.push(tr!("hosts.hosts-name-left-out", error));
                    } else {
                        names.push(name);
                    }
                }
                let full = names.len() == MAX_NAMES_PER_LINE;
                match entries.last_mut() {
                    Some(last)
                        if last_line_full
                            && last.address == line.address
                            && line.comment.is_empty() =>
                    {
                        last.names.extend(names);
                    }
                    _ if names.is_empty() => {}
                    _ => entries.push(HostsEntry {
                        address: line.address,
                        names,
                        comment: line.comment,
                    }),
                }
                last_line_full = full;
            }
        }
        // Names listed twice for a family are left out after the first.
        let mut seen: Vec<(bool, String)> = Vec::new();
        for entry in &mut entries {
            let v4 = entry.address.is_ipv4();
            entry.names.retain(|name| {
                if seen
                    .iter()
                    .any(|(family, other)| *family == v4 && same_name(other, name))
                {
                    dropped.push(tr!("hosts.listed-twice-in-the-hosts", name));
                    false
                } else {
                    seen.push((v4, name.clone()));
                    true
                }
            });
        }
        entries.retain(|entry| !entry.names.is_empty());
        Ok((Self { entries }, dropped))
    }
}

impl fmt::Display for HostsEntry {
    /// The entry as one line, e.g. `192.168.0.10 plc1 plc1.plant.example`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.address, self.names.join(" "))
    }
}

// --- the hosts file -----------------------------------------------------

/// A line of the hosts file with an address and names.
#[derive(Debug, Clone, PartialEq, Eq)]
struct HostsLine {
    address: IpAddr,
    /// The names as they stand, all of them.
    names: Vec<String>,
    /// The comment behind `#`, trimmed.
    comment: String,
}

impl HostsLine {
    /// The entry of a line; None for a blank line, a comment or a line
    /// whose first word is no address.
    fn parse(text: &str) -> Option<Self> {
        let (data, comment) = match text.split_once('#') {
            Some((data, comment)) => (data, comment.trim()),
            None => (text, ""),
        };
        let mut words = data.split_ascii_whitespace();
        let address = words.next()?.parse().ok()?;
        let names: Vec<String> = words.map(str::to_owned).collect();
        (!names.is_empty()).then(|| Self {
            address,
            names,
            comment: comment.to_owned(),
        })
    }
}

fn is_blank_or_comment(text: &str) -> bool {
    let text = text.trim();
    text.is_empty() || text.starts_with('#')
}

/// The lines of the content, each with its line end.
fn split_lines(content: &[u8]) -> Vec<&[u8]> {
    content.split_inclusive(|byte| *byte == b'\n').collect()
}

/// The text of a line without line end and without a byte order mark.
fn line_text(raw: &[u8]) -> String {
    let raw = raw.strip_suffix(b"\n").unwrap_or(raw);
    let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
    let raw = raw.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(raw);
    String::from_utf8_lossy(raw).into_owned()
}

fn is_marker(text: &str, marker: &str) -> bool {
    let text = text.trim();
    text == marker
        || text
            .strip_prefix(marker)
            .is_some_and(|rest| rest.starts_with(char::is_whitespace))
}

/// The blocks of netmorph as the indices of their first and last line.
fn find_blocks(lines: &[&[u8]]) -> Result<Vec<(usize, usize)>, String> {
    let mut blocks = Vec::new();
    let mut open: Option<usize> = None;
    for (index, raw) in lines.iter().enumerate() {
        let text = line_text(raw);
        if is_marker(&text, BEGIN_MARKER) {
            if open.is_some() {
                return Err(tr!(
                    "hosts.line-within-the-block-of",
                    index = index + 1,
                    begin_marker = BEGIN_MARKER
                ));
            }
            open = Some(index);
        } else if is_marker(&text, END_MARKER) {
            let Some(begin) = open.take() else {
                return Err(tr!(
                    "hosts.line-without-correct-the-file",
                    index = index + 1,
                    end_marker = END_MARKER,
                    begin_marker = BEGIN_MARKER
                ));
            };
            blocks.push((begin, index));
        }
    }
    if let Some(begin) = open {
        return Err(tr!(
            "hosts.line-without-correct-the-file-by",
            begin = begin + 1,
            begin_marker = BEGIN_MARKER,
            end_marker = END_MARKER
        ));
    }
    Ok(blocks)
}

/// Rejects a file in UTF-16, which netmorph does not change.
fn check_encoding(content: &[u8]) -> Result<(), String> {
    if content.starts_with(b"\xFF\xFE") || content.starts_with(b"\xFE\xFF") {
        Err(tr!("hosts.the-file-is-saved-as").to_owned())
    } else {
        Ok(())
    }
}

/// The hosts file with the block of a setting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rewrite {
    /// The new content; the same as before if nothing changes.
    pub content: Vec<u8>,
    /// Entries before the block that give a name of the setting another
    /// address. Windows returns all addresses of a name in the order of the
    /// file; programs mostly use the first.
    pub warnings: Vec<String>,
}

/// The content of the hosts file with the block of netmorph replaced by the
/// entries of the setting.
///
/// The block stays where it is; a new one goes to the end. Further blocks
/// of netmorph are removed, an empty setting removes all. Lines outside the
/// blocks are kept byte for byte. New lines end like the lines of the file,
/// with CR LF if it has none.
pub fn rewrite(content: &[u8], setting: &HostsSetting) -> Result<Rewrite, String> {
    check_encoding(content)?;
    let lines = split_lines(content);
    let blocks = find_blocks(&lines)?;
    let line_end: &[u8] =
        if content.windows(2).any(|pair| pair == b"\r\n") || !content.contains(&b'\n') {
            b"\r\n"
        } else {
            b"\n"
        };
    let mut block = Vec::new();
    if !setting.entries.is_empty() {
        block.extend_from_slice(BEGIN_LINE.as_bytes());
        block.extend_from_slice(line_end);
        for line in setting.entries.iter().flat_map(HostsEntry::lines) {
            block.extend_from_slice(line.as_bytes());
            block.extend_from_slice(line_end);
        }
        block.extend_from_slice(END_MARKER.as_bytes());
        block.extend_from_slice(line_end);
    }

    let mut new = Vec::with_capacity(content.len() + block.len());
    // Lines before the block, which come first for Windows.
    let before = match blocks.first() {
        Some(&(first, _)) => {
            for (index, raw) in lines.iter().enumerate() {
                if index == first {
                    new.extend_from_slice(&block);
                }
                if !blocks
                    .iter()
                    .any(|&(begin, end)| (begin..=end).contains(&index))
                {
                    new.extend_from_slice(raw);
                }
            }
            first
        }
        None => {
            new.extend_from_slice(content);
            if !block.is_empty() && !content.is_empty() && !content.ends_with(b"\n") {
                new.extend_from_slice(line_end);
            }
            new.extend_from_slice(&block);
            lines.len()
        }
    };

    let mut warnings = Vec::new();
    let mut warned: Vec<(bool, String)> = Vec::new();
    for raw in &lines[..before] {
        let Some(line) = HostsLine::parse(&line_text(raw)) else {
            continue;
        };
        for name in line.names.iter().take(MAX_NAMES_PER_LINE) {
            let v4 = line.address.is_ipv4();
            let conflict = setting.entries.iter().any(|entry| {
                entry.address.is_ipv4() == v4
                    && entry.address != line.address
                    && entry.names.iter().any(|own| same_name(own, name))
            });
            if conflict
                && !warned
                    .iter()
                    .any(|(family, other)| *family == v4 && same_name(other, name))
            {
                warned.push((v4, name.clone()));
                warnings.push(tr!(
                    "hosts.also-stands-in-the-hosts",
                    name,
                    address = line.address
                ));
            }
        }
    }
    Ok(Rewrite {
        content: new,
        warnings,
    })
}

/// Reads and writes the hosts file of the computer.
pub trait HostsFile {
    /// The content; empty if the file does not exist.
    fn read(&self) -> Result<Vec<u8>, String>;

    /// Replaces the content.
    fn write(&self, content: &[u8]) -> Result<(), String>;

    /// Clears the DNS cache, so that the new entries apply at once.
    fn clear_dns_cache(&self) -> Result<(), String>;
}

/// Applies the setting to the hosts file; an unchanged block is skipped.
/// After writing the DNS cache is cleared; if that fails, the step ends
/// with a warning.
pub fn apply(setting: &HostsSetting, hosts: &impl HostsFile) -> StepOutcome {
    apply_changes(
        tr!("common.the-hosts-file"),
        setting.validate(),
        || {
            let content = hosts.read()?;
            let rewrite = rewrite(&content, setting)?;
            Ok((content, rewrite))
        },
        |(content, rewrite)| Plan {
            changes: (rewrite.content != *content).then(|| rewrite.content.clone()),
            warnings: rewrite.warnings.clone(),
        },
        |content| {
            hosts.write(content)?;
            let written = match setting.entries.len() {
                0 => tr!("hosts.entries-of-netmorph-removed-from").to_owned(),
                1 => tr!("hosts.1-entry-in-the-hosts").to_owned(),
                count => tr!("hosts.entries-in-the-hosts-file", count),
            };
            Ok(match hosts.clear_dns_cache() {
                Ok(()) => Written {
                    summary: tr!("hosts.dns-cache-cleared", written),
                    warnings: Vec::new(),
                },
                Err(error) => Written {
                    summary: written,
                    warnings: vec![tr!("hosts.clearing-the-dns-cache-failed", error)],
                },
            })
        },
    )
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::net::{Ipv4Addr, Ipv6Addr};

    use super::*;
    use crate::activation::StepStatus;

    const PLC: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 168, 0, 10));
    const HMI: IpAddr = IpAddr::V6(Ipv6Addr::new(0xfd00, 0, 0, 0, 0, 0, 0, 0x10));

    fn setting(entries: Vec<HostsEntry>) -> HostsSetting {
        HostsSetting { entries }
    }

    fn two_entries() -> HostsSetting {
        setting(vec![
            HostsEntry {
                comment: "line 1".to_owned(),
                ..HostsEntry::new(PLC, &["plc1", "plc1.plant.example"])
            },
            HostsEntry::new(HMI, &["hmi1"]),
        ])
    }

    const WINDOWS_FILE: &[u8] = b"\xEF\xBB\xBF# Copyright (c) 1993-2009 Microsoft Corp.\r\n#\r\n# localhost name resolution is handled within DNS itself.\r\n#\t127.0.0.1       localhost\r\n";

    #[test]
    fn hosts_is_written_in_documented_layout() {
        let json = serde_json::to_value(two_entries()).unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "entries": [
                { "address": "192.168.0.10", "names": ["plc1", "plc1.plant.example"], "comment": "line 1" },
                { "address": "fd00::10", "names": ["hmi1"] }
            ]})
        );
        assert_eq!(
            serde_json::from_value::<HostsSetting>(json).unwrap(),
            two_entries()
        );
        assert_eq!(
            serde_json::to_string(&HostsSetting::default()).unwrap(),
            "{}"
        );
        assert!(serde_json::from_str::<HostsSetting>(r#"{"hosts":[]}"#).is_err());
        assert!(
            serde_json::from_str::<HostsSetting>(
                r#"{"entries":[{"address":"192.168.0.300","names":["a"]}]}"#
            )
            .is_err()
        );
    }

    #[test]
    fn entries_are_validated_and_described() {
        assert_eq!(two_entries().validate(), Vec::new());
        assert_eq!(two_entries().describe(), "Hosts file, 2 entries");
        assert_eq!(
            HostsSetting::default().describe(),
            "Hosts file without entries of netmorph"
        );
        let bad = setting(vec![
            HostsEntry::new(PLC, &[]),
            HostsEntry::new(PLC, &["plc1", "bad..name"]),
            HostsEntry {
                comment: "two\nlines".to_owned(),
                ..HostsEntry::new(PLC, &["PLC1"])
            },
            HostsEntry::new(PLC, &["plc1"]),
            // Another family may have the same name.
            HostsEntry::new(HMI, &["plc1"]),
        ]);
        let messages: Vec<String> = bad
            .validate()
            .into_iter()
            .inspect(|issue| assert!(issue.is_error()))
            .map(|issue| issue.message)
            .collect();
        assert_eq!(
            messages,
            [
                "hosts entry 1 (192.168.0.10) has no name",
                "hosts entry 2: bad..name has an empty part between dots",
                "hosts: PLC1 is listed twice for IPv4",
                "hosts entry 3: the comment contains a line break or control character",
            ]
        );
    }

    #[test]
    fn a_new_block_goes_to_the_end_and_keeps_the_file() {
        let rewrite = rewrite(WINDOWS_FILE, &two_entries()).unwrap();
        let mut expected = WINDOWS_FILE.to_vec();
        expected.extend_from_slice(
            b"# BEGIN netmorph - written on activation, changes here are overwritten\r\n\
192.168.0.10\tplc1 plc1.plant.example\t# line 1\r\n\
fd00::10\thmi1\r\n\
# END netmorph\r\n",
        );
        assert_eq!(
            String::from_utf8_lossy(&rewrite.content),
            String::from_utf8_lossy(&expected)
        );
        assert!(rewrite.warnings.is_empty());

        // The same setting changes nothing; an empty one restores the file.
        let again = super::rewrite(&rewrite.content, &two_entries()).unwrap();
        assert_eq!(again.content, rewrite.content);
        let removed = super::rewrite(&rewrite.content, &HostsSetting::default()).unwrap();
        assert_eq!(removed.content, WINDOWS_FILE);
        // Without block an empty setting changes nothing.
        let unchanged = super::rewrite(WINDOWS_FILE, &HostsSetting::default()).unwrap();
        assert_eq!(unchanged.content, WINDOWS_FILE);
    }

    #[test]
    fn the_block_is_replaced_in_place_and_other_lines_stay() {
        let file = b"127.0.0.1 a\n# BEGIN netmorph old\n10.0.0.1 old\n# END netmorph\n\
10.0.0.2 b \xE4 latin-1 comment\n# BEGIN netmorph\n10.0.0.3 older\n# END netmorph\nlast line";
        let rewrite = rewrite(file, &setting(vec![HostsEntry::new(PLC, &["plc1"])])).unwrap();
        assert_eq!(
            rewrite.content,
            b"127.0.0.1 a\n# BEGIN netmorph - written on activation, changes here are overwritten\n\
192.168.0.10\tplc1\n# END netmorph\n10.0.0.2 b \xE4 latin-1 comment\nlast line"
        );
        // A file without a line end at its end gets one before a new block.
        let appended = super::rewrite(b"10.0.0.2 b", &two_entries()).unwrap();
        assert!(
            appended
                .content
                .starts_with(b"10.0.0.2 b\r\n# BEGIN netmorph")
        );
        // An empty file gets only the block.
        let empty = super::rewrite(b"", &two_entries()).unwrap();
        assert!(empty.content.starts_with(BEGIN_MARKER.as_bytes()));
        assert!(empty.content.ends_with(b"# END netmorph\r\n"));
    }

    #[test]
    fn broken_blocks_and_utf16_are_refused() {
        for (file, error) in [
            (
                &b"# BEGIN netmorph\n10.0.0.1 a\n"[..],
                "line 1: '# BEGIN netmorph' without '# END netmorph'",
            ),
            (
                b"a\n# END netmorph\n",
                "line 2: '# END netmorph' without '# BEGIN netmorph'",
            ),
            (
                b"# BEGIN netmorph\n# BEGIN netmorph\n# END netmorph\n",
                "line 2: '# BEGIN netmorph' within the block of netmorph",
            ),
            (b"\xFF\xFE#\x00", "UTF-16"),
        ] {
            let message = rewrite(file, &two_entries()).unwrap_err();
            assert!(message.contains(error), "{message}");
            assert!(HostsSetting::from_file(file).is_err());
        }
        // A similar comment is no marker.
        let file = b"# BEGIN netmorphs\n# END netmorph-like\n";
        assert_eq!(
            rewrite(file, &HostsSetting::default()).unwrap().content,
            file
        );
    }

    #[test]
    fn long_entries_are_split_and_read_back_as_one() {
        let names: Vec<String> = (1..=12).map(|number| format!("n{number}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let long = setting(vec![
            HostsEntry {
                comment: "twelve".to_owned(),
                ..HostsEntry::new(PLC, &names)
            },
            HostsEntry::new(PLC, &["other"]),
        ]);
        let rewrite = rewrite(b"", &long).unwrap();
        let text = String::from_utf8(rewrite.content.clone()).unwrap();
        assert!(
            text.contains(
                "192.168.0.10\tn1 n2 n3 n4 n5 n6 n7 n8 n9\t# twelve\r\n192.168.0.10\tn10 n11 n12\r\n192.168.0.10\tother\r\n"
            ),
            "{text}"
        );
        let (captured, dropped) = HostsSetting::from_file(&rewrite.content).unwrap();
        assert_eq!(captured, long);
        assert!(dropped.is_empty());
    }

    #[test]
    fn earlier_entries_with_another_address_are_a_warning() {
        let file = b"10.0.0.1 PLC1 x\nfd00::99 plc1\n10.0.0.2 plc1\n# BEGIN netmorph\n# END netmorph\n10.0.0.3 hmi1\n";
        let setting = setting(vec![
            HostsEntry::new(PLC, &["plc1"]),
            HostsEntry::new(Ipv4Addr::new(10, 0, 0, 1).into(), &["x"]),
            HostsEntry::new(PLC, &["hmi1"]),
        ]);
        let rewrite = rewrite(file, &setting).unwrap();
        assert_eq!(
            rewrite.warnings,
            [
                "PLC1 also stands in the hosts file before the block of netmorph, with 10.0.0.1; Windows returns that address first"
            ]
        );
    }

    #[test]
    fn the_block_is_captured_and_other_lines_are_not() {
        let file = b"10.0.0.9 foreign\n# BEGIN netmorph - x\r\n192.168.0.10 plc1 plc1.plant.example # line 1\r\n\
\r\n# a comment\r\nnot-an-address name\r\nfd00::10 hmi1 bad..name\r\n10.0.0.1 HMI1 hmi1\r\n# END netmorph\r\n";
        let (captured, dropped) = HostsSetting::from_file(file).unwrap();
        assert_eq!(
            captured,
            setting(vec![
                HostsEntry {
                    comment: "line 1".to_owned(),
                    ..HostsEntry::new(PLC, &["plc1", "plc1.plant.example"])
                },
                HostsEntry::new(HMI, &["hmi1"]),
                HostsEntry::new(Ipv4Addr::new(10, 0, 0, 1).into(), &["HMI1"]),
            ])
        );
        assert_eq!(
            dropped,
            [
                "hosts line left out: not-an-address name",
                "hosts name left out: bad..name has an empty part between dots",
                "hmi1 listed twice in the hosts block, second left out",
            ]
        );
        assert_eq!(
            HostsSetting::from_file(WINDOWS_FILE).unwrap(),
            (HostsSetting::default(), Vec::new())
        );
    }

    struct FakeHosts {
        content: RefCell<Vec<u8>>,
        writes: RefCell<usize>,
        cleared: RefCell<usize>,
        clear_fails: bool,
    }

    impl FakeHosts {
        fn new(content: &[u8], clear_fails: bool) -> Self {
            Self {
                content: RefCell::new(content.to_vec()),
                writes: RefCell::new(0),
                cleared: RefCell::new(0),
                clear_fails,
            }
        }
    }

    impl HostsFile for FakeHosts {
        fn read(&self) -> Result<Vec<u8>, String> {
            Ok(self.content.borrow().clone())
        }

        fn write(&self, content: &[u8]) -> Result<(), String> {
            *self.content.borrow_mut() = content.to_vec();
            *self.writes.borrow_mut() += 1;
            Ok(())
        }

        fn clear_dns_cache(&self) -> Result<(), String> {
            *self.cleared.borrow_mut() += 1;
            if self.clear_fails {
                Err("access denied".to_owned())
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn apply_writes_only_changes_and_clears_the_cache() {
        let hosts = FakeHosts::new(WINDOWS_FILE, false);
        let outcome = apply(&two_entries(), &hosts);
        assert_eq!(
            outcome,
            StepOutcome {
                status: StepStatus::Succeeded,
                message: Some("2 entries in the hosts file, DNS cache cleared".to_owned()),
            }
        );
        let outcome = apply(&two_entries(), &hosts);
        assert_eq!(outcome.status, StepStatus::Skipped);
        assert_eq!(*hosts.writes.borrow(), 1);
        assert_eq!(*hosts.cleared.borrow(), 1);
        let outcome = apply(&HostsSetting::default(), &hosts);
        assert_eq!(
            outcome.message.as_deref(),
            Some("entries of netmorph removed from the hosts file, DNS cache cleared")
        );
        assert_eq!(*hosts.content.borrow(), WINDOWS_FILE);
    }

    #[test]
    fn apply_reports_problems() {
        let hosts = FakeHosts::new(b"", true);
        let outcome = apply(&setting(vec![HostsEntry::new(PLC, &["plc1"])]), &hosts);
        assert_eq!(
            outcome,
            StepOutcome::warning(
                "1 entry in the hosts file; clearing the DNS cache failed: access denied"
            )
        );
        let broken = FakeHosts::new(b"# BEGIN netmorph\n", false);
        let outcome = apply(&two_entries(), &broken);
        assert_eq!(outcome.status, StepStatus::Failed);
        assert!(
            outcome
                .message
                .unwrap()
                .starts_with("cannot read the hosts file: line 1:")
        );
        let invalid = apply(&setting(vec![HostsEntry::new(PLC, &[])]), &hosts);
        assert_eq!(invalid.status, StepStatus::Failed);
        assert_eq!(*broken.writes.borrow(), 0);
    }
}
