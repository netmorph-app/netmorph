// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Both ends of a connection over any byte stream.
//!
//! The client opens a [`Connection`] and calls operations on it. While a call
//! runs it reads continuously: events and callbacks of the service go to its
//! [`Callbacks`], and it can cancel the call. The service answers the
//! handshake with [`accept`] and then runs [`serve`] with a [`Handler`] that
//! knows the identified caller. A handler reaches the client through its
//! [`Peer`].

use std::collections::HashMap;
use std::future::Future;
use std::pin::{Pin, pin};
use std::sync::{Arc, Mutex, PoisonError};
use std::{fmt, io};

use netmorph_i18n::{Language, tr};
use serde_json::{Map, Value};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::timeout;

use crate::ServiceUnavailable;
use crate::frame::{self, FrameError, FrameReader, MAX_CLIENT_MESSAGE, MAX_SERVICE_MESSAGE};
use crate::handshake::{ClientHello, HANDSHAKE_TIMEOUT, HandshakeStatus, ServiceHello};
use crate::message::{
    self, ActivateProfile, ActivationReport, AddProfiles, Administration, AdministrationRules,
    AdministratorPassword, CallbackOutcome, CallbackResponse, ClientMessage, ComputerSettings,
    DeleteItems, Deployment, DeploymentResult, Event, Fault, FaultCode, ImportItems, InstallUpdate,
    LogEntry, LogQuery, MoveItems, Outcome, Password, ProfileEncryption, Profiles, Request,
    RequestId, Response, SaveGroup, SaveProfile, ServiceInfo, ServiceMessage, ServiceRequest,
    StepStatus, UpdateSettings, Updates, UserStep, UserStepResult,
};

/// Client end of a connection to the service.
#[derive(Debug)]
pub struct Connection<S> {
    stream: S,
    frames: FrameReader,
    next_id: RequestId,
}

/// What a client does with events and callbacks of the service during a
/// call.
pub trait Callbacks {
    /// Progress of the running call.
    fn event(&mut self, event: Event);

    /// Runs a step of the user context and reports how it ended.
    fn run_user_step(&mut self, step: UserStep) -> impl Future<Output = UserStepResult>;
}

/// Callbacks of a client without user steps: events are dropped, user steps
/// end with a warning without running.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoCallbacks;

impl Callbacks for NoCallbacks {
    fn event(&mut self, _: Event) {}

    async fn run_user_step(&mut self, _: UserStep) -> UserStepResult {
        UserStepResult {
            status: StepStatus::Warning,
            message: Some(tr!("connection.the-client-does-not-run").to_owned()),
        }
    }
}

impl<S> Connection<S>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    /// Runs the handshake on a freshly opened stream.
    pub async fn open(mut stream: S) -> Result<Self, ServiceUnavailable> {
        let hello = match timeout(HANDSHAKE_TIMEOUT, client_handshake(&mut stream)).await {
            Err(_) => return Err(ServiceUnavailable::NotResponding),
            Ok(result) => result?,
        };
        match hello.status {
            HandshakeStatus::Accepted if crate::is_compatible(hello.version) => Ok(Self {
                stream,
                frames: FrameReader::new(MAX_SERVICE_MESSAGE),
                next_id: 1,
            }),
            HandshakeStatus::Accepted | HandshakeStatus::ProtocolMismatch => {
                Err(ServiceUnavailable::ProtocolMismatch {
                    service_version: hello.version,
                })
            }
            HandshakeStatus::Rejected => Err(ServiceUnavailable::AccessDenied),
        }
    }

    /// Sends a request and waits for its response, with [`NoCallbacks`].
    pub async fn call(&mut self, request: Request) -> Result<Response, CallError> {
        self.call_with(request, &mut NoCallbacks, std::future::pending())
            .await
    }

    /// Sends a request and waits for its response.
    ///
    /// Events and callbacks of the service go to `callbacks`. Once `cancel`
    /// completes, the client asks the service to cancel the request and
    /// waits for the response as before.
    pub async fn call_with<C: Callbacks>(
        &mut self,
        request: Request,
        callbacks: &mut C,
        cancel: impl Future<Output = ()>,
    ) -> Result<Response, CallError> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&ClientMessage::Request { id, request }).await?;
        let mut cancel = pin!(cancel);
        let mut cancel_sent = false;
        loop {
            let content = tokio::select! {
                frame = self.frames.read(&mut self.stream) => frame?.ok_or(CallError::Closed)?,
                () = &mut cancel, if !cancel_sent => {
                    cancel_sent = true;
                    self.send(&ClientMessage::Cancel { id }).await?;
                    continue;
                }
            };
            let message = message::decode(&content)
                .map_err(|error| CallError::Protocol(error.to_string()))?;
            match message {
                ServiceMessage::Response {
                    id: answered,
                    outcome,
                } => {
                    if answered != id {
                        return Err(CallError::Protocol(tr!(
                            "connection.response-to-request-instead-of",
                            answered,
                            id
                        )));
                    }
                    return match outcome {
                        Outcome::Ok(response) => Ok(response),
                        Outcome::Error(fault) => Err(CallError::Fault(fault)),
                    };
                }
                ServiceMessage::Event { event } => callbacks.event(event),
                ServiceMessage::Request {
                    id: callback,
                    request: ServiceRequest::RunUserStep(step),
                } => {
                    let result = callbacks.run_user_step(step).await;
                    self.send(&ClientMessage::Response {
                        id: callback,
                        outcome: CallbackOutcome::Ok(CallbackResponse::RunUserStep(result)),
                    })
                    .await?;
                }
            }
        }
    }

    /// Calls [`Request::GetServiceInfo`].
    pub async fn service_info(&mut self) -> Result<ServiceInfo, CallError> {
        match self.call(Request::GetServiceInfo).await? {
            Response::GetServiceInfo(info) => Ok(info),
            other => Err(unexpected(&other)),
        }
    }

    /// Calls [`Request::ActivateProfile`]; see [`Connection::call_with`] for
    /// `callbacks` and `cancel`.
    pub async fn activate_profile<C: Callbacks>(
        &mut self,
        profile_id: &str,
        callbacks: &mut C,
        cancel: impl Future<Output = ()>,
    ) -> Result<ActivationReport, CallError> {
        let request = Request::ActivateProfile(ActivateProfile {
            profile_id: profile_id.to_owned(),
        });
        match self.call_with(request, callbacks, cancel).await? {
            Response::ActivateProfile(report) => Ok(report),
            other => Err(unexpected(&other)),
        }
    }

    /// Calls [`Request::GetLog`].
    pub async fn log(&mut self, query: LogQuery) -> Result<Vec<LogEntry>, CallError> {
        match self.call(Request::GetLog(query)).await? {
            Response::GetLog(page) => Ok(page.entries),
            other => Err(unexpected(&other)),
        }
    }

    /// Calls [`Request::GetProfiles`] and returns the profile file content
    /// with the statistics.
    pub async fn profiles(&mut self) -> Result<Profiles, CallError> {
        match self.call(Request::GetProfiles).await? {
            Response::GetProfiles(profiles) => Ok(profiles),
            other => Err(unexpected(&other)),
        }
    }

    /// Calls [`Request::SaveProfile`] and returns the profiles after the
    /// change.
    pub async fn save_profile(
        &mut self,
        profile: Map<String, Value>,
    ) -> Result<Profiles, CallError> {
        match self
            .call(Request::SaveProfile(SaveProfile { profile }))
            .await?
        {
            Response::SaveProfile(profiles) => Ok(profiles),
            other => Err(unexpected(&other)),
        }
    }

    /// Calls [`Request::SaveGroup`] and returns the profiles after the
    /// change.
    pub async fn save_group(&mut self, args: SaveGroup) -> Result<Profiles, CallError> {
        match self.call(Request::SaveGroup(args)).await? {
            Response::SaveGroup(profiles) => Ok(profiles),
            other => Err(unexpected(&other)),
        }
    }

    /// Calls [`Request::AddProfiles`] and returns the profiles after the
    /// change.
    pub async fn add_profiles(&mut self, args: AddProfiles) -> Result<Profiles, CallError> {
        match self.call(Request::AddProfiles(args)).await? {
            Response::AddProfiles(profiles) => Ok(profiles),
            other => Err(unexpected(&other)),
        }
    }

    /// Calls [`Request::MoveItems`] and returns the profiles after the
    /// change.
    pub async fn move_items(&mut self, args: MoveItems) -> Result<Profiles, CallError> {
        match self.call(Request::MoveItems(args)).await? {
            Response::MoveItems(profiles) => Ok(profiles),
            other => Err(unexpected(&other)),
        }
    }

    /// Calls [`Request::DeleteItems`] and returns the profiles after the
    /// change.
    pub async fn delete_items(&mut self, item_ids: Vec<String>) -> Result<Profiles, CallError> {
        match self
            .call(Request::DeleteItems(DeleteItems { item_ids }))
            .await?
        {
            Response::DeleteItems(profiles) => Ok(profiles),
            other => Err(unexpected(&other)),
        }
    }

    /// Calls [`Request::ImportItems`] and returns the profiles after the
    /// change.
    pub async fn import_items(&mut self, args: ImportItems) -> Result<Profiles, CallError> {
        match self.call(Request::ImportItems(args)).await? {
            Response::ImportItems(profiles) => Ok(profiles),
            other => Err(unexpected(&other)),
        }
    }

    /// Calls [`Request::GetComputerSettings`].
    pub async fn computer_settings(&mut self) -> Result<ComputerSettings, CallError> {
        match self.call(Request::GetComputerSettings).await? {
            Response::GetComputerSettings(settings) => Ok(settings),
            other => Err(unexpected(&other)),
        }
    }

    /// Calls [`Request::SaveComputerSettings`] and returns the settings as
    /// the service saved them.
    pub async fn save_computer_settings(
        &mut self,
        settings: ComputerSettings,
    ) -> Result<ComputerSettings, CallError> {
        match self.call(Request::SaveComputerSettings(settings)).await? {
            Response::SaveComputerSettings(settings) => Ok(settings),
            other => Err(unexpected(&other)),
        }
    }

    /// Calls [`Request::GetProfileEncryption`].
    pub async fn profile_encryption(&mut self) -> Result<ProfileEncryption, CallError> {
        match self.call(Request::GetProfileEncryption).await? {
            Response::GetProfileEncryption(encryption) => Ok(encryption),
            other => Err(unexpected(&other)),
        }
    }

    /// Calls [`Request::SaveProfileEncryption`] and returns the state
    /// afterwards.
    pub async fn save_profile_encryption(
        &mut self,
        encryption: ProfileEncryption,
    ) -> Result<ProfileEncryption, CallError> {
        match self
            .call(Request::SaveProfileEncryption(encryption))
            .await?
        {
            Response::SaveProfileEncryption(encryption) => Ok(encryption),
            other => Err(unexpected(&other)),
        }
    }

    /// Calls [`Request::GetAdministration`].
    pub async fn administration(&mut self) -> Result<Administration, CallError> {
        match self.call(Request::GetAdministration).await? {
            Response::GetAdministration(administration) => Ok(administration),
            other => Err(unexpected(&other)),
        }
    }

    /// Calls [`Request::UnlockAdministration`]. A wrong password is a
    /// [`FaultCode::Protected`].
    pub async fn unlock_administration(
        &mut self,
        password: Password,
    ) -> Result<Administration, CallError> {
        let request = Request::UnlockAdministration(AdministratorPassword { password });
        match self.call(request).await? {
            Response::UnlockAdministration(administration) => Ok(administration),
            other => Err(unexpected(&other)),
        }
    }

    /// Calls [`Request::LockAdministration`].
    pub async fn lock_administration(&mut self) -> Result<Administration, CallError> {
        match self.call(Request::LockAdministration).await? {
            Response::LockAdministration(administration) => Ok(administration),
            other => Err(unexpected(&other)),
        }
    }

    /// Calls [`Request::SetAdministratorPassword`].
    pub async fn set_administrator_password(
        &mut self,
        password: Password,
    ) -> Result<Administration, CallError> {
        let request = Request::SetAdministratorPassword(AdministratorPassword { password });
        match self.call(request).await? {
            Response::SetAdministratorPassword(administration) => Ok(administration),
            other => Err(unexpected(&other)),
        }
    }

    /// Calls [`Request::RemoveAdministratorPassword`].
    pub async fn remove_administrator_password(&mut self) -> Result<Administration, CallError> {
        match self.call(Request::RemoveAdministratorPassword).await? {
            Response::RemoveAdministratorPassword(administration) => Ok(administration),
            other => Err(unexpected(&other)),
        }
    }

    /// Calls [`Request::SaveAdministrationRules`] with the rules as in the
    /// file `administration.json`.
    pub async fn save_administration_rules(
        &mut self,
        rules: Map<String, Value>,
    ) -> Result<Administration, CallError> {
        let request = Request::SaveAdministrationRules(AdministrationRules { rules });
        match self.call(request).await? {
            Response::SaveAdministrationRules(administration) => Ok(administration),
            other => Err(unexpected(&other)),
        }
    }

    /// Calls [`Request::GetDeploymentSettings`] and returns the properties
    /// of the settings file.
    pub async fn deployment_settings(&mut self) -> Result<Map<String, Value>, CallError> {
        match self.call(Request::GetDeploymentSettings).await? {
            Response::GetDeploymentSettings(answer) => Ok(answer.settings),
            other => Err(unexpected(&other)),
        }
    }

    /// Calls [`Request::ApplyDeployment`].
    pub async fn apply_deployment(
        &mut self,
        deployment: Deployment,
    ) -> Result<DeploymentResult, CallError> {
        match self.call(Request::ApplyDeployment(deployment)).await? {
            Response::ApplyDeployment(result) => Ok(result),
            other => Err(unexpected(&other)),
        }
    }

    /// Calls [`Request::GetUpdates`].
    pub async fn updates(&mut self) -> Result<Updates, CallError> {
        match self.call(Request::GetUpdates).await? {
            Response::GetUpdates(updates) => Ok(updates),
            other => Err(unexpected(&other)),
        }
    }

    /// Calls [`Request::CheckForUpdates`]. The service waits for the network.
    pub async fn check_for_updates(&mut self) -> Result<Updates, CallError> {
        match self.call(Request::CheckForUpdates).await? {
            Response::CheckForUpdates(updates) => Ok(updates),
            other => Err(unexpected(&other)),
        }
    }

    /// Calls [`Request::SaveUpdateSettings`] and returns the state
    /// afterwards.
    pub async fn save_update_settings(
        &mut self,
        settings: UpdateSettings,
    ) -> Result<Updates, CallError> {
        match self.call(Request::SaveUpdateSettings(settings)).await? {
            Response::SaveUpdateSettings(updates) => Ok(updates),
            other => Err(unexpected(&other)),
        }
    }

    /// Calls [`Request::InstallUpdate`]. The service loads the setup first;
    /// after the answer it is stopped by Setup.
    pub async fn install_update(&mut self, args: InstallUpdate) -> Result<Updates, CallError> {
        match self.call(Request::InstallUpdate(args)).await? {
            Response::InstallUpdate(updates) => Ok(updates),
            other => Err(unexpected(&other)),
        }
    }

    async fn send(&mut self, message: &ClientMessage) -> Result<(), CallError> {
        frame::write_frame(&mut self.stream, &message::encode(message))
            .await
            .map_err(CallError::Io)
    }
}

fn unexpected(response: &Response) -> CallError {
    CallError::Protocol(tr!(
        "connection.unexpected-response",
        response = format_args!("{:?}", response)
    ))
}

async fn client_handshake<S>(stream: &mut S) -> Result<ServiceHello, ServiceUnavailable>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let failed = |error: io::Error| ServiceUnavailable::Failed(error.to_string());
    let mut hello = ClientHello::current().encode().to_vec();
    hello.push(netmorph_i18n::language() as u8);
    stream.write_all(&hello).await.map_err(failed)?;
    stream.flush().await.map_err(failed)?;
    let mut answer = [0; ServiceHello::LEN];
    match stream.read_exact(&mut answer).await {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
            return Err(ServiceUnavailable::Failed(
                tr!("connection.the-service-closed-during-the-handshake").to_owned(),
            ));
        }
        Err(error) => return Err(failed(error)),
    }
    ServiceHello::decode(answer).ok_or_else(|| {
        ServiceUnavailable::Failed(tr!("connection.unexpected-answer-to-the-handshake").to_owned())
    })
}

/// Why a call failed.
#[derive(Debug)]
pub enum CallError {
    /// The operation failed in the service.
    Fault(Fault),
    /// The service closed the connection.
    Closed,
    /// The stream failed.
    Io(io::Error),
    /// The service sent something the client does not understand.
    Protocol(String),
}

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fault(fault) => write!(f, "{fault}"),
            Self::Closed => f.write_str(tr!("connection.the-service-closed-the-connection")),
            Self::Io(error) => {
                f.write_str(&tr!("connection.connection-to-the-service-failed", error))
            }
            Self::Protocol(reason) => f.write_str(&tr!(
                "connection.unexpected-message-from-the-service",
                reason
            )),
        }
    }
}

impl CallError {
    /// Whether the operation needs the administrator password.
    pub fn is_protected(&self) -> bool {
        matches!(self, Self::Fault(fault) if fault.code == FaultCode::Protected)
    }
}

impl std::error::Error for CallError {}

impl From<FrameError> for CallError {
    fn from(error: FrameError) -> Self {
        match error {
            FrameError::Io(error) => Self::Io(error),
            FrameError::Truncated => Self::Closed,
            FrameError::TooLarge { .. } => Self::Protocol(error.to_string()),
        }
    }
}

/// Why the service refused or dropped a connection during the handshake.
#[derive(Debug)]
pub enum AcceptError {
    /// No handshake within [`HANDSHAKE_TIMEOUT`]; closed without answer.
    TimedOut,
    /// The first bytes are not a handshake; closed without answer.
    NotAHandshake,
    /// The client speaks another protocol version; answered and closed.
    ProtocolMismatch {
        /// Protocol version of the client.
        client_version: u32,
    },
    /// The caller could not be identified; answered and closed.
    Rejected(String),
    /// The stream failed.
    Io(io::Error),
}

impl fmt::Display for AcceptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TimedOut => f.write_str(tr!("connection.no-handshake-in-time")),
            Self::NotAHandshake => f.write_str(tr!("connection.the-client-did-not-send")),
            Self::ProtocolMismatch { client_version } => f.write_str(&tr!(
                "connection.client-uses-protocol-version-the",
                client_version,
                protocol_version = crate::PROTOCOL_VERSION
            )),
            Self::Rejected(reason) => f.write_str(&tr!("connection.caller-not-identified", reason)),
            Self::Io(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for AcceptError {}

/// Service end of the handshake.
///
/// Reads the hello of the client, then calls `identify` to find out who is
/// calling. `identify` runs after the first read, as Windows requires before
/// impersonating a pipe client. Only if both succeed is the connection
/// accepted. Returns the result of `identify` and the language of the client.
pub async fn accept<S, T, E>(
    stream: &mut S,
    identify: impl FnOnce(&S) -> Result<T, E>,
) -> Result<(T, Language), AcceptError>
where
    S: AsyncRead + AsyncWrite + Unpin,
    E: fmt::Display,
{
    let mut bytes = [0; ClientHello::LEN];
    read_hello(stream, &mut bytes).await?;
    let hello = ClientHello::decode(bytes).ok_or(AcceptError::NotAHandshake)?;
    if !crate::is_compatible(hello.version) {
        answer(stream, HandshakeStatus::ProtocolMismatch).await?;
        return Err(AcceptError::ProtocolMismatch {
            client_version: hello.version,
        });
    }
    let mut language = [0];
    read_hello(stream, &mut language).await?;
    match identify(stream) {
        Ok(caller) => {
            answer(stream, HandshakeStatus::Accepted).await?;
            Ok((caller, Language::from_byte(language[0])))
        }
        Err(error) => {
            answer(stream, HandshakeStatus::Rejected).await?;
            Err(AcceptError::Rejected(error.to_string()))
        }
    }
}

async fn read_hello<S>(stream: &mut S, bytes: &mut [u8]) -> Result<(), AcceptError>
where
    S: AsyncRead + Unpin,
{
    match timeout(HANDSHAKE_TIMEOUT, stream.read_exact(bytes)).await {
        Err(_) => Err(AcceptError::TimedOut),
        Ok(Err(error)) if error.kind() == io::ErrorKind::UnexpectedEof => {
            Err(AcceptError::NotAHandshake)
        }
        Ok(Err(error)) => Err(AcceptError::Io(error)),
        Ok(Ok(_)) => Ok(()),
    }
}

async fn answer<S>(stream: &mut S, status: HandshakeStatus) -> Result<(), AcceptError>
where
    S: AsyncWrite + Unpin,
{
    stream
        .write_all(&ServiceHello::current(status).encode())
        .await
        .map_err(AcceptError::Io)?;
    stream.flush().await.map_err(AcceptError::Io)
}

/// Carries out the operations of one connection in the service.
pub trait Handler {
    /// Carries out one request. `peer` reaches the client while the request
    /// runs.
    fn handle(&self, request: Request, peer: Peer) -> impl Future<Output = Outcome> + Send;
}

/// The client as a handler sees it while a request runs: events, callbacks
/// and the cancel signal.
#[derive(Debug, Clone)]
pub struct Peer {
    outgoing: mpsc::UnboundedSender<ServiceMessage>,
    calls: Arc<Mutex<Calls>>,
    cancel: watch::Receiver<bool>,
}

#[derive(Debug, Default)]
struct Calls {
    next_id: RequestId,
    pending: HashMap<RequestId, oneshot::Sender<CallbackOutcome>>,
    closed: bool,
}

/// Why a callback to the client failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallbackError {
    /// The client closed the connection or there is no client.
    Closed,
    /// The client answered with an error.
    Fault(Fault),
}

impl fmt::Display for CallbackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Closed => f.write_str(tr!("connection.the-client-closed-the-connection")),
            Self::Fault(fault) => write!(f, "{fault}"),
        }
    }
}

impl std::error::Error for CallbackError {}

impl Peer {
    /// A peer without client: events are dropped, callbacks fail with
    /// [`CallbackError::Closed`] and the request is never canceled.
    pub fn detached() -> Self {
        let (outgoing, _) = mpsc::unbounded_channel();
        let (_, cancel) = watch::channel(false);
        Self {
            outgoing,
            calls: Arc::new(Mutex::new(Calls {
                closed: true,
                ..Calls::default()
            })),
            cancel,
        }
    }

    /// Sends an event to the client.
    pub fn send_event(&self, event: Event) {
        let _ = self.outgoing.send(ServiceMessage::Event { event });
    }

    /// Calls back the client and waits for its answer, without time limit.
    pub async fn call(&self, request: ServiceRequest) -> Result<CallbackResponse, CallbackError> {
        let (sender, answer) = oneshot::channel();
        let id = {
            let mut calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
            if calls.closed {
                return Err(CallbackError::Closed);
            }
            calls.next_id += 1;
            let id = calls.next_id;
            calls.pending.insert(id, sender);
            id
        };
        if self
            .outgoing
            .send(ServiceMessage::Request { id, request })
            .is_err()
        {
            return Err(CallbackError::Closed);
        }
        match answer.await {
            Ok(CallbackOutcome::Ok(response)) => Ok(response),
            Ok(CallbackOutcome::Error(fault)) => Err(CallbackError::Fault(fault)),
            Err(_) => Err(CallbackError::Closed),
        }
    }

    /// Turns true when the client cancels the request or closes the
    /// connection.
    pub fn cancellation(&self) -> watch::Receiver<bool> {
        self.cancel.clone()
    }
}

/// Why the service ended a connection with an error.
#[derive(Debug)]
pub enum ServeError {
    /// Reading a frame failed or the frame was too large.
    Frame(FrameError),
    /// The client sent a message that is not part of the protocol.
    Malformed(serde_json::Error),
    /// Writing to the client failed.
    Io(io::Error),
}

impl fmt::Display for ServeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Frame(error) => write!(f, "{error}"),
            Self::Malformed(error) => f.write_str(&tr!("connection.invalid-message", error)),
            Self::Io(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for ServeError {}

/// The request a connection carries out.
struct Active<'a> {
    id: RequestId,
    cancel: watch::Sender<bool>,
    future: Pin<Box<dyn Future<Output = Outcome> + Send + 'a>>,
}

/// Answers requests until the client closes the connection.
///
/// One request runs at a time; a further request meanwhile gets the fault
/// [`FaultCode::Busy`]. Events and callbacks of the handler are written while
/// the request runs, before its response. If the client closes the
/// connection, cancels or sends a message outside the protocol, the running
/// request is canceled and still driven to its end, so that a running step
/// completes; then the connection ends, with an error in the last case.
pub async fn serve<S, H>(stream: &mut S, handler: &H) -> Result<(), ServeError>
where
    S: AsyncRead + AsyncWrite + Unpin,
    H: Handler,
{
    let (mut reader, mut writer) = tokio::io::split(stream);
    let mut frames = FrameReader::new(MAX_CLIENT_MESSAGE);
    let (outgoing, mut queue) = mpsc::unbounded_channel::<ServiceMessage>();
    let calls = Arc::new(Mutex::new(Calls::default()));
    let mut active: Option<Active<'_>> = None;
    let mut reading = true;
    let mut writing = true;
    let mut failure: Option<ServeError> = None;

    // Stops reading: cancels the running request and fails open callbacks.
    let close = |active: &Option<Active<'_>>, reading: &mut bool| {
        *reading = false;
        if let Some(active) = active {
            active.cancel.send_replace(true);
        }
        let mut calls = calls.lock().unwrap_or_else(PoisonError::into_inner);
        calls.closed = true;
        calls.pending.clear();
    };

    while reading || active.is_some() {
        let mut out = Vec::new();
        tokio::select! {
            biased;
            Some(message) = queue.recv() => out.push(message),
            outcome = async { active.as_mut().expect("guarded").future.as_mut().await },
                if active.is_some() =>
            {
                let id = active.take().expect("guarded").id;
                // Events the handler queued in its last poll go first.
                while let Ok(message) = queue.try_recv() {
                    out.push(message);
                }
                out.push(ServiceMessage::Response { id, outcome });
            }
            frame = frames.read(&mut reader), if reading => match frame {
                Ok(None) => close(&active, &mut reading),
                Err(error) => {
                    failure.get_or_insert(ServeError::Frame(error));
                    close(&active, &mut reading);
                }
                Ok(Some(content)) => match message::decode::<ClientMessage>(&content) {
                    Err(error) => {
                        failure.get_or_insert(ServeError::Malformed(error));
                        close(&active, &mut reading);
                    }
                    Ok(ClientMessage::Request { id, request }) => {
                        if let Some(running) = &active {
                            out.push(ServiceMessage::Response {
                                id,
                                outcome: Outcome::Error(Fault::new(
                                    FaultCode::Busy,
                                    tr!("connection.the-connection-is-busy-with", id = running.id),
                                )),
                            });
                        } else {
                            let (cancel, canceled) = watch::channel(false);
                            let peer = Peer {
                                outgoing: outgoing.clone(),
                                calls: Arc::clone(&calls),
                                cancel: canceled,
                            };
                            active = Some(Active {
                                id,
                                cancel,
                                future: Box::pin(handler.handle(request, peer)),
                            });
                        }
                    }
                    Ok(ClientMessage::Response { id, outcome }) => {
                        let sender = calls
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .pending
                            .remove(&id);
                        if let Some(sender) = sender {
                            let _ = sender.send(outcome);
                        }
                    }
                    Ok(ClientMessage::Cancel { id }) => {
                        if let Some(running) = active.as_ref().filter(|running| running.id == id) {
                            running.cancel.send_replace(true);
                        }
                    }
                },
            },
        }
        for message in out {
            if !writing {
                break;
            }
            if let Err(error) = frame::write_frame(&mut writer, &message::encode(&message)).await {
                writing = false;
                // After the client closed, failed writes are expected.
                if reading {
                    failure.get_or_insert(ServeError::Io(error));
                    close(&active, &mut reading);
                }
            }
        }
    }
    match failure {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::{Caller, StepContext, StepInfo, StepReport, StoreState};
    use tokio::io::{DuplexStream, duplex};

    fn caller() -> Caller {
        Caller {
            account: r"HOST\user".to_owned(),
            sid: "S-1-5-21-1".to_owned(),
            elevated: false,
            session_id: 1,
            process_id: 7,
        }
    }

    struct InfoHandler(Caller);

    impl Handler for InfoHandler {
        async fn handle(&self, request: Request, _: Peer) -> Outcome {
            match request {
                Request::GetServiceInfo => Outcome::Ok(Response::GetServiceInfo(ServiceInfo {
                    version: "test".to_owned(),
                    protocol_version: crate::PROTOCOL_VERSION,
                    caller: self.0.clone(),
                    store: StoreState::Loaded { profiles: 0 },
                    central: None,
                })),
                _ => Outcome::Error(Fault::new(FaultCode::Internal, "not in this test")),
            }
        }
    }

    struct FailingHandler;

    impl Handler for FailingHandler {
        async fn handle(&self, _: Request, _: Peer) -> Outcome {
            Outcome::Error(Fault::new(FaultCode::Unavailable, "no profiles"))
        }
    }

    /// Activates with one event, one user step and one more event; with
    /// `wait_for_cancel` it waits for the cancel signal before the report and
    /// reports whether the user step reached the client.
    struct ActivationHandler {
        wait_for_cancel: bool,
        log: Arc<Mutex<Vec<String>>>,
    }

    impl ActivationHandler {
        fn new(wait_for_cancel: bool) -> Self {
            Self {
                wait_for_cancel,
                log: Arc::default(),
            }
        }

        fn note(&self, text: String) {
            self.log.lock().unwrap().push(text);
        }
    }

    fn report(status: StepStatus) -> ActivationReport {
        ActivationReport {
            activation_id: "a1".to_owned(),
            profile_id: "p1".to_owned(),
            profile_name: "Machine 1".to_owned(),
            status,
            steps: Vec::new(),
        }
    }

    impl Handler for ActivationHandler {
        async fn handle(&self, request: Request, peer: Peer) -> Outcome {
            let Request::ActivateProfile(args) = request else {
                return Outcome::Error(Fault::new(FaultCode::Internal, "not in this test"));
            };
            peer.send_event(Event::ActivationPlanned {
                activation_id: "a1".to_owned(),
                profile_id: args.profile_id,
                profile_name: "Machine 1".to_owned(),
                steps: vec![StepInfo {
                    index: 0,
                    title: "drive".to_owned(),
                    subprofile: "LAN".to_owned(),
                    context: StepContext::User,
                    delay_seconds: 0,
                }],
            });
            if self.wait_for_cancel {
                let mut canceled = peer.cancellation();
                let _ = canceled.wait_for(|canceled| *canceled).await;
                self.note("canceled".to_owned());
            }
            let answer = peer
                .call(ServiceRequest::RunUserStep(UserStep {
                    activation_id: "a1".to_owned(),
                    index: 0,
                    title: "drive".to_owned(),
                    setting: Map::new(),
                    adapter: None,
                }))
                .await;
            self.note(format!("{answer:?}"));
            let status = match answer {
                Ok(CallbackResponse::RunUserStep(result)) => result.status,
                Err(_) => StepStatus::Canceled,
            };
            peer.send_event(Event::StepCompleted {
                activation_id: "a1".to_owned(),
                step: StepReport {
                    index: 0,
                    status,
                    message: None,
                    duration_ms: 0,
                },
            });
            Outcome::Ok(Response::ActivateProfile(report(status)))
        }
    }

    async fn write_hello(client: &mut DuplexStream, language: Language) {
        client
            .write_all(&ClientHello::current().encode())
            .await
            .unwrap();
        client.write_all(&[language as u8]).await.unwrap();
    }

    #[derive(Default)]
    struct Recorder(Vec<String>);

    impl Callbacks for Recorder {
        fn event(&mut self, event: Event) {
            let text = match event {
                Event::ActivationPlanned { steps, .. } => format!("planned {}", steps.len()),
                Event::Waiting { seconds, .. } => format!("waiting {seconds}"),
                Event::StepStarted { index, .. } => format!("started {index}"),
                Event::StepCompleted { step, .. } => format!("completed {}", step.status),
            };
            self.0.push(text);
        }

        async fn run_user_step(&mut self, step: UserStep) -> UserStepResult {
            self.0.push(format!("run {}", step.title));
            UserStepResult {
                status: StepStatus::Skipped,
                message: None,
            }
        }
    }

    async fn run_service<H: Handler>(mut stream: DuplexStream, handler: impl FnOnce(Caller) -> H) {
        let (caller, _) = accept(&mut stream, |_| Ok::<_, String>(caller()))
            .await
            .unwrap();
        serve(&mut stream, &handler(caller)).await.unwrap();
    }

    #[tokio::test]
    async fn client_gets_service_info_with_its_identity() {
        let (client, service) = duplex(1024);
        let service = tokio::spawn(run_service(service, InfoHandler));
        let mut connection = Connection::open(client).await.unwrap();
        let info = connection.service_info().await.unwrap();
        assert_eq!(info.caller, caller());
        // A second request on the same connection gets a new ID.
        assert_eq!(connection.service_info().await.unwrap(), info);
        drop(connection);
        service.await.unwrap();
    }

    #[tokio::test]
    async fn fault_reaches_the_client() {
        let (client, service) = duplex(1024);
        tokio::spawn(run_service(service, |_| FailingHandler));
        let mut connection = Connection::open(client).await.unwrap();
        match connection.service_info().await {
            Err(CallError::Fault(fault)) => assert_eq!(fault.code, FaultCode::Unavailable),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[tokio::test]
    async fn activation_reports_progress_and_runs_user_steps_in_the_client() {
        let (client, service) = duplex(1024);
        let service = tokio::spawn(run_service(service, |_| ActivationHandler::new(false)));
        let mut connection = Connection::open(client).await.unwrap();
        let mut recorder = Recorder::default();
        let report = connection
            .activate_profile("p1", &mut recorder, std::future::pending())
            .await
            .unwrap();
        assert_eq!(report.status, StepStatus::Skipped);
        assert_eq!(recorder.0, ["planned 1", "run drive", "completed skipped"]);
        // The connection stays usable.
        assert!(matches!(
            connection.service_info().await,
            Err(CallError::Fault(_))
        ));
        drop(connection);
        service.await.unwrap();
    }

    #[tokio::test]
    async fn client_without_callbacks_declines_user_steps() {
        let (client, service) = duplex(1024);
        tokio::spawn(run_service(service, |_| ActivationHandler::new(false)));
        let mut connection = Connection::open(client).await.unwrap();
        let report = connection
            .activate_profile("p1", &mut NoCallbacks, std::future::pending())
            .await
            .unwrap();
        assert_eq!(report.status, StepStatus::Warning);
    }

    #[tokio::test]
    async fn cancel_reaches_the_handler_and_the_response_follows() {
        let (client, service) = duplex(1024);
        let handler = ActivationHandler::new(true);
        let log = Arc::clone(&handler.log);
        tokio::spawn(run_service(service, move |_| handler));
        let mut connection = Connection::open(client).await.unwrap();
        let mut recorder = Recorder::default();
        let report = connection
            .activate_profile("p1", &mut recorder, std::future::ready(()))
            .await
            .unwrap();
        assert_eq!(report.status, StepStatus::Skipped);
        assert_eq!(log.lock().unwrap()[0], "canceled");
    }

    #[tokio::test]
    async fn closed_client_cancels_and_fails_callbacks() {
        let (mut client, mut service) = duplex(1024);
        let handler = ActivationHandler::new(true);
        let log = Arc::clone(&handler.log);
        let service = tokio::spawn(async move {
            accept(&mut service, |_| Ok::<_, String>(caller()))
                .await
                .unwrap();
            serve(&mut service, &handler).await
        });
        write_hello(&mut client, Language::English).await;
        let mut answer = [0; ServiceHello::LEN];
        client.read_exact(&mut answer).await.unwrap();
        let request = ClientMessage::Request {
            id: 1,
            request: Request::ActivateProfile(ActivateProfile {
                profile_id: "p1".to_owned(),
            }),
        };
        frame::write_frame(&mut client, &message::encode(&request))
            .await
            .unwrap();
        drop(client);
        service.await.unwrap().unwrap();
        assert_eq!(*log.lock().unwrap(), ["canceled", "Err(Closed)"]);
    }

    #[tokio::test]
    async fn second_request_meanwhile_is_busy() {
        let (mut client, service) = duplex(4096);
        tokio::spawn(run_service(service, |_| ActivationHandler::new(true)));
        write_hello(&mut client, Language::English).await;
        let mut answer = [0; ServiceHello::LEN];
        client.read_exact(&mut answer).await.unwrap();
        for id in [1, 2] {
            let request = ClientMessage::Request {
                id,
                request: Request::ActivateProfile(ActivateProfile {
                    profile_id: "p1".to_owned(),
                }),
            };
            frame::write_frame(&mut client, &message::encode(&request))
                .await
                .unwrap();
        }
        let mut frames = FrameReader::new(MAX_SERVICE_MESSAGE);
        let mut busy = None;
        while busy.is_none() {
            let content = frames.read(&mut client).await.unwrap().unwrap();
            if let ServiceMessage::Response {
                id: 2,
                outcome: Outcome::Error(fault),
            } = message::decode(&content).unwrap()
            {
                busy = Some(fault.code);
            }
        }
        assert_eq!(busy, Some(FaultCode::Busy));
    }

    #[tokio::test]
    async fn detached_peer_has_no_client() {
        let peer = Peer::detached();
        peer.send_event(Event::StepStarted {
            activation_id: "a".to_owned(),
            index: 0,
        });
        let answer = peer
            .call(ServiceRequest::RunUserStep(UserStep {
                activation_id: "a".to_owned(),
                index: 0,
                title: "x".to_owned(),
                setting: Map::new(),
                adapter: None,
            }))
            .await;
        assert_eq!(answer, Err(CallbackError::Closed));
        assert!(!*peer.cancellation().borrow());
    }

    #[tokio::test]
    async fn rejected_caller_is_access_denied() {
        let (client, mut service) = duplex(1024);
        let service =
            tokio::spawn(
                async move { accept(&mut service, |_| Err::<Caller, _>("anonymous")).await },
            );
        assert_eq!(
            Connection::open(client).await.unwrap_err(),
            ServiceUnavailable::AccessDenied
        );
        assert!(matches!(
            service.await.unwrap(),
            Err(AcceptError::Rejected(_))
        ));
    }

    #[tokio::test]
    async fn service_learns_the_language_of_the_client() {
        for language in Language::ALL {
            let (client, mut service) = duplex(1024);
            let (connection, accepted) = tokio::join!(
                netmorph_i18n::scope(language, Connection::open(client)),
                accept(&mut service, |_| Ok::<_, String>(())),
            );
            connection.unwrap();
            assert_eq!(accepted.unwrap(), ((), language));
        }
    }

    #[tokio::test]
    async fn other_protocol_version_is_answered_and_refused() {
        let (mut client, mut service) = duplex(1024);
        let service =
            tokio::spawn(async move { accept(&mut service, |_| Ok::<_, String>(())).await });
        let hello = ClientHello {
            version: crate::PROTOCOL_VERSION + 1,
        };
        client.write_all(&hello.encode()).await.unwrap();
        let mut answer = [0; ServiceHello::LEN];
        client.read_exact(&mut answer).await.unwrap();
        assert_eq!(
            ServiceHello::decode(answer).unwrap().status,
            HandshakeStatus::ProtocolMismatch
        );
        assert!(matches!(
            service.await.unwrap(),
            Err(AcceptError::ProtocolMismatch { .. })
        ));
    }

    #[tokio::test]
    async fn service_with_other_version_is_a_protocol_mismatch() {
        let (client, mut service) = duplex(1024);
        tokio::spawn(async move {
            let mut hello = [0; ClientHello::LEN];
            service.read_exact(&mut hello).await.unwrap();
            let answer = ServiceHello {
                version: 1,
                status: HandshakeStatus::ProtocolMismatch,
            };
            service.write_all(&answer.encode()).await.unwrap();
        });
        assert_eq!(
            Connection::open(client).await.unwrap_err(),
            ServiceUnavailable::ProtocolMismatch { service_version: 1 }
        );
    }

    #[tokio::test]
    async fn foreign_data_is_closed_without_answer() {
        let (mut client, mut service) = duplex(1024);
        client.write_all(b"GET / HTTP/1.1\r\n").await.unwrap();
        let result = accept(&mut service, |_| Ok::<_, String>(())).await;
        assert!(matches!(result, Err(AcceptError::NotAHandshake)));
        drop(service);
        let mut rest = Vec::new();
        client.read_to_end(&mut rest).await.unwrap();
        assert!(rest.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn silent_client_times_out() {
        let (_client, mut service) = duplex(1024);
        let result = accept(&mut service, |_| Ok::<_, String>(())).await;
        assert!(matches!(result, Err(AcceptError::TimedOut)));
    }

    #[tokio::test(start_paused = true)]
    async fn silent_service_does_not_respond() {
        let (client, _service) = duplex(1024);
        assert_eq!(
            Connection::open(client).await.unwrap_err(),
            ServiceUnavailable::NotResponding
        );
    }

    #[tokio::test]
    async fn unknown_operation_ends_the_connection() {
        let (mut client, mut service) = duplex(1024);
        let service = tokio::spawn(async move {
            accept(&mut service, |_| Ok::<_, String>(caller()))
                .await
                .unwrap();
            serve(&mut service, &InfoHandler(caller())).await
        });
        write_hello(&mut client, Language::English).await;
        let mut answer = [0; ServiceHello::LEN];
        client.read_exact(&mut answer).await.unwrap();
        frame::write_frame(
            &mut client,
            br#"{"type":"request","id":1,"request":{"op":"runProgram"}}"#,
        )
        .await
        .unwrap();
        assert!(matches!(
            service.await.unwrap(),
            Err(ServeError::Malformed(_))
        ));
        assert!(
            frame::read_frame(&mut client, MAX_SERVICE_MESSAGE)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn oversized_request_ends_the_connection() {
        let (mut client, mut service) = duplex(1024);
        let service = tokio::spawn(async move { serve(&mut service, &FailingHandler).await });
        let len = u32::try_from(MAX_CLIENT_MESSAGE + 1).unwrap();
        client.write_all(&len.to_le_bytes()).await.unwrap();
        assert!(matches!(
            service.await.unwrap(),
            Err(ServeError::Frame(FrameError::TooLarge { .. }))
        ));
    }
}
