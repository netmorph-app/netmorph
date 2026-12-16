// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Turns the text files in `locales/` into tables of the program.
//!
//! Both files must hold the same keys with the same placeholders; otherwise
//! the build fails and names the key.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde_json::Value;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=locales");
    let english = read("en");
    let german = read("de");
    compare(&english, &german);

    let mut code = String::new();
    write_table(&mut code, "KEYS", english.keys());
    write_table(&mut code, "ENGLISH", english.values());
    write_table(&mut code, "GERMAN", german.values());
    let target = PathBuf::from(std::env::var_os("OUT_DIR").expect("set by cargo"));
    std::fs::write(target.join("texts.rs"), code).expect("the folder for the output is writable");
}

/// Reads `locales/<language>.json`: sections with texts. The key of a text
/// is `<section>.<name>`.
fn read(language: &str) -> BTreeMap<String, String> {
    let path = Path::new("locales").join(format!("{language}.json"));
    let content = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let sections: BTreeMap<String, BTreeMap<String, Value>> = serde_json::from_str(&content)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let mut texts = BTreeMap::new();
    for (section, entries) in sections {
        for (name, text) in entries {
            let Value::String(text) = text else {
                panic!("{}: {section}.{name} is no text", path.display());
            };
            texts.insert(format!("{section}.{name}"), text);
        }
    }
    texts
}

fn compare(english: &BTreeMap<String, String>, german: &BTreeMap<String, String>) {
    let mut problems = Vec::new();
    for (key, text) in english {
        match german.get(key) {
            None => problems.push(format!("{key} is missing in de.json")),
            Some(translation) if placeholders(text) != placeholders(translation) => {
                problems.push(format!("{key} has other placeholders in de.json"));
            }
            Some(_) => {}
        }
    }
    for key in german.keys().filter(|key| !english.contains_key(*key)) {
        problems.push(format!("{key} is missing in en.json"));
    }
    assert!(
        problems.is_empty(),
        "the texts in locales/ do not match:\n{}",
        problems.join("\n")
    );
}

/// The names in braces.
fn placeholders(text: &str) -> BTreeSet<&str> {
    text.split('{')
        .skip(1)
        .map(|part| part.split_once('}').map_or(part, |(name, _)| name))
        .collect()
}

fn write_table<'a>(
    code: &mut String,
    name: &str,
    texts: impl ExactSizeIterator<Item = &'a String>,
) {
    let _ = writeln!(code, "pub static {name}: [&str; {}] = [", texts.len());
    for text in texts {
        let _ = writeln!(code, "    {text:?},");
    }
    code.push_str("];\n");
}
