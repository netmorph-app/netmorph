// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Editor of one profile: the saved profile and the working copy of the
//! fields the editor shows.
//!
//! The editor has a tab for each subprofile with its name, its switch, its
//! adapter, its first settings `ipv4` and `ipv6` and, under "Further
//! settings", its first setting `adapter-state`, the settings of the driver
//! and the network of [`AdapterForm`] and the further TCP/IP settings of
//! [`TcpipForm`]. Tabs are added, removed and moved
//! in the working copy; "Save" stores them. A profile without subprofile
//! shows one tab and gets the subprofile when the user sets something in
//! it. The editor also changes the note of the profile and takes settings
//! copied from another profile. Everything else of the profile is kept as
//! saved. Design: `docs/user-interface.md#tabs-and-subprofiles`,
//! `docs/user-interface.md#profile-tree`.

use std::collections::BTreeSet;
use std::fmt;
use std::mem;

use netmorph_core::adapter::{
    AdapterId, AdapterKind, AdapterReference, FixedAdapter, NetworkAdapter,
};
use netmorph_core::adapter_state::{AdapterAction, AdapterStateSetting};
use netmorph_core::automation::{Automation, ConditionKind, MatchMode};
use netmorph_core::profile::{ItemId, Profile, Subprofile};
use netmorph_core::setting::{Setting, SettingIssue, SettingKind};
use netmorph_i18n::tr;

use crate::adapter_choice::same_choice;
use crate::adapter_form::{AdapterForm, AdapterSetting};
use crate::automation_form::AutomationForm;
use crate::ip_form::{FieldError, IpFamily, IpForm};
use crate::profile_list::MAX_NAME_LEN;
use crate::tcpip_form::{TcpipForm, TcpipSetting};

/// Name of a new subprofile, and of the one the editor adds to a profile
/// without subprofile.
pub fn new_subprofile_name() -> &'static str {
    tr!("common.network")
}

/// Why the working copy cannot be saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// The profile name is invalid.
    Name(String),
    /// The name of a subprofile is invalid.
    SubprofileName {
        /// Index of the tab.
        tab: usize,
        /// What is wrong.
        error: SubprofileNameError,
    },
    /// A field has invalid text. With several tabs the label starts with
    /// the name of the tab.
    Field(FieldError),
    /// A further TCP/IP setting of a tab has an error.
    Tcpip {
        /// Name of the tab, if the profile has several.
        tab: Option<String>,
        /// The setting with the error.
        setting: TcpipSetting,
        /// What is wrong.
        message: String,
    },
    /// A setting of the driver or the network of a tab has an error.
    Adapter {
        /// Name of the tab, if the profile has several.
        tab: Option<String>,
        /// The setting with the error.
        setting: AdapterSetting,
        /// What is wrong.
        message: String,
    },
    /// The conditions for the automatic activation have an error.
    Automation(String),
    /// The setting `ipv4` or `ipv6` of a tab has an error.
    Setting {
        /// Name of the tab, if the profile has several.
        tab: Option<String>,
        /// The setting with the error.
        family: IpFamily,
        /// What is wrong.
        message: String,
    },
}

impl Problem {
    /// Text for the user, e.g. `Address 2: Not a valid IPv4 address`.
    pub fn text(&self) -> String {
        match self {
            Self::Name(message) => tr!("editor.name", message),
            Self::SubprofileName { tab, error } => tr!("editor.subprofile", tab = tab + 1, error),
            Self::Field(error) => format!("{}: {}", error.label, error.message),
            Self::Automation(message) => tr!("editor.automation", message),
            Self::Setting {
                tab: None,
                family,
                message,
            } => format!("{family}: {message}"),
            Self::Setting {
                tab: Some(tab),
                family,
                message,
            } => format!("{tab}, {family}: {message}"),
            Self::Tcpip {
                tab: None,
                setting,
                message,
            } => format!("{setting}: {message}"),
            Self::Tcpip {
                tab: Some(tab),
                setting,
                message,
            } => format!("{tab}, {setting}: {message}"),
            Self::Adapter {
                tab: None,
                setting,
                message,
            } => format!("{setting}: {message}"),
            Self::Adapter {
                tab: Some(tab),
                setting,
                message,
            } => format!("{tab}, {setting}: {message}"),
        }
    }
}

/// Why the name of a subprofile was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubprofileNameError {
    /// The name is empty or consists of whitespace only.
    Empty,
    /// The name is longer than [`MAX_NAME_LEN`] characters.
    TooLong,
    /// Another subprofile of the profile has this name (case is ignored).
    Duplicate,
}

impl fmt::Display for SubprofileNameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str(tr!("editor.enter-a-subprofile-name")),
            Self::TooLong => f.write_str(&tr!(
                "editor.a-subprofile-name-has-at",
                max_name_len = MAX_NAME_LEN
            )),
            Self::Duplicate => f.write_str(tr!("editor.another-subprofile-has-this-name")),
        }
    }
}

/// What "One per adapter" did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PerAdapterOutcome {
    /// This many subprofiles were added.
    Added(usize),
    /// There is no LAN or WLAN adapter the user has not hidden.
    NoAdapters,
    /// Every such adapter already has a subprofile.
    AllPresent,
}

/// The fields of one tab.
#[derive(Debug, Clone, PartialEq)]
struct TabFields {
    /// The subprofile as saved, or a new one; keeps what the editor does not
    /// show, such as further settings.
    base: Subprofile,
    name: String,
    apply: bool,
    adapter: Option<AdapterReference>,
    ipv4: IpForm,
    ipv6: IpForm,
    adapter_state: AdapterStateSetting,
    adapter_state_apply: bool,
    adapter_form: AdapterForm,
    tcpip: TcpipForm,
}

impl TabFields {
    fn new(subprofile: Subprofile) -> Self {
        let (adapter_state, adapter_state_apply) =
            adapter_state_setting(&subprofile).unwrap_or_default();
        Self {
            name: subprofile.name.clone(),
            apply: subprofile.apply,
            adapter: subprofile.adapter.clone(),
            ipv4: first_setting(&subprofile, |kind| match kind {
                SettingKind::Ipv4(setting) => Some(setting),
                _ => None,
            })
            .map_or_else(
                || IpForm::new(IpFamily::V4),
                |(setting, apply)| IpForm::ipv4(setting, apply),
            ),
            ipv6: first_setting(&subprofile, |kind| match kind {
                SettingKind::Ipv6(setting) => Some(setting),
                _ => None,
            })
            .map_or_else(
                || IpForm::new(IpFamily::V6),
                |(setting, apply)| IpForm::ipv6(setting, apply),
            ),
            adapter_state,
            adapter_state_apply,
            adapter_form: AdapterForm::from_subprofile(&subprofile),
            tcpip: TcpipForm::from_subprofile(&subprofile),
            base: subprofile,
        }
    }

    /// Whether the tab holds nothing a new subprofile would not hold.
    fn is_empty(&self) -> bool {
        self.name.trim() == new_subprofile_name()
            && self.apply
            && self.adapter.is_none()
            && [&self.ipv4, &self.ipv6]
                .iter()
                .all(|form| !form.apply() && form.is_default())
            && !self.adapter_state_apply
            && self.adapter_state == AdapterStateSetting::default()
            && self.adapter_form.is_empty()
            && self.tcpip.is_empty()
            && self.base.settings.is_empty()
    }
}

/// The saved state of a profile and the working copy.
#[derive(Debug, Clone, PartialEq)]
pub struct ProfileEditor {
    saved: Profile,
    name: String,
    note: String,
    automation: AutomationForm,
    tabs: Vec<TabFields>,
    selected: usize,
    generation: u64,
    panel: Option<Panel>,
}

/// A setting with more than one field, which the side panel shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Panel {
    /// A further TCP/IP setting.
    Tcpip(TcpipSetting),
    /// A setting of the driver of the adapter.
    Adapter(AdapterSetting),
    /// The conditions for the automatic activation of the profile.
    Automation,
}

impl Panel {
    /// Whether the setting has a side panel.
    pub fn exists(self) -> bool {
        match self {
            Self::Tcpip(setting) => setting.has_panel(),
            Self::Adapter(setting) => setting.has_panel(),
            Self::Automation => true,
        }
    }

    /// Name of the setting.
    pub fn label(self) -> &'static str {
        match self {
            Self::Tcpip(setting) => setting.label(),
            Self::Adapter(setting) => setting.label(),
            Self::Automation => tr!("common.automation"),
        }
    }
}

impl ProfileEditor {
    /// The editor for a saved profile, without changes.
    pub fn new(profile: Profile) -> Self {
        let mut editor = Self {
            name: String::new(),
            note: String::new(),
            automation: AutomationForm::default(),
            tabs: Vec::new(),
            selected: 0,
            generation: 0,
            panel: None,
            saved: profile,
        };
        editor.load_fields();
        editor
    }

    fn load_fields(&mut self) {
        self.name.clone_from(&self.saved.name);
        self.note = self.saved.note.clone().unwrap_or_default();
        self.automation = AutomationForm::new(&self.saved.automation.clone().unwrap_or_default());
        self.tabs = self
            .saved
            .subprofiles
            .iter()
            .cloned()
            .map(TabFields::new)
            .collect();
        self.ensure_tab();
        self.selected = self.selected.min(self.tabs.len() - 1);
        self.generation += 1;
    }

    /// A profile without subprofile shows one empty tab.
    fn ensure_tab(&mut self) {
        if self.tabs.is_empty() {
            self.tabs
                .push(TabFields::new(Subprofile::new(new_subprofile_name())));
        }
    }

    /// The profile as saved.
    pub fn saved(&self) -> &Profile {
        &self.saved
    }

    /// ID of the profile.
    pub fn id(&self) -> ItemId {
        self.saved.id
    }

    /// Counts the times the fields shown were replaced from outside: loaded,
    /// discarded, read from the system, another tab chosen or the tabs
    /// changed. The view then refills its input fields; changes the user
    /// types do not count.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The name as typed.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Changes the name.
    pub fn set_name(&mut self, name: &str) {
        name.clone_into(&mut self.name);
    }

    /// The note as typed.
    pub fn note(&self) -> &str {
        &self.note
    }

    /// Changes the note. Saved without whitespace at the start and end; an
    /// empty note is no note.
    pub fn set_note(&mut self, note: &str) {
        note.clone_into(&mut self.note);
    }

    // --- automation ---------------------------------------------------

    /// The conditions for the automatic activation as set in the editor.
    /// Without a condition the profile is saved without them.
    pub fn automation(&self) -> &AutomationForm {
        &self.automation
    }

    /// The conditions, to change them.
    pub fn automation_mut(&mut self) -> &mut AutomationForm {
        &mut self.automation
    }

    /// Whether the automation considers the profile.
    pub fn set_automation_apply(&mut self, apply: bool) {
        self.automation.set_apply(apply);
    }

    /// Chooses how the conditions are combined.
    pub fn set_match_mode(&mut self, mode: MatchMode) {
        self.automation.set_match_mode(mode);
    }

    /// Adds a condition of the kind with its first values.
    pub fn add_condition(&mut self, kind: ConditionKind) {
        self.automation.add(kind);
    }

    /// What the profile stores: nothing without a condition, and the saved
    /// value as long as the editor shows it. The error of the first
    /// condition that cannot be saved otherwise.
    fn automation_value(&self) -> Result<Option<Automation>, String> {
        let automation = self.automation.to_automation()?;
        Ok(
            if self.saved.automation.clone().unwrap_or_default() == automation {
                self.saved.automation.clone()
            } else if automation.conditions.is_empty() {
                None
            } else {
                Some(automation)
            },
        )
    }

    // --- tabs ---------------------------------------------------------

    /// Texts of the tabs: the names of the subprofiles as typed.
    pub fn tab_labels(&self) -> Vec<&str> {
        self.tabs.iter().map(|tab| tab.name.as_str()).collect()
    }

    /// Number of tabs.
    pub fn tab_count(&self) -> usize {
        self.tabs.len()
    }

    /// ID of the subprofile of tab `index`.
    pub fn tab_id(&self, index: usize) -> Option<ItemId> {
        self.tabs.get(index).map(|tab| tab.base.id)
    }

    /// Index of the tab shown.
    pub fn selected_tab(&self) -> usize {
        self.selected
    }

    /// Shows another tab; the changes of all tabs are kept.
    pub fn select_tab(&mut self, index: usize) {
        if index < self.tabs.len() && index != self.selected {
            self.selected = index;
            self.generation += 1;
        }
    }

    /// Adds an empty subprofile after the last tab and shows it.
    pub fn add_subprofile(&mut self) {
        let name = self.unique_tab_name(new_subprofile_name());
        self.tabs.push(TabFields::new(Subprofile::new(name)));
        self.selected = self.tabs.len() - 1;
        self.generation += 1;
    }

    /// Adds a subprofile for every LAN and WLAN adapter that is not hidden
    /// and that no tab has as its fixed adapter yet, connected or not. Each
    /// is named like its adapter, bound to it by ID and has no setting yet.
    /// A lone empty tab of a profile without subprofile is replaced. Shows
    /// the first tab added.
    pub fn add_per_adapter(
        &mut self,
        adapters: &[NetworkAdapter],
        hidden: &BTreeSet<AdapterId>,
    ) -> PerAdapterOutcome {
        let candidates: Vec<&NetworkAdapter> = adapters
            .iter()
            .filter(|adapter| {
                matches!(adapter.kind, AdapterKind::Lan | AdapterKind::Wlan)
                    && !hidden.contains(&adapter.id)
            })
            .collect();
        if candidates.is_empty() {
            return PerAdapterOutcome::NoAdapters;
        }
        let present: BTreeSet<AdapterId> = self
            .tabs
            .iter()
            .filter_map(|tab| match &tab.adapter {
                Some(AdapterReference::Fixed(fixed)) => Some(fixed.id),
                _ => None,
            })
            .collect();
        let new: Vec<&NetworkAdapter> = candidates
            .into_iter()
            .filter(|adapter| !present.contains(&adapter.id))
            .collect();
        if new.is_empty() {
            return PerAdapterOutcome::AllPresent;
        }
        if self.placeholder().is_some() {
            self.tabs.clear();
        }
        let first = self.tabs.len();
        for adapter in &new {
            let mut subprofile = Subprofile::new(self.unique_tab_name(&adapter.name));
            subprofile.adapter = Some(AdapterReference::Fixed(FixedAdapter::from_adapter(adapter)));
            self.tabs.push(TabFields::new(subprofile));
        }
        self.selected = first;
        self.generation += 1;
        PerAdapterOutcome::Added(new.len())
    }

    /// Removes tab `index`. The last tab of a profile is replaced by an
    /// empty one, so that the profile is saved without subprofile.
    pub fn remove_subprofile(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        self.tabs.remove(index);
        self.ensure_tab();
        if self.selected > index || self.selected >= self.tabs.len() {
            self.selected = self.selected.saturating_sub(1);
        }
        self.generation += 1;
    }

    /// Moves tab `from` to position `to`; the tab shown stays shown.
    pub fn move_subprofile(&mut self, from: usize, to: usize) {
        if from >= self.tabs.len() || to >= self.tabs.len() || from == to {
            return;
        }
        let shown = self.tabs[self.selected].base.id;
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.selected = self
            .tabs
            .iter()
            .position(|tab| tab.base.id == shown)
            .unwrap_or(0);
        self.generation += 1;
    }

    /// `base`, or `base 2`, `base 3` … if another tab has the name.
    fn unique_tab_name(&self, base: &str) -> String {
        let taken = |name: &str| {
            let lower = name.to_lowercase();
            self.tabs
                .iter()
                .any(|tab| tab.name.trim().to_lowercase() == lower)
        };
        if !taken(base) {
            return base.to_owned();
        }
        (2..)
            .map(|number| format!("{base} {number}"))
            .find(|name| !taken(name))
            .expect("some number is free")
    }

    /// The tab of a profile without subprofile that is not saved as long as
    /// nothing is set in it.
    fn placeholder(&self) -> Option<&TabFields> {
        match self.tabs.as_slice() {
            [tab]
                if tab.is_empty()
                    && !self
                        .saved
                        .subprofiles
                        .iter()
                        .any(|saved| saved.id == tab.base.id) =>
            {
                Some(tab)
            }
            _ => None,
        }
    }

    // --- the tab shown ------------------------------------------------

    /// Name of the subprofile shown, as typed.
    pub fn subprofile_name(&self) -> &str {
        &self.tabs[self.selected].name
    }

    /// Changes the name of the subprofile shown.
    pub fn set_subprofile_name(&mut self, name: &str) {
        name.clone_into(&mut self.tabs[self.selected].name);
    }

    /// The error of the name of the subprofile shown.
    pub fn subprofile_name_error(&self) -> Option<SubprofileNameError> {
        self.check_tab_name(self.selected).err()
    }

    /// Whether the subprofile of tab `index` is applied.
    pub fn subprofile_applies_of(&self, index: usize) -> bool {
        self.tabs.get(index).is_some_and(|tab| tab.apply)
    }

    /// Whether the subprofile shown is applied.
    pub fn subprofile_applies(&self) -> bool {
        self.subprofile_applies_of(self.selected)
    }

    /// Switches the subprofile shown on or off. The content is kept.
    pub fn set_subprofile_apply(&mut self, apply: bool) {
        self.tabs[self.selected].apply = apply;
    }

    /// The adapter of tab `index`.
    pub fn adapter_of(&self, index: usize) -> Option<&AdapterReference> {
        self.tabs.get(index).and_then(|tab| tab.adapter.as_ref())
    }

    /// The adapter of the tab shown.
    pub fn adapter(&self) -> Option<&AdapterReference> {
        self.adapter_of(self.selected)
    }

    /// Chooses the adapter of the tab shown. Choosing the adapter it already
    /// has keeps the stored reference, also if the adapter was renamed since.
    pub fn set_adapter(&mut self, adapter: Option<AdapterReference>) {
        let tab = &mut self.tabs[self.selected];
        if !same_choice(tab.adapter.as_ref(), adapter.as_ref()) {
            tab.adapter = adapter;
        }
    }

    /// The IPv4 cards of the tab shown.
    pub fn ipv4(&self) -> &IpForm {
        self.form(IpFamily::V4)
    }

    /// The IPv4 cards of the tab shown, to change them.
    pub fn ipv4_mut(&mut self) -> &mut IpForm {
        self.form_mut(IpFamily::V4)
    }

    /// The IPv6 cards of the tab shown.
    pub fn ipv6(&self) -> &IpForm {
        self.form(IpFamily::V6)
    }

    /// The IPv6 cards of the tab shown, to change them.
    pub fn ipv6_mut(&mut self) -> &mut IpForm {
        self.form_mut(IpFamily::V6)
    }

    /// The cards of a family of the tab shown.
    pub fn form(&self, family: IpFamily) -> &IpForm {
        let tab = &self.tabs[self.selected];
        match family {
            IpFamily::V4 => &tab.ipv4,
            IpFamily::V6 => &tab.ipv6,
        }
    }

    /// The cards of a family of the tab shown, to change them.
    pub fn form_mut(&mut self, family: IpFamily) -> &mut IpForm {
        let tab = &mut self.tabs[self.selected];
        match family {
            IpFamily::V4 => &mut tab.ipv4,
            IpFamily::V6 => &mut tab.ipv6,
        }
    }

    // --- further settings of the tab shown ------------------------------

    /// Number of setting kinds under "Further settings".
    pub const FURTHER_SETTINGS: usize = 1 + AdapterSetting::ALL.len() + TcpipSetting::ALL.len();

    /// How many of the further settings of the tab shown are applied.
    pub fn further_settings_applied(&self) -> usize {
        usize::from(self.adapter_state_applies())
            + self.adapter_form().applied_count()
            + self.tcpip().applied_count()
    }

    /// The settings of the driver and the network of the tab shown.
    pub fn adapter_form(&self) -> &AdapterForm {
        &self.tabs[self.selected].adapter_form
    }

    /// The settings of the driver and the network of the tab shown, to
    /// change them.
    pub fn adapter_form_mut(&mut self) -> &mut AdapterForm {
        &mut self.tabs[self.selected].adapter_form
    }

    /// The further TCP/IP settings of the tab shown.
    pub fn tcpip(&self) -> &TcpipForm {
        &self.tabs[self.selected].tcpip
    }

    /// The further TCP/IP settings of the tab shown, to change them.
    pub fn tcpip_mut(&mut self) -> &mut TcpipForm {
        &mut self.tabs[self.selected].tcpip
    }

    /// The setting the side panel shows, if it is open. It shows the
    /// setting of the tab shown.
    pub fn panel(&self) -> Option<Panel> {
        self.panel
    }

    /// Opens the side panel for a setting that has one, or closes it if it
    /// shows that setting already.
    pub fn toggle_panel(&mut self, panel: Panel) {
        if panel.exists() {
            self.panel = (self.panel != Some(panel)).then_some(panel);
        }
    }

    /// Closes the side panel.
    pub fn close_panel(&mut self) {
        self.panel = None;
    }

    /// What the setting `adapter-state` of the tab shown does.
    pub fn adapter_action(&self) -> AdapterAction {
        self.tabs[self.selected].adapter_state.action
    }

    /// Chooses what the setting `adapter-state` of the tab shown does.
    pub fn set_adapter_action(&mut self, action: AdapterAction) {
        self.tabs[self.selected].adapter_state.action = action;
    }

    /// Whether the setting `adapter-state` of the tab shown is applied.
    pub fn adapter_state_applies(&self) -> bool {
        self.tabs[self.selected].adapter_state_apply
    }

    /// Switches the setting `adapter-state` of the tab shown on or off. The
    /// action is kept.
    pub fn set_adapter_state_apply(&mut self, apply: bool) {
        self.tabs[self.selected].adapter_state_apply = apply;
    }

    /// Takes a setting read from the system into the tab of subprofile
    /// `subprofile`, keeping the switch. Nothing happens if the tab was
    /// removed in the meantime or for a kind the editor does not show.
    pub fn take_captured(&mut self, subprofile: ItemId, kind: &SettingKind) {
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.base.id == subprofile)
            && (tab.ipv4.set_content(kind)
                || tab.ipv6.set_content(kind)
                || tab.adapter_form.set_content(kind)
                || tab.tcpip.set_content(kind))
        {
            self.generation += 1;
        }
    }

    // --- copying and pasting settings ---------------------------------

    /// The settings of the tab shown as they would be saved, for copying.
    /// Empty for a tab that sets nothing yet.
    pub fn tab_settings(&self) -> Result<Vec<Setting>, Problem> {
        let id = self.tabs[self.selected].base.id;
        Ok(self
            .working_profile()?
            .subprofiles
            .into_iter()
            .find(|subprofile| subprofile.id == id)
            .map(|subprofile| subprofile.settings)
            .unwrap_or_default())
    }

    /// The setting of this kind of the tab shown, as it would be saved;
    /// `None` if the tab does not have it.
    pub fn tab_setting(&self, kind: &str) -> Result<Option<Setting>, Problem> {
        Ok(self
            .tab_settings()?
            .into_iter()
            .find(|setting| setting.kind.name() == kind))
    }

    /// Takes copied settings into the tab shown, each with its switch, in
    /// place of the setting of its kind. Returns how many were taken; kinds
    /// the editor does not show are left out.
    pub fn paste_settings(&mut self, settings: &[Setting]) -> usize {
        let tab = &mut self.tabs[self.selected];
        let mut taken = 0;
        for setting in settings {
            let kind = &setting.kind;
            let done = if let SettingKind::AdapterState(state) = kind {
                tab.adapter_state = *state;
                tab.adapter_state_apply = setting.apply;
                true
            } else if tab.ipv4.set_content(kind) {
                tab.ipv4.set_apply(setting.apply);
                true
            } else if tab.ipv6.set_content(kind) {
                tab.ipv6.set_apply(setting.apply);
                true
            } else if let Some(which) = AdapterSetting::of(kind) {
                tab.adapter_form.set_content(kind);
                tab.adapter_form.set_apply(which, setting.apply);
                true
            } else if let Some(which) = TcpipSetting::of(kind) {
                tab.tcpip.set_content(kind);
                tab.tcpip.set_apply(which, setting.apply);
                tab.tcpip.set_delay_seconds(which, setting.delay_seconds);
                true
            } else {
                false
            };
            taken += usize::from(done);
        }
        if taken > 0 {
            self.generation += 1;
        }
        taken
    }

    // --- checking and saving ------------------------------------------

    fn check_tab_name(&self, index: usize) -> Result<(), SubprofileNameError> {
        let name = self.tabs[index].name.trim();
        if name.is_empty() {
            return Err(SubprofileNameError::Empty);
        }
        if name.chars().count() > MAX_NAME_LEN {
            return Err(SubprofileNameError::TooLong);
        }
        // Two subprofiles that were saved with the same name, for example in
        // a file written by hand, keep it until one of them is renamed.
        let lower = name.to_lowercase();
        let duplicate = self.tabs.iter().enumerate().any(|(other, tab)| {
            other != index
                && tab.name.trim().to_lowercase() == lower
                && !(self.keeps_saved_name(index) && self.keeps_saved_name(other))
        });
        if duplicate {
            return Err(SubprofileNameError::Duplicate);
        }
        Ok(())
    }

    /// Whether tab `index` is a saved subprofile with its saved name.
    fn keeps_saved_name(&self, index: usize) -> bool {
        let tab = &self.tabs[index];
        self.saved
            .subprofiles
            .iter()
            .any(|saved| saved.id == tab.base.id && saved.name == tab.name.trim())
    }

    /// The working copy as a profile, or the first reason why it cannot be
    /// saved. The name is only checked for being empty here; whether another
    /// profile has it, the profile list knows.
    pub fn working_profile(&self) -> Result<Profile, Problem> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err(Problem::Name(tr!("editor.enter-a-profile-name").to_owned()));
        }
        let mut profile = self.saved.clone();
        name.clone_into(&mut profile.name);
        let note = self.note.trim();
        profile.note = (!note.is_empty()).then(|| note.to_owned());
        profile.automation = self.automation_value().map_err(Problem::Automation)?;
        if self.placeholder().is_some() {
            profile.subprofiles.clear();
            return Ok(profile);
        }
        let several = self.tabs.len() > 1;
        let mut subprofiles = Vec::with_capacity(self.tabs.len());
        for (index, tab) in self.tabs.iter().enumerate() {
            self.check_tab_name(index)
                .map_err(|error| Problem::SubprofileName { tab: index, error })?;
            let label = tab.name.trim();
            let mut subprofile = tab.base.clone();
            label.clone_into(&mut subprofile.name);
            subprofile.apply = tab.apply;
            subprofile.adapter.clone_from(&tab.adapter);
            for form in [&tab.ipv4, &tab.ipv6] {
                let kind = form.to_kind().map_err(|mut errors| {
                    let mut error = errors.remove(0);
                    if several {
                        error.label = format!("{label}, {}", error.label);
                    }
                    Problem::Field(error)
                })?;
                if let Some(error) = kind.validate().into_iter().find(SettingIssue::is_error) {
                    return Err(Problem::Setting {
                        tab: several.then(|| label.to_owned()),
                        family: form.family(),
                        message: error.message,
                    });
                }
                put_setting(&mut subprofile, kind, form.apply(), form.is_default());
            }
            put_setting(
                &mut subprofile,
                SettingKind::AdapterState(tab.adapter_state),
                tab.adapter_state_apply,
                tab.adapter_state == AdapterStateSetting::default(),
            );
            for setting in AdapterSetting::ALL {
                let problem = |message: String| Problem::Adapter {
                    tab: several.then(|| label.to_owned()),
                    setting,
                    message,
                };
                let kind = tab
                    .adapter_form
                    .to_kind(setting)
                    .map_err(|error| problem(error.message))?;
                if let Some(error) = kind.validate().into_iter().find(SettingIssue::is_error) {
                    return Err(problem(error.message));
                }
                put_setting(
                    &mut subprofile,
                    kind,
                    tab.adapter_form.applies(setting),
                    tab.adapter_form.is_default(setting),
                );
            }
            for setting in TcpipSetting::ALL {
                let problem = |message: String| Problem::Tcpip {
                    tab: several.then(|| label.to_owned()),
                    setting,
                    message,
                };
                let kind = tab
                    .tcpip
                    .to_kind(setting)
                    .map_err(|error| problem(error.message))?;
                if let Some(error) = kind.validate().into_iter().find(SettingIssue::is_error) {
                    return Err(problem(error.message));
                }
                put_setting(
                    &mut subprofile,
                    kind,
                    tab.tcpip.applies(setting),
                    tab.tcpip.is_default(setting),
                );
                // Scripts and programs have their delay in the editor; the
                // delay of the other settings stays as saved.
                if let Some(delay) = tab.tcpip.delay_seconds(setting)
                    && let Some(stored) = subprofile
                        .settings
                        .iter_mut()
                        .find(|stored| stored.kind.name() == setting.kind_name())
                {
                    stored.delay_seconds = delay;
                }
            }
            subprofiles.push(subprofile);
        }
        profile.subprofiles = subprofiles;
        Ok(profile)
    }

    /// Warnings of the setting of a family of the tab shown, shown below its
    /// cards.
    pub fn warnings(&self, family: IpFamily) -> Vec<String> {
        self.form(family)
            .issues()
            .into_iter()
            .filter(|issue| !issue.is_error())
            .map(|issue| issue.message)
            .collect()
    }

    /// Whether the working copy differs from the saved profile. A working
    /// copy with an invalid field always counts as changed.
    pub fn is_dirty(&self) -> bool {
        self.working_profile()
            .map_or(true, |profile| profile != self.saved)
    }

    /// Drops the changes and shows the saved profile again. The tab shown
    /// stays if it is still there.
    pub fn discard(&mut self) {
        let shown = self.tabs[self.selected].base.id;
        self.load_fields();
        self.show(shown);
    }

    /// Shows the tab of subprofile `id`, if there is one.
    fn show(&mut self, id: ItemId) {
        if let Some(index) = self.tabs.iter().position(|tab| tab.base.id == id) {
            self.selected = index;
        }
    }

    /// The profile was saved as `profile`. If that is what the editor shows,
    /// the fields stay as typed, kept static entries included; otherwise
    /// they show the saved profile.
    pub fn saved_as(&mut self, profile: Profile) {
        let same = self
            .working_profile()
            .is_ok_and(|working| working == profile);
        self.saved = profile;
        if same {
            // The tabs now stand for saved subprofiles.
            for (tab, saved) in self.tabs.iter_mut().zip(&self.saved.subprofiles) {
                tab.base.clone_from(saved);
            }
        } else {
            let shown = self.tabs[self.selected].base.id;
            self.load_fields();
            self.show(shown);
        }
    }
}

/// The content of the first setting of a subprofile that `content` takes,
/// and its `apply` flag.
fn first_setting<'a, T>(
    subprofile: &'a Subprofile,
    content: impl Fn(&'a SettingKind) -> Option<&'a T>,
) -> Option<(&'a T, bool)> {
    subprofile
        .settings
        .iter()
        .find_map(|setting| content(&setting.kind).map(|content| (content, setting.apply)))
}

/// Stores the setting in the first setting of its kind of the subprofile,
/// or adds one if it is applied or not the default.
fn put_setting(subprofile: &mut Subprofile, kind: SettingKind, apply: bool, is_default: bool) {
    let existing = subprofile
        .settings
        .iter_mut()
        .find(|existing| mem::discriminant(&existing.kind) == mem::discriminant(&kind));
    match existing {
        Some(existing) => {
            existing.kind = kind;
            existing.apply = apply;
        }
        None if apply || !is_default => {
            subprofile.settings.push(Setting {
                apply,
                ..Setting::new(kind)
            });
        }
        None => {}
    }
}

/// The first setting `adapter-state` of a subprofile and its `apply` flag.
fn adapter_state_setting(subprofile: &Subprofile) -> Option<(AdapterStateSetting, bool)> {
    subprofile
        .settings
        .iter()
        .find_map(|setting| match setting.kind {
            SettingKind::AdapterState(state) => Some((state, setting.apply)),
            // Kinds that exist only in tests of the workspace.
            #[allow(unreachable_patterns)]
            _ => None,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter_choice::first_connected;
    use crate::ip_form::{Field, RowList};
    use netmorph_core::adapter::{AdapterStatus, ConnectionKind};
    use netmorph_core::automation::{MAX_CONDITIONS, any_adapter};
    use netmorph_core::ipv4::{AddressEntry, Ipv4Setting, Mode};
    use std::sync::atomic::{AtomicU32, Ordering};

    fn static_ipv4() -> Ipv4Setting {
        Ipv4Setting {
            address_mode: Mode::Static,
            addresses: vec![AddressEntry::new("192.168.0.10".parse().unwrap(), 24)],
            ..Ipv4Setting::default()
        }
    }

    fn profile_with_ipv4() -> Profile {
        let mut profile = Profile::new("Line 1");
        let mut lan = Subprofile::new("LAN");
        lan.adapter = Some(first_connected());
        lan.settings
            .push(Setting::new(SettingKind::Ipv4(static_ipv4())));
        profile.subprofiles.push(lan);
        profile
    }

    fn adapter(name: &str, kind: AdapterKind, status: AdapterStatus) -> NetworkAdapter {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        NetworkAdapter {
            id: format!("1a2b3c4d-0000-4000-8001-{number:012}")
                .parse()
                .unwrap(),
            name: name.to_owned(),
            description: String::new(),
            kind,
            status,
            mac_address: None,
            permanent_mac_address: None,
        }
    }

    fn names(profile: &Profile) -> Vec<&str> {
        profile
            .subprofiles
            .iter()
            .map(|subprofile| subprofile.name.as_str())
            .collect()
    }

    #[test]
    fn new_editor_is_clean_and_shows_the_first_subprofile() {
        let editor = ProfileEditor::new(profile_with_ipv4());
        assert!(!editor.is_dirty());
        assert_eq!(editor.name(), "Line 1");
        assert_eq!(editor.tab_labels(), ["LAN"]);
        assert_eq!(editor.subprofile_name(), "LAN");
        assert!(editor.subprofile_applies());
        assert_eq!(editor.adapter(), Some(&first_connected()));
        assert!(editor.ipv4().apply());
        assert_eq!(editor.ipv4().to_ipv4(), Ok(static_ipv4()));
    }

    #[test]
    fn note_is_saved_trimmed_and_empty_is_none() {
        let mut editor = ProfileEditor::new(profile_with_ipv4());
        assert_eq!(editor.note(), "");
        editor.set_note("  Cabinet left\nDoor 2 \n");
        assert!(editor.is_dirty());
        let profile = editor.working_profile().unwrap();
        assert_eq!(profile.note.as_deref(), Some("Cabinet left\nDoor 2"));
        editor.saved_as(profile);
        editor.set_note(" ");
        assert_eq!(editor.working_profile().unwrap().note, None);
        editor.discard();
        assert_eq!(editor.note(), "Cabinet left\nDoor 2");
    }

    #[test]
    fn conditions_are_saved_once_there_is_one() {
        let mut editor = ProfileEditor::new(profile_with_ipv4());
        assert!(editor.automation().rows().is_empty());
        // Without a condition nothing is stored, whatever else is chosen.
        editor.set_match_mode(MatchMode::Any);
        editor.set_automation_apply(false);
        assert_eq!(editor.working_profile().unwrap().automation, None);
        assert!(!editor.is_dirty());

        editor.add_condition(ConditionKind::Adapter);
        editor.add_condition(ConditionKind::Adapter);
        let second = editor.automation().rows()[1].key;
        editor.automation_mut().set_state(second, 1);
        editor
            .automation_mut()
            .set_adapter(second, any_adapter(ConnectionKind::Wlan));
        assert!(editor.is_dirty());
        let profile = editor.working_profile().unwrap();
        let automation = profile.automation.clone().unwrap();
        assert!(!automation.apply);
        assert_eq!(automation.match_mode, MatchMode::Any);
        assert_eq!(
            automation.describe(),
            "any LAN adapter connected or any WLAN adapter not connected"
        );
        editor.saved_as(profile);
        assert!(!editor.is_dirty());

        editor.automation_mut().remove(second);
        editor.automation_mut().remove(99);
        assert_eq!(editor.automation().rows().len(), 1);
        let first = editor.automation().rows()[0].key;
        editor.automation_mut().remove(first);
        assert_eq!(editor.working_profile().unwrap().automation, None);
        editor.discard();
        assert_eq!(editor.automation().rows().len(), 2);

        // A condition that cannot be saved blocks saving and names why.
        editor.add_condition(ConditionKind::Ping);
        assert_eq!(
            editor.working_profile().unwrap_err(),
            Problem::Automation("a ping names no host".to_owned())
        );
        assert!(editor.is_dirty());
    }

    #[test]
    fn saved_conditions_stay_as_they_are_and_too_many_block() {
        // A profile saved with an empty list keeps it until it is changed.
        let mut profile = profile_with_ipv4();
        profile.automation = Some(Automation {
            apply: false,
            match_mode: MatchMode::Any,
            conditions: Vec::new(),
        });
        let mut editor = ProfileEditor::new(profile.clone());
        assert!(!editor.is_dirty());
        assert_eq!(
            editor.working_profile().unwrap().automation,
            profile.automation
        );
        for _ in 0..MAX_CONDITIONS + 3 {
            editor.add_condition(ConditionKind::Adapter);
        }
        assert_eq!(editor.automation().rows().len(), MAX_CONDITIONS);
        // The side panel of the profile opens and closes like the others.
        editor.toggle_panel(Panel::Automation);
        assert_eq!(editor.panel(), Some(Panel::Automation));
        assert_eq!(Panel::Automation.label(), "Automation");
        editor.toggle_panel(Panel::Automation);
        assert_eq!(editor.panel(), None);
    }

    #[test]
    fn settings_are_copied_and_pasted_with_their_switch() {
        let source = ProfileEditor::new(profile_with_ipv4());
        let copied = source.tab_settings().unwrap();
        assert_eq!(copied.len(), 1);
        assert_eq!(
            source.tab_setting("ipv4").unwrap().map(|s| s.kind),
            Some(SettingKind::Ipv4(static_ipv4()))
        );
        assert_eq!(source.tab_setting("hosts").unwrap(), None);

        let mut target = ProfileEditor::new(Profile::new("Empty"));
        assert!(target.tab_settings().unwrap().is_empty());
        let generation = target.generation();
        let mut metric = Setting::new(SettingKind::InterfaceMetric(
            netmorph_core::interface_metric::InterfaceMetricSetting { metric: Some(5) },
        ));
        metric.apply = false;
        let mut pasted = copied.clone();
        pasted.push(metric.clone());
        assert_eq!(target.paste_settings(&pasted), 2);
        assert!(target.generation() > generation);
        assert!(target.ipv4().apply());
        assert!(!target.tcpip().applies(TcpipSetting::InterfaceMetric));
        let settings = target.working_profile().unwrap().subprofiles[0]
            .settings
            .clone();
        assert!(settings.contains(&copied[0]));
        assert!(settings.contains(&metric));
    }

    #[test]
    fn empty_profile_stays_without_subprofile_until_something_is_set() {
        let mut editor = ProfileEditor::new(Profile::new("Empty"));
        assert_eq!(editor.tab_labels(), [new_subprofile_name()]);
        assert!(!editor.is_dirty());
        assert!(editor.working_profile().unwrap().subprofiles.is_empty());

        editor.ipv4_mut().set_apply(true);
        assert!(editor.is_dirty());
        let profile = editor.working_profile().unwrap();
        assert_eq!(profile.subprofiles.len(), 1);
        assert_eq!(profile.subprofiles[0].name, new_subprofile_name());
        assert!(profile.subprofiles[0].settings[0].apply);
        // The new subprofile keeps its ID between calls.
        assert_eq!(
            editor.working_profile().unwrap().subprofiles[0].id,
            profile.subprofiles[0].id
        );
        editor.ipv4_mut().set_apply(false);
        assert!(!editor.is_dirty());

        // Renaming or switching off the tab also makes it a subprofile.
        editor.set_subprofile_name("LAN");
        assert_eq!(names(&editor.working_profile().unwrap()), ["LAN"]);
        editor.set_subprofile_name(new_subprofile_name());
        editor.set_subprofile_apply(false);
        assert_eq!(editor.working_profile().unwrap().subprofiles.len(), 1);
    }

    #[test]
    fn switch_off_keeps_the_content() {
        let mut editor = ProfileEditor::new(profile_with_ipv4());
        editor.ipv4_mut().set_apply(false);
        let profile = editor.working_profile().unwrap();
        let setting = &profile.subprofiles[0].settings[0];
        assert!(!setting.apply);
        assert_eq!(setting.kind, SettingKind::Ipv4(static_ipv4()));
    }

    #[test]
    fn adapter_state_is_stored_once_it_is_set() {
        let mut editor = ProfileEditor::new(profile_with_ipv4());
        assert_eq!(editor.adapter_action(), AdapterAction::Enable);
        assert!(!editor.adapter_state_applies());
        assert_eq!(editor.further_settings_applied(), 0);

        // Another action without the switch is kept, but not applied.
        editor.set_adapter_action(AdapterAction::Restart);
        assert!(editor.is_dirty());
        let settings = editor.working_profile().unwrap().subprofiles[0]
            .settings
            .clone();
        assert_eq!(
            settings[1],
            Setting {
                apply: false,
                ..Setting::new(SettingKind::AdapterState(AdapterStateSetting::new(
                    AdapterAction::Restart
                )))
            }
        );
        editor.set_adapter_action(AdapterAction::Enable);
        assert!(!editor.is_dirty());

        editor.set_adapter_state_apply(true);
        assert_eq!(editor.further_settings_applied(), 1);
        let profile = editor.working_profile().unwrap();
        editor.saved_as(profile.clone());
        assert!(!editor.is_dirty());

        // Saved, the setting stays in its place when switched off.
        editor.set_adapter_state_apply(false);
        let settings = &editor.working_profile().unwrap().subprofiles[0].settings;
        assert_eq!(settings.len(), 2);
        assert!(!settings[1].apply);
        assert_eq!(
            ProfileEditor::new(profile).adapter_action(),
            AdapterAction::Enable
        );
    }

    #[test]
    fn adapter_state_turns_the_empty_tab_into_a_subprofile() {
        let mut editor = ProfileEditor::new(Profile::new("Empty"));
        editor.set_adapter_action(AdapterAction::Disable);
        let profile = editor.working_profile().unwrap();
        assert_eq!(profile.subprofiles.len(), 1);
        assert_eq!(
            profile.subprofiles[0].settings[0].kind,
            SettingKind::AdapterState(AdapterStateSetting::new(AdapterAction::Disable))
        );
    }

    #[test]
    fn adapter_state_belongs_to_its_tab() {
        let mut editor = ProfileEditor::new(profile_with_ipv4());
        editor.add_subprofile();
        editor.set_adapter_state_apply(true);
        editor.set_adapter_action(AdapterAction::Restart);
        editor.select_tab(0);
        assert!(!editor.adapter_state_applies());
        assert_eq!(editor.adapter_action(), AdapterAction::Enable);
        editor.select_tab(1);
        assert_eq!(editor.adapter_action(), AdapterAction::Restart);
    }

    #[test]
    fn ipv6_is_stored_next_to_ipv4() {
        use netmorph_core::ipv6::{self, Ipv6Setting};

        let mut editor = ProfileEditor::new(profile_with_ipv4());
        assert_eq!(editor.ipv6().family(), IpFamily::V6);
        assert!(!editor.ipv6().apply());
        editor.ipv6_mut().set_static_addresses(true);
        let key = editor.ipv6().addresses()[0].key;
        editor.ipv6_mut().set_value(Field::Address(key), "fd00::10");
        editor.ipv6_mut().set_value(Field::Prefix(key), "64");
        let settings = editor.working_profile().unwrap().subprofiles[0]
            .settings
            .clone();
        let ipv6 = Ipv6Setting {
            address_mode: ipv6::Mode::Static,
            addresses: vec![ipv6::AddressEntry::new("fd00::10".parse().unwrap(), 64)],
            ..Ipv6Setting::default()
        };
        assert_eq!(
            settings[1],
            Setting {
                apply: false,
                ..Setting::new(SettingKind::Ipv6(ipv6.clone()))
            }
        );
        editor.ipv6_mut().set_apply(true);
        let profile = editor.working_profile().unwrap();
        assert!(profile.subprofiles[0].settings[1].apply);
        assert!(ProfileEditor::new(profile).ipv6().apply());

        // An error of the IPv6 setting names its family.
        editor.ipv6_mut().set_value(Field::Address(key), "::1");
        assert_eq!(
            editor.working_profile().unwrap_err().text(),
            "IPv6: ::1 cannot be the address of an adapter"
        );
        editor.ipv6_mut().set_value(Field::Address(key), "fd00::");
        assert_eq!(
            editor.working_profile().unwrap_err().text(),
            "IPv6: fd00::/64 is the subnet-router anycast address of its network"
        );
        editor.ipv6_mut().set_value(Field::Address(key), "fd00::x");
        assert_eq!(
            editor.working_profile().unwrap_err().text(),
            "IPv6 address 1: Not a valid IPv6 address"
        );

        // Capturing IPv6 fills the IPv6 cards only.
        editor.discard();
        let lan = editor.tab_id(0).unwrap();
        editor.take_captured(lan, &SettingKind::Ipv6(ipv6.clone()));
        assert_eq!(editor.ipv6().to_ipv6(), Ok(ipv6));
        assert_eq!(editor.ipv4().to_ipv4(), Ok(static_ipv4()));
        assert_eq!(editor.warnings(IpFamily::V6), Vec::<String>::new());
    }

    #[test]
    fn ipv6_turns_the_empty_tab_into_a_subprofile() {
        let mut editor = ProfileEditor::new(Profile::new("Empty"));
        editor.ipv6_mut().set_apply(true);
        let profile = editor.working_profile().unwrap();
        assert_eq!(
            profile.subprofiles[0].settings,
            [Setting::new(SettingKind::Ipv6(
                netmorph_core::ipv6::Ipv6Setting::default()
            ))]
        );
        editor.ipv6_mut().set_apply(false);
        assert!(!editor.is_dirty());
    }

    #[test]
    fn subprofile_switch_keeps_the_settings() {
        let mut editor = ProfileEditor::new(profile_with_ipv4());
        editor.set_subprofile_apply(false);
        assert!(editor.is_dirty());
        let profile = editor.working_profile().unwrap();
        assert!(!profile.subprofiles[0].apply);
        assert!(profile.subprofiles[0].settings[0].apply);
        assert_eq!(profile.settings_to_apply().count(), 0);
        editor.set_subprofile_apply(true);
        assert!(!editor.is_dirty());
    }

    #[test]
    fn dhcp_and_back_is_not_a_change() {
        let mut editor = ProfileEditor::new(profile_with_ipv4());
        editor.ipv4_mut().set_static_addresses(false);
        assert!(editor.is_dirty());
        editor.ipv4_mut().set_static_addresses(true);
        assert!(!editor.is_dirty());
    }

    #[test]
    fn invalid_field_blocks_and_counts_as_change() {
        let mut editor = ProfileEditor::new(profile_with_ipv4());
        let key = editor.ipv4().addresses()[0].key;
        editor
            .ipv4_mut()
            .set_value(Field::Address(key), "192.168.0.");
        assert!(editor.is_dirty());
        let problem = editor.working_profile().unwrap_err();
        assert_eq!(problem.text(), "Address 1: Not a valid IPv4 address");
    }

    #[test]
    fn setting_errors_and_empty_names_block() {
        let mut editor = ProfileEditor::new(profile_with_ipv4());
        let key = editor.ipv4().addresses()[0].key;
        editor.ipv4_mut().remove_row(RowList::Addresses, key);
        assert!(matches!(
            editor.working_profile(),
            Err(Problem::Setting { tab: None, .. })
        ));
        editor.discard();
        editor.set_name("  ");
        assert_eq!(
            editor.working_profile().unwrap_err().text(),
            "Name: Enter a profile name"
        );
    }

    #[test]
    fn names_are_trimmed() {
        let mut editor = ProfileEditor::new(profile_with_ipv4());
        editor.set_name(" Line 2 ");
        editor.set_subprofile_name(" Cell ");
        let profile = editor.working_profile().unwrap();
        assert_eq!(profile.name, "Line 2");
        assert_eq!(names(&profile), ["Cell"]);
    }

    #[test]
    fn subprofile_names_are_checked() {
        let mut editor = ProfileEditor::new(profile_with_ipv4());
        editor.add_subprofile();
        editor.set_subprofile_name(" ");
        assert_eq!(
            editor.subprofile_name_error(),
            Some(SubprofileNameError::Empty)
        );
        assert_eq!(
            editor.working_profile().unwrap_err().text(),
            "Subprofile 2: Enter a subprofile name"
        );
        editor.set_subprofile_name("lan");
        assert_eq!(
            editor.subprofile_name_error(),
            Some(SubprofileNameError::Duplicate)
        );
        editor.set_subprofile_name(&"x".repeat(MAX_NAME_LEN + 1));
        assert_eq!(
            editor.subprofile_name_error(),
            Some(SubprofileNameError::TooLong)
        );
        editor.set_subprofile_name("WLAN");
        assert_eq!(editor.subprofile_name_error(), None);
        assert_eq!(names(&editor.working_profile().unwrap()), ["LAN", "WLAN"]);
    }

    #[test]
    fn saved_duplicate_names_stay_until_one_is_renamed() {
        let mut profile = profile_with_ipv4();
        profile.subprofiles.push(Subprofile::new("LAN"));
        let mut editor = ProfileEditor::new(profile);
        assert!(!editor.is_dirty());
        assert_eq!(editor.subprofile_name_error(), None);
        editor.set_name("Line 2");
        assert!(editor.working_profile().is_ok());
        editor.select_tab(1);
        editor.set_subprofile_name("lan");
        assert_eq!(
            editor.subprofile_name_error(),
            Some(SubprofileNameError::Duplicate)
        );
        editor.set_subprofile_name("LAN");
        assert_eq!(editor.subprofile_name_error(), None);
    }

    #[test]
    fn choosing_the_same_adapter_keeps_the_reference() {
        let mut editor = ProfileEditor::new(profile_with_ipv4());
        editor.set_adapter(Some(first_connected()));
        assert!(!editor.is_dirty());
        editor.set_adapter(None);
        assert!(editor.is_dirty());
        assert_eq!(
            editor.working_profile().unwrap().subprofiles[0].adapter,
            None
        );
    }

    #[test]
    fn discard_and_capture_change_the_generation() {
        let mut editor = ProfileEditor::new(profile_with_ipv4());
        let lan = editor.tab_id(0).unwrap();
        let start = editor.generation();
        editor.ipv4_mut().set_apply(false);
        assert_eq!(editor.generation(), start);
        editor.discard();
        assert!(editor.ipv4().apply());
        assert!(editor.generation() > start);
        let before = editor.generation();
        editor.take_captured(lan, &SettingKind::Ipv4(Ipv4Setting::default()));
        assert!(editor.generation() > before);
        assert!(!editor.ipv4().static_addresses());
        assert!(editor.ipv4().apply());
    }

    #[test]
    fn saved_as_keeps_typed_fields_when_they_were_saved() {
        let mut editor = ProfileEditor::new(profile_with_ipv4());
        editor.ipv4_mut().set_static_addresses(false);
        let saved = editor.working_profile().unwrap();
        let generation = editor.generation();
        editor.saved_as(saved);
        assert!(!editor.is_dirty());
        assert_eq!(editor.generation(), generation);
        // The static address is still there for switching back.
        assert_eq!(editor.ipv4().addresses().len(), 1);

        editor.saved_as(profile_with_ipv4());
        assert!(editor.generation() > generation);
        assert!(!editor.is_dirty());
    }

    #[test]
    fn other_settings_are_kept() {
        let mut profile = profile_with_ipv4();
        profile.note = Some("Cabinet".to_owned());
        let mut editor = ProfileEditor::new(profile.clone());
        editor.set_name("Line 9");
        assert_eq!(editor.working_profile().unwrap().note, profile.note);
    }

    #[test]
    fn every_subprofile_has_a_tab() {
        let mut profile = profile_with_ipv4();
        let mut wlan = Subprofile::new("WLAN");
        wlan.settings
            .push(Setting::new(SettingKind::Ipv4(Ipv4Setting::default())));
        profile.subprofiles.push(wlan);
        let mut editor = ProfileEditor::new(profile.clone());
        assert_eq!(editor.tab_labels(), ["LAN", "WLAN"]);
        assert_eq!(editor.selected_tab(), 0);

        let generation = editor.generation();
        editor.select_tab(1);
        assert!(editor.generation() > generation);
        assert_eq!(editor.adapter(), None);
        assert_eq!(editor.adapter_of(0), Some(&first_connected()));
        editor.ipv4_mut().set_static_dns(true);
        let key = editor.ipv4().dns_servers()[0].key;
        editor
            .ipv4_mut()
            .set_value(Field::DnsServer(key), "10.0.0.");
        // The error names the tab.
        assert_eq!(
            editor.working_profile().unwrap_err().text(),
            "WLAN, DNS server 1: Not a valid IPv4 address"
        );
        editor
            .ipv4_mut()
            .set_value(Field::DnsServer(key), "10.0.0.1");

        // Changes in other tabs stay when switching back.
        editor.select_tab(0);
        editor.ipv4_mut().set_apply(false);
        let working = editor.working_profile().unwrap();
        assert!(!working.subprofiles[0].settings[0].apply);
        assert_eq!(
            working.subprofiles[1].settings[0].kind,
            SettingKind::Ipv4(Ipv4Setting {
                dns_mode: Mode::Static,
                dns_servers: vec!["10.0.0.1".parse().unwrap()],
                ..Ipv4Setting::default()
            })
        );
        // Capturing goes to the tab it was started for.
        editor.take_captured(
            profile.subprofiles[1].id,
            &SettingKind::Ipv4(Ipv4Setting::default()),
        );
        assert!(editor.ipv4().static_addresses());
        editor.select_tab(1);
        assert!(!editor.ipv4().static_dns());

        editor.discard();
        assert_eq!(editor.selected_tab(), 1);
        assert!(!editor.is_dirty());
        editor.select_tab(5);
        assert_eq!(editor.selected_tab(), 1);
    }

    #[test]
    fn subprofiles_are_added_and_removed() {
        let mut editor = ProfileEditor::new(profile_with_ipv4());
        let generation = editor.generation();
        editor.add_subprofile();
        assert!(editor.generation() > generation);
        assert_eq!(editor.selected_tab(), 1);
        assert_eq!(editor.tab_labels(), ["LAN", new_subprofile_name()]);
        editor.add_subprofile();
        assert_eq!(editor.tab_labels(), ["LAN", "Network", "Network 2"]);
        assert!(editor.is_dirty());
        let profile = editor.working_profile().unwrap();
        assert_eq!(names(&profile), ["LAN", "Network", "Network 2"]);
        // New subprofiles are applied and have no setting yet.
        assert!(profile.subprofiles[1].apply);
        assert!(profile.subprofiles[1].settings.is_empty());
        assert_eq!(profile.subprofiles[1].id, editor.tab_id(1).unwrap());

        // Removing a tab before the one shown keeps the shown one.
        editor.remove_subprofile(0);
        assert_eq!(editor.tab_labels(), ["Network", "Network 2"]);
        assert_eq!(editor.subprofile_name(), "Network 2");
        editor.remove_subprofile(1);
        assert_eq!(editor.selected_tab(), 0);
        editor.remove_subprofile(9);
        assert_eq!(editor.tab_count(), 1);

        editor.discard();
        assert_eq!(editor.tab_labels(), ["LAN"]);
        assert!(!editor.is_dirty());
    }

    #[test]
    fn removing_the_last_tab_leaves_the_profile_without_subprofile() {
        let mut editor = ProfileEditor::new(profile_with_ipv4());
        let lan = editor.tab_id(0).unwrap();
        editor.remove_subprofile(0);
        assert_eq!(editor.tab_labels(), [new_subprofile_name()]);
        assert_ne!(editor.tab_id(0), Some(lan));
        assert!(editor.is_dirty());
        assert!(editor.working_profile().unwrap().subprofiles.is_empty());
        // Capturing for the removed tab changes nothing.
        editor.take_captured(lan, &SettingKind::Ipv4(static_ipv4()));
        assert!(!editor.ipv4().apply());
        assert!(!editor.ipv4().static_addresses());
    }

    #[test]
    fn empty_tab_of_a_saved_subprofile_is_kept() {
        let mut profile = Profile::new("Line 1");
        profile
            .subprofiles
            .push(Subprofile::new(new_subprofile_name()));
        let editor = ProfileEditor::new(profile.clone());
        assert!(!editor.is_dirty());
        assert_eq!(editor.working_profile(), Ok(profile));
    }

    #[test]
    fn subprofiles_are_moved_and_the_shown_tab_follows() {
        let mut profile = profile_with_ipv4();
        profile.subprofiles.push(Subprofile::new("WLAN"));
        profile.subprofiles.push(Subprofile::new("PLC"));
        let mut editor = ProfileEditor::new(profile);
        editor.select_tab(1);
        editor.move_subprofile(0, 2);
        assert_eq!(editor.tab_labels(), ["WLAN", "PLC", "LAN"]);
        assert_eq!(editor.subprofile_name(), "WLAN");
        assert_eq!(editor.selected_tab(), 0);
        assert!(editor.is_dirty());
        assert_eq!(
            names(&editor.working_profile().unwrap()),
            ["WLAN", "PLC", "LAN"]
        );
        // LAN keeps its content when moved.
        assert_eq!(editor.adapter_of(2), Some(&first_connected()));

        editor.move_subprofile(2, 0);
        editor.move_subprofile(1, 2);
        assert_eq!(editor.tab_labels(), ["LAN", "PLC", "WLAN"]);
        assert_eq!(editor.subprofile_name(), "WLAN");
        editor.move_subprofile(2, 1);
        assert!(!editor.is_dirty());
        // Out of range or onto itself changes nothing.
        let generation = editor.generation();
        editor.move_subprofile(1, 1);
        editor.move_subprofile(0, 3);
        assert_eq!(editor.generation(), generation);
    }

    #[test]
    fn one_subprofile_per_adapter() {
        let ethernet = adapter("Ethernet", AdapterKind::Lan, AdapterStatus::Connected);
        let unplugged = adapter("Ethernet 2", AdapterKind::Lan, AdapterStatus::Disconnected);
        let wifi = adapter("Wi-Fi", AdapterKind::Wlan, AdapterStatus::Connected);
        let hidden = adapter("Ethernet 3", AdapterKind::Lan, AdapterStatus::Connected);
        let vpn = adapter("VPN", AdapterKind::Vpn, AdapterStatus::Connected);
        let adapters = [
            ethernet.clone(),
            unplugged.clone(),
            wifi.clone(),
            hidden.clone(),
            vpn,
        ];
        let hidden_ids = BTreeSet::from([hidden.id]);

        // A profile without subprofile loses its empty tab.
        let mut editor = ProfileEditor::new(Profile::new("Line 1"));
        assert_eq!(
            editor.add_per_adapter(&adapters, &hidden_ids),
            PerAdapterOutcome::Added(3)
        );
        assert_eq!(editor.tab_labels(), ["Ethernet", "Ethernet 2", "Wi-Fi"]);
        assert_eq!(editor.selected_tab(), 0);
        let profile = editor.working_profile().unwrap();
        assert_eq!(
            profile.subprofiles[1].adapter,
            Some(AdapterReference::Fixed(FixedAdapter::from_adapter(
                &unplugged
            )))
        );
        assert!(profile.subprofiles[1].settings.is_empty());

        // A second time adds nothing.
        assert_eq!(
            editor.add_per_adapter(&adapters, &hidden_ids),
            PerAdapterOutcome::AllPresent
        );
        assert_eq!(
            editor.add_per_adapter(&adapters[4..], &hidden_ids),
            PerAdapterOutcome::NoAdapters
        );
    }

    #[test]
    fn per_adapter_adds_after_existing_tabs_with_unique_names() {
        let ethernet = adapter("Ethernet", AdapterKind::Lan, AdapterStatus::Connected);
        let wifi = adapter("LAN", AdapterKind::Wlan, AdapterStatus::Connected);
        let mut profile = profile_with_ipv4();
        profile.subprofiles[0].adapter = Some(AdapterReference::Fixed(FixedAdapter::from_adapter(
            &ethernet,
        )));
        let mut editor = ProfileEditor::new(profile);
        assert_eq!(
            editor.add_per_adapter(&[ethernet, wifi], &BTreeSet::new()),
            PerAdapterOutcome::Added(1)
        );
        // The adapter "LAN" meets the subprofile "LAN".
        assert_eq!(editor.tab_labels(), ["LAN", "LAN 2"]);
        assert_eq!(editor.selected_tab(), 1);
    }

    #[test]
    fn tcpip_settings_are_stored_once_they_are_set() {
        use crate::tcpip_form::TcpipField;
        use netmorph_core::interface_metric::InterfaceMetricSetting;

        let mut editor = ProfileEditor::new(profile_with_ipv4());
        assert_eq!(editor.further_settings_applied(), 0);
        editor
            .tcpip_mut()
            .set_value(TcpipField::InterfaceMetric, "abc");
        assert_eq!(
            editor.working_profile().unwrap_err().text(),
            "Interface metric: Enter a number, or nothing for automatic"
        );
        editor
            .tcpip_mut()
            .set_value(TcpipField::InterfaceMetric, "0");
        assert!(matches!(
            editor.working_profile(),
            Err(Problem::Tcpip {
                tab: None,
                setting: TcpipSetting::InterfaceMetric,
                ..
            })
        ));
        editor
            .tcpip_mut()
            .set_value(TcpipField::InterfaceMetric, "25");
        editor
            .tcpip_mut()
            .set_apply(TcpipSetting::InterfaceMetric, true);
        assert_eq!(editor.further_settings_applied(), 1);
        let settings = editor.working_profile().unwrap().subprofiles[0]
            .settings
            .clone();
        assert_eq!(settings.len(), 2);
        assert_eq!(
            settings[1],
            Setting::new(SettingKind::InterfaceMetric(InterfaceMetricSetting {
                metric: Some(25)
            }))
        );

        // A setting switched off with its default content is left out, an
        // existing one keeps its place.
        editor
            .tcpip_mut()
            .set_apply(TcpipSetting::InterfaceMetric, false);
        editor
            .tcpip_mut()
            .set_value(TcpipField::InterfaceMetric, "");
        assert!(!editor.is_dirty());
        let saved = editor.working_profile().unwrap();
        editor.saved_as(saved);
        editor
            .tcpip_mut()
            .set_value(TcpipField::InterfaceMetric, "30");
        editor
            .tcpip_mut()
            .set_apply(TcpipSetting::InterfaceMetric, true);
        let saved = editor.working_profile().unwrap();
        editor.saved_as(saved);
        editor
            .tcpip_mut()
            .set_apply(TcpipSetting::InterfaceMetric, false);
        assert_eq!(
            editor.working_profile().unwrap().subprofiles[0].settings[1],
            Setting {
                apply: false,
                ..Setting::new(SettingKind::InterfaceMetric(InterfaceMetricSetting {
                    metric: Some(30)
                }))
            }
        );
    }

    #[test]
    fn a_tcpip_setting_turns_the_empty_tab_into_a_subprofile() {
        let mut editor = ProfileEditor::new(Profile::new("Empty"));
        editor.tcpip_mut().add_route();
        assert!(editor.working_profile().is_err());
        editor.tcpip_mut().remove_route(1);
        assert!(editor.working_profile().unwrap().subprofiles.is_empty());
        editor.tcpip_mut().set_apply(TcpipSetting::Routes, true);
        assert_eq!(editor.working_profile().unwrap().subprofiles.len(), 1);
    }

    #[test]
    fn the_side_panel_opens_only_for_settings_with_one() {
        let mut editor = ProfileEditor::new(profile_with_ipv4());
        editor.toggle_panel(Panel::Tcpip(TcpipSetting::Netbios));
        assert_eq!(editor.panel(), None);
        editor.toggle_panel(Panel::Adapter(AdapterSetting::MacAddress));
        assert_eq!(editor.panel(), None);
        editor.toggle_panel(Panel::Tcpip(TcpipSetting::Routes));
        assert_eq!(editor.panel(), Some(Panel::Tcpip(TcpipSetting::Routes)));
        editor.toggle_panel(Panel::Adapter(AdapterSetting::Bindings));
        assert_eq!(
            editor.panel(),
            Some(Panel::Adapter(AdapterSetting::Bindings))
        );
        editor.toggle_panel(Panel::Tcpip(TcpipSetting::DnsSuffix));
        assert_eq!(editor.panel(), Some(Panel::Tcpip(TcpipSetting::DnsSuffix)));
        editor.toggle_panel(Panel::Tcpip(TcpipSetting::DnsSuffix));
        assert_eq!(editor.panel(), None);
        editor.toggle_panel(Panel::Tcpip(TcpipSetting::Routes));
        editor.close_panel();
        assert_eq!(editor.panel(), None);
    }

    #[test]
    fn scripts_and_programs_keep_their_delay_and_other_settings_theirs() {
        use crate::run_form::{RunField, RunSetting};
        use crate::tcpip_form::TcpipField;
        use netmorph_core::script::{ScriptLanguage, ScriptSetting, ScriptTime};
        let mut profile = profile_with_ipv4();
        profile.subprofiles[0].settings[0].delay_seconds = 7;
        profile.subprofiles[0].settings.push(Setting {
            delay_seconds: -20,
            ..Setting::new(SettingKind::ScriptBefore(ScriptSetting::new(
                ScriptLanguage::Batch,
                "echo before",
            )))
        });
        let mut editor = ProfileEditor::new(profile.clone());
        assert!(!editor.is_dirty());
        let delay = TcpipField::Run(RunField::Delay(RunSetting::ScriptBefore));
        assert_eq!(editor.tcpip().value(delay), Some("-20"));

        editor.tcpip_mut().set_value(delay, "-5");
        editor.tcpip_mut().set_value(
            TcpipField::Run(RunField::Script(ScriptTime::After)),
            "echo after",
        );
        editor
            .tcpip_mut()
            .set_apply(TcpipSetting::ScriptAfter, true);
        let settings = editor.working_profile().unwrap().subprofiles[0]
            .settings
            .clone();
        // The delay of IPv4 is not in the editor and stays as saved.
        assert_eq!(settings[0].delay_seconds, 7);
        assert_eq!(settings[1].delay_seconds, -5);
        assert_eq!(
            settings[2],
            Setting::new(SettingKind::ScriptAfter(ScriptSetting::new(
                ScriptLanguage::Batch,
                "echo after",
            )))
        );

        // A copied setting brings its delay.
        let mut target = ProfileEditor::new(profile_with_ipv4());
        assert_eq!(target.paste_settings(&settings[1..]), 2);
        assert_eq!(target.tcpip().value(delay), Some("-5"));
        assert!(target.tcpip().applies(TcpipSetting::ScriptAfter));

        editor.tcpip_mut().set_value(delay, "soon");
        assert!(matches!(
            editor.working_profile(),
            Err(Problem::Tcpip {
                setting: TcpipSetting::ScriptBefore,
                ..
            })
        ));
    }
}
