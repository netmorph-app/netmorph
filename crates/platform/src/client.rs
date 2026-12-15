// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Connection of the app and the command line to the service.
//!
//! [`connect`] opens the connection. During an activation
//! [`ActivationCallbacks`] runs the user steps the service sends through a
//! [`SettingHandler`], by default [`UserSettings`].

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use netmorph_core::activation::{SettingHandler, StepOutcome, StepStatus};
use netmorph_core::adapter::AdapterReference;
use netmorph_core::administration::Rules;
use netmorph_core::command_line::{ExitStatus, SelectError, SelectedProfile, select_profiles};
use netmorph_core::exchange::Decision;
use netmorph_core::format::Format;
use netmorph_core::profile::{ItemId, ProfileDocument};
use netmorph_core::setting::{self, SettingKind};
use netmorph_protocol::ServiceUnavailable;
use netmorph_protocol::connection::{CallError, Callbacks, Connection};
use netmorph_protocol::message::{
    self, ActivationReport, Administration, ConflictDecision, Event, ImportItems, UserStep,
    UserStepResult,
};
use serde_json::{Map, Value};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// Open connection to the service.
pub type ServiceConnection = Connection<ServiceStream>;

/// Byte stream to the service: the named pipe under Windows.
#[derive(Debug)]
pub struct ServiceStream(Inner);

#[cfg(windows)]
type Inner = tokio::net::windows::named_pipe::NamedPipeClient;

/// No stream exists on systems without an implementation.
#[cfg(not(windows))]
#[derive(Debug)]
enum Inner {}

/// Connects to the installed service and runs the handshake.
///
/// Under Windows the client checks with the service control manager that the
/// pipe belongs to the service before it sends anything.
pub async fn connect() -> Result<ServiceConnection, ServiceUnavailable> {
    #[cfg(windows)]
    {
        use crate::pipe::{self, ServerCheck};
        let stream = pipe::open_verified(
            pipe::PIPE_NAME,
            ServerCheck::Service(netmorph_protocol::SERVICE_NAME),
        )
        .await?;
        Connection::open(ServiceStream(stream)).await
    }
    #[cfg(not(windows))]
    {
        Err(ServiceUnavailable::NotSupported)
    }
}

/// Starts the installed service after asking for administrator rights.
///
/// Under Windows this shows a UAC prompt and runs `netmorph-service start`
/// from the path the service control manager knows. Blocks until that program
/// ends; call it outside the user interface thread.
pub fn start_service_elevated() -> io::Result<()> {
    #[cfg(windows)]
    {
        crate::windows::elevation::start_service(netmorph_protocol::SERVICE_NAME)
    }
    #[cfg(not(windows))]
    {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "no service on this operating system",
        ))
    }
}

/// Applies the settings of [`setting::Context::User`] in this build.
///
/// Every setting kind of the user session gets an arm here.
#[derive(Debug, Clone, Copy, Default)]
pub struct UserSettings;

impl SettingHandler for UserSettings {
    async fn apply(
        &self,
        setting: &SettingKind,
        adapter: Option<&AdapterReference>,
    ) -> StepOutcome {
        match setting {
            SettingKind::WifiConnection(setting) => {
                let setting = setting.clone();
                let adapter = adapter.cloned();
                blocking(move || crate::wifi_connection::apply(&setting, adapter.as_ref())).await
            }
            SettingKind::NetworkDrives(setting) => {
                let setting = setting.clone();
                blocking(move || crate::network_drives::apply(&setting)).await
            }
            SettingKind::DefaultPrinter(setting) => {
                let setting = setting.clone();
                blocking(move || crate::default_printer::apply(&setting)).await
            }
            SettingKind::Proxy(setting) => {
                let setting = setting.clone();
                blocking(move || crate::proxy::apply(&setting)).await
            }
            SettingKind::ScriptBefore(setting) | SettingKind::ScriptAfter(setting) => {
                let setting = setting.clone();
                blocking(move || crate::script::apply(&setting)).await
            }
            SettingKind::StopPrograms(setting) => {
                let setting = setting.clone();
                blocking(move || crate::programs::apply_stop(&setting)).await
            }
            SettingKind::StartPrograms(setting) => {
                let setting = setting.clone();
                blocking(move || crate::programs::apply_start(&setting)).await
            }
            other => StepOutcome::failed(format!(
                "this program has no handler for settings of kind '{}'",
                other.name()
            )),
        }
    }
}

/// Runs a step that calls the system on a thread for blocking work, so that
/// the connection to the service and the user interface go on.
async fn blocking(step: impl FnOnce() -> StepOutcome + Send + 'static) -> StepOutcome {
    match tokio::task::spawn_blocking(step).await {
        Ok(outcome) => outcome,
        Err(error) => StepOutcome::failed(format!("the step ended unexpectedly: {error}")),
    }
}

/// Callbacks of a user process during an activation: user steps run through
/// a [`SettingHandler`], events go to a function, for example to show
/// progress.
pub struct ActivationCallbacks<H, F> {
    handler: H,
    on_event: F,
}

impl<H, F> ActivationCallbacks<H, F>
where
    H: SettingHandler,
    F: FnMut(Event),
{
    /// Callbacks that run user steps through `handler` and pass events to
    /// `on_event`.
    pub fn new(handler: H, on_event: F) -> Self {
        Self { handler, on_event }
    }
}

impl<H: fmt::Debug, F> fmt::Debug for ActivationCallbacks<H, F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ActivationCallbacks")
            .field("handler", &self.handler)
            .finish_non_exhaustive()
    }
}

impl<H, F> Callbacks for ActivationCallbacks<H, F>
where
    H: SettingHandler,
    F: FnMut(Event),
{
    fn event(&mut self, event: Event) {
        (self.on_event)(event);
    }

    async fn run_user_step(&mut self, step: UserStep) -> UserStepResult {
        // Read with the strict rules of the profile file: unknown kinds and
        // properties are refused.
        let kind: SettingKind = match serde_json::from_value(Value::Object(step.setting)) {
            Ok(kind) => kind,
            Err(error) => {
                return failed(format!("this program cannot read the setting: {error}"));
            }
        };
        if kind.context() != setting::Context::User {
            return failed(format!(
                "settings of kind '{}' do not run in the user process",
                kind.name()
            ));
        }
        // The adapter of the subprofile, for a setting that applies to it.
        let adapter: Option<AdapterReference> = match step.adapter {
            None => None,
            Some(adapter) => match serde_json::from_value(Value::Object(adapter)) {
                Ok(adapter) => Some(adapter),
                Err(error) => {
                    return failed(format!("this program cannot read the adapter: {error}"));
                }
            },
        };
        let outcome = self.handler.apply(&kind, adapter.as_ref()).await;
        UserStepResult {
            status: match outcome.status {
                StepStatus::Succeeded => message::StepStatus::Succeeded,
                StepStatus::Skipped => message::StepStatus::Skipped,
                StepStatus::Warning => message::StepStatus::Warning,
                StepStatus::Failed | StepStatus::Canceled => message::StepStatus::Failed,
            },
            message: outcome.message,
        }
    }
}

/// Reads the profile file content the service sent, with the strict rules of
/// the profile file.
pub fn read_document(document: &Map<String, Value>) -> Result<ProfileDocument, String> {
    let bytes = serde_json::to_vec(document).map_err(|error| error.to_string())?;
    Format::CURRENT
        .from_json(&bytes)
        .map(|decoded| decoded.document)
        .map_err(|error| error.to_string())
}

/// Reads the rules of the administration mode the service sent, with the
/// strict rules of their file.
pub fn read_rules(administration: &Administration) -> Result<Rules, String> {
    serde_json::from_value(Value::Object(administration.rules.clone()))
        .map_err(|error| error.to_string())
}

/// The arguments of [`ServiceConnection::import_items`]: the content as a
/// profile file and the decisions by the ID of the imported item.
pub fn import_args(
    content: &ProfileDocument,
    group: Option<ItemId>,
    decisions: &HashMap<ItemId, Decision>,
) -> Result<ImportItems, String> {
    let text = Format::CURRENT
        .to_json(content)
        .map_err(|error| error.to_string())?;
    Ok(ImportItems {
        content: serde_json::from_str(&text).map_err(|error| error.to_string())?,
        group_id: group.map(|id| id.to_string()),
        decisions: decisions
            .iter()
            .map(|(id, decision)| {
                let decision = match decision {
                    Decision::Replace => ConflictDecision::Replace,
                    Decision::KeepBoth => ConflictDecision::KeepBoth,
                    Decision::Skip => ConflictDecision::Skip,
                };
                (id.to_string(), decision)
            })
            .collect(),
    })
}

/// Why the profiles named on a command line are not activated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotActivated {
    /// The service is not available.
    Unavailable(ServiceUnavailable),
    /// The service does not hand out the profiles.
    Unreadable(String),
    /// An argument names no single profile.
    NotFound(Vec<SelectError>),
}

impl NotActivated {
    /// The exit status of the program.
    pub fn exit_status(&self) -> ExitStatus {
        match self {
            Self::Unavailable(_) | Self::Unreadable(_) => ExitStatus::ServiceUnavailable,
            Self::NotFound(_) => ExitStatus::ProfileNotFound,
        }
    }

    /// One line per problem, then that nothing was activated.
    pub fn messages(&self) -> Vec<String> {
        let mut lines = match self {
            Self::Unavailable(unavailable) => vec![unavailable.to_string()],
            Self::Unreadable(reason) => vec![format!("the profiles cannot be read: {reason}")],
            Self::NotFound(errors) => errors.iter().map(ToString::to_string).collect(),
        };
        lines.push("Nothing was activated.".to_owned());
        lines
    }
}

/// Connects, reads the profiles and finds the one for every argument, see
/// [`select_profiles`]. Reading waits at most `timeout`.
pub async fn find_profiles(
    arguments: &[String],
    timeout: Duration,
) -> Result<Vec<SelectedProfile>, NotActivated> {
    let mut connection = connect().await.map_err(NotActivated::Unavailable)?;
    let document = match tokio::time::timeout(timeout, connection.profiles()).await {
        Err(_) => return Err(NotActivated::Unavailable(ServiceUnavailable::NotResponding)),
        Ok(Err(error)) => return Err(NotActivated::Unreadable(error.to_string())),
        Ok(Ok(document)) => document,
    };
    let document = read_document(&document.document).map_err(NotActivated::Unreadable)?;
    select_profiles(&document, arguments).map_err(NotActivated::NotFound)
}

/// Why an activation did not run to its end.
#[derive(Debug)]
pub enum ActivateError {
    /// The service is not available.
    Unavailable(ServiceUnavailable),
    /// The service refused the activation or the connection failed.
    Call(CallError),
}

impl ActivateError {
    /// Whether activating needs the administrator password.
    pub fn is_protected(&self) -> bool {
        matches!(self, Self::Call(error) if error.is_protected())
    }
}

impl fmt::Display for ActivateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(unavailable) => write!(f, "{unavailable}"),
            Self::Call(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for ActivateError {}

/// Activates a saved profile on a connection of its own, without time
/// limit. When `cancel` completes, the service cancels after the current
/// step and still sends its report.
pub async fn activate(
    profile_id: ItemId,
    callbacks: &mut impl Callbacks,
    cancel: impl Future<Output = ()>,
) -> Result<ActivationReport, ActivateError> {
    let mut connection = connect().await.map_err(ActivateError::Unavailable)?;
    connection
        .activate_profile(&profile_id.to_string(), callbacks, cancel)
        .await
        .map_err(ActivateError::Call)
}

fn failed(message: String) -> UserStepResult {
    UserStepResult {
        status: message::StepStatus::Failed,
        message: Some(message),
    }
}

impl AsyncRead for ServiceStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        #[cfg(windows)]
        {
            Pin::new(&mut self.get_mut().0).poll_read(cx, buf)
        }
        #[cfg(not(windows))]
        {
            let _ = (cx, buf);
            match self.get_mut().0 {}
        }
    }
}

impl AsyncWrite for ServiceStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        #[cfg(windows)]
        {
            Pin::new(&mut self.get_mut().0).poll_write(cx, buf)
        }
        #[cfg(not(windows))]
        {
            let _ = (cx, buf);
            match self.get_mut().0 {}
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        #[cfg(windows)]
        {
            Pin::new(&mut self.get_mut().0).poll_flush(cx)
        }
        #[cfg(not(windows))]
        {
            let _ = cx;
            match self.get_mut().0 {}
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        #[cfg(windows)]
        {
            Pin::new(&mut self.get_mut().0).poll_shutdown(cx)
        }
        #[cfg(not(windows))]
        {
            let _ = cx;
            match self.get_mut().0 {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use netmorph_core::setting::TestSetting;

    /// User steps of the tests: value 1 succeeds, everything else is skipped.
    #[derive(Debug)]
    struct FakeUser;

    impl SettingHandler for FakeUser {
        async fn apply(
            &self,
            setting: &SettingKind,
            adapter: Option<&AdapterReference>,
        ) -> StepOutcome {
            match setting {
                SettingKind::TestUser(TestSetting { value: 1, .. }) => StepOutcome::succeeded(),
                // Stands for a setting of an adapter: fails without one.
                SettingKind::TestUser(TestSetting { value: 2, .. }) if adapter.is_none() => {
                    StepOutcome::failed("no adapter")
                }
                _ => StepOutcome::skipped(),
            }
        }
    }

    fn step(setting: Value) -> UserStep {
        let Value::Object(setting) = setting else {
            panic!("no object");
        };
        UserStep {
            activation_id: "a".to_owned(),
            index: 0,
            title: "t".to_owned(),
            setting,
            adapter: None,
        }
    }

    #[tokio::test]
    async fn user_steps_run_through_the_handler() {
        let mut events = 0;
        {
            let mut callbacks = ActivationCallbacks::new(FakeUser, |_| events += 1);
            let result = callbacks
                .run_user_step(step(serde_json::json!({"kind": "test-user", "value": 1})))
                .await;
            assert_eq!(result.status, message::StepStatus::Succeeded);
            callbacks.event(Event::StepStarted {
                activation_id: "a".to_owned(),
                index: 0,
            });
        }
        assert_eq!(events, 1);
    }

    #[tokio::test]
    async fn the_adapter_of_the_subprofile_reaches_the_handler() {
        let mut callbacks = ActivationCallbacks::new(FakeUser, |_| {});
        let setting = serde_json::json!({"kind": "test-user", "value": 2});
        let result = callbacks.run_user_step(step(setting.clone())).await;
        assert_eq!(result.status, message::StepStatus::Failed);

        let with = |adapter: Value| {
            let Value::Object(adapter) = adapter else {
                panic!("no object");
            };
            UserStep {
                adapter: Some(adapter),
                ..step(setting.clone())
            }
        };
        let result = callbacks
            .run_user_step(with(serde_json::json!({"firstConnected": ["wlan"]})))
            .await;
        assert_eq!(result.status, message::StepStatus::Skipped);
        // Read with the strict rules of the profile file.
        let result = callbacks
            .run_user_step(with(serde_json::json!({"firstConnected": ["wifi"]})))
            .await;
        assert_eq!(result.status, message::StepStatus::Failed);
        assert!(
            result
                .message
                .unwrap()
                .starts_with("this program cannot read the adapter: ")
        );
    }

    #[tokio::test]
    async fn service_kinds_and_unknown_settings_are_refused() {
        let mut callbacks = ActivationCallbacks::new(FakeUser, |_| {});
        for setting in [
            serde_json::json!({"kind": "test", "value": 1}),
            serde_json::json!({"kind": "teleport"}),
            serde_json::json!({"kind": "test-user", "value": 1, "extra": 2}),
        ] {
            let result = callbacks.run_user_step(step(setting.clone())).await;
            assert_eq!(result.status, message::StepStatus::Failed, "{setting}");
        }
    }

    #[test]
    fn document_is_read_with_the_file_rules() {
        let mut document = Map::new();
        document.insert("schemaVersion".to_owned(), Format::CURRENT.version().into());
        document.insert("profiles".to_owned(), Value::Array(Vec::new()));
        assert_eq!(read_document(&document), Ok(ProfileDocument::default()));
        document.insert("color".to_owned(), "red".into());
        assert!(read_document(&document).is_err());
    }

    #[test]
    fn not_activated_names_exit_status_and_reason() {
        let missing = NotActivated::NotFound(vec![SelectError::NotFound("Lab".to_owned())]);
        assert_eq!(missing.exit_status(), ExitStatus::ProfileNotFound);
        assert_eq!(
            missing.messages(),
            ["no profile 'Lab'", "Nothing was activated."]
        );
        let unreadable = NotActivated::Unreadable("bad file".to_owned());
        assert_eq!(unreadable.exit_status(), ExitStatus::ServiceUnavailable);
        assert_eq!(
            unreadable.messages()[0],
            "the profiles cannot be read: bad file"
        );
        assert_eq!(
            NotActivated::Unavailable(ServiceUnavailable::NotInstalled).exit_status(),
            ExitStatus::ServiceUnavailable
        );
    }

    #[tokio::test]
    #[cfg(not(windows))]
    async fn connect_is_not_supported_on_other_systems() {
        assert_eq!(
            connect().await.unwrap_err(),
            ServiceUnavailable::NotSupported
        );
    }
}
