// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Administration mode in the user interface: what the service told about
//! it and the dialog that asks for the administrator password.
//!
//! The service enforces the rules. The app uses them to ask for the password
//! before an action starts, to show what is locked, and for what only the
//! app can hold back: exiting and the preferences of the user. Design:
//! `docs/service.md#administration-mode`.

use netmorph_core::administration::{Category, Protection, Rules, password_problem};
use netmorph_core::profile::ItemId;
use netmorph_i18n::tr;
use netmorph_protocol::message::{AdministrationState, Password};

use crate::main_window::Effect;

/// What the administration mode does, above its settings.
pub fn administration_hint() -> &'static str {
    tr!("administration.an-administrator-password-protects-parts")
}

/// What the locked profiles are, below the switches.
pub fn locked_profiles_hint() -> &'static str {
    tr!("administration.a-locked-profile-can-be")
}

/// What a protected action covers, below its switch.
pub fn protection_hint(protection: Protection) -> &'static str {
    match protection {
        Protection::Exit => {
            tr!("administration.exit-in-the-tray-menu")
        }
        Protection::Activate => {
            tr!("administration.also-holds-back-the-automatic")
        }
        Protection::EditProfiles => tr!("administration.adding-changing-moving-importing-and"),
        Protection::Settings => tr!("administration.this-area-and-the-switch"),
        Protection::Updates => {
            tr!("administration.installing-a-new-version-within")
        }
    }
}

/// The administration mode as the service told it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdministrationInfo {
    /// Whether the mode is on and locked for the user.
    pub state: AdministrationState,
    /// What needs the password.
    pub rules: Rules,
}

/// A request about the administration mode, carried out by the service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdministrationRequest {
    /// Unlock the mode with this password.
    Unlock(Password),
    /// Lock the mode again.
    Lock,
    /// Set or change the password.
    SetPassword(Password),
    /// Remove the password and the rules.
    RemovePassword,
    /// Change the rules.
    SaveRules(Rules),
}

/// What the window knows about the administration mode.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AdministrationMode {
    info: Option<AdministrationInfo>,
    running: bool,
    error: Option<String>,
}

impl AdministrationMode {
    /// State of the mode, `None` until the service has told it.
    pub fn state(&self) -> Option<&AdministrationState> {
        self.info.as_ref().map(|info| &info.state)
    }

    /// Whether the user has unlocked the mode.
    pub fn is_unlocked(&self) -> bool {
        self.state() == Some(&AdministrationState::Unlocked)
    }

    /// Whether the rules apply to the user.
    pub fn is_locked(&self) -> bool {
        matches!(
            self.state(),
            Some(AdministrationState::Locked | AdministrationState::Damaged { .. })
        )
    }

    /// The rules, `None` until the service has told them.
    pub fn rules(&self) -> Option<&Rules> {
        self.info.as_ref().map(|info| &info.rules)
    }

    /// Whether the switches can be used: unlocked and no change running.
    pub fn can_change(&self) -> bool {
        self.is_unlocked() && !self.running
    }

    /// Whether a request runs.
    pub fn is_running(&self) -> bool {
        self.running
    }

    /// Whether the action needs the password, locked or not.
    pub fn protects(&self, protection: Protection) -> bool {
        self.rules()
            .is_some_and(|rules| rules.protected.contains(&protection))
    }

    /// Whether the settings of the category need the password.
    pub fn restricts(&self, category: Category) -> bool {
        self.rules()
            .is_some_and(|rules| rules.restricted_categories.contains(&category))
    }

    /// Whether the profile is locked.
    pub fn locks(&self, profile: ItemId) -> bool {
        self.rules()
            .is_some_and(|rules| rules.locked_profiles.contains(&profile))
    }

    /// Note of the settings: a damaged file or the last error.
    pub fn note(&self) -> Option<String> {
        match self.state() {
            Some(AdministrationState::Damaged { reason }) => Some(tr!(
                "administration.everything-is-protected-because-the",
                reason
            )),
            _ => self.error.clone(),
        }
    }

    /// What of a profile the user cannot change without the password, for
    /// the note above the editor.
    pub(crate) fn profile_note(&self, profile: ItemId) -> Option<String> {
        let rules = self.rules().filter(|_| self.is_locked())?;
        if rules.protected.contains(&Protection::EditProfiles) {
            return Some(tr!("administration.changes-of-profiles-need-the").to_owned());
        }
        if rules.locked_profiles.contains(&profile) {
            return Some(tr!("administration.this-profile-is-locked-changes").to_owned());
        }
        let categories: Vec<&str> = rules
            .restricted_categories
            .iter()
            .map(|category| category.label())
            .collect();
        (!categories.is_empty()).then(|| {
            tr!(
                "administration.changes-of-these-settings-need",
                categories = categories.join(", ")
            )
        })
    }

    pub(crate) fn set_info(&mut self, info: AdministrationInfo) {
        self.info = Some(info);
        self.error = None;
    }

    /// The service refused something: the mode is locked, whatever was
    /// known before.
    pub(crate) fn set_locked(&mut self) {
        if let Some(info) = &mut self.info
            && info.state == AdministrationState::Unlocked
        {
            info.state = AdministrationState::Locked;
        }
    }

    pub(crate) fn set_error(&mut self, error: Option<String>) {
        self.error = error;
    }

    pub(crate) fn set_running(&mut self, running: bool) {
        self.running = running;
    }
}

/// What goes on once the mode is unlocked.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum AfterUnlock {
    Nothing,
    /// Carry out again what the service refused.
    Retry {
        effect: Box<Effect>,
        /// Why the service refused, for the status line after "Cancel".
        refusal: String,
    },
    Activate(ItemId),
    Quit,
}

/// What the password dialog asks for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PasswordPurpose {
    /// The administrator password.
    Unlock {
        /// Why it is asked.
        reason: String,
        then: AfterUnlock,
    },
    /// A new password, typed twice.
    New {
        /// Whether one is set already.
        change: bool,
    },
}

/// The dialog that asks for the administrator password or for a new one.
/// The typed text stays in the fields of the view.
#[derive(Debug, Clone, PartialEq)]
pub struct PasswordDialog {
    pub(crate) purpose: PasswordPurpose,
    pub(crate) checking: bool,
    pub(crate) error: Option<String>,
}

impl PasswordDialog {
    pub(crate) fn new(purpose: PasswordPurpose) -> Self {
        Self {
            purpose,
            checking: false,
            error: None,
        }
    }

    /// Headline.
    pub fn title(&self) -> &'static str {
        match self.purpose {
            PasswordPurpose::Unlock { .. } => tr!("common.administrator-password"),
            PasswordPurpose::New { change: false } => {
                tr!("administration.set-the-administrator-password")
            }
            PasswordPurpose::New { change: true } => {
                tr!("administration.change-the-administrator-password")
            }
        }
    }

    /// Text below the headline.
    pub fn text(&self) -> &str {
        match &self.purpose {
            PasswordPurpose::Unlock { reason, .. } => reason,
            PasswordPurpose::New { .. } => {
                tr!("administration.a-forgotten-password-can-be")
            }
        }
    }

    /// Whether the password is typed twice.
    pub fn asks_twice(&self) -> bool {
        matches!(self.purpose, PasswordPurpose::New { .. })
    }

    /// Text of the button that goes on.
    pub fn confirm_label(&self) -> &'static str {
        match self.purpose {
            PasswordPurpose::Unlock { .. } => tr!("administration.unlock"),
            PasswordPurpose::New { .. } => tr!("administration.set-password"),
        }
    }

    /// Whether the service checks the password now.
    pub fn is_checking(&self) -> bool {
        self.checking
    }

    /// Why the last try failed.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The request for what was typed, or what is wrong with it.
    pub(crate) fn request(
        &self,
        password: &str,
        repeated: &str,
    ) -> Result<AdministrationRequest, String> {
        match self.purpose {
            PasswordPurpose::Unlock { .. } if password.is_empty() => {
                Err(tr!("administration.type-the-password").to_owned())
            }
            PasswordPurpose::Unlock { .. } => {
                Ok(AdministrationRequest::Unlock(Password::new(password)))
            }
            PasswordPurpose::New { .. } => {
                if let Some(problem) = password_problem(password) {
                    Err(problem)
                } else if password != repeated {
                    Err(tr!("common.the-passwords-differ").to_owned())
                } else {
                    Ok(AdministrationRequest::SetPassword(Password::new(password)))
                }
            }
        }
    }
}

/// The text with a capital first letter and a full stop.
pub(crate) fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => format!("{}{}.", first.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}
