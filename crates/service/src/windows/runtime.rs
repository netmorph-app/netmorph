// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The service as the service control manager runs it, or in the console.

use std::ffi::OsString;
use std::process::ExitCode;
use std::time::Duration;

use netmorph_core::log::Logger;
use netmorph_i18n::tr;
use netmorph_protocol::SERVICE_NAME;
use tokio::sync::watch;
use windows_service::service::{
    ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::{define_windows_service, service_dispatcher};

use super::server::{self, RunError};
use crate::exit;

/// `ERROR_FAILED_SERVICE_CONTROLLER_CONNECT`: not started as a service.
const ERROR_FAILED_SERVICE_CONTROLLER_CONNECT: i32 = 1063;

define_windows_service!(ffi_service_main, service_main);

/// Runs the service; outside the service control manager in the console.
pub fn run() -> ExitCode {
    match service_dispatcher::start(SERVICE_NAME, ffi_service_main) {
        Ok(()) => ExitCode::SUCCESS,
        Err(windows_service::Error::Winapi(error))
            if error.raw_os_error() == Some(ERROR_FAILED_SERVICE_CONTROLLER_CONNECT) =>
        {
            console()
        }
        Err(error) => {
            eprintln!(
                "netmorph-service: {}",
                tr!("service.cannot-start-the-service-dispatcher", error)
            );
            ExitCode::from(exit::FAILURE)
        }
    }
}

fn runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
}

fn console() -> ExitCode {
    eprintln!(
        "netmorph-service: {}",
        tr!("service.not-started-by-the-service")
    );
    let result = runtime().map_err(RunError::Runtime).and_then(|runtime| {
        runtime.block_on(async {
            let (stop, stopped) = watch::channel(false);
            tokio::spawn(async move {
                let _ = tokio::signal::ctrl_c().await;
                let _ = stop.send(true);
            });
            server::run(stopped, Logger::new(true), || {
                eprintln!(
                    "netmorph-service: {}",
                    tr!(
                        "service.ready-on",
                        pipe_name = netmorph_platform::pipe::PIPE_NAME
                    )
                );
            })
            .await
        })
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("netmorph-service: {error}");
            ExitCode::from(u8::try_from(error.exit_code()).unwrap_or(exit::FAILURE))
        }
    }
}

fn service_main(_arguments: Vec<OsString>) {
    // Errors can only be reported to the service control manager, which
    // run_service does through the exit code.
    let _ = run_service();
}

fn status(state: ServiceState, exit_code: ServiceExitCode, wait_hint: Duration) -> ServiceStatus {
    ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: if state == ServiceState::Running {
            ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN
        } else {
            ServiceControlAccept::empty()
        },
        exit_code,
        checkpoint: 0,
        wait_hint,
        process_id: None,
    }
}

fn run_service() -> windows_service::Result<()> {
    let (stop, stopped) = watch::channel(false);
    let handler = move |control| match control {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            let _ = stop.send(true);
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    };
    let handle = service_control_handler::register(SERVICE_NAME, handler)?;
    handle.set_service_status(status(
        ServiceState::StartPending,
        ServiceExitCode::Win32(0),
        Duration::from_secs(10),
    ))?;

    let result = runtime().map_err(RunError::Runtime).and_then(|runtime| {
        runtime.block_on(server::run(stopped, Logger::new(false), || {
            let _ = handle.set_service_status(status(
                ServiceState::Running,
                ServiceExitCode::Win32(0),
                Duration::ZERO,
            ));
        }))
    });
    let exit_code = match result {
        Ok(()) => ServiceExitCode::Win32(0),
        Err(error) => ServiceExitCode::Win32(error.exit_code()),
    };
    handle.set_service_status(status(ServiceState::Stopped, exit_code, Duration::ZERO))
}
