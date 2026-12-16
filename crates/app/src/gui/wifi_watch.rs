// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Watches the Wi-Fi adapters on a thread of its own: reports what the
//! submenu "Wi-Fi" of the tray needs, connects from it, and carries out the
//! options "Wi-Fi off with LAN", "strongest access point" and the log.
//!
//! The rules are in `netmorph_core::wifi_options`; this thread reads the
//! adapters every [`INTERVAL`] and does what they ask for. A connection
//! attempt and a scan take seconds, so the GPUI thread never waits here.

use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use async_channel::{Receiver, Sender};
use netmorph_core::adapter::AdapterId;
use netmorph_core::log::{Level, LogEntry, Logger};
use netmorph_core::wifi::AccessPoint;
use netmorph_core::wifi_options::{
    LanSwitch, RadioAction, WifiLink, WifiOptions, changes, roam_target, roam_text,
};
use netmorph_core::wifi_profile::WlanProfile;
use netmorph_i18n::tr;
use netmorph_platform::{wifi, wifi_options, wifi_profiles};
use netmorph_ui::WifiTarget;

/// Time between two readings of the adapters.
const INTERVAL: Duration = Duration::from_secs(2);

/// Time between two readings while there is no Wi-Fi adapter or the
/// service WLAN AutoConfig does not run.
const IDLE_INTERVAL: Duration = Duration::from_secs(30);

/// Time between two scans for a stronger access point. A scan takes the
/// radio off its channel for a moment, so it is not done more often.
const ROAM_INTERVAL: Duration = Duration::from_secs(60);

/// Category of the entries in the log.
const CATEGORY: &str = "wifi";

/// What the thread is asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchRequest {
    /// The user chose these options.
    Options(WifiOptions),
    /// Whether a LAN adapter is connected now.
    Lan(bool),
    /// Read the WLAN profiles and the access points again: the tray menu is
    /// about to open.
    Refresh,
    /// An entry of the submenu "Wi-Fi" was chosen.
    Quick(WifiTarget),
}

/// What the submenu "Wi-Fi" shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WifiStatus {
    /// The Wi-Fi adapters, empty without one.
    pub links: Vec<WifiLink>,
    /// Their WLAN profiles.
    pub profiles: Vec<WlanProfile>,
    /// The access points in range Windows knows.
    pub access_points: Vec<AccessPoint>,
}

/// What the thread reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchReply {
    /// Adapters, profiles or access points changed.
    Status(WifiStatus),
    /// A request from the submenu ended; the text tells the user how.
    Done {
        /// Whether it worked.
        ok: bool,
        /// What happened.
        text: String,
    },
}

/// Starts the thread; the options arrive as its first request. Requests go into the sender,
/// the reports come out of the receiver. The thread ends when the sender is
/// dropped.
pub fn spawn() -> (mpsc::Sender<WatchRequest>, Receiver<WatchReply>) {
    let (requests, request_queue) = mpsc::channel();
    let (result_sender, results) = async_channel::unbounded();
    let spawned = std::thread::Builder::new()
        .name("netmorph-wifi-watch".to_owned())
        .spawn(move || Watch::new(result_sender).run(&request_queue));
    if let Err(error) = spawned {
        eprintln!(
            "netmorph-app: {}",
            tr!("wifi-watch.cannot-watch-the-wi-fi", error)
        );
    }
    (requests, results)
}

struct Watch {
    options: WifiOptions,
    results: Sender<WatchReply>,
    started: Instant,
    /// Whether a LAN adapter is connected, `None` until the app knows.
    lan: Option<bool>,
    switch: LanSwitch,
    switched_off_path: Option<PathBuf>,
    logger: Option<Logger>,
    /// The adapters of the last reading, `None` before the first.
    links: Option<Vec<WifiLink>>,
    profiles: Vec<WlanProfile>,
    access_points: Vec<AccessPoint>,
    reported: Option<WifiStatus>,
    last_roam_scan: Option<Instant>,
}

impl Watch {
    fn new(results: Sender<WatchReply>) -> Self {
        let switched_off_path = wifi_options::switched_off_path().ok();
        let switched_off = switched_off_path
            .as_deref()
            .map(wifi_options::load_switched_off)
            .unwrap_or_default();
        Self {
            options: WifiOptions::default(),
            results,
            started: Instant::now(),
            lan: None,
            switch: LanSwitch::new(switched_off),
            switched_off_path,
            logger: None,
            links: None,
            profiles: Vec::new(),
            access_points: Vec::new(),
            reported: None,
            last_roam_scan: None,
        }
    }

    fn run(mut self, requests: &mpsc::Receiver<WatchRequest>) {
        // The options the user saved are the first request.
        while let Ok(request) = requests.try_recv() {
            self.handle(request);
        }
        self.read_lists();
        loop {
            let found = self.tick();
            let wait = if found { INTERVAL } else { IDLE_INTERVAL };
            match requests.recv_timeout(wait) {
                Ok(request) => {
                    self.handle(request);
                    while let Ok(request) = requests.try_recv() {
                        self.handle(request);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        if let Some(logger) = self.logger.take() {
            logger.close();
        }
    }

    fn now(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn log(&self, level: Level, message: impl Into<String>) {
        if let Some(logger) = &self.logger {
            logger.log(LogEntry::new(level, CATEGORY, message));
        }
    }

    fn handle(&mut self, request: WatchRequest) {
        match request {
            WatchRequest::Options(options) => self.set_options(options),
            WatchRequest::Lan(connected) => self.lan = Some(connected),
            WatchRequest::Refresh => self.read_lists(),
            WatchRequest::Quick(target) => self.quick(target),
        }
    }

    fn set_options(&mut self, options: WifiOptions) {
        if options.log && self.logger.is_none() {
            let logger = Logger::new(false);
            match wifi_options::log_options().and_then(|options| logger.open(options)) {
                Ok(()) => {
                    self.logger = Some(logger);
                    self.log(Level::Info, tr!("wifi-watch.log-started"));
                    // The next reading describes every adapter.
                    self.links = None;
                }
                Err(error) => eprintln!(
                    "netmorph-app: {}",
                    tr!("wifi-watch.cannot-open-the-wi-fi", error)
                ),
            }
        } else if !options.log
            && let Some(logger) = self.logger.take()
        {
            logger.log(LogEntry::new(
                Level::Info,
                CATEGORY,
                tr!("wifi-watch.log-stopped"),
            ));
            logger.close();
        }
        if self.options.off_with_lan && !options.off_with_lan {
            let links = wifi_options::links().unwrap_or_default();
            let actions = self.switch.release(&links);
            self.switch_radios(
                &actions,
                &links,
                tr!("wifi-watch.the-option-was-switched-off"),
            );
        }
        self.options = options;
    }

    /// Reads what only the menu needs: profiles and access points.
    fn read_lists(&mut self) {
        // Without an adapter or without the service both fail; the menu
        // then has no submenu.
        self.profiles = wifi_profiles::profiles().unwrap_or_default();
        self.access_points = wifi::access_points().unwrap_or_default();
    }

    /// One reading of the adapters with everything that follows from it.
    /// Returns whether there is a Wi-Fi adapter.
    fn tick(&mut self) -> bool {
        let mut links = wifi_options::links().unwrap_or_default();
        self.log_changes(&links);

        if self.options.off_with_lan
            && let Some(lan) = self.lan
        {
            let actions = self.switch.step(self.now(), lan, &links);
            if !actions.is_empty() {
                let reason = if lan {
                    tr!("wifi-watch.a-lan-adapter-is-connected")
                } else {
                    tr!("wifi-watch.no-lan-adapter-is-connected")
                };
                self.switch_radios(&actions, &links, reason);
                links = wifi_options::links().unwrap_or_default();
                self.log_changes(&links);
            }
        }

        if self.options.roam_to_strongest
            && links.iter().any(|link| link.bssid.is_some())
            && self
                .last_roam_scan
                .is_none_or(|last| last.elapsed() >= ROAM_INTERVAL)
        {
            self.last_roam_scan = Some(Instant::now());
            if self.roam(&links) {
                links = wifi_options::links().unwrap_or_default();
                self.log_changes(&links);
            }
        }

        let found = !links.is_empty();
        self.report(links);
        found
    }

    fn log_changes(&mut self, links: &[WifiLink]) {
        if self.logger.is_some() {
            let lines = match &self.links {
                Some(before) => changes(before, links),
                None => links.iter().map(WifiLink::describe).collect(),
            };
            for line in lines {
                self.log(Level::Info, line);
            }
        }
        self.links = Some(links.to_vec());
    }

    fn switch_radios(&mut self, actions: &[RadioAction], links: &[WifiLink], reason: &str) {
        for action in actions {
            let (id, on) = match *action {
                RadioAction::On(id) => (id, true),
                RadioAction::Off(id) => (id, false),
            };
            let name = description(links, id);
            let verb = if on {
                tr!("common.on-lower")
            } else {
                tr!("common.off-lower")
            };
            match wifi_options::set_radio(id, on) {
                Ok(()) => self.log(Level::Info, tr!("wifi-watch.switching", name, verb, reason)),
                Err(error) => self.log(
                    Level::Warning,
                    tr!("wifi-watch.cannot-be-switched", name, verb, error),
                ),
            }
        }
        if let Some(path) = &self.switched_off_path
            && let Err(error) = wifi_options::save_switched_off(path, self.switch.switched_off())
        {
            eprintln!(
                "netmorph-app: {}",
                tr!("wifi-watch.cannot-save-the-switched-off", error)
            );
        }
    }

    /// Scans and moves every connected adapter to a clearly stronger access
    /// point of its network. Returns whether an adapter was moved.
    fn roam(&mut self, links: &[WifiLink]) -> bool {
        let Ok(access_points) = wifi::scan(wifi::SCAN_TIMEOUT) else {
            return false;
        };
        let mut moved = false;
        for link in links {
            let (Some(profile), Some(target)) = (&link.profile, roam_target(link, &access_points))
            else {
                continue;
            };
            let current = access_points
                .iter()
                .find(|known| known.interface == link.id && Some(known.bssid) == link.bssid)
                .map(|known| known.rssi_dbm);
            self.log(Level::Info, roam_text(link, current, target));
            moved = true;
            let result = wifi_profiles::connect(
                link.id,
                profile,
                Some(target.bssid),
                wifi_profiles::CONNECT_TIMEOUT,
            );
            if let Err(error) = result {
                self.log(
                    Level::Warning,
                    tr!(
                        "wifi-watch.the-move-failed",
                        description = link.description,
                        error
                    ),
                );
                // Windows left the old access point for the attempt.
                if let Err(error) =
                    wifi_profiles::connect(link.id, profile, None, wifi_profiles::CONNECT_TIMEOUT)
                {
                    self.log(
                        Level::Warning,
                        tr!(
                            "wifi-watch.connecting-with-again-failed",
                            description = link.description,
                            profile,
                            error
                        ),
                    );
                }
            }
        }
        self.access_points = access_points;
        moved
    }

    /// Carries out an entry of the submenu and tells how it ended.
    fn quick(&mut self, target: WifiTarget) {
        let links = self.links.clone().unwrap_or_default();
        let (result, done, failed) = match &target {
            WifiTarget::Connect { interface, profile } => (
                wifi_profiles::connect(*interface, profile, None, wifi_profiles::CONNECT_TIMEOUT),
                tr!("wifi-watch.connected-with", profile),
                tr!("wifi-watch.connecting-with-failed", profile),
            ),
            WifiTarget::Disconnect { interface } => (
                wifi_profiles::disconnect(*interface),
                tr!("common.disconnected").to_owned(),
                tr!("wifi-watch.disconnecting-failed").to_owned(),
            ),
        };
        let (WifiTarget::Connect { interface, .. } | WifiTarget::Disconnect { interface }) = target;
        let name = description(&links, interface);
        let reply = match result {
            Ok(()) => {
                self.log(
                    Level::Info,
                    tr!("wifi-watch.from-the-tray-menu", name, done),
                );
                WatchReply::Done {
                    ok: true,
                    text: done,
                }
            }
            Err(error) => {
                self.log(Level::Warning, format!("{name}: {failed}: {error}"));
                WatchReply::Done {
                    ok: false,
                    text: format!("{failed}: {error}"),
                }
            }
        };
        let _ = self.results.send_blocking(reply);
    }

    fn report(&mut self, links: Vec<WifiLink>) {
        let status = WifiStatus {
            links,
            profiles: self.profiles.clone(),
            access_points: self.access_points.clone(),
        };
        if self.reported.as_ref() != Some(&status) {
            self.reported = Some(status.clone());
            let _ = self.results.send_blocking(WatchReply::Status(status));
        }
    }
}

/// Name of an adapter in the log.
fn description(links: &[WifiLink], id: AdapterId) -> String {
    links
        .iter()
        .find(|link| link.id == id)
        .map_or_else(|| id.to_string(), |link| link.description.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use netmorph_core::wifi_options::Radio;

    #[test]
    fn adapters_are_named_by_their_description() {
        let id = AdapterId::from_u128(1);
        let links = [WifiLink {
            id,
            description: "Wi-Fi card".to_owned(),
            radio: Radio::On,
            profile: None,
            bssid: None,
        }];
        assert_eq!(description(&links, id), "Wi-Fi card");
        let other = AdapterId::from_u128(2);
        assert_eq!(description(&links, other), other.to_string());
    }
}
