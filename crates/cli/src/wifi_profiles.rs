// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! `netmorph wifi profiles`, `export`, `import`, `delete`, `move` and
//! `connect`: the WLAN profiles of Windows from the command line, and
//! `netmorph wifi log`: what the app logged about the Wi-Fi adapters.

use std::path::{Path, PathBuf};

use clap::Subcommand;
use netmorph_core::adapter::{AdapterId, MacAddress, NetworkAdapter};
use netmorph_core::command_line::ExitStatus;
use netmorph_core::log::{self, Level, LogEntry, LogQuery};
use netmorph_core::wifi_profile::{ProfileError, ProfileScope, WifiInterface, WlanProfile};
use netmorph_i18n::tr;
use netmorph_platform::{wifi_options, wifi_profiles};

use crate::table;

/// What `netmorph wifi` does with the WLAN profiles of Windows.
#[derive(Debug, Subcommand)]
pub enum WifiAction {
    /// Lists the WLAN profiles of Windows in the order Windows prefers
    /// them, with SSID, security, connection mode and owner.
    Profiles {
        #[command(flatten)]
        adapter: AdapterChoice,
    },
    /// Writes WLAN profiles as XML files to a folder, one file per profile,
    /// as `netsh wlan export profile` does. Existing files are kept. A key
    /// stays encrypted by Windows and works only on this computer.
    Export {
        /// Folder for the files; it must exist.
        folder: PathBuf,
        /// Names of the profiles to export. Without, all.
        #[arg(value_name = "PROFILE")]
        profiles: Vec<String>,
        #[command(flatten)]
        adapter: AdapterChoice,
    },
    /// Adds WLAN profiles from XML files.
    Import {
        /// Profile files as written by `export` or `netsh wlan export
        /// profile`.
        #[arg(required = true, value_name = "FILE")]
        files: Vec<PathBuf>,
        /// Replace profiles of the same name instead of skipping them.
        #[arg(long)]
        replace: bool,
        /// Add the profiles for the current user only instead of for all
        /// users.
        #[arg(long)]
        user: bool,
        #[command(flatten)]
        adapter: AdapterChoice,
    },
    /// Deletes WLAN profiles.
    Delete {
        /// Names of the profiles.
        #[arg(required = true, value_name = "PROFILE")]
        profiles: Vec<String>,
        #[command(flatten)]
        adapter: AdapterChoice,
    },
    /// Moves a WLAN profile to a position in the order of preference.
    Move {
        /// Name of the profile.
        profile: String,
        /// New position, 1 is the first.
        #[arg(value_parser = clap::value_parser!(u32).range(1..))]
        position: u32,
        #[command(flatten)]
        adapter: AdapterChoice,
    },
    /// Connects with a WLAN profile and waits for the result.
    Connect {
        /// Name of the profile.
        profile: String,
        /// Use only the access point with this address, e.g.
        /// 00-11-22-33-44-55.
        #[arg(long, value_name = "MAC")]
        bssid: Option<MacAddress>,
        #[command(flatten)]
        adapter: AdapterChoice,
    },
    /// Shows the newest entries of the log of the Wi-Fi adapters, oldest
    /// first, with local times. The app writes it while the option "Log" is
    /// on in its settings.
    Log {
        /// Most entries shown, at most 1000.
        #[arg(long, default_value_t = 100)]
        limit: u32,
    },
}

/// Which Wi-Fi adapter a command means.
#[derive(Debug, clap::Args)]
pub struct AdapterChoice {
    /// Name, description or ID of the Wi-Fi adapter. Needed only with
    /// several Wi-Fi adapters.
    #[arg(long, value_name = "ADAPTER")]
    adapter: Option<String>,
}

fn fail(error: &ProfileError) -> ExitStatus {
    eprintln!("netmorph: {error}");
    ExitStatus::Failed
}

/// The adapter a text means: its ID, its name in Windows or its
/// description, case ignored.
fn choose_adapter<'a>(
    interfaces: &'a [WifiInterface],
    adapters: &[NetworkAdapter],
    choice: Option<&str>,
) -> Result<&'a WifiInterface, String> {
    let names = |interface: &WifiInterface| {
        adapters
            .iter()
            .find(|adapter| adapter.id == interface.id)
            .map_or_else(
                || interface.description.clone(),
                |adapter| format!("{} ({})", adapter.name, interface.description),
            )
    };
    let listed = || interfaces.iter().map(names).collect::<Vec<_>>().join(", ");
    match (choice, interfaces) {
        (_, []) => Err(ProfileError::NoAdapter.to_string()),
        (None, [only]) => Ok(only),
        (None, _) => Err(tr!(
            "wifi-profiles.several-wi-fi-adapters-choose",
            listed = listed()
        )),
        (Some(text), _) => {
            let id = text.parse::<AdapterId>().ok();
            interfaces
                .iter()
                .find(|interface| {
                    Some(interface.id) == id
                        || interface.description.eq_ignore_ascii_case(text)
                        || adapters.iter().any(|adapter| {
                            adapter.id == interface.id && adapter.name.eq_ignore_ascii_case(text)
                        })
                })
                .ok_or_else(|| {
                    tr!(
                        "wifi-profiles.no-wi-fi-adapter-there",
                        text,
                        listed = listed()
                    )
                })
        }
    }
}

fn adapter(choice: &AdapterChoice) -> Result<WifiInterface, ExitStatus> {
    let interfaces = wifi_profiles::interfaces().map_err(|error| fail(&error))?;
    // Without the adapter list the description still identifies it.
    let adapters = netmorph_platform::adapters::list().unwrap_or_default();
    choose_adapter(&interfaces, &adapters, choice.adapter.as_deref())
        .cloned()
        .map_err(|message| {
            eprintln!("netmorph: {message}");
            ExitStatus::Failed
        })
}

fn profiles_of(interface: &WifiInterface) -> Result<Vec<WlanProfile>, ExitStatus> {
    Ok(wifi_profiles::profiles()
        .map_err(|error| fail(&error))?
        .into_iter()
        .filter(|profile| profile.interface == interface.id)
        .collect())
}

/// The profile a name means: the one written exactly so, else the only one
/// that differs in case.
fn find_profile<'a>(profiles: &'a [WlanProfile], name: &str) -> Result<&'a WlanProfile, String> {
    if let Some(exact) = profiles.iter().find(|profile| profile.name == name) {
        return Ok(exact);
    }
    let mut similar = profiles
        .iter()
        .filter(|profile| profile.name.to_lowercase() == name.to_lowercase());
    match (similar.next(), similar.next()) {
        (Some(only), None) => Ok(only),
        (Some(_), Some(_)) => Err(tr!("wifi-profiles.several-wi-fi-profiles-are", name)),
        _ => Err(tr!("wifi-profiles.no-wi-fi-profile", name)),
    }
}

fn find_all<'a>(
    profiles: &'a [WlanProfile],
    names: &[String],
) -> Result<Vec<&'a WlanProfile>, ExitStatus> {
    names
        .iter()
        .map(|name| find_profile(profiles, name))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|message| {
            eprintln!("netmorph: {message}");
            ExitStatus::ProfileNotFound
        })
}

/// The lines of the list of profiles.
fn profile_lines(profiles: &[WlanProfile], connected: Option<&str>) -> Vec<String> {
    let mut rows = vec![[
        "#".to_owned(),
        tr!("common.name").to_owned(),
        "SSID".to_owned(),
        tr!("common.security").to_owned(),
        tr!("wifi-profiles.mode").to_owned(),
        tr!("wifi-profiles.for").to_owned(),
        String::new(),
    ]];
    for (index, profile) in profiles.iter().enumerate() {
        let details = profile.details.as_ref();
        rows.push([
            (index + 1).to_string(),
            profile.name.clone(),
            details.map_or_else(|| "?".to_owned(), |details| details.ssid_text()),
            details.map_or_else(|| "?".to_owned(), |details| details.security_label()),
            details
                .map_or("?", |details| {
                    if details.auto_connect {
                        tr!("common.auto")
                    } else {
                        tr!("common.manual-lower")
                    }
                })
                .to_owned(),
            profile.scope.label().to_owned(),
            if connected == Some(profile.name.as_str()) {
                tr!("common.connected-lower").to_owned()
            } else {
                String::new()
            },
        ]);
    }
    table(&rows)
}

fn list(choice: &AdapterChoice) -> Result<ExitStatus, ExitStatus> {
    let interface = adapter(choice)?;
    let profiles = profiles_of(&interface)?;
    for line in profile_lines(&profiles, interface.connected_profile.as_deref()) {
        println!("{line}");
    }
    Ok(ExitStatus::Success)
}

fn export(
    folder: &Path,
    names: &[String],
    choice: &AdapterChoice,
) -> Result<ExitStatus, ExitStatus> {
    if !folder.is_dir() {
        eprintln!(
            "netmorph: {}",
            tr!("wifi-profiles.is-no-folder", folder = folder.display())
        );
        return Err(ExitStatus::Failed);
    }
    let interface = adapter(choice)?;
    let profiles = profiles_of(&interface)?;
    let chosen: Vec<&WlanProfile> = if names.is_empty() {
        profiles.iter().collect()
    } else {
        find_all(&profiles, names)?
    };
    let mut status = ExitStatus::Success;
    for profile in chosen {
        match wifi_profiles::export_profile(interface.id, &profile.name, folder) {
            Ok(path) => println!("{}: {}", profile.name, path.display()),
            Err(error) => {
                eprintln!("netmorph: {}: {error}", profile.name);
                status = ExitStatus::Failed;
            }
        }
    }
    Ok(status)
}

fn import(
    files: &[PathBuf],
    replace: bool,
    user: bool,
    choice: &AdapterChoice,
) -> Result<ExitStatus, ExitStatus> {
    let interface = adapter(choice)?;
    let existing = profiles_of(&interface)?;
    let mut status = ExitStatus::Success;
    for file in files {
        let (xml, details) = match wifi_profiles::read_file(file) {
            Ok(read) => read,
            Err(error) => {
                eprintln!("netmorph: {}: {error}", file.display());
                status = ExitStatus::Failed;
                continue;
            }
        };
        // A profile that is replaced keeps the owner it has.
        let known = existing.iter().find(|profile| profile.name == details.name);
        if known.is_some() && !replace {
            eprintln!(
                "{}",
                tr!(
                    "wifi-profiles.skipped-the-profile-exists-use",
                    name = details.name
                )
            );
            status = ExitStatus::Warning;
            continue;
        }
        let scope = known.map_or(
            if user {
                ProfileScope::User
            } else {
                ProfileScope::AllUsers
            },
            |profile| profile.scope,
        );
        match wifi_profiles::set_profile(interface.id, &xml, scope, known.is_some()) {
            Ok(()) if known.is_some() => {
                println!("{}", tr!("wifi-profiles.replaced", name = details.name))
            }
            Ok(()) => println!("{}", tr!("wifi-profiles.added", name = details.name)),
            Err(error) => {
                eprintln!("netmorph: {}: {error}", details.name);
                status = ExitStatus::Failed;
            }
        }
    }
    Ok(status)
}

fn delete(names: &[String], choice: &AdapterChoice) -> Result<ExitStatus, ExitStatus> {
    let interface = adapter(choice)?;
    let profiles = profiles_of(&interface)?;
    let mut status = ExitStatus::Success;
    for profile in find_all(&profiles, names)? {
        match wifi_profiles::delete_profile(interface.id, &profile.name) {
            Ok(()) => println!(
                "{}",
                tr!("wifi-profiles.profile-deleted", name = profile.name)
            ),
            Err(error) => {
                eprintln!("netmorph: {}: {error}", profile.name);
                status = ExitStatus::Failed;
            }
        }
    }
    Ok(status)
}

fn move_to(name: &str, position: u32, choice: &AdapterChoice) -> Result<ExitStatus, ExitStatus> {
    let interface = adapter(choice)?;
    let profiles = profiles_of(&interface)?;
    let profile = find_all(&profiles, &[name.to_owned()])?[0];
    let last = u32::try_from(profiles.len()).unwrap_or(u32::MAX);
    let position = position.min(last);
    wifi_profiles::move_profile(interface.id, &profile.name, position - 1)
        .map_err(|error| fail(&error))?;
    println!(
        "{}",
        tr!(
            "wifi-profiles.now-at-position",
            name = profile.name,
            position
        )
    );
    Ok(ExitStatus::Success)
}

fn connect(
    name: &str,
    bssid: Option<MacAddress>,
    choice: &AdapterChoice,
) -> Result<ExitStatus, ExitStatus> {
    let interface = adapter(choice)?;
    let profiles = profiles_of(&interface)?;
    let profile = find_all(&profiles, &[name.to_owned()])?[0];
    eprintln!(
        "{}",
        tr!("wifi-profiles.connecting-with", name = profile.name)
    );
    wifi_profiles::connect(
        interface.id,
        &profile.name,
        bssid,
        wifi_profiles::CONNECT_TIMEOUT,
    )
    .map_err(|error| fail(&error))?;
    println!("{}", tr!("wifi-profiles.connected", name = profile.name));
    Ok(ExitStatus::Success)
}

/// Runs a command about WLAN profiles.
/// A line of the log of the Wi-Fi adapters with the time as local time.
fn log_line(entry: &LogEntry, utc_offset_minutes: i32) -> String {
    let time =
        log::display_time(&entry.time, utc_offset_minutes).unwrap_or_else(|| entry.time.clone());
    match entry.level {
        Level::Warning => tr!("wifi-profiles.warning", time, message = entry.message),
        Level::Error => tr!("wifi-profiles.error", time, message = entry.message),
        Level::Debug | Level::Info => format!("{time} {}", entry.message),
    }
}

fn show_log(limit: u32) -> Result<ExitStatus, ExitStatus> {
    show_user_log(
        wifi_options::log_options(),
        tr!("wifi-profiles.wi-fi-log"),
        tr!("wifi-profiles.the-app-writes-it-while"),
        limit,
    )
}

/// Shows the newest entries of a log the app keeps for the user, oldest
/// first, with local times. `name` is how messages call the log, `hint`
/// tells when the app writes it.
pub fn show_user_log(
    options: std::io::Result<log::LogOptions>,
    name: &str,
    hint: &str,
    limit: u32,
) -> Result<ExitStatus, ExitStatus> {
    let failed = |error: std::io::Error| {
        eprintln!(
            "netmorph: {}",
            tr!("wifi-profiles.the-cannot-be-read", name, error)
        );
        ExitStatus::Failed
    };
    let options = options.map_err(failed)?;
    let query = LogQuery {
        limit: usize::try_from(limit).unwrap_or(usize::MAX),
        ..LogQuery::default()
    };
    let entries = log::read(&options.dir, &options.prefix, &query).map_err(failed)?;
    if entries.is_empty() {
        eprintln!(
            "netmorph: {}",
            tr!("wifi-profiles.the-is-empty", name, hint)
        );
    }
    let offset = netmorph_platform::utc_offset_minutes();
    for entry in &entries {
        println!("{}", log_line(entry, offset));
    }
    Ok(ExitStatus::Success)
}

pub fn run(action: WifiAction) -> ExitStatus {
    let result = match action {
        WifiAction::Profiles { adapter } => list(&adapter),
        WifiAction::Export {
            folder,
            profiles,
            adapter,
        } => export(&folder, &profiles, &adapter),
        WifiAction::Import {
            files,
            replace,
            user,
            adapter,
        } => import(&files, replace, user, &adapter),
        WifiAction::Delete { profiles, adapter } => delete(&profiles, &adapter),
        WifiAction::Move {
            profile,
            position,
            adapter,
        } => move_to(&profile, position, &adapter),
        WifiAction::Connect {
            profile,
            bssid,
            adapter,
        } => connect(&profile, bssid, &adapter),
        WifiAction::Log { limit } => show_log(limit),
    };
    result.unwrap_or_else(|status| status)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_lines_show_local_time_and_level() {
        let entry = |level, message: &str| LogEntry {
            time: "2026-12-09T21:30:05.042Z".to_owned(),
            ..LogEntry::new(level, "wifi", message)
        };
        assert_eq!(
            log_line(&entry(Level::Info, "Wi-Fi 1: switched off"), 60),
            "2026-12-09 22:30:05 Wi-Fi 1: switched off"
        );
        assert_eq!(
            log_line(&entry(Level::Warning, "Wi-Fi 1: the move failed"), 0),
            "2026-12-09 21:30:05 warning: Wi-Fi 1: the move failed"
        );
    }
    use netmorph_core::adapter::{AdapterKind, AdapterStatus};
    use netmorph_core::wifi_profile::{ProfileDetails, ProfileSecurity, ProfileSettings};

    fn interface(id: u128, description: &str) -> WifiInterface {
        WifiInterface {
            id: AdapterId::from_u128(id),
            description: description.to_owned(),
            connected_profile: None,
            connected_bssid: None,
        }
    }

    fn profile(name: &str, security: ProfileSecurity, scope: ProfileScope) -> WlanProfile {
        let settings = ProfileSettings {
            name: name.to_owned(),
            ssid: format!("{name}-net"),
            security,
            key: if security.needs_key() {
                "password".to_owned()
            } else {
                String::new()
            },
            auto_connect: security.needs_key(),
            ..ProfileSettings::new()
        };
        WlanProfile {
            interface: AdapterId::from_u128(1),
            name: name.to_owned(),
            scope,
            details: ProfileDetails::parse(&settings.to_xml().unwrap()).ok(),
        }
    }

    #[test]
    fn the_only_adapter_needs_no_name() {
        let one = [interface(1, "Intel Wi-Fi")];
        assert_eq!(choose_adapter(&one, &[], None).unwrap().id, one[0].id);
        assert!(choose_adapter(&[], &[], None).is_err());

        let two = [interface(1, "Intel Wi-Fi"), interface(2, "USB Wi-Fi")];
        let adapters = [NetworkAdapter {
            id: AdapterId::from_u128(2),
            name: "WLAN 2".to_owned(),
            description: "USB Wi-Fi".to_owned(),
            kind: AdapterKind::Wlan,
            status: AdapterStatus::Connected,
            mac_address: None,
            permanent_mac_address: None,
        }];
        let error = choose_adapter(&two, &adapters, None).unwrap_err();
        assert!(error.contains("--adapter"), "{error}");
        assert!(error.contains("WLAN 2 (USB Wi-Fi)"), "{error}");
        let chosen = |text: &str| choose_adapter(&two, &adapters, Some(text)).map(|found| found.id);
        assert_eq!(chosen("wlan 2"), Ok(two[1].id));
        assert_eq!(chosen("intel wi-fi"), Ok(two[0].id));
        assert_eq!(chosen(&two[1].id.to_string()), Ok(two[1].id));
        assert!(chosen("LAN").unwrap_err().contains("no Wi-Fi adapter"));
    }

    #[test]
    fn profiles_are_found_by_name_exact_first() {
        let profiles = [
            profile("Plant", ProfileSecurity::Open, ProfileScope::AllUsers),
            profile("plant", ProfileSecurity::Open, ProfileScope::AllUsers),
            profile("Office", ProfileSecurity::Open, ProfileScope::AllUsers),
        ];
        assert_eq!(find_profile(&profiles, "plant").unwrap().name, "plant");
        assert_eq!(find_profile(&profiles, "office").unwrap().name, "Office");
        assert!(
            find_profile(&profiles, "PLANT")
                .unwrap_err()
                .contains("several")
        );
        assert!(find_profile(&profiles, "none").is_err());
        assert_eq!(
            find_all(&profiles, &["Office".to_owned(), "none".to_owned()]).unwrap_err(),
            ExitStatus::ProfileNotFound
        );
    }

    #[test]
    fn profiles_are_listed_in_their_order() {
        let mut unreadable = profile("Broken", ProfileSecurity::Open, ProfileScope::GroupPolicy);
        unreadable.details = None;
        let profiles = [
            profile(
                "Plant",
                ProfileSecurity::Wpa2Personal,
                ProfileScope::AllUsers,
            ),
            profile("Guest", ProfileSecurity::Open, ProfileScope::User),
            unreadable,
        ];
        assert_eq!(
            profile_lines(&profiles, Some("Guest")),
            [
                "#  Name    SSID       Security       Mode    For",
                "1  Plant   Plant-net  WPA2-Personal  auto    All users",
                "2  Guest   Guest-net  Open           manual  Current user  connected",
                "3  Broken  ?          ?              ?       Group policy",
            ]
        );
    }
}
