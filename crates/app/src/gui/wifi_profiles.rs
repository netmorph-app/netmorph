// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Reads and changes the WLAN profiles of Windows and connects with them,
//! on a thread of its own.
//!
//! A connection attempt takes up to half a minute, so the GPUI thread never
//! waits for Windows here.

use std::path::Path;

use async_channel::{Receiver, Sender};
use netmorph_core::adapter::AdapterId;
use netmorph_core::wifi_profile::{ProfileError, ProfileScope};
use netmorph_platform::wifi_profiles as windows;
use netmorph_ui::{DoneKind, ItemResult, WifiDone, WifiLoaded, WifiRequest};

/// What the thread reports.
#[derive(Debug)]
pub enum ProfilesReply {
    /// The answer to a request that changes something.
    Done(WifiDone),
    /// Adapters and profiles, read after every request.
    Loaded(WifiLoaded),
}

/// Starts the thread. Requests go into the sender, the answers come out of
/// the receiver: for a change what it did, then always the profiles.
pub fn spawn() -> (Sender<WifiRequest>, Receiver<ProfilesReply>) {
    let (requests, request_queue) = async_channel::unbounded();
    let (result_sender, results) = async_channel::unbounded();
    let spawned = std::thread::Builder::new()
        .name("netmorph-wifi-profiles".to_owned())
        .spawn({
            let result_sender = result_sender.clone();
            move || run(&request_queue, &result_sender)
        });
    if let Err(error) = spawned {
        let _ = result_sender.try_send(ProfilesReply::Loaded(Err(ProfileError::Other(
            error.to_string(),
        ))));
    }
    (requests, results)
}

fn run(requests: &Receiver<WifiRequest>, results: &Sender<ProfilesReply>) {
    while let Ok(request) = requests.recv_blocking() {
        if let Some(done) = execute(request)
            && results.send_blocking(ProfilesReply::Done(done)).is_err()
        {
            return;
        }
        if results
            .send_blocking(ProfilesReply::Loaded(load()))
            .is_err()
        {
            return;
        }
    }
}

fn load() -> WifiLoaded {
    Ok((windows::interfaces()?, windows::profiles()?))
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// Adds the profile of a file. One that replaces a profile keeps the owner
/// of that profile.
fn import(interface: AdapterId, file: &Path, replace: bool) -> ItemResult {
    let (xml, details) = match windows::read_file(file) {
        Ok(read) => read,
        Err(error) => {
            return ItemResult {
                name: file_name(file),
                file: Some(file.to_owned()),
                result: Err(error),
            };
        }
    };
    let scope = if replace {
        windows::profiles().ok().and_then(|profiles| {
            profiles
                .into_iter()
                .find(|profile| profile.interface == interface && profile.name == details.name)
                .map(|profile| profile.scope)
        })
    } else {
        None
    };
    ItemResult {
        result: windows::set_profile(
            interface,
            &xml,
            scope.unwrap_or(ProfileScope::AllUsers),
            scope.is_some(),
        ),
        name: details.name,
        file: Some(file.to_owned()),
    }
}

/// Carries out a request. `None` for one that only reads.
fn execute(request: WifiRequest) -> Option<WifiDone> {
    let done = |kind, results| Some(WifiDone { kind, results });
    match request {
        WifiRequest::Load => None,
        WifiRequest::Create {
            interface,
            name,
            xml,
            scope,
            connect,
        } => match (
            windows::set_profile(interface, &xml.0, scope, false),
            connect,
        ) {
            (Ok(()), Some(bssid)) => {
                let result = windows::connect(interface, &name, bssid, windows::CONNECT_TIMEOUT);
                done(DoneKind::Connected, vec![ItemResult::new(name, result)])
            }
            (result, _) => done(DoneKind::Saved, vec![ItemResult::new(name, result)]),
        },
        WifiRequest::Edit {
            interface,
            name,
            scope,
            settings,
        } => {
            let result = windows::profile_xml(interface, &name)
                .and_then(|xml| settings.apply_to(&xml))
                .and_then(|xml| windows::set_profile(interface, &xml, scope, true));
            done(DoneKind::Saved, vec![ItemResult::new(name, result)])
        }
        WifiRequest::Delete { interface, names } => done(
            DoneKind::Deleted,
            names
                .into_iter()
                .map(|name| {
                    let result = windows::delete_profile(interface, &name);
                    ItemResult::new(name, result)
                })
                .collect(),
        ),
        WifiRequest::Move {
            interface,
            name,
            position,
        } => {
            let result = windows::move_profile(interface, &name, position);
            done(DoneKind::Moved, vec![ItemResult::new(name, result)])
        }
        WifiRequest::Connect {
            interface,
            profile,
            bssid,
        } => {
            let result = windows::connect(interface, &profile, bssid, windows::CONNECT_TIMEOUT);
            done(DoneKind::Connected, vec![ItemResult::new(profile, result)])
        }
        WifiRequest::Export {
            interface,
            names,
            folder,
        } => {
            let results = names
                .into_iter()
                .map(|name| {
                    let result = windows::export_profile(interface, &name, &folder).map(|_| ());
                    ItemResult::new(name, result)
                })
                .collect();
            done(DoneKind::Exported(folder), results)
        }
        WifiRequest::Import {
            interface,
            files,
            replace,
        } => done(
            DoneKind::Imported,
            files
                .iter()
                .map(|file| import(interface, file, replace))
                .collect(),
        ),
    }
}
