// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Language of the texts: the one of the environment variable
//! [`VARIABLE`], the one chosen in the preferences or the display language of
//! Windows, in this order.

use netmorph_core::preferences::UserPreferences;
use netmorph_i18n::Language;

use crate::imp;

/// Environment variable with the language code, `de` or `en`. Scripts that
/// read the output set it, so that the output does not depend on the user.
pub const VARIABLE: &str = "NETMORPH_LANGUAGE";

/// Display language of the current user; English if netmorph has no texts in
/// it or it cannot be read.
pub fn of_user() -> Language {
    from_tag(imp::language::of_user())
}

/// Display language of the computer, for programs without a user such as the
/// service; English if netmorph has no texts in it or it cannot be read.
pub fn of_system() -> Language {
    from_tag(imp::language::of_system())
}

/// Sets the language of a program the user runs: that of [`VARIABLE`], of
/// the preferences or of Windows.
pub fn set_for_user() {
    let chosen = from_environment().or_else(|| {
        crate::preferences_path()
            .ok()
            .and_then(|path| UserPreferences::load(&path).language)
    });
    set_chosen(chosen);
}

fn from_environment() -> Option<Language> {
    std::env::var(VARIABLE)
        .ok()
        .and_then(|code| Language::from_code(&code))
}

/// Sets the language of the process to the chosen one, without one to that
/// of Windows.
pub fn set_chosen(chosen: Option<Language>) {
    netmorph_i18n::set_language(chosen.unwrap_or_else(of_user));
}

fn from_tag(tag: Option<String>) -> Language {
    tag.map_or(Language::default(), |tag| Language::from_tag(&tag))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unreadable_language_is_english() {
        assert_eq!(from_tag(None), Language::English);
        assert_eq!(from_tag(Some("de-CH".to_owned())), Language::German);
    }

    #[test]
    #[cfg(windows)]
    fn windows_tells_its_display_languages() {
        for tag in [imp::language::of_user(), imp::language::of_system()] {
            let tag = tag.expect("a language");
            assert!(tag.len() >= 2 && !tag.contains('\0'), "{tag:?}");
        }
    }
}
