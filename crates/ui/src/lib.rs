// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! State and logic of the netmorph user interface.
//!
//! This crate has no GPUI dependency. The views in `netmorph-app` only bind
//! to the types here, so the behavior of the interface is tested without a
//! window and a change of the UI framework touches only the views.

#![forbid(unsafe_code)]

mod activation;
mod adapter_choice;
mod adapter_form;
mod adapter_list;
mod administration;
mod automation;
mod automation_form;
mod automation_overview;
mod command;
mod command_line;
mod connections;
mod console;
mod editor;
mod import;
mod ip_form;
mod log_view;
mod main_window;
mod network_info;
mod profile_list;
mod run_form;
mod scanner;
mod service_status;
mod settings;
mod tcpip_form;
mod tray;
mod updates;
mod wifi_list;
mod wifi_menu;
mod wifi_profiles;

pub use activation::{
    AUTO_CLOSE_DELAY_MS, ActivationDialog, DetailRow, Details, StepRow, StepState,
    activation_log_query, level_text, report_text,
};
pub use adapter_choice::{
    AdapterMatch, AdapterOption, MatchKind, adapter_match, adapter_options, first_connected,
    same_choice,
};
pub use adapter_form::{
    AdapterField, AdapterForm, AdapterFormError, AdapterSetting, DriverInfo, PropertyRow,
    WifiChoice, wifi_choices,
};
pub use adapter_list::{AdapterList, AdapterRow, DetailsPanel};
pub use administration::{
    AdministrationInfo, AdministrationMode, AdministrationRequest, PasswordDialog,
    administration_hint, locked_profiles_hint, protection_hint,
};
pub use automation::{
    AUTOMATION_INTERVAL_MS, AUTOMATION_TAG, AutomationInputs, AutomationRunner, AutomationStep,
    COUNTDOWN_MS, ConditionAdapter, Countdown, UNKNOWN_LOG_MS, automation_label,
    condition_adapters, with_automation,
};
pub use automation_form::{AutomationForm, ConditionField, ConditionRow, category_choices};
pub use automation_overview::{
    AutomationLogRow, AutomationOverview, AutomationPage, AutomationRow, ConditionLine, Light,
    MAX_LOG_ROWS,
};
pub use command::AppCommand;
pub use command_line::{
    ActivationSequence, NOTICE_TAG, ProfileResult, continues_after, exit_status, failure_notice,
    result_notice,
};
pub use connections::{Connections, ProtocolFilter};
pub use console::{
    Console, ConsoleField, ConsoleLine, ConsoleProblem, ConsoleRun, ConsoleSwitch, LineKind,
    MAX_CONSOLE_LINES, MAX_RECENT_TARGETS,
};
pub use editor::{
    Panel, PerAdapterOutcome, Problem, ProfileEditor, SubprofileNameError, new_subprofile_name,
};
pub use import::{ConflictRow, ImportDialog, decision_labels};
pub use ip_form::{
    AddressRow, Field, FieldError, GatewayRow, IpFamily, IpForm, RowKey, RowList, ServerRow,
    parse_prefix,
};
pub use log_view::{LastActivation, LogRow, LogView, log_query};
pub use main_window::{
    Answer, Area, CloseAction, Detail, Effect, MainWindowState, Notice, PasteTarget, ProgramTarget,
    Question, Status, StatusKind, ToolsTab, TreeChange, current_profile_name,
};
pub use network_info::{InfoAdapter, InfoLine, NetworkInfo, TOOLTIP_MAX_UNITS, tooltip_text};
pub use profile_list::{
    DropTarget, MAX_NAME_LEN, NameError, OverviewRow, ProfileData, ProfileDetails, ProfileList,
    RowKind, SelectMode, SortOrder, SubprofileDetails, TreeRow, filter_kinds, new_group_name,
    new_profile_name,
};
pub use run_form::{RunField, RunForm, RunSetting, StartRow, StopRow};
pub use scanner::{ScanMethod, Scanner, ScannerField, ScannerRow, ScannerView, VendorList};
pub use service_status::{HintKind, ServiceAction, ServiceHint, ServiceStatus};
pub use settings::{
    AutostartState, LANGUAGES, ServiceSwitch, action_label, before_sign_in_hint,
    before_sign_in_label, encryption_hint, encryption_label, language_label, notice_hint,
    notice_label,
};
pub use tcpip_form::{
    DriveRow, HostsRow, MAX_DRIVES, MAX_HOSTS_ENTRIES, MAX_ROUTES, RouteRow, TcpipError,
    TcpipField, TcpipForm, TcpipSetting,
};
pub use tray::{
    ClickResult, FOCUS_CLICK_WINDOW_MS, InfoWindowState, ScreenRect, TrayClicks, TrayEvent,
    TrayIconState, TrayItem, place_near, windows_pages_label,
};
pub use updates::{UpdateHint, UpdateInfo, update_check_hint, update_check_label};
pub use wifi_list::{AccessPointKey, WifiColumn, WifiList, WifiRow};
pub use wifi_menu::{WifiMenu, WifiTarget, with_wifi};
pub use wifi_profiles::{
    DoneKind, ItemResult, Loaded as WifiLoaded, ProfileForm, ProfileRow, ProfileXml, WifiDone,
    WifiProfiles, WifiQuestion, WifiRequest, WifiTab,
};
