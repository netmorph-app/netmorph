// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Messages exchanged after the handshake.
//!
//! The client sends [`ClientMessage`]s, the service answers with
//! [`ServiceMessage`]s. Every request carries an ID chosen by its sender; the
//! response repeats it. Unknown message types, operations and properties are
//! errors, so the set of operations stays closed.
//!
//! While it carries out a request, the service can call back: it sends
//! [`Event`]s without answer (progress of an activation) and
//! [`ServiceRequest`]s that the client answers (user steps). The client can
//! cancel its running request.

use std::collections::BTreeMap;
use std::fmt;

use netmorph_i18n::tr;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// ID of a request, unique per connection and direction.
pub type RequestId = u64;

/// Message from a client to the service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum ClientMessage {
    /// A request the service answers with a [`ServiceMessage::Response`].
    Request {
        /// ID repeated in the response.
        id: RequestId,
        /// The operation.
        request: Request,
    },
    /// Answer to a [`ServiceMessage::Request`].
    Response {
        /// ID of the request of the service.
        id: RequestId,
        /// Result of the callback.
        outcome: CallbackOutcome,
    },
    /// Cancels the running request with this ID. The service still answers
    /// it; an activation then reports the steps it did not run as canceled.
    Cancel {
        /// ID of the request.
        id: RequestId,
    },
}

/// Message from the service to a client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum ServiceMessage {
    /// Answer to a [`ClientMessage::Request`].
    Response {
        /// ID of the request.
        id: RequestId,
        /// Result of the operation.
        outcome: Outcome,
    },
    /// A callback the client answers with a [`ClientMessage::Response`].
    Request {
        /// ID repeated in the answer, counted by the service.
        id: RequestId,
        /// The callback.
        request: ServiceRequest,
    },
    /// Progress of the running request, without answer.
    Event {
        /// What happened.
        event: Event,
    },
}

/// The operations of the service. This list is closed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "op",
    content = "args",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum Request {
    /// Version of the service, the caller as the service sees it and the
    /// state of the profile store.
    GetServiceInfo,
    /// Activates a profile. The service reports progress as events, sends
    /// user steps as requests and answers with an [`ActivationReport`].
    ActivateProfile(ActivateProfile),
    /// Entries of the log of the service.
    GetLog(LogQuery),
    /// All groups and profiles.
    GetProfiles,
    /// Saves a profile: replaces the profile with the same ID wherever it
    /// is, or adds it at the end of the profiles outside any group.
    SaveProfile(SaveProfile),
    /// Adds a group or renames one.
    SaveGroup(SaveGroup),
    /// Adds profiles with new IDs to a group or the top level.
    AddProfiles(AddProfiles),
    /// Moves groups and profiles into a group or to the top level.
    MoveItems(MoveItems),
    /// Deletes groups, with everything in them, and profiles.
    DeleteItems(DeleteItems),
    /// Adds imported groups and profiles to a group or the top level.
    ImportItems(ImportItems),
    /// The settings of the computer the service keeps for all users.
    GetComputerSettings,
    /// Changes the settings of the computer.
    SaveComputerSettings(ComputerSettings),
    /// Whether the profile file is encrypted.
    GetProfileEncryption,
    /// Encrypts the profile file and its backups or decrypts them.
    SaveProfileEncryption(ProfileEncryption),
    /// State and rules of the administration mode.
    GetAdministration,
    /// Unlocks the administration mode for the user and session of the
    /// caller with the administrator password.
    UnlockAdministration(AdministratorPassword),
    /// Locks the administration mode again for the user and session of the
    /// caller.
    LockAdministration,
    /// Sets the administrator password, which switches the administration
    /// mode on, or replaces it.
    SetAdministratorPassword(AdministratorPassword),
    /// Removes the administrator password and all rules, which switches the
    /// administration mode off.
    RemoveAdministratorPassword,
    /// Changes the rules of the administration mode.
    SaveAdministrationRules(AdministrationRules),
    /// The settings of the service for the deployment on other computers.
    /// Only for an elevated caller, because they hold the hash of the
    /// administrator password.
    GetDeploymentSettings,
    /// Takes over profiles and settings prepared for many computers. Only
    /// for an elevated caller; the administration mode does not hold it
    /// back.
    ApplyDeployment(Deployment),
    /// What the service knows about new versions, without looking for one.
    GetUpdates,
    /// Looks for a new version now. If that fails, the answer names the
    /// problem.
    CheckForUpdates,
    /// Changes whether the service looks for a new version once a day.
    SaveUpdateSettings(UpdateSettings),
    /// Loads the setup of a version found before and starts it. The answer
    /// comes once Setup runs, which then stops the service.
    InstallUpdate(InstallUpdate),
}

/// Result of an operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Outcome {
    /// The operation succeeded.
    Ok(Response),
    /// The operation failed.
    Error(Fault),
}

/// Result of a successful operation; the variant matches the [`Request`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "op",
    content = "result",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum Response {
    /// Result of [`Request::GetServiceInfo`].
    GetServiceInfo(ServiceInfo),
    /// Result of [`Request::ActivateProfile`].
    ActivateProfile(ActivationReport),
    /// Result of [`Request::GetLog`].
    GetLog(LogPage),
    /// Result of [`Request::GetProfiles`].
    GetProfiles(Profiles),
    /// Result of [`Request::SaveProfile`]: the profiles after the change.
    SaveProfile(Profiles),
    /// Result of [`Request::SaveGroup`]: the profiles after the change.
    SaveGroup(Profiles),
    /// Result of [`Request::AddProfiles`]: the profiles after the change.
    AddProfiles(Profiles),
    /// Result of [`Request::MoveItems`]: the profiles after the change.
    MoveItems(Profiles),
    /// Result of [`Request::DeleteItems`]: the profiles after the change.
    DeleteItems(Profiles),
    /// Result of [`Request::ImportItems`]: the profiles after the change.
    ImportItems(Profiles),
    /// Result of [`Request::GetComputerSettings`].
    GetComputerSettings(ComputerSettings),
    /// Result of [`Request::SaveComputerSettings`]: the settings as saved.
    SaveComputerSettings(ComputerSettings),
    /// Result of [`Request::GetProfileEncryption`].
    GetProfileEncryption(ProfileEncryption),
    /// Result of [`Request::SaveProfileEncryption`]: the state afterwards.
    SaveProfileEncryption(ProfileEncryption),
    /// Result of [`Request::GetAdministration`].
    GetAdministration(Administration),
    /// Result of [`Request::UnlockAdministration`].
    UnlockAdministration(Administration),
    /// Result of [`Request::LockAdministration`].
    LockAdministration(Administration),
    /// Result of [`Request::SetAdministratorPassword`].
    SetAdministratorPassword(Administration),
    /// Result of [`Request::RemoveAdministratorPassword`].
    RemoveAdministratorPassword(Administration),
    /// Result of [`Request::SaveAdministrationRules`]: the rules as saved.
    SaveAdministrationRules(Administration),
    /// Result of [`Request::GetDeploymentSettings`].
    GetDeploymentSettings(DeploymentSettings),
    /// Result of [`Request::ApplyDeployment`].
    ApplyDeployment(DeploymentResult),
    /// Result of [`Request::GetUpdates`].
    GetUpdates(Updates),
    /// Result of [`Request::CheckForUpdates`].
    CheckForUpdates(Updates),
    /// Result of [`Request::SaveUpdateSettings`]: the state afterwards.
    SaveUpdateSettings(Updates),
    /// Result of [`Request::InstallUpdate`]: Setup runs.
    InstallUpdate(Updates),
}

/// Why an operation failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Fault {
    /// Kind of the failure.
    pub code: FaultCode,
    /// Text for the user. It never contains internal details such as a
    /// backtrace; those go to the log of the service.
    pub message: String,
}

impl Fault {
    /// A fault with the given code and text.
    pub fn new(code: FaultCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

/// Kind of a [`Fault`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FaultCode {
    /// The arguments of the operation are invalid.
    InvalidArguments,
    /// The operation is not possible in the current state, for example
    /// because the profile file could not be read.
    Unavailable,
    /// The profile or another item named in the arguments does not exist.
    NotFound,
    /// Another activation is running, or the connection is busy with another
    /// request.
    Busy,
    /// The operation needs the administrator password: the administration
    /// mode is locked for the caller, or the password is wrong.
    Protected,
    /// The operation needs a caller who runs elevated as an administrator.
    ElevationRequired,
    /// The change concerns a group or profile that is provided centrally.
    ReadOnly,
    /// An unexpected error in the service.
    Internal,
}

/// Answer to [`Request::GetServiceInfo`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServiceInfo {
    /// Version of netmorph the service belongs to.
    pub version: String,
    /// Protocol version of the service.
    pub protocol_version: u32,
    /// The caller as the service identified it during the handshake.
    pub caller: Caller,
    /// State of the profile store.
    pub store: StoreState,
    /// The central profiles; missing if none are provided.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub central: Option<CentralState>,
}

/// The central profiles as the service knows them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CentralState {
    /// File named by the policy; missing until the policy has been read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Number of central profiles.
    pub profiles: u32,
    /// UTC time the file was read last since the start of the service.
    /// Missing while only the copy of an earlier reading is used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_read: Option<String>,
    /// Why the last reading failed. The profiles read before it stay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// A client as the service identified it from its connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Caller {
    /// Account name, `DOMAIN\user` under Windows.
    pub account: String,
    /// Security identifier of the account.
    pub sid: String,
    /// Whether the caller runs elevated as an administrator. An administrator
    /// without elevation counts as a user.
    pub elevated: bool,
    /// Logon session of the calling process.
    pub session_id: u32,
    /// Process ID of the caller at connection time.
    pub process_id: u32,
}

/// State of the profile store in the service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase", deny_unknown_fields)]
pub enum StoreState {
    /// The profile file was read or does not exist yet.
    Loaded {
        /// Number of profiles, those in groups and the central ones
        /// included.
        profiles: u32,
    },
    /// The profile file exists but cannot be read. The service does not
    /// overwrite it.
    Unreadable {
        /// What is wrong.
        reason: String,
    },
    /// The data folder could not be created or secured.
    Unavailable {
        /// What is wrong.
        reason: String,
    },
}

/// Arguments of [`Request::ActivateProfile`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActivateProfile {
    /// ID of the profile.
    pub profile_id: String,
}

/// All groups and profiles, the answer to the profile operations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Profiles {
    /// The content of the profile file, led by `schemaVersion`. The client
    /// reads it with the strict rules of the profile file.
    pub document: Map<String, Value>,
    /// IDs of the groups and profiles on the top level that are provided
    /// centrally. Nothing in them can be changed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub central: Vec<String>,
    /// How often and when the profiles were activated and when they were
    /// changed, as in the file `statistics.json`. The client reads it
    /// leniently; it is missing when there are no numbers.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub statistics: Map<String, Value>,
}

/// Arguments of [`Request::SaveProfile`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveProfile {
    /// The profile as in the profile file. The service reads it with the
    /// strict rules of the profile file and refuses an invalid one.
    pub profile: Map<String, Value>,
}

/// Arguments of [`Request::SaveGroup`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveGroup {
    /// ID of the group. A group with this ID is renamed, otherwise one is
    /// added.
    pub group_id: String,
    /// Name of the group.
    pub name: String,
    /// Group to add a new group to, at the end of its groups; the top level
    /// if missing. Not used for renaming.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
}

/// Arguments of [`Request::AddProfiles`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AddProfiles {
    /// The profiles as in the profile file, with IDs not in use. The
    /// service reads them with the strict rules of the profile file.
    pub profiles: Vec<Map<String, Value>>,
    /// Group to add them to, at the end of its profiles; the top level if
    /// missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
}

/// Arguments of [`Request::MoveItems`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MoveItems {
    /// IDs of the groups and profiles. They keep their order in the tree.
    pub item_ids: Vec<String>,
    /// Group to move them into; the top level if missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    /// Group or profile in the target to place them before: groups before a
    /// group, profiles before a profile; otherwise at the end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_id: Option<String>,
}

/// Arguments of [`Request::DeleteItems`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeleteItems {
    /// IDs of the groups and profiles.
    pub item_ids: Vec<String>,
}

/// Arguments of [`Request::ImportItems`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImportItems {
    /// The groups and profiles as a profile file, led by `schemaVersion`,
    /// with IDs not in use. The service reads it with the strict rules of
    /// the profile file.
    pub content: Map<String, Value>,
    /// Group to add them to, groups after its groups and profiles after its
    /// profiles; the top level if missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    /// What to do with an imported group or profile that has the name of
    /// one in the same place, by the ID of the imported item. A conflict
    /// without decision refuses the import.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub decisions: BTreeMap<String, ConflictDecision>,
}

/// The settings of the computer: arguments of
/// [`Request::SaveComputerSettings`] and the answer to it and to
/// [`Request::GetComputerSettings`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ComputerSettings {
    /// Whether the service activates profiles automatically while nobody is
    /// signed in. It then runs the steps of the service only.
    pub automation_before_sign_in: bool,
}

/// Whether the profile file is encrypted: arguments of
/// [`Request::SaveProfileEncryption`] and the answer to it and to
/// [`Request::GetProfileEncryption`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProfileEncryption {
    /// Whether the profile file and its backups are encrypted.
    pub enabled: bool,
}

/// The administrator password as typed. `Debug` does not show it, so that it
/// never reaches a log.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Password(String);

impl Password {
    /// The password with this text.
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    /// The text of the password.
    pub fn text(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Password(…)")
    }
}

/// Arguments of [`Request::UnlockAdministration`] and
/// [`Request::SetAdministratorPassword`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AdministratorPassword {
    /// The password.
    pub password: Password,
}

/// Arguments of [`Request::SaveAdministrationRules`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AdministrationRules {
    /// The rules as in the file `administration.json`, read strictly.
    pub rules: Map<String, Value>,
}

/// Answer to [`Request::GetDeploymentSettings`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeploymentSettings {
    /// The properties of the settings file.
    pub settings: Map<String, Value>,
}

/// Arguments of [`Request::ApplyDeployment`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Deployment {
    /// Content like a profile file. It is taken over with its IDs if the
    /// computer has no profiles of its own yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profiles: Option<Map<String, Value>>,
    /// The properties of the settings file, read strictly. What is left out
    /// stays as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<Map<String, Value>>,
}

/// Answer to [`Request::ApplyDeployment`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeploymentResult {
    /// What happened to the profiles, if there were any in the arguments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profiles: Option<DeployedProfiles>,
}

/// What happened to the profiles of a [`Deployment`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum DeployedProfiles {
    /// This number of profiles was added.
    Added(u32),
    /// Nothing: the computer has groups or profiles of its own already.
    Kept,
}

/// What the service knows about new versions, the answer to the operations
/// on updates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Updates {
    /// Version installed.
    pub installed: String,
    /// Where updates come from.
    pub source: UpdateSource,
    /// Whether the service looks for a new version once a day.
    pub automatic_check: bool,
    /// UTC time of the last successful check since the start of the service.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_check: Option<String>,
    /// Version newer than the one installed, if one was found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available: Option<String>,
    /// Why the last check or installation failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// Whether an update is being loaded or installed.
    pub installing: bool,
}

/// Where updates come from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum UpdateSource {
    /// The releases on GitHub.
    Releases,
    /// A folder named by a policy.
    Folder {
        /// Path of the folder.
        path: String,
    },
    /// Nowhere, a policy switches the updates off.
    Off,
}

/// Arguments of [`Request::SaveUpdateSettings`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateSettings {
    /// Whether the service looks for a new version once a day.
    pub automatic_check: bool,
}

/// Arguments of [`Request::InstallUpdate`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InstallUpdate {
    /// The version the user agreed to. The service refuses another one than
    /// it found.
    pub version: String,
    /// Whether the app opens its main window in the session of the caller
    /// after the update, if it runs there now.
    pub show_window: bool,
}

/// The administration mode as the caller sees it, the answer to its
/// operations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Administration {
    /// Whether the mode is on and locked for the caller.
    pub state: AdministrationState,
    /// The rules as in the file `administration.json`, read strictly.
    pub rules: Map<String, Value>,
}

/// State of the administration mode for a caller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum AdministrationState {
    /// No administrator password is set; nothing is protected.
    Off,
    /// The rules apply to the caller.
    Locked,
    /// The caller gave the password; the rules do not apply.
    Unlocked,
    /// The file with the password cannot be read. Everything is protected
    /// and no password unlocks it.
    Damaged {
        /// What is wrong.
        reason: String,
    },
}

/// What an import does with an item whose name is taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConflictDecision {
    /// A profile replaces the one that is there, which keeps its ID. The
    /// content of a group goes into the group that is there.
    Replace,
    /// The imported item is added with another name.
    KeepBoth,
    /// The imported item is left out.
    Skip,
}

/// Process that runs a step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StepContext {
    /// The service.
    Service,
    /// The client that asked for the activation.
    User,
}

/// How a step ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StepStatus {
    /// Applied.
    Succeeded,
    /// Nothing to do, the state was already as wanted.
    Skipped,
    /// Applied with a remark, or not possible in this situation.
    Warning,
    /// Not applied.
    Failed,
    /// Not run because the activation was canceled.
    Canceled,
}

impl StepStatus {
    /// Every status.
    pub const ALL: [Self; 5] = [
        Self::Succeeded,
        Self::Skipped,
        Self::Warning,
        Self::Failed,
        Self::Canceled,
    ];

    /// The status with the name in a log field, e.g. `succeeded`.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|status| status.to_string() == name)
    }

    /// Word for the user. [`fmt::Display`] gives the name in log fields,
    /// which is the same in every language.
    pub fn label(self) -> &'static str {
        match self {
            Self::Succeeded => tr!("activation.status-succeeded"),
            Self::Skipped => tr!("activation.status-skipped"),
            Self::Warning => tr!("activation.status-warning"),
            Self::Failed => tr!("activation.status-failed"),
            Self::Canceled => tr!("activation.status-canceled"),
        }
    }
}

impl fmt::Display for StepStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Succeeded => "succeeded",
            Self::Skipped => "skipped",
            Self::Warning => "warning",
            Self::Failed => "failed",
            Self::Canceled => "canceled",
        })
    }
}

/// A planned step of an activation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StepInfo {
    /// Position in the order of execution, from 0.
    pub index: u32,
    /// Title of the step.
    pub title: String,
    /// Name of the subprofile the setting belongs to.
    pub subprofile: String,
    /// Process that runs the step.
    pub context: StepContext,
    /// Delay relative to the network changes in seconds.
    pub delay_seconds: i32,
}

/// How one step of an activation ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StepReport {
    /// Index of the step.
    pub index: u32,
    /// How it ended.
    pub status: StepStatus,
    /// Text for the user, for example why the step failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// How long the step ran in milliseconds.
    pub duration_ms: u64,
}

/// Answer to [`Request::ActivateProfile`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActivationReport {
    /// ID of the activation, at all its log entries.
    pub activation_id: String,
    /// ID of the profile.
    pub profile_id: String,
    /// Name of the profile.
    pub profile_name: String,
    /// Overall status: the most severe status of the steps in the order
    /// canceled, failed, warning, succeeded.
    pub status: StepStatus,
    /// One report per step, in the order of the steps.
    pub steps: Vec<StepReport>,
}

/// Progress of an activation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Event {
    /// The steps are planned; the activation starts.
    #[serde(rename_all = "camelCase")]
    ActivationPlanned {
        /// ID of the activation.
        activation_id: String,
        /// ID of the profile.
        profile_id: String,
        /// Name of the profile.
        profile_name: String,
        /// The steps in the order they run.
        steps: Vec<StepInfo>,
    },
    /// The service waits before the next step.
    #[serde(rename_all = "camelCase")]
    Waiting {
        /// ID of the activation.
        activation_id: String,
        /// Index of the next step.
        index: u32,
        /// Wait in seconds.
        seconds: u32,
    },
    /// A step starts.
    #[serde(rename_all = "camelCase")]
    StepStarted {
        /// ID of the activation.
        activation_id: String,
        /// Index of the step.
        index: u32,
    },
    /// A step ended, canceled steps included.
    #[serde(rename_all = "camelCase")]
    StepCompleted {
        /// ID of the activation.
        activation_id: String,
        /// How it ended.
        step: StepReport,
    },
}

/// Callbacks of the service to the client. This list is closed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "op",
    content = "args",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum ServiceRequest {
    /// Runs a step of the user context in the client.
    RunUserStep(UserStep),
}

/// Arguments of [`ServiceRequest::RunUserStep`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UserStep {
    /// ID of the activation.
    pub activation_id: String,
    /// Index of the step.
    pub index: u32,
    /// Title of the step.
    pub title: String,
    /// The setting as in the profile file, led by `kind`, without `apply`
    /// and `delaySeconds`. The client reads it with the strict rules of the
    /// profile file.
    pub setting: Map<String, Value>,
    /// The adapter of the subprofile as `adapter` in the profile file, for
    /// a setting that applies to it; the client finds the adapter itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter: Option<Map<String, Value>>,
}

/// Result of a callback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum CallbackOutcome {
    /// The callback succeeded.
    Ok(CallbackResponse),
    /// The callback failed.
    Error(Fault),
}

/// Result of a successful callback; the variant matches the
/// [`ServiceRequest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "op",
    content = "result",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum CallbackResponse {
    /// Result of [`ServiceRequest::RunUserStep`].
    RunUserStep(UserStepResult),
}

/// How a user step ended in the client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UserStepResult {
    /// How it ended. `canceled` counts as failed.
    pub status: StepStatus,
    /// Text for the user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Importance of a log entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    /// Details for troubleshooting.
    Debug,
    /// Normal operation.
    Info,
    /// Something unexpected that did not stop the operation.
    Warning,
    /// An operation failed.
    Error,
}

/// Arguments of [`Request::GetLog`]. Every filter is optional.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LogQuery {
    /// Only entries of this activation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activation_id: Option<String>,
    /// Lowest level returned, default `debug`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_level: Option<LogLevel>,
    /// Only entries from this UTC time on, `yyyy-MM-ddTHH:mm:ss.fffZ`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    /// Most entries returned, default and maximum 1000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// Answer to [`Request::GetLog`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LogPage {
    /// The newest matching entries, oldest first.
    pub entries: Vec<LogEntry>,
}

/// One entry of the log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LogEntry {
    /// UTC time, `yyyy-MM-ddTHH:mm:ss.fffZ`.
    pub time: String,
    /// Importance.
    pub level: LogLevel,
    /// Part of the service that wrote the entry.
    pub category: String,
    /// Text of the entry.
    pub message: String,
    /// Activation the entry belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activation_id: Option<String>,
    /// Further values.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub fields: Map<String, Value>,
}

/// Encodes a message as JSON.
pub fn encode<T: Serialize>(message: &T) -> Vec<u8> {
    // The message types contain only strings, numbers and enums, which
    // always serialize.
    serde_json::to_vec(message).expect("protocol messages always serialize")
}

/// Decodes a message from JSON.
pub fn decode<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> serde_json::Result<T> {
    serde_json::from_slice(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_info() -> ServiceInfo {
        ServiceInfo {
            version: "0.1.0".to_owned(),
            protocol_version: crate::PROTOCOL_VERSION,
            caller: Caller {
                account: r"HOST\user".to_owned(),
                sid: "S-1-5-21-1-2-3-1001".to_owned(),
                elevated: false,
                session_id: 1,
                process_id: 4242,
            },
            store: StoreState::Loaded { profiles: 3 },
            central: None,
        }
    }

    #[test]
    fn deployment_has_the_documented_form() {
        let settings: Map<String, Value> =
            serde_json::from_str(r#"{"netmorph":"settings"}"#).unwrap();
        let apply = ClientMessage::Request {
            id: 1,
            request: Request::ApplyDeployment(Deployment {
                profiles: None,
                settings: Some(settings),
            }),
        };
        assert_eq!(
            String::from_utf8(encode(&apply)).unwrap(),
            r#"{"type":"request","id":1,"request":{"op":"applyDeployment","args":{"settings":{"netmorph":"settings"}}}}"#
        );
        assert_eq!(decode::<ClientMessage>(&encode(&apply)).unwrap(), apply);
        for (profiles, text) in [
            (DeployedProfiles::Added(3), r#"{"added":3}"#),
            (DeployedProfiles::Kept, r#""kept""#),
        ] {
            assert_eq!(String::from_utf8(encode(&profiles)).unwrap(), text);
        }
    }

    #[test]
    fn the_state_of_the_central_profiles_is_optional() {
        let mut info = sample_info();
        assert!(
            !String::from_utf8(encode(&info))
                .unwrap()
                .contains("central")
        );
        info.central = Some(CentralState {
            path: Some(r"\\server\share\profiles.json".to_owned()),
            profiles: 2,
            last_read: None,
            problem: Some("not found".to_owned()),
        });
        assert_eq!(decode::<ServiceInfo>(&encode(&info)).unwrap(), info);
    }

    #[test]
    fn request_has_the_documented_form() {
        let message = ClientMessage::Request {
            id: 7,
            request: Request::GetServiceInfo,
        };
        let json = String::from_utf8(encode(&message)).unwrap();
        assert_eq!(
            json,
            r#"{"type":"request","id":7,"request":{"op":"getServiceInfo"}}"#
        );
        assert_eq!(decode::<ClientMessage>(json.as_bytes()).unwrap(), message);
    }

    #[test]
    fn response_has_the_documented_form() {
        let message = ServiceMessage::Response {
            id: 7,
            outcome: Outcome::Ok(Response::GetServiceInfo(sample_info())),
        };
        let json = String::from_utf8(encode(&message)).unwrap();
        assert!(
            json.starts_with(
                r#"{"type":"response","id":7,"outcome":{"ok":{"op":"getServiceInfo","result":{"version":"0.1.0","#
            ),
            "{json}"
        );
        assert!(json.contains(r#""store":{"state":"loaded","profiles":3}"#));
        assert_eq!(decode::<ServiceMessage>(json.as_bytes()).unwrap(), message);
    }

    #[test]
    fn fault_round_trips() {
        let message = ServiceMessage::Response {
            id: 1,
            outcome: Outcome::Error(Fault::new(FaultCode::Internal, "failed")),
        };
        let json = encode(&message);
        assert_eq!(
            std::str::from_utf8(&json).unwrap(),
            r#"{"type":"response","id":1,"outcome":{"error":{"code":"internal","message":"failed"}}}"#
        );
        assert_eq!(decode::<ServiceMessage>(&json).unwrap(), message);
    }

    #[test]
    fn activation_messages_have_the_documented_form() {
        let request = ClientMessage::Request {
            id: 2,
            request: Request::ActivateProfile(ActivateProfile {
                profile_id: "p1".to_owned(),
            }),
        };
        assert_eq!(
            String::from_utf8(encode(&request)).unwrap(),
            r#"{"type":"request","id":2,"request":{"op":"activateProfile","args":{"profileId":"p1"}}}"#
        );
        let event = ServiceMessage::Event {
            event: Event::StepCompleted {
                activation_id: "a1".to_owned(),
                step: StepReport {
                    index: 0,
                    status: StepStatus::Warning,
                    message: Some("slow".to_owned()),
                    duration_ms: 12,
                },
            },
        };
        assert_eq!(
            String::from_utf8(encode(&event)).unwrap(),
            r#"{"type":"event","event":{"kind":"stepCompleted","activationId":"a1","step":{"index":0,"status":"warning","message":"slow","durationMs":12}}}"#
        );
        let mut setting = Map::new();
        setting.insert("kind".to_owned(), "drive".into());
        let callback = ServiceMessage::Request {
            id: 1,
            request: ServiceRequest::RunUserStep(UserStep {
                activation_id: "a1".to_owned(),
                index: 1,
                title: "drive".to_owned(),
                setting: setting.clone(),
                adapter: None,
            }),
        };
        assert_eq!(
            String::from_utf8(encode(&callback)).unwrap(),
            r#"{"type":"request","id":1,"request":{"op":"runUserStep","args":{"activationId":"a1","index":1,"title":"drive","setting":{"kind":"drive"}}}}"#
        );
        let mut adapter = Map::new();
        adapter.insert("firstConnected".to_owned(), vec!["wlan"].into());
        let callback = ServiceMessage::Request {
            id: 2,
            request: ServiceRequest::RunUserStep(UserStep {
                activation_id: "a1".to_owned(),
                index: 2,
                title: "wifi".to_owned(),
                setting,
                adapter: Some(adapter),
            }),
        };
        assert_eq!(
            String::from_utf8(encode(&callback)).unwrap(),
            r#"{"type":"request","id":2,"request":{"op":"runUserStep","args":{"activationId":"a1","index":2,"title":"wifi","setting":{"kind":"drive"},"adapter":{"firstConnected":["wlan"]}}}}"#
        );
        let answer = ClientMessage::Response {
            id: 1,
            outcome: CallbackOutcome::Ok(CallbackResponse::RunUserStep(UserStepResult {
                status: StepStatus::Skipped,
                message: None,
            })),
        };
        assert_eq!(
            String::from_utf8(encode(&answer)).unwrap(),
            r#"{"type":"response","id":1,"outcome":{"ok":{"op":"runUserStep","result":{"status":"skipped"}}}}"#
        );
        let cancel = ClientMessage::Cancel { id: 2 };
        assert_eq!(
            String::from_utf8(encode(&cancel)).unwrap(),
            r#"{"type":"cancel","id":2}"#
        );
        for message in [request, answer, cancel] {
            assert_eq!(decode::<ClientMessage>(&encode(&message)).unwrap(), message);
        }
        for message in [event, callback] {
            assert_eq!(
                decode::<ServiceMessage>(&encode(&message)).unwrap(),
                message
            );
        }
    }

    #[test]
    fn log_query_filters_are_optional() {
        let json = br#"{"type":"request","id":3,"request":{"op":"getLog","args":{}}}"#;
        assert_eq!(
            decode::<ClientMessage>(json).unwrap(),
            ClientMessage::Request {
                id: 3,
                request: Request::GetLog(LogQuery::default()),
            }
        );
        let json = br#"{"type":"request","id":3,"request":{"op":"getLog","args":{"minLevel":"warning","limit":5}}}"#;
        let ClientMessage::Request {
            request: Request::GetLog(query),
            ..
        } = decode::<ClientMessage>(json).unwrap()
        else {
            panic!("not a log query");
        };
        assert_eq!(query.min_level, Some(LogLevel::Warning));
        assert_eq!(query.limit, Some(5));
    }

    #[test]
    fn profile_messages_have_the_documented_form() {
        let request = ClientMessage::Request {
            id: 4,
            request: Request::GetProfiles,
        };
        assert_eq!(
            String::from_utf8(encode(&request)).unwrap(),
            r#"{"type":"request","id":4,"request":{"op":"getProfiles"}}"#
        );
        let mut profile = Map::new();
        profile.insert("name".to_owned(), "Line 1".into());
        let save = ClientMessage::Request {
            id: 5,
            request: Request::SaveProfile(SaveProfile { profile }),
        };
        assert_eq!(
            String::from_utf8(encode(&save)).unwrap(),
            r#"{"type":"request","id":5,"request":{"op":"saveProfile","args":{"profile":{"name":"Line 1"}}}}"#
        );
        let delete = ClientMessage::Request {
            id: 6,
            request: Request::DeleteItems(DeleteItems {
                item_ids: vec!["p1".to_owned(), "g1".to_owned()],
            }),
        };
        assert_eq!(
            String::from_utf8(encode(&delete)).unwrap(),
            r#"{"type":"request","id":6,"request":{"op":"deleteItems","args":{"itemIds":["p1","g1"]}}}"#
        );
        let group = ClientMessage::Request {
            id: 7,
            request: Request::SaveGroup(SaveGroup {
                group_id: "g2".to_owned(),
                name: "Hall 3".to_owned(),
                parent_id: Some("g1".to_owned()),
            }),
        };
        assert_eq!(
            String::from_utf8(encode(&group)).unwrap(),
            r#"{"type":"request","id":7,"request":{"op":"saveGroup","args":{"groupId":"g2","name":"Hall 3","parentId":"g1"}}}"#
        );
        let mut profile = Map::new();
        profile.insert("name".to_owned(), "Line 2".into());
        let add = ClientMessage::Request {
            id: 8,
            request: Request::AddProfiles(AddProfiles {
                profiles: vec![profile],
                group_id: None,
            }),
        };
        assert_eq!(
            String::from_utf8(encode(&add)).unwrap(),
            r#"{"type":"request","id":8,"request":{"op":"addProfiles","args":{"profiles":[{"name":"Line 2"}]}}}"#
        );
        let r#move = ClientMessage::Request {
            id: 9,
            request: Request::MoveItems(MoveItems {
                item_ids: vec!["p1".to_owned()],
                group_id: Some("g1".to_owned()),
                before_id: Some("p2".to_owned()),
            }),
        };
        assert_eq!(
            String::from_utf8(encode(&r#move)).unwrap(),
            r#"{"type":"request","id":9,"request":{"op":"moveItems","args":{"itemIds":["p1"],"groupId":"g1","beforeId":"p2"}}}"#
        );
        let mut content = Map::new();
        content.insert("schemaVersion".to_owned(), 9.into());
        let import = ClientMessage::Request {
            id: 10,
            request: Request::ImportItems(ImportItems {
                content,
                group_id: None,
                decisions: BTreeMap::from([
                    ("p1".to_owned(), ConflictDecision::KeepBoth),
                    ("p2".to_owned(), ConflictDecision::Replace),
                ]),
            }),
        };
        assert_eq!(
            String::from_utf8(encode(&import)).unwrap(),
            r#"{"type":"request","id":10,"request":{"op":"importItems","args":{"content":{"schemaVersion":9},"decisions":{"p1":"keepBoth","p2":"replace"}}}}"#
        );
        assert!(
            decode::<ClientMessage>(
                br#"{"type":"request","id":1,"request":{"op":"importItems","args":{"content":{},"decisions":{"p1":"merge"}}}}"#
            )
            .is_err()
        );
        let mut document = Map::new();
        document.insert("schemaVersion".to_owned(), 4.into());
        let answer = ServiceMessage::Response {
            id: 5,
            outcome: Outcome::Ok(Response::SaveProfile(Profiles {
                central: Vec::new(),
                document: document.clone(),
                statistics: Map::new(),
            })),
        };
        assert_eq!(
            String::from_utf8(encode(&answer)).unwrap(),
            r#"{"type":"response","id":5,"outcome":{"ok":{"op":"saveProfile","result":{"document":{"schemaVersion":4}}}}}"#
        );
        let mut statistics = Map::new();
        statistics.insert("profiles".to_owned(), Map::new().into());
        let counted = ServiceMessage::Response {
            id: 4,
            outcome: Outcome::Ok(Response::GetProfiles(Profiles {
                central: vec!["g".to_owned()],
                document,
                statistics,
            })),
        };
        assert_eq!(
            String::from_utf8(encode(&counted)).unwrap(),
            r#"{"type":"response","id":4,"outcome":{"ok":{"op":"getProfiles","result":{"document":{"schemaVersion":4},"central":["g"],"statistics":{"profiles":{}}}}}}"#
        );
        for message in [request, save, delete, group, add, r#move] {
            assert_eq!(decode::<ClientMessage>(&encode(&message)).unwrap(), message);
        }
        for message in [answer, counted] {
            assert_eq!(
                decode::<ServiceMessage>(&encode(&message)).unwrap(),
                message
            );
        }
    }

    #[test]
    fn computer_settings_have_the_documented_form() {
        let get = ClientMessage::Request {
            id: 7,
            request: Request::GetComputerSettings,
        };
        assert_eq!(
            String::from_utf8(encode(&get)).unwrap(),
            r#"{"type":"request","id":7,"request":{"op":"getComputerSettings"}}"#
        );
        let settings = ComputerSettings {
            automation_before_sign_in: true,
        };
        let save = ClientMessage::Request {
            id: 8,
            request: Request::SaveComputerSettings(settings),
        };
        assert_eq!(
            String::from_utf8(encode(&save)).unwrap(),
            r#"{"type":"request","id":8,"request":{"op":"saveComputerSettings","args":{"automationBeforeSignIn":true}}}"#
        );
        let answer = ServiceMessage::Response {
            id: 8,
            outcome: Outcome::Ok(Response::SaveComputerSettings(settings)),
        };
        assert_eq!(
            String::from_utf8(encode(&answer)).unwrap(),
            r#"{"type":"response","id":8,"outcome":{"ok":{"op":"saveComputerSettings","result":{"automationBeforeSignIn":true}}}}"#
        );
        for message in [get, save] {
            assert_eq!(decode::<ClientMessage>(&encode(&message)).unwrap(), message);
        }
        assert_eq!(decode::<ServiceMessage>(&encode(&answer)).unwrap(), answer);
        // The switch has to be named.
        let json =
            br#"{"type":"request","id":1,"request":{"op":"saveComputerSettings","args":{}}}"#;
        assert!(decode::<ClientMessage>(json).is_err());
    }

    #[test]
    fn profile_encryption_has_the_documented_form() {
        let on = ProfileEncryption { enabled: true };
        for (request, text) in [
            (
                Request::GetProfileEncryption,
                r#"{"op":"getProfileEncryption"}"#,
            ),
            (
                Request::SaveProfileEncryption(on),
                r#"{"op":"saveProfileEncryption","args":{"enabled":true}}"#,
            ),
        ] {
            let message = ClientMessage::Request { id: 7, request };
            assert_eq!(
                String::from_utf8(encode(&message)).unwrap(),
                format!(r#"{{"type":"request","id":7,"request":{text}}}"#)
            );
            assert_eq!(decode::<ClientMessage>(&encode(&message)).unwrap(), message);
        }
        let answer = ServiceMessage::Response {
            id: 7,
            outcome: Outcome::Ok(Response::GetProfileEncryption(on)),
        };
        assert_eq!(
            String::from_utf8(encode(&answer)).unwrap(),
            r#"{"type":"response","id":7,"outcome":{"ok":{"op":"getProfileEncryption","result":{"enabled":true}}}}"#
        );
        assert_eq!(decode::<ServiceMessage>(&encode(&answer)).unwrap(), answer);
    }

    #[test]
    fn administration_messages_have_the_documented_form() {
        let password = AdministratorPassword {
            password: Password::new("secret words"),
        };
        let unlock = ClientMessage::Request {
            id: 9,
            request: Request::UnlockAdministration(password.clone()),
        };
        assert_eq!(
            String::from_utf8(encode(&unlock)).unwrap(),
            r#"{"type":"request","id":9,"request":{"op":"unlockAdministration","args":{"password":"secret words"}}}"#
        );
        // The password does not show in debug output.
        assert!(!format!("{unlock:?}").contains("secret"));
        let mut rules = Map::new();
        rules.insert("protected".to_owned(), vec!["exit"].into());
        let answer = ServiceMessage::Response {
            id: 9,
            outcome: Outcome::Ok(Response::UnlockAdministration(Administration {
                state: AdministrationState::Unlocked,
                rules: rules.clone(),
            })),
        };
        assert_eq!(
            String::from_utf8(encode(&answer)).unwrap(),
            r#"{"type":"response","id":9,"outcome":{"ok":{"op":"unlockAdministration","result":{"state":"unlocked","rules":{"protected":["exit"]}}}}}"#
        );
        assert_eq!(decode::<ServiceMessage>(&encode(&answer)).unwrap(), answer);
        for request in [
            Request::GetAdministration,
            Request::LockAdministration,
            Request::SetAdministratorPassword(password),
            Request::RemoveAdministratorPassword,
            Request::SaveAdministrationRules(AdministrationRules { rules }),
        ] {
            let message = ClientMessage::Request { id: 1, request };
            assert_eq!(decode::<ClientMessage>(&encode(&message)).unwrap(), message);
        }
    }

    #[test]
    fn unknown_callback_is_refused() {
        let json = br#"{"type":"request","id":1,"request":{"op":"runProgram","args":{}}}"#;
        assert!(decode::<ServiceMessage>(json).is_err());
        let json = br#"{"type":"event","event":{"kind":"stepStarted","activationId":"a","index":0,"extra":1}}"#;
        assert!(decode::<ServiceMessage>(json).is_err());
    }

    #[test]
    fn unknown_operation_is_refused() {
        let json = br#"{"type":"request","id":1,"request":{"op":"runProgram","args":"cmd.exe"}}"#;
        assert!(decode::<ClientMessage>(json).is_err());
    }

    #[test]
    fn unknown_message_type_is_refused() {
        let json = br#"{"type":"command","id":1,"request":{"op":"getServiceInfo"}}"#;
        assert!(decode::<ClientMessage>(json).is_err());
    }

    #[test]
    fn unknown_properties_are_refused() {
        for json in [
            &br#"{"type":"request","id":1,"request":{"op":"getServiceInfo"},"extra":1}"#[..],
            br#"{"type":"request","id":1,"request":{"op":"getServiceInfo","extra":1}}"#,
            br#"{"type":"request","id":1,"request":{"op":"getServiceInfo","args":{"x":1}}}"#,
        ] {
            assert!(
                decode::<ClientMessage>(json).is_err(),
                "{}",
                String::from_utf8_lossy(json)
            );
        }
    }

    #[test]
    fn missing_id_is_refused() {
        let json = br#"{"type":"request","request":{"op":"getServiceInfo"}}"#;
        assert!(decode::<ClientMessage>(json).is_err());
    }

    #[test]
    fn unknown_property_in_store_state_is_refused() {
        let json = br#"{"state":"loaded","profiles":1,"path":"x"}"#;
        assert!(decode::<StoreState>(json).is_err());
    }
}
