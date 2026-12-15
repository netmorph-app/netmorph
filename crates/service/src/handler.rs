// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Operations of the service, independent of the transport.
//!
//! [`Shared`] holds what all connections share: the profile store, the log
//! and the handler of the service steps. Each connection gets a
//! [`ConnectionHandler`] that knows the caller identified during the
//! handshake. Every operation checks its arguments itself; the protocol
//! already refuses unknown operations.

use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use netmorph_core::activation::{
    self, ActivationId, ActivationObserver, Cancellation, Report, SettingHandler, Step,
    StepExecutor, StepOutcome, StepResult, StepStatus,
};
use netmorph_core::administration::{self, Protection};
use netmorph_core::cipher::Cipher;
use netmorph_core::computer_settings::{self, ComputerSettings};
use netmorph_core::exchange::{self, Decision, MergeError};
use netmorph_core::format::Format;
use netmorph_core::log::{self, Level, LogEntry, LogOptions, Logger};
use netmorph_core::profile::{ItemId, Profile, ProfileDocument, ProfileGroup};
use netmorph_core::setting::Context;
use netmorph_core::statistics::{self, Statistics};
use netmorph_core::store::{ProfileStore, StoreOptions};
use netmorph_core::tree::TreeError;
use netmorph_platform::data_protection::AccountCipher;
use netmorph_protocol::connection::{CallbackError, Handler, Peer};
use netmorph_protocol::message::{
    self as msg, ActivateProfile, ActivationReport, AddProfiles, CallbackResponse, Caller,
    ConflictDecision, DeleteItems, Event, Fault, FaultCode, ImportItems, LogLevel, LogPage,
    LogQuery, MoveItems, Outcome, ProfileEncryption, Profiles, Request, Response, SaveGroup,
    SaveProfile, ServiceInfo, ServiceRequest, StepContext, StepInfo, StepReport, StoreState,
    UserStep,
};

use crate::administration::Administration;
use crate::system::SystemSettings;

/// Start of the names of the log files of the service.
pub const LOG_PREFIX: &str = "service";

/// Category of the log entries of activations.
const ACTIVATION: &str = "activation";

/// Category of the log entries of the profile store.
const STORE: &str = "store";

/// Category of the log entries of the settings of the computer.
const SETTINGS: &str = "settings";

/// State of the service shared by all connections.
#[derive(Debug)]
pub struct Shared<H = SystemSettings> {
    store: Store,
    /// Use of the profiles, kept next to the profile file; `None` without
    /// data folder.
    statistics: Option<Mutex<StatisticsFile>>,
    /// Settings of the computer, kept next to the profile file; without
    /// data folder the defaults, which cannot be changed.
    settings: Mutex<SettingsFile>,
    /// What needs the administrator password.
    administration: Administration,
    logger: Logger,
    system: Arc<H>,
    activation: tokio::sync::Mutex<()>,
    stopping: tokio::sync::watch::Sender<bool>,
}

/// The numbers of use of the profiles and the file they are kept in.
#[derive(Debug)]
struct StatisticsFile {
    path: PathBuf,
    statistics: Statistics,
}

/// The settings of the computer and the file they are kept in.
#[derive(Debug)]
struct SettingsFile {
    path: Option<PathBuf>,
    settings: ComputerSettings,
}

/// Who asked for an activation.
#[derive(Debug, Clone, Copy)]
enum Origin<'a> {
    /// A client.
    Caller(&'a Caller),
    /// The service itself, while nobody is signed in.
    BeforeSignIn,
}

/// What a change of the profiles did: the text of its log entry and the
/// profiles it saved or added.
struct Change {
    message: String,
    changed: Vec<ItemId>,
}

impl Change {
    fn new(message: String) -> Self {
        Self {
            message,
            changed: Vec::new(),
        }
    }
}

#[derive(Debug)]
enum Store {
    Loaded(Mutex<ProfileStore>),
    Unreadable(String),
    Unavailable(String),
}

impl Shared {
    /// Opens the log and loads the profile store from the prepared data
    /// folder, with the handler of the service steps of this build.
    pub fn open(data_dir: io::Result<PathBuf>, logger: Logger) -> Self {
        Self::with_system(data_dir, logger, SystemSettings, Arc::new(AccountCipher))
    }
}

impl<H> Shared<H> {
    /// Like [`Shared::open`] with another handler for the service steps and
    /// another encryption of the profile file.
    ///
    /// The service keeps running if the folder could not be prepared or the
    /// profile file cannot be read; it then reports why and does not touch
    /// the file. The log is only opened in the prepared folder, until then
    /// the logger keeps its entries in memory.
    pub fn with_system(
        data_dir: io::Result<PathBuf>,
        logger: Logger,
        system: H,
        cipher: Arc<dyn Cipher>,
    ) -> Self {
        let statistics = data_dir.as_ref().ok().map(|dir| {
            let path = dir.join(statistics::FILE_NAME);
            Mutex::new(StatisticsFile {
                statistics: Statistics::load(&path),
                path,
            })
        });
        let settings = Mutex::new(match data_dir.as_ref() {
            Ok(dir) => {
                let path = dir.join(computer_settings::FILE_NAME);
                SettingsFile {
                    settings: ComputerSettings::load(&path),
                    path: Some(path),
                }
            }
            Err(_) => SettingsFile {
                path: None,
                settings: ComputerSettings::default(),
            },
        });
        let administration = Administration::open(
            data_dir
                .as_ref()
                .ok()
                .map(|dir| dir.join(administration::FILE_NAME)),
            &logger,
        );
        let store = match data_dir {
            Err(error) => Store::Unavailable(error.to_string()),
            Ok(dir) => {
                let options = LogOptions::new(dir.join(log::LOG_DIR_NAME), LOG_PREFIX);
                if let Err(error) = logger.open(options) {
                    logger.error("service", format!("cannot open the log: {error}"));
                }
                let mut store = ProfileStore::new(StoreOptions::new(dir)).with_cipher(cipher);
                match store.load() {
                    Ok(_) => Store::Loaded(Mutex::new(store)),
                    Err(error) => {
                        logger.error(STORE, format!("cannot read the profiles: {error}"));
                        Store::Unreadable(error.to_string())
                    }
                }
            }
        };
        Self {
            store,
            statistics,
            settings,
            administration,
            logger,
            system: Arc::new(system),
            activation: tokio::sync::Mutex::new(()),
            stopping: tokio::sync::watch::Sender::new(false),
        }
    }

    /// Cancels a running activation for the stop of the service and waits up
    /// to `limit` until it has ended, so that its running step completes.
    /// Returns whether no activation runs any more.
    pub async fn stop_activation(&self, limit: std::time::Duration) -> bool {
        self.stopping.send_replace(true);
        tokio::time::timeout(limit, self.activation.lock())
            .await
            .is_ok()
    }

    /// The log of the service.
    pub fn logger(&self) -> &Logger {
        &self.logger
    }

    /// The settings of the computer.
    pub fn computer_settings(&self) -> ComputerSettings {
        self.settings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .settings
            .clone()
    }

    /// Changes the settings of the computer and saves them. A failure to
    /// save leaves them as they were.
    fn save_computer_settings(
        &self,
        caller: &Caller,
        wanted: msg::ComputerSettings,
    ) -> Result<msg::ComputerSettings, Fault> {
        self.administration.check(caller, Protection::Settings)?;
        let mut file = self.settings.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(path) = file.path.clone() else {
            return Err(Fault::new(
                FaultCode::Unavailable,
                "the data folder is not available, the settings cannot be saved",
            ));
        };
        let mut settings = file.settings.clone();
        settings.automation_before_sign_in = wanted.automation_before_sign_in;
        if settings != file.settings {
            settings.save(&path).map_err(|error| {
                Fault::new(
                    FaultCode::Unavailable,
                    format!("the settings cannot be saved: {error}"),
                )
            })?;
            self.logger.log(
                LogEntry::new(
                    Level::Info,
                    SETTINGS,
                    format!(
                        "Automatic activation before sign-in switched {}",
                        if settings.automation_before_sign_in {
                            "on"
                        } else {
                            "off"
                        }
                    ),
                )
                .field("caller", caller.account.as_str()),
            );
            file.settings = settings;
        }
        Ok(settings_to_protocol(&file.settings))
    }

    /// Whether the profile file is encrypted.
    fn profile_encryption(&self) -> Result<ProfileEncryption, Fault> {
        self.with_store(|store| {
            Ok(ProfileEncryption {
                enabled: store.is_encrypted(),
            })
        })
    }

    /// Encrypts the profile file and its backups or decrypts them.
    fn save_profile_encryption(
        &self,
        caller: &Caller,
        wanted: ProfileEncryption,
    ) -> Result<ProfileEncryption, Fault> {
        self.administration.check(caller, Protection::Settings)?;
        let action = if wanted.enabled {
            "encrypted"
        } else {
            "decrypted"
        };
        self.with_store(|store| {
            if store.is_encrypted() == wanted.enabled {
                return Ok(wanted);
            }
            let skipped = store.set_encrypted(wanted.enabled).map_err(|error| {
                self.logger.error(
                    STORE,
                    format!("the profile file cannot be {action}: {error}"),
                );
                Fault::new(
                    FaultCode::Unavailable,
                    format!("the profile file cannot be {action}: {error}"),
                )
            })?;
            self.logger.log(
                LogEntry::new(
                    Level::Info,
                    STORE,
                    format!("Profile file and backups {action}"),
                )
                .field("caller", caller.account.as_str()),
            );
            for path in skipped {
                self.logger.warning(
                    STORE,
                    format!(
                        "the backup {} cannot be decrypted and stays encrypted",
                        path.display()
                    ),
                );
            }
            Ok(wanted)
        })
    }

    /// A copy of the profiles, `None` if they are not loaded.
    pub fn document(&self) -> Option<ProfileDocument> {
        match &self.store {
            Store::Loaded(store) => store
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .document()
                .cloned(),
            Store::Unreadable(_) | Store::Unavailable(_) => None,
        }
    }

    /// Whether an activation runs, whoever started it.
    pub fn activation_runs(&self) -> bool {
        self.activation.try_lock().is_err()
    }

    /// State of the profile store as clients see it.
    pub fn store_state(&self) -> StoreState {
        match &self.store {
            Store::Loaded(store) => {
                let store = store.lock().unwrap_or_else(PoisonError::into_inner);
                let profiles = store
                    .document()
                    .map_or(0, |document| document.all_profiles().len());
                StoreState::Loaded {
                    profiles: u32::try_from(profiles).unwrap_or(u32::MAX),
                }
            }
            Store::Unreadable(reason) => StoreState::Unreadable {
                reason: reason.clone(),
            },
            Store::Unavailable(reason) => StoreState::Unavailable {
                reason: reason.clone(),
            },
        }
    }

    /// Runs `f` on the loaded store, or reports why there is none.
    fn with_store<R>(
        &self,
        f: impl FnOnce(&mut ProfileStore) -> Result<R, Fault>,
    ) -> Result<R, Fault> {
        match &self.store {
            Store::Loaded(store) => f(&mut store.lock().unwrap_or_else(PoisonError::into_inner)),
            Store::Unreadable(reason) => Err(Fault::new(
                FaultCode::Unavailable,
                format!("the profile file cannot be read: {reason}"),
            )),
            Store::Unavailable(reason) => Err(Fault::new(
                FaultCode::Unavailable,
                format!("the data folder is not available: {reason}"),
            )),
        }
    }

    /// A copy of the profile, so that a running activation keeps its
    /// settings when the profiles change.
    fn find_profile(&self, id: ItemId) -> Result<Profile, Fault> {
        self.with_store(|store| {
            store
                .document()
                .and_then(|document| document.find_profile(id))
                .cloned()
                .ok_or_else(|| not_found(id))
        })
    }

    /// The profile file content with the statistics.
    fn profiles(&self) -> Result<Profiles, Fault> {
        let profiles = self.with_store(|store| {
            let document = store.document().ok_or_else(not_loaded)?;
            to_profiles(document)
        })?;
        Ok(self.with_statistics(profiles))
    }

    /// The answer with the current statistics.
    fn with_statistics(&self, mut profiles: Profiles) -> Profiles {
        if let Some(file) = &self.statistics {
            let file = file.lock().unwrap_or_else(PoisonError::into_inner);
            if !file.statistics.is_empty() {
                profiles.statistics = file.statistics.to_value();
            }
        }
        profiles
    }

    /// Changes the statistics and saves them if `change` says it changed
    /// something. A failure to save is logged; the numbers stay in memory.
    fn update_statistics(&self, change: impl FnOnce(&mut Statistics) -> bool) {
        let Some(file) = &self.statistics else {
            return;
        };
        let mut file = file.lock().unwrap_or_else(PoisonError::into_inner);
        if change(&mut file.statistics)
            && let Err(error) = file.statistics.save(&file.path)
        {
            self.logger.warning(
                STORE,
                format!("cannot save the statistics of the profiles: {error}"),
            );
        }
    }

    /// Changes the profiles and saves them. `change` returns the text of the
    /// log entry and the profiles it saved or added, or a fault that leaves
    /// everything unchanged.
    fn change_profiles(
        &self,
        caller: &Caller,
        change: impl FnOnce(&mut ProfileDocument) -> Result<Change, Fault>,
    ) -> Result<Profiles, Fault> {
        let result = self.with_store(|store| {
            let mut document = store.document().cloned().ok_or_else(not_loaded)?;
            let change = change(&mut document)?;
            document
                .validate()
                .map_err(|error| Fault::new(FaultCode::InvalidArguments, format!("{error}")))?;
            // Compares the result, so it covers every operation.
            self.administration.check_change(
                caller,
                store.document().ok_or_else(not_loaded)?,
                &document,
            )?;
            store.update(|stored| *stored = document).map_err(|error| {
                Fault::new(
                    FaultCode::Unavailable,
                    format!("the profiles cannot be saved: {error}"),
                )
            })?;
            let document = store.document().ok_or_else(not_loaded)?;
            let now = SystemTime::now();
            self.update_statistics(|statistics| {
                for id in &change.changed {
                    statistics.record_change(*id, now);
                }
                statistics.retain_profiles_of(document) || !change.changed.is_empty()
            });
            Ok((change.message, to_profiles(document)?))
        });
        match result {
            Ok((message, profiles)) => {
                self.logger.log(
                    LogEntry::new(Level::Info, STORE, message)
                        .field("caller", caller.account.as_str()),
                );
                Ok(self.with_statistics(profiles))
            }
            Err(fault) => {
                self.logger.log(
                    LogEntry::new(
                        Level::Warning,
                        STORE,
                        format!("Change of the profiles refused: {}", fault.message),
                    )
                    .field("caller", caller.account.as_str()),
                );
                Err(fault)
            }
        }
    }
}

impl<H> Shared<H>
where
    H: SettingHandler + Send + 'static,
{
    /// Activates a profile for the service itself while nobody is signed
    /// in. Only the steps of the service run: the settings of the user
    /// session have no session to apply to. `on_start` runs once the
    /// activation has its turn, before the first step.
    pub async fn activate_before_sign_in(
        &self,
        profile_id: ItemId,
        on_start: impl FnOnce() + Send,
    ) -> Result<ActivationReport, Fault> {
        let profile = self.find_profile(profile_id)?;
        self.run_activation(&profile, Origin::BeforeSignIn, &Peer::detached(), on_start)
            .await
    }

    /// Runs the steps of a profile, one activation at a time. Progress goes
    /// to the log and to `peer`, which also runs the steps of the user
    /// session.
    async fn run_activation(
        &self,
        profile: &Profile,
        origin: Origin<'_>,
        peer: &Peer,
        on_start: impl FnOnce() + Send,
    ) -> Result<ActivationReport, Fault> {
        let Ok(_running) = self.activation.try_lock() else {
            return Err(Fault::new(
                FaultCode::Busy,
                "another activation is running, try again when it has ended",
            ));
        };
        on_start();
        let id = ActivationId::random();
        let started = SystemTime::now();
        let mut steps = activation::plan(profile);
        let logger = &self.logger;
        let entry = |text: String| {
            LogEntry::new(Level::Info, ACTIVATION, text)
                .activation(id)
                .field("profile", profile.name.as_str())
                .field("profileId", profile.id.to_string())
        };
        match origin {
            Origin::Caller(caller) => logger.log(
                entry(format!("Activation of profile '{}' started", profile.name))
                    .field("caller", caller.account.as_str())
                    .field("steps", steps.len()),
            ),
            Origin::BeforeSignIn => {
                let planned = steps.len();
                steps.retain(|step| matches!(step.context, Context::Service));
                for (index, step) in steps.iter_mut().enumerate() {
                    step.index = index;
                }
                let left_out = planned - steps.len();
                logger.log(
                    entry(format!(
                        "Activation of profile '{}' started before sign-in",
                        profile.name
                    ))
                    .field("trigger", "before sign-in")
                    .field("steps", steps.len())
                    .field("userStepsLeftOut", left_out),
                );
                if left_out > 0 {
                    logger.log(
                        LogEntry::new(
                            Level::Info,
                            ACTIVATION,
                            format!(
                                "{left_out} settings of the user session are left out: nobody \
                                 is signed in"
                            ),
                        )
                        .activation(id),
                    );
                }
            }
        }
        peer.send_event(Event::ActivationPlanned {
            activation_id: id.to_string(),
            profile_id: profile.id.to_string(),
            profile_name: profile.name.clone(),
            steps: steps.iter().map(step_info).collect(),
        });

        let executor = Executor {
            system: &self.system,
            peer,
            logger,
            id,
        };
        let mut progress = Progress { peer, logger, id };
        // Canceled by the client or by the stop of the service.
        let (cancel_handle, mut cancel) = Cancellation::new();
        let forward_cancel = async {
            tokio::select! {
                () = turned_true(peer.cancellation()) => {}
                () = turned_true(self.stopping.subscribe()) => {}
            }
            cancel_handle.cancel();
            std::future::pending::<()>().await;
        };
        let report = tokio::select! {
            report = activation::run(&steps, &executor, &mut progress, &mut cancel) => report,
            () = forward_cancel => unreachable!("never completes"),
        };

        logger.log(
            LogEntry::new(
                level_of(report.status),
                ACTIVATION,
                format!("Activation of profile '{}' {}", profile.name, report.status),
            )
            .activation(id)
            .field("status", report.status.to_string()),
        );
        // Counted like the active profile: with success or warnings.
        if matches!(report.status, StepStatus::Succeeded | StepStatus::Warning) {
            self.update_statistics(|statistics| {
                statistics.record_activation(profile.id, started);
                true
            });
        }
        Ok(activation_report(id, profile, &report))
    }
}

fn settings_to_protocol(settings: &ComputerSettings) -> msg::ComputerSettings {
    msg::ComputerSettings {
        automation_before_sign_in: settings.automation_before_sign_in,
    }
}

fn not_found(id: ItemId) -> Fault {
    Fault::new(FaultCode::NotFound, format!("no profile with ID {id}"))
}

fn not_loaded() -> Fault {
    Fault::new(FaultCode::Unavailable, "the profiles are not loaded")
}

/// The document as the profile file has it, led by `schemaVersion`.
fn to_profiles(document: &ProfileDocument) -> Result<Profiles, Fault> {
    let text = Format::CURRENT
        .to_json(document)
        .map_err(|error| Fault::new(FaultCode::Internal, error.to_string()))?;
    let document = serde_json::from_str(&text)
        .map_err(|error| Fault::new(FaultCode::Internal, error.to_string()))?;
    Ok(Profiles {
        document,
        statistics: serde_json::Map::new(),
    })
}

/// The fault for a refused change of the tree.
fn tree_fault(error: &TreeError) -> Fault {
    let code = match error {
        TreeError::GroupNotFound(_) | TreeError::ItemNotFound(_) => FaultCode::NotFound,
        TreeError::IdInUse(_) | TreeError::IntoItself(_) | TreeError::BeforeMovedItem(_) => {
            FaultCode::InvalidArguments
        }
    };
    Fault::new(code, error.to_string())
}

/// Reads an ID of an argument.
fn parse_id(text: &str, what: &str) -> Result<ItemId, Fault> {
    text.parse::<ItemId>()
        .ok()
        .filter(|id| !id.is_nil())
        .ok_or_else(|| {
            Fault::new(
                FaultCode::InvalidArguments,
                format!("'{text}' is not a {what} ID"),
            )
        })
}

/// Reads an optional group ID of an argument.
fn parse_group(text: Option<&str>) -> Result<Option<ItemId>, Fault> {
    text.map(|text| parse_id(text, "group")).transpose()
}

/// Reads a profile sent as JSON with the strict rules of the profile file.
fn parse_profile(profile: serde_json::Map<String, serde_json::Value>) -> Result<Profile, Fault> {
    serde_json::from_value(serde_json::Value::Object(profile)).map_err(|error| {
        Fault::new(
            FaultCode::InvalidArguments,
            format!("the profile is invalid: {error}"),
        )
    })
}

/// Where items went, for the log: `group 'Hall 3'` or `the top level`.
fn place(document: &ProfileDocument, group: Option<ItemId>) -> String {
    match group.and_then(|id| document.find_group(id)) {
        Some(group) => format!("group '{}'", group.name),
        None => "the top level".to_owned(),
    }
}

/// Names for the log, each in quotes.
fn quoted<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    names
        .into_iter()
        .map(|name| format!("'{name}'"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Carries out the requests of one connection.
#[derive(Debug)]
pub struct ConnectionHandler<H = SystemSettings> {
    caller: Caller,
    shared: Arc<Shared<H>>,
}

impl<H> ConnectionHandler<H> {
    /// Handler for the identified caller.
    pub fn new(caller: Caller, shared: Arc<Shared<H>>) -> Self {
        Self { caller, shared }
    }
}

impl<H> Handler for ConnectionHandler<H>
where
    H: SettingHandler + Send + 'static,
{
    async fn handle(&self, request: Request, peer: Peer) -> Outcome {
        match request {
            Request::GetServiceInfo => Outcome::Ok(Response::GetServiceInfo(ServiceInfo {
                version: netmorph_core::VERSION.to_owned(),
                protocol_version: netmorph_protocol::PROTOCOL_VERSION,
                caller: self.caller.clone(),
                store: self.shared.store_state(),
            })),
            Request::ActivateProfile(args) => match self.activate(args, &peer).await {
                Ok(report) => Outcome::Ok(Response::ActivateProfile(report)),
                Err(fault) => Outcome::Error(fault),
            },
            Request::GetLog(query) => match self.read_log(query).await {
                Ok(page) => Outcome::Ok(Response::GetLog(page)),
                Err(fault) => Outcome::Error(fault),
            },
            Request::GetProfiles => outcome(self.shared.profiles(), Response::GetProfiles),
            Request::SaveProfile(args) => outcome(self.save_profile(args), Response::SaveProfile),
            Request::SaveGroup(args) => outcome(self.save_group(&args), Response::SaveGroup),
            Request::AddProfiles(args) => outcome(self.add_profiles(args), Response::AddProfiles),
            Request::MoveItems(args) => outcome(self.move_items(&args), Response::MoveItems),
            Request::DeleteItems(args) => outcome(self.delete_items(&args), Response::DeleteItems),
            Request::ImportItems(args) => outcome(self.import_items(args), Response::ImportItems),
            Request::GetComputerSettings => Outcome::Ok(Response::GetComputerSettings(
                settings_to_protocol(&self.shared.computer_settings()),
            )),
            Request::SaveComputerSettings(settings) => outcome(
                self.shared.save_computer_settings(&self.caller, settings),
                Response::SaveComputerSettings,
            ),
            Request::GetProfileEncryption => outcome(
                self.shared.profile_encryption(),
                Response::GetProfileEncryption,
            ),
            Request::SaveProfileEncryption(args) => outcome(
                self.shared.save_profile_encryption(&self.caller, args),
                Response::SaveProfileEncryption,
            ),
            Request::GetAdministration => outcome(
                self.shared.administration.view(&self.caller),
                Response::GetAdministration,
            ),
            Request::UnlockAdministration(args) => outcome(
                self.shared
                    .administration
                    .unlock(&self.shared.logger, &self.caller, args.password)
                    .await,
                Response::UnlockAdministration,
            ),
            Request::LockAdministration => outcome(
                self.shared
                    .administration
                    .lock(&self.shared.logger, &self.caller),
                Response::LockAdministration,
            ),
            Request::SetAdministratorPassword(args) => outcome(
                self.shared
                    .administration
                    .set_password(&self.shared.logger, &self.caller, args.password)
                    .await,
                Response::SetAdministratorPassword,
            ),
            Request::RemoveAdministratorPassword => outcome(
                self.shared
                    .administration
                    .remove_password(&self.shared.logger, &self.caller),
                Response::RemoveAdministratorPassword,
            ),
            Request::SaveAdministrationRules(args) => outcome(
                self.shared.administration.save_rules(
                    &self.shared.logger,
                    &self.caller,
                    args.rules,
                    self.shared.document().as_ref(),
                ),
                Response::SaveAdministrationRules,
            ),
        }
    }
}

impl<H> ConnectionHandler<H>
where
    H: SettingHandler + Send + 'static,
{
    async fn activate(
        &self,
        args: ActivateProfile,
        peer: &Peer,
    ) -> Result<ActivationReport, Fault> {
        self.shared
            .administration
            .check(&self.caller, Protection::Activate)
            .inspect_err(|fault| {
                self.shared.logger.log(
                    LogEntry::new(
                        Level::Warning,
                        ACTIVATION,
                        format!("Activation refused: {}", fault.message),
                    )
                    .field("caller", self.caller.account.as_str()),
                );
            })?;
        let profile_id: ItemId = args.profile_id.parse().map_err(|_| {
            Fault::new(
                FaultCode::InvalidArguments,
                format!("'{}' is not a profile ID", args.profile_id),
            )
        })?;
        let profile = self.shared.find_profile(profile_id)?;
        self.shared
            .run_activation(&profile, Origin::Caller(&self.caller), peer, || {})
            .await
    }

    fn save_profile(&self, args: SaveProfile) -> Result<Profiles, Fault> {
        let profile = parse_profile(args.profile)?;
        self.shared.change_profiles(&self.caller, |document| {
            let name = profile.name.clone();
            let id = profile.id;
            let added = document.put_profile(profile);
            let verb = if added { "added" } else { "saved" };
            Ok(Change {
                message: format!("Profile '{name}' ({id}) {verb}"),
                changed: vec![id],
            })
        })
    }

    fn save_group(&self, args: &SaveGroup) -> Result<Profiles, Fault> {
        let id = parse_id(&args.group_id, "group")?;
        let parent = parse_group(args.parent_id.as_deref())?;
        let name = args.name.trim();
        if name.is_empty() {
            return Err(Fault::new(
                FaultCode::InvalidArguments,
                "a group needs a name",
            ));
        }
        self.shared.change_profiles(&self.caller, |document| {
            if let Some(group) = document.find_group(id) {
                let old = group.name.clone();
                document
                    .rename_group(id, name)
                    .map_err(|error| tree_fault(&error))?;
                return Ok(Change::new(format!(
                    "Group '{old}' ({id}) renamed to '{name}'"
                )));
            }
            let mut group = ProfileGroup::new(name);
            group.id = id;
            document
                .add_group(parent, group)
                .map_err(|error| tree_fault(&error))?;
            Ok(Change::new(format!(
                "Group '{name}' ({id}) added to {}",
                place(document, parent)
            )))
        })
    }

    fn add_profiles(&self, args: AddProfiles) -> Result<Profiles, Fault> {
        let group = parse_group(args.group_id.as_deref())?;
        let profiles = args
            .profiles
            .into_iter()
            .map(parse_profile)
            .collect::<Result<Vec<_>, _>>()?;
        self.shared.change_profiles(&self.caller, |document| {
            let names = quoted(profiles.iter().map(|profile| profile.name.as_str()));
            let changed = profiles.iter().map(|profile| profile.id).collect();
            document
                .add_profiles(group, profiles)
                .map_err(|error| tree_fault(&error))?;
            Ok(Change {
                message: format!("Profiles {names} added to {}", place(document, group)),
                changed,
            })
        })
    }

    fn move_items(&self, args: &MoveItems) -> Result<Profiles, Fault> {
        let ids = args
            .item_ids
            .iter()
            .map(|id| parse_id(id, "group or profile"))
            .collect::<Result<Vec<_>, _>>()?;
        let group = parse_group(args.group_id.as_deref())?;
        let before = args
            .before_id
            .as_deref()
            .map(|id| parse_id(id, "group or profile"))
            .transpose()?;
        self.shared.change_profiles(&self.caller, |document| {
            document
                .move_items(&ids, group, before)
                .map_err(|error| tree_fault(&error))?;
            Ok(Change::new(format!(
                "{} items moved to {}",
                ids.len(),
                place(document, group)
            )))
        })
    }

    fn delete_items(&self, args: &DeleteItems) -> Result<Profiles, Fault> {
        let ids = args
            .item_ids
            .iter()
            .map(|id| parse_id(id, "group or profile"))
            .collect::<Result<Vec<_>, _>>()?;
        self.shared.change_profiles(&self.caller, |document| {
            let removed = document
                .remove_items(&ids)
                .map_err(|error| tree_fault(&error))?;
            let mut parts = Vec::new();
            for group in &removed.groups {
                parts.push(format!(
                    "group '{}' ({}) with {} profiles",
                    group.name,
                    group.id,
                    group.profile_count()
                ));
            }
            for profile in &removed.profiles {
                parts.push(format!("profile '{}' ({})", profile.name, profile.id));
            }
            Ok(Change::new(format!("Deleted {}", parts.join(", "))))
        })
    }

    fn import_items(&self, args: ImportItems) -> Result<Profiles, Fault> {
        let group = parse_group(args.group_id.as_deref())?;
        let decisions = args
            .decisions
            .iter()
            .map(|(id, decision)| {
                let decision = match decision {
                    ConflictDecision::Replace => Decision::Replace,
                    ConflictDecision::KeepBoth => Decision::KeepBoth,
                    ConflictDecision::Skip => Decision::Skip,
                };
                Ok((parse_id(id, "group or profile")?, decision))
            })
            .collect::<Result<std::collections::HashMap<_, _>, Fault>>()?;
        let invalid = |error: &dyn std::fmt::Display| {
            Fault::new(
                FaultCode::InvalidArguments,
                format!("the import is invalid: {error}"),
            )
        };
        let bytes = serde_json::to_vec(&args.content).map_err(|error| invalid(&error))?;
        let import = Format::CURRENT
            .from_json(&bytes)
            .map_err(|error| invalid(&error))?
            .document;
        self.shared.change_profiles(&self.caller, |document| {
            let merged =
                exchange::merge(document, group, import, &decisions).map_err(
                    |error| match &error {
                        MergeError::Tree(error) => tree_fault(error),
                        MergeError::Undecided(_) | MergeError::Invalid(_) => {
                            Fault::new(FaultCode::InvalidArguments, error.to_string())
                        }
                    },
                )?;
            Ok(Change {
                message: format!(
                    "Import into {}: {}",
                    place(document, group),
                    merged.describe()
                ),
                changed: merged.changed(),
            })
        })
    }

    async fn read_log(&self, query: LogQuery) -> Result<LogPage, Fault> {
        let Some(options) = self.shared.logger.options() else {
            return Err(Fault::new(
                FaultCode::Unavailable,
                "the log is not available because the data folder could not be prepared",
            ));
        };
        let since = match &query.since {
            None => None,
            Some(text) => Some(log::parse_time(text).ok_or_else(|| {
                Fault::new(
                    FaultCode::InvalidArguments,
                    format!("'{text}' is not a time like 2026-12-05T11:37:00.000Z"),
                )
            })?),
        };
        let query = log::LogQuery {
            min_level: query.min_level.map_or(Level::Debug, level_from_protocol),
            activation_id: query.activation_id,
            since,
            limit: query.limit.map_or(log::MAX_QUERY_ENTRIES, |limit| {
                usize::try_from(limit).unwrap_or(usize::MAX)
            }),
        };
        let entries =
            tokio::task::spawn_blocking(move || log::read(&options.dir, &options.prefix, &query))
                .await
                .map_err(|error| Fault::new(FaultCode::Internal, error.to_string()))?
                .map_err(|error| {
                    Fault::new(
                        FaultCode::Unavailable,
                        format!("the log cannot be read: {error}"),
                    )
                })?;
        Ok(LogPage {
            entries: entries.into_iter().map(entry_to_protocol).collect(),
        })
    }
}

fn outcome<T>(result: Result<T, Fault>, response: impl FnOnce(T) -> Response) -> Outcome {
    match result {
        Ok(value) => Outcome::Ok(response(value)),
        Err(fault) => Outcome::Error(fault),
    }
}

/// Completes once the value turns true; never if the sender goes away first.
async fn turned_true(mut receiver: tokio::sync::watch::Receiver<bool>) {
    if receiver.wait_for(|value| *value).await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// Runs service steps through the handler of the service and user steps in
/// the client.
struct Executor<'a, H> {
    system: &'a Arc<H>,
    peer: &'a Peer,
    logger: &'a Logger,
    id: ActivationId,
}

impl<H> StepExecutor for Executor<'_, H>
where
    H: SettingHandler + Send + 'static,
{
    async fn execute(&self, step: &Step) -> StepOutcome {
        match step.context {
            Context::Service => {
                // A task of its own turns a panic of the handler into a
                // failed step instead of ending the connection.
                let system = Arc::clone(self.system);
                let kind = Arc::clone(&step.kind);
                let adapter = step.adapter.clone();
                match tokio::spawn(async move { system.apply(&kind, adapter.as_ref()).await }).await
                {
                    Ok(outcome) => outcome,
                    Err(error) => {
                        self.logger.log(
                            LogEntry::new(
                                Level::Error,
                                ACTIVATION,
                                format!("Step {} ended unexpectedly: {error}", step.index + 1),
                            )
                            .activation(self.id),
                        );
                        StepOutcome::failed("internal error in the service, see the log")
                    }
                }
            }
            Context::User => run_user_step(self.peer, self.id, step).await,
        }
    }
}

async fn run_user_step(peer: &Peer, id: ActivationId, step: &Step) -> StepOutcome {
    let setting = match serde_json::to_value(&*step.kind) {
        Ok(serde_json::Value::Object(setting)) => setting,
        Ok(_) | Err(_) => return StepOutcome::failed("the setting cannot be sent to the client"),
    };
    // Only a setting that applies to the adapter of its subprofile gets it.
    let adapter = match step.adapter.as_ref().filter(|_| step.kind.uses_adapter()) {
        None => None,
        Some(adapter) => match serde_json::to_value(adapter) {
            Ok(serde_json::Value::Object(adapter)) => Some(adapter),
            Ok(_) | Err(_) => {
                return StepOutcome::failed("the adapter cannot be sent to the client");
            }
        },
    };
    let request = ServiceRequest::RunUserStep(UserStep {
        activation_id: id.to_string(),
        index: index(step.index),
        title: step.title.clone(),
        setting,
        adapter,
    });
    match peer.call(request).await {
        Ok(CallbackResponse::RunUserStep(result)) => StepOutcome {
            status: match result.status {
                msg::StepStatus::Succeeded => StepStatus::Succeeded,
                msg::StepStatus::Skipped => StepStatus::Skipped,
                msg::StepStatus::Warning => StepStatus::Warning,
                msg::StepStatus::Failed | msg::StepStatus::Canceled => StepStatus::Failed,
            },
            message: result.message,
        },
        Err(CallbackError::Closed) => StepOutcome::warning(
            "not run: no user process is connected to run settings of the user session",
        ),
        Err(CallbackError::Fault(fault)) => StepOutcome::failed(fault.message),
    }
}

/// Reports progress to the client and to the log.
struct Progress<'a> {
    peer: &'a Peer,
    logger: &'a Logger,
    id: ActivationId,
}

impl ActivationObserver for Progress<'_> {
    fn waiting(&mut self, next: &Step, duration: std::time::Duration) {
        let seconds = u32::try_from(duration.as_secs()).unwrap_or(u32::MAX);
        self.logger.log(
            LogEntry::new(
                Level::Debug,
                ACTIVATION,
                format!("Waiting {seconds} s before step {}", next.index + 1),
            )
            .activation(self.id),
        );
        self.peer.send_event(Event::Waiting {
            activation_id: self.id.to_string(),
            index: index(next.index),
            seconds,
        });
    }

    fn step_started(&mut self, step: &Step) {
        self.logger.log(
            LogEntry::new(
                Level::Debug,
                ACTIVATION,
                format!("Step {} started: {}", step.index + 1, step.title),
            )
            .activation(self.id)
            .field("context", step.context.to_string()),
        );
        self.peer.send_event(Event::StepStarted {
            activation_id: self.id.to_string(),
            index: index(step.index),
        });
    }

    fn step_completed(&mut self, step: &Step, result: &StepResult) {
        let mut entry = LogEntry::new(
            level_of(result.outcome.status),
            ACTIVATION,
            format!(
                "Step {} {}: {}",
                step.index + 1,
                result.outcome.status,
                step.title
            ),
        )
        .activation(self.id)
        .field("subprofile", step.subprofile.as_str())
        .field("status", result.outcome.status.to_string())
        .field("durationMs", duration_ms(result.duration));
        if let Some(message) = &result.outcome.message {
            entry = entry.field("reason", message.as_str());
        }
        self.logger.log(entry);
        self.peer.send_event(Event::StepCompleted {
            activation_id: self.id.to_string(),
            step: step_report(result),
        });
    }
}

fn index(index: usize) -> u32 {
    u32::try_from(index).unwrap_or(u32::MAX)
}

fn duration_ms(duration: std::time::Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

fn level_of(status: StepStatus) -> Level {
    match status {
        StepStatus::Succeeded | StepStatus::Skipped => Level::Info,
        StepStatus::Warning | StepStatus::Canceled => Level::Warning,
        StepStatus::Failed => Level::Error,
    }
}

fn status_to_protocol(status: StepStatus) -> msg::StepStatus {
    match status {
        StepStatus::Succeeded => msg::StepStatus::Succeeded,
        StepStatus::Skipped => msg::StepStatus::Skipped,
        StepStatus::Warning => msg::StepStatus::Warning,
        StepStatus::Failed => msg::StepStatus::Failed,
        StepStatus::Canceled => msg::StepStatus::Canceled,
    }
}

fn step_info(step: &Step) -> StepInfo {
    StepInfo {
        index: index(step.index),
        title: step.title.clone(),
        subprofile: step.subprofile.clone(),
        context: match step.context {
            Context::Service => StepContext::Service,
            Context::User => StepContext::User,
        },
        delay_seconds: step.delay_seconds,
    }
}

fn step_report(result: &StepResult) -> StepReport {
    StepReport {
        index: index(result.index),
        status: status_to_protocol(result.outcome.status),
        message: result.outcome.message.clone(),
        duration_ms: duration_ms(result.duration),
    }
}

fn activation_report(id: ActivationId, profile: &Profile, report: &Report) -> ActivationReport {
    ActivationReport {
        activation_id: id.to_string(),
        profile_id: profile.id.to_string(),
        profile_name: profile.name.clone(),
        status: status_to_protocol(report.status),
        steps: report.results.iter().map(step_report).collect(),
    }
}

fn level_from_protocol(level: LogLevel) -> Level {
    match level {
        LogLevel::Debug => Level::Debug,
        LogLevel::Info => Level::Info,
        LogLevel::Warning => Level::Warning,
        LogLevel::Error => Level::Error,
    }
}

fn entry_to_protocol(entry: LogEntry) -> msg::LogEntry {
    msg::LogEntry {
        time: entry.time,
        level: match entry.level {
            Level::Debug => LogLevel::Debug,
            Level::Info => LogLevel::Info,
            Level::Warning => LogLevel::Warning,
            Level::Error => LogLevel::Error,
        },
        category: entry.category,
        message: entry.message,
        activation_id: entry.activation_id,
        fields: entry.fields,
    }
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::time::Duration;

    use super::*;
    use netmorph_core::adapter::AdapterReference;
    use netmorph_core::cipher::{self, TestCipher};
    use netmorph_core::profile::Subprofile;
    use netmorph_core::setting::{Setting, SettingKind, TestSetting};
    use netmorph_protocol::connection::{self, Callbacks, Connection};
    use netmorph_protocol::message::UserStepResult;

    fn caller() -> Caller {
        Caller {
            account: r"HOST\user".to_owned(),
            sid: "S-1-5-21-1".to_owned(),
            elevated: false,
            session_id: 1,
            process_id: 7,
        }
    }

    fn block_on<F: Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future)
    }

    fn info(shared: Shared) -> ServiceInfo {
        let handler = ConnectionHandler::new(caller(), Arc::new(shared));
        let outcome = block_on(handler.handle(Request::GetServiceInfo, Peer::detached()));
        let Outcome::Ok(Response::GetServiceInfo(info)) = outcome else {
            panic!("unexpected {outcome:?}");
        };
        info
    }

    /// Service steps of the tests: value 1 is skipped, 2 fails, 3 panics,
    /// everything else succeeds.
    #[derive(Debug)]
    struct FakeSystem;

    impl SettingHandler for FakeSystem {
        async fn apply(
            &self,
            setting: &SettingKind,
            _adapter: Option<&AdapterReference>,
        ) -> StepOutcome {
            let value = match setting {
                SettingKind::Test(test) | SettingKind::TestUser(test) => test.value,
                _ => 0,
            };
            match value {
                1 => StepOutcome::skipped(),
                2 => StepOutcome::failed("adapter missing"),
                3 => panic!("handler bug"),
                _ => StepOutcome::succeeded(),
            }
        }
    }

    fn service_setting(value: u32) -> Setting {
        Setting::new(SettingKind::Test(TestSetting::new(value)))
    }

    fn user_setting(value: u32) -> Setting {
        Setting::new(SettingKind::TestUser(TestSetting::new(value)))
    }

    /// A data folder with one profile holding the given settings.
    fn folder_with(settings: Vec<Setting>) -> (tempfile::TempDir, ItemId) {
        let dir = tempfile::tempdir().unwrap();
        let mut profile = Profile::new("Machine 1");
        let mut lan = Subprofile::new("LAN");
        lan.settings = settings;
        profile.subprofiles.push(lan);
        let id = profile.id;
        let mut store = ProfileStore::new(StoreOptions::new(dir.path()));
        store.load().unwrap();
        store
            .update(|document| document.profiles.push(profile))
            .unwrap();
        (dir, id)
    }

    fn handler_for(dir: &tempfile::TempDir) -> ConnectionHandler<FakeSystem> {
        let shared = Shared::with_system(
            Ok(dir.path().to_owned()),
            Logger::new(false),
            FakeSystem,
            Arc::new(TestCipher(1)),
        );
        ConnectionHandler::new(caller(), Arc::new(shared))
    }

    fn activate(handler: &ConnectionHandler<FakeSystem>, profile_id: &str) -> Outcome {
        block_on(handler.handle(
            Request::ActivateProfile(ActivateProfile {
                profile_id: profile_id.to_owned(),
            }),
            Peer::detached(),
        ))
    }

    fn report_of(outcome: Outcome) -> ActivationReport {
        let Outcome::Ok(Response::ActivateProfile(report)) = outcome else {
            panic!("unexpected {outcome:?}");
        };
        report
    }

    fn fault_of(outcome: Outcome) -> FaultCode {
        let Outcome::Error(fault) = outcome else {
            panic!("unexpected {outcome:?}");
        };
        fault.code
    }

    fn statuses(report: &ActivationReport) -> Vec<msg::StepStatus> {
        report.steps.iter().map(|step| step.status).collect()
    }

    fn read_log(handler: &ConnectionHandler<FakeSystem>, query: LogQuery) -> Outcome {
        handler.shared.logger().close();
        block_on(handler.handle(Request::GetLog(query), Peer::detached()))
    }

    fn request(handler: &ConnectionHandler<FakeSystem>, request: Request) -> Outcome {
        block_on(handler.handle(request, Peer::detached()))
    }

    /// The document of a profile answer, read like the client reads it.
    fn document_of(outcome: Outcome) -> ProfileDocument {
        let profiles = match outcome {
            Outcome::Ok(
                Response::GetProfiles(profiles)
                | Response::SaveProfile(profiles)
                | Response::SaveGroup(profiles)
                | Response::AddProfiles(profiles)
                | Response::MoveItems(profiles)
                | Response::DeleteItems(profiles)
                | Response::ImportItems(profiles),
            ) => profiles,
            other => panic!("unexpected {other:?}"),
        };
        let bytes = serde_json::to_vec(&profiles.document).unwrap();
        Format::CURRENT.from_json(&bytes).unwrap().document
    }

    /// The statistics of a profile answer, read like the client reads them.
    fn statistics_of(outcome: Outcome) -> Statistics {
        let Outcome::Ok(Response::GetProfiles(profiles)) = outcome else {
            panic!("unexpected {outcome:?}");
        };
        Statistics::from_value(&serde_json::Value::Object(profiles.statistics))
    }

    fn delete(ids: &[ItemId]) -> Request {
        Request::DeleteItems(DeleteItems {
            item_ids: ids.iter().map(ToString::to_string).collect(),
        })
    }

    fn to_map(profile: &Profile) -> serde_json::Map<String, serde_json::Value> {
        let serde_json::Value::Object(profile) = serde_json::to_value(profile).unwrap() else {
            panic!("a profile is an object");
        };
        profile
    }

    fn save(handler: &ConnectionHandler<FakeSystem>, profile: &Profile) -> Outcome {
        let serde_json::Value::Object(profile) = serde_json::to_value(profile).unwrap() else {
            panic!("a profile is an object");
        };
        request(handler, Request::SaveProfile(SaveProfile { profile }))
    }

    #[test]
    fn profiles_are_read_saved_and_deleted() {
        let (dir, id) = folder_with(vec![service_setting(1)]);
        let handler = handler_for(&dir);
        let document = document_of(request(&handler, Request::GetProfiles));
        assert_eq!(document.profiles.len(), 1);

        let mut changed = document.profiles[0].clone();
        changed.name = "Machine 2".to_owned();
        let document = document_of(save(&handler, &changed));
        assert_eq!(document.profiles, vec![changed.clone()]);

        let added = Profile::new("Office");
        let document = document_of(save(&handler, &added));
        assert_eq!(document.profiles.len(), 2);
        assert_eq!(document.profiles[1], added);

        let delete = delete(&[id]);
        let document = document_of(request(&handler, delete.clone()));
        assert_eq!(document.profiles, vec![added]);
        assert_eq!(fault_of(request(&handler, delete)), FaultCode::NotFound);

        // Saved to the file, not only in memory.
        let mut store = ProfileStore::new(StoreOptions::new(dir.path()));
        assert_eq!(store.load().unwrap(), &document);
    }

    #[test]
    fn profile_in_a_group_is_replaced_and_deleted_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let mut group = ProfileGroup::new("Customer");
        let profile = Profile::new("Hall 3");
        group.profiles.push(profile.clone());
        let mut store = ProfileStore::new(StoreOptions::new(dir.path()));
        store.load().unwrap();
        store
            .update(|document| document.groups.push(group))
            .unwrap();
        let handler = handler_for(&dir);

        let mut renamed = profile.clone();
        renamed.name = "Hall 4".to_owned();
        let document = document_of(save(&handler, &renamed));
        assert!(document.profiles.is_empty());
        assert_eq!(document.groups[0].profiles, vec![renamed]);

        let document = document_of(request(&handler, delete(&[profile.id])));
        assert!(document.groups[0].profiles.is_empty());
    }

    #[test]
    fn groups_are_added_renamed_filled_moved_and_deleted() {
        let (dir, machine) = folder_with(Vec::new());
        let handler = handler_for(&dir);
        let customer = ItemId::random();
        let save_group = |id: ItemId, name: &str, parent: Option<ItemId>| {
            Request::SaveGroup(SaveGroup {
                group_id: id.to_string(),
                name: name.to_owned(),
                parent_id: parent.map(|id| id.to_string()),
            })
        };
        let document = document_of(request(&handler, save_group(customer, "Customer", None)));
        assert_eq!(document.groups[0].name, "Customer");
        let hall = ItemId::random();
        document_of(request(&handler, save_group(hall, "Hall", Some(customer))));
        let document = document_of(request(
            &handler,
            save_group(customer, " Customer A ", None),
        ));
        assert_eq!(document.groups[0].name, "Customer A");
        assert_eq!(document.groups[0].groups[0].id, hall);

        let added = [Profile::new("Line 1"), Profile::new("Line 2")];
        let document = document_of(request(
            &handler,
            Request::AddProfiles(AddProfiles {
                profiles: added.iter().map(to_map).collect(),
                group_id: Some(hall.to_string()),
            }),
        ));
        assert_eq!(document.groups[0].groups[0].profiles, added);

        let document = document_of(request(
            &handler,
            Request::MoveItems(MoveItems {
                item_ids: vec![machine.to_string()],
                group_id: Some(hall.to_string()),
                before_id: Some(added[1].id.to_string()),
            }),
        ));
        let names: Vec<&str> = document.groups[0].groups[0]
            .profiles
            .iter()
            .map(|profile| profile.name.as_str())
            .collect();
        assert_eq!(names, ["Line 1", "Machine 1", "Line 2"]);
        assert!(document.profiles.is_empty());

        let document = document_of(request(&handler, delete(&[customer])));
        assert_eq!(document, ProfileDocument::default());
    }

    fn import(
        content: &ProfileDocument,
        group: Option<ItemId>,
        decisions: &[(ItemId, ConflictDecision)],
    ) -> Request {
        let text = Format::CURRENT.to_json(content).unwrap();
        Request::ImportItems(ImportItems {
            content: serde_json::from_str(&text).unwrap(),
            group_id: group.map(|id| id.to_string()),
            decisions: decisions
                .iter()
                .map(|(id, decision)| (id.to_string(), *decision))
                .collect(),
        })
    }

    #[test]
    fn imports_add_replace_and_count_as_changes() {
        let (dir, machine) = folder_with(Vec::new());
        let handler = handler_for(&dir);
        let mut line = ProfileGroup::new("Line 1");
        line.profiles.push(Profile::new("Robot"));
        let mut again = Profile::new("machine 1");
        again.note = Some("imported".to_owned());
        let content = ProfileDocument {
            groups: vec![line],
            profiles: vec![again.clone(), Profile::new("Office")],
        };

        // The conflict needs a decision; nothing changes without.
        assert_eq!(
            fault_of(request(&handler, import(&content, None, &[]))),
            FaultCode::InvalidArguments
        );
        let document = document_of(request(&handler, Request::GetProfiles));
        assert!(document.groups.is_empty());
        assert_eq!(document.profiles.len(), 1);

        let document = document_of(request(
            &handler,
            import(&content, None, &[(again.id, ConflictDecision::Replace)]),
        ));
        assert_eq!(document.groups[0].profiles[0].name, "Robot");
        let names: Vec<&str> = document.profiles.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["machine 1", "Office"]);
        assert_eq!(document.profiles[0].id, machine);
        assert_eq!(document.profiles[0].note.as_deref(), Some("imported"));
        let statistics = statistics_of(request(&handler, Request::GetProfiles));
        for id in [
            machine,
            content.profiles[1].id,
            content.groups[0].profiles[0].id,
        ] {
            assert!(
                statistics
                    .get(id)
                    .is_some_and(|use_| use_.last_changed.is_some())
            );
        }

        // The same IDs again are in use; an unknown group is not found.
        assert_eq!(
            fault_of(request(
                &handler,
                import(
                    &content,
                    None,
                    &[
                        (content.groups[0].id, ConflictDecision::KeepBoth),
                        (again.id, ConflictDecision::KeepBoth),
                        (content.profiles[1].id, ConflictDecision::KeepBoth),
                    ]
                )
            )),
            FaultCode::InvalidArguments
        );
        assert_eq!(
            fault_of(request(
                &handler,
                import(&ProfileDocument::default(), Some(ItemId::random()), &[])
            )),
            FaultCode::NotFound
        );
        let mut content = serde_json::Map::new();
        content.insert("profiles".to_owned(), serde_json::json!([]));
        assert_eq!(
            fault_of(request(
                &handler,
                Request::ImportItems(ImportItems {
                    content,
                    group_id: None,
                    decisions: std::collections::BTreeMap::new(),
                })
            )),
            FaultCode::InvalidArguments
        );
    }

    #[test]
    fn invalid_tree_changes_are_refused() {
        let (dir, machine) = folder_with(Vec::new());
        let handler = handler_for(&dir);
        let group = ItemId::random();
        let unknown = ItemId::random();
        let save_group = |id: String, name: &str, parent: Option<String>| {
            Request::SaveGroup(SaveGroup {
                group_id: id,
                name: name.to_owned(),
                parent_id: parent,
            })
        };
        let cases = [
            (
                save_group(group.to_string(), " ", None),
                FaultCode::InvalidArguments,
            ),
            (
                save_group("x".to_owned(), "A", None),
                FaultCode::InvalidArguments,
            ),
            (
                save_group(ItemId::NIL.to_string(), "A", None),
                FaultCode::InvalidArguments,
            ),
            (
                save_group(machine.to_string(), "A", None),
                FaultCode::InvalidArguments,
            ),
            (
                save_group(group.to_string(), "A", Some(unknown.to_string())),
                FaultCode::NotFound,
            ),
            (
                Request::AddProfiles(AddProfiles {
                    profiles: vec![to_map(&Profile {
                        id: machine,
                        ..Profile::new("Copy")
                    })],
                    group_id: None,
                }),
                FaultCode::InvalidArguments,
            ),
            (
                Request::MoveItems(MoveItems {
                    item_ids: vec![unknown.to_string()],
                    group_id: None,
                    before_id: None,
                }),
                FaultCode::NotFound,
            ),
            (delete(&[unknown]), FaultCode::NotFound),
        ];
        for (request_, code) in cases {
            assert_eq!(
                fault_of(request(&handler, request_.clone())),
                code,
                "{request_:?}"
            );
        }
        assert_eq!(
            document_of(request(&handler, Request::GetProfiles)).profiles[0].id,
            machine
        );
    }

    #[test]
    fn activations_and_changes_are_counted() {
        let (dir, id) = folder_with(vec![service_setting(4)]);
        let handler = handler_for(&dir);
        assert!(statistics_of(request(&handler, Request::GetProfiles)).is_empty());
        report_of(activate(&handler, &id.to_string()));
        report_of(activate(&handler, &id.to_string()));
        let statistics = statistics_of(request(&handler, Request::GetProfiles));
        let numbers = statistics.get(id).unwrap();
        assert_eq!(numbers.activations, 2);
        assert!(numbers.last_activated.is_some());
        assert!(numbers.last_changed.is_none());

        let document = document_of(request(&handler, Request::GetProfiles));
        document_of(save(&handler, &document.profiles[0]));
        let statistics = statistics_of(request(&handler, Request::GetProfiles));
        assert!(statistics.get(id).unwrap().last_changed.is_some());

        // Kept in the file, also for the next start of the service.
        let statistics = statistics_of(request(&handler_for(&dir), Request::GetProfiles));
        assert_eq!(statistics.get(id).unwrap().activations, 2);

        document_of(request(&handler, delete(&[id])));
        assert!(statistics_of(request(&handler, Request::GetProfiles)).is_empty());
    }

    #[test]
    fn failed_activations_are_not_counted() {
        let (dir, id) = folder_with(vec![service_setting(2)]);
        let handler = handler_for(&dir);
        report_of(activate(&handler, &id.to_string()));
        assert!(statistics_of(request(&handler, Request::GetProfiles)).is_empty());
    }

    #[test]
    fn invalid_profiles_are_refused_and_nothing_changes() {
        let (dir, id) = folder_with(vec![service_setting(1)]);
        let handler = handler_for(&dir);
        let before =
            std::fs::read(ProfileStore::new(StoreOptions::new(dir.path())).file_path()).unwrap();

        let mut unknown = serde_json::Map::new();
        unknown.insert("id".to_owned(), ItemId::random().to_string().into());
        unknown.insert("name".to_owned(), "X".into());
        unknown.insert("color".to_owned(), "red".into());
        let outcome = request(
            &handler,
            Request::SaveProfile(SaveProfile { profile: unknown }),
        );
        assert_eq!(fault_of(outcome), FaultCode::InvalidArguments);

        // A second profile with the ID of a subprofile.
        let mut duplicate = Profile::new("Copy");
        let mut lan = Subprofile::new("LAN");
        lan.id = id;
        duplicate.subprofiles.push(lan);
        assert_eq!(
            fault_of(save(&handler, &duplicate)),
            FaultCode::InvalidArguments
        );

        let delete = Request::DeleteItems(DeleteItems {
            item_ids: vec!["x".to_owned()],
        });
        assert_eq!(
            fault_of(request(&handler, delete)),
            FaultCode::InvalidArguments
        );
        let after =
            std::fs::read(ProfileStore::new(StoreOptions::new(dir.path())).file_path()).unwrap();
        assert_eq!(before, after);
    }

    #[test]
    fn profiles_need_a_readable_store() {
        let dir = tempfile::tempdir().unwrap();
        let file = ProfileStore::new(StoreOptions::new(dir.path())).file_path();
        std::fs::write(&file, "not json").unwrap();
        let handler = handler_for(&dir);
        assert_eq!(
            fault_of(request(&handler, Request::GetProfiles)),
            FaultCode::Unavailable
        );
        assert_eq!(
            fault_of(save(&handler, &Profile::new("A"))),
            FaultCode::Unavailable
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "not json");
    }

    fn settings_of(outcome: Outcome) -> msg::ComputerSettings {
        match outcome {
            Outcome::Ok(
                Response::GetComputerSettings(settings) | Response::SaveComputerSettings(settings),
            ) => settings,
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn computer_settings_are_off_until_saved_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        let handler = handler_for(&dir);
        let off = msg::ComputerSettings::default();
        let on = msg::ComputerSettings {
            automation_before_sign_in: true,
        };
        assert_eq!(
            settings_of(request(&handler, Request::GetComputerSettings)),
            off
        );
        assert_eq!(
            settings_of(request(&handler, Request::SaveComputerSettings(on))),
            on
        );
        assert!(handler.shared.computer_settings().automation_before_sign_in);
        // Saving the same again writes no second entry.
        request(&handler, Request::SaveComputerSettings(on));
        let outcome = read_log(&handler, LogQuery::default());
        let Outcome::Ok(Response::GetLog(page)) = outcome else {
            panic!("unexpected {outcome:?}");
        };
        let entries: Vec<_> = page
            .entries
            .iter()
            .filter(|entry| entry.category == SETTINGS)
            .collect();
        assert_eq!(entries.len(), 1);
        assert_eq!(
            entries[0].message,
            "Automatic activation before sign-in switched on"
        );
        assert_eq!(entries[0].fields["caller"], r"HOST\user");

        // The next start of the service reads the file.
        let handler = handler_for(&dir);
        assert_eq!(
            settings_of(request(&handler, Request::GetComputerSettings)),
            on
        );
        assert_eq!(
            settings_of(request(&handler, Request::SaveComputerSettings(off))),
            off
        );
        assert_eq!(
            settings_of(request(&handler_for(&dir), Request::GetComputerSettings)),
            off
        );
    }

    #[test]
    fn computer_settings_need_the_data_folder() {
        let shared = Shared::with_system(
            Err(io::Error::other("no folder")),
            Logger::new(false),
            FakeSystem,
            Arc::new(TestCipher(1)),
        );
        let handler = ConnectionHandler::new(caller(), Arc::new(shared));
        assert_eq!(
            settings_of(request(&handler, Request::GetComputerSettings)),
            msg::ComputerSettings::default()
        );
        let on = msg::ComputerSettings {
            automation_before_sign_in: true,
        };
        assert_eq!(
            fault_of(request(&handler, Request::SaveComputerSettings(on))),
            FaultCode::Unavailable
        );
        assert_eq!(
            fault_of(request(&handler, Request::GetProfileEncryption)),
            FaultCode::Unavailable
        );
        assert!(!handler.shared.computer_settings().automation_before_sign_in);
    }

    fn encryption_of(outcome: Outcome) -> bool {
        match outcome {
            Outcome::Ok(
                Response::GetProfileEncryption(encryption)
                | Response::SaveProfileEncryption(encryption),
            ) => encryption.enabled,
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn profiles_are_encrypted_on_request_and_stay_so() {
        let (dir, _) = folder_with(vec![service_setting(0)]);
        let file = ProfileStore::new(StoreOptions::new(dir.path())).file_path();
        let encrypt = |enabled| Request::SaveProfileEncryption(ProfileEncryption { enabled });
        let handler = handler_for(&dir);
        let before = document_of(request(&handler, Request::GetProfiles));
        assert!(!encryption_of(request(
            &handler,
            Request::GetProfileEncryption
        )));
        assert!(encryption_of(request(&handler, encrypt(true))));
        // The same again writes no second entry.
        assert!(encryption_of(request(&handler, encrypt(true))));
        assert!(cipher::is_encrypted(&std::fs::read(&file).unwrap()));
        let Outcome::Ok(Response::GetLog(page)) = read_log(&handler, LogQuery::default()) else {
            panic!("no log");
        };
        let entries: Vec<_> = page
            .entries
            .iter()
            .filter(|entry| entry.message == "Profile file and backups encrypted")
            .collect();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].fields["caller"], r"HOST\user");

        // The next start of the service reads the encrypted file.
        let handler = handler_for(&dir);
        assert_eq!(document_of(request(&handler, Request::GetProfiles)), before);
        assert!(encryption_of(request(
            &handler,
            Request::GetProfileEncryption
        )));
        save(&handler, &Profile::new("Office"));
        assert!(cipher::is_encrypted(&std::fs::read(&file).unwrap()));
        assert!(!encryption_of(request(&handler, encrypt(false))));
        assert!(!cipher::is_encrypted(&std::fs::read(&file).unwrap()));
    }

    /// Sets a password with these rules and locks the administration mode.
    fn protect(handler: &ConnectionHandler<FakeSystem>, rules: serde_json::Value) {
        let serde_json::Value::Object(rules) = rules else {
            panic!("rules are an object");
        };
        for request_ in [
            Request::SetAdministratorPassword(password("correct horse")),
            Request::SaveAdministrationRules(msg::AdministrationRules { rules }),
            Request::LockAdministration,
        ] {
            administration_of(request(handler, request_));
        }
    }

    fn password(text: &str) -> msg::AdministratorPassword {
        msg::AdministratorPassword {
            password: msg::Password::new(text),
        }
    }

    fn administration_of(outcome: Outcome) -> msg::Administration {
        match outcome {
            Outcome::Ok(
                Response::GetAdministration(administration)
                | Response::UnlockAdministration(administration)
                | Response::LockAdministration(administration)
                | Response::SetAdministratorPassword(administration)
                | Response::RemoveAdministratorPassword(administration)
                | Response::SaveAdministrationRules(administration),
            ) => administration,
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn protected_operations_need_the_administrator_password() {
        let (dir, id) = folder_with(vec![service_setting(0)]);
        let handler = handler_for(&dir);
        let before = document_of(request(&handler, Request::GetProfiles));
        protect(
            &handler,
            serde_json::json!({"protected": ["activate", "editProfiles", "settings"]}),
        );
        let settings = Request::SaveComputerSettings(msg::ComputerSettings {
            automation_before_sign_in: true,
        });
        let group = Request::SaveGroup(SaveGroup {
            group_id: ItemId::random().to_string(),
            name: "Hall".to_owned(),
            parent_id: None,
        });
        let content = ProfileDocument {
            groups: Vec::new(),
            profiles: vec![Profile::new("Office")],
        };
        let mut renamed = before.profiles[0].clone();
        renamed.name = "Machine 2".to_owned();
        let changes = [
            Request::SaveProfile(SaveProfile {
                profile: to_map(&renamed),
            }),
            group,
            Request::AddProfiles(AddProfiles {
                profiles: vec![to_map(&Profile::new("Line"))],
                group_id: None,
            }),
            import(&content, None, &[]),
            delete(&[id]),
            settings,
            Request::SaveProfileEncryption(ProfileEncryption { enabled: true }),
        ];
        assert_eq!(
            fault_of(activate(&handler, &id.to_string())),
            FaultCode::Protected
        );
        for change in &changes {
            assert_eq!(
                fault_of(request(&handler, change.clone())),
                FaultCode::Protected,
                "{change:?}"
            );
        }
        // Nothing changed; reading stays possible.
        assert_eq!(document_of(request(&handler, Request::GetProfiles)), before);
        assert!(!handler.shared.computer_settings().automation_before_sign_in);
        // The service itself still activates before sign-in.
        block_on(handler.shared.activate_before_sign_in(id, || {})).unwrap();

        assert_eq!(
            fault_of(request(
                &handler,
                Request::UnlockAdministration(password("wrong horse"))
            )),
            FaultCode::Protected
        );
        let administration = administration_of(request(
            &handler,
            Request::UnlockAdministration(password("correct horse")),
        ));
        assert_eq!(administration.state, msg::AdministrationState::Unlocked);
        report_of(activate(&handler, &id.to_string()));
        for change in changes {
            let outcome = request(&handler, change.clone());
            assert!(matches!(outcome, Outcome::Ok(_)), "{change:?}: {outcome:?}");
        }
    }

    #[test]
    fn locked_profiles_are_activated_but_not_changed() {
        let (dir, id) = folder_with(vec![service_setting(0)]);
        let handler = handler_for(&dir);
        protect(
            &handler,
            serde_json::json!({"lockedProfiles": [id.to_string(), ItemId::random().to_string()]}),
        );
        // A lock of a profile that does not exist is not kept.
        let administration = administration_of(request(&handler, Request::GetAdministration));
        assert_eq!(administration.state, msg::AdministrationState::Locked);
        assert_eq!(
            serde_json::Value::Object(administration.rules),
            serde_json::json!({"lockedProfiles": [id.to_string()]})
        );
        report_of(activate(&handler, &id.to_string()));
        assert_eq!(
            fault_of(request(&handler, delete(&[id]))),
            FaultCode::Protected
        );
        let mut changed = document_of(request(&handler, Request::GetProfiles)).profiles[0].clone();
        changed.note = Some("note".to_owned());
        assert_eq!(fault_of(save(&handler, &changed)), FaultCode::Protected);
        // Replacing it with an import is a change, too.
        let replacement = Profile::new("Machine 1");
        let content = ProfileDocument {
            groups: Vec::new(),
            profiles: vec![replacement.clone()],
        };
        assert_eq!(
            fault_of(request(
                &handler,
                import(
                    &content,
                    None,
                    &[(replacement.id, ConflictDecision::Replace)]
                )
            )),
            FaultCode::Protected
        );
        // Other profiles are free.
        document_of(save(&handler, &Profile::new("Office")));
    }

    #[test]
    fn restricted_categories_are_not_changed() {
        let (dir, _) = folder_with(vec![service_setting(0), user_setting(0)]);
        let handler = handler_for(&dir);
        protect(
            &handler,
            serde_json::json!({"restrictedCategories": ["programs"]}),
        );
        let profile = document_of(request(&handler, Request::GetProfiles)).profiles[0].clone();
        let mut network = profile.clone();
        network.subprofiles[0].settings[0] = service_setting(5);
        document_of(save(&handler, &network));
        let mut program = profile;
        program.subprofiles[0].settings[1] = user_setting(5);
        assert_eq!(fault_of(save(&handler, &program)), FaultCode::Protected);
    }

    #[test]
    fn before_sign_in_only_the_steps_of_the_service_run() {
        let (dir, id) = folder_with(vec![
            user_setting(0),
            service_setting(0),
            user_setting(0),
            service_setting(1),
        ]);
        let handler = handler_for(&dir);
        let mut started = false;
        let report = block_on(
            handler
                .shared
                .activate_before_sign_in(id, || started = true),
        )
        .unwrap();
        assert!(started);
        assert_eq!(report.status, msg::StepStatus::Succeeded);
        assert_eq!(
            statuses(&report),
            [msg::StepStatus::Succeeded, msg::StepStatus::Skipped]
        );
        assert_eq!(
            report
                .steps
                .iter()
                .map(|step| step.index)
                .collect::<Vec<_>>(),
            [0, 1]
        );
        let outcome = read_log(&handler, LogQuery::default());
        let Outcome::Ok(Response::GetLog(page)) = outcome else {
            panic!("unexpected {outcome:?}");
        };
        let messages: Vec<_> = page
            .entries
            .iter()
            .filter(|entry| entry.level == LogLevel::Info)
            .map(|entry| entry.message.as_str())
            .collect();
        assert_eq!(
            messages[..2],
            [
                "Activation of profile 'Machine 1' started before sign-in",
                "2 settings of the user session are left out: nobody is signed in",
            ]
        );
        assert_eq!(page.entries[0].fields["trigger"], "before sign-in");
        assert_eq!(page.entries[0].fields["steps"], 2);
        // It counts like every activation.
        let statistics = statistics_of(request(&handler_for(&dir), Request::GetProfiles));
        assert_eq!(statistics.get(id).unwrap().activations, 1);

        let missing = block_on(
            handler
                .shared
                .activate_before_sign_in(ItemId::random(), || {}),
        );
        assert_eq!(missing.unwrap_err().code, FaultCode::NotFound);
    }

    #[test]
    fn empty_folder_gives_an_empty_store() {
        let dir = tempfile::tempdir().unwrap();
        let info = info(Shared::open(Ok(dir.path().to_owned()), Logger::new(false)));
        assert_eq!(info.store, StoreState::Loaded { profiles: 0 });
        assert_eq!(info.caller, caller());
        assert_eq!(info.version, netmorph_core::VERSION);
        assert_eq!(info.protocol_version, netmorph_protocol::PROTOCOL_VERSION);
    }

    #[test]
    fn profiles_are_counted() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = ProfileStore::new(StoreOptions::new(dir.path()));
        store.load().unwrap();
        store
            .update(|document| {
                document.profiles.push(Profile::new("A"));
                document.profiles.push(Profile::new("B"));
            })
            .unwrap();
        let info = info(Shared::open(Ok(dir.path().to_owned()), Logger::new(false)));
        assert_eq!(info.store, StoreState::Loaded { profiles: 2 });
    }

    #[test]
    fn unreadable_file_is_reported_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        let file = ProfileStore::new(StoreOptions::new(dir.path())).file_path();
        std::fs::write(&file, "not json").unwrap();
        let info = info(Shared::open(Ok(dir.path().to_owned()), Logger::new(false)));
        assert!(matches!(info.store, StoreState::Unreadable { .. }));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "not json");
    }

    #[test]
    fn missing_data_folder_is_unavailable() {
        let info = info(Shared::open(
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "cannot secure",
            )),
            Logger::new(false),
        ));
        assert_eq!(
            info.store,
            StoreState::Unavailable {
                reason: "cannot secure".to_owned()
            }
        );
    }

    #[test]
    fn activation_runs_service_steps_and_reports_every_step() {
        let (dir, id) = folder_with(vec![
            service_setting(1),
            service_setting(2),
            service_setting(3),
            service_setting(4),
        ]);
        let handler = handler_for(&dir);
        let report = report_of(activate(&handler, &id.to_string()));
        assert_eq!(
            statuses(&report),
            [
                msg::StepStatus::Skipped,
                msg::StepStatus::Failed,
                msg::StepStatus::Failed,
                msg::StepStatus::Succeeded,
            ]
        );
        assert_eq!(report.status, msg::StepStatus::Failed);
        assert_eq!(report.profile_name, "Machine 1");
        assert_eq!(report.steps[1].message.as_deref(), Some("adapter missing"));
        assert_eq!(
            report.steps[2].message.as_deref(),
            Some("internal error in the service, see the log")
        );
    }

    #[test]
    fn user_steps_without_client_end_with_a_warning() {
        let (dir, id) = folder_with(vec![user_setting(5)]);
        let report = report_of(activate(&handler_for(&dir), &id.to_string()));
        assert_eq!(statuses(&report), [msg::StepStatus::Warning]);
    }

    #[test]
    fn activation_checks_its_arguments() {
        let (dir, _) = folder_with(Vec::new());
        let handler = handler_for(&dir);
        assert_eq!(
            fault_of(activate(&handler, "no-uuid")),
            FaultCode::InvalidArguments
        );
        assert_eq!(
            fault_of(activate(&handler, &ItemId::random().to_string())),
            FaultCode::NotFound
        );
        let unavailable = ConnectionHandler::new(
            caller(),
            Arc::new(Shared::with_system(
                Err(io::Error::other("no folder")),
                Logger::new(false),
                FakeSystem,
                Arc::new(TestCipher(1)),
            )),
        );
        assert_eq!(
            fault_of(activate(&unavailable, &ItemId::random().to_string())),
            FaultCode::Unavailable
        );
    }

    #[test]
    fn only_one_activation_runs_at_a_time() {
        let (dir, id) = folder_with(Vec::new());
        let handler = handler_for(&dir);
        let _running = handler.shared.activation.try_lock().unwrap();
        assert_eq!(
            fault_of(activate(&handler, &id.to_string())),
            FaultCode::Busy
        );
    }

    #[test]
    fn activation_is_logged_and_readable_by_its_id() {
        let (dir, id) = folder_with(vec![service_setting(2), service_setting(4)]);
        let handler = handler_for(&dir);
        let report = report_of(activate(&handler, &id.to_string()));
        let Outcome::Ok(Response::GetLog(page)) = read_log(
            &handler,
            LogQuery {
                activation_id: Some(report.activation_id.clone()),
                min_level: Some(LogLevel::Info),
                ..LogQuery::default()
            },
        ) else {
            panic!("no log");
        };
        let messages: Vec<&str> = page.entries.iter().map(|e| e.message.as_str()).collect();
        assert_eq!(
            messages,
            [
                "Activation of profile 'Machine 1' started",
                "Step 1 failed: test 2",
                "Step 2 succeeded: test 4",
                "Activation of profile 'Machine 1' failed",
            ]
        );
        assert_eq!(page.entries[1].level, LogLevel::Error);
        assert_eq!(page.entries[1].fields["reason"], "adapter missing");
        assert_eq!(page.entries[0].fields["caller"], r"HOST\user");
    }

    #[test]
    fn log_query_is_checked_and_needs_the_data_folder() {
        let (dir, _) = folder_with(Vec::new());
        let handler = handler_for(&dir);
        assert_eq!(
            fault_of(read_log(
                &handler,
                LogQuery {
                    since: Some("yesterday".to_owned()),
                    ..LogQuery::default()
                }
            )),
            FaultCode::InvalidArguments
        );
        let unavailable = ConnectionHandler::new(
            caller(),
            Arc::new(Shared::with_system(
                Err(io::Error::other("no folder")),
                Logger::new(false),
                FakeSystem,
                Arc::new(TestCipher(1)),
            )),
        );
        assert_eq!(
            fault_of(read_log(&unavailable, LogQuery::default())),
            FaultCode::Unavailable
        );
    }

    #[tokio::test(start_paused = true)]
    async fn stop_of_the_service_cancels_the_activation() {
        let mut delayed = service_setting(4);
        delayed.delay_seconds = 600;
        let (dir, id) = folder_with(vec![service_setting(4), delayed]);
        let handler = Arc::new(handler_for(&dir));
        let activation = tokio::spawn({
            let handler = Arc::clone(&handler);
            async move {
                handler
                    .handle(
                        Request::ActivateProfile(ActivateProfile {
                            profile_id: id.to_string(),
                        }),
                        Peer::detached(),
                    )
                    .await
            }
        });
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert!(
            handler
                .shared
                .stop_activation(Duration::from_secs(10))
                .await
        );
        let report = report_of(activation.await.unwrap());
        assert_eq!(
            statuses(&report),
            [msg::StepStatus::Succeeded, msg::StepStatus::Canceled]
        );
    }

    /// Client that runs user steps and cancels after the first step started.
    #[derive(Default)]
    struct Client {
        events: Vec<String>,
        user_steps: Vec<String>,
        cancel: Option<tokio::sync::oneshot::Sender<()>>,
    }

    impl Callbacks for Client {
        fn event(&mut self, event: Event) {
            let text = match event {
                Event::ActivationPlanned { steps, .. } => format!("planned {}", steps.len()),
                Event::Waiting { index, seconds, .. } => {
                    format!("waiting {seconds} before {index}")
                }
                Event::StepStarted { index, .. } => {
                    if let Some(cancel) = self.cancel.take() {
                        let _ = cancel.send(());
                    }
                    format!("started {index}")
                }
                Event::StepCompleted { step, .. } => {
                    format!("completed {} {}", step.index, step.status)
                }
            };
            self.events.push(text);
        }

        async fn run_user_step(&mut self, step: UserStep) -> UserStepResult {
            let adapter = step
                .adapter
                .map(|adapter| format!(" at {}", serde_json::Value::Object(adapter)))
                .unwrap_or_default();
            self.user_steps.push(format!(
                "{} {}{adapter}",
                step.title,
                serde_json::Value::Object(step.setting)
            ));
            UserStepResult {
                status: msg::StepStatus::Warning,
                message: Some("drive busy".to_owned()),
            }
        }
    }

    async fn serve_one(
        handler: ConnectionHandler<FakeSystem>,
    ) -> Connection<tokio::io::DuplexStream> {
        let (client, mut service) = tokio::io::duplex(4096);
        tokio::spawn(async move {
            connection::accept(&mut service, |_| Ok::<_, String>(caller()))
                .await
                .unwrap();
            connection::serve(&mut service, &handler).await.unwrap();
        });
        Connection::open(client).await.unwrap()
    }

    #[tokio::test(start_paused = true)]
    async fn client_runs_user_steps_and_sees_progress() {
        let mut delayed = service_setting(4);
        delayed.delay_seconds = 3;
        let (dir, id) = folder_with(vec![delayed, user_setting(6)]);
        let mut connection = serve_one(handler_for(&dir)).await;
        let mut client = Client::default();
        let report = connection
            .activate_profile(&id.to_string(), &mut client, std::future::pending())
            .await
            .unwrap();
        assert_eq!(
            statuses(&report),
            [msg::StepStatus::Warning, msg::StepStatus::Succeeded]
        );
        assert_eq!(
            client.user_steps,
            [r#"test-user 6 {"kind":"test-user","value":6}"#]
        );
        assert_eq!(
            client.events,
            [
                "planned 2",
                "started 0",
                "completed 0 warning",
                "waiting 3 before 1",
                "started 1",
                "completed 1 succeeded",
            ]
        );
        assert_eq!(report.steps[0].message.as_deref(), Some("drive busy"));
    }

    #[tokio::test(start_paused = true)]
    async fn user_steps_of_an_adapter_get_the_adapter_of_their_subprofile() {
        use netmorph_core::adapter::ConnectionKind;
        use netmorph_core::wifi_connection::WifiConnectionSetting;

        let dir = tempfile::tempdir().unwrap();
        let mut profile = Profile::new("Plant");
        let mut wlan = Subprofile::new("WLAN");
        wlan.adapter = Some(AdapterReference::FirstConnected(vec![ConnectionKind::Wlan]));
        wlan.settings = vec![
            Setting::new(SettingKind::WifiConnection(WifiConnectionSetting::connect(
                "Plant",
            ))),
            user_setting(6),
        ];
        profile.subprofiles.push(wlan);
        let id = profile.id;
        let mut store = ProfileStore::new(StoreOptions::new(dir.path()));
        store.load().unwrap();
        store
            .update(|document| document.profiles.push(profile))
            .unwrap();

        let mut connection = serve_one(handler_for(&dir)).await;
        let mut client = Client::default();
        connection
            .activate_profile(&id.to_string(), &mut client, std::future::pending())
            .await
            .unwrap();
        assert_eq!(
            client.user_steps,
            [
                r#"Connect Wi-Fi with Plant {"kind":"wifi-connection","profile":"Plant"} at {"firstConnected":["wlan"]}"#,
                r#"test-user 6 {"kind":"test-user","value":6}"#,
            ]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn client_cancels_during_the_wait() {
        let mut delayed = service_setting(4);
        delayed.delay_seconds = 60;
        let (dir, id) = folder_with(vec![service_setting(4), delayed]);
        let mut connection = serve_one(handler_for(&dir)).await;
        let (cancel, canceled) = tokio::sync::oneshot::channel();
        let mut client = Client {
            cancel: Some(cancel),
            ..Client::default()
        };
        let report = connection
            .activate_profile(&id.to_string(), &mut client, async {
                let _ = canceled.await;
            })
            .await
            .unwrap();
        assert_eq!(
            statuses(&report),
            [msg::StepStatus::Succeeded, msg::StepStatus::Canceled]
        );
        assert_eq!(report.status, msg::StepStatus::Canceled);
        assert!(report.steps[1].duration_ms < Duration::from_secs(1).as_millis() as u64);
    }
}
