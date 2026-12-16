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
    ADMINISTRATION_HINT, AdministrationInfo, AdministrationMode, AdministrationRequest,
    LOCKED_PROFILES_HINT, PasswordDialog, protection_hint,
};
pub use automation::{
    AUTOMATION_INTERVAL_MS, AUTOMATION_LABEL, AUTOMATION_TAG, AutomationInputs, AutomationRunner,
    AutomationStep, COUNTDOWN_MS, ConditionAdapter, Countdown, UNKNOWN_LOG_MS, condition_adapters,
    with_automation,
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
    NEW_SUBPROFILE_NAME, Panel, PerAdapterOutcome, Problem, ProfileEditor, SubprofileNameError,
};
pub use import::{ConflictRow, ImportDialog, decision_labels};
pub use ip_form::{
    AddressRow, Field, FieldError, GatewayRow, IpFamily, IpForm, RowKey, RowList, ServerRow,
    parse_prefix,
};
pub use log_view::{LastActivation, LogRow, LogView, log_query};
pub use main_window::{
    Answer, Area, CURRENT_PROFILE_NAME, CloseAction, Detail, Effect, MainWindowState, Notice,
    PasteTarget, ProgramTarget, Question, Status, StatusKind, ToolsTab, TreeChange,
};
pub use network_info::{InfoAdapter, InfoLine, NetworkInfo, TOOLTIP_MAX_UNITS, tooltip_text};
pub use profile_list::{
    DropTarget, FILTER_KINDS, MAX_NAME_LEN, NEW_GROUP_NAME, NEW_PROFILE_NAME, NameError,
    OverviewRow, ProfileData, ProfileDetails, ProfileList, RowKind, SelectMode, SortOrder,
    SubprofileDetails, TreeRow,
};
pub use run_form::{RunField, RunForm, RunSetting, StartRow, StopRow};
pub use scanner::{ScanMethod, Scanner, ScannerField, ScannerRow, ScannerView, VendorList};
pub use service_status::{HintKind, ServiceAction, ServiceHint, ServiceStatus};
pub use settings::{
    AutostartState, BEFORE_SIGN_IN_HINT, BEFORE_SIGN_IN_LABEL, ENCRYPTION_HINT, ENCRYPTION_LABEL,
    ServiceSwitch, action_label, notice_hint, notice_label,
};
pub use tcpip_form::{
    DriveRow, HostsRow, MAX_DRIVES, MAX_HOSTS_ENTRIES, MAX_ROUTES, RouteRow, TcpipError,
    TcpipField, TcpipForm, TcpipSetting,
};
pub use tray::{
    ClickResult, FOCUS_CLICK_WINDOW_MS, InfoWindowState, ScreenRect, TrayClicks, TrayEvent,
    TrayIconState, TrayItem, WINDOWS_PAGES_LABEL, place_near,
};
pub use wifi_list::{AccessPointKey, WifiColumn, WifiList, WifiRow};
pub use wifi_menu::{WifiMenu, WifiTarget, with_wifi};
pub use wifi_profiles::{
    DoneKind, ItemResult, Loaded as WifiLoaded, ProfileForm, ProfileRow, ProfileXml, WifiDone,
    WifiProfiles, WifiQuestion, WifiRequest, WifiTab,
};
