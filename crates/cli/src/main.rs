// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Command line program `netmorph`.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::future::Future;
use std::io::IsTerminal as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use clap::{Parser, Subcommand, ValueEnum};
use netmorph_i18n::{help, tr};

mod admin;
mod automation;
mod deploy;
mod update;
mod wifi_profiles;
use netmorph_core::activation::StepStatus as CoreStatus;
use netmorph_core::adapter::NetworkAdapter;
use netmorph_core::capture::{self, CaptureEntry, CaptureStatus};
use netmorph_core::command_line::{
    ExitStatus, ProfileListing, SelectedProfile, profile_listing, select_group, select_items,
};
use netmorph_core::exchange::{self, Conflict, Decision};
use netmorph_core::format::Format;
use netmorph_core::preferences::UserPreferences;
use netmorph_core::profile::{ItemKind, ProfileDocument};
use netmorph_core::wifi::{self, ExportFormat};
use netmorph_platform::capture::LocalState;
use netmorph_platform::client::{
    self, ActivationCallbacks, NotActivated, ServiceConnection, UserSettings,
};
use netmorph_protocol::ServiceUnavailable;
use netmorph_protocol::message::{
    ActivationReport, ComputerSettings, Event, LogEntry, LogLevel, LogQuery, ProfileEncryption,
    ServiceInfo, StepInfo, StepStatus, StoreState,
};
use serde_json::Value;

/// How long `status`, `profiles` and `log` wait for the answer of the
/// service.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

/// Exit codes at the end of the help.
fn exit_codes() -> &'static str {
    tr!("cli.exit-codes-0-success-every")
}

/// Switches network profiles from the command line.
#[derive(Debug, Parser)]
#[command(
    name = "netmorph",
    version = netmorph_core::VERSION,
    long_version = netmorph_core::long_version(),
    after_help = exit_codes()
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Shows version, protocol version, platform and data folder.
    Info,
    /// Shows whether the service runs, the caller as the service sees it and
    /// the state of the profiles.
    Status,
    /// Activates profiles one after the other and shows the progress. All
    /// are looked up first; if one is missing, none is activated. A profile
    /// with a failed step does not stop the following ones. Ctrl+C cancels
    /// after the running step and activates no further profile, a second
    /// Ctrl+C ends the program.
    Activate {
        /// Name (case is ignored) or ID of a profile.
        #[arg(required = true, value_name = "PROFILE")]
        profiles: Vec<String>,
    },
    /// Lists name, group and ID of all profiles.
    Profiles,
    /// Writes groups and profiles to a file that `import` reads, on this or
    /// another computer. Passwords are never written.
    Export {
        /// File to write, `-` for stdout.
        file: PathBuf,
        /// Name (case is ignored) or ID of the groups and profiles to
        /// export, groups with everything in them. Without, everything.
        #[arg(value_name = "ITEM")]
        items: Vec<String>,
        /// Overwrite the file if it exists.
        #[arg(long)]
        force: bool,
    },
    /// Adds the groups and profiles of a file written by `export`, or of a
    /// profile file, to the profiles. They get new IDs. If a group or
    /// profile with the same name is in the same place, the command asks
    /// what to do; without a console it needs `--on-conflict` and imports
    /// nothing otherwise.
    Import {
        /// File to read.
        file: PathBuf,
        /// Name (case is ignored) or ID of the group to import into.
        /// Without, the top level.
        #[arg(long, value_name = "GROUP")]
        group: Option<String>,
        /// What to do with every group or profile whose name is taken:
        /// replace the profile (a group takes up the content of the
        /// imported one), keep both with a new name, or skip it.
        #[arg(long, value_enum, value_name = "ACTION")]
        on_conflict: Option<OnConflict>,
    },
    /// Shows or sets whether the service encrypts the profile file and its
    /// backups. Only the service of this Windows installation can read them
    /// then; exports are not encrypted. The setting is one for the
    /// computer.
    Encryption {
        /// Switch it on or off. Without, the setting is shown.
        #[arg(value_enum)]
        state: Option<Switch>,
    },
    /// Shows the newest entries of the log of the service, oldest first.
    Log {
        /// Only entries of this activation.
        #[arg(long)]
        activation: Option<String>,
        /// Lowest level shown.
        #[arg(long, value_enum, default_value_t = Level::Info)]
        level: Level,
        /// Only entries from this UTC time on, e.g. 2026-12-05T11:37:00Z.
        #[arg(long)]
        since: Option<String>,
        /// Most entries shown, at most 1000.
        #[arg(long, default_value_t = 100)]
        limit: u32,
    },
    /// Shows what the automatic activation of the app did and sets
    /// whether the service activates profiles before sign-in.
    Automation {
        #[command(subcommand)]
        action: AutomationAction,
    },
    /// Administration mode: shows what the administrator password protects,
    /// unlocks and locks it, sets and removes the password.
    Admin {
        #[command(subcommand)]
        action: admin::AdminAction,
    },
    /// Deployment on many computers: takes over prepared profiles and
    /// settings, exports the settings of this computer. Needs administrator
    /// rights.
    Deploy {
        #[command(subcommand)]
        action: deploy::DeployAction,
    },
    /// New versions of netmorph: looks for them and installs them through
    /// the service.
    Update {
        #[command(subcommand)]
        action: update::UpdateAction,
    },
    /// Lists the network adapters with type, status and MAC address. Reads
    /// them directly, the service is not needed.
    Adapters {
        /// Also list adapters hidden in the app.
        #[arg(long)]
        all: bool,
        /// Show everything about each adapter instead of the table: IDs,
        /// IPv4 and IPv6 with the data of DHCP, gateways and DNS servers,
        /// the driver with its settings and the bound protocols.
        #[arg(long)]
        details: bool,
        /// Names of the adapters to show, case is ignored; these are shown
        /// even if hidden. Without, all adapters.
        adapters: Vec<String>,
    },
    /// Lists the Wi-Fi access points in range with signal, channel, band,
    /// standard and security, strongest signal first. Scans first, which
    /// takes a few seconds. Reads the system directly, the service is not
    /// needed. The subcommands manage the WLAN profiles of Windows and
    /// connect with them.
    #[command(args_conflicts_with_subcommands = true)]
    Wifi {
        #[command(subcommand)]
        action: Option<wifi_profiles::WifiAction>,
        /// Show what Windows knows from its last scan instead of scanning.
        #[arg(long)]
        no_scan: bool,
        /// Format of the list. Default: by the extension of --output, else
        /// text.
        #[arg(long, value_enum)]
        format: Option<ListFormat>,
        /// Write the list to this file instead of stdout.
        #[arg(long, value_name = "FILE")]
        output: Option<PathBuf>,
        /// Replace the file if it exists.
        #[arg(long, requires = "output")]
        force: bool,
    },
    /// Creates a profile from the current settings of network adapters and
    /// writes it as a profile file to stdout, the result per setting to
    /// stderr. Reads the system directly, the service is not needed. Exit
    /// code 1 if a setting has a warning or failed, 2 if none was captured.
    Capture {
        /// Name of the new profile.
        name: String,
        /// Names of the adapters, case is ignored. Without, the connected
        /// LAN and WLAN adapters not hidden in the app.
        adapters: Vec<String>,
    },
}

/// Format of the list of access points.
/// What `netmorph automation` shows.
#[derive(Debug, Subcommand)]
enum AutomationAction {
    /// Shows the newest entries of the log of the automatic activation,
    /// oldest first, with local times. The app writes it while "Activate
    /// automatically" is on in its settings.
    Log {
        /// Most entries shown, at most 1000.
        #[arg(long, default_value_t = 100)]
        limit: u32,
    },
    /// Reads once what the conditions of the profiles ask for and shows
    /// which are met and which profile the automatic activation would
    /// choose. Scans for access points and pings if conditions ask for it.
    /// Needs the service for the profiles; activates nothing.
    Check,
    /// Shows or sets whether the service activates profiles automatically
    /// while nobody is signed in, e.g. at the sign-in screen after the
    /// start of the computer. It then applies the settings of the computer
    /// only, not those of a user session. The setting is one for the
    /// computer; "netmorph log" shows what the service did.
    BeforeSignIn {
        /// Switch it on or off. Without, the setting is shown.
        #[arg(value_enum)]
        state: Option<Switch>,
    },
}

/// A setting that is on or off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Switch {
    On,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum ListFormat {
    Text,
    Csv,
    Html,
}

impl From<ListFormat> for ExportFormat {
    fn from(format: ListFormat) -> Self {
        match format {
            ListFormat::Text => Self::Text,
            ListFormat::Csv => Self::Csv,
            ListFormat::Html => Self::Html,
        }
    }
}

/// What `import` does with names that are taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum OnConflict {
    Replace,
    KeepBoth,
    Skip,
}

impl From<OnConflict> for Decision {
    fn from(action: OnConflict) -> Self {
        match action {
            OnConflict::Replace => Self::Replace,
            OnConflict::KeepBoth => Self::KeepBoth,
            OnConflict::Skip => Self::Skip,
        }
    }
}

/// Level of a log entry on the command line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Level {
    Debug,
    Info,
    Warning,
    Error,
}

impl From<Level> for LogLevel {
    fn from(level: Level) -> Self {
        match level {
            Level::Debug => Self::Debug,
            Level::Info => Self::Info,
            Level::Warning => Self::Warning,
            Level::Error => Self::Error,
        }
    }
}

fn main() -> ExitCode {
    netmorph_platform::language::set_for_user();
    let cli: Cli = match help::parse(std::env::args_os()) {
        Ok(cli) => cli,
        Err(error) => {
            error.print();
            // Help and version are no error.
            return exit(if error.is_error() {
                ExitStatus::Usage
            } else {
                ExitStatus::Success
            });
        }
    };
    let status = match cli.command {
        Command::Info => {
            print_info();
            ExitStatus::Success
        }
        Command::Status => status(),
        Command::Activate { profiles } => activate(&profiles),
        Command::Profiles => profiles(),
        Command::Export { file, items, force } => export(&file, &items, force),
        Command::Import {
            file,
            group,
            on_conflict,
        } => import(&file, group.as_deref(), on_conflict.map(Decision::from)),
        Command::Encryption { state } => encryption(state),
        Command::Log {
            activation,
            level,
            since,
            limit,
        } => log(LogQuery {
            activation_id: activation,
            min_level: Some(level.into()),
            since,
            limit: Some(limit),
        }),
        Command::Adapters {
            all,
            details,
            adapters: names,
        } => {
            if details {
                adapter_details(all, &names)
            } else {
                adapters(all, &names)
            }
        }
        Command::Automation {
            action: AutomationAction::Log { limit },
        } => wifi_profiles::show_user_log(
            netmorph_platform::automation::log_options(),
            tr!("cli.log-of-the-automation"),
            tr!("cli.the-app-writes-it-while"),
            limit,
        )
        .unwrap_or_else(|status| status),
        Command::Automation {
            action: AutomationAction::Check,
        } => with_connection(|mut connection| async move {
            match read_profiles(&mut connection).await {
                Ok(document) => automation::check(&document),
                Err(status) => status,
            }
        }),
        Command::Automation {
            action: AutomationAction::BeforeSignIn { state },
        } => before_sign_in(state),
        Command::Admin { action } => admin::run(action),
        Command::Deploy { action } => deploy::run(&action),
        Command::Update { action } => update::run(action),
        Command::Wifi {
            action: Some(action),
            ..
        } => wifi_profiles::run(action),
        Command::Wifi {
            action: None,
            no_scan,
            format,
            output,
            force,
        } => wifi_list(
            !no_scan,
            format.map(ExportFormat::from),
            output.as_deref(),
            force,
        ),
        Command::Capture { name, adapters } => capture(&name, &adapters),
    };
    exit(status)
}

fn exit(status: ExitStatus) -> ExitCode {
    ExitCode::from(status.code())
}

fn print_info() {
    let platform = netmorph_platform::current();
    println!("{} {}", netmorph_core::PRODUCT_NAME, netmorph_core::VERSION);
    println!(
        "{}",
        tr!(
            "cli.protocol",
            protocol_version = netmorph_protocol::PROTOCOL_VERSION
        )
    );
    println!(
        "{}",
        tr!(
            "cli.platform",
            name = platform.name,
            supported = if platform.supported {
                tr!("cli.supported")
            } else {
                tr!("common.not-supported")
            }
        )
    );
    match netmorph_platform::data_dir() {
        Ok(dir) => println!("{}", tr!("cli.data-folder", dir = dir.display())),
        Err(error) => println!("{}", tr!("cli.data-folder-error", error)),
    }
}

/// Runs `work` with a connection to the service on a runtime of its own.
fn with_connection<F>(work: impl FnOnce(ServiceConnection) -> F) -> ExitStatus
where
    F: Future<Output = ExitStatus>,
{
    with_runtime(async {
        match client::connect().await {
            Ok(connection) => work(connection).await,
            Err(unavailable) => report_unavailable(&unavailable),
        }
    })
}

/// Runs `work` on a runtime of its own.
fn with_runtime(work: impl Future<Output = ExitStatus>) -> ExitStatus {
    match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime.block_on(work),
        Err(error) => {
            eprintln!("netmorph: {error}");
            ExitStatus::Failed
        }
    }
}

fn status() -> ExitStatus {
    with_connection(|mut connection| async move {
        match tokio::time::timeout(REQUEST_TIMEOUT, connection.service_info()).await {
            Err(_) => report_unavailable(&ServiceUnavailable::NotResponding),
            Ok(Err(error)) => {
                eprintln!("netmorph: {error}");
                ExitStatus::Failed
            }
            Ok(Ok(info)) => {
                for line in status_lines(&info) {
                    println!("{line}");
                }
                // Told by the same service, so a failure here is not one
                // of the status.
                if let Ok(Ok(settings)) =
                    tokio::time::timeout(REQUEST_TIMEOUT, connection.computer_settings()).await
                {
                    println!("{}", before_sign_in_line(settings));
                }
                if let Ok(Ok(encryption)) =
                    tokio::time::timeout(REQUEST_TIMEOUT, connection.profile_encryption()).await
                {
                    println!("{}", encryption_line(encryption));
                }
                if let Ok(Ok(updates)) =
                    tokio::time::timeout(REQUEST_TIMEOUT, connection.updates()).await
                {
                    println!("{}", update::daily_check_line(&updates));
                    if let Some(version) = updates.available {
                        println!("{}", tr!("update.version-is-available", version));
                    }
                }
                ExitStatus::Success
            }
        }
    })
}

/// The line about the automatic activation before sign-in.
fn before_sign_in_line(settings: ComputerSettings) -> String {
    tr!(
        "cli.automatic-activation-before-sign-in",
        state = if settings.automation_before_sign_in {
            tr!("common.on-lower")
        } else {
            tr!("common.off-lower")
        }
    )
}

/// Shows the setting for the automatic activation before sign-in, or
/// changes it first.
fn before_sign_in(state: Option<Switch>) -> ExitStatus {
    with_connection(|mut connection| async move {
        let call = async {
            match state {
                None => connection.computer_settings().await,
                Some(state) => {
                    connection
                        .save_computer_settings(ComputerSettings {
                            automation_before_sign_in: state == Switch::On,
                        })
                        .await
                }
            }
        };
        match tokio::time::timeout(REQUEST_TIMEOUT, call).await {
            Err(_) => report_unavailable(&ServiceUnavailable::NotResponding),
            Ok(Err(error)) => {
                eprintln!("netmorph: {error}");
                ExitStatus::Failed
            }
            Ok(Ok(settings)) => {
                println!("{}", before_sign_in_line(settings));
                ExitStatus::Success
            }
        }
    })
}

/// The line about the encryption of the profile file.
fn encryption_line(encryption: ProfileEncryption) -> String {
    tr!(
        "cli.encryption-of-the-profile-file",
        state = if encryption.enabled {
            tr!("common.on-lower")
        } else {
            tr!("common.off-lower")
        }
    )
}

/// Shows whether the profile file is encrypted, or changes it first.
fn encryption(state: Option<Switch>) -> ExitStatus {
    with_connection(|mut connection| async move {
        let call = async {
            match state {
                None => connection.profile_encryption().await,
                Some(state) => {
                    connection
                        .save_profile_encryption(ProfileEncryption {
                            enabled: state == Switch::On,
                        })
                        .await
                }
            }
        };
        match tokio::time::timeout(REQUEST_TIMEOUT, call).await {
            Err(_) => report_unavailable(&ServiceUnavailable::NotResponding),
            Ok(Err(error)) => {
                eprintln!("netmorph: {error}");
                ExitStatus::Failed
            }
            Ok(Ok(encryption)) => {
                println!("{}", encryption_line(encryption));
                ExitStatus::Success
            }
        }
    })
}

fn activate(arguments: &[String]) -> ExitStatus {
    with_runtime(async {
        let profiles = match client::find_profiles(arguments, REQUEST_TIMEOUT).await {
            Ok(profiles) => profiles,
            Err(not_activated) => return report_not_activated(&not_activated),
        };
        let (cancel_sender, cancel) = tokio::sync::watch::channel(false);
        tokio::spawn(watch_ctrl_c(cancel_sender));
        let mut statuses = Vec::new();
        for profile in &profiles {
            if *cancel.borrow() {
                break;
            }
            let status = activate_one(profile, cancel.clone()).await;
            statuses.push(status);
            if status == CoreStatus::Canceled {
                break;
            }
        }
        let skipped = profiles.len() - statuses.len();
        if skipped > 0 {
            println!(
                "{}",
                if skipped == 1 {
                    tr!("cli.1-more-profile-not-activated").to_owned()
                } else {
                    tr!("cli.more-profiles-not-activated", count = skipped)
                }
            );
        }
        ExitStatus::of_activations(statuses)
    })
}

/// The first Ctrl+C asks to cancel, the second ends the program.
async fn watch_ctrl_c(cancel: tokio::sync::watch::Sender<bool>) {
    if tokio::signal::ctrl_c().await.is_err() {
        return;
    }
    eprintln!("netmorph: {}", tr!("cli.canceling-after-the-running-step"));
    let _ = cancel.send(true);
    if tokio::signal::ctrl_c().await.is_ok() {
        std::process::exit(i32::from(ExitStatus::Canceled.code()));
    }
}

/// Activates one profile with progress on stdout. An activation that does
/// not run to its end counts as failed.
async fn activate_one(
    profile: &SelectedProfile,
    mut cancel: tokio::sync::watch::Receiver<bool>,
) -> CoreStatus {
    let mut progress = Progress::default();
    let mut callbacks = ActivationCallbacks::new(UserSettings, |event| {
        if let Some(line) = progress.line(&event) {
            println!("{line}");
        }
    });
    let canceled = async move {
        if cancel.wait_for(|canceled| *canceled).await.is_err() {
            std::future::pending::<()>().await;
        }
    };
    match client::activate(profile.id, &mut callbacks, canceled).await {
        Ok(report) => {
            println!("{}", summary(&report));
            core_status(report.status)
        }
        Err(error) => {
            eprintln!(
                "netmorph: {}",
                tr!("cli.could-not-be-activated", name = profile.name, error)
            );
            CoreStatus::Failed
        }
    }
}

fn report_not_activated(not_activated: &NotActivated) -> ExitStatus {
    if let NotActivated::Unavailable(unavailable) = not_activated {
        report_unavailable(unavailable);
    }
    let lines = not_activated.messages();
    let skip = usize::from(matches!(not_activated, NotActivated::Unavailable(_)));
    for line in &lines[skip..] {
        eprintln!("netmorph: {line}");
    }
    not_activated.exit_status()
}

/// Reads the profiles from the service, or reports why not.
async fn read_profiles(connection: &mut ServiceConnection) -> Result<ProfileDocument, ExitStatus> {
    let profiles = match tokio::time::timeout(REQUEST_TIMEOUT, connection.profiles()).await {
        Err(_) => return Err(report_unavailable(&ServiceUnavailable::NotResponding)),
        Ok(Err(error)) => {
            eprintln!("netmorph: {error}");
            return Err(ExitStatus::Failed);
        }
        Ok(Ok(profiles)) => profiles,
    };
    client::read_document(&profiles.document).map_err(|error| {
        eprintln!(
            "netmorph: {}",
            tr!("cli.the-profiles-cannot-be-read", error)
        );
        ExitStatus::Failed
    })
}

fn profiles() -> ExitStatus {
    with_connection(|mut connection| async move {
        match read_profiles(&mut connection).await {
            Ok(document) => {
                for line in profile_lines(&profile_listing(&document)) {
                    println!("{line}");
                }
                ExitStatus::Success
            }
            Err(status) => status,
        }
    })
}

/// `1 profile` or `3 profiles`.
fn count_profiles(count: usize) -> String {
    if count == 1 {
        tr!("common.1-profile").to_owned()
    } else {
        tr!("common.count-profiles", count)
    }
}

/// `1 setting` or `3 settings`.
fn count_settings(count: usize) -> String {
    if count == 1 {
        tr!("main-window.1-setting").to_owned()
    } else {
        tr!("main-window.settings", count)
    }
}

fn export(file: &Path, items: &[String], force: bool) -> ExitStatus {
    with_connection(|mut connection| async move {
        let document = match read_profiles(&mut connection).await {
            Ok(document) => document,
            Err(status) => return status,
        };
        let content = if items.is_empty() {
            document
        } else {
            let ids = match select_items(&document, items) {
                Ok(ids) => ids,
                Err(errors) => {
                    for error in errors {
                        eprintln!("netmorph: {error}");
                    }
                    eprintln!("netmorph: {}", tr!("cli.nothing-was-exported"));
                    return ExitStatus::ProfileNotFound;
                }
            };
            match exchange::selection(&document, &ids) {
                Ok(content) => content,
                Err(error) => {
                    eprintln!("netmorph: {error}");
                    return ExitStatus::Failed;
                }
            }
        };
        let export = match exchange::to_text(&content) {
            Ok(export) => export,
            Err(error) => {
                eprintln!("netmorph: {error}");
                return ExitStatus::Failed;
            }
        };
        let to_stdout = file == Path::new("-");
        if to_stdout {
            print!("{}", export.text);
        } else if let Err(error) = exchange::write_file(file, &export.text, force) {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                eprintln!(
                    "netmorph: {}",
                    tr!(
                        "common.exists-already-force-overwrites-it",
                        file = file.display()
                    )
                );
            } else {
                eprintln!(
                    "netmorph: {}",
                    tr!("common.cannot-write", file = file.display(), error)
                );
            }
            return ExitStatus::Failed;
        }
        // With the file on stdout the remarks go to stderr.
        let profiles = count_profiles(content.all_profiles().len());
        let mut lines = vec![if to_stdout {
            tr!("cli.exported", profiles)
        } else {
            tr!("cli.exported-to", profiles, file = file.display())
        }];
        if export.removed_secrets > 0 {
            lines.push(tr!(
                "cli.passwords-are-not-exported-without",
                settings = count_settings(export.removed_secrets)
            ));
        }
        for line in lines {
            if to_stdout {
                eprintln!("netmorph: {line}");
            } else {
                println!("{line}");
            }
        }
        ExitStatus::Success
    })
}

fn import(file: &Path, group: Option<&str>, on_conflict: Option<Decision>) -> ExitStatus {
    let mut content = match exchange::read_file(file) {
        Ok(content) => content,
        Err(error) => {
            eprintln!("netmorph: '{}': {error}", file.display());
            return ExitStatus::Failed;
        }
    };
    // The file can come from this computer: its IDs may be in use.
    exchange::renew_ids(&mut content);
    with_connection(|mut connection| async move {
        let document = match read_profiles(&mut connection).await {
            Ok(document) => document,
            Err(status) => return status,
        };
        let group = match group
            .map(|group| select_group(&document, group))
            .transpose()
        {
            Ok(group) => group,
            Err(error) => {
                eprintln!("netmorph: {error}");
                eprintln!("netmorph: {}", tr!("cli.nothing-was-imported"));
                return ExitStatus::ProfileNotFound;
            }
        };
        let conflicts = match exchange::conflicts(&document, group, &content) {
            Ok(conflicts) => conflicts,
            Err(error) => {
                eprintln!("netmorph: {error}");
                return ExitStatus::Failed;
            }
        };
        let decisions = match on_conflict {
            Some(decision) => exchange::decide(&conflicts, |_| Some(decision)),
            None if conflicts.is_empty() => Some(HashMap::new()),
            None if std::io::stdin().is_terminal() => {
                let stdin = std::io::stdin();
                let mut input = stdin.lock();
                exchange::decide(&conflicts, |conflict| {
                    ask(conflict, &mut input, &mut std::io::stderr())
                })
            }
            None => {
                for conflict in conflicts.iter().filter(|c| c.inside.is_none()) {
                    eprintln!("netmorph: {}", tr!("cli.exists-already", conflict));
                }
                eprintln!("netmorph: {}", tr!("cli.nothing-was-imported-say-what"));
                return ExitStatus::Failed;
            }
        };
        let Some(decisions) = decisions else {
            eprintln!("netmorph: {}", tr!("cli.nothing-was-imported"));
            return ExitStatus::Canceled;
        };
        // The same import on the copy read here tells what the service does.
        let mut preview = document;
        let merged = match exchange::merge(&mut preview, group, content.clone(), &decisions) {
            Ok(merged) => merged,
            Err(error) => {
                eprintln!("netmorph: {error}");
                return ExitStatus::Failed;
            }
        };
        if merged.is_empty() {
            println!(
                "{}",
                tr!("common.nothing-imported", merged = merged.describe())
            );
            return ExitStatus::Success;
        }
        let args = match client::import_args(&content, group, &decisions) {
            Ok(args) => args,
            Err(error) => {
                eprintln!("netmorph: {error}");
                return ExitStatus::Failed;
            }
        };
        match tokio::time::timeout(REQUEST_TIMEOUT, connection.import_items(args)).await {
            Err(_) => report_unavailable(&ServiceUnavailable::NotResponding),
            Ok(Err(error)) => {
                eprintln!("netmorph: {}", tr!("cli.not-imported", error));
                ExitStatus::Failed
            }
            Ok(Ok(_)) => {
                println!("{}", tr!("common.imported", merged = merged.describe()));
                ExitStatus::Success
            }
        }
    })
}

/// Asks what to do with a conflict until the answer is one of the choices.
/// `None` if the user gives up or the input ends.
fn ask(
    conflict: &Conflict,
    input: &mut impl std::io::BufRead,
    output: &mut impl std::io::Write,
) -> Option<Decision> {
    let replace = match conflict.kind {
        ItemKind::Group => tr!("cli.merge-into-it"),
        _ => tr!("cli.replace-it"),
    };
    loop {
        let _ = write!(
            output,
            "{}",
            tr!("cli.exists-already-k-eep-both", conflict, replace)
        );
        let _ = output.flush();
        let mut line = String::new();
        if input.read_line(&mut line).ok()? == 0 {
            return None;
        }
        match line.trim().to_lowercase().as_str() {
            "r" | "replace" | "m" | "merge" => return Some(Decision::Replace),
            "k" | "keep" | "keep both" | "keep-both" => return Some(Decision::KeepBoth),
            "s" | "skip" => return Some(Decision::Skip),
            "a" | "abort" => return None,
            _ => {}
        }
    }
}

/// Table of the profiles with a header.
fn profile_lines(listing: &[ProfileListing]) -> Vec<String> {
    let rows: Vec<[String; 3]> = std::iter::once([
        tr!("common.name").to_owned(),
        tr!("common.group").to_owned(),
        "ID".to_owned(),
    ])
    .chain(listing.iter().map(|row| {
        [
            row.name.clone(),
            if row.group.is_empty() {
                "-".to_owned()
            } else {
                row.group.clone()
            },
            row.id.to_string(),
        ]
    }))
    .collect();
    table(&rows)
}

/// Columns padded to the widest cell, the last one without padding.
fn table<const N: usize>(rows: &[[String; N]]) -> Vec<String> {
    let mut widths = [0; N];
    for row in rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.chars().count());
        }
    }
    rows.iter()
        .map(|row| {
            let mut line = String::new();
            for (index, (cell, width)) in row.iter().zip(widths).enumerate() {
                line.push_str(cell);
                if index + 1 < N {
                    line.push_str(&" ".repeat(width - cell.chars().count() + 2));
                }
            }
            line.trim_end().to_owned()
        })
        .collect()
}

fn log(query: LogQuery) -> ExitStatus {
    with_connection(|mut connection| async move {
        match tokio::time::timeout(REQUEST_TIMEOUT, connection.log(query)).await {
            Err(_) => report_unavailable(&ServiceUnavailable::NotResponding),
            Ok(Err(error)) => {
                eprintln!("netmorph: {error}");
                ExitStatus::Failed
            }
            Ok(Ok(entries)) => {
                for entry in &entries {
                    println!("{}", log_line(entry));
                }
                ExitStatus::Success
            }
        }
    })
}

fn adapters(all: bool, names: &[String]) -> ExitStatus {
    let adapters = match netmorph_platform::adapters::list() {
        Ok(adapters) => adapters,
        Err(error) => {
            eprintln!("netmorph: {error}");
            return ExitStatus::Failed;
        }
    };
    let preferences = netmorph_platform::preferences_path()
        .map(|path| UserPreferences::load(&path))
        .unwrap_or_default();
    let shown = match shown_adapters(adapters.iter(), names, &preferences, all, |adapter| adapter) {
        Ok(shown) => shown,
        Err(error) => {
            eprintln!("netmorph: {error}");
            return ExitStatus::Failed;
        }
    };
    // Named adapters are listed even if hidden, then marked.
    for line in adapter_lines(shown, &preferences, all || !names.is_empty()) {
        println!("{line}");
    }
    ExitStatus::Success
}

/// `netmorph adapters --details`: everything about the adapters as text.
fn adapter_details(all: bool, names: &[String]) -> ExitStatus {
    let details = match netmorph_platform::adapter_details::read() {
        Ok(details) => details,
        Err(error) => {
            eprintln!("netmorph: {error}");
            return ExitStatus::Failed;
        }
    };
    let preferences = netmorph_platform::preferences_path()
        .map(|path| UserPreferences::load(&path))
        .unwrap_or_default();
    let shown = match shown_adapters(details.iter(), names, &preferences, all, |details| {
        &details.adapter
    }) {
        Ok(shown) => shown,
        Err(error) => {
            eprintln!("netmorph: {error}");
            return ExitStatus::Failed;
        }
    };
    print!(
        "{}",
        netmorph_core::adapter_details::text(shown, netmorph_platform::utc_offset_minutes())
    );
    ExitStatus::Success
}

/// The adapters to show: the named ones in the order of the names, without
/// names all, hidden ones only with `all`. An unknown name is an error.
fn shown_adapters<'a, T>(
    items: impl Iterator<Item = &'a T> + Clone,
    names: &[String],
    preferences: &UserPreferences,
    all: bool,
    adapter: impl Fn(&T) -> &NetworkAdapter,
) -> Result<Vec<&'a T>, String> {
    if names.is_empty() {
        return Ok(items
            .filter(|item| all || !preferences.hidden_adapters.contains(&adapter(item).id))
            .collect());
    }
    names
        .iter()
        .map(|name| {
            items
                .clone()
                .find(|item| adapter(item).name.eq_ignore_ascii_case(name))
                .ok_or_else(|| tr!("cli.no-network-adapter-is-named", name))
        })
        .collect()
}

/// The format of a list: the one asked for, else by the extension of the
/// file, else text.
fn list_format(format: Option<ExportFormat>, output: Option<&Path>) -> ExportFormat {
    format
        .or_else(|| output.and_then(ExportFormat::of_path))
        .unwrap_or(ExportFormat::Text)
}

fn wifi_list(
    scan: bool,
    format: Option<ExportFormat>,
    output: Option<&Path>,
    force: bool,
) -> ExitStatus {
    let result = if scan {
        netmorph_platform::wifi::scan(netmorph_platform::wifi::SCAN_TIMEOUT)
    } else {
        netmorph_platform::wifi::access_points()
    };
    let access_points = match result {
        Ok(access_points) => access_points,
        Err(error) => {
            eprintln!("netmorph: {error}");
            return ExitStatus::Failed;
        }
    };
    let notes = netmorph_platform::wifi::notes_path()
        .map(|path| wifi::Notes::load(&path))
        .unwrap_or_default();
    let text = wifi::export(&access_points, &notes, list_format(format, output));
    match output {
        None => print!("{text}"),
        Some(path) => {
            if let Err(error) = exchange::write_file(path, &text, force) {
                if error.kind() == std::io::ErrorKind::AlreadyExists {
                    eprintln!(
                        "netmorph: {}",
                        tr!("cli.exists-use-force-to-replace", path = path.display())
                    );
                } else {
                    eprintln!(
                        "netmorph: {}",
                        tr!("common.cannot-be-written", path = path.display(), error)
                    );
                }
                return ExitStatus::Failed;
            }
            eprintln!(
                "{}",
                tr!(
                    "cli.access-points-written-to",
                    count = access_points.len(),
                    path = path.display()
                )
            );
        }
    }
    ExitStatus::Success
}

fn capture(name: &str, names: &[String]) -> ExitStatus {
    let name = name.trim();
    if name.is_empty() {
        eprintln!("netmorph: {}", tr!("cli.the-profile-needs-a-name"));
        return ExitStatus::Usage;
    }
    let adapters = match netmorph_platform::adapters::list() {
        Ok(adapters) => adapters,
        Err(error) => {
            eprintln!("netmorph: {error}");
            return ExitStatus::Failed;
        }
    };
    let preferences = netmorph_platform::preferences_path()
        .map(|path| UserPreferences::load(&path))
        .unwrap_or_default();
    let chosen = match chosen_adapters(&adapters, names, &preferences) {
        Ok(chosen) => chosen,
        Err(error) => {
            eprintln!("netmorph: {error}");
            return ExitStatus::Failed;
        }
    };
    let (profile, entries) = capture::new_profile(name, &chosen, &LocalState);
    for entry in &entries {
        eprintln!("{}", capture_line(entry));
    }
    if profile.subprofiles.is_empty() {
        eprintln!("netmorph: {}", tr!("cli.no-setting-could-be-captured"));
        return ExitStatus::Failed;
    }
    let document = ProfileDocument {
        groups: Vec::new(),
        profiles: vec![profile],
    };
    match Format::CURRENT.to_json(&document) {
        Ok(json) => print!("{json}"),
        Err(error) => {
            eprintln!("netmorph: {error}");
            return ExitStatus::Failed;
        }
    }
    let complete = entries
        .iter()
        .all(|entry| entry.status == CaptureStatus::Captured);
    if complete {
        ExitStatus::Success
    } else {
        ExitStatus::Warning
    }
}

/// The adapters named on the command line, without names the default ones
/// of [`capture::default_adapters`].
fn chosen_adapters(
    adapters: &[NetworkAdapter],
    names: &[String],
    preferences: &UserPreferences,
) -> Result<Vec<NetworkAdapter>, String> {
    if names.is_empty() {
        let chosen = capture::default_adapters(adapters, &preferences.hidden_adapters);
        if chosen.is_empty() {
            return Err(tr!("cli.no-connected-lan-or-wlan").to_owned());
        }
        return Ok(chosen);
    }
    let mut chosen: Vec<NetworkAdapter> = Vec::new();
    for name in names {
        let adapter = adapters
            .iter()
            .find(|adapter| adapter.name.to_lowercase() == name.to_lowercase())
            .ok_or_else(|| tr!("cli.no-network-adapter", name))?;
        if !chosen.iter().any(|known| known.id == adapter.id) {
            chosen.push(adapter.clone());
        }
    }
    Ok(chosen)
}

/// Result of one setting, e.g. `ipv4 captured: Ethernet 5`.
fn capture_line(entry: &CaptureEntry) -> String {
    format!(
        "{} {}: {}",
        entry.kind,
        entry.status,
        entry.message.as_deref().unwrap_or(&entry.subprofile)
    )
}

/// Table of the adapters, with a header. Hidden adapters only with `all`,
/// then marked.
fn adapter_lines<'a>(
    adapters: impl IntoIterator<Item = &'a NetworkAdapter>,
    preferences: &UserPreferences,
    all: bool,
) -> Vec<String> {
    let mut rows = vec![[
        tr!("common.name").to_owned(),
        tr!("common.type").to_owned(),
        tr!("common.status").to_owned(),
        tr!("common.mac-address").to_owned(),
        tr!("common.description").to_owned(),
    ]];
    for adapter in adapters {
        let hidden = preferences.hidden_adapters.contains(&adapter.id);
        if hidden && !all {
            continue;
        }
        rows.push([
            if hidden {
                tr!("cli.hidden", name = adapter.name)
            } else {
                adapter.name.clone()
            },
            adapter.kind.to_string(),
            adapter.status.to_string(),
            adapter
                .mac_address
                .map_or_else(|| "-".to_owned(), |address| address.to_string()),
            adapter.description.clone(),
        ]);
    }
    table(&rows)
}

/// Turns the events of an activation into lines for the console.
#[derive(Debug, Default)]
struct Progress {
    steps: Vec<StepInfo>,
}

impl Progress {
    fn line(&mut self, event: &Event) -> Option<String> {
        match event {
            Event::ActivationPlanned {
                profile_name,
                steps,
                ..
            } => {
                self.steps = steps.clone();
                Some(if steps.len() == 1 {
                    tr!("cli.activating-1-step", name = profile_name)
                } else {
                    tr!(
                        "cli.activating-steps",
                        name = profile_name,
                        count = steps.len()
                    )
                })
            }
            Event::Waiting { index, seconds, .. } => Some(tr!(
                "common.waiting-s-before-step",
                seconds,
                index = index + 1
            )),
            Event::StepStarted { .. } => None,
            Event::StepCompleted { step, .. } => {
                let title = self
                    .steps
                    .iter()
                    .find(|info| info.index == step.index)
                    .map_or("", |info| info.title.as_str());
                let width = StepStatus::ALL
                    .iter()
                    .map(|status| status.label().chars().count())
                    .max()
                    .unwrap_or_default();
                let mut line = format!(
                    "[{}/{}] {:<width$} {title}",
                    step.index + 1,
                    self.steps.len(),
                    step.status.label()
                );
                if let Some(message) = &step.message {
                    line.push_str(&format!(": {message}"));
                }
                Some(line)
            }
        }
    }
}

fn summary(report: &ActivationReport) -> String {
    tr!(
        "cli.activation-of-activation",
        profile_name = report.profile_name,
        status = report.status.label(),
        activation_id = report.activation_id
    )
}

fn core_status(status: StepStatus) -> CoreStatus {
    match status {
        StepStatus::Succeeded => CoreStatus::Succeeded,
        StepStatus::Skipped => CoreStatus::Skipped,
        StepStatus::Warning => CoreStatus::Warning,
        StepStatus::Failed => CoreStatus::Failed,
        StepStatus::Canceled => CoreStatus::Canceled,
    }
}

fn log_line(entry: &LogEntry) -> String {
    let level = match entry.level {
        LogLevel::Debug => "debug",
        LogLevel::Info => "info",
        LogLevel::Warning => "warning",
        LogLevel::Error => "error",
    };
    let mut line = format!(
        "{} {level:<7} {}: {}",
        entry.time, entry.category, entry.message
    );
    if let Some(id) = &entry.activation_id {
        line.push_str(&tr!("common.activation", id));
    }
    for (key, value) in &entry.fields {
        match value {
            Value::String(text) => line.push_str(&format!(" {key}={text:?}")),
            other => line.push_str(&format!(" {key}={other}")),
        }
    }
    line
}

fn report_unavailable(unavailable: &ServiceUnavailable) -> ExitStatus {
    eprintln!("netmorph: {unavailable}");
    if unavailable.can_start() {
        eprintln!("{}", tr!("cli.start-it-from-an-elevated"));
    }
    ExitStatus::ServiceUnavailable
}

fn status_lines(info: &ServiceInfo) -> Vec<String> {
    let caller = &info.caller;
    let mut lines = vec![
        tr!(
            "cli.service-protocol",
            product_name = netmorph_core::PRODUCT_NAME,
            version = info.version,
            protocol_version = info.protocol_version
        ),
        tr!(
            "cli.caller-session-process",
            account = caller.account,
            sid = caller.sid,
            session = caller.session_id,
            process = caller.process_id,
            elevated = if caller.elevated {
                tr!("cli.elevated")
            } else {
                tr!("cli.not-elevated")
            }
        ),
        match &info.store {
            StoreState::Loaded { profiles } => tr!("cli.profiles", profiles),
            StoreState::Unreadable { reason } => {
                tr!("cli.profiles-profile-file-unreadable-it", reason)
            }
            StoreState::Unavailable { reason } => {
                tr!("cli.profiles-data-folder-unavailable", reason)
            }
        },
    ];
    if let Some(central) = &info.central {
        lines.push(tr!(
            "cli.central-profiles-from",
            profiles = central.profiles,
            path = central
                .path
                .as_deref()
                .unwrap_or(tr!("cli.an-earlier-reading"))
        ));
        match (&central.problem, &central.last_read) {
            (Some(problem), _) => lines.push(tr!("cli.not-readable-now", problem)),
            (None, Some(time)) => lines.push(tr!("cli.last-read", time = local_time(time))),
            (None, None) => lines.push(tr!("cli.not-read-yet-since-the").to_owned()),
        }
    }
    lines
}

/// A time of the service in local time.
fn local_time(time: &str) -> String {
    netmorph_core::log::display_time(time, netmorph_platform::utc_offset_minutes())
        .unwrap_or_else(|| time.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;
    use netmorph_core::adapter::{AdapterKind, AdapterStatus};
    use netmorph_core::profile::ItemId;
    use netmorph_protocol::message::{Caller, CentralState};

    #[test]
    fn command_line_definition_is_valid() {
        Cli::command().debug_assert();
        assert_eq!(help::differences(&Cli::command()), [""; 0]);
    }

    #[test]
    fn info_is_parsed() {
        let cli = Cli::try_parse_from(["netmorph", "info"]).unwrap();
        assert!(matches!(cli.command, Command::Info));
    }

    #[test]
    fn status_is_parsed() {
        let cli = Cli::try_parse_from(["netmorph", "status"]).unwrap();
        assert!(matches!(cli.command, Command::Status));
    }

    #[test]
    fn status_shows_service_caller_and_profiles() {
        let mut info = ServiceInfo {
            version: "0.1.0".to_owned(),
            protocol_version: 2,
            caller: Caller {
                account: r"HOST\user".to_owned(),
                sid: "S-1-5-21-1".to_owned(),
                elevated: false,
                session_id: 1,
                process_id: 42,
            },
            store: StoreState::Unreadable {
                reason: "bad".to_owned(),
            },
            central: None,
        };
        assert_eq!(
            status_lines(&info),
            [
                "Service: netmorph 0.1.0 (protocol 2)",
                r"Caller: HOST\user (S-1-5-21-1), session 1, process 42, not elevated",
                "Profiles: profile file unreadable, it is not overwritten: bad",
            ]
        );

        info.central = Some(CentralState {
            path: Some(r"\\server\share\profiles.json".to_owned()),
            profiles: 2,
            last_read: None,
            problem: Some("not found".to_owned()),
        });
        assert_eq!(
            status_lines(&info)[3..],
            [
                r"Central profiles: 2 from \\server\share\profiles.json",
                "  Not readable now: not found",
            ]
        );
    }

    #[test]
    fn activate_and_log_are_parsed() {
        let cli = Cli::try_parse_from(["netmorph", "activate", "Office", "Line 1"]).unwrap();
        assert!(
            matches!(cli.command, Command::Activate { profiles } if profiles == ["Office", "Line 1"])
        );
        let cli =
            Cli::try_parse_from(["netmorph", "log", "--level", "warning", "--limit", "5"]).unwrap();
        assert!(matches!(
            cli.command,
            Command::Log {
                level: Level::Warning,
                limit: 5,
                activation: None,
                since: None,
            }
        ));
    }

    #[test]
    fn progress_shows_one_line_per_step() {
        use netmorph_protocol::message::{StepContext, StepReport};
        let mut progress = Progress::default();
        let planned = Event::ActivationPlanned {
            activation_id: "a".to_owned(),
            profile_id: "p".to_owned(),
            profile_name: "Machine 1".to_owned(),
            steps: vec![StepInfo {
                index: 0,
                title: "IPv4 LAN".to_owned(),
                subprofile: "LAN".to_owned(),
                context: StepContext::Service,
                delay_seconds: 0,
            }],
        };
        assert_eq!(
            progress.line(&planned).as_deref(),
            Some("Activating 'Machine 1', 1 step")
        );
        let started = Event::StepStarted {
            activation_id: "a".to_owned(),
            index: 0,
        };
        assert_eq!(progress.line(&started), None);
        let completed = Event::StepCompleted {
            activation_id: "a".to_owned(),
            step: StepReport {
                index: 0,
                status: StepStatus::Failed,
                message: Some("no adapter".to_owned()),
                duration_ms: 3,
            },
        };
        assert_eq!(
            progress.line(&completed).as_deref(),
            Some("[1/1] failed    IPv4 LAN: no adapter")
        );
    }

    #[test]
    fn activation_status_gives_the_exit_code() {
        let code = |statuses: &[StepStatus]| {
            ExitStatus::of_activations(statuses.iter().copied().map(core_status)).code()
        };
        assert_eq!(code(&[StepStatus::Succeeded, StepStatus::Skipped]), 0);
        assert_eq!(code(&[StepStatus::Warning]), 1);
        assert_eq!(code(&[StepStatus::Failed, StepStatus::Warning]), 2);
        assert_eq!(code(&[StepStatus::Canceled, StepStatus::Failed]), 3);
    }

    #[test]
    fn wrong_arguments_give_exit_code_6_and_help_0() {
        let error = Cli::try_parse_from(["netmorph", "teleport"]).unwrap_err();
        assert!(error.use_stderr());
        let error = Cli::try_parse_from(["netmorph", "activate"]).unwrap_err();
        assert!(error.use_stderr());
        let error = Cli::try_parse_from(["netmorph", "--help"]).unwrap_err();
        assert!(!error.use_stderr());
        assert_eq!(ExitStatus::Usage.code(), 6);
    }

    #[test]
    fn help_lists_the_exit_codes() {
        let help = Cli::command().render_help().to_string();
        assert!(help.contains("5  profile or group not found"), "{help}");
    }

    #[test]
    fn profiles_are_listed_as_table() {
        use netmorph_core::profile::ItemId;
        let id: ItemId = "1a2b3c4d-0000-4000-8000-000000000001".parse().unwrap();
        let listing = [
            ProfileListing {
                name: "Office".to_owned(),
                group: "Plant / Line 1".to_owned(),
                id,
            },
            ProfileListing {
                name: "DHCP".to_owned(),
                group: String::new(),
                id,
            },
        ];
        assert_eq!(
            profile_lines(&listing),
            [
                "Name    Group           ID",
                "Office  Plant / Line 1  1a2b3c4d-0000-4000-8000-000000000001",
                "DHCP    -               1a2b3c4d-0000-4000-8000-000000000001",
            ]
        );
        let cli = Cli::try_parse_from(["netmorph", "profiles"]).unwrap();
        assert!(matches!(cli.command, Command::Profiles));
    }

    #[test]
    fn export_and_import_are_parsed() {
        let cli = Cli::try_parse_from(["netmorph", "export", "out.json"]).unwrap();
        assert!(matches!(
            cli.command,
            Command::Export { file, items, force: false }
                if file == Path::new("out.json") && items.is_empty()
        ));
        let cli =
            Cli::try_parse_from(["netmorph", "export", "-", "Plant A", "DHCP", "--force"]).unwrap();
        assert!(matches!(
            cli.command,
            Command::Export { items, force: true, .. } if items == ["Plant A", "DHCP"]
        ));
        let cli = Cli::try_parse_from(["netmorph", "import", "in.json"]).unwrap();
        assert!(matches!(
            cli.command,
            Command::Import {
                group: None,
                on_conflict: None,
                ..
            }
        ));
        let cli = Cli::try_parse_from([
            "netmorph",
            "import",
            "in.json",
            "--group",
            "Plant A",
            "--on-conflict",
            "keep-both",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Command::Import { group: Some(group), on_conflict: Some(OnConflict::KeepBoth), .. }
                if group == "Plant A"
        ));
        assert!(
            Cli::try_parse_from(["netmorph", "import", "in.json", "--on-conflict", "x"]).is_err()
        );
        assert!(Cli::try_parse_from(["netmorph", "export"]).is_err());
    }

    #[test]
    fn conflicts_are_asked_until_the_answer_fits() {
        let conflict = |kind| Conflict {
            id: ItemId::random(),
            kind,
            name: "Line 1".to_owned(),
            existing: ItemId::random(),
            place: vec!["Plant A".to_owned()],
            inside: None,
        };
        let mut output = Vec::new();
        let mut input = std::io::Cursor::new("x\n\nK\n");
        assert_eq!(
            ask(&conflict(ItemKind::Profile), &mut input, &mut output),
            Some(Decision::KeepBoth)
        );
        let question = "profile 'Line 1' in 'Plant A' exists already: [r]eplace it, [k]eep both, \
                        [s]kip or [a]bort? ";
        assert_eq!(String::from_utf8(output).unwrap(), question.repeat(3));
        let mut output = Vec::new();
        let mut input = std::io::Cursor::new("m\n");
        assert_eq!(
            ask(&conflict(ItemKind::Group), &mut input, &mut output),
            Some(Decision::Replace)
        );
        assert!(
            String::from_utf8(output)
                .unwrap()
                .contains("group 'Line 1' in 'Plant A' exists already: [m]erge into it,")
        );
        for text in ["a\n", "", "skip"] {
            let mut input = std::io::Cursor::new(text);
            let answer = ask(&conflict(ItemKind::Profile), &mut input, &mut Vec::new());
            assert_eq!(
                answer,
                (text == "skip").then_some(Decision::Skip),
                "{text:?}"
            );
        }
    }

    #[test]
    fn log_line_shows_values() {
        let mut fields = serde_json::Map::new();
        fields.insert("status".to_owned(), "failed".into());
        fields.insert("durationMs".to_owned(), 12.into());
        let entry = LogEntry {
            time: "2026-12-05T11:37:00.042Z".to_owned(),
            level: LogLevel::Error,
            category: "activation".to_owned(),
            message: "Step 1 failed: IPv4 LAN".to_owned(),
            activation_id: Some("a1".to_owned()),
            fields,
        };
        assert_eq!(
            log_line(&entry),
            r#"2026-12-05T11:37:00.042Z error   activation: Step 1 failed: IPv4 LAN [activation a1] status="failed" durationMs=12"#
        );
    }

    #[test]
    fn adapters_are_listed_as_table_without_hidden_ones() {
        use netmorph_core::adapter::MacAddress;

        let adapter = |id: &str, name: &str, kind, status, mac| NetworkAdapter {
            id: id.parse().unwrap(),
            name: name.to_owned(),
            description: format!("{name} driver"),
            kind,
            status,
            mac_address: mac,
            permanent_mac_address: None,
        };
        let adapters = [
            adapter(
                "2b3c4d5e-0000-4000-8000-000000000001",
                "Ethernet",
                AdapterKind::Lan,
                AdapterStatus::Connected,
                Some(MacAddress::new([0, 0x11, 0x22, 0x33, 0x44, 0x55])),
            ),
            adapter(
                "3c4d5e6f-0000-4000-8000-000000000001",
                "VMnet1",
                AdapterKind::Virtual,
                AdapterStatus::NotPresent,
                None,
            ),
        ];
        let mut preferences = UserPreferences::default();
        preferences.set_adapter_hidden(adapters[1].id, true);
        assert_eq!(
            adapter_lines(&adapters, &preferences, false),
            [
                "Name      Type  Status     MAC address        Description",
                "Ethernet  LAN   Connected  00-11-22-33-44-55  Ethernet driver",
            ]
        );
        assert_eq!(
            adapter_lines(&adapters, &preferences, true)[2],
            "VMnet1 (hidden)  Virtual  Not present  -                  VMnet1 driver"
        );
        let cli = Cli::try_parse_from(["netmorph", "adapters", "--all"]).unwrap();
        assert!(matches!(
            cli.command,
            Command::Adapters {
                all: true,
                details: false,
                ..
            }
        ));

        // Without names the hidden adapter is left out, a name shows it.
        let names = |shown: Vec<&NetworkAdapter>| -> Vec<String> {
            shown.iter().map(|adapter| adapter.name.clone()).collect()
        };
        let shown = |names: &[&str], all: bool| {
            let names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
            shown_adapters(adapters.iter(), &names, &preferences, all, |adapter| {
                adapter
            })
        };
        assert_eq!(names(shown(&[], false).unwrap()), ["Ethernet"]);
        assert_eq!(names(shown(&[], true).unwrap()), ["Ethernet", "VMnet1"]);
        assert_eq!(
            names(shown(&["vmnet1", "ETHERNET"], false).unwrap()),
            ["VMnet1", "Ethernet"]
        );
        assert_eq!(
            shown(&["Ethernet", "WLAN"], false).unwrap_err(),
            "no network adapter is named 'WLAN'"
        );
    }

    #[test]
    fn adapter_details_are_asked_for_with_names() {
        let cli = Cli::try_parse_from(["netmorph", "adapters", "--details", "Ethernet", "WLAN 2"])
            .unwrap();
        let Command::Adapters {
            all,
            details,
            adapters,
        } = cli.command
        else {
            panic!("not the adapters command");
        };
        assert!(details && !all);
        assert_eq!(adapters, ["Ethernet", "WLAN 2"]);
    }

    #[test]
    fn wifi_is_parsed_and_the_format_follows_the_file() {
        let cli = Cli::try_parse_from(["netmorph", "wifi"]).unwrap();
        assert!(matches!(
            cli.command,
            Command::Wifi {
                action: None,
                no_scan: false,
                format: None,
                output: None,
                force: false,
            }
        ));
        let cli = Cli::try_parse_from([
            "netmorph",
            "wifi",
            "--no-scan",
            "--format",
            "csv",
            "--output",
            "a.txt",
            "--force",
        ])
        .unwrap();
        let Command::Wifi {
            action: None,
            no_scan: true,
            format: Some(ListFormat::Csv),
            output: Some(output),
            force: true,
        } = cli.command
        else {
            panic!("{:?}", cli.command);
        };
        assert_eq!(
            list_format(Some(ExportFormat::Csv), Some(&output)),
            ExportFormat::Csv
        );
        assert_eq!(list_format(None, Some(&output)), ExportFormat::Text);
        assert_eq!(
            list_format(None, Some(Path::new("list.html"))),
            ExportFormat::Html
        );
        assert_eq!(
            list_format(None, Some(Path::new("list"))),
            ExportFormat::Text
        );
        assert_eq!(list_format(None, None), ExportFormat::Text);
        // --force makes sense only with a file.
        assert!(Cli::try_parse_from(["netmorph", "wifi", "--force"]).is_err());
    }

    #[test]
    fn automation_log_is_parsed() {
        let cli = Cli::try_parse_from(["netmorph", "automation", "log"]).unwrap();
        assert!(matches!(
            cli.command,
            Command::Automation {
                action: AutomationAction::Log { limit: 100 }
            }
        ));
        let cli = Cli::try_parse_from(["netmorph", "automation", "log", "--limit", "7"]).unwrap();
        assert!(matches!(
            cli.command,
            Command::Automation {
                action: AutomationAction::Log { limit: 7 }
            }
        ));
        let cli = Cli::try_parse_from(["netmorph", "automation", "check"]).unwrap();
        assert!(matches!(
            cli.command,
            Command::Automation {
                action: AutomationAction::Check
            }
        ));
        assert!(Cli::try_parse_from(["netmorph", "automation"]).is_err());
    }

    #[test]
    fn before_sign_in_is_shown_or_set() {
        let state = |arguments: &[&str]| {
            let cli = Cli::try_parse_from(
                ["netmorph", "automation", "before-sign-in"]
                    .iter()
                    .chain(arguments),
            )
            .unwrap();
            match cli.command {
                Command::Automation {
                    action: AutomationAction::BeforeSignIn { state },
                } => state,
                other => panic!("unexpected {other:?}"),
            }
        };
        assert_eq!(state(&[]), None);
        assert_eq!(state(&["on"]), Some(Switch::On));
        assert_eq!(state(&["off"]), Some(Switch::Off));
        assert!(
            Cli::try_parse_from(["netmorph", "automation", "before-sign-in", "maybe"]).is_err()
        );
        assert_eq!(
            before_sign_in_line(ComputerSettings {
                automation_before_sign_in: true
            }),
            "Automatic activation before sign-in: on"
        );
        assert_eq!(
            before_sign_in_line(ComputerSettings::default()),
            "Automatic activation before sign-in: off"
        );
    }

    #[test]
    fn encryption_is_shown_or_set() {
        let state = |arguments: &[&str]| {
            let cli =
                Cli::try_parse_from(["netmorph", "encryption"].iter().chain(arguments)).unwrap();
            match cli.command {
                Command::Encryption { state } => state,
                other => panic!("unexpected {other:?}"),
            }
        };
        assert_eq!(state(&[]), None);
        assert_eq!(state(&["on"]), Some(Switch::On));
        assert_eq!(state(&["off"]), Some(Switch::Off));
        assert_eq!(
            encryption_line(ProfileEncryption { enabled: true }),
            "Encryption of the profile file: on"
        );
    }

    #[test]
    fn wifi_profile_commands_are_parsed() {
        use wifi_profiles::WifiAction;
        let action = |arguments: &[&str]| {
            let all: Vec<&str> = ["netmorph", "wifi"]
                .into_iter()
                .chain(arguments.iter().copied())
                .collect();
            match Cli::try_parse_from(all).map(|cli| cli.command) {
                Ok(Command::Wifi { action, .. }) => action,
                _ => None,
            }
        };
        assert!(matches!(
            action(&["profiles"]),
            Some(WifiAction::Profiles { .. })
        ));
        let Some(WifiAction::Export {
            folder, profiles, ..
        }) = action(&["export", "out", "Plant", "Office", "--adapter", "WLAN"])
        else {
            panic!("export is not parsed");
        };
        assert_eq!(folder, Path::new("out"));
        assert_eq!(profiles, ["Plant", "Office"]);
        assert!(matches!(
            action(&["import", "a.xml", "b.xml", "--replace", "--user"]),
            Some(WifiAction::Import {
                replace: true,
                user: true,
                ..
            })
        ));
        assert!(action(&["import"]).is_none());
        assert!(matches!(
            action(&["delete", "Plant"]),
            Some(WifiAction::Delete { .. })
        ));
        assert!(action(&["delete"]).is_none());
        assert!(matches!(
            action(&["move", "Plant", "2"]),
            Some(WifiAction::Move { position: 2, .. })
        ));
        assert!(matches!(
            action(&["log"]),
            Some(WifiAction::Log { limit: 100 })
        ));
        assert!(matches!(
            action(&["log", "--limit", "5"]),
            Some(WifiAction::Log { limit: 5 })
        ));
        assert!(action(&["move", "Plant", "0"]).is_none());
        let Some(WifiAction::Connect { profile, bssid, .. }) =
            action(&["connect", "Plant", "--bssid", "00:11:22:33:44:55"])
        else {
            panic!("connect is not parsed");
        };
        assert_eq!(profile, "Plant");
        assert_eq!(bssid.unwrap().to_string(), "00-11-22-33-44-55");
        assert!(action(&["connect", "Plant", "--bssid", "nothing"]).is_none());
        // The options of the list do not mix with a subcommand.
        assert!(action(&["--no-scan", "profiles"]).is_none());
    }

    #[test]
    fn capture_is_parsed() {
        let cli =
            Cli::try_parse_from(["netmorph", "capture", "Machine", "Ethernet", "WLAN"]).unwrap();
        let Command::Capture { name, adapters } = cli.command else {
            panic!("not capture");
        };
        assert_eq!(name, "Machine");
        assert_eq!(adapters, ["Ethernet", "WLAN"]);
        assert!(Cli::try_parse_from(["netmorph", "capture"]).is_err());
    }

    fn capture_adapter(name: &str, kind: AdapterKind, status: AdapterStatus) -> NetworkAdapter {
        NetworkAdapter {
            id: format!("1a2b3c4d-0000-4000-8000-0000000000{:02x}", name.len())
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

    #[test]
    fn capture_takes_named_or_default_adapters() {
        let adapters = vec![
            capture_adapter("Ethernet", AdapterKind::Lan, AdapterStatus::Connected),
            capture_adapter("Ethernet 2", AdapterKind::Lan, AdapterStatus::Disconnected),
            capture_adapter("VPN", AdapterKind::Vpn, AdapterStatus::Connected),
        ];
        let names = |chosen: Vec<NetworkAdapter>| -> Vec<String> {
            chosen.into_iter().map(|adapter| adapter.name).collect()
        };
        let preferences = UserPreferences::default();
        assert_eq!(
            names(chosen_adapters(&adapters, &[], &preferences).unwrap()),
            ["Ethernet"]
        );
        let named = [
            "ethernet 2".to_owned(),
            "VPN".to_owned(),
            "Ethernet 2".to_owned(),
        ];
        assert_eq!(
            names(chosen_adapters(&adapters, &named, &preferences).unwrap()),
            ["Ethernet 2", "VPN"]
        );
        assert_eq!(
            chosen_adapters(&adapters, &["WLAN".to_owned()], &preferences),
            Err("no network adapter 'WLAN'".to_owned())
        );
        assert_eq!(
            chosen_adapters(&adapters[1..], &[], &preferences),
            Err("no connected LAN or WLAN adapter, name the adapters".to_owned())
        );
    }

    #[test]
    fn capture_line_names_kind_status_and_message() {
        let mut entry = CaptureEntry {
            subprofile: "Ethernet".to_owned(),
            kind: "ipv4",
            status: CaptureStatus::Captured,
            message: None,
        };
        assert_eq!(capture_line(&entry), "ipv4 captured: Ethernet");
        entry.status = CaptureStatus::Failed;
        entry.message = Some("Ethernet: the adapter is disabled".to_owned());
        assert_eq!(
            capture_line(&entry),
            "ipv4 failed: Ethernet: the adapter is disabled"
        );
    }

    #[test]
    fn unavailable_service_gives_exit_code_4() {
        assert_eq!(
            report_unavailable(&ServiceUnavailable::NotInstalled),
            ExitStatus::ServiceUnavailable
        );
    }
}
