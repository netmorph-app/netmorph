// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Talks to the service on a thread of its own: checks and starts it, reads
//! and changes the profiles, activates and reads the log.
//!
//! The thread runs a small tokio runtime for the pipe and blocks during the
//! UAC prompt, so the GPUI thread never waits for the service. Every job
//! opens its own connection; jobs run one after the other.

use std::io;
use std::time::Duration;

use async_channel::{Receiver, Sender};
use netmorph_core::profile::{ItemId, Profile};
use netmorph_core::statistics::Statistics;
use netmorph_platform::client::{
    ActivationCallbacks, ServiceConnection, UserSettings, import_args, read_document,
};
use netmorph_protocol::ServiceUnavailable;
use netmorph_protocol::message::{
    ActivationReport, AddProfiles, ComputerSettings, Event, LogEntry, MoveItems, Profiles,
    SaveGroup,
};
use netmorph_ui::{ProfileData, ServiceStatus, TreeChange, activation_log_query, log_query};
use serde_json::{Map, Value};

/// How long a request other than an activation waits for the answer.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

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
}

/// Starts the thread and its first check. Jobs go in through the sender,
/// the replies come out of the receiver.
pub fn spawn() -> (Sender<Job>, Receiver<Reply>) {
    let (jobs, job_queue) = async_channel::unbounded();
    let (reply_sender, replies) = async_channel::unbounded();
    let spawned = std::thread::Builder::new()
        .name("netmorph-service-client".to_owned())
        .spawn({
            let reply_sender = reply_sender.clone();
            move || run(&job_queue, &reply_sender)
        });
    if let Err(error) = spawned {
        let _ = reply_sender.try_send(Reply::Status(ServiceStatus::Unavailable(
            ServiceUnavailable::Failed(error.to_string()),
        )));
    }
    let _ = jobs.try_send(Job::Check);
    (jobs, replies)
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
                .and_then(|profiles| read_data(&profiles)),
        ),
        Job::Save(profile) => Reply::Saved(save(&profile).await),
        Job::Change(change) => Reply::Changed(change_tree(change).await),
        Job::Activate { id, cancel } => Reply::Activated(activate(id, cancel, replies).await),
        Job::LoadLog => Reply::Log(
            request(|mut connection| async move { connection.log(log_query()).await }).await,
        ),
        Job::LoadActivationLog(activation_id) => {
            let query = activation_log_query(&activation_id);
            let result = request(|mut connection| async move { connection.log(query).await }).await;
            Reply::ActivationLog(activation_id, result)
        }
        Job::LoadBeforeSignIn => Reply::BeforeSignIn(
            request(|mut connection| async move { connection.computer_settings().await })
                .await
                .map(|settings| settings.automation_before_sign_in),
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
                .map(|settings| settings.automation_before_sign_in),
            )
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
async fn request<T, E, F>(call: impl FnOnce(ServiceConnection) -> F) -> Result<T, String>
where
    F: Future<Output = Result<T, E>>,
    E: std::fmt::Display,
{
    let connection = netmorph_platform::client::connect()
        .await
        .map_err(|unavailable| unavailable.to_string())?;
    match tokio::time::timeout(REQUEST_TIMEOUT, call(connection)).await {
        Err(_) => Err(ServiceUnavailable::NotResponding.to_string()),
        Ok(result) => result.map_err(|error| error.to_string()),
    }
}

/// The profiles and statistics of an answer: the profiles with the strict
/// rules of the profile file, the statistics leniently.
fn read_data(profiles: &Profiles) -> Result<ProfileData, String> {
    Ok(ProfileData {
        document: read_document(&profiles.document)?,
        statistics: Statistics::from_value(&Value::Object(profiles.statistics.clone())),
    })
}

fn to_map(profile: &Profile) -> Result<Map<String, Value>, String> {
    match serde_json::to_value(profile).map_err(|e| e.to_string())? {
        Value::Object(profile) => Ok(profile),
        _ => Err("a profile is no JSON object".to_owned()),
    }
}

async fn save(profile: &Profile) -> Result<ProfileData, String> {
    let profile = to_map(profile)?;
    let profiles =
        request(|mut connection| async move { connection.save_profile(profile).await }).await?;
    read_data(&profiles)
}

async fn change_tree(change: TreeChange) -> Result<ProfileData, String> {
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
                profiles: profiles.iter().map(to_map).collect::<Result<_, _>>()?,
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
    read_data(&profiles)
}

/// Activates without time limit: the steps can wait and take long. User
/// steps run in this process. A message on `cancel` sends the cancel to the
/// service, which ends the current step and still sends its report.
async fn activate(
    id: ItemId,
    cancel: Receiver<()>,
    replies: &Sender<Reply>,
) -> Result<ActivationReport, String> {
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
}

fn describe(error: &io::Error) -> String {
    if error.raw_os_error() == Some(ERROR_CANCELLED) {
        "the administrator prompt was declined.".to_owned()
    } else {
        error.to_string()
    }
}
