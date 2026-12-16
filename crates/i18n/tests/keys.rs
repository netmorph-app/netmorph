// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Every text of the locale files is used by the sources.

use std::fs;
use std::path::{Path, PathBuf};

/// Sections with keys built at run time; the programs check them, see
/// `netmorph_i18n::help::differences`.
const CHECKED_ELSEWHERE: &str = "help-";

fn sources(folder: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).expect("a readable folder") {
        let path = entry.expect("a readable entry").path();
        if path.is_dir() {
            sources(&path, files);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            files.push(path);
        }
    }
}

#[test]
fn every_text_is_used() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    sources(crates, &mut files);
    assert!(files.len() > 100, "only {} files found", files.len());
    let text: String = files
        .iter()
        .map(|file| fs::read_to_string(file).expect("a readable file"))
        .collect();
    let unused: Vec<_> = netmorph_i18n::keys()
        .filter(|key| !key.starts_with(CHECKED_ELSEWHERE))
        .filter(|key| !text.contains(&format!("\"{key}\"")))
        .collect();
    assert!(unused.is_empty(), "texts without use: {unused:#?}");
}
