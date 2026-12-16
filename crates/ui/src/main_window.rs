// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! State of the main window: areas, profile column, editor, log area,
//! status line, activation dialog, questions about unsaved changes and
//! close behavior.
//!
//! The view calls the methods for what the user does and for the answers
//! that arrive. What the application has to do in return, such as saving a
//! profile through the service, collects as [`Effect`]s that the view takes
//! with [`MainWindowState::take_effects`].

use std::collections::{BTreeSet, HashMap};

use netmorph_core::adapter::AdapterReference;
use netmorph_core::administration::{Category, Protection, Refusal, Rules, unlock_hint};
use netmorph_core::capture::{CaptureEntry, CaptureStatus, SettingCapture};
use netmorph_core::clipboard::{self, ClipboardContent, ClipboardError};
use netmorph_core::console::Tool;
use netmorph_core::exchange::{self, Decision};
use netmorph_core::profile::{ItemId, Profile, ProfileDocument};
use netmorph_core::scanner::Favorite;
use netmorph_core::setting::Setting;
use netmorph_core::wifi::Notes;
use netmorph_i18n::tr;
use netmorph_protocol::message::{ActivationReport, Event, LogEntry, StepStatus, Updates};

use crate::activation::{ActivationDialog, report_text};
use crate::adapter_form::DriverInfo;
use crate::adapter_list::AdapterList;
use crate::administration::{
    AdministrationInfo, AdministrationMode, AdministrationRequest, AfterUnlock, PasswordDialog,
    PasswordPurpose, sentence,
};
use crate::automation_overview::AutomationPage;
use crate::connections::Connections;
use crate::console::{Console, ConsoleField};
use crate::editor::{Panel, PerAdapterOutcome, Problem, ProfileEditor};
use crate::import::ImportDialog;
use crate::ip_form::RowKey;
use crate::log_view::LogView;
use crate::profile_list::{
    DropTarget, OverviewRow, ProfileData, ProfileDetails, ProfileList, SelectMode, SortOrder,
    new_group_name, new_profile_name,
};
use crate::run_form::RunField;
use crate::scanner::Scanner;
use crate::service_status::{ServiceAction, ServiceHint, ServiceStatus};
use crate::tcpip_form::TcpipField;
use crate::updates::UpdateInfo;
use crate::wifi_list::WifiList;
use crate::wifi_profiles::WifiProfiles;

/// Name of a profile created from the current settings.
pub fn current_profile_name() -> &'static str {
    tr!("main-window.current-settings")
}

/// Kind of a status message, for its color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusKind {
    /// The last action succeeded.
    Success,
    /// The last action succeeded with a remark.
    Warning,
    /// The last action failed.
    Error,
}

/// Message in the status line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// Kind of the message.
    pub kind: StatusKind,
    /// Text shown to the user.
    pub text: String,
}

/// Status message when the profiles cannot be read.
fn profiles_error_text(error: &str) -> String {
    tr!("main-window.the-profiles-cannot-be-read", error)
}

impl Status {
    fn new(kind: StatusKind, text: impl Into<String>) -> Self {
        Self {
            kind,
            text: text.into(),
        }
    }
}

/// Content of a system notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// Identity of the notification; a new one with the same tag replaces it.
    pub tag: String,
    /// Headline.
    pub title: String,
    /// Text below the headline.
    pub body: String,
}

/// Area of the bar on the left; it fills everything right of the bar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Area {
    /// Profile column and editor.
    #[default]
    Profiles,
    /// Wi-Fi access points in range; Wi-Fi profiles follow (R-30 to R-32).
    WiFi,
    /// Network adapters of the computer.
    Adapters,
    /// Profiles with conditions and what the automatic activation does.
    Automation,
    /// Console, network scanner and connection monitor.
    Tools,
    /// Program settings and administration mode; the language follows (R-45).
    Settings,
}

impl Area {
    /// The areas at the top of the bar, in order.
    pub const TOP: [Self; 5] = [
        Self::Profiles,
        Self::WiFi,
        Self::Adapters,
        Self::Automation,
        Self::Tools,
    ];

    /// Name of the area, the tooltip of its symbol.
    pub fn label(self) -> &'static str {
        match self {
            Self::Profiles => tr!("common.profiles"),
            Self::WiFi => tr!("common.wi-fi"),
            Self::Adapters => tr!("common.network-adapters"),
            Self::Automation => tr!("common.automation"),
            Self::Tools => tr!("main-window.tools"),
            Self::Settings => tr!("common.settings"),
        }
    }
}

/// A tab of the area "Tools".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ToolsTab {
    /// The console.
    #[default]
    Console,
    /// The network scanner.
    Scanner,
    /// The connection monitor.
    Connections,
}

impl ToolsTab {
    /// The tabs in order.
    pub const ALL: [Self; 3] = [Self::Console, Self::Scanner, Self::Connections];

    /// Name of the tab.
    pub fn label(self) -> &'static str {
        match self {
            Self::Console => tr!("main-window.console"),
            Self::Scanner => tr!("main-window.network-scanner"),
            Self::Connections => tr!("main-window.connections"),
        }
    }
}

/// What closing the main window does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAction {
    /// Hide the window; the application keeps running in the tray.
    Hide,
    /// Close the window, because the application quits.
    Close,
}

/// Work the application does for the window. The answers come back through
/// the methods named at each variant.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Read the profiles and the state of the administration mode from the
    /// service; answers [`MainWindowState::profiles_loaded`] and
    /// [`MainWindowState::administration_loaded`].
    LoadProfiles,
    /// Change the administration mode through the service; answer
    /// [`MainWindowState::administration_changed`].
    Administration(AdministrationRequest),
    /// Save a profile through the service; answer
    /// [`MainWindowState::profile_saved`].
    SaveProfile(Profile),
    /// Change the tree of groups and profiles through the service; answer
    /// [`MainWindowState::tree_changed`].
    ChangeTree(TreeChange),
    /// Put this text on the clipboard.
    WriteClipboard(String),
    /// Ask for a file and write the text of an export to it; answer
    /// [`MainWindowState::export_written`], none if the user chooses no
    /// file.
    ExportFile {
        /// Content of the file.
        text: String,
        /// What was exported, e.g. `3 profiles exported`, for the answer.
        done: String,
    },
    /// Ask for a file of an export and read it with
    /// [`netmorph_core::exchange::read_file`]; answer
    /// [`MainWindowState::import_read`], none if the user chooses no file.
    ChooseImportFile,
    /// Save the order of the profiles and the groups shown collapsed in the
    /// preferences of the user.
    SaveTreeView {
        /// Order of the profiles.
        sort: SortOrder,
        /// Groups shown collapsed.
        collapsed: BTreeSet<ItemId>,
    },
    /// Activate a saved profile through the service; events go to
    /// [`MainWindowState::activation_event`], the end to
    /// [`MainWindowState::activation_finished`].
    Activate(ItemId),
    /// Cancel the running activation after its current step.
    CancelActivation,
    /// Read the log of one activation; answer
    /// [`MainWindowState::activation_log_loaded`].
    LoadActivationLog(String),
    /// Wait [`crate::AUTO_CLOSE_DELAY_MS`], then call
    /// [`MainWindowState::activation_auto_close`] with this run.
    CloseActivationLater(u64),
    /// Save whether the activation dialog closes by itself after success.
    SaveCloseOnSuccess(bool),
    /// Read the log of the service; answer [`MainWindowState::log_loaded`].
    LoadLog,
    /// Read the current IPv4 and IPv6 configuration of the adapter; answer
    /// [`MainWindowState::current_read`].
    ReadCurrent(Option<AdapterReference>),
    /// Read the properties of the driver and the bindings of the adapter
    /// for the side panel; answer [`MainWindowState::driver_read`].
    ReadDriver(AdapterReference),
    /// Create a profile with this name from the current settings of the
    /// connected adapters the user has not hidden; answer
    /// [`MainWindowState::profile_captured`].
    CaptureProfile(String),
    /// Show a system notification.
    Notify(Notice),
    /// Put the keyboard focus into the profile name of the editor.
    FocusName,
    /// Put the keyboard focus into the name of the subprofile shown.
    FocusSubprofileName,
    /// Show the name of the group being renamed as an input field in the
    /// tree and put the keyboard focus into it.
    FocusGroupName,
    /// Check the service again, because a request to it failed; answer
    /// [`MainWindowState::set_service`].
    CheckService,
    /// Look for a new version of netmorph through the service; answer
    /// [`MainWindowState::updates_checked`].
    CheckForUpdates,
    /// Save whether the service looks for a new version once a day; answer
    /// [`MainWindowState::update_check_saved`].
    SaveUpdateCheck(bool),
    /// Install this version through the service; answer
    /// [`MainWindowState::update_started`].
    InstallUpdate(String),
    /// Save that the user was told about this version.
    SaveNotifiedUpdate(String),
    /// End the application; the user confirmed it.
    Quit,
}

/// A change of the tree of groups and profiles, carried out by the service.
#[derive(Debug, Clone, PartialEq)]
pub enum TreeChange {
    /// Add a group to `parent` (the top level for `None`), or rename the
    /// group with this ID.
    SaveGroup {
        /// ID of the group.
        id: ItemId,
        /// Its name.
        name: String,
        /// Group to add it to.
        parent: Option<ItemId>,
    },
    /// Add profiles with new IDs to a group or the top level.
    AddProfiles {
        /// The profiles.
        profiles: Vec<Profile>,
        /// Group to add them to.
        group: Option<ItemId>,
    },
    /// Move groups and profiles into a group or to the top level.
    MoveItems {
        /// The groups and profiles.
        ids: Vec<ItemId>,
        /// Group to move them into.
        group: Option<ItemId>,
        /// Item to place them before.
        before: Option<ItemId>,
    },
    /// Delete groups, with everything in them, and profiles.
    DeleteItems(Vec<ItemId>),
    /// Add imported groups and profiles to a group or the top level.
    Import {
        /// The groups and profiles, with IDs not in use.
        content: ProfileDocument,
        /// Group to add them to.
        group: Option<ItemId>,
        /// What to do with items whose name is taken, by the ID of the
        /// imported item.
        decisions: HashMap<ItemId, Decision>,
    },
}

/// What the right side of the area "Profiles" shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Detail {
    /// Nothing is selected.
    Nothing,
    /// The editor of the profile selected.
    Editor,
    /// The overview of the group selected.
    Group(ItemId),
    /// The overview of several selected items.
    Several,
}

/// Where pasted text goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasteTarget {
    /// The tree: profiles go into the group of the selection, settings into
    /// the tab of the editor.
    Tree,
    /// The tab of the editor: only settings.
    Tab,
}

/// Where the path from the file dialog for a program to start goes, see
/// [`MainWindowState::program_target`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProgramTarget {
    profile: ItemId,
    generation: u64,
    key: RowKey,
}

/// A question the window asks before it goes on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Question {
    /// The profile has unsaved changes and the user leaves it.
    Leave {
        /// Name of the profile.
        profile: String,
    },
    /// The profile has unsaved changes and the user activates it.
    Activate {
        /// Name of the profile.
        profile: String,
    },
    /// The user wants to delete groups or profiles.
    Delete {
        /// IDs of the groups and profiles.
        items: Vec<ItemId>,
        /// Headline, e.g. "Delete profile".
        title: &'static str,
        /// What is deleted, e.g. `"Line 1"` or `group "Hall 3" with 2
        /// profiles`.
        subject: String,
    },
    /// The user wants to remove the administrator password.
    RemovePassword,
}

/// An answer to a [`Question`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// Save the changes and go on.
    Save,
    /// Drop the changes and go on.
    Discard,
    /// Save, then activate.
    SaveAndActivate,
    /// Activate the saved state and keep the changes in the editor.
    ActivateSaved,
    /// Delete the profile.
    Delete,
    /// Remove the administrator password.
    Remove,
    /// Do nothing.
    Cancel,
}

impl Answer {
    /// Text of the button.
    pub fn label(self) -> &'static str {
        match self {
            Self::Save => tr!("common.save"),
            Self::Discard => tr!("common.discard"),
            Self::SaveAndActivate => tr!("main-window.save-and-activate"),
            Self::ActivateSaved => tr!("main-window.activate-saved-state"),
            Self::Delete => tr!("common.delete"),
            Self::Remove => tr!("common.remove"),
            Self::Cancel => tr!("common.cancel"),
        }
    }
}

impl Question {
    /// Headline of the dialog.
    pub fn title(&self) -> String {
        match self {
            Self::Leave { .. } | Self::Activate { .. } => tr!("common.unsaved-changes").to_owned(),
            Self::Delete { title, .. } => (*title).to_owned(),
            Self::RemovePassword => tr!("main-window.remove-the-administrator-password").to_owned(),
        }
    }

    /// Text of the dialog.
    pub fn text(&self) -> String {
        match self {
            Self::Leave { profile } => {
                tr!("main-window.has-unsaved-changes-save-them", profile)
            }
            Self::Activate { profile } => {
                tr!("main-window.has-unsaved-changes-the-service", profile)
            }
            Self::Delete { subject, .. } => {
                tr!("main-window.delete-this-cannot-be-undone", subject)
            }
            Self::RemovePassword => tr!("main-window.nothing-is-protected-any-more").to_owned(),
        }
    }

    /// The buttons, the suggested one first, cancel last.
    pub fn answers(&self) -> &'static [Answer] {
        match self {
            Self::Leave { .. } => &[Answer::Save, Answer::Discard, Answer::Cancel],
            Self::Activate { .. } => &[
                Answer::SaveAndActivate,
                Answer::ActivateSaved,
                Answer::Cancel,
            ],
            Self::Delete { .. } => &[Answer::Delete, Answer::Cancel],
            Self::RemovePassword => &[Answer::Remove, Answer::Cancel],
        }
    }
}

/// What the user wanted to do when the window asked or started saving.
#[derive(Debug, Clone, PartialEq)]
enum Pending {
    Select(ItemId, SelectMode),
    /// Select a profile just added and put the focus into its name.
    SelectNew(ItemId),
    /// Select profiles just added.
    SelectAdded(Vec<ItemId>),
    /// Close the editor, whose profile was just deleted.
    CloseEditor,
    /// Select a group and show its name as input field.
    RenameGroup(ItemId),
    Area(Area),
    NewProfile,
    NewGroup,
    NewFromCurrent,
    Copy(ItemId),
    /// Add pasted profiles to a group.
    Paste(Vec<Profile>, Option<ItemId>),
    /// Ask for a file to import.
    Import,
    Activate,
    InstallUpdate,
    Quit,
}

/// State behind the main window.
#[derive(Debug, Clone, PartialEq)]
pub struct MainWindowState {
    area: Area,
    profiles: ProfileList,
    loading_profiles: bool,
    profiles_error: Option<String>,
    editor: Option<ProfileEditor>,
    adapters: AdapterList,
    wifi: WifiList,
    wifi_profiles: WifiProfiles,
    automation: AutomationPage,
    console: Console,
    scanner: Scanner,
    connections: Connections,
    tools_tab: ToolsTab,
    service: ServiceStatus,
    updates: UpdateInfo,
    log: LogView,
    status: Option<Status>,
    question: Option<(Question, Option<Pending>)>,
    /// The dialog about the conflicts of an import.
    import: Option<ImportDialog>,
    saving: bool,
    after_save: Option<Pending>,
    activation: Option<ActivationDialog>,
    /// Number of the last activation run, see [`ActivationDialog::new`].
    activation_runs: u64,
    /// Whether the automation started the last activation.
    automatic: bool,
    close_on_success: bool,
    administration: AdministrationMode,
    /// The dialog that asks for the administrator password.
    password: Option<PasswordDialog>,
    /// The program ends once the administration mode is locked again.
    quit_after_lock: bool,
    /// Status to show once the running change of the tree succeeded.
    change_done: Option<Status>,
    /// Group whose name is shown as input field in the tree.
    renaming_group: Option<ItemId>,
    capturing: bool,
    /// Group a profile read from the current settings goes to.
    capture_group: Option<ItemId>,
    /// Profile and subprofile the current settings are read for.
    capture_tab: Option<(ItemId, ItemId)>,
    /// The adapter whose driver was read or is being read for the side
    /// panel, and the answer once it is there.
    driver: Option<(AdapterReference, Option<Result<DriverInfo, String>>)>,
    /// Whether the side panel showed a setting of the driver at the last
    /// check, see [`MainWindowState::take_effects`].
    driver_panel_open: bool,
    quitting: bool,
    effects: Vec<Effect>,
}

impl Default for MainWindowState {
    fn default() -> Self {
        Self::new(AdapterList::default(), LogView::default())
    }
}

impl MainWindowState {
    /// The state before the service answered, with the adapter list and the
    /// log area to use.
    pub fn new(adapters: AdapterList, log: LogView) -> Self {
        Self {
            area: Area::Profiles,
            profiles: ProfileList::default(),
            loading_profiles: false,
            profiles_error: None,
            editor: None,
            adapters,
            wifi: WifiList::default(),
            wifi_profiles: WifiProfiles::default(),
            automation: AutomationPage::new(log.utc_offset_minutes()),
            console: Console::default(),
            scanner: Scanner::default(),
            connections: Connections::default(),
            tools_tab: ToolsTab::default(),
            service: ServiceStatus::Checking,
            updates: UpdateInfo::default(),
            log,
            status: None,
            question: None,
            import: None,
            saving: false,
            after_save: None,
            activation: None,
            activation_runs: 0,
            automatic: false,
            close_on_success: false,
            administration: AdministrationMode::default(),
            password: None,
            quit_after_lock: false,
            change_done: None,
            renaming_group: None,
            capturing: false,
            capture_group: None,
            capture_tab: None,
            driver: None,
            driver_panel_open: false,
            quitting: false,
            effects: Vec::new(),
        }
    }

    /// The state with the saved order of the profiles and the groups shown
    /// collapsed.
    #[must_use]
    pub fn with_tree_view(mut self, sort: SortOrder, collapsed: BTreeSet<ItemId>) -> Self {
        self.profiles.set_sort(sort);
        self.profiles.set_collapsed(collapsed);
        self
    }

    /// The state with the saved choice whether the activation dialog closes
    /// by itself after success.
    #[must_use]
    pub fn with_close_on_success(mut self, close: bool) -> Self {
        self.close_on_success = close;
        self
    }

    /// The work the application has to do now; empties the list.
    ///
    /// When the side panel has just opened for a setting of the driver, or
    /// shows one for another adapter than read, the driver is read
    /// ([`Effect::ReadDriver`]).
    pub fn take_effects(&mut self) -> Vec<Effect> {
        self.check_driver();
        std::mem::take(&mut self.effects)
    }

    // --- driver of the adapter for the side panel ---------------------

    /// The adapter of the tab shown, if the side panel shows a setting of
    /// its driver.
    fn driver_panel_adapter(&self) -> Option<Option<&AdapterReference>> {
        let editor = self.editor.as_ref()?;
        matches!(editor.panel(), Some(Panel::Adapter(_))).then(|| editor.adapter())
    }

    fn check_driver(&mut self) {
        let wanted = self.driver_panel_adapter().map(|adapter| adapter.cloned());
        let opened = wanted.is_some() && !self.driver_panel_open;
        self.driver_panel_open = wanted.is_some();
        let Some(Some(reference)) = wanted else {
            return;
        };
        let read = self
            .driver
            .as_ref()
            .is_some_and(|(read, _)| *read == reference);
        if opened || !read {
            self.driver = Some((reference.clone(), None));
            self.effects.push(Effect::ReadDriver(reference));
        }
    }

    /// What was read from the driver of the adapter of the tab shown: None
    /// while it is read or if the tab has no adapter.
    pub fn driver(&self) -> Option<&Result<DriverInfo, String>> {
        let adapter = self.editor.as_ref()?.adapter()?;
        match &self.driver {
            Some((read, Some(result))) if read == adapter => Some(result),
            _ => None,
        }
    }

    /// Whether the driver of the adapter of the tab shown is being read.
    pub fn is_reading_driver(&self) -> bool {
        let adapter = self.editor.as_ref().and_then(ProfileEditor::adapter);
        matches!(&self.driver, Some((read, None)) if Some(read) == adapter)
    }

    /// The answer to [`Effect::ReadDriver`]. An answer for an adapter that
    /// is no longer asked for is dropped.
    pub fn driver_read(&mut self, adapter: &AdapterReference, result: Result<DriverInfo, String>) {
        if let Some((read, answer)) = &mut self.driver
            && read == adapter
        {
            *answer = Some(result);
        }
    }

    // --- areas, service, adapters -------------------------------------

    /// The area shown.
    pub fn area(&self) -> Area {
        self.area
    }

    /// The user chose an area. Leaving the profiles with unsaved changes
    /// asks first.
    pub fn request_area(&mut self, area: Area) {
        if area != self.area {
            self.go(Pending::Area(area));
        }
    }

    /// What the window knows about the service.
    pub fn service(&self) -> &ServiceStatus {
        &self.service
    }

    /// Takes the result of a check or start of the service. When the
    /// service answers for the first time or again after it was gone, the
    /// profiles and the log are read.
    pub fn set_service(&mut self, service: ServiceStatus) {
        let available = matches!(service, ServiceStatus::Available { .. });
        let returned = available && !self.service_connected();
        self.service = service;
        if available && (returned || !self.profiles.is_loaded()) && !self.loading_profiles {
            self.loading_profiles = true;
            self.effects.push(Effect::LoadProfiles);
            self.effects.push(Effect::LoadLog);
        }
    }

    /// Whether the service answered.
    pub fn service_connected(&self) -> bool {
        matches!(self.service, ServiceStatus::Available { .. })
    }

    /// Text about the service for the status line.
    pub fn service_text(&self) -> &'static str {
        match self.service {
            ServiceStatus::Checking => tr!("common.connecting-to-the-service"),
            ServiceStatus::Available { .. } => tr!("main-window.service-connected"),
            ServiceStatus::Starting => tr!("common.starting-the-service"),
            ServiceStatus::Unavailable(_) | ServiceStatus::StartFailed(_) => {
                tr!("main-window.no-service")
            }
        }
    }

    /// The hint about the service to show above the content.
    pub fn service_hint(&self) -> Option<ServiceHint> {
        self.service.hint()
    }

    /// The user pressed the button of the service hint. Returns what the
    /// application has to do, or `None` if that is already running.
    pub fn service_action(&mut self, action: ServiceAction) -> Option<ServiceAction> {
        match (&self.service, action) {
            (ServiceStatus::Starting, _) => None,
            (_, ServiceAction::Start) => {
                self.service = ServiceStatus::Starting;
                Some(ServiceAction::Start)
            }
            (_, ServiceAction::Retry) => {
                self.service = ServiceStatus::Checking;
                Some(ServiceAction::Retry)
            }
        }
    }

    /// The adapter list.
    pub fn adapters(&self) -> &AdapterList {
        &self.adapters
    }

    /// The adapter list, to change it.
    pub fn adapters_mut(&mut self) -> &mut AdapterList {
        &mut self.adapters
    }

    /// The list of Wi-Fi access points.
    pub fn wifi(&self) -> &WifiList {
        &self.wifi
    }

    /// The WLAN profiles of Windows.
    pub fn wifi_profiles(&self) -> &WifiProfiles {
        &self.wifi_profiles
    }

    /// The WLAN profiles of Windows, to change them.
    pub fn wifi_profiles_mut(&mut self) -> &mut WifiProfiles {
        &mut self.wifi_profiles
    }

    /// The area "Automation".
    pub fn automation(&self) -> &AutomationPage {
        &self.automation
    }

    /// The area "Automation", to hand it the overview and the log.
    pub fn automation_mut(&mut self) -> &mut AutomationPage {
        &mut self.automation
    }

    /// The console in the area "Tools".
    pub fn console(&self) -> &Console {
        &self.console
    }

    /// The console, to change its form and hand it the output.
    pub fn console_mut(&mut self) -> &mut Console {
        &mut self.console
    }

    /// The network scanner in the area "Tools".
    pub fn scanner(&self) -> &Scanner {
        &self.scanner
    }

    /// The network scanner, to change its form and hand it the results.
    pub fn scanner_mut(&mut self) -> &mut Scanner {
        &mut self.scanner
    }

    /// The connection monitor in the area "Tools".
    pub fn connections(&self) -> &Connections {
        &self.connections
    }

    /// The connection monitor, to change its filter and hand it the
    /// connections.
    pub fn connections_mut(&mut self) -> &mut Connections {
        &mut self.connections
    }

    /// Whether the connection monitor is shown.
    pub fn shows_connections(&self) -> bool {
        self.area == Area::Tools && self.tools_tab == ToolsTab::Connections
    }

    /// The tab shown in the area "Tools".
    pub fn tools_tab(&self) -> ToolsTab {
        self.tools_tab
    }

    /// Shows a tab of the area "Tools".
    pub fn set_tools_tab(&mut self, tab: ToolsTab) {
        self.tools_tab = tab;
    }

    /// Takes an address of the scanner into the console: chooses the
    /// program, puts the address into its target and shows the console.
    pub fn open_in_console(&mut self, tool: Tool, target: &str) {
        self.console.set_tool(tool);
        self.console.set_value(ConsoleField::Target, target);
        self.tools_tab = ToolsTab::Console;
        self.area = Area::Tools;
    }

    /// Uses the favorites of the network scanner from the preferences.
    #[must_use]
    pub fn with_scanner_favorites(mut self, favorites: Vec<Favorite>) -> Self {
        self.scanner = Scanner::with_favorites(favorites);
        self
    }

    /// The user clicked a profile in another area: the area "Profiles"
    /// shows it.
    pub fn show_profile(&mut self, id: ItemId) {
        if self.profiles.find(id).is_none() {
            return;
        }
        self.area = Area::Profiles;
        self.request_select(id);
    }

    /// The list of Wi-Fi access points, to change it.
    pub fn wifi_mut(&mut self) -> &mut WifiList {
        &mut self.wifi
    }

    /// Uses the saved notes of the user about access points.
    #[must_use]
    pub fn with_wifi_notes(mut self, notes: Notes) -> Self {
        self.wifi = WifiList::new(notes);
        self
    }

    // --- profile column -----------------------------------------------

    /// The profile column.
    pub fn profiles(&self) -> &ProfileList {
        &self.profiles
    }

    /// Changes the search text of the profile column.
    pub fn set_search(&mut self, search: &str) {
        self.profiles.set_search(search);
    }

    /// Adds a setting kind to the filter of the profile column or removes
    /// it.
    pub fn toggle_filter(&mut self, kind: &str) {
        self.profiles.toggle_filter(kind);
    }

    /// Shows all profiles again, whatever they apply.
    pub fn clear_filter(&mut self) {
        self.profiles.clear_filter();
    }

    /// Changes the order of the profiles; it is kept in the preferences.
    pub fn set_sort(&mut self, sort: SortOrder) {
        if sort != self.profiles.sort() {
            self.profiles.set_sort(sort);
            self.save_tree_view();
        }
    }

    /// Shows or hides the content of a group; kept in the preferences.
    pub fn set_expanded(&mut self, id: ItemId, expanded: bool) {
        if self.profiles.set_expanded(id, expanded) {
            self.save_tree_view();
        }
    }

    /// Left and right arrow: hides or shows the content of the selected
    /// group.
    pub fn expand_selection(&mut self, expanded: bool) {
        if let Some(group) = self.profiles.selected_group() {
            self.set_expanded(group, expanded);
        }
    }

    fn save_tree_view(&mut self) {
        self.effects.push(Effect::SaveTreeView {
            sort: self.profiles.sort(),
            collapsed: self.profiles.collapsed().clone(),
        });
    }

    /// The profile of the last successful activation.
    pub fn active_profile(&self) -> Option<ItemId> {
        self.log.active_profile()
    }

    /// Tooltip of a profile in the tree.
    pub fn profile_tooltip(&self, id: ItemId) -> Option<String> {
        self.profiles.tooltip(id, self.log.utc_offset_minutes())
    }

    /// The profiles of the overview of a group.
    pub fn group_overview(&self, group: ItemId) -> Vec<OverviewRow> {
        self.profiles
            .group_overview(group, self.log.utc_offset_minutes())
    }

    /// The profiles of the overview of several selected items.
    pub fn selection_overview(&self) -> Vec<OverviewRow> {
        self.profiles
            .selection_overview(self.log.utc_offset_minutes())
    }

    /// What the right side shows.
    pub fn detail(&self) -> Detail {
        if self.editor.is_some() {
            Detail::Editor
        } else if let Some(group) = self.profiles.selected_group() {
            Detail::Group(group)
        } else if self.profiles.selection().is_empty() {
            Detail::Nothing
        } else {
            Detail::Several
        }
    }

    /// Takes the profiles read from the service.
    pub fn profiles_loaded(&mut self, result: Result<ProfileData, String>) {
        self.loading_profiles = false;
        match result {
            Ok(data) => {
                // The message about the failed read is out of date now.
                if let Some(error) = self.profiles_error.take()
                    && self
                        .status
                        .as_ref()
                        .is_some_and(|status| status.text == profiles_error_text(&error))
                {
                    self.status = None;
                }
                self.take_data(data);
            }
            Err(error) => {
                self.service_failed(profiles_error_text(&error));
                self.profiles_error = Some(error);
            }
        }
    }

    /// Why the last reading of the profiles failed, if it did.
    pub fn profiles_error(&self) -> Option<&str> {
        self.profiles_error.as_deref()
    }

    /// Reads the profiles again when the window comes to the front or the
    /// pointer rests on the tray icon, so that tree and menu also show
    /// profiles changed by another client. Without a service it is checked
    /// again instead.
    pub fn reload_profiles(&mut self) {
        match self.service {
            ServiceStatus::Available { .. } => {
                if !self.loading_profiles {
                    self.loading_profiles = true;
                    self.effects.push(Effect::LoadProfiles);
                }
            }
            ServiceStatus::Unavailable(_) | ServiceStatus::StartFailed(_) => {
                self.effects.push(Effect::CheckService);
            }
            ServiceStatus::Checking | ServiceStatus::Starting => {}
        }
    }

    /// Takes a new state of the profiles. An editor without changes shows
    /// the new saved state or closes if its profile is gone. One with
    /// changes stays; saving adds a profile that is gone again.
    fn take_data(&mut self, data: ProfileData) {
        let had_profile = self.has_edited_profile();
        self.profiles.set_data(data);
        if self
            .renaming_group
            .is_some_and(|id| self.profiles.find_group(id).is_none())
        {
            self.renaming_group = None;
        }
        let Some(editor) = &mut self.editor else {
            return;
        };
        match self.profiles.find(editor.id()) {
            None if editor.is_dirty() => {
                if had_profile {
                    self.status = Some(Status::new(
                        StatusKind::Warning,
                        tr!(
                            "main-window.was-deleted-elsewhere-save-to",
                            name = editor.saved().name
                        ),
                    ));
                }
            }
            None => {
                self.editor = None;
            }
            Some(saved) if !editor.is_dirty() && saved != editor.saved() => {
                editor.saved_as(saved.clone());
            }
            Some(_) => {}
        }
    }

    /// Whether the profile in the editor is among the profiles read last.
    fn has_edited_profile(&self) -> bool {
        self.editor
            .as_ref()
            .is_some_and(|editor| self.profiles.find(editor.id()).is_some())
    }

    /// Whether deleting the items deletes the profile in the editor.
    fn deletes_edited_profile(&self, items: &[ItemId]) -> bool {
        let mut item = self.editor.as_ref().map(ProfileEditor::id);
        while let Some(id) = item {
            if items.contains(&id) {
                return true;
            }
            item = self.profiles.parent_of(id).flatten();
        }
        false
    }

    /// Opens the editor for the profile selected alone, keeps it for the
    /// same profile and closes it otherwise.
    fn sync_editor(&mut self) {
        let selected = self.profiles.selected_profile();
        if selected != self.editor.as_ref().map(ProfileEditor::id) {
            self.editor = selected
                .and_then(|id| self.profiles.find(id))
                .cloned()
                .map(ProfileEditor::new);
        }
        if self
            .renaming_group
            .is_some_and(|id| self.profiles.selection() != [id])
        {
            self.renaming_group = None;
        }
    }

    /// The user clicked a profile or group. Leaving a profile with unsaved
    /// changes asks first.
    pub fn request_select(&mut self, id: ItemId) {
        self.request_select_with(id, SelectMode::Single);
    }

    /// The user clicked a profile or group, with Ctrl or Shift for
    /// [`SelectMode::Toggle`] or [`SelectMode::Range`].
    pub fn request_select_with(&mut self, id: ItemId, mode: SelectMode) {
        let after = self.profiles.selection_after(id, mode);
        if after != self.profiles.selection() {
            self.go(Pending::Select(id, mode));
        }
    }

    /// Up and down arrow: selects the row above or below.
    pub fn select_neighbour(&mut self, delta: isize) {
        if let Some(id) = self.profiles.neighbour(delta) {
            self.request_select(id);
        }
    }

    /// The user pressed "+ Profile": a new profile is saved in the group of
    /// the selection and selected.
    pub fn request_new(&mut self) {
        self.go(Pending::NewProfile);
    }

    /// The user pressed "+ Group": a new group is saved in the group of the
    /// selection, selected and its name shown for renaming.
    pub fn request_new_group(&mut self) {
        self.go(Pending::NewGroup);
    }

    /// The user wants a new profile from the current settings: it is read,
    /// then saved in the group of the selection and selected.
    pub fn request_new_from_current(&mut self) {
        self.go(Pending::NewFromCurrent);
    }

    /// The answer to [`Effect::CaptureProfile`]: the profile and one entry
    /// per setting tried.
    pub fn profile_captured(&mut self, result: Result<(Profile, Vec<CaptureEntry>), String>) {
        self.capturing = false;
        let group = self
            .capture_group
            .take()
            .filter(|id| self.profiles.find_group(*id).is_some());
        match result {
            Ok((mut profile, entries)) if !profile.subprofiles.is_empty() => {
                let gaps: Vec<String> = entries
                    .iter()
                    .filter(|entry| entry.status != CaptureStatus::Captured)
                    .map(|entry| {
                        let message = entry.message.as_deref().unwrap_or_default();
                        format!("{} {}: {message}", entry.kind, entry.status)
                    })
                    .collect();
                let done = if gaps.is_empty() {
                    Status::new(
                        StatusKind::Success,
                        tr!("main-window.profile-created-from-the-current"),
                    )
                } else {
                    Status::new(
                        StatusKind::Warning,
                        tr!(
                            "main-window.profile-created-with-gaps",
                            gaps = gaps.join("; ")
                        ),
                    )
                };
                // The group may have got a profile of this name meanwhile.
                profile.name = self.profiles.unique_name(&profile.name, group);
                self.save_new(profile, group, done);
            }
            Ok((_, entries)) => {
                let reasons: Vec<&str> = entries
                    .iter()
                    .filter_map(|entry| entry.message.as_deref())
                    .collect();
                self.fail(if reasons.is_empty() {
                    tr!("main-window.no-connected-adapter-to-read").to_owned()
                } else {
                    tr!(
                        "main-window.no-setting-could-be-read",
                        reasons = reasons.join("; ")
                    )
                });
            }
            Err(error) => self.fail(tr!("main-window.the-current-settings-cannot-be", error)),
        }
    }

    /// The user duplicates a profile: the copy is saved in the same group
    /// and selected. That of a central profile goes to the top level.
    pub fn request_copy(&mut self, id: ItemId) {
        self.go(Pending::Copy(id));
    }

    /// The user wants to rename a profile or group (context menu or F2). A
    /// profile is selected and its name in the editor gets the focus, saved
    /// with "Save". A group shows its name as input field in the tree.
    pub fn request_rename(&mut self, id: ItemId) {
        if self.refuses_central(&[id]) {
            return;
        }
        if self.profiles.find_group(id).is_some() {
            self.go(Pending::RenameGroup(id));
            return;
        }
        self.request_select(id);
        if self.editor.as_ref().map(ProfileEditor::id) == Some(id) {
            self.effects.push(Effect::FocusName);
        }
    }

    /// F2: renames the item clicked last if it is selected.
    pub fn rename_selection(&mut self) {
        if let [id] = self.profiles.selection() {
            self.request_rename(*id);
        }
    }

    /// The group whose name is shown as input field.
    pub fn renaming_group(&self) -> Option<ItemId> {
        self.renaming_group
    }

    /// The user confirmed the new name of the group (Enter or leaving the
    /// field). An invalid name keeps the field and names the problem.
    pub fn rename_group(&mut self, name: &str) {
        let Some(id) = self.renaming_group else {
            return;
        };
        let Some(group) = self.profiles.find_group(id) else {
            self.renaming_group = None;
            return;
        };
        if name.trim() == group.name {
            self.renaming_group = None;
            return;
        }
        let parent = self.profiles.parent_of(id).flatten();
        match self.profiles.validate_group(name, parent, Some(id)) {
            Ok(name) => {
                self.renaming_group = None;
                self.change(
                    TreeChange::SaveGroup {
                        id,
                        name,
                        parent: None,
                    },
                    None,
                    Status::new(StatusKind::Success, tr!("main-window.group-renamed")),
                );
            }
            Err(error) => self.fail(tr!("main-window.not-renamed", error)),
        }
    }

    /// The user left the name of the group with Escape.
    pub fn cancel_rename_group(&mut self) {
        self.renaming_group = None;
    }

    /// The user wants to delete a group or profile; if it is selected, the
    /// whole selection. The window asks first.
    pub fn request_delete(&mut self, id: ItemId) {
        let items = if self.profiles.is_selected(id) {
            self.profiles.selection().to_vec()
        } else {
            vec![id]
        };
        if self.refuses_central(&items) {
            return;
        }
        let profiles = |group: &netmorph_core::profile::ProfileGroup| match group.profile_count() {
            1 => tr!("common.1-profile").to_owned(),
            count => tr!("common.count-profiles", count),
        };
        let (title, subject) = match items.as_slice() {
            [id] => match (self.profiles.find(*id), self.profiles.find_group(*id)) {
                (Some(profile), _) => (
                    tr!("main-window.delete-profile"),
                    format!("\"{}\"", profile.name),
                ),
                (None, Some(group)) => (
                    tr!("main-window.delete-group"),
                    tr!(
                        "main-window.group-with",
                        name = group.name,
                        group = profiles(group)
                    ),
                ),
                (None, None) => return,
            },
            _ => {
                let count = self.profiles.selected_profiles().len();
                let profiles = if count == 1 {
                    tr!("common.1-profile").to_owned()
                } else {
                    tr!("common.count-profiles", count)
                };
                (
                    tr!("common.delete"),
                    tr!("main-window.items-with", count = items.len(), profiles),
                )
            }
        };
        self.question = Some((
            Question::Delete {
                items,
                title,
                subject,
            },
            None,
        ));
    }

    /// Whether one of the items is provided centrally and cannot be
    /// changed; the status line then says so.
    fn refuses_central(&mut self, items: &[ItemId]) -> bool {
        let Some(id) = items.iter().find(|id| self.profiles.is_central(**id)) else {
            return false;
        };
        let name = match (self.profiles.find(*id), self.profiles.find_group(*id)) {
            (Some(profile), _) => profile.name.clone(),
            (None, Some(group)) => group.name.clone(),
            (None, None) => String::new(),
        };
        self.fail(tr!("main-window.is-provided-centrally-and-cannot", name));
        true
    }

    /// Delete key: deletes the selection after asking.
    pub fn delete_selection(&mut self) {
        if let Some(id) = self.profiles.selection().first().copied() {
            self.request_delete(id);
        }
    }

    /// The user dropped the dragged item, with the selection if it is part
    /// of it. Drops that change nothing or are not allowed do nothing.
    pub fn drop_items(&mut self, dragged: ItemId, target: DropTarget) {
        if let Some((ids, group, before)) = self.profiles.plan_drop(dragged, target) {
            let count = ids.len();
            self.change(
                TreeChange::MoveItems { ids, group, before },
                None,
                Status::new(
                    StatusKind::Success,
                    if count == 1 {
                        tr!("main-window.moved").to_owned()
                    } else {
                        tr!("main-window.items-moved", count)
                    },
                ),
            );
        }
    }

    /// Whether "Move to" of the item may offer this group (`None`: the top
    /// level).
    /// Not offered are groups the items are in already, where moving would
    /// only put them at the end.
    pub fn can_move_to(&self, id: ItemId, group: Option<ItemId>) -> bool {
        let items = if self.profiles.is_selected(id) {
            self.profiles.selection().to_vec()
        } else {
            vec![id]
        };
        !items
            .iter()
            .all(|item| self.profiles.parent_of(*item) == Some(group))
            && self.profiles.plan_drop(id, target_of(group)).is_some()
    }

    /// The user chose "Move to" in the context menu of an item.
    pub fn move_to(&mut self, id: ItemId, group: Option<ItemId>) {
        self.drop_items(id, target_of(group));
    }

    // --- clipboard ----------------------------------------------------

    /// Ctrl+C or "Copy" in the tree: the selected profiles and those in
    /// selected groups go to the clipboard as saved.
    pub fn copy_selection(&mut self) {
        let profiles: Vec<Profile> = self
            .profiles
            .selected_profiles()
            .into_iter()
            .cloned()
            .collect();
        match profiles.len() {
            0 => self.fail(tr!("main-window.select-profiles-to-copy").to_owned()),
            count => {
                self.effects
                    .push(Effect::WriteClipboard(clipboard::profiles_to_text(
                        &profiles,
                    )));
                self.status = Some(Status::new(
                    StatusKind::Success,
                    if count == 1 {
                        tr!("main-window.profile-copied").to_owned()
                    } else {
                        tr!("main-window.profiles-copied", count)
                    },
                ));
            }
        }
    }

    /// "Copy" in the context menu of an item: copies the selection if the
    /// item is part of it, otherwise the item alone, which then is selected.
    pub fn copy_item(&mut self, id: ItemId) {
        if !self.profiles.is_selected(id) {
            self.request_select(id);
            if !self.profiles.is_selected(id) {
                return;
            }
        }
        self.copy_selection();
    }

    /// "Copy settings" of a tab: all settings of the tab shown as they
    /// would be saved.
    pub fn copy_tab_settings(&mut self) {
        let Some(editor) = &self.editor else {
            return;
        };
        match editor.tab_settings() {
            Err(problem) => self.fail(tr!("main-window.not-copied", problem = problem.text())),
            Ok(settings) if settings.is_empty() => {
                self.fail(tr!("main-window.the-tab-sets-nothing-to").to_owned());
            }
            Ok(settings) => self.copy_settings(&settings),
        }
    }

    /// "Copy setting" of a setting of the tab shown, by its kind.
    pub fn copy_setting(&mut self, kind: &str) {
        let Some(editor) = &self.editor else {
            return;
        };
        match editor.tab_setting(kind) {
            Err(problem) => self.fail(tr!("main-window.not-copied", problem = problem.text())),
            Ok(None) => self.fail(tr!("main-window.the-setting-is-not-set").to_owned()),
            Ok(Some(setting)) => self.copy_settings(&[setting]),
        }
    }

    fn copy_settings(&mut self, settings: &[Setting]) {
        self.effects
            .push(Effect::WriteClipboard(clipboard::settings_to_text(
                settings,
            )));
        self.status = Some(Status::new(
            StatusKind::Success,
            match settings.len() {
                1 => tr!("main-window.setting-copied").to_owned(),
                count => tr!("main-window.settings-copied", count),
            },
        ));
    }

    /// Ctrl+V or "Paste": the text of the clipboard. Profiles are saved as
    /// new profiles in the group of the selection and selected; settings go
    /// into the tab shown in place of those of their kind, unsaved.
    pub fn paste(&mut self, text: &str, target: PasteTarget) {
        let content = match clipboard::read(text) {
            Ok(content) => content,
            Err(ClipboardError::NotNetmorph) => {
                self.fail(tr!("main-window.the-clipboard-holds-nothing-of-netmorph").to_owned());
                return;
            }
            Err(error) => {
                self.fail(tr!("main-window.not-pasted", error));
                return;
            }
        };
        match (content, target) {
            (ClipboardContent::Settings(settings), _) => self.paste_settings(&settings),
            (ClipboardContent::Profiles(_), PasteTarget::Tab) => {
                self.fail(tr!("main-window.the-clipboard-holds-profiles-paste").to_owned());
            }
            (ClipboardContent::Profiles(profiles), PasteTarget::Tree) => {
                if profiles.is_empty() {
                    self.fail(tr!("main-window.the-clipboard-holds-no-profiles").to_owned());
                    return;
                }
                let group = self.profiles.target_group();
                let mut names: Vec<String> = Vec::new();
                let profiles = profiles
                    .into_iter()
                    .map(|mut profile| {
                        renew_ids(&mut profile);
                        // Unique among the profiles of the group and those
                        // pasted before it.
                        profile.name =
                            self.profiles
                                .unique_name_besides(&profile.name, group, &names);
                        names.push(profile.name.clone());
                        profile
                    })
                    .collect();
                self.go(Pending::Paste(profiles, group));
            }
        }
    }

    fn paste_settings(&mut self, settings: &[Setting]) {
        if let Some(id) = self.editor.as_ref().map(ProfileEditor::id)
            && self.refuses_central(&[id])
        {
            return;
        }
        let Some(editor) = &mut self.editor else {
            self.fail(tr!("main-window.select-a-profile-to-paste").to_owned());
            return;
        };
        let tab = editor
            .tab_labels()
            .get(editor.selected_tab())
            .map(|name| (*name).to_owned())
            .unwrap_or_default();
        match editor.paste_settings(settings) {
            0 => self.fail(tr!("main-window.none-of-the-settings-can").to_owned()),
            count => {
                let what = if count == 1 {
                    tr!("main-window.1-setting").to_owned()
                } else {
                    tr!("main-window.settings", count)
                };
                self.status = Some(Status::new(
                    StatusKind::Success,
                    tr!("main-window.pasted-into-save-to-keep", what, tab),
                ));
            }
        }
    }

    // --- export and import --------------------------------------------

    /// "Export all": every group and profile as saved goes to a file.
    pub fn export_all(&mut self) {
        match self.profiles.document().cloned() {
            Some(document) if !self.profiles.is_empty() => self.export(&document),
            _ => self.fail(tr!("main-window.there-is-nothing-to-export").to_owned()),
        }
    }

    /// "Export selection": the selected groups, with everything in them,
    /// and profiles as saved go to a file.
    pub fn export_selection(&mut self) {
        let ids = self.profiles.selection().to_vec();
        self.export_items(&ids);
    }

    /// "Export" in the context menu of an item: exports the selection if
    /// the item is part of it, otherwise the item alone.
    pub fn export_item(&mut self, id: ItemId) {
        if self.profiles.is_selected(id) {
            self.export_selection();
        } else {
            self.export_items(&[id]);
        }
    }

    fn export_items(&mut self, ids: &[ItemId]) {
        if ids.is_empty() {
            self.fail(tr!("main-window.select-groups-or-profiles-to").to_owned());
            return;
        }
        let content = self
            .profiles
            .document()
            .map(|document| exchange::selection(document, ids));
        match content {
            Some(Ok(content)) => self.export(&content),
            Some(Err(error)) => self.fail(tr!("main-window.not-exported", error)),
            None => {}
        }
    }

    fn export(&mut self, content: &ProfileDocument) {
        match exchange::to_text(content) {
            Ok(export) => {
                let mut done = match content.all_profiles().len() {
                    1 => tr!("main-window.1-profile-exported").to_owned(),
                    count => tr!("main-window.profiles-exported", count),
                };
                if export.removed_secrets > 0 {
                    done.push_str(tr!("main-window.without-passwords"));
                }
                self.effects.push(Effect::ExportFile {
                    text: export.text,
                    done,
                });
            }
            Err(error) => self.fail(tr!("main-window.not-exported", error)),
        }
    }

    /// The answer to [`Effect::ExportFile`]: the path of the file written,
    /// or why it was not written.
    pub fn export_written(&mut self, done: &str, result: Result<String, String>) {
        match result {
            Ok(path) => {
                self.status = Some(Status::new(
                    StatusKind::Success,
                    tr!("main-window.to", done, path),
                ));
            }
            Err(error) => self.fail(tr!("main-window.not-exported", error)),
        }
    }

    /// A page of the Windows settings did not open.
    pub fn windows_page_failed(&mut self, text: String) {
        self.fail(text);
    }

    /// "Import": asks for a file, after the question about unsaved
    /// changes.
    pub fn request_import(&mut self) {
        if self.service_connected() && self.profiles.is_loaded() && !self.saving {
            self.go(Pending::Import);
        }
    }

    /// The answer to [`Effect::ChooseImportFile`]: the name of the file and
    /// what it holds. The content goes into the group of the selection;
    /// names that are taken open the dialog first.
    pub fn import_read(&mut self, file: &str, result: Result<ProfileDocument, String>) {
        let mut content = match result {
            Ok(content) => content,
            Err(error) => {
                self.fail(tr!("main-window.not-imported", error));
                return;
            }
        };
        let Some(document) = self.profiles.document() else {
            return;
        };
        if content.groups.is_empty() && content.profiles.is_empty() {
            self.fail(tr!("main-window.not-imported-holds-no-profiles", file));
            return;
        }
        // The file can come from this computer: its IDs may be in use.
        exchange::renew_ids(&mut content);
        let group = self.profiles.target_group();
        match exchange::conflicts(document, group, &content) {
            Err(error) => self.fail(tr!("main-window.not-imported", error)),
            Ok(conflicts) if conflicts.is_empty() => {
                self.start_import(content, group, HashMap::new());
            }
            Ok(conflicts) => {
                self.import = Some(ImportDialog::new(file, content, group, conflicts, |id| {
                    self.profiles.is_central(id)
                }));
            }
        }
    }

    /// The program to start in row `key` of the tab shown, as target of a
    /// file dialog.
    pub fn program_target(&self, key: RowKey) -> Option<ProgramTarget> {
        let editor = self.editor.as_ref()?;
        Some(ProgramTarget {
            profile: editor.id(),
            generation: editor.generation(),
            key,
        })
    }

    /// The answer of the file dialog for a program: the full path of the
    /// file, which replaces what was typed, or why there is none. While the
    /// dialog is open the editor can show a new state of the profile, where
    /// `target` would name another row; the path is then not entered.
    /// Returns whether it was entered.
    pub fn program_chosen(
        &mut self,
        target: ProgramTarget,
        result: &Result<String, String>,
    ) -> bool {
        let path = match result {
            Ok(path) => path,
            Err(error) => {
                self.fail(tr!("main-window.no-file-chosen", error));
                return false;
            }
        };
        let field = TcpipField::Run(RunField::StartPath(target.key));
        let entered = self.program_target(target.key) == Some(target)
            && self
                .editor
                .as_mut()
                .is_some_and(|editor| editor.tcpip_mut().set_value(field, path));
        if !entered {
            self.fail(tr!("main-window.file-not-entered-the-profile").to_owned());
        }
        entered
    }

    /// The dialog about the conflicts of an import.
    pub fn import_dialog(&self) -> Option<&ImportDialog> {
        self.import.as_ref()
    }

    /// The user chose what to do with one conflict of the import.
    pub fn set_import_decision(&mut self, index: usize, decision: Decision) {
        if let Some(dialog) = &mut self.import {
            dialog.set_decision(index, decision);
        }
    }

    /// The user chose the same for all conflicts of the import.
    pub fn set_import_decisions(&mut self, decision: Decision) {
        if let Some(dialog) = &mut self.import {
            dialog.set_all(decision);
        }
    }

    /// "Import" in the dialog.
    pub fn confirm_import(&mut self) {
        if self.saving {
            return;
        }
        if let Some(dialog) = self.import.take() {
            let decisions = dialog.decisions();
            let group = dialog.group();
            self.start_import(dialog.content().clone(), group, decisions);
        }
    }

    /// "Cancel" in the dialog: nothing is imported.
    pub fn cancel_import(&mut self) {
        self.import = None;
    }

    fn start_import(
        &mut self,
        content: ProfileDocument,
        group: Option<ItemId>,
        decisions: HashMap<ItemId, Decision>,
    ) {
        let Some(document) = self.profiles.document() else {
            return;
        };
        // The same import on the copy shown tells what the service does.
        let mut preview = document.clone();
        let merged = match exchange::merge(&mut preview, group, content.clone(), &decisions) {
            Ok(merged) => merged,
            Err(error) => {
                self.fail(tr!("main-window.not-imported", error));
                return;
            }
        };
        let changed = merged.changed();
        if merged.is_empty() {
            self.status = Some(Status::new(
                StatusKind::Warning,
                tr!("common.nothing-imported", merged = merged.describe()),
            ));
            return;
        }
        self.change(
            TreeChange::Import {
                content,
                group,
                decisions,
            },
            Some(Pending::SelectAdded(changed)),
            Status::new(
                StatusKind::Success,
                tr!("common.imported", merged = merged.describe()),
            ),
        );
    }

    // --- changes of the tree ------------------------------------------

    /// Sends a change of the tree to the service. `then` runs once it is
    /// saved, `done` is shown then. Nothing happens while another change or
    /// save runs.
    fn change(&mut self, change: TreeChange, then: Option<Pending>, done: Status) {
        if self.saving || !self.service_connected() {
            return;
        }
        self.saving = true;
        self.after_save = then;
        self.change_done = Some(done);
        self.effects.push(Effect::ChangeTree(change));
    }

    /// The answer to [`Effect::ChangeTree`].
    pub fn tree_changed(&mut self, result: Result<ProfileData, String>) {
        self.saving = false;
        let then = self.after_save.take();
        let done = self.change_done.take();
        match result {
            Ok(data) => {
                self.take_data(data);
                // Changes to a profile deleted elsewhere stay in the editor.
                if !self.is_dirty() || self.has_edited_profile() {
                    self.sync_editor();
                }
                self.status = done;
                if let Some(then) = then {
                    self.run(then);
                }
            }
            Err(error) => self.service_failed(tr!("main-window.the-change-was-not-saved", error)),
        }
    }

    // --- editor -------------------------------------------------------

    /// The editor of the selected profile.
    pub fn editor(&self) -> Option<&ProfileEditor> {
        self.editor.as_ref()
    }

    /// The editor, to change the working copy; `None` for a central
    /// profile, which cannot be changed.
    pub fn editor_mut(&mut self) -> Option<&mut ProfileEditor> {
        if self.is_read_only() {
            return None;
        }
        self.editor.as_mut()
    }

    /// Whether the selected profile is provided centrally and only shown.
    pub fn is_read_only(&self) -> bool {
        self.editor
            .as_ref()
            .is_some_and(|editor| self.profiles.is_central(editor.id()))
    }

    /// What the selected profile does, if it can only be shown.
    pub fn read_only_profile(&self) -> Option<ProfileDetails> {
        let id = self.editor.as_ref().filter(|_| self.is_read_only())?.id();
        self.profiles.details(id)
    }

    /// Whether the editor has unsaved changes.
    pub fn is_dirty(&self) -> bool {
        self.editor.as_ref().is_some_and(ProfileEditor::is_dirty)
    }

    /// The working copy, or why it cannot be saved: an invalid field, an
    /// error of a setting or a name another profile has.
    fn checked_profile(&self) -> Result<Profile, Problem> {
        let editor = self
            .editor
            .as_ref()
            .ok_or_else(|| Problem::Name(tr!("main-window.no-profile-selected").to_owned()))?;
        let profile = editor.working_profile()?;
        let group = self.profiles.parent_of(profile.id).flatten();
        self.profiles
            .validate(&profile.name, group, Some(profile.id))
            .map_err(|error| Problem::Name(error.to_string()))?;
        Ok(profile)
    }

    /// The first problem of the working copy, for the tooltip of the
    /// locked buttons.
    pub fn problem(&self) -> Option<String> {
        self.checked_profile().err().map(|problem| problem.text())
    }

    /// The error of the profile name, for the name field.
    pub fn name_error(&self) -> Option<String> {
        match self.checked_profile() {
            Err(Problem::Name(message)) => Some(message),
            _ => None,
        }
    }

    /// Whether "Save" is possible: changes without problems and no save
    /// running.
    pub fn can_save(&self) -> bool {
        !self.saving
            && self.is_dirty()
            && self.checked_profile().is_ok()
            && self.service_connected()
    }

    /// Whether "Activate" is possible.
    pub fn can_activate(&self) -> bool {
        self.editor.is_some()
            && self.activation.is_none()
            && !self.saving
            && self.service_connected()
            && (!self.is_dirty() || self.checked_profile().is_ok())
    }

    /// Whether a save runs.
    pub fn is_saving(&self) -> bool {
        self.saving
    }

    /// The user pressed "Save".
    pub fn save(&mut self) {
        self.save_then(None);
    }

    fn save_then(&mut self, then: Option<Pending>) {
        if self.saving || self.is_read_only() {
            return;
        }
        match self.checked_profile() {
            Ok(profile) => {
                self.saving = true;
                self.after_save = then;
                self.effects.push(Effect::SaveProfile(profile));
            }
            Err(problem) => self.fail(tr!("main-window.not-saved", problem = problem.text())),
        }
    }

    /// The user dropped the changes. The editor shows the profile as read
    /// last and closes if another client deleted it.
    pub fn discard(&mut self) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        match self.profiles.find(editor.id()) {
            Some(saved) if saved != editor.saved() => editor.saved_as(saved.clone()),
            Some(_) => editor.discard(),
            None => self.sync_editor(),
        }
    }

    /// The answer to [`Effect::SaveProfile`].
    pub fn profile_saved(&mut self, result: Result<ProfileData, String>) {
        self.saving = false;
        let then = self.after_save.take();
        match result {
            Ok(data) => {
                if let Some(editor) = &mut self.editor
                    && let Some(saved) = data.document.find_profile(editor.id())
                {
                    editor.saved_as(saved.clone());
                }
                self.take_data(data);
                // A profile deleted elsewhere is back in the tree.
                if self.profiles.selection().is_empty()
                    && let Some(editor) = &self.editor
                {
                    self.profiles.select_only(&[editor.id()]);
                }
                // What runs next may replace the message with its own.
                self.status = Some(Status::new(
                    StatusKind::Success,
                    tr!("main-window.profile-saved"),
                ));
                if let Some(then) = then {
                    self.run(then);
                }
            }
            Err(error) => self.service_failed(tr!("main-window.the-profile-was-not-saved", error)),
        }
    }

    /// The user pressed "Read current settings" of the tab.
    pub fn read_current(&mut self) {
        if let Some(editor) = &self.editor
            && !self.capturing
            && !self.is_read_only()
        {
            self.capturing = true;
            self.capture_tab = editor
                .tab_id(editor.selected_tab())
                .map(|subprofile| (editor.id(), subprofile));
            self.effects
                .push(Effect::ReadCurrent(editor.adapter().cloned()));
        }
    }

    /// The user chose tab `index` of the editor.
    pub fn select_tab(&mut self, index: usize) {
        if let Some(editor) = &mut self.editor {
            editor.select_tab(index);
        }
    }

    /// The user added a subprofile with "+".
    pub fn add_subprofile(&mut self) {
        if let Some(editor) = self.editor_mut() {
            editor.add_subprofile();
            self.effects.push(Effect::FocusSubprofileName);
        }
    }

    /// The user chose "One per adapter": a subprofile for every LAN and
    /// WLAN adapter that is not hidden and has none yet.
    pub fn add_subprofiles_per_adapter(&mut self) {
        if self.is_read_only() {
            return;
        }
        let Some(editor) = &mut self.editor else {
            return;
        };
        if !self.adapters.is_loaded() {
            self.fail(tr!("main-window.the-network-adapters-have-not").to_owned());
            return;
        }
        let outcome = editor.add_per_adapter(self.adapters.adapters(), self.adapters.hidden());
        self.status = Some(match outcome {
            PerAdapterOutcome::Added(1) => {
                Status::new(StatusKind::Success, tr!("main-window.1-subprofile-added"))
            }
            PerAdapterOutcome::Added(count) => Status::new(
                StatusKind::Success,
                tr!("main-window.subprofiles-added", count),
            ),
            PerAdapterOutcome::NoAdapters => Status::new(
                StatusKind::Warning,
                tr!("main-window.no-lan-or-wlan-adapter"),
            ),
            PerAdapterOutcome::AllPresent => Status::new(
                StatusKind::Success,
                tr!("main-window.every-lan-and-wlan-adapter"),
            ),
        });
    }

    /// The user chose "Rename" at tab `index`.
    pub fn rename_subprofile(&mut self, index: usize) {
        if let Some(editor) = self.editor_mut()
            && index < editor.tab_count()
        {
            editor.select_tab(index);
            self.effects.push(Effect::FocusSubprofileName);
        }
    }

    /// The user removed tab `index`. "Discard" brings it back.
    pub fn remove_subprofile(&mut self, index: usize) {
        if let Some(editor) = self.editor_mut() {
            editor.remove_subprofile(index);
        }
    }

    /// The user dragged tab `from` onto tab `to`, or moved it with the menu.
    pub fn move_subprofile(&mut self, from: usize, to: usize) {
        if let Some(editor) = self.editor_mut() {
            editor.move_subprofile(from, to);
        }
    }

    /// Whether the current settings are being read.
    pub fn is_capturing(&self) -> bool {
        self.capturing
    }

    /// The answer to [`Effect::ReadCurrent`]: one capture per setting kind
    /// of the cards. What was read goes into the cards; what failed or has
    /// gaps is named in the status line.
    pub fn current_read(&mut self, captures: Vec<SettingCapture>) {
        self.capturing = false;
        let target = self.capture_tab.take();
        let mut read = Vec::new();
        let mut problems: Vec<String> = Vec::new();
        for capture in captures {
            let message = capture.message.unwrap_or_default();
            let problem = match (capture.status, capture.kind) {
                (status, Some(kind)) => {
                    // The values belong to the tab the reading was started
                    // for; if its profile is no longer shown, they are
                    // dropped.
                    if let (Some(editor), Some((id, subprofile))) = (&mut self.editor, &target)
                        && editor.id() == *id
                    {
                        editor.take_captured(*subprofile, &kind);
                    }
                    read.push(message.clone());
                    (status == CaptureStatus::Warning).then_some(message)
                }
                _ => Some(message),
            };
            if let Some(problem) = problem
                && !problems.contains(&problem)
            {
                problems.push(problem);
            }
        }
        self.status = Some(if read.is_empty() {
            Status::new(
                StatusKind::Error,
                tr!(
                    "main-window.the-current-settings-cannot-be-read",
                    problems = problems.join("; ")
                ),
            )
        } else if problems.is_empty() {
            Status::new(
                StatusKind::Success,
                tr!("main-window.current-settings-read", read = read[0]),
            )
        } else {
            Status::new(
                StatusKind::Warning,
                tr!("main-window.read-with-gaps", problems = problems.join("; ")),
            )
        });
    }

    // --- activation ---------------------------------------------------

    /// The user pressed "Activate". With unsaved changes the window asks.
    pub fn request_activate(&mut self) {
        let Some(editor) = self
            .editor
            .as_ref()
            .filter(|_| self.activation.is_none() && self.password.is_none())
        else {
            return;
        };
        if editor.is_dirty() {
            let profile = editor.saved().name.clone();
            self.question = Some((Question::Activate { profile }, Some(Pending::Activate)));
        } else {
            self.run(Pending::Activate);
        }
    }

    /// The activation dialog, while it is open.
    pub fn activation(&self) -> Option<&ActivationDialog> {
        self.activation.as_ref()
    }

    /// The user chose a profile in the tray menu: it is activated as the
    /// service has it saved. Unsaved changes in the editor stay without a
    /// question. Returns whether the activation starts; it does not while a
    /// dialog waits or if the administrator password is asked first.
    pub fn activate_profile(&mut self, id: ItemId) -> bool {
        if self.activation.is_some() || !self.service_connected() || self.waits_for_answer() {
            return false;
        }
        let Some(name) = self.profiles.find(id).map(|profile| profile.name.clone()) else {
            return false;
        };
        if self.asks_password(Protection::Activate, AfterUnlock::Activate(id)) {
            return false;
        }
        self.start_activation(id, name);
        true
    }

    /// The automation chose a profile: it is activated as the service has
    /// it saved, like from the tray menu. A dialog that still shows the
    /// result of an earlier activation closes for it. Returns why the
    /// activation cannot start now.
    pub fn activate_automatically(&mut self, id: ItemId) -> Result<(), &'static str> {
        if !self.service_connected() {
            return Err(tr!("main-window.the-service-is-not-available"));
        }
        if self.waits_for_answer() {
            return Err(tr!("main-window.a-question-in-the-main"));
        }
        if self.is_locked_for(Protection::Activate) {
            return Err(tr!("main-window.activating-profiles-is-protected-by"));
        }
        if self
            .activation
            .as_ref()
            .is_some_and(ActivationDialog::is_running)
        {
            return Err(tr!("main-window.another-activation-is-running"));
        }
        let Some(name) = self.profiles.find(id).map(|profile| profile.name.clone()) else {
            return Err(tr!("main-window.the-profile-does-not-exist"));
        };
        self.close_activation();
        self.start_activation(id, name);
        self.automatic = true;
        Ok(())
    }

    fn start_activation(&mut self, id: ItemId, name: String) {
        self.activation_runs += 1;
        self.automatic = false;
        self.activation = Some(ActivationDialog::new(
            id,
            name,
            self.activation_runs,
            self.close_on_success,
            self.log.utc_offset_minutes(),
        ));
        self.effects.push(Effect::Activate(id));
    }

    /// An event of the running activation.
    pub fn activation_event(&mut self, event: &Event) {
        if let Some(activation) = &mut self.activation {
            activation.handle(event);
        }
    }

    /// The end of [`Effect::Activate`]. The dialog shows the result and
    /// reads the log of a failed activation; the log area is read again.
    pub fn activation_finished(&mut self, result: Result<ActivationReport, String>) {
        let Some(activation) = &mut self.activation else {
            return;
        };
        let failed_call = result.is_err();
        let finished = activation.finish(result);
        if let Some(id) = finished.load_details {
            self.effects.push(Effect::LoadActivationLog(id));
        }
        if let Some(run) = finished.auto_close {
            self.effects.push(Effect::CloseActivationLater(run));
        }
        if failed_call {
            // The service may be gone; the hint above the content shows it.
            self.effects.push(Effect::CheckService);
        } else {
            // The numbers of the activations changed.
            self.reload_profiles();
        }
        self.effects.push(Effect::LoadLog);
    }

    /// The answer to [`Effect::LoadActivationLog`].
    pub fn activation_log_loaded(
        &mut self,
        activation_id: &str,
        result: Result<Vec<LogEntry>, String>,
    ) {
        if let Some(activation) = &mut self.activation {
            activation.details_loaded(activation_id, result);
        }
    }

    /// The user pressed "Cancel" in the activation dialog.
    pub fn cancel_activation(&mut self) {
        if let Some(activation) = &mut self.activation
            && activation.request_cancel()
        {
            self.effects.push(Effect::CancelActivation);
        }
    }

    /// The user pressed "Retry": the profile is activated again as the
    /// service has it saved.
    pub fn retry_activation(&mut self) {
        if !self.service_connected() || self.password.is_some() {
            return;
        }
        if let Some(activation) = &mut self.activation
            && activation.retry(self.activation_runs + 1)
        {
            self.activation_runs += 1;
            self.automatic = false;
            self.effects.push(Effect::Activate(activation.profile_id()));
        }
    }

    /// Unfolds or folds the log in the activation dialog.
    pub fn toggle_activation_details(&mut self) {
        if let Some(activation) = &mut self.activation {
            activation.toggle_details();
        }
    }

    /// Whether the activation dialog closes by itself after success.
    pub fn close_on_success(&self) -> bool {
        self.close_on_success
    }

    /// The user changed whether the activation dialog closes by itself.
    pub fn set_close_on_success(&mut self, close: bool) {
        if close == self.close_on_success {
            return;
        }
        self.close_on_success = close;
        if let Some(activation) = &mut self.activation {
            activation.set_close_on_success(close);
        }
        self.effects.push(Effect::SaveCloseOnSuccess(close));
    }

    /// [`Effect::CloseActivationLater`] is due: the dialog closes if the
    /// run still succeeded and the option is still set.
    pub fn activation_auto_close(&mut self, run: u64) {
        if self
            .activation
            .as_ref()
            .is_some_and(|activation| activation.auto_close_due(run))
        {
            self.close_activation();
        }
    }

    /// The user closed the activation dialog; possible once the activation
    /// ended. The status line keeps the result.
    pub fn close_activation(&mut self) {
        if self
            .activation
            .as_ref()
            .is_none_or(ActivationDialog::is_running)
        {
            return;
        }
        let Some(activation) = self.activation.take() else {
            return;
        };
        self.status = Some(match (activation.report(), activation.error()) {
            (Some(report), _) => {
                let kind = match report.status {
                    StepStatus::Succeeded | StepStatus::Skipped => StatusKind::Success,
                    StepStatus::Warning => StatusKind::Warning,
                    StepStatus::Failed | StepStatus::Canceled => StatusKind::Error,
                };
                Status::new(kind, report_text(report))
            }
            (None, error) => Status::new(
                StatusKind::Error,
                tr!(
                    "main-window.activation-failed",
                    error = error.unwrap_or_default()
                ),
            ),
        });
    }

    // --- questions ----------------------------------------------------

    /// The question the window shows.
    pub fn question(&self) -> Option<&Question> {
        self.question.as_ref().map(|(question, _)| question)
    }

    /// The user answered the question.
    pub fn answer(&mut self, answer: Answer) {
        let Some((question, pending)) = self.question.take() else {
            return;
        };
        match (question, answer) {
            (_, Answer::Cancel) => {}
            (Question::Delete { items, title, .. }, Answer::Delete) => {
                let done = match title {
                    "Delete profile" => tr!("main-window.profile-deleted"),
                    "Delete group" => tr!("main-window.group-deleted"),
                    _ => tr!("main-window.deleted"),
                };
                let then = self
                    .deletes_edited_profile(&items)
                    .then_some(Pending::CloseEditor);
                self.change(
                    TreeChange::DeleteItems(items),
                    then,
                    Status::new(StatusKind::Success, done),
                );
            }
            (Question::Leave { .. }, Answer::Save)
            | (Question::Activate { .. }, Answer::SaveAndActivate) => self.save_then(pending),
            (Question::Leave { .. }, Answer::Discard) => {
                self.discard();
                if let Some(pending) = pending {
                    self.run(pending);
                }
            }
            (Question::Activate { .. }, Answer::ActivateSaved) => self.run(Pending::Activate),
            (Question::RemovePassword, Answer::Remove) => {
                self.request_administration(AdministrationRequest::RemovePassword);
            }
            _ => {}
        }
    }

    /// Goes on with what the user wants, after asking about unsaved changes
    /// if that leaves the editor.
    fn go(&mut self, pending: Pending) {
        // The activation dialog, the dialog of an import and the one for the
        // password are modal.
        if self.activation.is_some() || self.import.is_some() || self.password.is_some() {
            return;
        }
        let leaves = match &pending {
            Pending::Area(area) => self.area == Area::Profiles && *area != Area::Profiles,
            // The editor stays if its profile stays the only one selected.
            Pending::Select(id, mode) => {
                self.profiles.selection_after(*id, *mode).as_slice()
                    != self.editor.as_ref().map(ProfileEditor::id).as_slice()
            }
            Pending::RenameGroup(_)
            | Pending::NewProfile
            | Pending::NewGroup
            | Pending::NewFromCurrent
            | Pending::Copy(_)
            | Pending::Paste(..)
            | Pending::Import
            | Pending::InstallUpdate
            | Pending::Quit => true,
            Pending::SelectNew(_)
            | Pending::SelectAdded(_)
            | Pending::CloseEditor
            | Pending::Activate => false,
        };
        if leaves && let Some(editor) = self.editor.as_ref().filter(|e| e.is_dirty()) {
            let profile = editor.saved().name.clone();
            self.question = Some((Question::Leave { profile }, Some(pending)));
            return;
        }
        self.run(pending);
    }

    fn run(&mut self, pending: Pending) {
        match pending {
            Pending::Area(area) => self.area = area,
            Pending::Select(id, mode) => {
                self.profiles.select(id, mode);
                self.sync_editor();
            }
            Pending::SelectNew(id) => {
                self.profiles.select_only(&[id]);
                self.sync_editor();
                self.effects.push(Effect::FocusName);
            }
            Pending::SelectAdded(ids) => {
                self.profiles.select_only(&ids);
                self.sync_editor();
            }
            Pending::CloseEditor => self.sync_editor(),
            Pending::RenameGroup(id) => {
                if self.profiles.find_group(id).is_some() {
                    self.profiles.select_only(&[id]);
                    self.sync_editor();
                    self.renaming_group = Some(id);
                    self.effects.push(Effect::FocusGroupName);
                }
            }
            Pending::NewFromCurrent => {
                if !self.capturing {
                    self.capturing = true;
                    let group = self.profiles.target_group();
                    self.capture_group = group;
                    let name = self.profiles.unique_name(current_profile_name(), group);
                    self.effects.push(Effect::CaptureProfile(name));
                }
            }
            Pending::NewProfile => {
                let group = self.profiles.target_group();
                let profile = Profile::new(self.profiles.unique_name(new_profile_name(), group));
                self.save_new(
                    profile,
                    group,
                    Status::new(StatusKind::Success, tr!("main-window.profile-added")),
                );
            }
            Pending::NewGroup => {
                let parent = self.profiles.target_group();
                let id = ItemId::random();
                let name = self.profiles.unique_group_name(new_group_name(), parent);
                self.change(
                    TreeChange::SaveGroup { id, name, parent },
                    Some(Pending::RenameGroup(id)),
                    Status::new(StatusKind::Success, tr!("main-window.group-added")),
                );
            }
            Pending::Copy(id) => {
                let Some(original) = self.profiles.find(id) else {
                    return;
                };
                let group = self
                    .profiles
                    .parent_of(id)
                    .flatten()
                    .filter(|group| !self.profiles.is_central(*group));
                let mut copy = original.clone();
                renew_ids(&mut copy);
                copy.name = self
                    .profiles
                    .unique_name(&tr!("main-window.copy", name = original.name), group);
                self.save_new(
                    copy,
                    group,
                    Status::new(StatusKind::Success, tr!("main-window.profile-copied")),
                );
            }
            Pending::Paste(profiles, group) => {
                let ids: Vec<ItemId> = profiles.iter().map(|profile| profile.id).collect();
                let done = match ids.len() {
                    1 => tr!("main-window.profile-pasted").to_owned(),
                    count => tr!("main-window.profiles-pasted", count),
                };
                self.change(
                    TreeChange::AddProfiles { profiles, group },
                    Some(Pending::SelectAdded(ids)),
                    Status::new(StatusKind::Success, done),
                );
            }
            Pending::Import => self.effects.push(Effect::ChooseImportFile),
            Pending::Activate => {
                if let Some(editor) = &self.editor
                    && self.activation.is_none()
                {
                    let (id, name) = (editor.id(), editor.saved().name.clone());
                    if !self.asks_password(Protection::Activate, AfterUnlock::Activate(id)) {
                        self.start_activation(id, name);
                    }
                }
            }
            Pending::InstallUpdate => {
                if let Some(version) = self.updates.start_install() {
                    self.effects.push(Effect::InstallUpdate(version));
                }
            }
            Pending::Quit => {
                // The next start asks for the password again.
                if self.administration.is_unlocked() && self.service_connected() {
                    self.quit_after_lock = true;
                    self.effects
                        .push(Effect::Administration(AdministrationRequest::Lock));
                } else {
                    self.quit();
                }
            }
        }
    }

    /// Adds a profile that is not in the editor to a group and selects it
    /// once saved.
    fn save_new(&mut self, profile: Profile, group: Option<ItemId>, done: Status) {
        let id = profile.id;
        self.change(
            TreeChange::AddProfiles {
                profiles: vec![profile],
                group,
            },
            Some(Pending::SelectNew(id)),
            done,
        );
    }

    // --- administration mode ------------------------------------------

    /// The administration mode as the service told it.
    pub fn administration(&self) -> &AdministrationMode {
        &self.administration
    }

    /// The dialog that asks for the administrator password.
    pub fn password_dialog(&self) -> Option<&PasswordDialog> {
        self.password.as_ref()
    }

    /// Whether the window shows a question or asks for the password, so that
    /// nothing else starts.
    pub fn waits_for_answer(&self) -> bool {
        self.question.is_some() || self.password.is_some()
    }

    /// Whether the action needs the password now. Without the service nobody
    /// can check a password; what the app alone holds back is free then.
    pub fn is_locked_for(&self, protection: Protection) -> bool {
        self.service_connected()
            && self.administration.is_locked()
            && self.administration.protects(protection)
    }

    /// Note above the editor about what the user cannot change without the
    /// password.
    pub fn profile_note(&self) -> Option<String> {
        let editor = self.editor.as_ref()?;
        self.administration.profile_note(editor.id())
    }

    /// Asks for the password if the action needs it. Returns whether it
    /// does; `then` goes on once the mode is unlocked.
    fn asks_password(&mut self, protection: Protection, then: AfterUnlock) -> bool {
        let locked = self.is_locked_for(protection);
        if locked {
            let reason = sentence(&Refusal::Protected(protection).to_string());
            self.ask_password(reason, then);
        }
        locked
    }

    fn ask_password(&mut self, reason: String, then: AfterUnlock) {
        self.password = Some(PasswordDialog::new(PasswordPurpose::Unlock {
            reason,
            then,
        }));
    }

    /// "Unlock" in the settings or the tray entry of a protected setting.
    pub fn request_unlock(&mut self) {
        if self.service_connected() && self.administration.is_locked() && !self.waits_for_answer() {
            self.ask_password(
                tr!("main-window.unlocks-the-administration-mode-until").to_owned(),
                AfterUnlock::Nothing,
            );
        }
    }

    /// "Set password" or "Change password" in the settings.
    pub fn request_new_password(&mut self) {
        if self.service_connected() && !self.administration.is_locked() && !self.waits_for_answer()
        {
            self.password = Some(PasswordDialog::new(PasswordPurpose::New {
                change: self.administration.is_unlocked(),
            }));
        }
    }

    /// "Remove password" in the settings: asks first.
    pub fn request_remove_password(&mut self) {
        if self.administration.can_change() && !self.waits_for_answer() {
            self.question = Some((Question::RemovePassword, None));
        }
    }

    /// "Lock" in the settings or the status line.
    pub fn lock_administration(&mut self) {
        if self.administration.is_unlocked() {
            self.request_administration(AdministrationRequest::Lock);
        }
    }

    /// The user switched the protection of an action.
    pub fn set_protected(&mut self, protection: Protection, on: bool) {
        self.change_rules(|rules| {
            if on {
                rules.protected.insert(protection);
            } else {
                rules.protected.remove(&protection);
            }
        });
    }

    /// The user switched the restriction of a category.
    pub fn set_restricted(&mut self, category: Category, on: bool) {
        self.change_rules(|rules| {
            if on {
                rules.restricted_categories.insert(category);
            } else {
                rules.restricted_categories.remove(&category);
            }
        });
    }

    /// "Lock profile" or "Unlock profile" in the context menu.
    /// A central profile cannot be changed anyway.
    pub fn set_profile_locked(&mut self, id: ItemId, locked: bool) {
        if locked && self.profiles.is_central(id) {
            return;
        }
        self.change_rules(|rules| {
            if locked {
                rules.locked_profiles.insert(id);
            } else {
                rules.locked_profiles.remove(&id);
            }
        });
    }

    fn change_rules(&mut self, change: impl FnOnce(&mut Rules)) {
        if !self.administration.can_change() {
            return;
        }
        if let Some(mut rules) = self.administration.rules().cloned() {
            change(&mut rules);
            self.request_administration(AdministrationRequest::SaveRules(rules));
        }
    }

    fn request_administration(&mut self, request: AdministrationRequest) {
        if !self.administration.is_running() {
            self.administration.set_running(true);
            self.administration.set_error(None);
            self.effects.push(Effect::Administration(request));
        }
    }

    /// The user confirmed the password dialog with what was typed; the
    /// second text counts only for a new password.
    pub fn submit_password(&mut self, password: &str, repeated: &str) {
        let Some(dialog) = self.password.as_mut().filter(|dialog| !dialog.checking) else {
            return;
        };
        match dialog.request(password, repeated) {
            Ok(request) => {
                dialog.checking = true;
                dialog.error = None;
                self.effects.push(Effect::Administration(request));
            }
            Err(problem) => dialog.error = Some(problem),
        }
    }

    /// The user left the password dialog. What the service had refused
    /// counts as failed.
    pub fn cancel_password(&mut self) {
        if self.password.as_ref().is_none_or(|dialog| dialog.checking) {
            return;
        }
        let Some(PasswordDialog {
            purpose:
                PasswordPurpose::Unlock {
                    then: AfterUnlock::Retry { effect, refusal },
                    ..
                },
            ..
        }) = self.password.take()
        else {
            return;
        };
        match *effect {
            Effect::SaveProfile(_) => self.profile_saved(Err(refusal)),
            Effect::ChangeTree(_) => self.tree_changed(Err(refusal)),
            Effect::Administration(_) => self.administration_changed(Err(refusal)),
            Effect::InstallUpdate(_) => self.update_started(Err(refusal)),
            _ => {}
        }
    }

    /// The service refused to carry out `effect` without the password: the
    /// window asks for it and tries again. An activation of the automation
    /// fails instead, because nobody may be there.
    pub fn password_needed(&mut self, effect: Effect, refusal: String) {
        self.administration.set_locked();
        self.reload_profiles();
        if matches!(effect, Effect::InstallUpdate(_)) {
            self.updates.pause_install();
        }
        let reason = sentence(refusal.strip_suffix(unlock_hint()).unwrap_or(&refusal));
        match effect {
            Effect::Activate(_) if self.automatic => self.activation_finished(Err(refusal)),
            Effect::Activate(id) => {
                self.activation = None;
                self.ask_password(reason, AfterUnlock::Activate(id));
            }
            effect => self.ask_password(
                reason,
                AfterUnlock::Retry {
                    effect: Box::new(effect),
                    refusal,
                },
            ),
        }
    }

    /// The state of the administration mode read with the profiles.
    pub fn administration_loaded(&mut self, result: Result<AdministrationInfo, String>) {
        match result {
            Ok(info) => self.administration.set_info(info),
            Err(error) => self.administration.set_error(Some(tr!(
                "main-window.the-administration-mode-cannot-be",
                error
            ))),
        }
    }

    /// The answer to [`Effect::Administration`].
    pub fn administration_changed(&mut self, result: Result<AdministrationInfo, String>) {
        self.administration.set_running(false);
        if std::mem::take(&mut self.quit_after_lock) {
            // Without an answer the mode locks by itself after a while.
            self.quit();
            return;
        }
        let checking = self.password.as_ref().is_some_and(|dialog| dialog.checking);
        match result {
            Ok(info) => {
                self.administration.set_info(info);
                if checking && let Some(dialog) = self.password.take() {
                    self.after_password(dialog.purpose);
                }
            }
            Err(error) => match self.password.as_mut().filter(|_| checking) {
                Some(dialog) => {
                    dialog.checking = false;
                    dialog.error = Some(sentence(&error));
                }
                None => self
                    .administration
                    .set_error(Some(tr!("main-window.the-change-was-not-saved", error))),
            },
        }
    }

    fn after_password(&mut self, purpose: PasswordPurpose) {
        let PasswordPurpose::Unlock { then, .. } = purpose else {
            return;
        };
        match then {
            AfterUnlock::Nothing => {}
            AfterUnlock::Retry { effect, .. } => {
                if matches!(*effect, Effect::Administration(_)) {
                    self.administration.set_running(true);
                }
                if matches!(*effect, Effect::InstallUpdate(_)) {
                    self.updates.resume_install();
                }
                self.effects.push(*effect);
            }
            AfterUnlock::Activate(id) => {
                self.activate_profile(id);
            }
            AfterUnlock::Quit => self.go(Pending::Quit),
        }
    }

    // --- log and status line ------------------------------------------

    /// The log area.
    pub fn log(&self) -> &LogView {
        &self.log
    }

    /// Opens or closes the log area.
    pub fn toggle_log(&mut self) {
        self.log.toggle();
        if self.log.is_open() && self.service_connected() {
            self.effects.push(Effect::LoadLog);
        }
    }

    /// Reads the log again.
    pub fn reload_log(&mut self) {
        if self.service_connected() {
            self.effects.push(Effect::LoadLog);
        }
    }

    /// The answer to [`Effect::LoadLog`].
    pub fn log_loaded(&mut self, result: Result<Vec<LogEntry>, String>) {
        self.log.set_entries(result);
    }

    /// The current status message.
    pub fn status(&self) -> Option<&Status> {
        self.status.as_ref()
    }

    fn fail(&mut self, text: String) {
        self.status = Some(Status::new(StatusKind::Error, text));
    }

    /// A request to the service failed. The service is checked again, so
    /// that the hint above the content shows if it is gone. Changes in the
    /// editor stay.
    fn service_failed(&mut self, text: String) {
        self.fail(text);
        self.effects.push(Effect::CheckService);
    }

    // --- updates ------------------------------------------------------

    /// What the window knows about new versions of netmorph.
    pub fn updates(&self) -> &UpdateInfo {
        &self.updates
    }

    /// Starts with what is known about new versions from an earlier run.
    pub fn with_updates(mut self, updates: UpdateInfo) -> Self {
        self.updates = updates;
        self
    }

    /// What the service knows about new versions. A notification tells once
    /// about each.
    pub fn updates_loaded(&mut self, result: Result<Updates, String>) {
        if let Some((notice, version)) = self.updates.loaded(result) {
            self.effects.push(Effect::Notify(notice));
            self.effects.push(Effect::SaveNotifiedUpdate(version));
        }
    }

    /// "Check now" in the settings.
    pub fn check_for_updates(&mut self) {
        if self.updates.start_check() {
            self.effects.push(Effect::CheckForUpdates);
        }
    }

    /// The answer to [`Effect::CheckForUpdates`].
    pub fn updates_checked(&mut self, result: Result<Updates, String>) {
        if let Some(version) = self.updates.checked(result) {
            self.effects.push(Effect::SaveNotifiedUpdate(version));
        }
    }

    /// The switch for the daily check.
    pub fn set_update_check(&mut self, on: bool) {
        if self.updates.check_switch_mut().switch(on) {
            self.effects.push(Effect::SaveUpdateCheck(on));
        }
    }

    /// The answer to [`Effect::SaveUpdateCheck`].
    pub fn update_check_saved(&mut self, result: Result<Updates, String>) {
        self.updates.check_saved(result);
    }

    /// Closes the hint about the new version.
    pub fn dismiss_update(&mut self) {
        self.updates.dismiss();
    }

    /// "Install" in the hint or the settings. With unsaved changes the
    /// window asks first, because the program ends for the installation.
    pub fn request_update(&mut self) {
        if self.updates.can_install() && !self.waits_for_answer() {
            self.go(Pending::InstallUpdate);
        }
    }

    /// The answer to [`Effect::InstallUpdate`]: Setup runs and the program
    /// ends to make way for it; the service starts the new one.
    pub fn update_started(&mut self, result: Result<Updates, String>) {
        match result {
            Ok(_) => self.quit(),
            Err(error) => {
                self.fail(error.clone());
                self.updates.install_failed(error);
            }
        }
    }

    // --- closing ------------------------------------------------------

    /// The user chose "Exit" in the tray menu. With unsaved changes the
    /// window asks first, "Cancel" keeps the program running. During an
    /// activation nothing happens: user steps need the program until the
    /// end. [`Effect::Quit`] ends the program.
    pub fn request_quit(&mut self) {
        if self
            .activation
            .as_ref()
            .is_some_and(ActivationDialog::is_running)
        {
            return;
        }
        // An ended activation dialog does not keep the program open.
        self.activation = None;
        if self.password.is_none() && !self.asks_password(Protection::Exit, AfterUnlock::Quit) {
            self.go(Pending::Quit);
        }
    }

    fn quit(&mut self) {
        self.quitting = true;
        self.effects.push(Effect::Quit);
    }

    /// Marks the application as quitting, so that closing the window closes it.
    pub fn begin_quit(&mut self) {
        self.quitting = true;
    }

    /// What to do when the user closes the main window.
    pub fn close_action(&self) -> CloseAction {
        if self.quitting {
            CloseAction::Close
        } else {
            CloseAction::Hide
        }
    }
}

/// The drop target for "Move to" a group or the top level.
fn target_of(group: Option<ItemId>) -> DropTarget {
    group.map_or(DropTarget::TopLevel, DropTarget::Into)
}

/// Gives a copied profile and its subprofiles new IDs.
fn renew_ids(profile: &mut Profile) {
    profile.id = ItemId::random();
    for subprofile in &mut profile.subprofiles {
        subprofile.id = ItemId::random();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use netmorph_core::ipv4::Mode;
    use netmorph_core::profile::{ProfileDocument, ProfileGroup, Subprofile};
    use netmorph_core::setting::SettingKind;
    use netmorph_protocol::ServiceUnavailable;
    use netmorph_protocol::message::{AdministrationState, Password, StepReport, StoreState};

    fn connected() -> MainWindowState {
        let mut state = MainWindowState::default();
        state.set_service(ServiceStatus::Available {
            store: StoreState::Loaded { profiles: 2 },
        });
        assert_eq!(
            state.take_effects(),
            [Effect::LoadProfiles, Effect::LoadLog]
        );
        state
    }

    fn document() -> ProfileDocument {
        ProfileDocument {
            groups: Vec::new(),
            profiles: vec![Profile::new("DHCP"), Profile::new("Office")],
        }
    }

    /// Connected, with two profiles and the first one selected.
    fn editing() -> (MainWindowState, ItemId, ItemId) {
        let mut state = connected();
        let document = document();
        let (first, second) = (document.profiles[0].id, document.profiles[1].id);
        state.profiles_loaded(Ok(document.into()));
        state.request_select(first);
        (state, first, second)
    }

    /// Makes the editor dirty with a valid change.
    fn change(state: &mut MainWindowState) {
        state.editor_mut().unwrap().ipv4_mut().set_apply(true);
        assert!(state.is_dirty());
    }

    /// Answers a save or an added profile with the profile the state asked
    /// to save.
    fn complete_save(state: &mut MainWindowState) -> Profile {
        let effects = state.take_effects();
        let mut document = state.profiles.document().cloned().unwrap_or_default();
        for effect in effects {
            match effect {
                Effect::SaveProfile(profile) => {
                    document.put_profile(profile.clone());
                    state.profile_saved(Ok(document.into()));
                    return profile;
                }
                Effect::ChangeTree(TreeChange::AddProfiles { profiles, group }) => {
                    let profile = profiles[0].clone();
                    document.add_profiles(group, profiles).unwrap();
                    state.tree_changed(Ok(document.into()));
                    return profile;
                }
                _ => {}
            }
        }
        panic!("no save");
    }

    /// Answers the change of the tree the state asked for, as the service
    /// would carry it out.
    fn complete_change(state: &mut MainWindowState) -> TreeChange {
        let change = state
            .take_effects()
            .into_iter()
            .find_map(|effect| match effect {
                Effect::ChangeTree(change) => Some(change),
                _ => None,
            })
            .expect("a change");
        let mut document = state.profiles.document().cloned().unwrap_or_default();
        match change.clone() {
            TreeChange::SaveGroup { id, name, parent } => {
                if document.find_group(id).is_some() {
                    document.rename_group(id, &name).unwrap();
                } else {
                    let mut group = ProfileGroup::new(name);
                    group.id = id;
                    document.add_group(parent, group).unwrap();
                }
            }
            TreeChange::AddProfiles { profiles, group } => {
                document.add_profiles(group, profiles).unwrap();
            }
            TreeChange::MoveItems { ids, group, before } => {
                document.move_items(&ids, group, before).unwrap();
            }
            TreeChange::DeleteItems(ids) => {
                document.remove_items(&ids).unwrap();
            }
            TreeChange::Import {
                content,
                group,
                decisions,
            } => {
                exchange::merge(&mut document, group, content, &decisions).unwrap();
            }
        }
        state.tree_changed(Ok(document.into()));
        change
    }

    #[test]
    fn profiles_are_loaded_once_the_service_answers() {
        let mut state = MainWindowState::default();
        assert_eq!(state.service_text(), "Connecting to the service…");
        let mut state2 = connected();
        assert_eq!(state2.service_text(), "Service connected");
        // A second answer does not load again while loading.
        state2.set_service(ServiceStatus::Available {
            store: StoreState::Loaded { profiles: 2 },
        });
        assert!(state2.take_effects().is_empty());
        state2.profiles_loaded(Ok(document().into()));
        assert_eq!(state2.profiles().rows().len(), 2);
        assert!(state.take_effects().is_empty());
    }

    #[test]
    fn selecting_opens_a_clean_editor() {
        let (state, first, _) = editing();
        assert_eq!(state.profiles().selected_profile(), Some(first));
        assert_eq!(state.editor().unwrap().name(), "DHCP");
        assert!(!state.is_dirty());
        assert!(!state.can_save());
        assert!(state.can_activate());
    }

    #[test]
    fn leaving_with_changes_asks_and_cancel_stays() {
        let (mut state, first, second) = editing();
        change(&mut state);
        state.request_select(second);
        assert!(matches!(state.question(), Some(Question::Leave { .. })));
        assert_eq!(state.profiles().selected_profile(), Some(first));
        state.answer(Answer::Cancel);
        assert_eq!(state.question(), None);
        assert_eq!(state.profiles().selected_profile(), Some(first));
        assert!(state.is_dirty());
    }

    #[test]
    fn discard_goes_on_without_saving() {
        let (mut state, _, second) = editing();
        change(&mut state);
        state.request_select(second);
        state.answer(Answer::Discard);
        assert_eq!(state.profiles().selected_profile(), Some(second));
        assert!(!state.is_dirty());
        assert!(state.take_effects().is_empty());
    }

    #[test]
    fn save_goes_on_once_saved() {
        let (mut state, first, second) = editing();
        change(&mut state);
        state.request_area(Area::Adapters);
        state.answer(Answer::Save);
        assert!(state.is_saving());
        assert_eq!(state.area(), Area::Profiles);
        let saved = complete_save(&mut state);
        assert_eq!(saved.id, first);
        assert_eq!(state.area(), Area::Adapters);
        assert!(!state.is_dirty());
        assert_eq!(state.status().unwrap().text, "Profile saved");
        // Back to the profiles without asking, and selecting works.
        state.request_area(Area::Profiles);
        state.request_select(second);
        assert_eq!(state.question(), None);
    }

    #[test]
    fn failed_save_stays_and_reports() {
        let (mut state, first, second) = editing();
        change(&mut state);
        state.request_select(second);
        state.answer(Answer::Save);
        state.take_effects();
        state.profile_saved(Err("access denied".to_owned()));
        assert_eq!(state.take_effects(), [Effect::CheckService]);
        assert_eq!(state.profiles().selected_profile(), Some(first));
        assert!(state.is_dirty());
        assert_eq!(state.status().unwrap().kind, StatusKind::Error);
    }

    #[test]
    fn save_is_locked_by_problems_and_names_the_first() {
        let (mut state, _, _) = editing();
        state.editor_mut().unwrap().set_name("office");
        assert!(state.is_dirty());
        assert!(!state.can_save());
        assert!(!state.can_activate());
        assert_eq!(
            state.name_error().as_deref(),
            Some("Another profile in this group has this name")
        );
        assert_eq!(
            state.problem().as_deref(),
            Some("Name: Another profile in this group has this name")
        );
        state.save();
        assert!(state.take_effects().is_empty());
        assert_eq!(state.status().unwrap().kind, StatusKind::Error);
    }

    #[test]
    fn rename_is_saved_with_save() {
        let (mut state, first, _) = editing();
        state.request_rename(first);
        assert_eq!(state.take_effects(), [Effect::FocusName]);
        state.editor_mut().unwrap().set_name("DHCP office");
        assert!(state.can_save());
        state.save();
        let saved = complete_save(&mut state);
        assert_eq!(saved.name, "DHCP office");
        assert_eq!(state.profiles().rows()[0].name, "DHCP office");
        assert_eq!(state.status().unwrap().text, "Profile saved");
    }

    #[test]
    fn new_profile_is_saved_and_selected() {
        let (mut state, _, _) = editing();
        state.request_new();
        let profile = complete_save(&mut state);
        assert_eq!(profile.name, "New profile");
        assert_eq!(state.profiles().selected_profile(), Some(profile.id));
        assert_eq!(state.editor().unwrap().name(), "New profile");
        assert_eq!(state.take_effects(), [Effect::FocusName]);
        state.request_new();
        let Some(Effect::ChangeTree(TreeChange::AddProfiles {
            profiles,
            group: None,
        })) = state.take_effects().first().cloned()
        else {
            panic!("no save");
        };
        assert_eq!(profiles[0].name, "New profile 2");
    }

    #[test]
    fn copy_gets_new_ids_and_a_new_name() {
        let (mut state, first, _) = editing();
        change(&mut state);
        state.save();
        let original = complete_save(&mut state);
        state.request_copy(first);
        let copy = complete_save(&mut state);
        assert_ne!(copy.id, original.id);
        assert_ne!(copy.subprofiles[0].id, original.subprofiles[0].id);
        assert_eq!(copy.name, "DHCP (copy)");
        assert_eq!(
            copy.subprofiles[0].settings,
            original.subprofiles[0].settings
        );
        assert_eq!(state.profiles().selected_profile(), Some(copy.id));
    }

    #[test]
    fn delete_asks_and_closes_the_editor() {
        let (mut state, first, _) = editing();
        state.request_delete(first);
        assert_eq!(state.question().unwrap().title(), "Delete profile");
        assert_eq!(
            state.question().unwrap().text(),
            "Delete \"DHCP\"? This cannot be undone in netmorph."
        );
        state.answer(Answer::Delete);
        assert_eq!(
            complete_change(&mut state),
            TreeChange::DeleteItems(vec![first])
        );
        assert!(state.editor().is_none());
        assert_eq!(state.profiles().selected_profile(), None);
        assert_eq!(state.status().unwrap().text, "Profile deleted");
    }

    #[test]
    fn activate_without_changes_runs_at_once() {
        let (mut state, first, _) = editing();
        state.request_activate();
        assert_eq!(state.take_effects(), [Effect::Activate(first)]);
        assert!(state.activation().is_some());
        assert!(!state.can_activate());
        state.request_activate();
        assert!(state.take_effects().is_empty());
        state.activation_finished(Ok(ActivationReport {
            activation_id: "a".to_owned(),
            profile_id: first.to_string(),
            profile_name: "DHCP".to_owned(),
            status: StepStatus::Warning,
            steps: vec![StepReport {
                index: 0,
                status: StepStatus::Warning,
                message: None,
                duration_ms: 1,
            }],
        }));
        // The dialog stays open with the result and reads the log of the
        // activation; the profiles are read again for the numbers of
        // activations; other operations wait.
        assert!(!state.activation().unwrap().is_running());
        assert_eq!(
            state.take_effects(),
            [
                Effect::LoadActivationLog("a".to_owned()),
                Effect::LoadProfiles,
                Effect::LoadLog
            ]
        );
        state.request_new();
        assert!(state.take_effects().is_empty());
        state.close_activation();
        assert!(state.activation().is_none());
        assert_eq!(state.status().unwrap().kind, StatusKind::Warning);
        assert!(state.can_activate());
    }

    #[test]
    fn activation_dialog_cancels_retries_and_closes_by_itself() {
        let (mut state, first, _) = editing();
        state = state.with_close_on_success(true);
        state.request_activate();
        state.take_effects();
        state.cancel_activation();
        state.cancel_activation();
        assert_eq!(state.take_effects(), [Effect::CancelActivation]);
        // Closing is not possible while it runs.
        state.close_activation();
        assert!(state.activation().is_some());
        state.activation_finished(Err("connection closed".to_owned()));
        assert_eq!(
            state.take_effects(),
            [Effect::CheckService, Effect::LoadLog]
        );

        state.retry_activation();
        assert_eq!(state.take_effects(), [Effect::Activate(first)]);
        state.activation_finished(Ok(ActivationReport {
            activation_id: "b".to_owned(),
            profile_id: first.to_string(),
            profile_name: "DHCP".to_owned(),
            status: StepStatus::Succeeded,
            steps: Vec::new(),
        }));
        let effects = state.take_effects();
        let Some(&Effect::CloseActivationLater(run)) = effects.first() else {
            panic!("no auto close in {effects:?}");
        };
        state.set_close_on_success(false);
        assert_eq!(state.take_effects(), [Effect::SaveCloseOnSuccess(false)]);
        state.activation_auto_close(run);
        assert!(state.activation().is_some());
        state.set_close_on_success(true);
        state.take_effects();
        state.activation_auto_close(run);
        assert!(state.activation().is_none());
        assert_eq!(state.status().unwrap().text, "\"DHCP\" activated");
    }

    #[test]
    fn activate_with_changes_asks_save_or_saved_state() {
        let (mut state, first, _) = editing();
        change(&mut state);
        state.request_activate();
        assert!(matches!(state.question(), Some(Question::Activate { .. })));
        state.answer(Answer::ActivateSaved);
        assert_eq!(state.take_effects(), [Effect::Activate(first)]);
        assert!(state.is_dirty());
        state.activation_finished(Err("busy".to_owned()));
        state.close_activation();
        assert_eq!(state.status().unwrap().text, "Activation failed: busy");
        state.take_effects();

        state.request_activate();
        state.answer(Answer::SaveAndActivate);
        let saved = complete_save(&mut state);
        assert!(saved.subprofiles[0].settings[0].apply);
        assert_eq!(state.take_effects(), [Effect::Activate(first)]);
    }

    #[test]
    fn capture_fills_the_cards() {
        let (mut state, _, _) = editing();
        state.read_current();
        assert_eq!(state.take_effects(), [Effect::ReadCurrent(None)]);
        assert!(state.is_capturing());
        let setting = netmorph_core::ipv4::Ipv4Setting {
            dns_mode: Mode::Static,
            dns_servers: vec!["192.168.0.1".parse().unwrap()],
            ..Default::default()
        };
        state.current_read(vec![SettingCapture {
            status: CaptureStatus::Captured,
            kind: Some(SettingKind::Ipv4(setting)),
            message: Some("Ethernet".to_owned()),
        }]);
        assert!(!state.is_capturing());
        assert!(state.editor().unwrap().ipv4().static_dns());
        assert_eq!(state.status().unwrap().kind, StatusKind::Success);
        state.current_read(vec![SettingCapture {
            status: CaptureStatus::Failed,
            kind: None,
            message: Some("no adapter".to_owned()),
        }]);
        assert_eq!(state.status().unwrap().kind, StatusKind::Error);
    }

    #[test]
    fn current_read_takes_what_was_read_and_names_the_rest() {
        let (mut state, _, _) = editing();
        let ipv6 = netmorph_core::ipv6::Ipv6Setting {
            dns_mode: netmorph_core::ipv6::Mode::Static,
            dns_servers: vec!["fd00::53".parse().unwrap()],
            ..Default::default()
        };
        let captured = |kind: SettingKind| SettingCapture {
            status: CaptureStatus::Captured,
            kind: Some(kind),
            message: Some("Ethernet".to_owned()),
        };
        let failed = |message: &str| SettingCapture {
            status: CaptureStatus::Failed,
            kind: None,
            message: Some(message.to_owned()),
        };

        state.read_current();
        state.current_read(vec![
            captured(SettingKind::Ipv4(
                netmorph_core::ipv4::Ipv4Setting::default(),
            )),
            captured(SettingKind::Ipv6(ipv6.clone())),
        ]);
        assert!(state.editor().unwrap().ipv6().static_dns());
        let status = state.status().unwrap();
        assert_eq!(status.kind, StatusKind::Success);
        assert_eq!(status.text, "Current settings read: Ethernet");

        state.read_current();
        state.current_read(vec![
            captured(SettingKind::Ipv4(
                netmorph_core::ipv4::Ipv4Setting::default(),
            )),
            failed("Ethernet: cannot read the IPv6 configuration: unbound"),
        ]);
        let status = state.status().unwrap();
        assert_eq!(status.kind, StatusKind::Warning);
        assert_eq!(
            status.text,
            "Read with gaps: Ethernet: cannot read the IPv6 configuration: unbound"
        );
        // The IPv6 cards keep what they had.
        assert!(state.editor().unwrap().ipv6().static_dns());

        state.read_current();
        let no_adapter = "the subprofile has no network adapter";
        state.current_read(vec![failed(no_adapter), failed(no_adapter)]);
        let status = state.status().unwrap();
        assert_eq!(status.kind, StatusKind::Error);
        assert_eq!(
            status.text,
            format!("The current settings cannot be read: {no_adapter}")
        );
    }

    #[test]
    fn capture_goes_to_the_tab_it_was_started_for() {
        let mut profile = Profile::new("Two adapters");
        for name in ["LAN", "WLAN"] {
            profile.subprofiles.push(Subprofile::new(name));
        }
        let id = profile.id;
        let mut document = ProfileDocument::default();
        document.profiles.push(profile);
        let mut state = MainWindowState::default();
        state.profiles_loaded(Ok(document.into()));
        state.request_select(id);
        state.select_tab(1);
        state.read_current();
        state.select_tab(0);
        state.current_read(vec![SettingCapture {
            status: CaptureStatus::Captured,
            kind: Some(SettingKind::Ipv4(netmorph_core::ipv4::Ipv4Setting {
                dns_mode: Mode::Static,
                dns_servers: vec!["192.168.0.1".parse().unwrap()],
                ..Default::default()
            })),
            message: None,
        }]);
        let editor = state.editor().unwrap();
        assert_eq!(editor.selected_tab(), 0);
        assert!(!editor.ipv4().static_dns());
        let working = editor.working_profile().unwrap();
        assert!(working.subprofiles[0].settings.is_empty());
        assert_eq!(working.subprofiles[1].settings.len(), 1);
    }

    #[test]
    fn the_driver_is_read_when_its_panel_opens() {
        use crate::adapter_form::AdapterSetting;
        use netmorph_core::adapter::ConnectionKind;

        let (mut state, _, _) = editing();
        let open = |state: &mut MainWindowState| {
            state
                .editor_mut()
                .unwrap()
                .toggle_panel(Panel::Adapter(AdapterSetting::Bindings));
        };
        // Without an adapter there is nothing to read.
        open(&mut state);
        assert_eq!(state.take_effects(), []);
        assert_eq!(state.driver(), None);
        open(&mut state);
        let lan = AdapterReference::FirstConnected(vec![ConnectionKind::Lan]);
        state.editor_mut().unwrap().set_adapter(Some(lan.clone()));
        open(&mut state);
        assert_eq!(state.take_effects(), [Effect::ReadDriver(lan.clone())]);
        assert!(state.is_reading_driver());
        assert_eq!(state.take_effects(), [], "read once while open");
        let info = DriverInfo {
            adapter: "Ethernet".to_owned(),
            properties: Ok(Vec::new()),
            bindings: Err("access denied".to_owned()),
        };
        state.driver_read(&lan, Ok(info.clone()));
        assert_eq!(state.driver(), Some(&Ok(info)));
        assert!(!state.is_reading_driver());
        // Closing and opening again reads anew.
        open(&mut state);
        assert_eq!(state.take_effects(), []);
        open(&mut state);
        assert_eq!(state.take_effects(), [Effect::ReadDriver(lan.clone())]);
        // An answer for another adapter is dropped.
        let wlan = AdapterReference::FirstConnected(vec![ConnectionKind::Wlan]);
        state.driver_read(&wlan, Err("no".to_owned()));
        assert_eq!(state.driver(), None);
        state.editor_mut().unwrap().set_adapter(Some(wlan.clone()));
        assert_eq!(state.take_effects(), [Effect::ReadDriver(wlan)]);
    }

    #[test]
    fn capture_for_a_removed_tab_is_dropped() {
        let (mut state, _, _) = editing();
        state.add_subprofile();
        state.read_current();
        state.remove_subprofile(1);
        state.current_read(vec![SettingCapture {
            status: CaptureStatus::Captured,
            kind: Some(SettingKind::Ipv4(
                netmorph_core::ipv4::Ipv4Setting::default(),
            )),
            message: None,
        }]);
        let editor = state.editor().unwrap();
        assert_eq!(editor.tab_count(), 1);
        assert!(!editor.ipv4().apply());
    }

    #[test]
    fn subprofiles_are_added_renamed_moved_and_saved() {
        let (mut state, first, _) = editing();
        state.add_subprofile();
        assert_eq!(state.take_effects(), [Effect::FocusSubprofileName]);
        state.add_subprofile();
        state.take_effects();
        state.editor_mut().unwrap().set_subprofile_name("Cell");
        state.move_subprofile(2, 0);
        state.rename_subprofile(1);
        assert_eq!(state.take_effects(), [Effect::FocusSubprofileName]);
        assert_eq!(state.editor().unwrap().selected_tab(), 1);
        state.rename_subprofile(7);
        assert!(state.take_effects().is_empty());
        assert!(state.can_save());
        state.save();
        let saved = complete_save(&mut state);
        assert_eq!(saved.id, first);
        let names: Vec<&str> = saved.subprofiles.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Cell", "Network", "Network 2"]);
        assert!(!state.is_dirty());
    }

    #[test]
    fn duplicate_subprofile_names_block_saving() {
        let (mut state, _, _) = editing();
        state.add_subprofile();
        state.add_subprofile();
        state.editor_mut().unwrap().set_subprofile_name("network");
        assert!(!state.can_save());
        assert_eq!(
            state.problem().as_deref(),
            Some("Subprofile 1: Another subprofile has this name")
        );
        assert_eq!(state.name_error(), None);
    }

    #[test]
    fn subprofiles_per_adapter_need_the_adapter_list() {
        use netmorph_core::adapter::{AdapterKind, AdapterStatus, NetworkAdapter};
        let (mut state, _, _) = editing();
        state.add_subprofiles_per_adapter();
        assert_eq!(state.status().unwrap().kind, StatusKind::Error);
        assert_eq!(state.editor().unwrap().tab_count(), 1);

        let lan = NetworkAdapter {
            id: "1a2b3c4d-0000-4000-8000-000000000079".parse().unwrap(),
            name: "Ethernet".to_owned(),
            description: String::new(),
            kind: AdapterKind::Lan,
            status: AdapterStatus::Disconnected,
            mac_address: None,
            permanent_mac_address: None,
        };
        state.adapters_mut().set_adapters(Ok(vec![lan]));
        state.add_subprofiles_per_adapter();
        assert_eq!(state.status().unwrap().text, "1 subprofile added");
        assert_eq!(state.editor().unwrap().tab_labels(), ["Ethernet"]);
        state.add_subprofiles_per_adapter();
        assert_eq!(
            state.status().unwrap().text,
            "Every LAN and WLAN adapter already has a subprofile"
        );
    }

    #[test]
    fn new_profile_from_current_settings_is_saved_and_selected() {
        let (mut state, _, _) = editing();
        state.request_new_from_current();
        assert_eq!(
            state.take_effects(),
            [Effect::CaptureProfile("Current settings".to_owned())]
        );
        assert!(state.is_capturing());
        let mut profile = Profile::new("Current settings");
        profile.subprofiles.push(Subprofile::new("Ethernet"));
        let entry = CaptureEntry {
            subprofile: "Ethernet".to_owned(),
            kind: "ipv4",
            status: CaptureStatus::Warning,
            message: Some("Ethernet: WINS server 3 left out".to_owned()),
        };
        state.profile_captured(Ok((profile.clone(), vec![entry])));
        assert!(!state.is_capturing());
        let saved = complete_save(&mut state);
        assert_eq!(state.status().unwrap().kind, StatusKind::Warning);
        assert_eq!(saved.id, profile.id);
        assert_eq!(state.profiles().selected_profile(), Some(profile.id));
    }

    #[test]
    fn profile_without_captured_setting_is_not_saved() {
        let (mut state, _, _) = editing();
        state.request_new_from_current();
        state.take_effects();
        state.profile_captured(Ok((Profile::new("Current settings"), Vec::new())));
        assert!(state.take_effects().is_empty());
        assert_eq!(state.status().unwrap().kind, StatusKind::Error);
    }

    #[test]
    fn profiles_changed_by_another_client_keep_selection_and_changes() {
        let (mut state, first, _) = editing();
        change(&mut state);
        state.take_effects();
        state.reload_profiles();
        assert_eq!(state.take_effects(), [Effect::LoadProfiles]);
        let mut document = state.profiles.document().cloned().unwrap();
        document.profiles[1].name = "Office 2".to_owned();
        let mut group = ProfileGroup::new("Imported");
        group.profiles.push(Profile::new("Plant"));
        document.add_group(None, group).unwrap();
        state.profiles_loaded(Ok(document.into()));
        for name in ["Imported", "Plant", "Office 2"] {
            row(&state, name);
        }
        assert_eq!(state.profiles().selected_profile(), Some(first));
        assert!(state.is_dirty());
        assert!(state.editor().unwrap().ipv4().apply());
        assert_eq!(state.status(), None);
    }

    #[test]
    fn an_editor_without_changes_follows_another_client() {
        let (mut state, first, _) = editing();
        let mut document = state.profiles.document().cloned().unwrap();
        document.profiles[0].subprofiles = vec![Subprofile::new("LAN"), Subprofile::new("WLAN")];
        state.profiles_loaded(Ok(document.clone().into()));
        state.select_tab(1);
        let generation = state.editor().unwrap().generation();
        document.profiles[0].name = "DHCP 2".to_owned();
        state.profiles_loaded(Ok(document.clone().into()));
        let editor = state.editor().unwrap();
        assert_eq!(editor.name(), "DHCP 2");
        assert_eq!(editor.selected_tab(), 1);
        // The view refills its fields only for another generation.
        assert!(editor.generation() > generation);
        assert!(!state.is_dirty());

        document.profiles.retain(|profile| profile.id != first);
        state.profiles_loaded(Ok(document.into()));
        assert!(state.editor().is_none());
        assert_eq!(state.status(), None);
    }

    #[test]
    fn discard_shows_what_another_client_saved() {
        let (mut state, ..) = editing();
        change(&mut state);
        let mut document = state.profiles.document().cloned().unwrap();
        document.profiles[0].name = "DHCP 2".to_owned();
        state.profiles_loaded(Ok(document.into()));
        assert_eq!(state.editor().unwrap().name(), "DHCP");
        state.discard();
        assert_eq!(state.editor().unwrap().name(), "DHCP 2");
        assert!(!state.editor().unwrap().ipv4().apply());
        assert!(!state.is_dirty());
    }

    /// An editor with changes whose profile another client deleted.
    fn deleted_elsewhere() -> (MainWindowState, ItemId, ItemId) {
        let (mut state, first, second) = editing();
        change(&mut state);
        let mut document = state.profiles.document().cloned().unwrap();
        document.remove_items(&[first]).unwrap();
        state.profiles_loaded(Ok(document.into()));
        assert!(state.is_dirty());
        assert!(state.profiles().selection().is_empty());
        assert_eq!(state.detail(), Detail::Editor);
        assert_eq!(
            state.status().unwrap().text,
            "\"DHCP\" was deleted elsewhere, save to add it again"
        );
        state.take_effects();
        (state, first, second)
    }

    #[test]
    fn changes_to_a_profile_deleted_elsewhere_can_be_saved() {
        let (mut state, first, _) = deleted_elsewhere();
        assert!(state.can_save());
        state.save();
        assert_eq!(complete_save(&mut state).id, first);
        assert_eq!(state.profiles().selected_profile(), Some(first));
        assert!(!state.is_dirty());
        assert_eq!(state.status().unwrap().text, "Profile saved");
    }

    #[test]
    fn discarding_a_profile_deleted_elsewhere_closes_the_editor() {
        let (mut state, ..) = deleted_elsewhere();
        state.discard();
        assert!(state.editor().is_none());

        let (mut state, _, second) = deleted_elsewhere();
        state.request_select(second);
        assert!(matches!(state.question(), Some(Question::Leave { .. })));
        state.answer(Answer::Discard);
        assert_eq!(state.editor().unwrap().id(), second);
    }

    #[test]
    fn a_change_of_the_tree_keeps_changes_to_a_profile_deleted_elsewhere() {
        let (mut state, first, second) = deleted_elsewhere();
        state.request_delete(second);
        state.answer(Answer::Delete);
        complete_change(&mut state);
        assert!(state.is_dirty());
        assert_eq!(state.editor().unwrap().id(), first);
    }

    #[test]
    fn deleting_a_profile_with_changes_closes_the_editor() {
        let (mut state, first, _) = editing();
        change(&mut state);
        state.request_delete(first);
        state.answer(Answer::Delete);
        complete_change(&mut state);
        assert!(state.editor().is_none());
        assert_eq!(state.status().unwrap().text, "Profile deleted");

        // The same with the group the profile is in.
        let mut state = connected();
        let mut group = ProfileGroup::new("Plant");
        group.profiles.push(Profile::new("Line"));
        let (group_id, line) = (group.id, group.profiles[0].id);
        state.profiles_loaded(Ok(ProfileDocument {
            groups: vec![group],
            profiles: Vec::new(),
        }
        .into()));
        state.request_select(line);
        change(&mut state);
        state.request_delete(group_id);
        state.answer(Answer::Delete);
        complete_change(&mut state);
        assert!(state.editor().is_none());
    }

    #[test]
    fn every_area_has_a_name() {
        assert_eq!(Area::TOP.len(), 5);
        assert!(Area::TOP.contains(&Area::Tools));
        assert!(!Area::Settings.label().is_empty());
        assert!(Area::TOP.iter().all(|area| !area.label().is_empty()));
    }

    #[test]
    fn an_address_of_the_scanner_opens_in_the_console() {
        let (mut state, _, _) = editing();
        state.request_area(Area::Tools);
        state.set_tools_tab(ToolsTab::Scanner);
        state.open_in_console(Tool::Tracert, "192.168.0.1");
        assert_eq!(state.area(), Area::Tools);
        assert_eq!(state.tools_tab(), ToolsTab::Console);
        assert_eq!(state.console().tool(), Tool::Tracert);
        assert_eq!(state.console().value(ConsoleField::Target), "192.168.0.1");
    }

    #[test]
    fn connections_are_shown_only_in_their_tab() {
        let (mut state, _, _) = editing();
        state.set_tools_tab(ToolsTab::Connections);
        assert!(!state.shows_connections());
        state.request_area(Area::Tools);
        assert!(state.shows_connections());
        state.set_tools_tab(ToolsTab::Scanner);
        assert!(!state.shows_connections());
    }

    #[test]
    fn a_profile_clicked_in_the_automation_area_opens_in_the_editor() {
        let (mut state, _, second) = editing();
        state.request_area(Area::Automation);
        assert_eq!(state.area(), Area::Automation);
        state.show_profile(ItemId::random());
        assert_eq!(state.area(), Area::Automation);
        state.show_profile(second);
        assert_eq!(state.area(), Area::Profiles);
        assert_eq!(state.editor().map(ProfileEditor::id), Some(second));
    }

    #[test]
    fn log_opens_and_loads() {
        let mut state = connected();
        state.toggle_log();
        assert!(state.log().is_open());
        assert_eq!(state.take_effects(), [Effect::LoadLog]);
        state.toggle_log();
        assert!(state.take_effects().is_empty());
    }

    #[test]
    fn service_starts_once_until_a_result_arrives() {
        use netmorph_protocol::ServiceUnavailable;

        let mut state = MainWindowState::default();
        state.set_service(ServiceStatus::Unavailable(ServiceUnavailable::Stopped));
        assert_eq!(
            state.service_hint().and_then(|hint| hint.action),
            Some(ServiceAction::Start)
        );
        assert_eq!(
            state.service_action(ServiceAction::Start),
            Some(ServiceAction::Start)
        );
        assert_eq!(state.service_action(ServiceAction::Start), None);
        state.set_service(ServiceStatus::StartFailed("cancelled".to_owned()));
        assert_eq!(
            state.service_action(ServiceAction::Retry),
            Some(ServiceAction::Retry)
        );
        assert_eq!(state.service(), &ServiceStatus::Checking);
    }

    #[test]
    fn questions_have_buttons_with_cancel_last() {
        let id = ItemId::random();
        for question in [
            Question::Leave {
                profile: "A".to_owned(),
            },
            Question::Activate {
                profile: "A".to_owned(),
            },
            Question::Delete {
                items: vec![id],
                title: "Delete profile",
                subject: "\"A\"".to_owned(),
            },
        ] {
            assert!(!question.title().is_empty());
            assert!(question.text().contains("\"A\""));
            assert_eq!(question.answers().last(), Some(&Answer::Cancel));
        }
    }

    #[test]
    fn closing_hides_until_quit() {
        let mut state = MainWindowState::default();
        assert_eq!(state.close_action(), CloseAction::Hide);
        state.begin_quit();
        assert_eq!(state.close_action(), CloseAction::Close);
    }

    #[test]
    fn exit_asks_about_unsaved_changes() {
        let (mut state, ..) = editing();
        state.request_quit();
        assert_eq!(state.take_effects(), [Effect::Quit]);
        assert_eq!(state.close_action(), CloseAction::Close);

        let (mut state, ..) = editing();
        change(&mut state);
        state.request_quit();
        assert!(matches!(state.question(), Some(Question::Leave { .. })));
        state.answer(Answer::Cancel);
        assert!(state.take_effects().is_empty());
        assert_eq!(state.close_action(), CloseAction::Hide);

        state.request_quit();
        state.answer(Answer::Save);
        complete_save(&mut state);
        assert_eq!(state.take_effects(), [Effect::Quit]);
    }

    #[test]
    fn exit_waits_for_a_running_activation() {
        let (mut state, first, _) = editing();
        assert!(state.activate_profile(first));
        state.take_effects();
        state.request_quit();
        assert!(state.take_effects().is_empty());
        state.activation_finished(Err("gone".to_owned()));
        state.take_effects();
        state.request_quit();
        assert_eq!(state.take_effects(), [Effect::Quit]);
        assert!(state.activation().is_none());
    }

    #[test]
    fn tray_activates_the_saved_profile_and_keeps_changes() {
        let (mut state, first, second) = editing();
        change(&mut state);
        assert!(state.activate_profile(second));
        assert_eq!(state.take_effects(), [Effect::Activate(second)]);
        assert_eq!(state.activation().unwrap().profile(), "Office");
        // Changes of the editor stay; the window asked nothing.
        assert_eq!(state.question(), None);
        assert_eq!(state.editor().unwrap().id(), first);
        assert!(state.is_dirty());
        // One activation at a time.
        assert!(!state.activate_profile(first));
        // Unknown profiles and a missing service start nothing.
        let mut state = connected();
        assert!(!state.activate_profile(ItemId::random()));
        let mut state = MainWindowState::default();
        state.profiles_loaded(Ok(document().into()));
        assert!(!state.activate_profile(document().profiles[0].id));
    }

    #[test]
    fn the_automation_activates_like_the_tray_and_replaces_a_finished_dialog() {
        let (mut state, first, second) = editing();
        change(&mut state);
        assert_eq!(state.activate_automatically(second), Ok(()));
        assert_eq!(state.take_effects(), [Effect::Activate(second)]);
        assert!(state.is_dirty());
        assert_eq!(
            state.activate_automatically(first),
            Err("another activation is running")
        );
        state.activation_finished(Err("connection closed".to_owned()));
        state.take_effects();
        // The dialog shows the result; the next automatic activation
        // closes it.
        assert!(state.activation().is_some());
        assert_eq!(state.activate_automatically(first), Ok(()));
        assert_eq!(state.take_effects(), [Effect::Activate(first)]);
        assert_eq!(state.activation().unwrap().profile(), "DHCP");

        let (mut state, first, _) = editing();
        assert_eq!(
            state.activate_automatically(ItemId::random()),
            Err("the profile does not exist any more")
        );
        change(&mut state);
        state.request_activate();
        assert!(state.question().is_some());
        assert_eq!(
            state.activate_automatically(first),
            Err("a question in the main window waits for an answer")
        );
        let mut state = MainWindowState::default();
        state.profiles_loaded(Ok(document().into()));
        assert_eq!(
            state.activate_automatically(document().profiles[0].id),
            Err("the service is not available")
        );
    }

    #[test]
    fn reload_reads_the_profiles_or_checks_the_service() {
        let (mut state, ..) = editing();
        state.take_effects();
        state.reload_profiles();
        state.reload_profiles();
        assert_eq!(state.take_effects(), [Effect::LoadProfiles]);
        state.profiles_loaded(Err("broken".to_owned()));
        assert_eq!(state.profiles_error(), Some("broken"));
        state.take_effects();
        state.reload_profiles();
        state.profiles_loaded(Ok(document().into()));
        assert_eq!(state.profiles_error(), None);
        assert_eq!(state.status(), None);

        let mut state = MainWindowState::default();
        state.reload_profiles();
        assert!(state.take_effects().is_empty());
        state.set_service(ServiceStatus::Unavailable(ServiceUnavailable::Stopped));
        state.reload_profiles();
        assert_eq!(state.take_effects(), [Effect::CheckService]);
    }

    #[test]
    fn profiles_are_read_again_when_the_service_returns() {
        let (mut state, ..) = editing();
        state.take_effects();
        state.set_service(ServiceStatus::Unavailable(ServiceUnavailable::Stopped));
        assert!(state.take_effects().is_empty());
        state.set_service(ServiceStatus::Available {
            store: StoreState::Loaded { profiles: 2 },
        });
        assert_eq!(
            state.take_effects(),
            [Effect::LoadProfiles, Effect::LoadLog]
        );
        state.profiles_loaded(Ok(document().into()));
        state.set_service(ServiceStatus::Available {
            store: StoreState::Loaded { profiles: 2 },
        });
        assert!(state.take_effects().is_empty());
    }

    /// The ID of the row with this name.
    fn row(state: &MainWindowState, name: &str) -> ItemId {
        state
            .profiles()
            .rows()
            .into_iter()
            .find(|row| row.name == name)
            .unwrap_or_else(|| panic!("no row {name}"))
            .id
    }

    #[test]
    fn new_group_is_saved_in_the_selected_group_and_renamed() {
        let (mut state, _, _) = editing();
        state.request_new_group();
        let TreeChange::SaveGroup { id, name, parent } = complete_change(&mut state) else {
            panic!("no group");
        };
        assert_eq!((name.as_str(), parent), ("New group", None));
        assert_eq!(state.profiles().selection(), [id]);
        assert_eq!(state.detail(), Detail::Group(id));
        assert!(state.editor().is_none());
        assert_eq!(state.renaming_group(), Some(id));
        assert_eq!(state.take_effects(), [Effect::FocusGroupName]);
        state.rename_group(" ");
        assert_eq!(state.renaming_group(), Some(id));
        assert_eq!(state.status().unwrap().kind, StatusKind::Error);
        state.rename_group("Hall 3");
        assert_eq!(state.renaming_group(), None);
        assert_eq!(
            complete_change(&mut state),
            TreeChange::SaveGroup {
                id,
                name: "Hall 3".to_owned(),
                parent: None
            }
        );
        // A group inside the selected group.
        state.request_new_group();
        let TreeChange::SaveGroup { parent, .. } = complete_change(&mut state) else {
            panic!("no group");
        };
        assert_eq!(parent, Some(id));
        state.cancel_rename_group();
        assert_eq!(state.renaming_group(), None);
        // F2 on a group shows its name for renaming.
        state.request_select(id);
        state.take_effects();
        state.rename_selection();
        assert_eq!(state.renaming_group(), Some(id));
        assert_eq!(state.take_effects(), [Effect::FocusGroupName]);
    }

    #[test]
    fn new_profiles_go_into_the_group_of_the_selection() {
        let (mut state, first, _) = editing();
        state.request_new_group();
        let TreeChange::SaveGroup { id: group, .. } = complete_change(&mut state) else {
            panic!("no group");
        };
        state.take_effects();
        state.request_new();
        let profile = complete_save(&mut state);
        assert_eq!(state.profiles().parent_of(profile.id), Some(Some(group)));
        // The selected profile is in the group: the next one goes there too,
        // and may have the name of a profile in another group.
        state.editor_mut().unwrap().set_name("DHCP");
        assert!(state.can_save());
        state.request_copy(profile.id);
        assert!(matches!(state.question(), Some(Question::Leave { .. })));
        state.answer(Answer::Discard);
        let copy = complete_save(&mut state);
        assert_eq!(state.profiles().parent_of(copy.id), Some(Some(group)));
        assert_eq!(state.profiles().parent_of(first), Some(None));
    }

    #[test]
    fn ctrl_and_shift_select_several_and_close_the_editor() {
        let (mut state, first, second) = editing();
        change(&mut state);
        state.request_select_with(second, SelectMode::Toggle);
        assert!(matches!(state.question(), Some(Question::Leave { .. })));
        state.answer(Answer::Discard);
        assert_eq!(state.profiles().selection(), [first, second]);
        assert_eq!(state.detail(), Detail::Several);
        assert!(state.editor().is_none());
        assert_eq!(state.selection_overview().len(), 2);
        // Back to one: the editor opens without asking.
        state.request_select_with(first, SelectMode::Toggle);
        assert_eq!(state.question(), None);
        assert_eq!(state.editor().unwrap().id(), second);
        // Shift+click: from the last Ctrl+click to the row clicked.
        state.request_select_with(second, SelectMode::Range);
        assert_eq!(state.profiles().selection(), [first, second]);
        assert_eq!(state.question(), None);
        // A click on the profile of the editor changes nothing.
        state.request_select(first);
        state.request_select(first);
        assert_eq!(state.detail(), Detail::Editor);
        state.select_neighbour(1);
        assert_eq!(state.editor().unwrap().id(), second);
    }

    #[test]
    fn a_chosen_program_replaces_the_typed_path() {
        let (mut state, _, _) = editing();
        let tcpip = state.editor_mut().unwrap().tcpip_mut();
        let first = tcpip.run_mut().add_start().unwrap();
        let second = tcpip.run_mut().add_start().unwrap();
        let typed = TcpipField::Run(RunField::StartPath(second));
        tcpip.set_value(typed, "notepad.exe");
        let target = state.program_target(second).unwrap();

        let path = r"C:\Plant documents\Line 3.pdf".to_owned();
        assert!(state.program_chosen(target, &Ok(path.clone())));
        let starts = state.editor().unwrap().tcpip().run().starts();
        assert_eq!(starts[0].key, first);
        assert_eq!(starts[0].path, "");
        assert_eq!(starts[1].path, path);
        assert!(state.status().is_none());

        assert!(!state.program_chosen(target, &Err("access denied".to_owned())));
        assert_eq!(
            state.status().unwrap().text,
            "No file chosen: access denied"
        );
        let starts = state.editor().unwrap().tcpip().run().starts();
        assert_eq!(starts[1].path, path);
    }

    #[test]
    fn a_chosen_program_is_not_entered_into_another_row() {
        let chosen = Ok(r"C:\Tools\monitor.exe".to_owned());
        let (mut state, _, _) = editing();
        let run = state.editor_mut().unwrap().tcpip_mut().run_mut();
        let key = run.add_start().unwrap();
        let target = state.program_target(key).unwrap();

        // The row is gone.
        let run = state.editor_mut().unwrap().tcpip_mut().run_mut();
        run.remove_start(key);
        assert!(!state.program_chosen(target, &chosen));
        assert_eq!(state.status().unwrap().kind, StatusKind::Error);

        // Another tab has a row with the same key.
        let editor = state.editor_mut().unwrap();
        editor.add_subprofile();
        let same = editor.tcpip_mut().run_mut().add_start().unwrap();
        assert_eq!(same, key);
        assert!(!state.program_chosen(target, &chosen));
        let starts = state.editor().unwrap().tcpip().run().starts();
        assert_eq!(starts[0].path, "");
    }

    #[test]
    fn several_items_are_deleted_after_one_question() {
        let (mut state, first, second) = editing();
        state.request_select_with(second, SelectMode::Toggle);
        state.delete_selection();
        let question = state.question().unwrap();
        assert_eq!(question.title(), "Delete");
        assert!(
            question.text().contains("2 items with 2 profiles"),
            "{}",
            question.text()
        );
        state.answer(Answer::Delete);
        assert_eq!(
            complete_change(&mut state),
            TreeChange::DeleteItems(vec![first, second])
        );
        assert!(state.profiles().selection().is_empty());
        assert_eq!(state.detail(), Detail::Nothing);
    }

    #[test]
    fn dropping_moves_the_selection_into_a_group() {
        let (mut state, first, second) = editing();
        state.request_new_group();
        let TreeChange::SaveGroup { id: group, .. } = complete_change(&mut state) else {
            panic!("no group");
        };
        state.take_effects();
        state.request_select(first);
        state.request_select_with(second, SelectMode::Toggle);
        state.drop_items(second, DropTarget::Into(group));
        assert_eq!(
            complete_change(&mut state),
            TreeChange::MoveItems {
                ids: vec![first, second],
                group: Some(group),
                before: None
            }
        );
        assert_eq!(state.status().unwrap().text, "2 items moved");
        assert!(!state.can_move_to(first, Some(group)));
        assert!(state.can_move_to(first, None));
        // Alone, the first would only go to the end of its group.
        state.request_select(first);
        assert!(!state.can_move_to(first, Some(group)));
        state.request_select_with(second, SelectMode::Toggle);
        state.move_to(first, None);
        assert_eq!(
            complete_change(&mut state),
            TreeChange::MoveItems {
                ids: vec![first, second],
                group: None,
                before: None
            }
        );
        // A drop that changes nothing sends nothing.
        state.drop_items(first, DropTarget::TopLevel);
        assert!(state.take_effects().is_empty());
    }

    #[test]
    fn profiles_are_copied_and_pasted_with_new_ids() {
        let (mut state, first, second) = editing();
        state.request_select_with(second, SelectMode::Toggle);
        state.copy_selection();
        let Some(Effect::WriteClipboard(text)) = state.take_effects().pop() else {
            panic!("nothing copied");
        };
        assert_eq!(state.status().unwrap().text, "2 profiles copied");
        state.paste(&text, PasteTarget::Tree);
        let TreeChange::AddProfiles { profiles, group } = complete_change(&mut state) else {
            panic!("nothing pasted");
        };
        assert_eq!(group, None);
        let names: Vec<&str> = profiles.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["DHCP 2", "Office 2"]);
        assert!(profiles.iter().all(|p| p.id != first && p.id != second));
        let ids: Vec<ItemId> = profiles.iter().map(|p| p.id).collect();
        assert_eq!(state.profiles().selection(), ids);
        assert_eq!(state.status().unwrap().text, "2 profiles pasted");

        state.paste("192.168.0.1", PasteTarget::Tree);
        assert_eq!(state.status().unwrap().kind, StatusKind::Error);
        state.paste(&text, PasteTarget::Tab);
        assert!(state.take_effects().is_empty());
        assert_eq!(state.status().unwrap().kind, StatusKind::Error);
    }

    /// The text of the export the state asked to write.
    fn exported(state: &mut MainWindowState) -> (String, String) {
        state
            .take_effects()
            .into_iter()
            .find_map(|effect| match effect {
                Effect::ExportFile { text, done } => Some((text, done)),
                _ => None,
            })
            .expect("an export")
    }

    #[test]
    fn selection_or_everything_is_exported_to_a_file() {
        let mut state = connected();
        let mut plant = ProfileGroup::new("Plant");
        plant.profiles.push(Profile::new("Line 1"));
        let mut document = document();
        document.groups.push(plant);
        state.profiles_loaded(Ok(document.clone().into()));

        state.export_selection();
        assert_eq!(state.status().unwrap().kind, StatusKind::Error);
        assert!(state.take_effects().is_empty());

        state.export_all();
        let (text, done) = exported(&mut state);
        assert_eq!(done, "3 profiles exported");
        assert_eq!(exchange::read(text.as_bytes()).unwrap(), document);
        state.export_written(&done, Ok("C:\\export.json".to_owned()));
        assert_eq!(
            state.status().unwrap().text,
            "3 profiles exported to C:\\export.json"
        );
        state.export_written(&done, Err("access denied".to_owned()));
        assert_eq!(state.status().unwrap().text, "Not exported: access denied");

        // The item of the context menu alone, or the selection it is in.
        let group = row(&state, "Plant");
        let dhcp = row(&state, "DHCP");
        state.export_item(group);
        let (text, done) = exported(&mut state);
        assert_eq!(done, "1 profile exported");
        let content = exchange::read(text.as_bytes()).unwrap();
        assert_eq!(content.groups[0].profiles[0].name, "Line 1");
        assert!(content.profiles.is_empty());
        state.request_select(group);
        state.request_select_with(dhcp, SelectMode::Toggle);
        state.take_effects();
        state.export_item(dhcp);
        let (text, done) = exported(&mut state);
        assert_eq!(done, "2 profiles exported");
        let content = exchange::read(text.as_bytes()).unwrap();
        assert_eq!((content.groups.len(), content.profiles.len()), (1, 1));
    }

    #[test]
    fn import_without_conflicts_is_saved_and_selected() {
        let (mut state, ..) = editing();
        state.take_effects();
        state.request_import();
        assert_eq!(state.take_effects(), [Effect::ChooseImportFile]);
        let mut plant = ProfileGroup::new("Plant");
        plant.profiles.push(Profile::new("Line 1"));
        let content = ProfileDocument {
            groups: vec![plant],
            profiles: vec![Profile::new("Lab")],
        };
        state.import_read("plant.json", Ok(content.clone()));
        assert!(state.import_dialog().is_none());
        let TreeChange::Import {
            content: sent,
            group,
            decisions,
        } = complete_change(&mut state)
        else {
            panic!("nothing imported");
        };
        assert_eq!(group, None);
        assert!(decisions.is_empty());
        // New IDs, so that the same file can be imported twice.
        assert_ne!(sent.profiles[0].id, content.profiles[0].id);
        assert_ne!(sent.groups[0].id, content.groups[0].id);
        assert_eq!(
            state.status().unwrap().text,
            "Imported: 2 profiles added, 1 group added"
        );
        assert_eq!(
            state.profiles().selection(),
            [sent.groups[0].profiles[0].id, sent.profiles[0].id]
        );
        assert_eq!(state.detail(), Detail::Several);
    }

    #[test]
    fn import_asks_about_names_that_are_taken() {
        let (mut state, dhcp, office) = editing();
        let mut content = document();
        content.profiles.push(Profile::new("Lab"));
        content.profiles[0].note = Some("imported".to_owned());
        state.import_read("backup.json", Ok(content.clone()));
        assert!(state.take_effects().is_empty());
        let dialog = state.import_dialog().expect("a dialog");
        let rows = dialog.rows();
        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, ["DHCP", "Office"]);
        assert!(rows.iter().all(|row| row.decision == Decision::KeepBoth));
        // The dialog is modal.
        state.request_new();
        assert!(state.take_effects().is_empty());

        state.set_import_decision(0, Decision::Replace);
        state.set_import_decision(1, Decision::Skip);
        state.confirm_import();
        assert!(state.import_dialog().is_none());
        complete_change(&mut state);
        assert_eq!(
            state.status().unwrap().text,
            "Imported: 1 profile added, 1 replaced, 1 skipped"
        );
        let replaced = state.profiles().find(dhcp).unwrap();
        assert_eq!(replaced.note.as_deref(), Some("imported"));
        assert_eq!(state.profiles().find(office).unwrap().note, None);
        let lab = row(&state, "Lab");
        assert_eq!(state.profiles().selection(), [lab, dhcp]);

        // Everything skipped changes nothing; cancel neither.
        state.import_read("backup.json", Ok(content.clone()));
        state.set_import_decisions(Decision::Skip);
        state.confirm_import();
        assert!(state.take_effects().is_empty());
        assert_eq!(state.status().unwrap().kind, StatusKind::Warning);
        assert_eq!(
            state.status().unwrap().text,
            "Nothing imported: 0 profiles added, 3 skipped"
        );
        state.import_read("backup.json", Ok(content));
        state.cancel_import();
        assert!(state.import_dialog().is_none());
        assert!(state.take_effects().is_empty());
    }

    #[test]
    fn import_goes_into_the_selected_group_and_reports_bad_files() {
        let mut state = connected();
        let mut document = document();
        let mut plant = ProfileGroup::new("Plant");
        plant.profiles.push(Profile::new("Line 1"));
        document.groups.push(plant);
        state.profiles_loaded(Ok(document.into()));
        let plant = row(&state, "Plant");
        state.request_select(plant);
        state.take_effects();
        let content = ProfileDocument {
            groups: Vec::new(),
            profiles: vec![Profile::new("DHCP"), Profile::new("line 1")],
        };
        state.import_read("lines.json", Ok(content));
        // Only the name in the group is taken.
        let dialog = state.import_dialog().expect("a dialog");
        assert_eq!(dialog.group(), Some(plant));
        assert_eq!(dialog.rows().len(), 1);
        assert_eq!(dialog.rows()[0].place, "in \"Plant\"");
        state.confirm_import();
        let TreeChange::Import { group, .. } = complete_change(&mut state) else {
            panic!("nothing imported");
        };
        assert_eq!(group, Some(plant));
        let names: Vec<String> = state
            .profiles()
            .find_group(plant)
            .unwrap()
            .profiles
            .iter()
            .map(|profile| profile.name.clone())
            .collect();
        assert_eq!(names, ["Line 1", "DHCP", "line 1 2"]);

        state.import_read(
            "x.json",
            Err("the file holds no profiles of netmorph".to_owned()),
        );
        assert_eq!(
            state.status().unwrap().text,
            "Not imported: the file holds no profiles of netmorph"
        );
        state.import_read("empty.json", Ok(ProfileDocument::default()));
        assert_eq!(
            state.status().unwrap().text,
            "Not imported: \"empty.json\" holds no profiles"
        );
    }

    #[test]
    fn import_asks_about_unsaved_changes_first() {
        let (mut state, ..) = editing();
        change(&mut state);
        state.take_effects();
        state.request_import();
        assert!(matches!(state.question(), Some(Question::Leave { .. })));
        assert!(state.take_effects().is_empty());
        state.answer(Answer::Discard);
        assert_eq!(state.take_effects(), [Effect::ChooseImportFile]);
    }

    #[test]
    fn settings_are_copied_from_one_tab_into_another() {
        let (mut state, _, second) = editing();
        change(&mut state);
        state.copy_setting("hosts");
        assert_eq!(state.status().unwrap().kind, StatusKind::Error);
        state.copy_setting("ipv4");
        let Some(Effect::WriteClipboard(one)) = state.take_effects().pop() else {
            panic!("nothing copied");
        };
        state.copy_tab_settings();
        let Some(Effect::WriteClipboard(all)) = state.take_effects().pop() else {
            panic!("nothing copied");
        };
        state.discard();
        state.request_select(second);
        state.paste(&one, PasteTarget::Tab);
        assert!(state.is_dirty());
        assert!(state.editor().unwrap().ipv4().apply());
        assert_eq!(
            state.status().unwrap().text,
            "1 setting pasted into \"Network\", save to keep"
        );
        state.discard();
        state.paste(&all, PasteTarget::Tree);
        assert!(state.is_dirty());
        // Without editor there is nowhere to paste settings.
        state.discard();
        state.request_select_with(second, SelectMode::Toggle);
        state.paste(&all, PasteTarget::Tree);
        assert_eq!(state.status().unwrap().kind, StatusKind::Error);
    }

    #[test]
    fn sorting_and_collapsing_are_kept_in_the_preferences() {
        let (mut state, _, _) = editing();
        state.request_new_group();
        let TreeChange::SaveGroup { id: group, .. } = complete_change(&mut state) else {
            panic!("no group");
        };
        state.take_effects();
        state.set_sort(SortOrder::Name);
        state.set_sort(SortOrder::Name);
        state.expand_selection(false);
        state.set_expanded(group, false);
        assert_eq!(
            state.take_effects(),
            [
                Effect::SaveTreeView {
                    sort: SortOrder::Name,
                    collapsed: BTreeSet::new()
                },
                Effect::SaveTreeView {
                    sort: SortOrder::Name,
                    collapsed: BTreeSet::from([group])
                }
            ]
        );
        let state = MainWindowState::default()
            .with_tree_view(SortOrder::Activations, BTreeSet::from([group]));
        assert_eq!(state.profiles().sort(), SortOrder::Activations);
        assert!(state.profiles().collapsed().contains(&group));
    }

    #[test]
    fn tooltip_names_the_note_and_the_use() {
        let (mut state, first, _) = editing();
        state.editor_mut().unwrap().set_note("Cabinet left");
        state.save();
        complete_save(&mut state);
        assert_eq!(
            state.profile_tooltip(first).unwrap(),
            "DHCP\nCabinet left\nApplies nothing\nNever activated"
        );
        assert_eq!(row(&state, "DHCP"), first);
    }

    fn administration(state: AdministrationState, rules: Rules) -> AdministrationInfo {
        AdministrationInfo { state, rules }
    }

    fn protecting(protection: Protection) -> Rules {
        Rules {
            protected: [protection].into(),
            ..Rules::default()
        }
    }

    /// [`editing`] with the action protected and the mode locked.
    fn locked(protection: Protection) -> (MainWindowState, ItemId, ItemId) {
        let (mut state, first, second) = editing();
        state.administration_loaded(Ok(administration(
            AdministrationState::Locked,
            protecting(protection),
        )));
        (state, first, second)
    }

    /// Types the password and lets the service unlock the mode.
    fn unlock(state: &mut MainWindowState) {
        let rules = state.administration().rules().cloned().unwrap();
        state.submit_password("correct horse", "");
        assert_eq!(
            state.take_effects().last(),
            Some(&Effect::Administration(AdministrationRequest::Unlock(
                Password::new("correct horse")
            )))
        );
        state.administration_changed(Ok(administration(AdministrationState::Unlocked, rules)));
        assert!(state.password_dialog().is_none());
    }

    #[test]
    fn a_protected_activation_starts_after_the_password() {
        let (mut state, first, _) = locked(Protection::Activate);
        state.take_effects();
        assert!(!state.activate_profile(first));
        assert!(state.password_dialog().is_some());
        assert!(state.activation().is_none());
        assert_eq!(state.take_effects(), []);

        unlock(&mut state);
        assert!(state.activation().is_some());
        assert_eq!(state.take_effects(), [Effect::Activate(first)]);
    }

    #[test]
    fn a_wrong_password_keeps_the_dialog() {
        let (mut state, first, _) = locked(Protection::Activate);
        state.activate_profile(first);
        state.submit_password("", "");
        assert_eq!(
            state.password_dialog().unwrap().error(),
            Some("Type the password")
        );
        state.take_effects();

        state.submit_password("wrong", "");
        assert!(state.password_dialog().unwrap().is_checking());
        // Neither a second try nor "Cancel" while the service checks.
        state.submit_password("wrong", "");
        state.cancel_password();
        assert_eq!(state.take_effects().len(), 1);

        state.administration_changed(Err("the password is wrong".to_owned()));
        let dialog = state.password_dialog().unwrap();
        assert_eq!(dialog.error(), Some("The password is wrong."));
        assert!(!dialog.is_checking());
        state.cancel_password();
        assert!(!state.waits_for_answer());
        assert_eq!(state.take_effects(), []);
    }

    #[test]
    fn a_refused_save_is_repeated_after_the_password() {
        let (mut state, _, _) = locked(Protection::EditProfiles);
        change(&mut state);
        state.save();
        let save = state.take_effects().pop().unwrap();
        state.password_needed(
            save.clone(),
            format!("editing is protected{}", unlock_hint()),
        );
        assert_eq!(
            state.password_dialog().unwrap().text(),
            "Editing is protected."
        );
        unlock(&mut state);
        assert_eq!(state.take_effects(), std::slice::from_ref(&save));

        // "Cancel" ends the save with the refusal and keeps the changes.
        state.password_needed(save, "editing is protected".to_owned());
        state.cancel_password();
        assert!(state.is_dirty());
        assert!(!state.is_saving());
    }

    #[test]
    fn the_automation_never_asks_for_the_password() {
        let (mut state, first, _) = locked(Protection::Activate);
        assert!(state.activate_automatically(first).is_err());
        assert!(state.password_dialog().is_none());

        // The app did not know the rules yet.
        let (mut state, first, _) = editing();
        state.activate_automatically(first).unwrap();
        state.password_needed(
            Effect::Activate(first),
            "activating is protected".to_owned(),
        );
        assert!(state.password_dialog().is_none());
        assert!(!state.activation().unwrap().is_running());
    }

    #[test]
    fn exit_asks_for_the_password_and_locks_again() {
        let (mut state, _, _) = locked(Protection::Exit);
        state.take_effects();
        state.request_quit();
        assert!(state.password_dialog().is_some());
        assert_eq!(state.take_effects(), []);

        unlock(&mut state);
        assert_eq!(
            state.take_effects(),
            [Effect::Administration(AdministrationRequest::Lock)]
        );
        state.administration_changed(Err("the service does not answer".to_owned()));
        assert_eq!(state.take_effects(), [Effect::Quit]);
    }

    fn updates(available: Option<&str>) -> Updates {
        Updates {
            installed: "0.1.0".to_owned(),
            source: netmorph_protocol::message::UpdateSource::Releases,
            automatic_check: true,
            last_check: None,
            available: available.map(str::to_owned),
            problem: None,
            installing: false,
        }
    }

    #[test]
    fn a_new_version_is_notified_and_installed() {
        let (mut state, _, _) = editing();
        state.take_effects();
        state.updates_loaded(Ok(updates(Some("0.2.0"))));
        let effects = state.take_effects();
        assert!(matches!(
            &effects[..],
            [Effect::Notify(_), Effect::SaveNotifiedUpdate(version)] if version == "0.2.0"
        ));
        // The window asks about unsaved changes before the program ends.
        change(&mut state);
        state.request_update();
        assert!(state.question().is_some());
        assert_eq!(state.take_effects(), []);
        state.answer(Answer::Discard);
        assert_eq!(
            state.take_effects(),
            [Effect::InstallUpdate("0.2.0".to_owned())]
        );
        // Nothing twice.
        state.request_update();
        assert_eq!(state.take_effects(), []);
        state.update_started(Err("the checksum does not match".to_owned()));
        assert_eq!(state.status().unwrap().kind, StatusKind::Error);
        state.request_update();
        assert_eq!(state.take_effects().len(), 1);
        state.update_started(Ok(updates(Some("0.2.0"))));
        assert_eq!(state.take_effects(), [Effect::Quit]);
    }

    #[test]
    fn a_protected_update_asks_for_the_password() {
        let (mut state, _, _) = locked(Protection::Updates);
        state.updates_loaded(Ok(updates(Some("0.2.0"))));
        state.request_update();
        let install = state.take_effects().pop().unwrap();
        state.password_needed(install.clone(), "updates are protected".to_owned());
        assert!(state.password_dialog().is_some());
        assert!(!state.updates().is_installing());
        unlock(&mut state);
        assert_eq!(state.take_effects(), std::slice::from_ref(&install));
        assert!(state.updates().is_installing());

        state.password_needed(install, "updates are protected".to_owned());
        state.cancel_password();
        assert_eq!(state.updates().problem(), Some("updates are protected"));
        assert!(state.updates().can_install());
    }

    #[test]
    fn the_daily_check_goes_back_if_the_service_refuses() {
        let mut state = MainWindowState::default();
        state.updates_loaded(Ok(updates(None)));
        state.set_update_check(false);
        assert_eq!(state.take_effects(), [Effect::SaveUpdateCheck(false)]);
        assert!(!state.updates().check_switch().is_on());
        state.update_check_saved(Err("protected".to_owned()));
        assert!(state.updates().check_switch().is_on());
        assert!(
            state
                .updates()
                .check_switch()
                .note()
                .unwrap()
                .contains("protected")
        );
    }

    #[test]
    fn without_the_service_exit_is_free() {
        let (mut state, _, _) = locked(Protection::Exit);
        state.set_service(ServiceStatus::Unavailable(ServiceUnavailable::Stopped));
        state.take_effects();
        state.request_quit();
        assert_eq!(state.take_effects(), [Effect::Quit]);
    }

    #[test]
    fn a_new_password_is_typed_twice() {
        let (mut state, _, _) = editing();
        state.administration_loaded(Ok(administration(
            AdministrationState::Off,
            Rules::default(),
        )));
        state.take_effects();
        state.request_new_password();
        assert!(state.password_dialog().unwrap().asks_twice());
        state.submit_password("short", "short");
        assert!(state.password_dialog().unwrap().error().is_some());
        state.submit_password("long enough", "long enouhg");
        assert_eq!(
            state.password_dialog().unwrap().error(),
            Some("The passwords differ")
        );
        assert_eq!(state.take_effects(), []);
        state.submit_password("long enough", "long enough");
        assert_eq!(
            state.take_effects(),
            [Effect::Administration(AdministrationRequest::SetPassword(
                Password::new("long enough")
            ))]
        );
        state.administration_changed(Ok(administration(
            AdministrationState::Unlocked,
            Rules::default(),
        )));
        assert!(state.password_dialog().is_none());
        assert!(state.administration().is_unlocked());
    }

    #[test]
    fn rules_change_only_while_unlocked() {
        let (mut state, first, _) = locked(Protection::Activate);
        state.take_effects();
        state.set_profile_locked(first, true);
        state.set_protected(Protection::Exit, true);
        state.request_new_password();
        state.request_remove_password();
        assert_eq!(state.take_effects(), []);
        assert!(!state.waits_for_answer());

        state.administration_loaded(Ok(administration(
            AdministrationState::Unlocked,
            Rules::default(),
        )));
        state.set_profile_locked(first, true);
        // One change at a time.
        state.set_restricted(Category::Proxy, true);
        let rules = Rules {
            locked_profiles: [first].into(),
            ..Rules::default()
        };
        assert_eq!(
            state.take_effects(),
            [Effect::Administration(AdministrationRequest::SaveRules(
                rules.clone()
            ))]
        );
        state.administration_changed(Ok(administration(AdministrationState::Unlocked, rules)));
        assert!(state.administration().locks(first));
        assert_eq!(state.profile_note(), None);

        state.request_remove_password();
        assert_eq!(state.question(), Some(&Question::RemovePassword));
        state.answer(Answer::Remove);
        assert_eq!(
            state.take_effects(),
            [Effect::Administration(
                AdministrationRequest::RemovePassword
            )]
        );
    }

    #[test]
    fn the_editor_tells_what_is_locked() {
        let (mut state, first, _) = editing();
        assert_eq!(state.profile_note(), None);
        let mut rules = Rules {
            restricted_categories: [Category::Proxy].into(),
            ..Rules::default()
        };
        state.administration_loaded(Ok(administration(
            AdministrationState::Locked,
            rules.clone(),
        )));
        assert!(
            state
                .profile_note()
                .unwrap()
                .contains(Category::Proxy.label())
        );
        rules.locked_profiles.insert(first);
        state.administration_loaded(Ok(administration(AdministrationState::Locked, rules)));
        assert!(state.profile_note().unwrap().contains("is locked"));
    }

    #[test]
    fn a_central_profile_is_shown_activated_and_duplicated_only() {
        let mut state = connected();
        let mut plant = ProfileGroup::new("Plant");
        let mut line = Profile::new("Line 1");
        line.subprofiles.push(Subprofile::new("LAN"));
        let (group, id) = (plant.id, line.id);
        plant.profiles.push(line);
        let document = ProfileDocument {
            groups: vec![plant],
            profiles: vec![Profile::new("DHCP")],
        };
        state.profiles_loaded(Ok(ProfileData {
            document,
            statistics: netmorph_core::statistics::Statistics::default(),
            central: BTreeSet::from([group, id]),
        }));
        state.request_select(id);
        assert!(state.is_read_only());
        assert!(state.editor_mut().is_none());
        assert_eq!(state.read_only_profile().unwrap().name, "Line 1");
        state.take_effects();

        // Nothing of this reaches the service.
        state.request_rename(id);
        assert!(state.status().unwrap().text.contains("provided centrally"));
        state.request_rename(group);
        assert_eq!(state.renaming_group(), None);
        state.request_delete(group);
        assert!(state.question().is_none());
        state.add_subprofile();
        state.remove_subprofile(0);
        state.read_current();
        state.save();
        state.drop_items(id, DropTarget::TopLevel);
        assert_eq!(state.take_effects(), []);
        assert!(!state.is_dirty());

        assert!(state.can_activate());
        // New profiles and the copy go to the top level.
        state.request_copy(id);
        let effects = state.take_effects();
        let [Effect::ChangeTree(TreeChange::AddProfiles { profiles, group })] = effects.as_slice()
        else {
            panic!("unexpected {effects:?}");
        };
        assert_eq!(profiles[0].name, "Line 1 (copy)");
        assert_ne!(profiles[0].id, id);
        assert_eq!(*group, None);
    }
}
