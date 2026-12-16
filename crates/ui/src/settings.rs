// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Area "Settings" of the main window: what clicks on the tray icon do,
//! the start with Windows, the automatic activation before sign-in and the
//! encryption of the profiles.

use netmorph_core::preferences::{AutomationNotice, TrayAction};

/// Text of a tray action in the settings.
pub fn action_label(action: TrayAction) -> &'static str {
    match action {
        TrayAction::NetworkInfo => "Show network info",
        TrayAction::MainWindow => "Open the main window",
        TrayAction::ProfileMenu => "Open the profile menu",
        TrayAction::Nothing => "Nothing",
    }
}

/// Text of a choice of what the user is told about an automatic activation.
pub fn notice_label(notice: AutomationNotice) -> &'static str {
    match notice {
        AutomationNotice::Countdown => "Countdown with cancel",
        AutomationNotice::Notification => "Notification",
        AutomationNotice::Silent => "Nothing",
    }
}

/// What the choice means, below it.
pub fn notice_hint(notice: AutomationNotice) -> &'static str {
    match notice {
        AutomationNotice::Countdown => {
            "A window at the tray icon counts down 10 seconds before a profile is activated \
             automatically. \"Cancel\" calls the activation off. The result comes as a \
             notification."
        }
        AutomationNotice::Notification => {
            "A notification tells which profile was activated automatically and whether that \
             worked."
        }
        AutomationNotice::Silent => {
            "Profiles are activated automatically without a message. Failures are in the log \
             of the area \"Automation\" only."
        }
    }
}

/// Text of the switch for the automatic activation before sign-in.
pub const BEFORE_SIGN_IN_LABEL: &str = "Before sign-in";

/// What the switch means, below it.
pub const BEFORE_SIGN_IN_HINT: &str = "Lets the service activate the first profile whose \
    conditions are met while nobody is signed in, for example at the sign-in screen after the \
    start of the computer. Only settings of the computer are applied, not those marked \
    \"user\". The switch counts for all users of this computer.";

/// Text of the switch for the encryption of the profile file.
pub const ENCRYPTION_LABEL: &str = "Encrypt profiles";

/// What the switch means, below it.
pub const ENCRYPTION_HINT: &str = "Encrypts the file with all profiles and its backups, so that \
    only the service on this computer can read them. After a new installation of Windows they \
    are lost; an export is not encrypted and can be read anywhere. The switch counts for all \
    users of this computer.";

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
                self.error = Some(format!("The setting cannot be read: {error}"));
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
            Err(error) => self.error = Some(format!("The setting was not saved: {error}")),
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
            Self::ForAllUsers => {
                Some("Set for all users of this computer by an administrator.".to_owned())
            }
            Self::OtherProgram(command) => Some(format!(
                "The entry starts another copy of netmorph: {command}. Switch it off and on to \
                 start this one."
            )),
            Self::DisabledInWindows => Some(
                "Switched off in the startup apps of Windows. Switching it on here allows it \
                 again."
                    .to_owned(),
            ),
            Self::Failed(error) => {
                Some(format!("The start with Windows cannot be changed: {error}"))
            }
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
