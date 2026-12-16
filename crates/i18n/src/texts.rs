// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Tables of the texts and access to them.
//!
//! Keys and placeholders are checked by `const` functions, which [`tr!`]
//! evaluates when the program is built.
//!
//! [`tr!`]: crate::tr

use std::fmt::{Display, Write as _};

use crate::Language;

include!(concat!(env!("OUT_DIR"), "/texts.rs"));

/// Position of a text in the tables.
#[derive(Debug, Clone, Copy)]
pub struct TextId(usize);

/// All keys, sorted.
pub fn keys() -> impl Iterator<Item = &'static str> {
    KEYS.iter().copied()
}

/// The text with a key known only at run time, in the language of
/// [`language`](crate::language).
pub fn lookup(key: &str) -> Option<&'static str> {
    KEYS.binary_search(&key)
        .ok()
        .map(|index| text(TextId(index)))
}

/// The position of a key.
///
/// # Panics
///
/// If there is no such key; in a constant this is an error of the build.
pub const fn find(key: &str) -> TextId {
    let mut low = 0;
    let mut high = KEYS.len();
    while low < high {
        let middle = usize::midpoint(low, high);
        match compare(KEYS[middle].as_bytes(), key.as_bytes()) {
            0 => return TextId(middle),
            1 => high = middle,
            _ => low = middle + 1,
        }
    }
    panic!("there is no text with this key in locales/en.json");
}

/// 0 if equal, 1 if `a` comes after `b`, 2 if before.
const fn compare(a: &[u8], b: &[u8]) -> u8 {
    let mut index = 0;
    while index < a.len() && index < b.len() {
        if a[index] != b[index] {
            return if a[index] > b[index] { 1 } else { 2 };
        }
        index += 1;
    }
    if a.len() == b.len() {
        0
    } else if a.len() > b.len() {
        1
    } else {
        2
    }
}

/// The next placeholder at or after `from`: start and end of its name.
const fn next_placeholder(text: &[u8], from: usize) -> Option<(usize, usize)> {
    let mut start = from;
    while start < text.len() && text[start] != b'{' {
        start += 1;
    }
    let mut end = start;
    while end < text.len() && text[end] != b'}' {
        end += 1;
    }
    if end < text.len() {
        Some((start + 1, end))
    } else {
        None
    }
}

/// Checks that a text has no placeholder.
///
/// # Panics
///
/// If it has one.
pub const fn is_plain(id: TextId) {
    assert!(
        next_placeholder(ENGLISH[id.0].as_bytes(), 0).is_none(),
        "the text has placeholders that get no value"
    );
}

/// Checks that the placeholders of a text are exactly `names`.
///
/// # Panics
///
/// If a name is missing or superfluous.
pub const fn check(id: TextId, names: &[&str]) {
    let text = ENGLISH[id.0].as_bytes();
    let mut position = 0;
    while let Some((start, end)) = next_placeholder(text, position) {
        let mut index = 0;
        while index < names.len() && !is_at(text, start, end, names[index].as_bytes()) {
            index += 1;
        }
        assert!(
            index < names.len(),
            "a placeholder of the text gets no value"
        );
        position = end;
    }
    let mut index = 0;
    while index < names.len() {
        let mut found = false;
        let mut position = 0;
        while let Some((start, end)) = next_placeholder(text, position) {
            found |= is_at(text, start, end, names[index].as_bytes());
            position = end;
        }
        assert!(found, "a value has no placeholder in the text");
        index += 1;
    }
}

const fn is_at(text: &[u8], start: usize, end: usize, name: &[u8]) -> bool {
    if end - start != name.len() {
        return false;
    }
    let mut index = 0;
    while index < name.len() {
        if text[start + index] != name[index] {
            return false;
        }
        index += 1;
    }
    true
}

/// The text at the position in the current language.
pub fn text(id: TextId) -> &'static str {
    match crate::language() {
        Language::English => ENGLISH[id.0],
        Language::German => GERMAN[id.0],
    }
}

/// The text at the position with its placeholders filled.
pub fn fill(id: TextId, values: &[(&str, &dyn Display)]) -> String {
    let text = text(id);
    let mut filled = String::with_capacity(text.len() + 16 * values.len());
    let mut position = 0;
    while let Some((start, end)) = next_placeholder(text.as_bytes(), position) {
        filled.push_str(&text[position..start - 1]);
        let name = &text[start..end];
        if let Some((_, value)) = values.iter().find(|(known, _)| *known == name) {
            let _ = write!(filled, "{value}");
        }
        position = end + 1;
    }
    filled.push_str(&text[position..]);
    filled
}
