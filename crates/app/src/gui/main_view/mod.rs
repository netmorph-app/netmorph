// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Main window (`docs/user-interface.md#main-window`): bar of areas on the left, the area on the
//! right, status line at the bottom. The area "Profiles" has the profile
//! column and the editor with the log area below it.
//!
//! The view holds no logic of its own; it forwards to [`MainWindowState`]
//! and carries out the [`Effect`]s it returns. Its own state are the input
//! fields, which it keeps in step with the editor.

mod activation;
mod adapters;
mod administration;
mod automation;
mod automation_overview;
mod chrome;
mod connections;
mod console;
mod driver;
mod drives;
mod editor;
mod exchange;
mod overview;
mod printer;
mod profiles;
mod proxy;
mod read_only;
mod run;
mod scanner;
mod settings;
mod wifi;
mod wifi_connection;
mod wifi_profiles;

pub use activation::main_activation_panel;

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, ClipboardItem, Context, Entity, EventEmitter, FocusHandle,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, Styled as _,
    Subscription, Task, UniformListScrollHandle, Window,
};
use netmorph_core::log::LogEntry;
use netmorph_core::preferences::{AutomationNotice, TrayAction, UserPreferences};
use netmorph_core::profile::ItemId;
use netmorph_core::wifi::Notes;
use netmorph_core::wifi_options::WifiOptions;
use netmorph_i18n::{Language, tr};
use netmorph_ui::{
    AUTO_CLOSE_DELAY_MS, AccessPointKey, AdapterField, AdapterList, Area, AutomationOverview,
    AutostartState, CloseAction, ConditionField, Effect, Field, IpFamily, LogView, MainWindowState,
    ServiceAction, ServiceSwitch, SortOrder, TcpipField, UpdateInfo,
};

use super::adapter_details::DetailsResult;
use super::adapters::AdapterResult;
use super::capture::{self, Captured};
use super::console::ConsoleWorker;
use super::scanner::ScannerWorker;
use super::service::{Job, Jobs, Reply};

/// Channels to the threads that do the work of the window.
pub struct Workers {
    /// Jobs for the service.
    pub service: Jobs,
    /// Requests for another reading of the adapters.
    pub adapters: async_channel::Sender<()>,
    /// Requests to read the details of the adapters.
    pub adapter_details: async_channel::Sender<()>,
    /// Requests to read the current settings.
    pub captures: async_channel::Sender<capture::Request>,
    /// Requests to scan for Wi-Fi access points.
    pub wifi: async_channel::Sender<crate::gui::wifi::ScanRequest>,
    /// Requests about the WLAN profiles of Windows.
    pub wifi_profiles: async_channel::Sender<netmorph_ui::WifiRequest>,
    /// Programs of the console to run, and the way to stop them.
    pub console: ConsoleWorker,
    /// Scans and the vendor list of the network scanner.
    pub scanner: ScannerWorker,
    /// Requests to read the connections of the computer.
    pub connections: async_channel::Sender<()>,
}

/// A text field of the tab shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum InputKey {
    /// A field of the IPv4 or IPv6 cards.
    Ip(IpFamily, Field),
    /// A field of the further TCP/IP settings.
    Tcpip(TcpipField),
    /// A field of the settings of the driver and the network.
    Adapter(AdapterField),
    /// A field of a condition of the automatic activation.
    Condition(ConditionField),
}

/// The input fields of the tab shown, one per text field of the editor.
#[derive(Default)]
struct FieldInputs {
    /// Profile and generation of the editor the fields were filled from.
    filled_from: Option<(ItemId, u64)>,
    inputs: HashMap<InputKey, (Entity<InputState>, Subscription)>,
    /// The fields with several lines, such as the text of a script.
    textareas: HashMap<TcpipField, (Entity<TextareaState>, Subscription)>,
}

/// Time between two looks at what the service knows about new versions. It
/// looks for them by itself once a day, with the window closed as well.
const UPDATES_INTERVAL: Duration = Duration::from_secs(60 * 60);

/// What the main view reports to the tray.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainViewEvent {
    /// The user confirmed "Exit": the program ends.
    Quit,
    /// The user chose other actions for the tray icon.
    TrayActions {
        /// Action of a click.
        click: TrayAction,
        /// Action of a double click.
        double_click: TrayAction,
    },
    /// The user chose other options for the Wi-Fi adapters.
    WifiOptions(WifiOptions),
    /// The user switched the automatic activation on or off.
    Automation(bool),
    /// The user chose what an automatic activation tells.
    AutomationNotice(AutomationNotice),
}

/// View of the main window.
pub struct MainView {
    /// The window this view fills.
    window: AnyWindowHandle,
    state: MainWindowState,
    workers: Workers,
    adapter_requests: async_channel::Sender<()>,
    preferences_path: Option<PathBuf>,
    /// Cancels the running activation.
    cancel_activation: Option<async_channel::Sender<()>>,
    search_input: Entity<InputState>,
    name_input: Entity<InputState>,
    note_input: Entity<TextareaState>,
    subprofile_input: Entity<InputState>,
    /// Name of the group being renamed, shown in its row of the tree.
    group_name_input: Entity<InputState>,
    /// Focus of the tree, for its keys.
    tree_focus: FocusHandle,
    /// Where dragged items would be dropped, shown while dragging.
    drop_hint: Option<profiles::DropHint>,
    /// Folder of the last export, where the next file dialog opens.
    exchange_folder: Option<PathBuf>,
    fields: FieldInputs,
    /// Password fields of the network drives of the tab shown.
    drive_passwords: drives::DrivePasswords,
    focus_name: bool,
    focus_subprofile_name: bool,
    focus_group_name: bool,
    focus_search: bool,
    wifi_options: WifiOptions,
    /// Main switch of the automatic activation.
    automation_on: bool,
    /// What an automatic activation tells the user.
    automation_notice: AutomationNotice,
    tray_click: TrayAction,
    tray_double_click: TrayAction,
    autostart: AutostartState,
    autostart_command: Option<String>,
    /// Switch for the automatic activation before sign-in, kept by the
    /// service.
    before_sign_in: ServiceSwitch,
    encryption: ServiceSwitch,
    settings_error: Option<String>,
    /// Language chosen for the texts, `None` for that of Windows.
    language: Option<Language>,
    /// File with the notes about access points.
    notes_path: Option<PathBuf>,
    wifi_search_input: Entity<InputState>,
    wifi_description_input: Entity<InputState>,
    /// The access point the description field was filled for.
    wifi_described: Option<AccessPointKey>,
    /// Fields of the form for a WLAN profile.
    wifi_profile_name_input: Entity<InputState>,
    wifi_profile_ssid_input: Entity<InputState>,
    wifi_profile_key_input: Entity<InputState>,
    /// The form the fields were filled for.
    wifi_form_filled: Option<u64>,
    /// Fields of the form of the console.
    console_inputs: console::ConsoleInputs,
    /// Scroll position of the output of the console.
    console_scroll: UniformListScrollHandle,
    /// Fields of the form of the network scanner.
    scanner_inputs: scanner::ScannerInputs,
    /// Filter of the connection monitor.
    connections_filter: Entity<InputState>,
    /// Reads the connections again while their tab is shown.
    connections_watch: Option<Task<()>>,
    /// Fields of the dialog for the administrator password.
    password_inputs: administration::PasswordInputs,
    /// Reads the state of the administration mode while it is unlocked.
    administration_watch: Option<Task<()>>,
    /// The area of the last flush, to notice when an area is entered.
    shown_area: Area,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<MainViewEvent> for MainView {}

impl MainView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, workers: Workers) -> Self {
        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr!("main-window.search")));
        let name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr!("common.profile-name")));
        let subprofile_input = cx
            .new(|cx| InputState::new(window, cx).placeholder(tr!("main-window.subprofile-name")));
        let note_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 4)
                .placeholder(tr!("main-window.note"))
        });
        let group_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr!("main-window.group-name")));
        let wifi_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr!("main-window.search")));
        let wifi_description_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr!("common.description")));
        let wifi_profile_name_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("main-window.same-as-the-network-name"))
        });
        let wifi_profile_ssid_input = cx.new(|cx| InputState::new(window, cx));
        let wifi_profile_key_input = cx.new(|cx| InputState::new(window, cx).masked(true));
        let mut subscriptions = vec![
            cx.subscribe(
                &wifi_profile_name_input,
                |this, input, event: &InputEvent, cx| match event {
                    InputEvent::Change => {
                        let text = input.read(cx).value();
                        if let Some(form) = this.state.wifi_profiles_mut().form_mut() {
                            form.set_name(&text);
                        }
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => this.submit_wifi_form(cx),
                    _ => {}
                },
            ),
            cx.subscribe(
                &wifi_profile_ssid_input,
                |this, input, event: &InputEvent, cx| match event {
                    InputEvent::Change => {
                        let text = input.read(cx).value();
                        if let Some(form) = this.state.wifi_profiles_mut().form_mut() {
                            form.set_ssid(&text);
                        }
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => this.submit_wifi_form(cx),
                    _ => {}
                },
            ),
            cx.subscribe(
                &wifi_profile_key_input,
                |this, input, event: &InputEvent, cx| match event {
                    InputEvent::Change => {
                        let text = input.read(cx).unmask_value();
                        if let Some(form) = this.state.wifi_profiles_mut().form_mut() {
                            form.set_key(&text);
                        }
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => this.submit_wifi_form(cx),
                    _ => {}
                },
            ),
            cx.subscribe(&note_input, |this, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value();
                    if let Some(editor) = this.state.editor_mut() {
                        editor.set_note(&text);
                    }
                    cx.notify();
                }
            }),
            cx.subscribe_in(
                &group_name_input,
                window,
                |this, input, event: &InputEvent, window, cx| {
                    // Enter or leaving the field keeps the name, Escape in the
                    // tree drops it. After Enter the tree takes the keys again.
                    let enter = matches!(event, InputEvent::PressEnter { .. });
                    if (enter || matches!(event, InputEvent::Blur))
                        && this.state.renaming_group().is_some()
                    {
                        let text = input.read(cx).value();
                        this.state.rename_group(&text);
                        if enter {
                            this.tree_focus.focus(window, cx);
                        }
                        this.flush(cx);
                    }
                },
            ),
            cx.subscribe(&search_input, |this, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value();
                    this.state.set_search(&text);
                    cx.notify();
                }
            }),
            cx.subscribe(&wifi_search_input, |this, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value();
                    this.state.wifi_mut().set_search(&text);
                    cx.notify();
                }
            }),
            cx.subscribe(
                &wifi_description_input,
                |this, input, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        let text = input.read(cx).value();
                        this.set_wifi_description(&text, cx);
                    }
                },
            ),
            cx.subscribe(&name_input, |this, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value();
                    if let Some(editor) = this.state.editor_mut() {
                        editor.set_name(&text);
                    }
                    cx.notify();
                }
            }),
            cx.subscribe(&subprofile_input, |this, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value();
                    if let Some(editor) = this.state.editor_mut() {
                        editor.set_subprofile_name(&text);
                    }
                    cx.notify();
                }
            }),
            // Another client may have changed the profiles in the meantime.
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.reload_profiles(cx);
                }
            }),
        ];
        let (console_inputs, console_subscriptions) = console::inputs(window, cx);
        subscriptions.extend(console_subscriptions);
        let (scanner_inputs, scanner_subscriptions) = scanner::inputs(window, cx);
        subscriptions.extend(scanner_subscriptions);
        let (connections_filter, filter_subscription) = connections::filter_input(window, cx);
        subscriptions.push(filter_subscription);
        let (password_inputs, password_subscriptions) = administration::inputs(window, cx);
        subscriptions.extend(password_subscriptions);
        let preferences_path = netmorph_platform::preferences_path()
            .inspect_err(|error| {
                eprintln!(
                    "netmorph-app: {}",
                    tr!("main-window.no-preferences-file", error)
                )
            })
            .ok();
        let preferences = preferences_path
            .as_deref()
            .map(UserPreferences::load)
            .unwrap_or_default();
        let close_on_success = preferences.close_activation_on_success;
        let (tray_click, tray_double_click) =
            (preferences.tray_click, preferences.tray_double_click);
        let wifi_options = preferences.wifi;
        let automation_on = preferences.automation;
        let automation_notice = preferences.automation_notice;
        let language = preferences.language;
        let sort = preferences
            .profile_sort
            .as_deref()
            .and_then(SortOrder::from_name)
            .unwrap_or_default();
        let collapsed = preferences.collapsed_groups.clone();
        let updates = UpdateInfo::new(
            preferences.notified_update.clone(),
            netmorph_platform::utc_offset_minutes(),
        );
        let favorites = preferences.scanner_favorites.clone();
        let notes_path = netmorph_platform::wifi::notes_path()
            .inspect_err(|error| {
                eprintln!("netmorph-app: {}", tr!("main-window.no-notes-file", error))
            })
            .ok();
        let notes = notes_path.as_deref().map(Notes::load).unwrap_or_default();
        let state = MainWindowState::new(
            AdapterList::new(preferences).with_utc_offset(netmorph_platform::utc_offset_minutes()),
            LogView::new(netmorph_platform::utc_offset_minutes()),
        )
        .with_wifi_notes(notes)
        .with_close_on_success(close_on_success)
        .with_tree_view(sort, collapsed)
        .with_scanner_favorites(favorites)
        .with_updates(updates);
        Self::watch_updates(cx);
        Self {
            window: window.window_handle(),
            state,
            adapter_requests: workers.adapters.clone(),
            workers,
            preferences_path,
            cancel_activation: None,
            search_input,
            name_input,
            note_input,
            subprofile_input,
            group_name_input,
            tree_focus: cx.focus_handle(),
            drop_hint: None,
            exchange_folder: None,
            fields: FieldInputs::default(),
            drive_passwords: drives::DrivePasswords::default(),
            focus_name: false,
            focus_subprofile_name: false,
            focus_group_name: false,
            focus_search: false,
            wifi_options,
            automation_on,
            automation_notice,
            tray_click,
            tray_double_click,
            autostart: AutostartState::Off,
            autostart_command: Self::autostart_command(),
            before_sign_in: ServiceSwitch::default(),
            encryption: ServiceSwitch::default(),
            settings_error: None,
            language,
            notes_path,
            wifi_search_input,
            wifi_description_input,
            wifi_described: None,
            wifi_profile_name_input,
            wifi_profile_ssid_input,
            wifi_profile_key_input,
            wifi_form_filled: None,
            console_inputs,
            console_scroll: UniformListScrollHandle::new(),
            scanner_inputs,
            connections_filter,
            connections_watch: None,
            password_inputs,
            administration_watch: None,
            shown_area: Area::default(),
            _subscriptions: subscriptions,
        }
    }

    /// Asks the service about new versions once an hour.
    fn watch_updates(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(UPDATES_INTERVAL).await;
                let sent = this.update(cx, |this, _| {
                    this.workers.service.send(Job::LoadUpdates);
                });
                if sent.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// Gives every field the placeholder in the language of now. Those of the
    /// editor are created anew when the window is drawn.
    fn refresh_placeholders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.fields.filled_from = None;
        let fields = [
            (&self.search_input, tr!("main-window.search")),
            (&self.name_input, tr!("common.profile-name")),
            (&self.subprofile_input, tr!("main-window.subprofile-name")),
            (&self.group_name_input, tr!("main-window.group-name")),
            (&self.wifi_search_input, tr!("main-window.search")),
            (&self.wifi_description_input, tr!("common.description")),
            (
                &self.wifi_profile_name_input,
                tr!("main-window.same-as-the-network-name"),
            ),
            (
                &self.connections_filter,
                tr!("connections.filter-by-process-pid-address"),
            ),
        ]
        .into_iter()
        .chain(self.password_inputs.placeholders())
        .chain(
            self.drive_passwords
                .inputs
                .values()
                .map(|input| (input, tr!("common.password"))),
        )
        .chain(
            self.console_inputs
                .iter()
                .map(|(field, input)| (input, field.placeholder())),
        )
        .chain(
            self.scanner_inputs
                .iter()
                .map(|(field, input)| (input, field.placeholder())),
        );
        for (input, placeholder) in fields {
            input.update(cx, |input, cx| {
                input.set_placeholder(placeholder, window, cx);
            });
        }
        self.note_input.update(cx, |input, cx| {
            input.set_placeholder(tr!("main-window.note"), window, cx);
        });
    }

    /// The state behind the window.
    pub fn state(&self) -> &MainWindowState {
        &self.state
    }

    /// Activates a profile chosen in the tray menu. Returns whether it
    /// starts.
    pub fn activate_from_tray(&mut self, id: ItemId, cx: &mut Context<Self>) -> bool {
        let started = self.state.activate_profile(id);
        self.flush(cx);
        started
    }

    /// Activates the profile the automation chose. Returns why it cannot
    /// start now.
    pub fn activate_automatically(
        &mut self,
        id: ItemId,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let result = self.state.activate_automatically(id);
        self.flush(cx);
        result
    }

    /// Closes the dialog of an activation that has ended; the status line
    /// keeps its result.
    pub fn close_finished_activation(&mut self, cx: &mut Context<Self>) {
        self.state.close_activation();
        self.flush(cx);
    }

    /// Asks for another reading of the network adapters.
    pub fn read_adapters(&self) {
        let _ = self.adapter_requests.try_send(());
    }

    /// Switches the automatic activation on or off and saves the choice.
    /// Asks for the administrator password first if the settings are
    /// protected.
    pub fn set_automation(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.settings_locked(cx) {
            return;
        }
        self.automation_on = on;
        self.settings_error = self
            .change_preferences(|preferences| preferences.automation = on)
            .err()
            .map(|error| tr!("common.the-setting-was-not-saved", error));
        // The switch works for this run of the app even if it is not saved.
        cx.emit(MainViewEvent::Automation(on));
        cx.notify();
    }

    /// Shows what the automation knows and does now in the area
    /// "Automation".
    pub fn set_automation_overview(
        &mut self,
        overview: AutomationOverview,
        cx: &mut Context<Self>,
    ) {
        if self.state.automation_mut().set_overview(overview) {
            cx.notify();
        }
    }

    /// Adds lines to the log shown in the area "Automation", the oldest
    /// first.
    pub fn add_automation_log(&mut self, entries: &[LogEntry], cx: &mut Context<Self>) {
        self.state.automation_mut().add_log(entries);
        if self.state.area() == Area::Automation {
            cx.notify();
        }
    }

    /// Reads the profiles again, for the tray menu and the window.
    pub fn reload_profiles(&mut self, cx: &mut Context<Self>) {
        self.state.reload_profiles();
        self.flush(cx);
    }

    /// "Exit" in the tray menu. Returns whether the window asks first.
    pub fn request_quit(&mut self, cx: &mut Context<Self>) -> bool {
        self.state.request_quit();
        self.flush(cx);
        self.state.waits_for_answer()
    }

    /// Shows an area, e.g. "Settings" from the tray menu.
    pub fn show_area(&mut self, area: Area, cx: &mut Context<Self>) {
        self.request_area(area, cx);
    }

    /// Carries out the effects of the last change of the state and redraws.
    fn flush(&mut self, cx: &mut Context<Self>) {
        for effect in self.state.take_effects() {
            let job = match effect {
                Effect::LoadProfiles => {
                    self.workers.service.send(Job::LoadAdministration);
                    self.workers.service.send(Job::LoadUpdates);
                    Job::LoadProfiles
                }
                Effect::Administration(request) => Job::Administration(request),
                Effect::SaveProfile(profile) => Job::Save(profile),
                Effect::ChangeTree(change) => Job::Change(change),
                Effect::WriteClipboard(text) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    continue;
                }
                Effect::ExportFile { text, done } => {
                    self.export_to_file(
                        text,
                        done,
                        netmorph_core::exchange::DEFAULT_FILE_NAME,
                        exchange::EXTENSION,
                        cx,
                    );
                    continue;
                }
                Effect::ChooseImportFile => {
                    self.import_from_file(cx);
                    continue;
                }
                Effect::SaveTreeView { sort, collapsed } => {
                    if let Err(error) = self.change_preferences(|preferences| {
                        preferences.profile_sort =
                            (sort != SortOrder::Manual).then(|| sort.name().to_owned());
                        preferences.collapsed_groups = collapsed;
                    }) {
                        eprintln!(
                            "netmorph-app: {}",
                            tr!("common.cannot-save-the-preferences", error)
                        );
                    }
                    continue;
                }
                Effect::FocusGroupName => {
                    self.focus_group_name = true;
                    continue;
                }
                Effect::Activate(id) => {
                    let (sender, cancel) = async_channel::bounded(1);
                    self.cancel_activation = Some(sender);
                    Job::Activate { id, cancel }
                }
                Effect::CancelActivation => {
                    if let Some(cancel) = &self.cancel_activation {
                        let _ = cancel.try_send(());
                    }
                    continue;
                }
                Effect::LoadActivationLog(id) => Job::LoadActivationLog(id),
                Effect::CloseActivationLater(run) => {
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(AUTO_CLOSE_DELAY_MS))
                            .await;
                        let _ = this.update(cx, |view, cx| {
                            view.state.activation_auto_close(run);
                            view.flush(cx);
                        });
                    })
                    .detach();
                    continue;
                }
                Effect::SaveCloseOnSuccess(close) => {
                    if let Err(error) = self.change_preferences(|preferences| {
                        preferences.close_activation_on_success = close;
                    }) {
                        eprintln!(
                            "netmorph-app: {}",
                            tr!("common.cannot-save-the-preferences", error)
                        );
                    }
                    continue;
                }
                Effect::LoadLog => Job::LoadLog,
                Effect::CheckService => Job::Check,
                Effect::CheckForUpdates => Job::CheckForUpdates,
                Effect::SaveUpdateCheck(on) => Job::SaveUpdateCheck(on),
                Effect::InstallUpdate(version) => Job::InstallUpdate(version),
                Effect::SaveNotifiedUpdate(version) => {
                    if let Err(error) = self.change_preferences(|preferences| {
                        preferences.notified_update = Some(version);
                    }) {
                        eprintln!(
                            "netmorph-app: {}",
                            tr!("common.cannot-save-the-preferences", error)
                        );
                    }
                    continue;
                }
                Effect::ReadCurrent(adapter) => {
                    let _ = self
                        .workers
                        .captures
                        .try_send(capture::Request::Current(adapter));
                    continue;
                }
                Effect::ReadDriver(adapter) => {
                    let _ = self
                        .workers
                        .captures
                        .try_send(capture::Request::Driver(adapter));
                    continue;
                }
                Effect::CaptureProfile(name) => {
                    let hidden = self.state.adapters().hidden().clone();
                    let _ = self
                        .workers
                        .captures
                        .try_send(capture::Request::Profile { name, hidden });
                    continue;
                }
                Effect::Notify(notice) => {
                    super::notify(notice, cx);
                    continue;
                }
                Effect::FocusName => {
                    self.focus_name = true;
                    continue;
                }
                Effect::FocusSubprofileName => {
                    self.focus_subprofile_name = true;
                    continue;
                }
                Effect::Quit => {
                    cx.emit(MainViewEvent::Quit);
                    continue;
                }
            };
            self.workers.service.send(job);
        }
        // The start with Windows can change in Windows; it is read whenever
        // the area is entered.
        if self.state.area() != self.shown_area {
            self.shown_area = self.state.area();
            match self.shown_area {
                // The setting of the service can change from another
                // session or the command line.
                Area::Settings => {
                    self.read_autostart();
                    self.workers.service.send(Job::LoadBeforeSignIn);
                    self.workers.service.send(Job::LoadEncryption);
                    self.workers.service.send(Job::LoadAdministration);
                    self.workers.service.send(Job::LoadUpdates);
                }
                // The details are read only while they can be seen.
                Area::Adapters => {
                    let _ = self.workers.adapter_details.try_send(());
                }
                // The access points change all the time; every visit scans.
                Area::WiFi => {
                    self.scan_wifi(cx);
                    self.load_wifi_profiles(cx);
                }
                Area::Tools => self.tools_tab_entered(cx),
                _ => {}
            }
        }
        cx.notify();
    }

    /// Takes an answer of the service thread.
    pub fn service_reply(&mut self, reply: Reply, cx: &mut Context<Self>) {
        match reply {
            Reply::Status(status) => self.state.set_service(status),
            Reply::Profiles(result) => self.state.profiles_loaded(result),
            Reply::Saved(result) => self.state.profile_saved(result),
            Reply::Changed(result) => self.state.tree_changed(result),
            Reply::Event(event) => self.state.activation_event(&event),
            Reply::Activated(result) => {
                self.cancel_activation = None;
                self.state.activation_finished(result);
            }
            Reply::Log(result) => self.state.log_loaded(result),
            Reply::ActivationLog(id, result) => self.state.activation_log_loaded(&id, result),
            Reply::BeforeSignIn(result) => self.before_sign_in.loaded(result),
            Reply::BeforeSignInSaved(result) => {
                // The service may have refused because the administration
                // mode is locked again.
                if result.is_err() {
                    self.workers.service.send(Job::LoadAdministration);
                }
                self.before_sign_in.saved(result);
            }
            Reply::Encryption(result) => self.encryption.loaded(result),
            Reply::EncryptionSaved(result) => {
                if result.is_err() {
                    self.workers.service.send(Job::LoadAdministration);
                }
                self.encryption.saved(result);
            }
            Reply::Administration(result) => {
                self.state.administration_loaded(result);
                self.watch_administration(cx);
            }
            Reply::AdministrationChanged(result) => {
                self.state.administration_changed(result);
                self.watch_administration(cx);
            }
            Reply::Updates(result) => self.state.updates_loaded(result),
            Reply::UpdatesChecked(result) => self.state.updates_checked(result),
            Reply::UpdateCheckSaved(result) => {
                if result.is_err() {
                    self.workers.service.send(Job::LoadAdministration);
                }
                self.state.update_check_saved(result);
            }
            Reply::UpdateStarted(result) => self.state.update_started(result),
            Reply::Protected(effect, refusal) => {
                if matches!(effect, Effect::Activate(_)) {
                    self.cancel_activation = None;
                }
                self.state.password_needed(effect, refusal);
            }
        }
        self.flush(cx);
    }

    /// Shows a new reading of the network adapters.
    pub fn set_adapters(&mut self, result: AdapterResult, cx: &mut Context<Self>) {
        self.state.adapters_mut().set_adapters(result);
        // A changed adapter has other details, too.
        if self.shown_area == Area::Adapters {
            let _ = self.workers.adapter_details.try_send(());
        }
        cx.notify();
    }

    /// Takes the details of the adapters that were read.
    pub fn set_adapter_details(&mut self, result: DetailsResult, cx: &mut Context<Self>) {
        self.state.adapters_mut().set_details(result);
        if self.shown_area == Area::Adapters {
            cx.notify();
        }
    }

    /// Takes the current settings that were read.
    pub fn captured(&mut self, captured: Captured, cx: &mut Context<Self>) {
        match captured {
            Captured::Current(captures) => self.state.current_read(captures),
            Captured::Profile(result) => self.state.profile_captured(result),
            Captured::Driver(adapter, result) => self.state.driver_read(&adapter, result),
        }
        self.flush(cx);
    }

    /// Changes the preferences file: reads it again, changes one value and
    /// saves it, so that values changed elsewhere in the meantime stay.
    pub(super) fn change_preferences(
        &self,
        change: impl FnOnce(&mut UserPreferences),
    ) -> Result<(), String> {
        let path = self
            .preferences_path
            .as_deref()
            .ok_or_else(|| tr!("common.the-folder-for-user-data").to_owned())?;
        let mut preferences = UserPreferences::load(path);
        change(&mut preferences);
        preferences.save(path).map_err(|error| error.to_string())
    }

    fn service_action(&mut self, action: ServiceAction, cx: &mut Context<Self>) {
        if let Some(action) = self.state.service_action(action) {
            let job = match action {
                ServiceAction::Start => Job::Start,
                ServiceAction::Retry => Job::Check,
            };
            self.workers.service.send(job);
        }
        cx.notify();
    }

    fn request_area(&mut self, area: Area, cx: &mut Context<Self>) {
        self.state.request_area(area);
        self.flush(cx);
    }

    /// What closing the window does.
    pub fn close_action(&self) -> CloseAction {
        self.state.close_action()
    }

    /// Keeps the input fields in step with the editor: refills them when the
    /// editor shows another profile or its fields were replaced, adds fields
    /// for new rows and drops those of removed rows.
    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Keys such as Ctrl+F need a focused element; without one the tree
        // takes them.
        if window.focused(cx).is_none() && self.state.area() == Area::Profiles {
            self.tree_focus.focus(window, cx);
        }
        if self.focus_group_name {
            self.focus_group_name = false;
            if let Some(group) = self
                .state
                .renaming_group()
                .and_then(|id| self.state.profiles().find_group(id))
            {
                let name = group.name.clone();
                self.group_name_input.update(cx, |input, cx| {
                    input.set_value(name, window, cx);
                    input.focus(window, cx);
                });
            }
        }
        if self.focus_search {
            self.focus_search = false;
            self.search_input
                .update(cx, |input, cx| input.focus(window, cx));
        }
        self.sync_password_inputs(window, cx);
        self.sync_wifi_description(window, cx);
        self.sync_wifi_form(window, cx);
        let Some(editor) = self.state.editor() else {
            self.fields = FieldInputs::default();
            self.drive_passwords.clear();
            return;
        };
        let filled_from = (editor.id(), editor.generation());
        let refill = self.fields.filled_from != Some(filled_from);
        let name = editor.name().to_owned();
        let note = editor.note().to_owned();
        let subprofile_name = editor.subprofile_name().to_owned();
        let wanted: Vec<_> = IpFamily::ALL
            .into_iter()
            .flat_map(|family| editor::form_fields(editor.form(family)))
            .map(|((family, field), text, placeholder)| {
                (InputKey::Ip(family, field), text, placeholder)
            })
            .chain(driver::adapter_fields(editor.adapter_form()))
            .chain(editor::tcpip_fields(editor.tcpip()))
            .chain(automation::condition_fields(editor.automation()))
            .collect();
        let drive_keys: Vec<_> = editor.tcpip().drives().iter().map(|row| row.key).collect();
        if refill {
            self.drive_passwords.clear();
            self.fields.inputs.clear();
            self.fields.textareas.clear();
            self.fields.filled_from = Some(filled_from);
            self.name_input
                .update(cx, |input, cx| input.set_value(name, window, cx));
            self.note_input
                .update(cx, |input, cx| input.set_value(note, window, cx));
            self.subprofile_input.update(cx, |input, cx| {
                input.set_value(subprofile_name, window, cx);
            });
        }
        self.fields
            .inputs
            .retain(|field, _| wanted.iter().any(|(wanted, ..)| wanted == field));
        for (field, value, placeholder) in wanted {
            if let InputKey::Tcpip(tcpip_field @ TcpipField::Run(run_field)) = field
                && run_field.is_multiline()
            {
                self.sync_textarea(tcpip_field, value, placeholder, window, cx);
                continue;
            }
            if self.fields.inputs.contains_key(&field) {
                continue;
            }
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value)
            });
            let subscription = cx.subscribe(&input, move |this, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value();
                    if let Some(editor) = this.state.editor_mut() {
                        match field {
                            InputKey::Ip(family, form_field) => {
                                editor.form_mut(family).set_value(form_field, &text);
                            }
                            InputKey::Tcpip(tcpip_field) => {
                                editor.tcpip_mut().set_value(tcpip_field, &text);
                            }
                            InputKey::Adapter(adapter_field) => {
                                editor.adapter_form_mut().set_value(adapter_field, &text);
                            }
                            InputKey::Condition(condition_field) => {
                                editor.automation_mut().set_value(condition_field, &text);
                            }
                        }
                    }
                    cx.notify();
                }
            });
            self.fields.inputs.insert(field, (input, subscription));
        }
        self.sync_drive_passwords(&drive_keys, window, cx);
        if self.focus_name {
            self.focus_name = false;
            self.name_input
                .update(cx, |input, cx| input.focus(window, cx));
        }
        if self.focus_subprofile_name {
            self.focus_subprofile_name = false;
            self.subprofile_input.update(cx, |input, cx| {
                input.focus(window, cx);
            });
        }
    }

    fn input(&self, family: IpFamily, field: Field) -> Option<&Entity<InputState>> {
        self.fields
            .inputs
            .get(&InputKey::Ip(family, field))
            .map(|(input, _)| input)
    }

    /// Keeps the field with several lines of a text field of the editor.
    fn sync_textarea(
        &mut self,
        field: TcpipField,
        value: String,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.fields.textareas.contains_key(&field) {
            return;
        }
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(6, 16)
                .placeholder(placeholder)
        });
        input.update(cx, |input, cx| input.set_value(value, window, cx));
        let subscription = cx.subscribe(&input, move |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let text = input.read(cx).value();
                if let Some(editor) = this.state.editor_mut() {
                    editor.tcpip_mut().set_value(field, &text);
                }
                cx.notify();
            }
        });
        self.fields.textareas.insert(field, (input, subscription));
    }

    fn tcpip_textarea(&self, field: TcpipField) -> Option<&Entity<TextareaState>> {
        self.fields.textareas.get(&field).map(|(input, _)| input)
    }

    fn tcpip_input(&self, field: TcpipField) -> Option<&Entity<InputState>> {
        self.fields
            .inputs
            .get(&InputKey::Tcpip(field))
            .map(|(input, _)| input)
    }

    fn adapter_input(&self, field: AdapterField) -> Option<&Entity<InputState>> {
        self.fields
            .inputs
            .get(&InputKey::Adapter(field))
            .map(|(input, _)| input)
    }
}

impl Render for MainView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_inputs(window, cx);
        let content = match self.state.area() {
            Area::Profiles => self.render_profiles_area(window, cx),
            Area::WiFi => self.render_wifi(cx),
            Area::Adapters => self.render_adapters(cx),
            Area::Automation => self.render_automation_overview(cx),
            Area::Tools => self.render_tools(cx),
            Area::Settings => self.render_settings(cx),
        };
        // Dialogs cover the body only, so that the window can be moved and
        // closed while one is open.
        let body = v_flex()
            .relative()
            .flex_1()
            .w_full()
            .min_h_0()
            .children(self.render_service_hint(cx))
            .children(self.render_update_hint(cx))
            .child(
                h_flex()
                    .flex_1()
                    .w_full()
                    .min_h_0()
                    .child(self.render_area_bar(cx))
                    .child(content),
            )
            .child(self.render_status_bar(cx))
            .children(self.render_activation(cx))
            .children(self.render_import(cx))
            .children(self.render_question(cx))
            .children(self.render_password_dialog(cx));
        let theme = cx.theme();
        v_flex()
            .size_full()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                let keystroke = &event.keystroke;
                if keystroke.key == "f"
                    && keystroke.modifiers.control
                    && this.state.area() == Area::Profiles
                {
                    this.focus_search = true;
                    cx.notify();
                }
            }))
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(self.render_title_bar(cx))
            .child(body)
    }
}
