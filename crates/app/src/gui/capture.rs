// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Reads the current settings on a thread of its own, for "Read current
//! settings", for a new profile from the current settings and for the side
//! panel of the settings of the driver. Reading goes through CIM in this
//! process, without the service and without administrator rights.

use std::collections::BTreeSet;

use async_channel::{Receiver, Sender};
use netmorph_core::adapter::{AdapterId, AdapterKind, AdapterReference, find_usable_adapter};
use netmorph_core::capture::{self, CaptureEntry, CaptureStatus, SettingCapture, StateReader};
use netmorph_core::default_printer::DefaultPrinterSetting;
use netmorph_core::dns::{DnsSearchListSetting, PrimaryDnsSuffixSetting};
use netmorph_core::hosts::HostsSetting;
use netmorph_core::network_drives::NetworkDrivesSetting;
use netmorph_core::profile::Profile;
use netmorph_core::proxy::{ProxySetting, WinhttpProxySetting};
use netmorph_core::setting::SettingKind;
use netmorph_core::wifi_connection::WifiConnectionSetting;
use netmorph_i18n::tr;
use netmorph_platform::capture::LocalState;
use netmorph_ui::DriverInfo;

/// What to read.
#[derive(Debug, Clone)]
pub enum Request {
    /// The settings of the adapter the editor shows, and the DNS settings
    /// of the computer.
    Current(Option<AdapterReference>),
    /// A new profile with this name from the connected LAN and WLAN
    /// adapters that are not hidden.
    Profile {
        /// Name of the profile.
        name: String,
        /// Adapters the user has hidden.
        hidden: BTreeSet<AdapterId>,
    },
    /// The properties of the driver and the bindings of this adapter.
    Driver(AdapterReference),
}

/// What was read.
#[derive(Debug)]
pub enum Captured {
    /// Answer to [`Request::Current`]: one capture per setting kind, IPv4
    /// first.
    Current(Vec<SettingCapture>),
    /// Answer to [`Request::Profile`].
    Profile(Result<(Profile, Vec<CaptureEntry>), String>),
    /// Answer to [`Request::Driver`], with the adapter asked for.
    Driver(AdapterReference, Result<DriverInfo, String>),
}

/// Starts the thread. Requests go in through the sender, the results come
/// out of the receiver.
pub fn spawn() -> (Sender<Request>, Receiver<Captured>) {
    let (requests, request_queue) = async_channel::unbounded();
    let (result_sender, results) = async_channel::unbounded();
    let spawned = std::thread::Builder::new()
        .name("netmorph-capture".to_owned())
        .spawn({
            let result_sender = result_sender.clone();
            move || run(&request_queue, &result_sender)
        });
    if let Err(error) = spawned {
        let _ = result_sender.try_send(Captured::Current(vec![SettingCapture {
            status: CaptureStatus::Failed,
            kind: None,
            message: Some(error.to_string()),
        }]));
    }
    (requests, results)
}

fn run(requests: &Receiver<Request>, results: &Sender<Captured>) {
    while let Ok(request) = requests.recv_blocking() {
        let result = match request {
            Request::Current(adapter) => {
                let mut kinds = capture::adapter_kinds();
                kinds.extend(capture::driver_kinds());
                // Only a Wi-Fi adapter has a connection to read; for any
                // other adapter the reading would report a gap.
                if is_wifi(adapter.as_ref()) {
                    kinds.push(SettingKind::WifiConnection(WifiConnectionSetting::default()));
                }
                kinds.push(SettingKind::PrimaryDnsSuffix(
                    PrimaryDnsSuffixSetting::default(),
                ));
                kinds.push(SettingKind::DnsSearchList(DnsSearchListSetting::default()));
                kinds.push(SettingKind::Hosts(HostsSetting::default()));
                kinds.push(SettingKind::NetworkDrives(NetworkDrivesSetting::default()));
                kinds.push(SettingKind::DefaultPrinter(DefaultPrinterSetting::default()));
                kinds.push(SettingKind::Proxy(ProxySetting::default()));
                kinds.push(SettingKind::WinhttpProxy(WinhttpProxySetting::default()));
                Captured::Current(
                    kinds
                        .iter()
                        .map(|kind| capture::capture_setting(kind, adapter.as_ref(), &LocalState))
                        .collect(),
                )
            }
            Request::Driver(adapter) => {
                let result = read_driver(&adapter);
                Captured::Driver(adapter, result)
            }
            Request::Profile { name, hidden } => {
                Captured::Profile(LocalState.adapters().map(|adapters| {
                    let chosen = capture::default_adapters(&adapters, &hidden);
                    capture::new_profile(name, &chosen, &LocalState)
                }))
            }
        };
        if results.send_blocking(result).is_err() {
            return;
        }
    }
}

/// Whether the adapter of a tab is a Wi-Fi adapter of this computer.
fn is_wifi(reference: Option<&AdapterReference>) -> bool {
    LocalState.adapters().is_ok_and(|adapters| {
        find_usable_adapter(reference, &adapters)
            .is_ok_and(|found| found.adapter.kind == AdapterKind::Wlan)
    })
}

/// Reads what the side panel offers for the adapter of a tab.
fn read_driver(reference: &AdapterReference) -> Result<DriverInfo, String> {
    let adapters = LocalState
        .adapters()
        .map_err(|error| tr!("common.cannot-read-the-network-adapters", error))?;
    let found = find_usable_adapter(Some(reference), &adapters)?;
    let id = found.adapter.id;
    Ok(DriverInfo {
        adapter: found.label(),
        properties: netmorph_platform::driver::read(id)
            .map(|mut properties| {
                netmorph_core::driver::sort_for_display(&mut properties);
                properties
            })
            .map_err(|error| error.to_string()),
        bindings: netmorph_platform::bindings::read(id, false).map_err(|error| error.to_string()),
    })
}
