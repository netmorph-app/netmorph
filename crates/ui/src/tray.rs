// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Tray icon: profile menu, tooltip, problem marker, clicks and the network
//! info window that the icon shows.
//!
//! Times are milliseconds of any monotonic clock the application chooses;
//! the functions only compare them.

use netmorph_core::preferences::TrayAction;
use netmorph_core::profile::{Profile, ProfileGroup};
use netmorph_core::windows_pages::WindowsPage;
use netmorph_i18n::tr;
use netmorph_protocol::ServiceUnavailable;
use netmorph_protocol::message::StoreState;

use crate::command::AppCommand;
use crate::main_window::MainWindowState;
use crate::network_info::{NetworkInfo, tooltip_text};
use crate::service_status::ServiceStatus;

/// A click on the icon and the hiding of the network info because it lost
/// the focus belong together when they are at most this far apart: the
/// click then only hides the window and does not open it again.
pub const FOCUS_CLICK_WINDOW_MS: u64 = 400;

/// Text of the menu with the pages of the Windows settings.
pub fn windows_pages_label() -> &'static str {
    tr!("tray.windows-settings")
}

/// An entry of the tray menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayItem {
    /// A line that cannot be chosen, e.g. why there are no profiles.
    Note(String),
    /// A profile; choosing it activates the profile.
    Profile {
        /// Command that activates it.
        command: AppCommand,
        /// Name of the profile.
        name: String,
        /// Whether it is the active profile, shown with a check mark.
        active: bool,
        /// Whether it can be chosen now.
        enabled: bool,
    },
    /// A submenu, e.g. a group with its groups and profiles.
    Group {
        /// Text of the entry.
        name: String,
        /// The entries of the submenu; in a group first groups, then
        /// profiles.
        items: Vec<TrayItem>,
    },
    /// A command of the program.
    Command {
        /// The command.
        command: AppCommand,
        /// Text of the entry.
        label: &'static str,
        /// Whether it can be chosen now.
        enabled: bool,
    },
    /// A switch of the program, shown with a check mark while it is on.
    Check {
        /// The command that switches.
        command: AppCommand,
        /// Text of the entry.
        label: &'static str,
        /// Whether it is on.
        checked: bool,
    },
    /// A line between groups of entries.
    Separator,
}

/// How the tray icon looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayIconState {
    /// Everything works.
    Normal,
    /// The service is not available or cannot read the profiles; the icon
    /// carries a red dot.
    Problem,
}

impl MainWindowState {
    /// The entries of the tray menu, top to bottom.
    pub fn tray_menu(&self) -> Vec<TrayItem> {
        let activating = self.activation().filter(|a| a.is_running());
        let mut items = Vec::new();
        if let Some(activation) = activating {
            items.push(TrayItem::Note(tr!(
                "tray.activating",
                profile = activation.profile()
            )));
            items.push(TrayItem::Separator);
        }
        match self.tray_profiles_note() {
            Some(note) => items.push(TrayItem::Note(note)),
            None => {
                if let Some(document) = self.profiles().document() {
                    items.extend(self.tray_level(&document.groups, &document.profiles));
                }
            }
        }
        items.push(TrayItem::Separator);
        let command = |command, label| TrayItem::Command {
            command,
            label,
            enabled: true,
        };
        items.push(command(AppCommand::ShowWindow, tr!("tray.open-netmorph")));
        items.push(command(
            AppCommand::ToggleNetworkInfo,
            tr!("common.network-info"),
        ));
        items.push(TrayItem::Group {
            name: windows_pages_label().to_owned(),
            items: WindowsPage::ALL
                .map(|page| command(AppCommand::OpenWindowsPage(page), page.label()))
                .to_vec(),
        });
        items.push(command(AppCommand::ShowSettings, tr!("common.settings")));
        items.push(TrayItem::Separator);
        items.push(TrayItem::Command {
            command: AppCommand::Quit,
            label: tr!("common.exit"),
            // User steps of an activation need the program until its end.
            enabled: activating.is_none(),
        });
        items
    }

    /// The entries of one level of the tree: a submenu per group that holds
    /// profiles, then the profiles, as in the profile file.
    fn tray_level(&self, groups: &[ProfileGroup], profiles: &[Profile]) -> Vec<TrayItem> {
        let active = self.active_profile();
        groups
            .iter()
            .filter(|group| group.profile_count() > 0)
            .map(|group| TrayItem::Group {
                name: group.name.clone(),
                items: self.tray_level(&group.groups, &group.profiles),
            })
            .chain(profiles.iter().map(|profile| TrayItem::Profile {
                command: AppCommand::Activate(profile.id),
                name: profile.name.clone(),
                active: active == Some(profile.id),
                enabled: self.activation().is_none(),
            }))
            .collect()
    }

    /// Why the menu shows no profiles, `None` if it shows them.
    fn tray_profiles_note(&self) -> Option<String> {
        let note = match self.service() {
            ServiceStatus::Checking => tr!("common.connecting-to-the-service"),
            ServiceStatus::Starting => tr!("common.starting-the-service"),
            ServiceStatus::Unavailable(ServiceUnavailable::NotResponding) => {
                tr!("tray.the-service-does-not-respond")
            }
            ServiceStatus::Unavailable(_) | ServiceStatus::StartFailed(_) => {
                tr!("tray.the-service-is-not-available")
            }
            ServiceStatus::Available {
                store: StoreState::Unreadable { .. } | StoreState::Unavailable { .. },
            } => tr!("tray.the-profiles-cannot-be-read"),
            ServiceStatus::Available { .. } if self.profiles_error().is_some() => {
                tr!("tray.the-profiles-cannot-be-read")
            }
            ServiceStatus::Available { .. } if !self.profiles().is_loaded() => {
                tr!("tray.reading-the-profiles")
            }
            ServiceStatus::Available { .. } if !self.profiles().has_profiles() => {
                tr!("tray.no-profiles")
            }
            ServiceStatus::Available { .. } => return None,
        };
        Some(note.to_owned())
    }

    /// How the tray icon looks.
    pub fn tray_icon_state(&self) -> TrayIconState {
        let problem = match self.service() {
            ServiceStatus::Checking | ServiceStatus::Starting => false,
            ServiceStatus::Unavailable(_) | ServiceStatus::StartFailed(_) => true,
            ServiceStatus::Available { store } => {
                !matches!(store, StoreState::Loaded { .. }) || self.profiles_error().is_some()
            }
        };
        if problem {
            TrayIconState::Problem
        } else {
            TrayIconState::Normal
        }
    }

    /// Tooltip of the tray icon: product name, a running activation or a
    /// problem with the service, then one line per adapter.
    pub fn tray_tooltip(&self, info: &NetworkInfo) -> String {
        let mut lines = vec![netmorph_core::PRODUCT_NAME.to_owned()];
        if let Some(activation) = self.activation().filter(|a| a.is_running()) {
            lines.push(tr!("tray.activating", profile = activation.profile()));
        } else if self.tray_icon_state() == TrayIconState::Problem
            && let Some(note) = self.tray_profiles_note()
        {
            lines.push(note);
        }
        lines.extend(info.tooltip_lines());
        tooltip_text(&lines)
    }
}

/// What happened at the tray icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    /// The left button went down on the icon.
    Down,
    /// The left button went up on the icon: a click.
    Click,
    /// The left button was pressed twice within the double-click time.
    DoubleClick,
}

/// A click whose action waits for the double-click time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PendingClick {
    token: u64,
    down_at: Option<u64>,
}

/// What the application does after an event at the tray icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClickResult {
    /// Nothing now.
    None,
    /// Run this action; `down_at` is when its button went down.
    Run {
        /// The action.
        action: TrayAction,
        /// When the button of the click went down, if known.
        down_at: Option<u64>,
    },
    /// Wait the double-click time, then call [`TrayClicks::click_due`] with
    /// this token.
    Wait(u64),
}

/// Turns clicks and double clicks on the icon into the actions the user
/// chose.
///
/// If the double click has another action than the click, a click waits the
/// double-click time of the system, so that a double click does not also
/// run the click. A double click drops the waiting click and the clicks
/// within the double-click time after it, which Windows may report in
/// addition. If both have the same action or the double click has none, the
/// click runs at once and the double click does nothing more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayClicks {
    click: TrayAction,
    double_click: TrayAction,
    double_click_ms: u64,
    pending: Option<PendingClick>,
    last_down: Option<u64>,
    ignore_until: Option<u64>,
    tokens: u64,
}

impl TrayClicks {
    /// Clicks with the chosen actions and the double-click time of the
    /// system.
    pub fn new(click: TrayAction, double_click: TrayAction, double_click_ms: u64) -> Self {
        Self {
            click,
            double_click,
            double_click_ms,
            pending: None,
            last_down: None,
            ignore_until: None,
            tokens: 0,
        }
    }

    /// The action of a click.
    pub fn click_action(&self) -> TrayAction {
        self.click
    }

    /// The action of a double click.
    pub fn double_click_action(&self) -> TrayAction {
        self.double_click
    }

    /// The user chose other actions.
    pub fn set_actions(&mut self, click: TrayAction, double_click: TrayAction) {
        self.click = click;
        self.double_click = double_click;
        self.pending = None;
    }

    fn click_waits(&self) -> bool {
        self.double_click != TrayAction::Nothing && self.double_click != self.click
    }

    /// An event at the icon at time `now`.
    pub fn handle(&mut self, event: TrayEvent, now: u64) -> ClickResult {
        match event {
            TrayEvent::Down => {
                self.last_down = Some(now);
                ClickResult::None
            }
            TrayEvent::Click => {
                if self.ignore_until.is_some_and(|until| now <= until) {
                    return ClickResult::None;
                }
                let down_at = self.last_down;
                if self.click == TrayAction::Nothing {
                    ClickResult::None
                } else if self.click_waits() {
                    self.tokens += 1;
                    self.pending = Some(PendingClick {
                        token: self.tokens,
                        down_at,
                    });
                    ClickResult::Wait(self.tokens)
                } else {
                    ClickResult::Run {
                        action: self.click,
                        down_at,
                    }
                }
            }
            TrayEvent::DoubleClick => {
                self.pending = None;
                self.ignore_until = Some(now + self.double_click_ms);
                if self.click_waits() {
                    ClickResult::Run {
                        action: self.double_click,
                        down_at: self.last_down,
                    }
                } else {
                    ClickResult::None
                }
            }
        }
    }

    /// The double-click time of a waiting click has passed: its action runs
    /// unless a double click came in between.
    pub fn click_due(&mut self, token: u64) -> ClickResult {
        match self.pending {
            Some(pending) if pending.token == token => {
                self.pending = None;
                ClickResult::Run {
                    action: self.click,
                    down_at: pending.down_at,
                }
            }
            _ => ClickResult::None,
        }
    }
}

/// Whether the network info window is shown, and the rules for hiding it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InfoWindowState {
    visible: bool,
    keep_open: bool,
    hidden_by_focus_at: Option<u64>,
}

impl InfoWindowState {
    /// Hidden, with the saved choice whether it stays open.
    pub fn new(keep_open: bool) -> Self {
        Self {
            keep_open,
            ..Self::default()
        }
    }

    /// Whether the window is shown.
    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Whether the window stays open when it loses the focus.
    pub fn keep_open(&self) -> bool {
        self.keep_open
    }

    /// The user changed "Keep open".
    pub fn set_keep_open(&mut self, keep_open: bool) {
        self.keep_open = keep_open;
    }

    /// Shows the window, e.g. from the menu.
    pub fn show(&mut self) {
        self.visible = true;
    }

    /// Hides the window: closed by the user or with Escape.
    pub fn hide(&mut self) {
        self.visible = false;
    }

    /// Shows or hides the window for a click whose button went down at
    /// `down_at`. Returns whether it is shown afterwards.
    ///
    /// A click on the icon takes the focus from the window, which hides it
    /// first. If that happened close to the click, the click only hid it.
    pub fn toggle(&mut self, down_at: Option<u64>) -> bool {
        if self.visible {
            self.visible = false;
        } else {
            let hid_for_this_click = match (self.hidden_by_focus_at.take(), down_at) {
                (Some(hidden), Some(down)) => hidden.abs_diff(down) <= FOCUS_CLICK_WINDOW_MS,
                _ => false,
            };
            self.visible = !hid_for_this_click;
        }
        self.visible
    }

    /// The window lost the focus at `now`. Returns whether it hides; with
    /// "Keep open" it stays.
    pub fn focus_lost(&mut self, now: u64) -> bool {
        if !self.visible || self.keep_open {
            return false;
        }
        self.visible = false;
        self.hidden_by_focus_at = Some(now);
        true
    }
}

/// A rectangle on the screen in physical pixels, right and bottom
/// exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenRect {
    /// Left edge.
    pub left: i32,
    /// Top edge.
    pub top: i32,
    /// Right edge.
    pub right: i32,
    /// Bottom edge.
    pub bottom: i32,
}

/// Top left corner of a window of `width` × `height` next to the tray icon
/// `anchor`: centred on the icon, then moved into the work area with
/// `margin` to its edges. With the taskbar at any edge of the screen the
/// window thus stands right beside it, at the icon.
pub fn place_near(
    anchor: ScreenRect,
    width: i32,
    height: i32,
    work: ScreenRect,
    margin: i32,
) -> (i32, i32) {
    let clamp = |wanted: i32, low: i32, high: i32| {
        // A window larger than the area starts at its beginning.
        wanted.min(high).max(low)
    };
    let x = clamp(
        (anchor.left + anchor.right) / 2 - width / 2,
        work.left + margin,
        work.right - margin - width,
    );
    let y = clamp(
        (anchor.top + anchor.bottom) / 2 - height / 2,
        work.top + margin,
        work.bottom - margin - height,
    );
    (x, y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter_list::AdapterList;
    use crate::log_view::LogView;
    use netmorph_core::profile::{Profile, ProfileDocument, ProfileGroup};

    fn connected() -> MainWindowState {
        let mut state = MainWindowState::new(AdapterList::default(), LogView::default());
        state.set_service(ServiceStatus::Available {
            store: StoreState::Loaded { profiles: 2 },
        });
        state.take_effects();
        state
    }

    fn with_profiles() -> (MainWindowState, Vec<Profile>) {
        let mut state = connected();
        let profiles = vec![Profile::new("Office"), Profile::new("PLC line 1")];
        state.profiles_loaded(Ok(ProfileDocument {
            groups: Vec::new(),
            profiles: profiles.clone(),
        }
        .into()));
        state.take_effects();
        (state, profiles)
    }

    fn notes(items: &[TrayItem]) -> Vec<&str> {
        items
            .iter()
            .filter_map(|item| match item {
                TrayItem::Note(text) => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn menu_lists_the_profiles_then_the_commands() {
        let (state, profiles) = with_profiles();
        let items = state.tray_menu();
        assert_eq!(
            items[0],
            TrayItem::Profile {
                command: AppCommand::Activate(profiles[0].id),
                name: "Office".to_owned(),
                active: false,
                enabled: true,
            }
        );
        let commands: Vec<AppCommand> = items
            .iter()
            .filter_map(|item| match item {
                TrayItem::Command { command, .. } => Some(*command),
                _ => None,
            })
            .collect();
        assert_eq!(
            commands,
            [
                AppCommand::ShowWindow,
                AppCommand::ToggleNetworkInfo,
                AppCommand::ShowSettings,
                AppCommand::Quit
            ]
        );
        assert_eq!(state.tray_icon_state(), TrayIconState::Normal);
    }

    #[test]
    fn windows_settings_are_a_submenu_also_without_the_service() {
        let items = MainWindowState::default().tray_menu();
        let pages = items.iter().find_map(|item| match item {
            TrayItem::Group { name, items } if name == windows_pages_label() => Some(items),
            _ => None,
        });
        let labels: Vec<&str> = pages
            .unwrap()
            .iter()
            .map(|item| match item {
                TrayItem::Command {
                    command: AppCommand::OpenWindowsPage(page),
                    label,
                    enabled: true,
                } if page.label() == *label => *label,
                other => panic!("no page: {other:?}"),
            })
            .collect();
        assert_eq!(
            labels,
            [
                "Network connections",
                "Network settings",
                "Firewall",
                "Device Manager",
                "Proxy settings"
            ]
        );
    }

    #[test]
    fn groups_with_profiles_are_submenus() {
        let mut state = connected();
        let mut hall = ProfileGroup::new("Hall 3");
        let machine = Profile::new("Machine");
        hall.profiles.push(machine.clone());
        let mut customer = ProfileGroup::new("Customer");
        customer.groups.push(hall);
        customer.groups.push(ProfileGroup::new("Empty"));
        state.profiles_loaded(Ok(ProfileDocument {
            groups: vec![customer, ProfileGroup::new("Empty too")],
            profiles: vec![Profile::new("Office")],
        }
        .into()));
        let items = state.tray_menu();
        let TrayItem::Group { name, items: inner } = &items[0] else {
            panic!("no group: {items:?}");
        };
        assert_eq!(name, "Customer");
        let [TrayItem::Group { name, items: inner }] = inner.as_slice() else {
            panic!("not only Hall 3: {inner:?}");
        };
        assert_eq!(name, "Hall 3");
        assert!(matches!(
            inner.as_slice(),
            [TrayItem::Profile { command: AppCommand::Activate(id), .. }] if *id == machine.id
        ));
        assert!(matches!(&items[1], TrayItem::Profile { name, .. } if name == "Office"));
    }

    #[test]
    fn menu_names_why_there_are_no_profiles() {
        let mut state = MainWindowState::default();
        assert_eq!(notes(&state.tray_menu()), ["Connecting to the service…"]);
        assert_eq!(state.tray_icon_state(), TrayIconState::Normal);

        state.set_service(ServiceStatus::Unavailable(ServiceUnavailable::Stopped));
        assert_eq!(notes(&state.tray_menu()), ["The service is not available"]);
        assert_eq!(state.tray_icon_state(), TrayIconState::Problem);

        state.set_service(ServiceStatus::Unavailable(
            ServiceUnavailable::NotResponding,
        ));
        assert_eq!(notes(&state.tray_menu()), ["The service does not respond"]);

        let mut state = connected();
        assert_eq!(notes(&state.tray_menu()), ["Reading the profiles…"]);
        state.profiles_loaded(Err("broken".to_owned()));
        assert_eq!(notes(&state.tray_menu()), ["The profiles cannot be read"]);
        assert_eq!(state.tray_icon_state(), TrayIconState::Problem);
        state.profiles_loaded(Ok(ProfileDocument::default().into()));
        assert_eq!(notes(&state.tray_menu()), ["No profiles"]);
        assert_eq!(state.tray_icon_state(), TrayIconState::Normal);

        let mut state = MainWindowState::default();
        state.set_service(ServiceStatus::Available {
            store: StoreState::Unreadable {
                reason: "bad".to_owned(),
            },
        });
        assert_eq!(notes(&state.tray_menu()), ["The profiles cannot be read"]);
        assert_eq!(state.tray_icon_state(), TrayIconState::Problem);
    }

    #[test]
    fn running_activation_locks_profiles_and_exit() {
        let (mut state, profiles) = with_profiles();
        state.activate_profile(profiles[1].id);
        let items = state.tray_menu();
        assert_eq!(notes(&items), ["Activating \"PLC line 1\"…"]);
        assert!(items.iter().all(|item| match item {
            TrayItem::Profile { enabled, .. } => !enabled,
            TrayItem::Command {
                command: AppCommand::Quit,
                enabled,
                ..
            } => !enabled,
            _ => true,
        }));
        assert!(
            state
                .tray_tooltip(&NetworkInfo::default())
                .contains("Activating \"PLC line 1\"…")
        );
    }

    #[test]
    fn tooltip_names_the_problem() {
        let mut state = MainWindowState::default();
        assert_eq!(state.tray_tooltip(&NetworkInfo::default()), "netmorph");
        state.set_service(ServiceStatus::Unavailable(ServiceUnavailable::Stopped));
        assert_eq!(
            state.tray_tooltip(&NetworkInfo::default()),
            "netmorph\nThe service is not available"
        );
    }

    #[test]
    fn click_runs_at_once_when_the_double_click_does_nothing_else() {
        let mut clicks = TrayClicks::new(TrayAction::NetworkInfo, TrayAction::Nothing, 500);
        assert_eq!(clicks.handle(TrayEvent::Down, 10), ClickResult::None);
        assert_eq!(
            clicks.handle(TrayEvent::Click, 20),
            ClickResult::Run {
                action: TrayAction::NetworkInfo,
                down_at: Some(10)
            }
        );
        assert_eq!(
            clicks.handle(TrayEvent::DoubleClick, 100),
            ClickResult::None
        );
        // The second button-up of the double click.
        assert_eq!(clicks.handle(TrayEvent::Click, 120), ClickResult::None);
        assert!(matches!(
            clicks.handle(TrayEvent::Click, 700),
            ClickResult::Run { .. }
        ));

        let mut same = TrayClicks::new(TrayAction::MainWindow, TrayAction::MainWindow, 500);
        assert!(matches!(
            same.handle(TrayEvent::Click, 0),
            ClickResult::Run { .. }
        ));
        assert_eq!(same.handle(TrayEvent::DoubleClick, 50), ClickResult::None);
    }

    #[test]
    fn click_waits_when_the_double_click_has_another_action() {
        let mut clicks = TrayClicks::new(TrayAction::NetworkInfo, TrayAction::MainWindow, 500);
        clicks.handle(TrayEvent::Down, 0);
        let ClickResult::Wait(token) = clicks.handle(TrayEvent::Click, 10) else {
            panic!("the click should wait");
        };
        assert_eq!(
            clicks.click_due(token),
            ClickResult::Run {
                action: TrayAction::NetworkInfo,
                down_at: Some(0)
            }
        );
        assert_eq!(clicks.click_due(token), ClickResult::None);

        // A double click drops the waiting click.
        let ClickResult::Wait(token) = clicks.handle(TrayEvent::Click, 1000) else {
            panic!("the click should wait");
        };
        assert_eq!(
            clicks.handle(TrayEvent::DoubleClick, 1100),
            ClickResult::Run {
                action: TrayAction::MainWindow,
                down_at: Some(0)
            }
        );
        assert_eq!(clicks.click_due(token), ClickResult::None);
        assert_eq!(clicks.handle(TrayEvent::Click, 1150), ClickResult::None);
    }

    #[test]
    fn click_without_action_does_nothing() {
        let mut clicks = TrayClicks::new(TrayAction::Nothing, TrayAction::MainWindow, 500);
        assert_eq!(clicks.handle(TrayEvent::Click, 0), ClickResult::None);
        assert!(matches!(
            clicks.handle(TrayEvent::DoubleClick, 100),
            ClickResult::Run {
                action: TrayAction::MainWindow,
                ..
            }
        ));
    }

    #[test]
    fn window_stands_beside_the_taskbar_at_the_icon() {
        let work = ScreenRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        let icon = |left, top| ScreenRect {
            left,
            top,
            right: left + 24,
            bottom: top + 24,
        };
        // Taskbar at the bottom.
        assert_eq!(place_near(icon(1700, 1050), 460, 300, work, 8), (1452, 732));
        assert_eq!(place_near(icon(900, 1050), 460, 300, work, 8), (682, 732));
        // Taskbar at the top, work area below it.
        let top_work = ScreenRect { top: 40, ..work };
        assert_eq!(place_near(icon(1700, 8), 460, 300, top_work, 8).1, 48);
        // Taskbar on the left.
        let left_work = ScreenRect { left: 48, ..work };
        assert_eq!(place_near(icon(12, 900), 460, 300, left_work, 8), (56, 732));
        // Larger than the work area: starts at its beginning.
        assert_eq!(place_near(icon(1700, 1050), 460, 2000, work, 8).1, 8);
    }

    #[test]
    fn info_window_hides_on_focus_loss_unless_kept_open() {
        let mut window = InfoWindowState::new(false);
        assert!(window.toggle(Some(0)));
        // A click on the icon takes the focus first, then toggles.
        assert!(window.focus_lost(1000));
        assert!(!window.toggle(Some(1100)));
        assert!(!window.is_visible());
        // A later click opens it again.
        assert!(window.toggle(Some(5000)));
        // Focus lost elsewhere, then a click much later.
        assert!(window.focus_lost(6000));
        assert!(window.toggle(Some(9000)));

        window.set_keep_open(true);
        assert!(!window.focus_lost(10_000));
        assert!(window.is_visible());
        assert!(!window.toggle(Some(10_100)));
    }
}
