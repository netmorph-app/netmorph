// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Pipe server of the service.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use std::{fmt, io};

use netmorph_core::automation::Engine;
use netmorph_core::log::{Level, LogEntry, Logger};
use netmorph_i18n::tr;
use netmorph_platform::pipe::{self, PipeListener};
use netmorph_platform::security;
use netmorph_protocol::connection;
use tokio::net::windows::named_pipe::NamedPipeServer;
use tokio::sync::{Semaphore, watch};

use crate::automation::{self, SystemProbe};
use crate::central::{self, PolicySource};
use crate::handler::{ConnectionHandler, Shared};
use crate::prelogon::PreLogon;
use crate::updates;

/// Most connections served at the same time. Further clients wait until one
/// ends, and give up after the handshake timeout.
pub const MAX_CONNECTIONS: usize = 16;

/// How long a stop waits for a running activation to finish its step.
const STOP_WAIT: Duration = Duration::from_secs(15);

/// `ERROR_ALREADY_EXISTS`, exit code when another process holds the pipe.
const ERROR_ALREADY_EXISTS: u32 = 183;

/// Why the service ended with an error.
#[derive(Debug)]
pub enum RunError {
    /// The async runtime could not be created.
    Runtime(io::Error),
    /// Another process holds the name of the pipe.
    PipeInUse(io::Error),
    /// Creating a pipe instance or waiting for a client failed.
    Pipe(io::Error),
}

impl RunError {
    /// Win32 error code reported to the service control manager.
    pub fn exit_code(&self) -> u32 {
        match self {
            Self::PipeInUse(_) => ERROR_ALREADY_EXISTS,
            Self::Runtime(error) | Self::Pipe(error) => error
                .raw_os_error()
                .and_then(|code| u32::try_from(code).ok())
                .filter(|&code| code != 0)
                .unwrap_or(1),
        }
    }
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Runtime(error) => f.write_str(&tr!("service.cannot-create-the-runtime", error)),
            Self::PipeInUse(error) => write!(f, "{error}"),
            Self::Pipe(error) => f.write_str(&tr!("service.pipe-failed", error)),
        }
    }
}

/// Category of the log entries of the service itself.
const SERVICE: &str = "service";

/// Category of the log entries about connections.
const CONNECTION: &str = "connection";

/// Runs the service until `stop` turns true.
///
/// Takes the pipe name first, so that a second copy fails before it touches
/// the data folder, then secures the data folder, opens the log in it and
/// loads the profiles. `on_ready` runs once clients can connect. On return
/// the log is written and closed.
pub async fn run(
    stop: watch::Receiver<bool>,
    logger: Logger,
    on_ready: impl FnOnce(),
) -> Result<(), RunError> {
    let result = run_logged(stop, &logger, on_ready).await;
    match &result {
        Ok(()) => logger.info(SERVICE, tr!("service.service-stopped")),
        Err(error) => logger.error(SERVICE, tr!("service.service-ended", error)),
    }
    logger.close();
    result
}

async fn run_logged(
    stop: watch::Receiver<bool>,
    logger: &Logger,
    on_ready: impl FnOnce(),
) -> Result<(), RunError> {
    let listener = PipeListener::bind(pipe::PIPE_NAME).map_err(|error| {
        if error.kind() == io::ErrorKind::AlreadyExists {
            RunError::PipeInUse(error)
        } else {
            RunError::Pipe(error)
        }
    })?;
    let shared = Arc::new(Shared::open(prepare_data_dir(logger), logger.clone()));
    logger.log(
        LogEntry::new(
            Level::Info,
            SERVICE,
            tr!("service.service-ready", version = netmorph_core::VERSION),
        )
        .field("pipe", pipe::PIPE_NAME)
        .field("protocol", netmorph_protocol::PROTOCOL_VERSION),
    );
    on_ready();
    let before_sign_in = tokio::spawn(automation::run(
        Arc::clone(&shared),
        stop.clone(),
        Arc::new(SystemProbe),
        automation::Timing::default(),
        PreLogon::new(Engine::default()),
    ));
    let central_profiles = tokio::spawn(central::run(
        Arc::clone(&shared),
        stop.clone(),
        Arc::new(PolicySource),
        central::Timing::default(),
    ));
    // Clients can connect now, so the app started again finds the service.
    shared.updates().finish(logger);
    let update_checks = tokio::spawn(updates::run(
        Arc::clone(&shared),
        stop.clone(),
        updates::Timing::default(),
    ));
    let result = serve(listener, Arc::clone(&shared), stop).await;
    if !shared.stop_activation(STOP_WAIT).await {
        logger.warning(
            SERVICE,
            tr!(
                "service.the-running-activation-did-not",
                seconds = STOP_WAIT.as_secs()
            ),
        );
    }
    // Only now: an activation before sign-in runs inside this task and ends
    // like any other, after its running step. The task is ended here also
    // when the pipe failed and nobody sent the stop signal.
    before_sign_in.abort();
    central_profiles.abort();
    update_checks.abort();
    result
}

fn prepare_data_dir(logger: &Logger) -> io::Result<PathBuf> {
    let dir = netmorph_platform::data_dir()?;
    let secured = security::secure_data_dir(&dir).inspect_err(|error| {
        logger.error(
            SERVICE,
            tr!(
                "service.cannot-secure-the-data-folder",
                dir = dir.display(),
                error
            ),
        );
    })?;
    for path in secured.removed {
        logger.warning(
            SERVICE,
            tr!(
                "service.removed-from-the-data-folder",
                path = path.display()
            ),
        );
    }
    Ok(dir)
}

/// Accepts clients until `stop` turns true or the sender is gone.
pub async fn serve(
    mut listener: PipeListener,
    shared: Arc<Shared>,
    mut stop: watch::Receiver<bool>,
) -> Result<(), RunError> {
    let limit = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    loop {
        if *stop.borrow() {
            return Ok(());
        }
        let permit = tokio::select! {
            _ = stop.changed() => return Ok(()),
            permit = Arc::clone(&limit).acquire_owned() => {
                permit.expect("the semaphore is never closed")
            }
        };
        let pipe = tokio::select! {
            _ = stop.changed() => return Ok(()),
            pipe = listener.accept() => pipe.map_err(RunError::Pipe)?,
        };
        let shared = Arc::clone(&shared);
        tokio::spawn(async move {
            let _permit = permit;
            handle_connection(pipe, shared).await;
        });
    }
}

async fn handle_connection(mut pipe: NamedPipeServer, shared: Arc<Shared>) {
    let logger = shared.logger().clone();
    let (caller, language) = match connection::accept(&mut pipe, pipe::identify_client).await {
        Ok(accepted) => accepted,
        Err(error) => {
            logger.warning(CONNECTION, tr!("service.connection-refused", error));
            return;
        }
    };
    logger.log(
        LogEntry::new(Level::Debug, CONNECTION, tr!("service.client-connected"))
            .field("caller", caller.account.as_str())
            .field("process", caller.process_id)
            .field("session", caller.session_id)
            .field("elevated", caller.elevated),
    );
    let account = caller.account.clone();
    let handler = ConnectionHandler::new(caller, shared);
    // Answers and log entries about requests are in the language of the client.
    let served = netmorph_i18n::scope(language, connection::serve(&mut pipe, &handler)).await;
    if let Err(error) = served {
        logger.log(
            LogEntry::new(
                Level::Warning,
                CONNECTION,
                tr!("service.connection-closed", error),
            )
            .field("caller", account),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use netmorph_platform::pipe::ServerCheck;
    use netmorph_protocol::connection::Connection;
    use netmorph_protocol::message::StoreState;

    fn unique_name(test: &str) -> String {
        format!(
            r"\\.\pipe\netmorph-service-test-{test}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )
    }

    #[tokio::test]
    async fn clients_get_service_info_until_stop() {
        let name = unique_name("info");
        let dir = tempfile::tempdir().unwrap();
        let shared = Arc::new(Shared::open(Ok(dir.path().to_owned()), Logger::new(false)));
        let listener = PipeListener::bind(&name).unwrap();
        let (stop, stopped) = watch::channel(false);
        let server = tokio::spawn(serve(listener, shared, stopped));

        for _ in 0..2 {
            let stream = pipe::open_verified(&name, ServerCheck::Process(std::process::id()))
                .await
                .unwrap();
            let mut connection = Connection::open(stream).await.unwrap();
            let info = connection.service_info().await.unwrap();
            assert_eq!(info.store, StoreState::Loaded { profiles: 0 });
            assert_eq!(info.caller.process_id, std::process::id());
        }

        stop.send(true).unwrap();
        server.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn a_client_is_answered_in_its_language() {
        use netmorph_i18n::{Language, scope};
        use netmorph_protocol::connection::{CallError, NoCallbacks};

        let name = unique_name("language");
        let dir = tempfile::tempdir().unwrap();
        let shared = Arc::new(Shared::open(Ok(dir.path().to_owned()), Logger::new(false)));
        let listener = PipeListener::bind(&name).unwrap();
        let (stop, stopped) = watch::channel(false);
        let server = tokio::spawn(serve(listener, shared, stopped));

        let id = "3c4d5e6f-0000-4000-8000-000000000001";
        for (language, text) in [
            (Language::German, "kein Profil mit ID"),
            (Language::English, "no profile with ID"),
        ] {
            let stream = pipe::open_verified(&name, ServerCheck::Process(std::process::id()))
                .await
                .unwrap();
            let mut connection = scope(language, Connection::open(stream)).await.unwrap();
            let result = connection
                .activate_profile(id, &mut NoCallbacks, std::future::pending())
                .await;
            match result {
                Err(CallError::Fault(fault)) => {
                    assert!(fault.message.contains(text), "{}", fault.message);
                }
                other => panic!("unexpected {other:?}"),
            }
        }

        stop.send(true).unwrap();
        server.await.unwrap().unwrap();
    }

    #[test]
    fn pipe_in_use_reports_already_exists() {
        let error = RunError::PipeInUse(io::Error::from(io::ErrorKind::AlreadyExists));
        assert_eq!(error.exit_code(), 183);
        let error = RunError::Pipe(io::Error::from_raw_os_error(5));
        assert_eq!(error.exit_code(), 5);
        let error = RunError::Pipe(io::Error::other("x"));
        assert_eq!(error.exit_code(), 1);
    }
}
