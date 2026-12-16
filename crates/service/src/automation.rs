// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Drives the automatic activation before sign-in in the service.
//!
//! [`run`] asks the runner of [`crate::prelogon`] every second and carries
//! out what it answers. Two threads read what the conditions ask for, as in
//! the app: one the sessions, the adapters, Wi-Fi networks, the networks of
//! Windows, gateways and VPN connections, the other pings. They read only
//! while the setting of the computer is on, and everything but the sessions
//! only while nobody is signed in. Details in
//! `docs/automation.md#activation-before-sign-in`.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use netmorph_core::activation::SettingHandler;
use netmorph_core::adapter::NetworkAdapter;
use netmorph_core::condition::{LocalTime, Needs, Observed};
use netmorph_core::log::{LogEntry, Logger};
use netmorph_i18n::tr;
use tokio::sync::watch;

use crate::handler::Shared;
use crate::prelogon::{Action, CATEGORY, Inputs, PreLogon};

/// How the service reads the computer for the automatic activation.
pub trait Probe: Send + Sync + 'static {
    /// The users signed in, see
    /// [`netmorph_platform::sessions::signed_in_users`].
    fn signed_in_users(&self) -> io::Result<Vec<String>>;

    /// The network adapters.
    fn adapters(&self) -> io::Result<Vec<NetworkAdapter>>;

    /// Calls `on_change` when the adapters have changed, until the returned
    /// value is dropped.
    fn watch_adapters(&self, on_change: Box<dyn FnMut() + Send>) -> io::Result<Box<dyn Send>>;

    /// What the conditions need, without the pings.
    fn observe(&self, needs: &Needs, scan: bool) -> Observed;

    /// Who answers a ping, by host.
    fn ping_all(&self, hosts: &BTreeSet<String>) -> BTreeMap<String, bool>;

    /// Day and time of the computer.
    fn local_time(&self) -> Option<LocalTime>;
}

/// Reads the computer the service runs on.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemProbe;

impl Probe for SystemProbe {
    fn signed_in_users(&self) -> io::Result<Vec<String>> {
        netmorph_platform::sessions::signed_in_users()
    }

    fn adapters(&self) -> io::Result<Vec<NetworkAdapter>> {
        netmorph_platform::adapters::list()
    }

    fn watch_adapters(&self, on_change: Box<dyn FnMut() + Send>) -> io::Result<Box<dyn Send>> {
        netmorph_platform::adapters::watch(on_change).map(|watch| Box::new(watch) as Box<dyn Send>)
    }

    fn observe(&self, needs: &Needs, scan: bool) -> Observed {
        netmorph_platform::conditions::observe(needs, scan)
    }

    fn ping_all(&self, hosts: &BTreeSet<String>) -> BTreeMap<String, bool> {
        netmorph_platform::conditions::ping_all(hosts)
    }

    fn local_time(&self) -> Option<LocalTime> {
        netmorph_platform::conditions::local_time()
    }
}

/// The times of the driver.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    /// Time between two questions to the runner.
    pub tick: Duration,
    /// Time between two readings of the sessions.
    pub sessions: Duration,
    /// Time between two readings for the conditions.
    pub observe: Duration,
    /// Time between two readings of the adapters without a change the
    /// system reports.
    pub adapters: Duration,
    /// Time between two scans for access points.
    pub scan: Duration,
    /// Pause between two rounds of pings.
    pub ping: Duration,
}

impl Default for Timing {
    /// The times of the app, see `docs/automation.md#condition-types`.
    fn default() -> Self {
        Self {
            tick: Duration::from_secs(1),
            sessions: Duration::from_secs(1),
            observe: Duration::from_secs(5),
            adapters: Duration::from_secs(30),
            scan: Duration::from_secs(60),
            ping: Duration::from_secs(10),
        }
    }
}

/// What the reading thread is asked for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Wanted {
    /// The setting of the computer. Without it nothing is read.
    enabled: bool,
    /// What the conditions of the profiles need.
    needs: Needs,
}

/// What the threads read.
#[derive(Debug, Clone, Default)]
struct Seen {
    /// The users signed in, or why they cannot be read.
    signed_in: Option<Result<Vec<String>, String>>,
    /// The adapters, or why they cannot be read. Read while nobody is
    /// signed in.
    adapters: Option<Result<Vec<NetworkAdapter>, String>>,
    /// What was read for the conditions, without pings.
    observed: Observed,
    /// Who answered the last round of pings.
    pings: BTreeMap<String, bool>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Waits for the next request, at most `pause` if there is something to
/// do. Returns the newest request, `None` after the pause, or an error
/// when the driver has gone.
fn next<T>(
    requests: &mpsc::Receiver<T>,
    busy: bool,
    pause: Duration,
) -> Result<Option<T>, mpsc::RecvError> {
    let mut request = if busy {
        match requests.recv_timeout(pause) {
            Ok(request) => Some(request),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return Err(mpsc::RecvError),
        }
    } else {
        Some(requests.recv()?)
    };
    while let Ok(newer) = requests.try_recv() {
        request = Some(newer);
    }
    Ok(request)
}

fn due(last: Option<Instant>, interval: Duration) -> bool {
    last.is_none_or(|last| last.elapsed() >= interval)
}

/// Reads the sessions and, while nobody is signed in, the adapters and
/// what the conditions need.
fn read(
    probe: &dyn Probe,
    timing: Timing,
    requests: &mpsc::Receiver<Wanted>,
    seen: &Mutex<Seen>,
    logger: &Logger,
) {
    let mut wanted = Wanted::default();
    let changed = Arc::new(AtomicBool::new(false));
    // `None` until tried; an adapter watch that cannot start is not tried
    // again, the adapters are then read in the interval only.
    let mut adapter_watch: Option<Option<Box<dyn Send>>> = None;
    let mut last_adapters = None;
    let mut last_observed = None;
    let mut last_scan = None;
    loop {
        match next(requests, wanted.enabled, timing.sessions) {
            Ok(Some(request)) => {
                if request.needs != wanted.needs {
                    last_observed = None;
                }
                wanted = request;
            }
            Ok(None) => {}
            Err(_) => break,
        }
        if !wanted.enabled {
            *lock(seen) = Seen::default();
            adapter_watch = None;
            (last_adapters, last_observed) = (None, None);
            continue;
        }
        let users = probe.signed_in_users().map_err(|error| error.to_string());
        let nobody = matches!(&users, Ok(users) if users.is_empty());
        lock(seen).signed_in = Some(users);
        if !nobody {
            let mut seen = lock(seen);
            seen.adapters = None;
            seen.observed = Observed::default();
            (last_adapters, last_observed) = (None, None);
            continue;
        }
        if adapter_watch.is_none() {
            let flag = Arc::clone(&changed);
            let watch = probe
                .watch_adapters(Box::new(move || flag.store(true, Ordering::Relaxed)))
                .inspect_err(|error| {
                    logger.warning(
                        CATEGORY,
                        tr!("automation.changes-of-the-network-adapters", error),
                    );
                })
                .ok();
            adapter_watch = Some(watch);
        }
        if changed.swap(false, Ordering::Relaxed) {
            (last_adapters, last_observed) = (None, None);
        }
        if due(last_adapters, timing.adapters) {
            last_adapters = Some(Instant::now());
            let adapters = probe.adapters().map_err(|error| error.to_string());
            lock(seen).adapters = Some(adapters);
        }
        if due(last_observed, timing.observe) {
            let scan = wanted.needs.wifi_scan && due(last_scan, timing.scan);
            if scan {
                last_scan = Some(Instant::now());
            }
            let observed = probe.observe(&wanted.needs, scan);
            last_observed = Some(Instant::now());
            lock(seen).observed = observed;
        }
    }
}

/// Pings the hosts the driver names, round after round.
fn ping(
    probe: &dyn Probe,
    timing: Timing,
    requests: &mpsc::Receiver<BTreeSet<String>>,
    seen: &Mutex<Seen>,
) {
    let mut hosts = BTreeSet::new();
    loop {
        match next(requests, !hosts.is_empty(), timing.ping) {
            Ok(Some(request)) => hosts = request,
            Ok(None) => {}
            Err(_) => break,
        }
        let answers = if hosts.is_empty() {
            BTreeMap::new()
        } else {
            probe.ping_all(&hosts)
        };
        lock(seen).pings = answers;
    }
}

fn write(logger: &Logger, action: Option<Action>) {
    if let Some(Action::Log(level, text)) = action {
        logger.log(LogEntry::new(level, CATEGORY, text));
    }
}

fn millis(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Runs the automatic activation before sign-in until `stop` turns true or
/// its sender is gone.
pub async fn run<H>(
    shared: Arc<Shared<H>>,
    mut stop: watch::Receiver<bool>,
    probe: Arc<dyn Probe>,
    timing: Timing,
    mut runner: PreLogon,
) where
    H: SettingHandler + Send + 'static,
{
    let logger = shared.logger().clone();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let (reader, reader_queue) = mpsc::channel::<Wanted>();
    let (pinger, pinger_queue) = mpsc::channel::<BTreeSet<String>>();
    let spawned = [
        std::thread::Builder::new()
            .name("netmorph-conditions".to_owned())
            .spawn({
                let (probe, seen, logger) = (Arc::clone(&probe), Arc::clone(&seen), logger.clone());
                move || read(&*probe, timing, &reader_queue, &seen, &logger)
            }),
        std::thread::Builder::new()
            .name("netmorph-ping".to_owned())
            .spawn({
                let (probe, seen) = (Arc::clone(&probe), Arc::clone(&seen));
                move || ping(&*probe, timing, &pinger_queue, &seen)
            }),
    ];
    for thread in spawned {
        if let Err(error) = thread {
            logger.error(
                CATEGORY,
                tr!("automation.the-automatic-activation-before-sign", error),
            );
            return;
        }
    }

    let start = Instant::now();
    let mut wanted = Wanted::default();
    let mut hosts = BTreeSet::new();
    let mut ticker = tokio::time::interval(timing.tick);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            changed = stop.changed() => {
                if changed.is_err() || *stop.borrow() {
                    break;
                }
            }
            _ = ticker.tick() => {}
        }
        if *stop.borrow() {
            break;
        }
        let enabled = shared.computer_settings().automation_before_sign_in;
        // The profiles are only looked at while the setting is on.
        let document = if enabled { shared.document() } else { None };
        let request = Wanted {
            enabled,
            needs: document.as_ref().map(Needs::of).unwrap_or_default(),
        };
        if request != wanted {
            wanted = request.clone();
            let _ = reader.send(request);
        }
        let Seen {
            signed_in,
            adapters,
            mut observed,
            pings,
        } = lock(&seen).clone();
        observed.pings = pings;
        let adapters = match adapters {
            Some(Ok(adapters)) => Some(adapters),
            Some(Err(error)) => {
                observed
                    .problems
                    .push(tr!("automation.the-network-adapters-cannot-be", error));
                None
            }
            None => None,
        };
        let inputs = Inputs {
            enabled,
            signed_in: signed_in
                .as_ref()
                .map(|users| users.as_deref().map_err(String::as_str)),
            document: document.as_ref(),
            adapters: adapters.as_deref(),
            observed: &observed,
            time: probe.local_time(),
            busy: shared.activation_runs(),
        };
        let actions = runner.tick(millis(start), &inputs);
        // Pings go out only while the runner acts.
        let ping_hosts = if runner.is_active() {
            wanted.needs.pings.clone()
        } else {
            BTreeSet::new()
        };
        if ping_hosts != hosts {
            hosts.clone_from(&ping_hosts);
            let _ = pinger.send(ping_hosts);
        }
        for action in actions {
            match action {
                Action::Log(..) => write(&logger, Some(action)),
                Action::Activate(id) => {
                    let result = shared
                        .activate_before_sign_in(id, || {
                            write(&logger, runner.started(millis(start)));
                        })
                        .await;
                    let line = match result {
                        Ok(report) => runner.finished(&report),
                        Err(fault) => runner.refused(millis(start), &fault.message),
                    };
                    write(&logger, line);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use netmorph_core::activation::StepOutcome;
    use netmorph_core::adapter::{AdapterId, AdapterKind, AdapterReference, AdapterStatus};
    use netmorph_core::automation::{
        AdapterCondition, Automation, Condition, Engine, LinkState, MatchMode, REPEAT_MS,
        any_adapter,
    };
    use netmorph_core::cipher::TestCipher;
    use netmorph_core::computer_settings::{self, ComputerSettings};
    use netmorph_core::log::{self, Level, LogQuery};
    use netmorph_core::profile::{Profile, Subprofile};
    use netmorph_core::setting::{Setting, SettingKind, TestSetting};
    use netmorph_core::store::{ProfileStore, StoreOptions};

    /// Counts the settings the service applied.
    #[derive(Debug, Clone, Default)]
    struct Counting(Arc<Mutex<Vec<&'static str>>>);

    impl SettingHandler for Counting {
        async fn apply(
            &self,
            setting: &SettingKind,
            _adapter: Option<&AdapterReference>,
        ) -> StepOutcome {
            lock(&self.0).push(setting.name());
            StepOutcome::succeeded()
        }
    }

    /// A computer with one LAN adapter whose cable and users the test
    /// changes.
    #[derive(Debug, Default)]
    struct Fake {
        users: Mutex<Vec<String>>,
        unplugged: AtomicBool,
        reads: Mutex<usize>,
    }

    impl Probe for Fake {
        fn signed_in_users(&self) -> io::Result<Vec<String>> {
            Ok(lock(&self.users).clone())
        }

        fn adapters(&self) -> io::Result<Vec<NetworkAdapter>> {
            *lock(&self.reads) += 1;
            Ok(vec![NetworkAdapter {
                id: AdapterId::from_u128(1),
                name: "Ethernet".to_owned(),
                description: String::new(),
                kind: AdapterKind::Lan,
                status: if self.unplugged.load(Ordering::Relaxed) {
                    AdapterStatus::Disconnected
                } else {
                    AdapterStatus::Connected
                },
                mac_address: None,
                permanent_mac_address: None,
            }])
        }

        fn watch_adapters(&self, _: Box<dyn FnMut() + Send>) -> io::Result<Box<dyn Send>> {
            Ok(Box::new(()))
        }

        fn observe(&self, _needs: &Needs, _scan: bool) -> Observed {
            Observed::default()
        }

        fn ping_all(&self, hosts: &BTreeSet<String>) -> BTreeMap<String, bool> {
            hosts.iter().map(|host| (host.clone(), true)).collect()
        }

        fn local_time(&self) -> Option<LocalTime> {
            None
        }
    }

    const FAST: Timing = Timing {
        tick: Duration::from_millis(10),
        sessions: Duration::from_millis(10),
        observe: Duration::from_millis(10),
        adapters: Duration::from_millis(10),
        scan: Duration::from_millis(10),
        ping: Duration::from_millis(10),
    };

    /// A data folder with the profile "Plant" for a connected LAN adapter:
    /// one setting of the service and one of the user session.
    fn folder(before_sign_in: bool) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let mut profile = Profile::new("Plant");
        let mut lan = Subprofile::new("LAN");
        lan.settings = vec![
            Setting::new(SettingKind::Test(TestSetting::new(0))),
            Setting::new(SettingKind::TestUser(TestSetting::new(0))),
        ];
        profile.subprofiles.push(lan);
        profile.automation = Some(Automation {
            apply: true,
            match_mode: MatchMode::All,
            conditions: vec![Condition::Adapter(AdapterCondition {
                adapter: any_adapter(netmorph_core::adapter::ConnectionKind::Lan),
                state: LinkState::Connected,
            })],
        });
        let mut store = ProfileStore::new(StoreOptions::new(dir.path()));
        store.load().unwrap();
        store
            .update(|document| document.profiles.push(profile))
            .unwrap();
        let mut settings = ComputerSettings::default();
        settings.automation_before_sign_in = before_sign_in;
        settings
            .save(&dir.path().join(computer_settings::FILE_NAME))
            .unwrap();
        dir
    }

    /// The messages of the automatic activation in the log so far.
    fn log_lines(shared: &Shared<Counting>) -> Vec<String> {
        let options = shared.logger().options().unwrap();
        let query = LogQuery {
            min_level: Level::Info,
            activation_id: None,
            since: None,
            limit: log::MAX_QUERY_ENTRIES,
        };
        log::read(&options.dir, &options.prefix, &query)
            .unwrap()
            .into_iter()
            .filter(|entry| entry.category == CATEGORY)
            .map(|entry| entry.message)
            .collect()
    }

    /// Waits until the log has a line that contains `text`.
    async fn wait_for(shared: &Shared<Counting>, text: &str) -> Vec<String> {
        for _ in 0..500 {
            let lines = log_lines(shared);
            if lines.iter().any(|line| line.contains(text)) {
                return lines;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("no line with '{text}' in {:?}", log_lines(shared));
    }

    struct Run {
        shared: Arc<Shared<Counting>>,
        applied: Counting,
        fake: Arc<Fake>,
        stop: watch::Sender<bool>,
        task: tokio::task::JoinHandle<()>,
        _dir: tempfile::TempDir,
    }

    /// Starts the driver without settle time.
    fn start(before_sign_in: bool, users: &[&str]) -> Run {
        let dir = folder(before_sign_in);
        let applied = Counting::default();
        let shared = Arc::new(Shared::with_system(
            Ok(dir.path().to_owned()),
            Logger::new(false),
            applied.clone(),
            Arc::new(TestCipher(1)),
        ));
        let fake = Arc::new(Fake::default());
        *lock(&fake.users) = users.iter().map(|&user| user.to_owned()).collect();
        let (stop, stopped) = watch::channel(false);
        let task = tokio::spawn(run(
            Arc::clone(&shared),
            stopped,
            Arc::clone(&fake) as Arc<dyn Probe>,
            FAST,
            PreLogon::new(Engine::new(0, REPEAT_MS)),
        ));
        Run {
            shared,
            applied,
            fake,
            stop,
            task,
            _dir: dir,
        }
    }

    #[tokio::test]
    async fn the_profile_is_activated_while_nobody_is_signed_in() {
        let run = start(true, &[]);
        let lines = wait_for(&run.shared, "activated before sign-in").await;
        assert_eq!(
            lines,
            [
                "Nobody is signed in: profiles are activated automatically",
                "Activating \"Plant\" before sign-in: any LAN adapter connected",
                "\"Plant\" activated before sign-in",
            ]
        );
        // Only the setting of the service ran.
        assert_eq!(*lock(&run.applied.0), ["test"]);

        // A user signs in: the service rests, also when the cable changes.
        *lock(&run.fake.users) = vec![r"PLANT\operator".to_owned()];
        wait_for(&run.shared, "rests").await;
        run.fake.unplugged.store(true, Ordering::Relaxed);
        let reads = *lock(&run.fake.reads);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(*lock(&run.fake.reads), reads, "nothing is read");
        assert_eq!(lock(&run.applied.0).len(), 1);

        run.stop.send(true).unwrap();
        run.task.await.unwrap();
    }

    #[tokio::test]
    async fn nothing_is_read_or_activated_while_the_setting_is_off() {
        let run = start(false, &[]);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(log_lines(&run.shared), Vec::<String>::new());
        assert_eq!(*lock(&run.fake.reads), 0);
        assert!(lock(&run.applied.0).is_empty());
        // Dropping the stop signal ends the driver as well.
        drop(run.stop);
        run.task.await.unwrap();
    }

    #[tokio::test]
    async fn nothing_is_activated_while_a_user_is_signed_in() {
        let run = start(true, &[r"PLANT\operator"]);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(log_lines(&run.shared), Vec::<String>::new());
        assert_eq!(*lock(&run.fake.reads), 0);
        assert!(lock(&run.applied.0).is_empty());
        run.stop.send(true).unwrap();
        run.task.await.unwrap();
    }

    #[test]
    fn a_waiting_thread_takes_the_newest_request_and_ends_with_the_driver() {
        let (sender, receiver) = mpsc::channel();
        assert_eq!(next(&receiver, true, Duration::from_millis(1)), Ok(None));
        sender.send(1).unwrap();
        sender.send(2).unwrap();
        assert_eq!(next(&receiver, false, Duration::from_secs(5)), Ok(Some(2)));
        drop(sender);
        assert!(next(&receiver, false, Duration::from_secs(5)).is_err());
        assert!(next(&receiver, true, Duration::from_secs(5)).is_err());
    }
}
