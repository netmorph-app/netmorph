// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! State of the WLAN profiles of Windows in the area "Wi-Fi": the list per
//! adapter, the selection, the form for a profile, and what is asked of the
//! thread that talks to Windows.

use std::collections::BTreeSet;
use std::fmt;
use std::path::PathBuf;

use netmorph_core::adapter::{AdapterId, MacAddress};
use netmorph_core::wifi::AccessPoint;
use netmorph_core::wifi_profile::{
    ProfileError, ProfileField, ProfileScope, ProfileSecurity, ProfileSettings, WifiInterface,
    WlanProfile, profile_for,
};
use netmorph_i18n::tr;

/// What the area "Wi-Fi" shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum WifiTab {
    /// The access points in range.
    #[default]
    AccessPoints,
    /// The WLAN profiles of Windows.
    Profiles,
}

impl WifiTab {
    /// Both, in the order shown.
    pub const ALL: [Self; 2] = [Self::AccessPoints, Self::Profiles];

    /// Name as shown.
    pub fn label(self) -> &'static str {
        match self {
            Self::AccessPoints => tr!("wifi-profiles.access-points"),
            Self::Profiles => tr!("common.profiles"),
        }
    }
}

/// The XML of a new profile. It can hold a key in plain text, so it is
/// never shown for debugging.
#[derive(Clone, PartialEq, Eq)]
pub struct ProfileXml(pub String);

impl fmt::Debug for ProfileXml {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ProfileXml(…)")
    }
}

/// What the thread that talks to Windows is asked to do. After everything
/// but [`WifiRequest::Load`] it reads the profiles again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WifiRequest {
    /// Read adapters and profiles.
    Load,
    /// Store a new profile and connect with it if asked.
    Create {
        /// The adapter.
        interface: AdapterId,
        /// Name of the profile.
        name: String,
        /// Its XML.
        xml: ProfileXml,
        /// Who it is for.
        scope: ProfileScope,
        /// Connect afterwards, with this access point only if one is
        /// given.
        connect: Option<Option<MacAddress>>,
    },
    /// Change an existing profile: read its XML, apply the settings and
    /// store it.
    Edit {
        /// The adapter.
        interface: AdapterId,
        /// Name of the profile.
        name: String,
        /// Who it is for; it stays.
        scope: ProfileScope,
        /// What to set.
        settings: ProfileSettings,
    },
    /// Delete profiles.
    Delete {
        /// The adapter.
        interface: AdapterId,
        /// Names of the profiles.
        names: Vec<String>,
    },
    /// Move a profile in the order of preference.
    Move {
        /// The adapter.
        interface: AdapterId,
        /// Name of the profile.
        name: String,
        /// New position, 0 is the first.
        position: u32,
    },
    /// Connect with a profile.
    Connect {
        /// The adapter.
        interface: AdapterId,
        /// Name of the profile.
        profile: String,
        /// Use only this access point.
        bssid: Option<MacAddress>,
    },
    /// Write profiles as XML files to a folder.
    Export {
        /// The adapter.
        interface: AdapterId,
        /// Names of the profiles.
        names: Vec<String>,
        /// Where the files go.
        folder: PathBuf,
    },
    /// Add profiles from XML files.
    Import {
        /// The adapter.
        interface: AdapterId,
        /// The files.
        files: Vec<PathBuf>,
        /// Replace profiles of the same name.
        replace: bool,
    },
}

/// What happened to one profile or file of a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemResult {
    /// Name of the profile, or of the file if it could not be read.
    pub name: String,
    /// The file it came from, for an import.
    pub file: Option<PathBuf>,
    /// Whether it worked.
    pub result: Result<(), ProfileError>,
}

impl ItemResult {
    /// The result for a profile.
    pub fn new(name: impl Into<String>, result: Result<(), ProfileError>) -> Self {
        Self {
            name: name.into(),
            file: None,
            result,
        }
    }
}

/// What a finished request was about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DoneKind {
    /// A profile was stored.
    Saved,
    /// Profiles were deleted.
    Deleted,
    /// A profile was moved.
    Moved,
    /// A connection was attempted.
    Connected,
    /// Profiles were written to this folder.
    Exported(PathBuf),
    /// Profiles were read from files.
    Imported,
}

/// The answer to a request that changes something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiDone {
    /// What it was about.
    pub kind: DoneKind,
    /// The result per profile or file.
    pub results: Vec<ItemResult>,
}

/// Adapters and profiles as read from Windows.
pub type Loaded = Result<(Vec<WifiInterface>, Vec<WlanProfile>), ProfileError>;

/// A question to the user before something happens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WifiQuestion {
    /// Delete these profiles?
    Delete(Vec<String>),
    /// Replace the profiles these files hold? Their names are taken.
    Replace(Vec<(String, PathBuf)>),
}

impl WifiQuestion {
    /// The question as shown.
    pub fn text(&self) -> String {
        match self {
            Self::Delete(names) => match names.as_slice() {
                [only] => tr!("wifi-profiles.delete-the-wi-fi-profile", only),
                names => tr!("wifi-profiles.delete-wi-fi-profiles", count = names.len()),
            },
            Self::Replace(files) => match files.as_slice() {
                [(only, _)] => tr!("wifi-profiles.the-wi-fi-profile-exists", only),
                files => tr!(
                    "wifi-profiles.wi-fi-profiles-exist-replace",
                    count = files.len()
                ),
            },
        }
    }

    /// Label of the button that says yes.
    pub fn confirm_label(&self) -> &'static str {
        match self {
            Self::Delete(_) => tr!("common.delete"),
            Self::Replace(_) => tr!("common.replace"),
        }
    }
}

/// The form for a new or an existing profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileForm {
    interface: AdapterId,
    /// Name, owner and whether it holds a key, for an existing profile.
    existing: Option<(String, ProfileScope, bool)>,
    settings: ProfileSettings,
    all_users: bool,
    /// Connect after saving, with this access point only if one is given.
    connect: Option<Option<MacAddress>>,
    /// Whether problems are shown: after the first try to save.
    checked: bool,
    serial: u64,
}

impl ProfileForm {
    /// Counts the forms opened, so that a view notices a new one.
    pub fn serial(&self) -> u64 {
        self.serial
    }

    /// Whether the profile does not exist yet.
    pub fn is_new(&self) -> bool {
        self.existing.is_none()
    }

    /// Headline of the form.
    pub fn title(&self) -> String {
        match &self.existing {
            Some((name, _, _)) => tr!("wifi-profiles.wi-fi-profile", name),
            None => tr!("wifi-profiles.new-wi-fi-profile").to_owned(),
        }
    }

    /// The settings as entered.
    pub fn settings(&self) -> &ProfileSettings {
        &self.settings
    }

    /// Whether the security cannot be chosen, as for a profile with 802.1X.
    pub fn security_is_fixed(&self) -> bool {
        self.existing.is_some() && self.settings.security == ProfileSecurity::Other
    }

    /// The security as shown for a profile whose security is fixed.
    pub fn needs_key(&self) -> bool {
        self.settings.security.needs_key()
    }

    /// Hint in the key field.
    pub fn key_placeholder(&self) -> &'static str {
        match &self.existing {
            Some((_, _, true)) => tr!("common.unchanged"),
            _ if self.settings.security == ProfileSecurity::Wep => tr!("wifi-profiles.key"),
            _ => tr!("common.password"),
        }
    }

    /// Whether the profile is for all users. An existing profile keeps its
    /// owner.
    pub fn all_users(&self) -> bool {
        match &self.existing {
            Some((_, scope, _)) => *scope == ProfileScope::AllUsers,
            None => self.all_users,
        }
    }

    /// Whether saving also connects.
    pub fn connects(&self) -> bool {
        self.connect.is_some()
    }

    /// Label of the button that saves.
    pub fn submit_label(&self) -> &'static str {
        if self.connects() {
            tr!("wifi-profiles.connect")
        } else {
            tr!("common.save")
        }
    }

    /// Sets the name of a new profile.
    pub fn set_name(&mut self, name: &str) {
        if self.is_new() {
            name.clone_into(&mut self.settings.name);
        }
    }

    /// Sets the name of the network of a new profile.
    pub fn set_ssid(&mut self, ssid: &str) {
        if self.is_new() {
            ssid.clone_into(&mut self.settings.ssid);
        }
    }

    /// Sets the key or password.
    pub fn set_key(&mut self, key: &str) {
        key.clone_into(&mut self.settings.key);
    }

    /// Chooses the security.
    pub fn set_security(&mut self, security: ProfileSecurity) {
        if !self.security_is_fixed() && security != ProfileSecurity::Other {
            self.settings.security = security;
        }
    }

    /// Whether Windows connects by itself.
    pub fn set_auto_connect(&mut self, on: bool) {
        self.settings.auto_connect = on;
    }

    /// Whether Windows connects even if the network hides its name.
    pub fn set_hidden(&mut self, on: bool) {
        self.settings.hidden = on;
    }

    /// Whether a new profile is for all users.
    pub fn set_all_users(&mut self, on: bool) {
        self.all_users = on;
    }

    /// The settings to store: a new profile without a name is named like
    /// its network.
    fn effective(&self) -> ProfileSettings {
        let mut settings = self.settings.clone();
        if self.is_new() && settings.name.trim().is_empty() {
            settings.name.clone_from(&settings.ssid);
        }
        settings
    }

    fn has_key(&self) -> bool {
        matches!(self.existing, Some((_, _, true)))
    }

    /// What is wrong with a field, once the user tried to save.
    pub fn problem(&self, field: ProfileField) -> Option<String> {
        if !self.checked {
            return None;
        }
        match (&self.existing, field) {
            // Name and SSID of an existing profile stay as they are.
            (Some(_), ProfileField::Name | ProfileField::Ssid) => None,
            _ => self.effective().problem(field, self.has_key()),
        }
    }

    /// The request that stores the profile, `None` while a field has a
    /// problem.
    fn request(&mut self) -> Option<WifiRequest> {
        self.checked = true;
        let settings = self.effective();
        match &self.existing {
            Some((name, scope, has_key)) => {
                if settings.problem(ProfileField::Key, *has_key).is_some() {
                    return None;
                }
                Some(WifiRequest::Edit {
                    interface: self.interface,
                    name: name.clone(),
                    scope: *scope,
                    settings,
                })
            }
            None => {
                let xml = settings.to_xml().ok()?;
                Some(WifiRequest::Create {
                    interface: self.interface,
                    name: settings.name,
                    xml: ProfileXml(xml),
                    scope: if self.all_users {
                        ProfileScope::AllUsers
                    } else {
                        ProfileScope::User
                    },
                    connect: self.connect,
                })
            }
        }
    }
}

/// A line of the list of profiles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileRow {
    /// Name of the profile.
    pub name: String,
    /// Position in the order of preference, 1 is the first.
    pub position: usize,
    /// Name of the network.
    pub ssid: String,
    /// Security as shown.
    pub security: String,
    /// `Automatic` or `Manual`.
    pub mode: &'static str,
    /// Who it is for.
    pub scope: &'static str,
    /// Whether the adapter is connected with it.
    pub connected: bool,
    /// Whether the line is selected.
    pub selected: bool,
}

/// State behind the WLAN profiles.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WifiProfiles {
    tab: WifiTab,
    interfaces: Vec<WifiInterface>,
    profiles: Vec<WlanProfile>,
    loaded: bool,
    error: Option<ProfileError>,
    interface: Option<AdapterId>,
    selected: BTreeSet<String>,
    form: Option<ProfileForm>,
    forms_opened: u64,
    question: Option<WifiQuestion>,
    busy: Option<String>,
    notice: Option<(String, bool)>,
}

/// `1 Wi-Fi profile` or `n Wi-Fi profiles`.
fn counted(count: usize) -> String {
    if count == 1 {
        tr!("wifi-profiles.1-wi-fi-profile").to_owned()
    } else {
        tr!("wifi-profiles.wi-fi-profiles", count)
    }
}

impl WifiProfiles {
    /// What the area shows.
    pub fn tab(&self) -> WifiTab {
        self.tab
    }

    /// Shows the access points or the profiles.
    pub fn set_tab(&mut self, tab: WifiTab) {
        self.tab = tab;
    }

    /// Takes adapters and profiles as read from Windows. The adapter shown
    /// stays if it is still there, and so do the selected profiles.
    pub fn set_loaded(&mut self, loaded: Loaded) {
        self.loaded = true;
        match loaded {
            Ok((interfaces, profiles)) => {
                self.interfaces = interfaces;
                self.profiles = profiles;
                self.error = None;
            }
            Err(error) => {
                self.interfaces.clear();
                self.profiles.clear();
                self.error = Some(error);
            }
        }
        if !self
            .interfaces
            .iter()
            .any(|interface| Some(interface.id) == self.interface)
        {
            self.interface = self.interfaces.first().map(|interface| interface.id);
            self.selected.clear();
        }
        let names: BTreeSet<String> = self.shown().map(|profile| profile.name.clone()).collect();
        self.selected.retain(|name| names.contains(name));
    }

    /// The Wi-Fi adapters.
    pub fn interfaces(&self) -> &[WifiInterface] {
        &self.interfaces
    }

    /// The adapter whose profiles are shown.
    pub fn interface(&self) -> Option<&WifiInterface> {
        self.interfaces
            .iter()
            .find(|interface| Some(interface.id) == self.interface)
    }

    /// Shows the profiles of another adapter.
    pub fn set_interface(&mut self, id: AdapterId) {
        if self.interface != Some(id) && self.interfaces.iter().any(|known| known.id == id) {
            self.interface = Some(id);
            self.selected.clear();
        }
    }

    /// All profiles of all adapters.
    pub fn profiles(&self) -> &[WlanProfile] {
        &self.profiles
    }

    /// The profiles of the adapter shown, in the order of preference.
    fn shown(&self) -> impl Iterator<Item = &WlanProfile> {
        self.profiles
            .iter()
            .filter(|profile| Some(profile.interface) == self.interface)
    }

    /// The lines of the list.
    pub fn rows(&self) -> Vec<ProfileRow> {
        let connected = self
            .interface()
            .and_then(|interface| interface.connected_profile.as_deref());
        self.shown()
            .enumerate()
            .map(|(index, profile)| {
                let details = profile.details.as_ref();
                ProfileRow {
                    name: profile.name.clone(),
                    position: index + 1,
                    ssid: details
                        .map(|details| details.ssid_text())
                        .unwrap_or_default(),
                    security: details.map_or_else(
                        || tr!("common.unknown").to_owned(),
                        |details| details.security_label(),
                    ),
                    mode: match details {
                        Some(details) if details.auto_connect => tr!("common.automatic"),
                        Some(_) => tr!("common.manual"),
                        None => "",
                    },
                    scope: profile.scope.label(),
                    connected: connected == Some(profile.name.as_str()),
                    selected: self.selected.contains(&profile.name),
                }
            })
            .collect()
    }

    /// How many profiles the adapter has, e.g. `12 Wi-Fi profiles`.
    pub fn count_label(&self) -> String {
        counted(self.shown().count())
    }

    /// Message instead of the list: loading, error or empty list.
    pub fn message(&self) -> Option<String> {
        if let Some(error) = &self.error {
            return Some(error.to_string());
        }
        if !self.loaded {
            return Some(tr!("wifi-profiles.reading-the-wi-fi-profiles").to_owned());
        }
        if self.interfaces.is_empty() {
            return Some(ProfileError::NoAdapter.to_string());
        }
        self.shown()
            .next()
            .is_none()
            .then(|| tr!("wifi-profiles.this-adapter-has-no-wi").to_owned())
    }

    /// Whether the message is an error.
    pub fn has_error(&self) -> bool {
        self.error.is_some()
    }

    /// A click on a line: selects it alone; with `extend` (Ctrl) it joins
    /// or leaves the selection.
    pub fn select(&mut self, name: &str, extend: bool) {
        if !self.shown().any(|profile| profile.name == name) {
            return;
        }
        if extend {
            if !self.selected.remove(name) {
                self.selected.insert(name.to_owned());
            }
        } else if self.selected.len() == 1 && self.selected.contains(name) {
            self.selected.clear();
        } else {
            self.selected = BTreeSet::from([name.to_owned()]);
        }
    }

    /// Selects one profile alone, as a double click does before it acts.
    pub fn select_only(&mut self, name: &str) {
        if self.shown().any(|profile| profile.name == name) {
            self.selected = BTreeSet::from([name.to_owned()]);
        }
    }

    /// The selected profiles in the order of the list.
    fn selection(&self) -> Vec<&WlanProfile> {
        self.shown()
            .filter(|profile| self.selected.contains(&profile.name))
            .collect()
    }

    /// The selected profile if exactly one is selected.
    fn single(&self) -> Option<&WlanProfile> {
        match self.selection().as_slice() {
            [only] => Some(only),
            _ => None,
        }
    }

    /// How many profiles are selected.
    pub fn selected_count(&self) -> usize {
        self.selection().len()
    }

    /// What is running, e.g. `Connecting with Plant…`.
    pub fn busy(&self) -> Option<&str> {
        self.busy.as_deref()
    }

    /// The result of the last action and whether it is an error.
    pub fn notice(&self) -> Option<(&str, bool)> {
        self.notice
            .as_ref()
            .map(|(text, error)| (text.as_str(), *error))
    }

    /// Removes the result of the last action.
    pub fn dismiss_notice(&mut self) {
        self.notice = None;
    }

    /// Starts a request unless one is running.
    fn start(&mut self, label: String, request: WifiRequest) -> Option<WifiRequest> {
        if self.busy.is_some() {
            return None;
        }
        self.busy = Some(label);
        self.notice = None;
        Some(request)
    }

    fn open_form(&mut self, mut form: ProfileForm) {
        self.forms_opened += 1;
        form.serial = self.forms_opened;
        self.form = Some(form);
        self.notice = None;
        self.question = None;
    }

    /// The form shown.
    pub fn form(&self) -> Option<&ProfileForm> {
        self.form.as_ref()
    }

    /// The form shown, to change it.
    pub fn form_mut(&mut self) -> Option<&mut ProfileForm> {
        self.form.as_mut()
    }

    /// Closes the form without saving.
    pub fn close_form(&mut self) {
        self.form = None;
    }

    /// Whether a new profile can be created: there is an adapter.
    pub fn can_create(&self) -> bool {
        self.interface.is_some()
    }

    /// "New": opens the form for a new profile of the adapter shown.
    pub fn new_profile(&mut self) {
        if let Some(interface) = self.interface {
            self.open_form(ProfileForm {
                interface,
                existing: None,
                settings: ProfileSettings::new(),
                all_users: true,
                connect: None,
                checked: false,
                serial: 0,
            });
        }
    }

    /// Whether the selection is one profile that can be changed.
    pub fn can_edit(&self) -> bool {
        self.single()
            .is_some_and(|profile| profile.scope.is_editable() && profile.details.is_some())
    }

    /// "Edit": opens the form for the selected profile.
    pub fn edit_selected(&mut self) {
        if !self.can_edit() {
            return;
        }
        let Some(profile) = self.single() else { return };
        let Some(details) = &profile.details else {
            return;
        };
        let form = ProfileForm {
            interface: profile.interface,
            existing: Some((profile.name.clone(), profile.scope, details.has_key)),
            settings: ProfileSettings::of_details(details),
            all_users: profile.scope == ProfileScope::AllUsers,
            connect: None,
            checked: false,
            serial: 0,
        };
        self.open_form(form);
    }

    /// "Save" or "Connect" of the form: the request to send, `None` while a
    /// field has a problem or something else runs.
    pub fn submit_form(&mut self) -> Option<WifiRequest> {
        if self.busy.is_some() {
            return None;
        }
        let form = self.form.as_mut()?;
        let request = form.request()?;
        let label = if form.connects() {
            tr!(
                "wifi-profiles.connecting-with",
                name = form.effective().name
            )
        } else {
            tr!("wifi-profiles.saving-the-wi-fi-profile").to_owned()
        };
        self.start(label, request)
    }

    /// Whether the selection can be deleted: no profile of a group policy.
    pub fn can_delete(&self) -> bool {
        let selection = self.selection();
        !selection.is_empty() && selection.iter().all(|profile| profile.scope.is_editable())
    }

    /// "Delete": asks before deleting the selected profiles.
    pub fn request_delete(&mut self) {
        if self.can_delete() && self.busy.is_none() {
            self.question = Some(WifiQuestion::Delete(
                self.selection()
                    .into_iter()
                    .map(|profile| profile.name.clone())
                    .collect(),
            ));
        }
    }

    /// The question to answer.
    pub fn question(&self) -> Option<&WifiQuestion> {
        self.question.as_ref()
    }

    /// The answer to the question: the request to send after a yes.
    pub fn answer(&mut self, yes: bool) -> Option<WifiRequest> {
        let question = self.question.take()?;
        let interface = self.interface?;
        if !yes {
            return None;
        }
        match question {
            WifiQuestion::Delete(names) => self.start(
                tr!("wifi-profiles.deleting", profiles = counted(names.len())),
                WifiRequest::Delete { interface, names },
            ),
            WifiQuestion::Replace(files) => self.start(
                tr!("wifi-profiles.replacing", profiles = counted(files.len())),
                WifiRequest::Import {
                    interface,
                    files: files.into_iter().map(|(_, file)| file).collect(),
                    replace: true,
                },
            ),
        }
    }

    /// Where the selected profile would go, one place up or down. Profiles
    /// of a group policy keep their places.
    fn move_target(&self, up: bool) -> Option<(&WlanProfile, u32)> {
        let profile = self.single()?;
        if !profile.scope.is_editable() {
            return None;
        }
        let shown: Vec<&WlanProfile> = self.shown().collect();
        let index = shown.iter().position(|other| other.name == profile.name)?;
        let target = if up { index.checked_sub(1)? } else { index + 1 };
        let other = shown.get(target)?;
        other
            .scope
            .is_editable()
            .then_some((profile, u32::try_from(target).ok()?))
    }

    /// Whether the selected profile can move one place up or down.
    pub fn can_move(&self, up: bool) -> bool {
        self.move_target(up).is_some()
    }

    /// "Move up" and "Move down".
    pub fn move_selected(&mut self, up: bool) -> Option<WifiRequest> {
        let (profile, position) = self.move_target(up)?;
        let request = WifiRequest::Move {
            interface: profile.interface,
            name: profile.name.clone(),
            position,
        };
        self.start(
            tr!("wifi-profiles.moving-the-wi-fi-profile").to_owned(),
            request,
        )
    }

    /// Whether the selection is one profile to connect with.
    pub fn can_connect(&self) -> bool {
        self.single().is_some()
    }

    /// "Connect": connects with the selected profile.
    pub fn connect_selected(&mut self) -> Option<WifiRequest> {
        let profile = self.single()?;
        let request = WifiRequest::Connect {
            interface: profile.interface,
            profile: profile.name.clone(),
            bssid: None,
        };
        self.start(
            tr!("wifi-profiles.connecting-with", name = profile.name),
            request,
        )
    }

    /// A double click on an access point: connects with the profile of its
    /// network through this access point. Without a profile the form for a
    /// new one opens, with the security the access point announces; saving
    /// it connects.
    pub fn connect_to(&mut self, access_point: &AccessPoint) -> Option<WifiRequest> {
        if self.busy.is_some() {
            return None;
        }
        if let Some(profile) = profile_for(&self.profiles, access_point) {
            let request = WifiRequest::Connect {
                interface: profile.interface,
                profile: profile.name.clone(),
                bssid: Some(access_point.bssid),
            };
            return self.start(
                tr!("wifi-profiles.connecting-with", name = profile.name),
                request,
            );
        }
        let settings = if access_point.ssid.is_empty() {
            // The user knows the name of a hidden network, the beacon does
            // not tell it.
            ProfileSecurity::of_access_point(&access_point.security).map(|security| {
                ProfileSettings {
                    security,
                    hidden: true,
                    ..ProfileSettings::new()
                }
            })
        } else {
            ProfileSettings::for_access_point(access_point)
        };
        match settings {
            Some(settings) => self.open_form(ProfileForm {
                interface: access_point.interface,
                existing: None,
                settings,
                all_users: true,
                connect: Some(Some(access_point.bssid)),
                checked: false,
                serial: 0,
            }),
            None => {
                self.notice = Some((
                    tr!(
                        "wifi-profiles.asks-for-a-sign-in",
                        ssid_text = access_point.ssid_text()
                    ),
                    true,
                ));
            }
        }
        None
    }

    /// The profiles an export writes: the selected ones, without a
    /// selection all of the adapter.
    pub fn export_names(&self) -> Vec<String> {
        let selection = self.selection();
        if selection.is_empty() {
            self.shown().map(|profile| profile.name.clone()).collect()
        } else {
            selection
                .into_iter()
                .map(|profile| profile.name.clone())
                .collect()
        }
    }

    /// "Export": writes the profiles to the folder the user chose.
    pub fn export_to(&mut self, folder: PathBuf) -> Option<WifiRequest> {
        let interface = self.interface?;
        let names = self.export_names();
        if names.is_empty() {
            return None;
        }
        self.start(
            tr!("wifi-profiles.exporting", profiles = counted(names.len())),
            WifiRequest::Export {
                interface,
                names,
                folder,
            },
        )
    }

    /// "Import": adds the profiles of the files the user chose.
    pub fn import_files(&mut self, files: Vec<PathBuf>) -> Option<WifiRequest> {
        let interface = self.interface?;
        if files.is_empty() {
            return None;
        }
        self.start(
            tr!("wifi-profiles.importing-wi-fi-profiles").to_owned(),
            WifiRequest::Import {
                interface,
                files,
                replace: false,
            },
        )
    }

    /// Takes the answer to a request.
    pub fn done(&mut self, done: WifiDone) {
        self.busy = None;
        let WifiDone { kind, mut results } = done;
        let first = results.first().map(|item| item.name.clone());
        let one = |text: &str| match &first {
            Some(name) => format!("{text} \"{name}\""),
            None => text.to_owned(),
        };
        if kind == DoneKind::Imported {
            // Names that are taken are asked about, the rest is reported.
            let (taken, rest): (Vec<_>, Vec<_>) = results
                .into_iter()
                .partition(|item| item.result == Err(ProfileError::AlreadyExists));
            let taken: Vec<(String, PathBuf)> = taken
                .into_iter()
                .filter_map(|item| Some((item.name, item.file?)))
                .collect();
            if !taken.is_empty() {
                self.question = Some(WifiQuestion::Replace(taken));
            }
            results = rest;
            if results.is_empty() {
                return;
            }
        }
        let failed: Vec<&ItemResult> = results.iter().filter(|item| item.result.is_err()).collect();
        let succeeded = results.len() - failed.len();
        if let Some(failure) = failed.first() {
            let reason = failure
                .result
                .as_ref()
                .err()
                .map(ToString::to_string)
                .unwrap_or_default();
            let text = if results.len() == 1 {
                format!("{}: {reason}", failure.name)
            } else {
                tr!(
                    "wifi-profiles.of-failed",
                    count = failed.len(),
                    profiles = counted(results.len()),
                    name = failure.name,
                    reason
                )
            };
            self.notice = Some((text, true));
            // A profile that was stored but did not connect is done with.
            if kind == DoneKind::Connected {
                self.form = None;
            }
            return;
        }
        let text = match &kind {
            DoneKind::Saved => {
                self.form = None;
                one(tr!("wifi-profiles.saved-the-wi-fi-profile"))
            }
            DoneKind::Connected => {
                self.form = None;
                one(tr!("wifi-profiles.connected-with"))
            }
            DoneKind::Deleted if succeeded == 1 => {
                one(tr!("wifi-profiles.deleted-the-wi-fi-profile"))
            }
            DoneKind::Deleted => tr!("wifi-profiles.deleted", succeeded = counted(succeeded)),
            // The list shows where the profile is now.
            DoneKind::Moved => return,
            DoneKind::Exported(folder) => {
                tr!(
                    "wifi-profiles.exported-to",
                    succeeded = counted(succeeded),
                    folder = folder.display()
                )
            }
            DoneKind::Imported if succeeded == 1 => {
                one(tr!("wifi-profiles.imported-the-wi-fi-profile"))
            }
            DoneKind::Imported => tr!("wifi-profiles.imported", succeeded = counted(succeeded)),
        };
        self.notice = Some((text, false));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use netmorph_core::wifi::{Cipher, Protocol, Security, Standard};
    use netmorph_core::wifi_profile::ProfileDetails;

    const WLAN: u128 = 1;
    const USB: u128 = 2;

    fn interface(id: u128, connected: Option<&str>) -> WifiInterface {
        WifiInterface {
            id: AdapterId::from_u128(id),
            description: format!("Adapter {id}"),
            connected_profile: connected.map(str::to_owned),
            connected_bssid: None,
        }
    }

    fn profile(adapter: u128, name: &str, security: ProfileSecurity) -> WlanProfile {
        let settings = ProfileSettings {
            name: name.to_owned(),
            ssid: name.to_owned(),
            security,
            key: if security.needs_key() {
                "password".to_owned()
            } else {
                String::new()
            },
            ..ProfileSettings::new()
        };
        WlanProfile {
            interface: AdapterId::from_u128(adapter),
            name: name.to_owned(),
            scope: ProfileScope::AllUsers,
            details: ProfileDetails::parse(&settings.to_xml().unwrap()).ok(),
        }
    }

    fn loaded() -> WifiProfiles {
        let mut policy = profile(WLAN, "Corp", ProfileSecurity::Open);
        policy.scope = ProfileScope::GroupPolicy;
        let mut own = profile(WLAN, "Guest", ProfileSecurity::Open);
        own.scope = ProfileScope::User;
        let mut state = WifiProfiles::default();
        state.set_loaded(Ok((
            vec![interface(WLAN, Some("Plant")), interface(USB, None)],
            vec![
                policy,
                profile(WLAN, "Plant", ProfileSecurity::Wpa2Personal),
                own,
                profile(WLAN, "Office", ProfileSecurity::Wpa3Transition),
                profile(USB, "Stick", ProfileSecurity::Open),
            ],
        )));
        state
    }

    fn access_point(ssid: &str, protocols: &[Protocol]) -> AccessPoint {
        AccessPoint {
            interface: AdapterId::from_u128(WLAN),
            ssid: ssid.to_owned(),
            bssid: MacAddress::new([0, 1, 2, 3, 4, 5]),
            signal_quality: 80,
            rssi_dbm: -60,
            frequency_khz: 5_180_000,
            standard: Standard::Ax,
            security: Security {
                protocols: protocols.to_vec(),
                ciphers: vec![Cipher::Ccmp],
            },
            connected: false,
        }
    }

    fn ok(kind: DoneKind, names: &[&str]) -> WifiDone {
        WifiDone {
            kind,
            results: names
                .iter()
                .map(|name| ItemResult::new(*name, Ok(())))
                .collect(),
        }
    }

    fn names(state: &WifiProfiles) -> Vec<String> {
        state.rows().into_iter().map(|row| row.name).collect()
    }

    #[test]
    fn the_list_waits_for_windows() {
        let mut state = WifiProfiles::default();
        assert!(state.message().unwrap().starts_with("Reading"));
        assert!(!state.can_create());
        state.set_loaded(Err(ProfileError::ServiceNotRunning));
        assert!(state.has_error());
        assert!(state.message().unwrap().contains("WlanSvc"));
        state.set_loaded(Ok((Vec::new(), Vec::new())));
        assert!(!state.has_error());
        assert!(state.message().unwrap().contains("no such Wi-Fi adapter"));
        state.set_loaded(Ok((vec![interface(WLAN, None)], Vec::new())));
        assert!(state.message().unwrap().contains("no Wi-Fi profiles"));
        assert!(state.can_create());
        assert_eq!(state.count_label(), "0 Wi-Fi profiles");
    }

    #[test]
    fn rows_show_the_profiles_of_one_adapter_in_order() {
        let mut state = loaded();
        assert_eq!(state.message(), None);
        assert_eq!(state.count_label(), "4 Wi-Fi profiles");
        let rows = state.rows();
        assert_eq!(names(&state), ["Corp", "Plant", "Guest", "Office"]);
        assert_eq!(rows[0].scope, "Group policy");
        assert_eq!(rows[1].position, 2);
        assert_eq!(rows[1].ssid, "Plant");
        assert_eq!(rows[1].security, "WPA2-Personal");
        assert_eq!(rows[1].mode, "Automatic");
        assert!(rows[1].connected);
        assert!(!rows[2].connected);
        assert_eq!(rows[2].scope, "Current user");
        assert_eq!(rows[3].security, "WPA2/WPA3-Personal");

        state.set_interface(AdapterId::from_u128(USB));
        assert_eq!(names(&state), ["Stick"]);
        assert_eq!(state.count_label(), "1 Wi-Fi profile");
        state.set_interface(AdapterId::from_u128(99));
        assert_eq!(state.interface().unwrap().description, "Adapter 2");
    }

    #[test]
    fn selection_follows_clicks_and_survives_reading() {
        let mut state = loaded();
        state.select("Plant", false);
        state.select("Office", true);
        state.select("Stick", true);
        assert_eq!(state.selected_count(), 2);
        assert_eq!(state.export_names(), ["Plant", "Office"]);
        state.select("Office", true);
        assert_eq!(state.export_names(), ["Plant"]);
        // A plain click on the only selected line removes the selection.
        state.select("Plant", false);
        assert_eq!(state.selected_count(), 0);
        assert_eq!(state.export_names(), ["Corp", "Plant", "Guest", "Office"]);

        state.select("Plant", false);
        state.select("Guest", true);
        let mut again = loaded();
        again.profiles.retain(|profile| profile.name != "Guest");
        state.set_loaded(Ok((again.interfaces, again.profiles)));
        assert_eq!(state.export_names(), ["Plant"]);
        // Another adapter starts without a selection.
        state.set_interface(AdapterId::from_u128(USB));
        assert_eq!(state.selected_count(), 0);
    }

    #[test]
    fn a_new_profile_is_checked_and_created() {
        let mut state = loaded();
        state.new_profile();
        let serial = state.form().unwrap().serial();
        let form = state.form_mut().unwrap();
        assert!(form.is_new());
        assert_eq!(form.title(), "New Wi-Fi profile");
        assert_eq!(form.submit_label(), "Save");
        assert!(form.all_users());
        assert_eq!(form.key_placeholder(), "Password");
        // Nothing is criticized before the first try.
        assert_eq!(form.problem(ProfileField::Ssid), None);
        assert_eq!(state.submit_form(), None);
        assert_eq!(state.busy(), None);
        let form = state.form_mut().unwrap();
        assert!(form.problem(ProfileField::Ssid).is_some());
        assert!(form.problem(ProfileField::Name).is_some());
        assert!(form.problem(ProfileField::Key).is_some());

        form.set_ssid("Hall 3");
        // Without a name the profile is named like the network.
        assert_eq!(form.problem(ProfileField::Name), None);
        form.set_key("password");
        form.set_security(ProfileSecurity::Wpa3Personal);
        form.set_security(ProfileSecurity::Other);
        form.set_auto_connect(false);
        form.set_hidden(true);
        form.set_all_users(false);
        let Some(WifiRequest::Create {
            interface,
            name,
            xml,
            scope,
            connect,
        }) = state.submit_form()
        else {
            panic!("no request");
        };
        assert_eq!(interface, AdapterId::from_u128(WLAN));
        assert_eq!(name, "Hall 3");
        assert_eq!(scope, ProfileScope::User);
        assert_eq!(connect, None);
        let details = ProfileDetails::parse(&xml.0).unwrap();
        assert_eq!(details.security(), ProfileSecurity::Wpa3Personal);
        assert!(details.hidden && !details.auto_connect);
        assert!(!format!("{xml:?}").contains("password"));
        assert_eq!(state.busy(), Some("Saving the Wi-Fi profile…"));
        // Nothing else starts meanwhile.
        assert_eq!(state.submit_form(), None);

        // A name that is taken keeps the form open.
        state.done(WifiDone {
            kind: DoneKind::Saved,
            results: vec![ItemResult::new("Hall 3", Err(ProfileError::AlreadyExists))],
        });
        assert_eq!(state.busy(), None);
        assert!(state.form().is_some());
        assert_eq!(
            state.notice(),
            Some(("Hall 3: A Wi-Fi profile with this name exists.", true))
        );
        state.form_mut().unwrap().set_name("Hall 3 new");
        assert!(state.submit_form().is_some());
        assert_eq!(state.notice(), None);
        state.done(ok(DoneKind::Saved, &["Hall 3 new"]));
        assert!(state.form().is_none());
        assert_eq!(
            state.notice(),
            Some(("Saved the Wi-Fi profile \"Hall 3 new\"", false))
        );
        state.dismiss_notice();
        assert_eq!(state.notice(), None);

        state.new_profile();
        assert!(state.form().unwrap().serial() > serial);
        state.close_form();
        assert!(state.form().is_none());
    }

    #[test]
    fn an_existing_profile_keeps_name_owner_and_key() {
        let mut state = loaded();
        assert!(!state.can_edit());
        state.select("Corp", false);
        assert!(!state.can_edit());
        state.edit_selected();
        assert!(state.form().is_none());
        state.select("Guest", false);
        state.select("Plant", true);
        assert!(!state.can_edit());
        state.select("Guest", true);
        assert!(state.can_edit());
        state.edit_selected();
        let form = state.form_mut().unwrap();
        assert!(!form.is_new());
        assert_eq!(form.title(), "Wi-Fi profile \"Plant\"");
        assert_eq!(form.key_placeholder(), "Unchanged");
        assert!(form.all_users());
        form.set_all_users(false);
        assert!(form.all_users());
        form.set_name("other");
        form.set_ssid("other");
        form.set_key("short");
        assert_eq!(state.submit_form(), None);
        let form = state.form_mut().unwrap();
        assert!(form.problem(ProfileField::Key).is_some());
        assert_eq!(form.problem(ProfileField::Name), None);
        form.set_key("");
        form.set_auto_connect(false);
        let Some(WifiRequest::Edit {
            name,
            scope,
            settings,
            ..
        }) = state.submit_form()
        else {
            panic!("no request");
        };
        assert_eq!(name, "Plant");
        assert_eq!(scope, ProfileScope::AllUsers);
        assert_eq!(settings.ssid, "Plant");
        assert!(!settings.auto_connect);
        assert!(settings.key.is_empty());
    }

    #[test]
    fn deleting_asks_first_and_spares_group_policy() {
        let mut state = loaded();
        state.request_delete();
        assert_eq!(state.question(), None);
        state.select("Corp", false);
        assert!(!state.can_delete());
        state.select("Plant", false);
        state.select("Guest", true);
        assert!(state.can_delete());
        state.request_delete();
        assert_eq!(state.question().unwrap().text(), "Delete 2 Wi-Fi profiles?");
        assert_eq!(state.question().unwrap().confirm_label(), "Delete");
        assert_eq!(state.answer(false), None);
        assert_eq!(state.question(), None);
        state.select("Guest", true);
        state.request_delete();
        assert_eq!(
            state.question().unwrap().text(),
            "Delete the Wi-Fi profile \"Plant\"?"
        );
        assert_eq!(
            state.answer(true),
            Some(WifiRequest::Delete {
                interface: AdapterId::from_u128(WLAN),
                names: vec!["Plant".to_owned()],
            })
        );
        assert_eq!(state.busy(), Some("Deleting 1 Wi-Fi profile…"));
        state.done(ok(DoneKind::Deleted, &["Plant"]));
        assert_eq!(
            state.notice(),
            Some(("Deleted the Wi-Fi profile \"Plant\"", false))
        );
        state.done(ok(DoneKind::Deleted, &["a", "b"]));
        assert_eq!(state.notice(), Some(("Deleted 2 Wi-Fi profiles", false)));
        state.done(WifiDone {
            kind: DoneKind::Deleted,
            results: vec![
                ItemResult::new("a", Ok(())),
                ItemResult::new("b", Err(ProfileError::AccessDenied)),
            ],
        });
        let (text, error) = state.notice().unwrap();
        assert!(error);
        assert!(text.starts_with("1 of 2 Wi-Fi profiles failed. b: Windows denies"));
    }

    #[test]
    fn profiles_move_one_place_but_not_past_group_policy() {
        let mut state = loaded();
        assert!(!state.can_move(true));
        state.select("Corp", false);
        assert!(!state.can_move(true) && !state.can_move(false));
        state.select("Plant", false);
        // Above it is the profile of the group policy.
        assert!(!state.can_move(true));
        assert!(state.can_move(false));
        assert_eq!(
            state.move_selected(false),
            Some(WifiRequest::Move {
                interface: AdapterId::from_u128(WLAN),
                name: "Plant".to_owned(),
                position: 2,
            })
        );
        state.done(ok(DoneKind::Moved, &["Plant"]));
        assert_eq!(state.notice(), None);
        state.select("Office", false);
        assert!(state.can_move(true));
        assert!(!state.can_move(false));
        assert_eq!(state.move_selected(false), None);
        assert!(matches!(
            state.move_selected(true),
            Some(WifiRequest::Move { position: 2, .. })
        ));
    }

    #[test]
    fn a_double_click_connects_or_asks_for_the_profile() {
        let mut state = loaded();
        // A known network connects through the access point clicked.
        let known = access_point("Plant", &[Protocol::Wpa2Personal]);
        assert_eq!(
            state.connect_to(&known),
            Some(WifiRequest::Connect {
                interface: AdapterId::from_u128(WLAN),
                profile: "Plant".to_owned(),
                bssid: Some(known.bssid),
            })
        );
        assert_eq!(state.busy(), Some("Connecting with Plant…"));
        assert_eq!(state.connect_to(&known), None);
        state.done(ok(DoneKind::Connected, &["Plant"]));
        assert_eq!(state.notice(), Some(("Connected with \"Plant\"", false)));

        // An unknown one opens the form with its security.
        let unknown = access_point("Hall 3", &[Protocol::Wpa2Personal, Protocol::Wpa3Personal]);
        assert_eq!(state.connect_to(&unknown), None);
        let form = state.form_mut().unwrap();
        assert_eq!(form.settings().ssid, "Hall 3");
        assert_eq!(form.settings().name, "Hall 3");
        assert_eq!(form.settings().security, ProfileSecurity::Wpa3Transition);
        assert!(form.connects());
        assert_eq!(form.submit_label(), "Connect");
        form.set_key("password");
        let Some(WifiRequest::Create { connect, .. }) = state.submit_form() else {
            panic!("no request");
        };
        assert_eq!(connect, Some(Some(unknown.bssid)));
        assert_eq!(state.busy(), Some("Connecting with Hall 3…"));
        // The profile is stored, the connection failed: the form closes.
        state.done(WifiDone {
            kind: DoneKind::Connected,
            results: vec![ItemResult::new(
                "Hall 3",
                Err(ProfileError::Connect("wrong key".to_owned())),
            )],
        });
        assert!(state.form().is_none());
        assert_eq!(
            state.notice(),
            Some(("Hall 3: The connection failed: wrong key", true))
        );

        // A hidden network needs its name from the user.
        let hidden = access_point("", &[Protocol::Open]);
        assert_eq!(state.connect_to(&hidden), None);
        let form = state.form().unwrap();
        assert!(form.settings().hidden);
        assert_eq!(form.settings().security, ProfileSecurity::Open);
        assert!(!form.needs_key());
        state.close_form();

        // 802.1X is not written by netmorph.
        let corporate = access_point("Campus", &[Protocol::Wpa2Enterprise]);
        assert_eq!(state.connect_to(&corporate), None);
        assert!(state.form().is_none());
        let (text, error) = state.notice().unwrap();
        assert!(error && text.contains("802.1X"), "{text}");
    }

    #[test]
    fn the_selected_profile_connects() {
        let mut state = loaded();
        assert!(!state.can_connect());
        assert_eq!(state.connect_selected(), None);
        state.select("Office", false);
        assert!(state.can_connect());
        assert_eq!(
            state.connect_selected(),
            Some(WifiRequest::Connect {
                interface: AdapterId::from_u128(WLAN),
                profile: "Office".to_owned(),
                bssid: None,
            })
        );
    }

    #[test]
    fn export_takes_the_selection_or_all() {
        let mut state = loaded();
        let folder = PathBuf::from("out");
        let Some(WifiRequest::Export { names, .. }) = state.export_to(folder.clone()) else {
            panic!("no request");
        };
        assert_eq!(names.len(), 4);
        assert_eq!(state.busy(), Some("Exporting 4 Wi-Fi profiles…"));
        state.done(ok(
            DoneKind::Exported(folder.clone()),
            &["Corp", "Plant", "Guest", "Office"],
        ));
        assert_eq!(
            state.notice(),
            Some(("Exported 4 Wi-Fi profiles to out", false))
        );
        state.select("Guest", false);
        let Some(WifiRequest::Export { names, .. }) = state.export_to(folder) else {
            panic!("no request");
        };
        assert_eq!(names, ["Guest"]);
    }

    #[test]
    fn import_asks_before_replacing() {
        let mut state = loaded();
        assert_eq!(state.import_files(Vec::new()), None);
        let files = vec![PathBuf::from("a.xml"), PathBuf::from("b.xml")];
        assert_eq!(
            state.import_files(files.clone()),
            Some(WifiRequest::Import {
                interface: AdapterId::from_u128(WLAN),
                files: files.clone(),
                replace: false,
            })
        );
        let item = |name: &str, file: &str, result| ItemResult {
            name: name.to_owned(),
            file: Some(PathBuf::from(file)),
            result,
        };
        state.done(WifiDone {
            kind: DoneKind::Imported,
            results: vec![
                item("New", "a.xml", Ok(())),
                item("Plant", "b.xml", Err(ProfileError::AlreadyExists)),
            ],
        });
        assert_eq!(
            state.notice(),
            Some(("Imported the Wi-Fi profile \"New\"", false))
        );
        let question = state.question().unwrap();
        assert_eq!(
            question.text(),
            "The Wi-Fi profile \"Plant\" exists. Replace it?"
        );
        assert_eq!(question.confirm_label(), "Replace");
        assert_eq!(
            state.answer(true),
            Some(WifiRequest::Import {
                interface: AdapterId::from_u128(WLAN),
                files: vec![PathBuf::from("b.xml")],
                replace: true,
            })
        );
        state.done(WifiDone {
            kind: DoneKind::Imported,
            results: vec![item("Plant", "b.xml", Ok(()))],
        });
        assert_eq!(state.question(), None);

        // Only taken names: nothing to report yet.
        state.dismiss_notice();
        state.done(WifiDone {
            kind: DoneKind::Imported,
            results: vec![
                item("Plant", "b.xml", Err(ProfileError::AlreadyExists)),
                item("Office", "c.xml", Err(ProfileError::AlreadyExists)),
            ],
        });
        assert_eq!(state.notice(), None);
        assert_eq!(
            state.question().unwrap().text(),
            "2 Wi-Fi profiles exist. Replace them?"
        );
        assert_eq!(state.answer(false), None);

        // A file that is no profile is an error.
        state.done(WifiDone {
            kind: DoneKind::Imported,
            results: vec![item(
                "notes.xml",
                "notes.xml",
                Err(ProfileError::Invalid(
                    "the file is no WLAN profile of Windows".to_owned(),
                )),
            )],
        });
        let (text, error) = state.notice().unwrap();
        assert!(error && text.starts_with("notes.xml: The Wi-Fi profile is not valid"));
    }

    #[test]
    fn tabs_have_names() {
        let mut state = WifiProfiles::default();
        assert_eq!(state.tab(), WifiTab::AccessPoints);
        state.set_tab(WifiTab::Profiles);
        assert_eq!(state.tab(), WifiTab::Profiles);
        assert_eq!(
            WifiTab::ALL.map(WifiTab::label),
            ["Access points", "Profiles"]
        );
    }
}
