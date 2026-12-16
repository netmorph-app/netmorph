// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Talks to the service on a thread of its own: checks and starts it, reads
//! and changes the profiles, activates and reads the log.
//!
//! The thread runs a small tokio runtime for the pipe and blocks during the
//! UAC prompt, so the GPUI thread never waits for the service. Every job
//! opens its own connection; jobs run one after the other. The administration
//! mode has a second thread: the service answers a wrong password late, and
//! an activation can take long. The updates have a third one, because the
//! service answers only when it has looked for a version or loaded it.

use std::io;
use std::time::Duration;

use async_channel::{Receiver, Sender};
use netmorph_core::central::items_below;
use netmorph_core::profile::{ItemId, Profile};
use netmorph_core::statistics::Statistics;
use netmorph_i18n::tr;
use netmorph_platform::client::{
    ActivationCallbacks, ServiceConnection, UserSettings, import_args, read_document, read_rules,
};
use netmorph_protocol::ServiceUnavailable;
use netmorph_protocol::connection::CallError;
use netmorph_protocol::message::{
    ActivationReport, AddProfiles, Administration, ComputerSettings, Event, InstallUpdate,
    LogEntry, MoveItems, ProfileEncryption, Profiles, SaveGroup, UpdateSettings, Updates,
};
use netmorph_ui::{
    AdministrationInfo, AdministrationRequest, Effect, ProfileData, ServiceStatus, TreeChange,
    activation_log_query, log_query,
};
use serde_json::{Map, Value};

/// How long a request other than an activation waits for the answer.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

/// The same for the administration mode: the service checks passwords one
/// after the other and answers a wrong one after a pause.
const ADMINISTRATION_TIMEOUT: Duration = Duration::from_secs(30);

/// The same for a check for a new version, which waits for the server.
const UPDATE_CHECK_TIMEOUT: Duration = Duration::from_secs(3 * 60);

/// The same for the installation of a version, which is loaded first.
const UPDATE_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// `ERROR_CANCELLED`: the user declined the UAC prompt.
const ERROR_CANCELLED: i32 = 1223;

/// Work for the service thread.
#[derive(Debug, Clone)]
pub enum Job {
    /// Check whether the service answers.
    Check,
    /// Start the service after a UAC prompt, then check.
    Start,
    /// Read the profiles.
    LoadProfiles,
    /// Save a profile.
    Save(Profile),
    /// Change the tree of groups and profiles.
    Change(TreeChange),
    /// Activate a saved profile. A message on `cancel` cancels it after
    /// the current step.
    Activate {
        /// ID of the profile.
        id: ItemId,
        /// Receives the cancel of the user.
        cancel: Receiver<()>,
    },
    /// Read the log.
    LoadLog,
    /// Read the log of one activation.
    LoadActivationLog(String),
    /// Read whether the service activates profiles before sign-in.
    LoadBeforeSignIn,
    /// Set whether the service activates profiles before sign-in.
    SaveBeforeSignIn(bool),
    /// Read whether the profile file is encrypted.
    LoadEncryption,
    /// Encrypt the profile file or decrypt it.
    SaveEncryption(bool),
    /// Read the state of the administration mode.
    LoadAdministration,
    /// Change the administration mode.
    Administration(AdministrationRequest),
    /// Read what the service knows about new versions.
    LoadUpdates,
    /// Look for a new version.
    CheckForUpdates,
    /// Set whether the service looks for a new version once a day.
    SaveUpdateCheck(bool),
    /// Install a version.
    InstallUpdate(String),
}

/// Answer of the service thread.
#[derive(Debug)]
pub enum Reply {
    /// Result of a check or start.
    Status(ServiceStatus),
    /// Result of [`Job::LoadProfiles`].
    Profiles(Result<ProfileData, String>),
    /// Result of [`Job::Save`].
    Saved(Result<ProfileData, String>),
    /// Result of [`Job::Change`].
    Changed(Result<ProfileData, String>),
    /// Progress of [`Job::Activate`].
    Event(Event),
    /// End of [`Job::Activate`].
    Activated(Result<ActivationReport, String>),
    /// Result of [`Job::LoadLog`].
    Log(Result<Vec<LogEntry>, String>),
    /// Result of [`Job::LoadActivationLog`] with the ID of the activation.
    ActivationLog(String, Result<Vec<LogEntry>, String>),
    /// Result of [`Job::LoadBeforeSignIn`].
    BeforeSignIn(Result<bool, String>),
    /// Result of [`Job::SaveBeforeSignIn`]: the setting as saved.
    BeforeSignInSaved(Result<bool, String>),
    /// Result of [`Job::LoadEncryption`].
    Encryption(Result<bool, String>),
    /// Result of [`Job::SaveEncryption`]: the state afterwards.
    EncryptionSaved(Result<bool, String>),
    /// Result of [`Job::LoadAdministration`].
    Administration(Result<AdministrationInfo, String>),
    /// Result of [`Job::Administration`].
    AdministrationChanged(Result<AdministrationInfo, String>),
    /// Result of [`Job::LoadUpdates`].
    Updates(Result<Updates, String>),
    /// Result of [`Job::CheckForUpdates`].
    UpdatesChecked(Result<Updates, String>),
    /// Result of [`Job::SaveUpdateCheck`].
    UpdateCheckSaved(Result<Updates, String>),
    /// Result of [`Job::InstallUpdate`]: Setup runs.
    UpdateStarted(Result<Updates, String>),
    /// The service carries out the effect only after the administrator
    /// password, with its message.
    Protected(Effect, String),
}

/// Queues of the threads.
#[derive(Debug, Clone)]
pub struct Jobs {
    service: Sender<Job>,
    administration: Sender<Job>,
    updates: Sender<Job>,
}

impl Jobs {
    /// Hands the job to its thread.
    pub fn send(&self, job: Job) {
        let queue = match job {
            Job::LoadAdministration | Job::Administration(_) => &self.administration,
            Job::LoadUpdates
            | Job::CheckForUpdates
            | Job::SaveUpdateCheck(_)
            | Job::InstallUpdate(_) => &self.updates,
            _ => &self.service,
        };
        let _ = queue.try_send(job);
    }
}

/// Why a request failed.
enum Failure {
    /// It needs the administrator password.
    Protected(String),
    Other(String),
}

impl From<String> for Failure {
    fn from(text: String) -> Self {
        Self::Other(text)
    }
}

impl From<CallError> for Failure {
    fn from(error: CallError) -> Self {
        let text = error.to_string();
        if error.is_protected() {
            Self::Protected(text)
        } else {
            Self::Other(text)
        }
    }
}

impl Failure {
    fn into_text(self) -> String {
        match self {
            Self::Protected(text) | Self::Other(text) => text,
        }
    }
}

/// The reply for the result of `effect`: a refusal for the lack of the
/// password goes back with the effect.
fn reply<T>(
    effect: Effect,
    result: Result<T, Failure>,
    done: impl FnOnce(Result<T, String>) -> Reply,
) -> Reply {
    match result {
        Err(Failure::Protected(text)) => Reply::Protected(effect, text),
        result => done(result.map_err(Failure::into_text)),
    }
}

/// Starts the threads and the first check. The replies of all come out of
/// the receiver.
pub fn spawn() -> (Jobs, Receiver<Reply>) {
    let (reply_sender, replies) = async_channel::unbounded();
    let jobs = Jobs {
        service: spawn_thread("netmorph-service-client", &reply_sender),
        administration: spawn_thread("netmorph-administration", &reply_sender),
        updates: spawn_thread("netmorph-updates", &reply_sender),
    };
    jobs.send(Job::Check);
    (jobs, replies)
}

fn spawn_thread(name: &str, replies: &Sender<Reply>) -> Sender<Job> {
    let (jobs, job_queue) = async_channel::unbounded();
    let spawned = std::thread::Builder::new().name(name.to_owned()).spawn({
        let replies = replies.clone();
        move || run(&job_queue, &replies)
    });
    if let Err(error) = spawned {
        let _ = replies.try_send(Reply::Status(ServiceStatus::Unavailable(
            ServiceUnavailable::Failed(error.to_string()),
        )));
    }
    jobs
}

fn run(jobs: &Receiver<Job>, replies: &Sender<Reply>) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            let _ = replies.send_blocking(Reply::Status(ServiceStatus::Unavailable(
                ServiceUnavailable::Failed(error.to_string()),
            )));
            return;
        }
    };
    while let Ok(job) = jobs.recv_blocking() {
        let reply = runtime.block_on(execute(job, replies));
        if replies.send_blocking(reply).is_err() {
            return;
        }
    }
}

async fn execute(job: Job, replies: &Sender<Reply>) -> Reply {
    match job {
        Job::Start => match netmorph_platform::client::start_service_elevated() {
            Ok(()) => Reply::Status(check().await),
            Err(error) => Reply::Status(ServiceStatus::StartFailed(describe(&error))),
        },
        Job::Check => Reply::Status(check().await),
        Job::LoadProfiles => Reply::Profiles(
            request(|mut connection| async move { connection.profiles().await })
                .await
                .map_err(Failure::into_text)
                .and_then(|profiles| read_data(&profiles)),
        ),
        Job::Save(profile) => {
            let result = save(&profile).await;
            reply(Effect::SaveProfile(profile), result, Reply::Saved)
        }
        Job::Change(change) => {
            let result = change_tree(change.clone()).await;
            reply(Effect::ChangeTree(change), result, Reply::Changed)
        }
        Job::Activate { id, cancel } => {
            let result = activate(id, cancel, replies).await;
            reply(Effect::Activate(id), result, Reply::Activated)
        }
        Job::LoadLog => Reply::Log(
            request(|mut connection| async move { connection.log(log_query()).await })
                .await
                .map_err(Failure::into_text),
        ),
        Job::LoadActivationLog(activation_id) => {
            let query = activation_log_query(&activation_id);
            let result = request(|mut connection| async move { connection.log(query).await })
                .await
                .map_err(Failure::into_text);
            Reply::ActivationLog(activation_id, result)
        }
        Job::LoadBeforeSignIn => Reply::BeforeSignIn(
            request(|mut connection| async move { connection.computer_settings().await })
                .await
                .map(|settings| settings.automation_before_sign_in)
                .map_err(Failure::into_text),
        ),
        Job::SaveBeforeSignIn(on) => {
            let settings = ComputerSettings {
                automation_before_sign_in: on,
            };
            Reply::BeforeSignInSaved(
                request(|mut connection| async move {
                    connection.save_computer_settings(settings).await
                })
                .await
                .map(|settings| settings.automation_before_sign_in)
                .map_err(Failure::into_text),
            )
        }
        Job::LoadEncryption => Reply::Encryption(
            request(|mut connection| async move { connection.profile_encryption().await })
                .await
                .map(|encryption| encryption.enabled)
                .map_err(Failure::into_text),
        ),
        Job::SaveEncryption(enabled) => Reply::EncryptionSaved(
            request(|mut connection| async move {
                connection
                    .save_profile_encryption(ProfileEncryption { enabled })
                    .await
            })
            .await
            .map(|encryption| encryption.enabled)
            .map_err(Failure::into_text),
        ),
        Job::LoadAdministration => Reply::Administration(
            request(|mut connection| async move { connection.administration().await })
                .await
                .map_err(Failure::into_text)
                .and_then(|administration| read_administration(&administration)),
        ),
        Job::Administration(request) => {
            let result = change_administration(request.clone()).await;
            let answer = Reply::AdministrationChanged;
            match request {
                // A wrong password is no reason to ask for it again.
                AdministrationRequest::Unlock(_) => answer(result.map_err(Failure::into_text)),
                request => reply(Effect::Administration(request), result, answer),
            }
        }
        Job::LoadUpdates => Reply::Updates(
            request(|mut connection| async move { connection.updates().await })
                .await
                .map_err(Failure::into_text),
        ),
        Job::CheckForUpdates => Reply::UpdatesChecked(
            request_within(UPDATE_CHECK_TIMEOUT, |mut connection| async move {
                connection.check_for_updates().await
            })
            .await
            .map_err(Failure::into_text),
        ),
        Job::SaveUpdateCheck(automatic_check) => Reply::UpdateCheckSaved(
            request(|mut connection| async move {
                connection
                    .save_update_settings(UpdateSettings { automatic_check })
                    .await
            })
            .await
            .map_err(Failure::into_text),
        ),
        Job::InstallUpdate(version) => {
            let args = InstallUpdate {
                version: version.clone(),
                show_window: true,
            };
            let result = request_within(UPDATE_TIMEOUT, |mut connection| async move {
                connection.install_update(args).await
            })
            .await;
            reply(Effect::InstallUpdate(version), result, Reply::UpdateStarted)
        }
    }
}

async fn check() -> ServiceStatus {
    let mut connection = match netmorph_platform::client::connect().await {
        Ok(connection) => connection,
        Err(unavailable) => return ServiceStatus::Unavailable(unavailable),
    };
    match tokio::time::timeout(REQUEST_TIMEOUT, connection.service_info()).await {
        Err(_) => ServiceStatus::Unavailable(ServiceUnavailable::NotResponding),
        Ok(Err(error)) => ServiceStatus::Unavailable(ServiceUnavailable::Failed(error.to_string())),
        Ok(Ok(info)) => ServiceStatus::Available { store: info.store },
    }
}

/// Connects and runs one request with the usual time limit.
async fn request<T, F>(call: impl FnOnce(ServiceConnection) -> F) -> Result<T, Failure>
where
    F: Future<Output = Result<T, CallError>>,
{
    request_within(REQUEST_TIMEOUT, call).await
}

async fn request_within<T, F>(
    limit: Duration,
    call: impl FnOnce(ServiceConnection) -> F,
) -> Result<T, Failure>
where
    F: Future<Output = Result<T, CallError>>,
{
    let connection = netmorph_platform::client::connect()
        .await
        .map_err(|unavailable| unavailable.to_string())?;
    match tokio::time::timeout(limit, call(connection)).await {
        Err(_) => Err(ServiceUnavailable::NotResponding.to_string().into()),
        Ok(result) => result.map_err(Failure::from),
    }
}

fn read_administration(administration: &Administration) -> Result<AdministrationInfo, String> {
    Ok(AdministrationInfo {
        state: administration.state.clone(),
        rules: read_rules(administration)?,
    })
}

async fn change_administration(
    request: AdministrationRequest,
) -> Result<AdministrationInfo, Failure> {
    let rules = match &request {
        AdministrationRequest::SaveRules(rules) => to_map(serde_json::to_value(rules))?,
        _ => Map::new(),
    };
    let administration = request_within(ADMINISTRATION_TIMEOUT, |mut connection| async move {
        match request {
            AdministrationRequest::Unlock(password) => {
                connection.unlock_administration(password).await
            }
            AdministrationRequest::Lock => connection.lock_administration().await,
            AdministrationRequest::SetPassword(password) => {
                connection.set_administrator_password(password).await
            }
            AdministrationRequest::RemovePassword => {
                connection.remove_administrator_password().await
            }
            AdministrationRequest::SaveRules(_) => {
                connection.save_administration_rules(rules).await
            }
        }
    })
    .await?;
    Ok(read_administration(&administration)?)
}

/// The profiles and statistics of an answer: the profiles with the strict
/// rules of the profile file, the statistics leniently.
fn read_data(profiles: &Profiles) -> Result<ProfileData, String> {
    let document = read_document(&profiles.document)?;
    let central = profiles
        .central
        .iter()
        .map(|id| id.parse().map_err(|_| tr!("service.is-not-an-id", id)))
        .collect::<Result<_, _>>()?;
    Ok(ProfileData {
        central: items_below(&document, &central),
        document,
        statistics: Statistics::from_value(&Value::Object(profiles.statistics.clone())),
    })
}

fn to_map(content: serde_json::Result<Value>) -> Result<Map<String, Value>, String> {
    match content.map_err(|e| e.to_string())? {
        Value::Object(content) => Ok(content),
        _ => Err(tr!("service.the-content-is-no-json").to_owned()),
    }
}

async fn save(profile: &Profile) -> Result<ProfileData, Failure> {
    let profile = to_map(serde_json::to_value(profile))?;
    let profiles =
        request(|mut connection| async move { connection.save_profile(profile).await }).await?;
    Ok(read_data(&profiles)?)
}

async fn change_tree(change: TreeChange) -> Result<ProfileData, Failure> {
    let id = |id: Option<ItemId>| id.map(|id| id.to_string());
    let ids = |ids: &[ItemId]| ids.iter().map(ToString::to_string).collect::<Vec<_>>();
    let profiles = match change {
        TreeChange::SaveGroup {
            id: group,
            name,
            parent,
        } => {
            let args = SaveGroup {
                group_id: group.to_string(),
                name,
                parent_id: id(parent),
            };
            request(|mut connection| async move { connection.save_group(args).await }).await?
        }
        TreeChange::AddProfiles { profiles, group } => {
            let args = AddProfiles {
                profiles: profiles
                    .iter()
                    .map(|profile| to_map(serde_json::to_value(profile)))
                    .collect::<Result<_, _>>()?,
                group_id: id(group),
            };
            request(|mut connection| async move { connection.add_profiles(args).await }).await?
        }
        TreeChange::MoveItems {
            ids: items,
            group,
            before,
        } => {
            let args = MoveItems {
                item_ids: ids(&items),
                group_id: id(group),
                before_id: id(before),
            };
            request(|mut connection| async move { connection.move_items(args).await }).await?
        }
        TreeChange::DeleteItems(items) => {
            let items = ids(&items);
            request(|mut connection| async move { connection.delete_items(items).await }).await?
        }
        TreeChange::Import {
            content,
            group,
            decisions,
        } => {
            let args = import_args(&content, group, &decisions)?;
            request(|mut connection| async move { connection.import_items(args).await }).await?
        }
    };
    Ok(read_data(&profiles)?)
}

/// Activates without time limit: the steps can wait and take long. User
/// steps run in this process. A message on `cancel` sends the cancel to the
/// service, which ends the current step and still sends its report.
async fn activate(
    id: ItemId,
    cancel: Receiver<()>,
    replies: &Sender<Reply>,
) -> Result<ActivationReport, Failure> {
    let mut callbacks = ActivationCallbacks::new(UserSettings, |event| {
        let _ = replies.try_send(Reply::Event(event));
    });
    netmorph_platform::client::activate(id, &mut callbacks, async move {
        // A dropped sender is no cancel.
        if cancel.recv().await.is_err() {
            std::future::pending::<()>().await;
        }
    })
    .await
    .map_err(|error| {
        if error.is_protected() {
            Failure::Protected(error.to_string())
        } else {
            Failure::Other(error.to_string())
        }
    })
}

fn describe(error: &io::Error) -> String {
    if error.raw_os_error() == Some(ERROR_CANCELLED) {
        tr!("service.the-administrator-prompt-was-declined").to_owned()
    } else {
        error.to_string()
    }
}
