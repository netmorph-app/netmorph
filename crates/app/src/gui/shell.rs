// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Everything around the main window: tray icon, network info window,
//! activation window at the tray, the automatic activation with its
//! countdown window and the end of the program.
//!
//! The shell follows the main view: whenever it changes, menu, tooltip and
//! icon of the tray are set anew. Clicks and menu entries arrive as
//! [`Input`]s. A menu opened by a left click is shown by the caller after
//! the update, see [`Shell::handle`].

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, Render, Subscription, Window,
    WindowBounds, WindowKind, WindowOptions,
};
use netmorph_core::adapter::{AdapterId, NetworkAdapter};
use netmorph_core::condition::{Needs, Observed};
use netmorph_core::log::{self, Level, LogEntry, LogQuery, Logger};
use netmorph_core::preferences::{TrayAction, UserPreferences};
use netmorph_core::wifi_options::lan_connected;
use netmorph_core::windows_pages::WindowsPage;
use netmorph_i18n::tr;
use netmorph_protocol::message::ActivationReport;
use netmorph_ui::{
    AppCommand, Area, AutomationInputs, AutomationRunner, AutomationStep, ClickResult,
    InfoWindowState, MAX_LOG_ROWS, MainWindowState, NetworkInfo, Notice, TrayClicks, WifiMenu,
    WifiTarget, windows_pages_label, with_automation, with_wifi,
};
use tray_icon::TrayIcon;

use super::Input;
use super::activation_window::{self, ActivationView};
use super::addresses::AddressResult;
use super::conditions_watch;
use super::countdown_window::{self, CountdownEvent, CountdownView};
use super::info_window::{InfoEvent, InfoView};
use super::main_view::{MainView, MainViewEvent, main_activation_panel};
use super::placement;
use super::tray::Tray;
use super::wifi_watch::{WatchReply, WatchRequest};
use super::window_visibility;

/// Most of the work area a window at the tray takes in height.
const MAX_HEIGHT: f32 = 0.8;

/// Time between two checks of the conditions of the automation.
const AUTOMATION_TICK: Duration = Duration::from_secs(1);

/// Category of the entries in the log of the automation.
const AUTOMATION: &str = "automation";

/// What the main window knows for the automation, with what was read for
/// the conditions.
fn automation_inputs<'a>(
    state: &'a MainWindowState,
    observed: &'a Observed,
    user: Option<&'a str>,
) -> AutomationInputs<'a> {
    let adapters = state.adapters();
    AutomationInputs {
        document: state.profiles().document(),
        adapters: adapters.is_loaded().then(|| adapters.adapters()),
        hidden: adapters.hidden(),
        observed,
        time: netmorph_platform::conditions::local_time(),
        user,
        busy: state.activation().is_some_and(|dialog| dialog.is_running()),
    }
}

/// A window of the shell besides the main window. GPUI opens it after the
/// update that asks for it, so it may be unwanted again before it is open;
/// then it closes at once.
enum Popup<T> {
    Closed,
    Opening,
    Open(T),
}

impl<T> Popup<T> {
    fn is_closed(&self) -> bool {
        matches!(self, Self::Closed)
    }

    fn is_opening(&self) -> bool {
        matches!(self, Self::Opening)
    }

    fn open(&self) -> Option<&T> {
        match self {
            Self::Open(window) => Some(window),
            Self::Closed | Self::Opening => None,
        }
    }

    /// Marks the window as closed and returns it if it was open.
    fn close(&mut self) -> Option<T> {
        match std::mem::replace(self, Self::Closed) {
            Self::Open(window) => Some(window),
            Self::Closed | Self::Opening => None,
        }
    }
}

/// What [`gpui_kit::open_window`] results in.
type Opened<V> = gpui_kit::Result<(AnyWindowHandle, Entity<V>)>;

/// Opens a window and hands it to `opened`.
fn open_popup<V: Render>(
    options: WindowOptions,
    cx: &mut Context<Shell>,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
    opened: impl FnOnce(&mut Shell, Opened<V>, &mut Context<Shell>) + 'static,
) {
    let window = gpui_kit::open_window(options, cx, build);
    cx.spawn(async move |this, cx| {
        let window = window.await;
        let _ = this.update(cx, |this, cx| opened(this, window, cx));
    })
    .detach();
}

fn remove_window(handle: AnyWindowHandle, cx: &mut App) {
    let _ = handle.update(cx, |_, window, _| window.remove_window());
}

/// The parts of the program around the main window.
pub struct Shell {
    main_window: AnyWindowHandle,
    main: Entity<MainView>,
    tray: Option<Tray>,
    clicks: TrayClicks,
    info_state: InfoWindowState,
    info_window: Popup<(AnyWindowHandle, Entity<InfoView>, Subscription)>,
    activation_window: Popup<AnyWindowHandle>,
    addresses: Option<AddressResult>,
    address_requests: mpsc::Sender<()>,
    wifi_requests: mpsc::Sender<WatchRequest>,
    /// The submenu "Wi-Fi" of the tray menu.
    wifi_menu: WifiMenu,
    /// Whether a LAN adapter is connected, as told to the Wi-Fi thread.
    lan: Option<bool>,
    /// The automatic activation of profiles.
    automation: AutomationRunner,
    /// Its log, opened with the first entry.
    automation_log: Option<Logger>,
    /// The window that counts down before an automatic activation.
    countdown_window: Popup<(AnyWindowHandle, Entity<CountdownView>, Subscription)>,
    /// How the activation the automation started ended, until the next
    /// check takes it.
    automation_result: Option<Result<ActivationReport, String>>,
    /// Tells the threads that read for the conditions what to read.
    condition_requests: conditions_watch::Requests,
    /// What the conditions of the profiles need, as told to the threads.
    needs: Needs,
    /// What the threads read.
    observed: Observed,
    /// The user of the app, for conditions on the user.
    user: Option<String>,
    adapters: Vec<NetworkAdapter>,
    hidden: BTreeSet<AdapterId>,
    preferences_path: Option<PathBuf>,
    started: Instant,
    /// Whether the main window asked for the administrator password at the
    /// last change.
    password_asked: bool,
    _subscriptions: Vec<Subscription>,
}

impl Shell {
    pub fn new(
        main_window: AnyWindowHandle,
        main: Entity<MainView>,
        tray: Option<Tray>,
        address_requests: mpsc::Sender<()>,
        wifi_requests: mpsc::Sender<WatchRequest>,
        condition_requests: conditions_watch::Requests,
        cx: &mut Context<Self>,
    ) -> Self {
        let preferences_path = netmorph_platform::preferences_path().ok();
        let preferences = preferences_path
            .as_deref()
            .map(UserPreferences::load)
            .unwrap_or_default();
        let _ = wifi_requests.send(WatchRequest::Options(preferences.wifi));
        let subscriptions = vec![
            cx.observe(&main, |this, _, cx| this.refresh(cx)),
            cx.subscribe(&main, |this, _, event: &MainViewEvent, cx| {
                this.main_view_event(*event, cx);
            }),
            // GPUI quits on its own when Windows ends the session or Setup
            // closes the app through the Restart Manager (WM_ENDSESSION).
            // Removing the icon keeps it from lingering in the taskbar.
            cx.on_app_quit(|this, _| {
                this.tray = None;
                this.close_automation_log();
                std::future::ready(())
            }),
        ];
        let mut shell = Self {
            main_window,
            main,
            tray,
            clicks: TrayClicks::new(
                preferences.tray_click,
                preferences.tray_double_click,
                double_click_ms(),
            ),
            info_state: InfoWindowState::new(preferences.keep_network_info_open),
            info_window: Popup::Closed,
            activation_window: Popup::Closed,
            addresses: None,
            address_requests,
            wifi_requests,
            wifi_menu: WifiMenu::default(),
            lan: None,
            automation: AutomationRunner::default(),
            automation_log: None,
            countdown_window: Popup::Closed,
            automation_result: None,
            condition_requests,
            needs: Needs::default(),
            observed: Observed::default(),
            user: netmorph_platform::conditions::user_name()
                .inspect_err(|error| {
                    eprintln!("netmorph-app: {}", tr!("app.cannot-read-the-user", error))
                })
                .ok(),
            adapters: Vec::new(),
            hidden: BTreeSet::new(),
            preferences_path,
            started: Instant::now(),
            password_asked: false,
            _subscriptions: subscriptions,
        };
        shell.automation.set_notice(preferences.automation_notice);
        shell.show_earlier_log(cx);
        if preferences.automation {
            shell.automation.set_on(true);
            shell.log_automation(
                Level::Info,
                tr!("app.netmorph-started-automatic-activation-is"),
                cx,
            );
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(AUTOMATION_TICK).await;
                if this
                    .update(cx, |this, cx| this.automation_tick(cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        shell.refresh(cx);
        shell
    }

    /// A handle of the tray icon to open its menu after an update.
    pub fn tray_handle(&self) -> Option<TrayIcon> {
        self.tray.as_ref().map(Tray::handle)
    }

    fn now(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// Handles a menu entry, a click or another input. Returns whether the
    /// caller opens the tray menu: it runs a message loop of its own and
    /// must not open within an update.
    pub fn handle(&mut self, input: Input, cx: &mut Context<Self>) -> bool {
        match input {
            Input::Command(command) => {
                self.command(command, cx);
                false
            }
            Input::Tray(event) => {
                let result = self.clicks.handle(event, self.now());
                self.click_result(result, cx)
            }
            Input::Hover => {
                self.main.update(cx, |main, cx| main.reload_profiles(cx));
                let _ = self.address_requests.send(());
                let _ = self.wifi_requests.send(WatchRequest::Refresh);
                false
            }
        }
    }

    fn command(&mut self, command: AppCommand, cx: &mut Context<Self>) {
        match command {
            AppCommand::ShowWindow => self.show_main(cx),
            AppCommand::ShowSettings => {
                self.main
                    .update(cx, |main, cx| main.show_area(Area::Settings, cx));
                self.show_main(cx);
            }
            AppCommand::ToggleNetworkInfo => {
                if self.info_state.toggle(None) {
                    self.open_info(cx);
                } else {
                    self.close_info(cx);
                }
            }
            AppCommand::OpenWindowsPage(page) => Self::open_windows_page(page, cx),
            AppCommand::Activate(id) => self.activate(id, cx),
            AppCommand::ConnectWifi(_) | AppCommand::DisconnectWifi(_) => {
                self.quick_wifi(command, cx);
            }
            AppCommand::ToggleAutomation => {
                // The main view saves the choice and reports it back.
                let on = !self.automation.is_on();
                self.main.update(cx, |main, cx| main.set_automation(on, cx));
            }
            AppCommand::Quit => {
                let asks = self.main.update(cx, |main, cx| main.request_quit(cx));
                if asks {
                    self.show_main(cx);
                }
            }
        }
    }

    /// An entry of the submenu "Windows settings": a notification reports
    /// a page that did not open.
    fn open_windows_page(page: WindowsPage, cx: &mut Context<Self>) {
        let opened = super::open_windows_page(page, cx);
        cx.spawn(async move |_, cx| {
            if let Err(text) = opened.await {
                cx.update(|cx| {
                    super::notify(
                        Notice {
                            tag: "windows-settings".to_owned(),
                            title: windows_pages_label().to_owned(),
                            body: text,
                        },
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    /// Carries out what a click asks for. Returns whether the menu opens.
    fn click_result(&mut self, result: ClickResult, cx: &mut Context<Self>) -> bool {
        match result {
            ClickResult::None => false,
            ClickResult::Run { action, down_at } => match action {
                TrayAction::NetworkInfo => {
                    if self.info_state.toggle(down_at) {
                        self.open_info(cx);
                    } else {
                        self.close_info(cx);
                    }
                    false
                }
                TrayAction::MainWindow => {
                    self.show_main(cx);
                    false
                }
                TrayAction::ProfileMenu => true,
                TrayAction::Nothing => false,
            },
            ClickResult::Wait(token) => {
                let wait = Duration::from_millis(self.clicks_wait());
                let tray = self.tray_handle();
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(wait).await;
                    let open_menu = this
                        .update(cx, |this, cx| {
                            let result = this.clicks.click_due(token);
                            this.click_result(result, cx)
                        })
                        .unwrap_or(false);
                    // Outside the update: the menu runs a message loop.
                    if open_menu && let Some(tray) = tray {
                        tray.show_menu();
                    }
                })
                .detach();
                false
            }
        }
    }

    fn clicks_wait(&self) -> u64 {
        double_click_ms()
    }

    fn main_visible(&self, cx: &mut App) -> bool {
        self.main_window
            .update(cx, |_, window, _| window_visibility::is_visible(window))
            .unwrap_or(false)
    }

    /// Shows the main window with the profiles as they are now. Windows may
    /// refuse to activate it, so they are read here as well.
    fn show_main(&mut self, cx: &mut Context<Self>) {
        self.main.update(cx, |main, cx| main.reload_profiles(cx));
        let _ = self
            .main_window
            .update(cx, |_, window, _| window_visibility::show(window));
    }

    /// Activates a profile from the tray menu. The dialog shows in the main
    /// window if it is open, otherwise in a window at the icon.
    fn activate(&mut self, id: netmorph_core::profile::ItemId, cx: &mut Context<Self>) {
        let started = self
            .main
            .update(cx, |main, cx| main.activate_from_tray(id, cx));
        if !started {
            // A question in the main window waits for an answer.
            if self.main.read(cx).state().waits_for_answer() {
                self.show_main(cx);
            }
            return;
        }
        if self.main_visible(cx) {
            self.show_main(cx);
        } else {
            self.open_activation_window(cx);
        }
    }

    fn open_activation_window(&mut self, cx: &mut Context<Self>) {
        if !self.activation_window.is_closed() {
            return;
        }
        let anchor = self.tray.as_ref().and_then(Tray::rect);
        let Some(place) = placement::near_tray(anchor, activation_window::SIZE, MAX_HEIGHT) else {
            self.show_main(cx);
            return;
        };
        let main = self.main.clone();
        self.activation_window = Popup::Opening;
        open_popup(
            popup_options(place),
            cx,
            |_, cx| cx.new(|cx| ActivationView::new(main, main_activation_panel, cx)),
            Self::activation_window_opened,
        );
    }

    fn activation_window_opened(
        &mut self,
        opened: Opened<ActivationView<MainView>>,
        cx: &mut Context<Self>,
    ) {
        let wanted = self.activation_window.is_opening();
        match opened {
            Ok((handle, _)) if wanted => {
                let _ = handle.update(cx, |_, window, _| window.activate_window());
                self.activation_window = Popup::Open(handle);
            }
            Ok((handle, _)) => remove_window(handle, cx),
            Err(error) if wanted => {
                eprintln!(
                    "netmorph-app: {}",
                    tr!("common.cannot-open-the-activation-window", error)
                );
                self.activation_window = Popup::Closed;
                self.show_main(cx);
            }
            Err(_) => {}
        }
    }

    fn close_activation_window(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.activation_window.close() {
            remove_window(handle, cx);
        }
    }

    fn network_info(&self) -> NetworkInfo {
        let addresses = match &self.addresses {
            Some(Ok(addresses)) => Ok(addresses.as_slice()),
            Some(Err(error)) => Err(error.as_str()),
            None => Ok(&[][..]),
        };
        NetworkInfo::new(&self.adapters, &self.hidden, addresses)
    }

    fn open_info(&mut self, cx: &mut Context<Self>) {
        if !self.info_window.is_closed() {
            return;
        }
        let info = self.network_info();
        let anchor = self.tray.as_ref().and_then(Tray::rect);
        let Some(place) = placement::near_tray(anchor, InfoView::wanted_size(&info), MAX_HEIGHT)
        else {
            self.info_state.hide();
            return;
        };
        let keep_open = self.info_state.keep_open();
        self.info_window = Popup::Opening;
        open_popup(
            popup_options(place),
            cx,
            move |window, cx| cx.new(|cx| InfoView::new(info, keep_open, window, cx)),
            Self::info_opened,
        );
    }

    fn info_opened(&mut self, opened: Opened<InfoView>, cx: &mut Context<Self>) {
        let wanted = self.info_window.is_opening();
        match opened {
            Ok((handle, view)) if wanted => {
                // What changed while the window opened.
                let info = self.network_info();
                view.update(cx, |view, cx| view.set_info(info, cx));
                let subscription = cx.subscribe(&view, |this, _, event: &InfoEvent, cx| {
                    this.info_event(*event, cx);
                });
                let _ = handle.update(cx, |_, window, _| window.activate_window());
                self.info_window = Popup::Open((handle, view, subscription));
            }
            Ok((handle, _)) => remove_window(handle, cx),
            Err(error) if wanted => {
                eprintln!(
                    "netmorph-app: {}",
                    tr!("app.cannot-open-the-network-info", error)
                );
                self.info_window = Popup::Closed;
                self.info_state.hide();
            }
            Err(_) => {}
        }
    }

    fn close_info(&mut self, cx: &mut Context<Self>) {
        if let Some((handle, ..)) = self.info_window.close() {
            remove_window(handle, cx);
        }
    }

    fn info_event(&mut self, event: InfoEvent, cx: &mut Context<Self>) {
        match event {
            InfoEvent::Close => {
                self.info_state.hide();
                self.close_info(cx);
            }
            InfoEvent::FocusLost => {
                if self.info_state.focus_lost(self.now()) {
                    self.close_info(cx);
                }
            }
            InfoEvent::KeepOpen(keep_open) => {
                self.info_state.set_keep_open(keep_open);
                self.change_preferences(|preferences| {
                    preferences.keep_network_info_open = keep_open;
                });
            }
        }
    }

    /// Hands the newest lines the log of the automation has from earlier
    /// runs to the area "Automation".
    fn show_earlier_log(&mut self, cx: &mut Context<Self>) {
        let query = LogQuery {
            limit: MAX_LOG_ROWS,
            ..LogQuery::default()
        };
        match netmorph_platform::automation::log_options()
            .and_then(|options| log::read(&options.dir, &options.prefix, &query))
        {
            Ok(entries) => self
                .main
                .update(cx, |main, cx| main.add_automation_log(&entries, cx)),
            Err(error) => {
                eprintln!("netmorph-app: {}", tr!("app.cannot-read-the-log-of", error));
            }
        }
    }

    /// Writes a line to the log of the automation, which opens with the
    /// first line, and shows it in the area "Automation".
    fn log_automation(&mut self, level: Level, message: impl Into<String>, cx: &mut Context<Self>) {
        let entry = LogEntry::new(level, AUTOMATION, message);
        self.main.update(cx, |main, cx| {
            main.add_automation_log(std::slice::from_ref(&entry), cx);
        });
        if self.automation_log.is_none() {
            let logger = Logger::new(false);
            match netmorph_platform::automation::log_options()
                .and_then(|options| logger.open(options))
            {
                Ok(()) => self.automation_log = Some(logger),
                Err(error) => {
                    eprintln!("netmorph-app: {}", tr!("app.cannot-open-the-log-of", error));
                    return;
                }
            }
        }
        if let Some(logger) = &self.automation_log {
            logger.log(entry);
        }
    }

    /// Writes the lines among the steps to the log.
    fn log_steps(&mut self, steps: Vec<AutomationStep>, cx: &mut Context<Self>) {
        for step in steps {
            if let AutomationStep::Log(level, text) = step {
                self.log_automation(level, text, cx);
            }
        }
    }

    fn close_automation_log(&mut self) {
        if let Some(logger) = self.automation_log.take() {
            logger.close();
        }
    }

    /// The main switch of the automation changed.
    fn set_automation(&mut self, on: bool, cx: &mut Context<Self>) {
        let steps = self.automation.set_on(on);
        self.log_steps(steps, cx);
        self.sync_countdown(cx);
        self.refresh(cx);
    }

    /// Whether the user looks at the area "Automation".
    fn overview_shown(&self, cx: &mut App) -> bool {
        self.main.read(cx).state().area() == Area::Automation && self.main_visible(cx)
    }

    /// Hands the area "Automation" what the automation knows and does now,
    /// while the area is shown.
    fn show_overview(&mut self, cx: &mut Context<Self>) {
        if self.main.read(cx).state().area() != Area::Automation {
            return;
        }
        let now = self.now();
        let overview = {
            let inputs = automation_inputs(
                self.main.read(cx).state(),
                &self.observed,
                self.user.as_deref(),
            );
            self.automation.overview(now, &inputs)
        };
        self.main
            .update(cx, |main, cx| main.set_automation_overview(overview, cx));
    }

    /// Opens, updates or closes the countdown window to match the runner.
    fn sync_countdown(&mut self, cx: &mut Context<Self>) {
        let Some(countdown) = self.automation.countdown(self.now()) else {
            if let Some((handle, ..)) = self.countdown_window.close() {
                remove_window(handle, cx);
            }
            return;
        };
        if let Some((_, view, _)) = self.countdown_window.open() {
            view.update(cx, |view, cx| view.set(countdown, cx));
            return;
        }
        if self.countdown_window.is_opening() {
            return;
        }
        // Without a known place of the icon the window opens where the
        // windows of the icon usually are, not at the pointer.
        let place = match self.tray.as_ref().and_then(Tray::rect) {
            Some(anchor) => placement::near_tray(Some(anchor), countdown_window::SIZE, MAX_HEIGHT),
            None => placement::bottom_right(countdown_window::SIZE, MAX_HEIGHT),
        };
        let Some(place) = place else {
            return;
        };
        let options = WindowOptions {
            focus: false,
            ..popup_options(place)
        };
        self.countdown_window = Popup::Opening;
        open_popup(
            options,
            cx,
            |_, cx| cx.new(|_| CountdownView::new(countdown)),
            Self::countdown_opened,
        );
    }

    fn countdown_opened(&mut self, opened: Opened<CountdownView>, cx: &mut Context<Self>) {
        let wanted = self.countdown_window.is_opening();
        match opened {
            Ok((handle, view)) if wanted => {
                let subscription = cx.subscribe(&view, |this, _, event: &CountdownEvent, cx| {
                    this.countdown_event(*event, cx);
                });
                self.countdown_window = Popup::Open((handle, view, subscription));
                // What changed while the window opened.
                self.sync_countdown(cx);
            }
            Ok((handle, _)) => remove_window(handle, cx),
            Err(error) if wanted => {
                eprintln!(
                    "netmorph-app: {}",
                    tr!("app.cannot-open-the-countdown", error)
                );
                self.countdown_window = Popup::Closed;
            }
            Err(_) => {}
        }
    }

    fn countdown_event(&mut self, event: CountdownEvent, cx: &mut Context<Self>) {
        match event {
            CountdownEvent::Cancel => {
                let steps = self.automation.cancel_countdown(self.now());
                self.log_steps(steps, cx);
                self.sync_countdown(cx);
                self.show_overview(cx);
            }
            CountdownEvent::ActivateNow => {
                self.automation.skip_countdown();
                self.automation_tick(cx);
            }
        }
    }

    /// Checks the conditions of the profiles and does what follows: writes
    /// the log, activates the chosen profile, reports how an activation
    /// ended.
    fn automation_tick(&mut self, cx: &mut Context<Self>) {
        if let Some(result) = self.automation_result.take() {
            let result = result.as_ref().map_err(String::as_str);
            if let Some((step, notice)) = self.automation.activation_finished(result) {
                self.log_steps(vec![step], cx);
                if let Some(notice) = notice {
                    super::notify(notice, cx);
                }
                // Nobody looks at the dialog of a hidden window; its result
                // went to the notification and stays in the status line.
                if !self.main_visible(cx) {
                    self.main
                        .update(cx, |main, cx| main.close_finished_activation(cx));
                }
            }
        }
        // Switched off, nothing is read, scanned or pinged, unless the user
        // looks at the overview.
        let needs = (self.automation.is_on() || self.overview_shown(cx))
            .then(|| self.main.read(cx).state().profiles().document())
            .flatten()
            .map(Needs::of)
            .unwrap_or_default();
        if needs != self.needs {
            self.set_needs(needs);
        }
        if !self.automation.is_on() {
            self.show_overview(cx);
            return;
        }
        let now = self.now();
        let steps = {
            let inputs = automation_inputs(
                self.main.read(cx).state(),
                &self.observed,
                self.user.as_deref(),
            );
            self.automation.tick(now, &inputs)
        };
        for step in steps {
            let lines = match step {
                AutomationStep::Log(level, text) => {
                    self.log_automation(level, text, cx);
                    continue;
                }
                AutomationStep::ReadAdapters => {
                    self.main.read(cx).read_adapters();
                    continue;
                }
                AutomationStep::Activate(id) => {
                    let started = self
                        .main
                        .update(cx, |main, cx| main.activate_automatically(id, cx));
                    match started {
                        Ok(()) => self.automation.activation_started(now),
                        Err(reason) => self.automation.activation_refused(now, reason),
                    }
                }
            };
            self.log_steps(lines, cx);
        }
        self.sync_countdown(cx);
        self.show_overview(cx);
    }

    /// Tells the threads what the conditions need now. Answers of hosts
    /// no condition names any more are forgotten.
    fn set_needs(&mut self, needs: Needs) {
        self.observed
            .pings
            .retain(|host, _| needs.pings.contains(host));
        self.condition_requests.set(&needs);
        self.needs = needs;
    }

    /// What the threads read for the conditions.
    pub fn conditions_report(&mut self, report: conditions_watch::Report, _: &mut Context<Self>) {
        match report {
            conditions_watch::Report::Observed(observed) => {
                let pings = std::mem::take(&mut self.observed.pings);
                self.observed = Observed { pings, ..observed };
            }
            conditions_watch::Report::Pings(answers) => {
                self.observed.pings = answers
                    .into_iter()
                    .filter(|(host, _)| self.needs.pings.contains(host))
                    .collect();
            }
        }
    }

    /// Changes one value of the preferences file, read again before.
    fn change_preferences(&self, change: impl FnOnce(&mut UserPreferences)) {
        let Some(path) = &self.preferences_path else {
            return;
        };
        let mut preferences = UserPreferences::load(path);
        change(&mut preferences);
        if let Err(error) = preferences.save(path) {
            eprintln!(
                "netmorph-app: {}",
                tr!("common.cannot-save-the-preferences", error)
            );
        }
    }

    /// An entry of the submenu "Wi-Fi": the thread connects or disconnects
    /// and reports the end.
    fn quick_wifi(&mut self, command: AppCommand, cx: &mut Context<Self>) {
        if self.wifi_menu.is_connecting() {
            return;
        }
        let Some(target) = self.wifi_menu.target(command) else {
            return;
        };
        if let WifiTarget::Connect { profile, .. } = &target {
            self.wifi_menu.set_connecting(Some(profile.clone()));
        }
        let _ = self.wifi_requests.send(WatchRequest::Quick(target));
        self.refresh(cx);
    }

    /// A report of the thread that watches the Wi-Fi adapters.
    pub fn wifi_reply(&mut self, reply: WatchReply, cx: &mut Context<Self>) {
        match reply {
            WatchReply::Status(status) => {
                let connecting = self.wifi_menu.connecting().map(str::to_owned);
                self.wifi_menu =
                    WifiMenu::new(&status.links, &status.profiles, &status.access_points);
                self.wifi_menu.set_connecting(connecting);
            }
            WatchReply::Done { ok, text } => {
                self.wifi_menu.set_connecting(None);
                super::notify(
                    Notice {
                        tag: "wifi".to_owned(),
                        title: if ok {
                            tr!("common.wi-fi")
                        } else {
                            tr!("app.wi-fi-failed")
                        }
                        .to_owned(),
                        body: text,
                    },
                    cx,
                );
            }
        }
        self.refresh(cx);
    }

    /// New addresses from the worker.
    pub fn set_addresses(&mut self, result: AddressResult, cx: &mut Context<Self>) {
        self.addresses = Some(result);
        self.refresh(cx);
    }

    /// Brings tray, info window and activation window in line with the
    /// main view.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let automation_on = self.automation.is_on();
        let automatic = self.automation.running().is_some();
        let (adapters, hidden, loaded, menu, icon_state, activation_open, ended) = {
            let state = self.main.read(cx).state();
            (
                state.adapters().adapters().to_vec(),
                state.adapters().hidden().clone(),
                state.adapters().is_loaded(),
                with_automation(
                    with_wifi(state.tray_menu(), self.wifi_menu.items()),
                    automation_on,
                ),
                state.tray_icon_state(),
                state.activation().is_some(),
                // How the activation the automation started ended.
                automatic
                    .then(|| match state.activation() {
                        Some(dialog) if dialog.is_running() => None,
                        Some(dialog) => Some(match dialog.report() {
                            Some(report) => Ok(report.clone()),
                            None => Err(dialog.error().unwrap_or(tr!("app.no-result")).to_owned()),
                        }),
                        None => Some(Err(tr!("app.the-result-is-not-known").to_owned())),
                    })
                    .flatten(),
            )
        };
        if ended.is_some() && self.automation_result.is_none() {
            self.automation_result = ended;
        }
        // Before the adapters are read nothing is known about the LAN.
        let lan = loaded.then(|| lan_connected(&adapters, &hidden));
        if lan.is_some() && lan != self.lan {
            self.lan = lan;
            let _ = self
                .wifi_requests
                .send(WatchRequest::Lan(lan.unwrap_or_default()));
        }
        if adapters != self.adapters {
            self.adapters = adapters;
            // Networks, gateways and VPN connections change with them.
            if !self.needs.is_empty() {
                self.condition_requests.set(&self.needs);
            }
            // A changed adapter often has new addresses.
            let _ = self.address_requests.send(());
        }
        self.hidden = hidden;
        let info = self.network_info();
        let tooltip = self.main.read(cx).state().tray_tooltip(&info);
        if let Some(tray) = &mut self.tray {
            tray.set_menu(menu);
            tray.set_tooltip(tooltip);
            tray.set_state(icon_state);
        }
        if let Some((_, view, _)) = self.info_window.open() {
            view.update(cx, |view, cx| view.set_info(info, cx));
        }
        if !activation_open {
            self.close_activation_window(cx);
        }
        // What the tray menu started may need the password, which only the
        // main window asks for.
        let asks_password = self.main.read(cx).state().password_dialog().is_some();
        if asks_password != self.password_asked {
            self.password_asked = asks_password;
            if asks_password && !self.main_visible(cx) {
                self.show_main(cx);
            }
        }
        // The area "Automation" shows at once what a change brings, e.g.
        // after it was entered or a profile was saved.
        self.show_overview(cx);
    }

    fn main_view_event(&mut self, event: MainViewEvent, cx: &mut Context<Self>) {
        match event {
            MainViewEvent::Quit => {
                self.close_automation_log();
                self.close_info(cx);
                self.close_activation_window(cx);
                // Removes the icon from the taskbar before the end.
                self.tray = None;
                cx.quit();
            }
            MainViewEvent::TrayActions {
                click,
                double_click,
            } => self.clicks.set_actions(click, double_click),
            MainViewEvent::WifiOptions(options) => {
                let _ = self.wifi_requests.send(WatchRequest::Options(options));
            }
            MainViewEvent::Automation(on) => self.set_automation(on, cx),
            MainViewEvent::AutomationNotice(notice) => {
                self.automation.set_notice(notice);
                self.sync_countdown(cx);
            }
        }
    }
}

/// Options of a window at the tray: without frame and taskbar button,
/// always on top, at the given place.
pub fn popup_options(place: placement::Placement) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(place.bounds)),
        display_id: Some(place.display),
        titlebar: None,
        kind: WindowKind::PopUp,
        focus: true,
        show: true,
        is_movable: true,
        is_resizable: false,
        is_minimizable: false,
        ..Default::default()
    }
}

/// Double-click time of Windows in milliseconds.
fn double_click_ms() -> u64 {
    // SAFETY: No preconditions.
    u64::from(unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() })
}
