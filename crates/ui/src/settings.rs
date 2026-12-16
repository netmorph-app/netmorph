// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Area "Settings" of the main window: the language, what clicks on the tray
//! icon do, the start with Windows, the automatic activation before sign-in and the
//! encryption of the profiles.

use netmorph_core::preferences::{AutomationNotice, TrayAction};
use netmorph_i18n::{Language, tr};

/// The languages the settings offer, `None` for that of Windows.
pub const LANGUAGES: [Option<Language>; 3] =
    [None, Some(Language::German), Some(Language::English)];

/// Text of a language in the settings: its name in the language itself, so
/// that it is found whatever the language is.
pub fn language_label(language: Option<Language>) -> &'static str {
    language.map_or_else(
        || tr!("settings.language-of-windows"),
        Language::native_name,
    )
}

/// Text of a tray action in the settings.
pub fn action_label(action: TrayAction) -> &'static str {
    match action {
        TrayAction::NetworkInfo => tr!("settings.show-network-info"),
        TrayAction::MainWindow => tr!("settings.open-the-main-window"),
        TrayAction::ProfileMenu => tr!("settings.open-the-profile-menu"),
        TrayAction::Nothing => tr!("settings.nothing"),
    }
}

/// Text of a choice of what the user is told about an automatic activation.
pub fn notice_label(notice: AutomationNotice) -> &'static str {
    match notice {
        AutomationNotice::Countdown => tr!("settings.countdown-with-cancel"),
        AutomationNotice::Notification => tr!("settings.notification"),
        AutomationNotice::Silent => tr!("settings.nothing"),
    }
}

/// What the choice means, below it.
pub fn notice_hint(notice: AutomationNotice) -> &'static str {
    match notice {
        AutomationNotice::Countdown => {
            tr!("settings.a-window-at-the-tray")
        }
        AutomationNotice::Notification => {
            tr!("settings.a-notification-tells-which-profile")
        }
        AutomationNotice::Silent => {
            tr!("settings.profiles-are-activated-automatically-without")
        }
    }
}

/// Text of the switch for the automatic activation before sign-in.
pub fn before_sign_in_label() -> &'static str {
    tr!("settings.before-sign-in")
}

/// What the switch means, below it.
pub fn before_sign_in_hint() -> &'static str {
    tr!("settings.lets-the-service-activate-the")
}

/// Text of the switch for the encryption of the profile file.
pub fn encryption_label() -> &'static str {
    tr!("settings.encrypt-profiles")
}

/// What the switch means, below it.
pub fn encryption_hint() -> &'static str {
    tr!("settings.encrypts-the-file-with-all")
}

/// A switch for a setting the service keeps, such as the automatic
/// activation before sign-in. It works once the service has told the
/// setting.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServiceSwitch {
    /// The setting of the service, `None` until it has answered.
    value: Option<bool>,
    /// The value the service is asked to save.
    saving: Option<bool>,
    error: Option<String>,
}

impl ServiceSwitch {
    /// Whether the switch is shown switched on: the value being saved, or
    /// the one of the service.
    pub fn is_on(&self) -> bool {
        self.saving.or(self.value).unwrap_or_default()
    }

    /// Whether the user can switch: the service has answered and no change
    /// is on its way.
    pub fn is_ready(&self) -> bool {
        self.value.is_some() && self.saving.is_none()
    }

    /// The user switched. Returns whether to ask the service to save.
    pub fn switch(&mut self, on: bool) -> bool {
        if !self.is_ready() || self.value == Some(on) {
            return false;
        }
        self.saving = Some(on);
        self.error = None;
        true
    }

    /// The service told the setting or why it cannot. A change on its way
    /// stays.
    pub fn loaded(&mut self, result: Result<bool, String>) {
        match result {
            Ok(on) => {
                self.value = Some(on);
                self.error = None;
            }
            Err(error) => {
                self.value = None;
                self.error = Some(tr!("settings.the-setting-cannot-be-read", error));
            }
        }
    }

    /// The service saved the setting or told why it cannot; then the
    /// switch goes back.
    pub fn saved(&mut self, result: Result<bool, String>) {
        self.saving = None;
        match result {
            Ok(on) => {
                self.value = Some(on);
                self.error = None;
            }
            Err(error) => self.error = Some(tr!("common.the-setting-was-not-saved", error)),
        }
    }

    /// Note below the switch.
    pub fn note(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

/// The start with Windows as the settings show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutostartState {
    /// There is no entry.
    Off,
    /// The entry starts this program.
    On,
    /// An entry for all users starts the program. Only an administrator
    /// changes it.
    ForAllUsers,
    /// The entry starts another copy of the program, e.g. from another
    /// folder.
    OtherProgram(String),
    /// The user switched the entry off in the startup apps of Windows.
    DisabledInWindows,
    /// The entry cannot be read or changed.
    Failed(String),
}

impl AutostartState {
    /// The state from the entry in the system, `None` without entry.
    /// `entry` is the command line and whether Windows switched it off,
    /// `expected` the command line of this program.
    pub fn from_entry(entry: Option<(&str, bool)>, expected: &str) -> Self {
        match entry {
            None => Self::Off,
            Some((_, true)) => Self::DisabledInWindows,
            Some((command, false)) if command.eq_ignore_ascii_case(expected) => Self::On,
            Some((command, false)) => Self::OtherProgram(command.to_owned()),
        }
    }

    /// Whether the switch is on.
    pub fn is_on(&self) -> bool {
        matches!(self, Self::On | Self::ForAllUsers | Self::OtherProgram(_))
    }

    /// Whether the user can switch it.
    pub fn can_change(&self) -> bool {
        *self != Self::ForAllUsers
    }

    /// Note below the switch.
    pub fn note(&self) -> Option<String> {
        match self {
            Self::Off | Self::On => None,
            Self::ForAllUsers => Some(tr!("settings.set-for-all-users-of").to_owned()),
            Self::OtherProgram(command) => {
                Some(tr!("settings.the-entry-starts-another-copy", command))
            }
            Self::DisabledInWindows => Some(tr!("settings.switched-off-in-the-startup").to_owned()),
            Self::Failed(error) => Some(tr!("settings.the-start-with-windows-cannot", error)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMMAND: &str = r#""C:\netmorph\netmorph-app.exe" --tray"#;

    #[test]
    fn state_follows_the_entry() {
        assert_eq!(
            AutostartState::from_entry(None, COMMAND),
            AutostartState::Off
        );
        let on = AutostartState::from_entry(Some((&COMMAND.to_uppercase(), false)), COMMAND);
        assert_eq!(on, AutostartState::On);
        assert!(on.is_on());
        assert_eq!(on.note(), None);

        let off = AutostartState::from_entry(Some((COMMAND, true)), COMMAND);
        assert_eq!(off, AutostartState::DisabledInWindows);
        assert!(!off.is_on());
        assert!(off.note().unwrap().contains("startup apps"));

        let other = AutostartState::from_entry(Some((r#""D:\x.exe" --tray"#, false)), COMMAND);
        assert!(other.is_on());
        assert!(other.note().unwrap().contains(r"D:\x.exe"));

        let all = AutostartState::ForAllUsers;
        assert!(all.is_on() && !all.can_change() && other.can_change());
        assert!(all.note().unwrap().contains("all users"));
    }

    #[test]
    fn a_switch_follows_the_service() {
        let mut switch = ServiceSwitch::default();
        assert!(!switch.is_on() && !switch.is_ready());
        // Not before the service has answered.
        assert!(!switch.switch(true));
        switch.loaded(Ok(false));
        assert!(switch.is_ready() && !switch.is_on());
        assert!(!switch.switch(false), "nothing to change");

        assert!(switch.switch(true));
        assert!(switch.is_on() && !switch.is_ready());
        assert!(!switch.switch(false), "one change at a time");
        // A reading that arrives meanwhile does not move the switch.
        switch.loaded(Ok(false));
        assert!(switch.is_on());
        switch.saved(Ok(true));
        assert!(switch.is_on() && switch.is_ready());
        assert_eq!(switch.note(), None);

        // A failure puts the switch back and says why.
        assert!(switch.switch(false));
        assert!(!switch.is_on());
        switch.saved(Err("no folder".to_owned()));
        assert!(switch.is_on() && switch.is_ready());
        assert_eq!(switch.note(), Some("The setting was not saved: no folder"));

        switch.loaded(Err("the service is not running".to_owned()));
        assert!(!switch.is_ready() && !switch.is_on());
        assert_eq!(
            switch.note(),
            Some("The setting cannot be read: the service is not running")
        );
        switch.loaded(Ok(true));
        assert!(switch.is_on() && switch.note().is_none());
    }

    #[test]
    fn every_language_is_offered_by_its_own_name() {
        for language in Language::ALL {
            assert!(LANGUAGES.contains(&Some(language)));
        }
        assert_eq!(language_label(Some(Language::German)), "Deutsch");
        assert_eq!(language_label(None), "Language of Windows");
        netmorph_i18n::with_language(Language::German, || {
            assert_eq!(language_label(Some(Language::English)), "English");
            assert_eq!(language_label(None), "Sprache von Windows");
        });
    }

    #[test]
    fn every_action_has_a_label() {
        for action in TrayAction::ALL {
            assert!(!action_label(action).is_empty());
        }
    }

    #[test]
    fn every_notice_has_a_label_and_a_hint() {
        let labels: std::collections::BTreeSet<_> = AutomationNotice::ALL
            .into_iter()
            .map(notice_label)
            .collect();
        assert_eq!(labels.len(), AutomationNotice::ALL.len());
        for notice in AutomationNotice::ALL {
            assert!(notice_hint(notice).ends_with('.'));
        }
    }
}
