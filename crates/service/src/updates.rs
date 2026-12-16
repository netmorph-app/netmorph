// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Looks for new versions of netmorph and installs them.
//!
//! - [`run`] looks once a day, clients ask for a check at any time. What is
//!   found is kept until the next check; nothing is loaded before a client
//!   asks for the installation.
//! - [`Updates::install`] checks the signature and the checksum of the
//!   setup, writes it to a folder below the program folder, which only
//!   administrators can change, and starts it. Setup then stops this service and starts the new
//!   one. The data folder does not fit: the new service opens everything in
//!   it exclusively to secure it, while Setup still runs.
//! - [`Updates::finish`] runs at the start of every service. It tells from
//!   the file with the update under way whether Setup succeeded, and starts
//!   the app again in the sessions it ran in.
//!
//! Everything that can take long runs on threads of its own, which are left
//! behind when the service stops: Setup stops the service while such a
//! thread waits for it. Details in
//! `docs/installer.md#updates-through-the-service`.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use netmorph_core::log::{self, Level, LogEntry, Logger};
use netmorph_core::update::{
    AppSession, FOLDER_NAME, PENDING_FILE_NAME, PendingUpdate, Version, check_setup,
    check_signature, current_version, setup_name,
};
use netmorph_i18n::{inherit, tr};
use netmorph_platform::policy::UpdateOrigin;
use netmorph_platform::updates::Files;
use netmorph_platform::{policy, sessions, updates};
use netmorph_protocol::message::{
    Caller, Fault, FaultCode, InstallUpdate, UpdateSource, Updates as View,
};
use tokio::sync::{oneshot, watch};

use crate::handler::Shared;

/// Category of the log entries.
const UPDATE: &str = "update";

/// File name of the app.
const APP: &str = "netmorph-app.exe";

/// Name of the log of Setup in the folder of the updates.
const SETUP_LOG: &str = "setup.log";

/// Waits for Setup and returns its exit code.
pub type Setup = Box<dyn FnOnce() -> io::Result<Option<i32>> + Send>;

/// What the updates need of the system. The functions may block.
pub trait System: fmt::Debug + Send + Sync + 'static {
    /// Where updates come from.
    fn origin(&self) -> io::Result<UpdateOrigin>;
    /// The newest version there.
    fn newest(&self, origin: &UpdateOrigin) -> io::Result<Option<Version>>;
    /// Loads the files of a version.
    fn load(&self, origin: &UpdateOrigin, version: &Version) -> io::Result<Files>;
    /// The sessions the app runs in.
    fn app_sessions(&self) -> io::Result<Vec<u32>>;
    /// Starts the app in a session.
    fn start_app(&self, session: AppSession) -> io::Result<()>;
    /// Starts Setup without its windows.
    fn start_setup(&self, setup: &Path, log: &Path) -> io::Result<Setup>;
}

/// The computer the service runs on.
#[derive(Debug, Clone, Copy, Default)]
pub struct Computer;

impl System for Computer {
    fn origin(&self) -> io::Result<UpdateOrigin> {
        policy::update_origin()
    }

    fn newest(&self, origin: &UpdateOrigin) -> io::Result<Option<Version>> {
        updates::newest(origin)
    }

    fn load(&self, origin: &UpdateOrigin, version: &Version) -> io::Result<Files> {
        updates::load(origin, version)
    }

    fn app_sessions(&self) -> io::Result<Vec<u32>> {
        sessions::running_in(APP)
    }

    fn start_app(&self, session: AppSession) -> io::Result<()> {
        // Next to the service, so below %ProgramFiles% as well.
        let app = std::env::current_exe()?.with_file_name(APP);
        let arguments = if session.show_window { "" } else { "--tray" };
        sessions::start_in(session.id, &app, arguments)
    }

    fn start_setup(&self, setup: &Path, log: &Path) -> io::Result<Setup> {
        let mut parameter = std::ffi::OsString::from("/LOG=");
        parameter.push(log);
        let mut child = std::process::Command::new(setup)
            .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
            .arg(parameter)
            .spawn()?;
        Ok(Box::new(move || child.wait().map(|status| status.code())))
    }
}

/// The program folder, if Setup installed this service: only there can users
/// change nothing, and only there does Setup replace it.
#[cfg(windows)]
pub fn program_folder() -> Option<PathBuf> {
    let program = std::env::current_exe().ok()?;
    netmorph_platform::security::is_protected_location(&program)
        .unwrap_or_default()
        .then(|| program.parent().map(Path::to_owned))
        .flatten()
}

/// Setup exists only for Windows.
#[cfg(not(windows))]
pub fn program_folder() -> Option<PathBuf> {
    None
}

/// What the service knows about new versions.
#[derive(Debug, Default)]
struct State {
    /// Last successful check since the start of the service.
    last_check: Option<SystemTime>,
    /// When the last check started, and whether it failed.
    last_attempt: Option<(Instant, bool)>,
    /// The newest version and where it was found.
    found: Option<(UpdateOrigin, Version)>,
    /// Why the last check or installation failed.
    problem: Option<String>,
    installing: bool,
}

impl State {
    /// The version to install from there, if it is newer than this one.
    fn available(&self, origin: &UpdateOrigin) -> Option<&Version> {
        self.found
            .as_ref()
            .filter(|(found_in, version)| found_in == origin && *version > current_version())
            .map(|(_, version)| version)
    }
}

/// New versions and their installation.
#[derive(Debug)]
pub struct Updates {
    system: Arc<dyn System>,
    /// Folder for the setup, `None` if Setup did not install this service.
    folder: Option<PathBuf>,
    state: Arc<Mutex<State>>,
    /// Held during a check, so that only one runs at a time.
    checking: tokio::sync::Mutex<()>,
}

impl Updates {
    /// Updates with the [`program_folder`] of the service.
    pub fn new(program_folder: Option<&Path>, system: Arc<dyn System>) -> Self {
        Self {
            system,
            folder: program_folder.map(|dir| dir.join(FOLDER_NAME)),
            state: Arc::default(),
            checking: tokio::sync::Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// What clients see.
    pub fn view(&self, automatic_check: bool) -> View {
        let origin = self.system.origin();
        let state = self.state();
        let (source, available, problem) = match &origin {
            Ok(origin) => (
                match origin {
                    UpdateOrigin::Releases => UpdateSource::Releases,
                    UpdateOrigin::Folder { path, .. } => UpdateSource::Folder {
                        path: path.display().to_string(),
                    },
                    UpdateOrigin::Off => UpdateSource::Off,
                },
                state.available(origin).map(Version::to_string),
                state.problem.clone(),
            ),
            Err(error) => (UpdateSource::Off, None, Some(policy_unreadable(error))),
        };
        View {
            installed: netmorph_core::VERSION.to_owned(),
            source,
            automatic_check,
            last_check: state.last_check.map(log::format_time),
            available,
            problem,
            installing: state.installing,
        }
    }

    /// Where updates come from, a fault if there are none.
    fn origin(&self) -> Result<UpdateOrigin, Fault> {
        match self.system.origin() {
            Ok(UpdateOrigin::Off) => Err(unavailable(tr!("update.switched-off-by-the-policy"))),
            Ok(origin) => Ok(origin),
            Err(error) => Err(unavailable(policy_unreadable(&error))),
        }
    }

    /// Whether the next check by itself is due.
    fn is_due(&self, timing: &Timing) -> bool {
        if self.origin().is_err() {
            return false;
        }
        match self.state().last_attempt {
            None => true,
            Some((time, failed)) => {
                time.elapsed()
                    >= if failed {
                        timing.retry
                    } else {
                        timing.interval
                    }
            }
        }
    }

    /// Looks for a new version. A failure goes into the state; only updates
    /// that are switched off are a fault.
    pub async fn check(&self, logger: &Logger) -> Result<(), Fault> {
        let _checking = self.checking.lock().await;
        let origin = self.origin()?;
        let started = Instant::now();
        let result = on_thread({
            let system = Arc::clone(&self.system);
            let origin = origin.clone();
            move || system.newest(&origin).map_err(|error| error.to_string())
        })
        .await;
        let mut state = self.state();
        state.last_attempt = Some((started, result.is_err()));
        match result {
            Ok(newest) => {
                let before = state.available(&origin).cloned();
                state.last_check = Some(SystemTime::now());
                state.problem = None;
                state.found = newest.map(|version| (origin.clone(), version));
                let available = state.available(&origin);
                if let Some(version) = available.filter(|version| Some(*version) != before.as_ref())
                {
                    logger.info(UPDATE, tr!("update.version-is-available", version));
                }
            }
            Err(error) => {
                let problem = tr!("update.the-check-failed", error);
                if state.problem.as_ref() != Some(&problem) {
                    logger.warning(UPDATE, problem.as_str());
                }
                state.problem = Some(problem);
            }
        }
        Ok(())
    }

    /// Loads the version, checks it and starts its setup. Succeeds once
    /// Setup runs.
    pub async fn install(
        &self,
        logger: &Logger,
        caller: &Caller,
        args: InstallUpdate,
    ) -> Result<(), Fault> {
        let origin = self.origin()?;
        let Some(folder) = self.folder.clone() else {
            return Err(unavailable(tr!("update.this-service-was-not-installed")));
        };
        let version = {
            let mut state = self.state();
            let version = state
                .available(&origin)
                .filter(|version| version.to_string() == args.version)
                .cloned()
                .ok_or_else(|| {
                    Fault::new(
                        FaultCode::NotFound,
                        tr!("update.version-cannot-be-installed", version = args.version),
                    )
                })?;
            if state.installing {
                return Err(Fault::new(
                    FaultCode::Busy,
                    tr!("update.an-update-is-being-installed"),
                ));
            }
            state.installing = true;
            state.problem = None;
            version
        };
        logger.log(
            LogEntry::new(
                Level::Info,
                UPDATE,
                tr!("update.installing-version", version),
            )
            .field("caller", caller.account.as_str()),
        );
        let result = on_thread({
            let system = Arc::clone(&self.system);
            let version = version.clone();
            let window = args.show_window.then_some(caller.session_id);
            move || start(&*system, &origin, &version, &folder, window)
        })
        .await;
        match result {
            Ok((pending, setup)) => {
                self.watch(logger, pending, setup);
                Ok(())
            }
            Err(error) => {
                let problem = tr!("update.version-was-not-installed", version, error);
                logger.error(UPDATE, problem.as_str());
                let mut state = self.state();
                state.installing = false;
                state.problem = Some(problem.clone());
                Err(unavailable(problem))
            }
        }
    }

    /// Waits for Setup on a thread. Usually Setup stops the service first
    /// and the thread ends with it; it goes on only if Setup gave up before.
    fn watch(&self, logger: &Logger, pending: PendingUpdate, setup: Setup) {
        let state = Arc::clone(&self.state);
        let system = Arc::clone(&self.system);
        let log = logger.clone();
        let file = self.pending_file();
        let spawned = std::thread::Builder::new()
            .name("netmorph-setup".to_owned())
            .spawn(inherit(move || {
                let error = match setup() {
                    Ok(Some(code)) => tr!("update.setup-ended-with-exit-code", code),
                    Ok(None) => tr!("update.setup-was-ended").to_owned(),
                    Err(error) => error.to_string(),
                };
                let problem = tr!(
                    "update.version-was-not-installed",
                    version = pending.to,
                    error
                );
                log.error(UPDATE, problem.as_str());
                {
                    let mut state = lock(&state);
                    state.installing = false;
                    state.problem = Some(problem);
                }
                if let Some(file) = file {
                    let _ = std::fs::remove_file(file);
                }
                restart_app(&*system, &log, &pending.sessions);
            }));
        if let Err(error) = spawned {
            logger.warning(UPDATE, tr!("central.cannot-start-a-thread", error));
        }
    }

    fn pending_file(&self) -> Option<PathBuf> {
        Some(self.folder.as_ref()?.join(PENDING_FILE_NAME))
    }

    /// Ends an update the service before this one started: logs whether this
    /// is the new version and starts the app again.
    pub fn finish(&self, logger: &Logger) {
        let Some(file) = self.pending_file() else {
            return;
        };
        let pending = match PendingUpdate::take(&file) {
            Ok(Some(pending)) => pending,
            Ok(None) => return,
            Err(error) => {
                logger.warning(UPDATE, tr!("update.the-state-of-the-update", error));
                return;
            }
        };
        if pending.to == current_version() {
            logger.info(
                UPDATE,
                tr!(
                    "update.updated-from-to",
                    from = pending.from,
                    to = pending.to
                ),
            );
        } else {
            let problem = tr!(
                "update.version-was-not-installed",
                version = pending.to,
                error = tr!(
                    "update.see-the-log-of-setup",
                    path = file.with_file_name(SETUP_LOG).display()
                )
            );
            logger.error(UPDATE, problem.as_str());
            self.state().problem = Some(problem);
        }
        restart_app(&*self.system, logger, &pending.sessions);
    }
}

/// Loads and checks the setup, writes what the next service needs and
/// starts Setup. `window` is the session in which the app shows its window
/// afterwards.
fn start(
    system: &dyn System,
    origin: &UpdateOrigin,
    version: &Version,
    folder: &Path,
    window: Option<u32>,
) -> Result<(PendingUpdate, Setup), String> {
    let text = |error: io::Error| error.to_string();
    let files = system.load(origin, version).map_err(text)?;
    let own_key = match origin {
        UpdateOrigin::Folder { key, .. } => key.as_deref(),
        UpdateOrigin::Releases | UpdateOrigin::Off => None,
    };
    check_signature(&files.checksum, &files.signature, own_key)?;
    check_setup(version, &files.setup, &files.checksum)?;
    // Removes the setup of an earlier update as well.
    match std::fs::remove_dir_all(folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(text(error)),
        _ => {}
    }
    std::fs::create_dir_all(folder).map_err(text)?;
    let setup = folder.join(setup_name(version));
    std::fs::write(&setup, &files.setup).map_err(text)?;
    let pending = PendingUpdate {
        from: current_version(),
        to: version.clone(),
        sessions: system
            .app_sessions()
            .map_err(text)?
            .into_iter()
            .map(|id| AppSession {
                id,
                show_window: window == Some(id),
            })
            .collect(),
    };
    let file = folder.join(PENDING_FILE_NAME);
    pending.save(&file).map_err(text)?;
    match system.start_setup(&setup, &folder.join(SETUP_LOG)) {
        Ok(running) => Ok((pending, running)),
        Err(error) => {
            let _ = std::fs::remove_file(file);
            Err(text(error))
        }
    }
}

fn restart_app(system: &dyn System, logger: &Logger, sessions: &[AppSession]) {
    for session in sessions {
        if let Err(error) = system.start_app(*session) {
            logger.warning(
                UPDATE,
                tr!(
                    "update.the-app-was-not-started",
                    session = session.id,
                    error
                ),
            );
        }
    }
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

fn unavailable(text: impl Into<String>) -> Fault {
    Fault::new(FaultCode::Unavailable, text)
}

fn policy_unreadable(error: &io::Error) -> String {
    tr!("service.the-policy-cannot-be-read", error)
}

/// Runs `work` on a thread of its own. It is left behind when the service
/// stops, unlike the threads of the runtime, whose end the stop would wait
/// for.
async fn on_thread<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (sender, receiver) = oneshot::channel();
    let work = inherit(work);
    std::thread::Builder::new()
        .name("netmorph-update".to_owned())
        .spawn(move || {
            let _ = sender.send(work());
        })
        .map_err(|error| tr!("central.cannot-start-a-thread", error))?;
    receiver
        .await
        .unwrap_or_else(|_| Err(tr!("update.ended-unexpectedly").to_owned()))
}

/// The times of the checks by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    /// Time after the start of the service before the first check; the
    /// network of a computer that just started is not there yet.
    pub start: Duration,
    /// Time between two looks at the settings.
    pub tick: Duration,
    /// Time between two checks.
    pub interval: Duration,
    /// Time after a failed check.
    pub retry: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            start: Duration::from_secs(2 * 60),
            tick: Duration::from_secs(60),
            interval: Duration::from_secs(24 * 60 * 60),
            retry: Duration::from_secs(60 * 60),
        }
    }
}

/// Looks for new versions until `stop` turns true or its sender is gone.
pub async fn run<H: Send + Sync + 'static>(
    shared: Arc<Shared<H>>,
    mut stop: watch::Receiver<bool>,
    timing: Timing,
) {
    let mut wait = timing.start;
    loop {
        tokio::select! {
            _ = stop.wait_for(|stop| *stop) => return,
            () = tokio::time::sleep(wait) => {}
        }
        wait = timing.tick;
        let updates = shared.updates();
        if !shared.computer_settings().check_for_updates || !updates.is_due(&timing) {
            continue;
        }
        tokio::select! {
            _ = stop.wait_for(|stop| *stop) => return,
            // The state names a failure.
            _ = updates.check(shared.logger()) => {}
        }
    }
}

#[cfg(test)]
pub mod tests {
    use std::sync::mpsc;

    use netmorph_core::signature::{NAMESPACE, testing::sign};

    use super::*;

    /// A computer with one release. SHA-256 of its setup `abc` is given.
    #[derive(Debug)]
    pub struct Fake {
        pub origin: Mutex<UpdateOrigin>,
        pub newest: Mutex<Result<Option<Version>, String>>,
        pub checks: Mutex<usize>,
        pub checksum: Mutex<String>,
        /// Seed of the key the checksum is signed with.
        pub key: Mutex<u8>,
        pub started: Mutex<Vec<AppSession>>,
        /// Exit code of Setup, which ends when the sender sends it.
        pub setup: Mutex<Option<mpsc::Receiver<i32>>>,
        pub setups: Mutex<Vec<PathBuf>>,
    }

    /// SHA-256 of `abc`, FIPS 180-2.
    const SUM: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    /// Seed of the key the policy of the fake trusts.
    const KEY: u8 = 1;

    /// The folder the fake takes its updates from.
    fn folder(path: &str) -> UpdateOrigin {
        UpdateOrigin::Folder {
            path: path.into(),
            key: Some(sign(KEY, NAMESPACE, b"").0),
        }
    }

    impl Default for Fake {
        fn default() -> Self {
            Self {
                origin: Mutex::new(folder("/updates")),
                newest: Mutex::new(Ok(Some(newer()))),
                checks: Mutex::default(),
                checksum: Mutex::new(format!("{SUM}  {}\n", setup_name(&newer()))),
                key: Mutex::new(KEY),
                started: Mutex::default(),
                setup: Mutex::default(),
                setups: Mutex::default(),
            }
        }
    }

    /// A version above every one this test is built with.
    pub fn newer() -> Version {
        Version::new(999, 0, 0)
    }

    impl System for Fake {
        fn origin(&self) -> io::Result<UpdateOrigin> {
            Ok(self.origin.lock().unwrap().clone())
        }

        fn newest(&self, _: &UpdateOrigin) -> io::Result<Option<Version>> {
            *self.checks.lock().unwrap() += 1;
            self.newest
                .lock()
                .unwrap()
                .clone()
                .map_err(io::Error::other)
        }

        fn load(&self, _: &UpdateOrigin, _: &Version) -> io::Result<Files> {
            let checksum = self.checksum.lock().unwrap().clone();
            let key = *self.key.lock().unwrap();
            Ok(Files {
                setup: b"abc".to_vec(),
                signature: sign(key, NAMESPACE, checksum.as_bytes()).1,
                checksum,
            })
        }

        fn app_sessions(&self) -> io::Result<Vec<u32>> {
            Ok(vec![1, 2])
        }

        fn start_app(&self, session: AppSession) -> io::Result<()> {
            self.started.lock().unwrap().push(session);
            Ok(())
        }

        fn start_setup(&self, setup: &Path, _: &Path) -> io::Result<Setup> {
            assert_eq!(std::fs::read(setup)?, b"abc");
            self.setups.lock().unwrap().push(setup.to_owned());
            let end = self.setup.lock().unwrap().take();
            Ok(Box::new(move || match end {
                Some(end) => Ok(end.recv().ok()),
                // Like a service that Setup stops: the thread never goes on.
                None => loop {
                    std::thread::park();
                },
            }))
        }
    }

    fn caller() -> Caller {
        Caller {
            account: r"HOST\user".to_owned(),
            sid: "S-1-5-21-1".to_owned(),
            elevated: false,
            session_id: 2,
            process_id: 7,
        }
    }

    fn args(version: &Version) -> InstallUpdate {
        InstallUpdate {
            version: version.to_string(),
            show_window: true,
        }
    }

    fn updates(fake: &Arc<Fake>) -> (tempfile::TempDir, Updates) {
        let dir = tempfile::tempdir().unwrap();
        let system: Arc<dyn System> = Arc::<Fake>::clone(fake);
        let updates = Updates::new(Some(dir.path()), system);
        (dir, updates)
    }

    fn logger() -> Logger {
        Logger::new(false)
    }

    #[tokio::test]
    async fn a_check_finds_only_newer_versions() {
        let fake = Arc::new(Fake::default());
        let (_dir, updates) = updates(&fake);
        let view = updates.view(true);
        assert_eq!(view.installed, netmorph_core::VERSION);
        let path = PathBuf::from("/updates").display().to_string();
        assert_eq!(view.source, UpdateSource::Folder { path });
        assert_eq!((view.available, view.last_check), (None, None));

        updates.check(&logger()).await.unwrap();
        let view = updates.view(true);
        assert_eq!(view.available, Some(newer().to_string()));
        assert!(view.last_check.is_some());

        // What was found elsewhere does not count any more.
        *fake.origin.lock().unwrap() = UpdateOrigin::Releases;
        assert_eq!(updates.view(true).available, None);

        for version in [current_version(), Version::new(0, 0, 1)] {
            *fake.newest.lock().unwrap() = Ok(Some(version));
            updates.check(&logger()).await.unwrap();
            assert_eq!(updates.view(true).available, None);
        }
    }

    #[tokio::test]
    async fn a_failed_check_is_told_and_keeps_what_was_found() {
        let fake = Arc::new(Fake::default());
        let (_dir, updates) = updates(&fake);
        updates.check(&logger()).await.unwrap();
        *fake.newest.lock().unwrap() = Err("no network".to_owned());
        updates.check(&logger()).await.unwrap();
        let view = updates.view(true);
        assert!(view.problem.unwrap().contains("no network"));
        assert_eq!(view.available, Some(newer().to_string()));

        *fake.newest.lock().unwrap() = Ok(None);
        updates.check(&logger()).await.unwrap();
        let view = updates.view(true);
        assert_eq!((view.problem, view.available), (None, None));
    }

    #[tokio::test]
    async fn switched_off_nothing_is_checked_or_installed() {
        let fake = Arc::new(Fake::default());
        let (_dir, updates) = updates(&fake);
        updates.check(&logger()).await.unwrap();
        *fake.origin.lock().unwrap() = UpdateOrigin::Off;
        let fault = updates.check(&logger()).await.unwrap_err();
        assert_eq!(fault.code, FaultCode::Unavailable);
        let fault = updates
            .install(&logger(), &caller(), args(&newer()))
            .await
            .unwrap_err();
        assert_eq!(fault.code, FaultCode::Unavailable);
        assert_eq!(*fake.checks.lock().unwrap(), 1);
        let view = updates.view(true);
        assert_eq!((view.source, view.available), (UpdateSource::Off, None));
    }

    #[tokio::test]
    async fn an_update_starts_setup_and_the_next_service_finishes_it() {
        let fake = Arc::new(Fake::default());
        let (dir, updates) = updates(&fake);
        // Nothing was found yet, then another version than the one agreed to.
        for _ in 0..2 {
            let other = Version::new(998, 0, 0);
            let fault = updates
                .install(&logger(), &caller(), args(&other))
                .await
                .unwrap_err();
            assert_eq!(fault.code, FaultCode::NotFound);
            updates.check(&logger()).await.unwrap();
        }
        updates
            .install(&logger(), &caller(), args(&newer()))
            .await
            .unwrap();
        let folder = dir.path().join(FOLDER_NAME);
        assert_eq!(
            *fake.setups.lock().unwrap(),
            [folder.join(setup_name(&newer()))]
        );
        assert!(updates.view(true).installing);
        let fault = updates
            .install(&logger(), &caller(), args(&newer()))
            .await
            .unwrap_err();
        assert_eq!(fault.code, FaultCode::Busy);
        assert!(fake.started.lock().unwrap().is_empty());

        // The next service has the old version: Setup gave up.
        let system: Arc<dyn System> = Arc::<Fake>::clone(&fake);
        let next = Updates::new(Some(dir.path()), system);
        next.finish(&logger());
        let problem = next.view(true).problem.unwrap();
        assert!(problem.contains("999.0.0"), "{problem}");
        let sessions =
            [(1, false), (2, true)].map(|(id, show_window)| AppSession { id, show_window });
        assert_eq!(*fake.started.lock().unwrap(), sessions);
        // Only once.
        next.finish(&logger());
        assert_eq!(fake.started.lock().unwrap().len(), 2);
    }

    #[test]
    fn the_new_version_reports_no_problem() {
        let fake = Arc::new(Fake::default());
        let (dir, updates) = updates(&fake);
        let folder = dir.path().join(FOLDER_NAME);
        std::fs::create_dir(&folder).unwrap();
        PendingUpdate {
            from: Version::new(0, 0, 1),
            to: current_version(),
            sessions: vec![AppSession {
                id: 4,
                show_window: false,
            }],
        }
        .save(&folder.join(PENDING_FILE_NAME))
        .unwrap();
        updates.finish(&logger());
        assert_eq!(updates.view(true).problem, None);
        assert_eq!(fake.started.lock().unwrap()[0].id, 4);
    }

    #[tokio::test]
    async fn a_wrong_checksum_starts_nothing() {
        let fake = Arc::new(Fake::default());
        *fake.checksum.lock().unwrap() = format!("{}  {}", "0".repeat(64), setup_name(&newer()));
        let (dir, updates) = updates(&fake);
        updates.check(&logger()).await.unwrap();
        let fault = updates
            .install(&logger(), &caller(), args(&newer()))
            .await
            .unwrap_err();
        assert!(fault.message.contains("checksum"), "{}", fault.message);
        assert!(fake.setups.lock().unwrap().is_empty());
        assert!(!dir.path().join(FOLDER_NAME).exists());
        let view = updates.view(true);
        assert!(!view.installing && view.problem.is_some());
    }

    #[tokio::test]
    async fn a_signature_of_an_unknown_key_starts_nothing() {
        let fake = Arc::new(Fake::default());
        *fake.key.lock().unwrap() = KEY + 1;
        let (dir, updates) = updates(&fake);
        updates.check(&logger()).await.unwrap();
        let fault = updates
            .install(&logger(), &caller(), args(&newer()))
            .await
            .unwrap_err();
        assert!(fault.message.contains("signature"), "{}", fault.message);
        // The key of the policy counts only for its folder.
        *fake.key.lock().unwrap() = KEY;
        *fake.origin.lock().unwrap() = UpdateOrigin::Releases;
        updates.check(&logger()).await.unwrap();
        let fault = updates
            .install(&logger(), &caller(), args(&newer()))
            .await
            .unwrap_err();
        assert!(fault.message.contains("signature"), "{}", fault.message);
        assert!(fake.setups.lock().unwrap().is_empty());
        assert!(!dir.path().join(FOLDER_NAME).exists());
    }

    #[tokio::test]
    async fn a_service_without_setup_is_not_updated() {
        let fake = Arc::new(Fake::default());
        let system: Arc<dyn System> = Arc::<Fake>::clone(&fake);
        let updates = Updates::new(None, system);
        updates.finish(&logger());
        updates.check(&logger()).await.unwrap();
        let fault = updates
            .install(&logger(), &caller(), args(&newer()))
            .await
            .unwrap_err();
        assert_eq!(fault.code, FaultCode::Unavailable);
    }

    #[tokio::test]
    async fn a_setup_that_gives_up_brings_the_app_back() {
        let fake = Arc::new(Fake::default());
        let (end, setup) = mpsc::channel();
        *fake.setup.lock().unwrap() = Some(setup);
        let (dir, updates) = updates(&fake);
        updates.check(&logger()).await.unwrap();
        updates
            .install(&logger(), &caller(), args(&newer()))
            .await
            .unwrap();
        end.send(5).unwrap();
        for _ in 0..500 {
            if fake.started.lock().unwrap().len() == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(fake.started.lock().unwrap().len(), 2);
        let view = updates.view(true);
        assert!(!view.installing);
        assert!(view.problem.unwrap().contains('5'));
        let pending = dir.path().join(FOLDER_NAME).join(PENDING_FILE_NAME);
        assert!(!pending.exists());
    }

    #[test]
    fn checks_by_itself_follow_the_times() {
        let fake = Arc::new(Fake::default());
        let (_dir, updates) = updates(&fake);
        let timing = Timing {
            interval: Duration::from_secs(1000),
            retry: Duration::ZERO,
            ..Timing::default()
        };
        assert!(updates.is_due(&timing));
        updates.state().last_attempt = Some((Instant::now(), false));
        assert!(!updates.is_due(&timing));
        updates.state().last_attempt = Some((Instant::now(), true));
        assert!(updates.is_due(&timing));
        *fake.origin.lock().unwrap() = UpdateOrigin::Off;
        assert!(!updates.is_due(&timing));
    }
}
