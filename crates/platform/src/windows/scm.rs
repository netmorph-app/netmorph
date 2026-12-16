// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Service control manager: state, installation, start and stop.

use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use netmorph_i18n::tr;
use windows_service::service::{
    ServiceAccess, ServiceAction, ServiceActionType, ServiceErrorControl, ServiceFailureActions,
    ServiceFailureResetPeriod, ServiceInfo, ServiceStartType, ServiceState as ScmState,
    ServiceType,
};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

/// `ERROR_SERVICE_DOES_NOT_EXIST`
const ERROR_SERVICE_DOES_NOT_EXIST: i32 = 1060;
/// `ERROR_SERVICE_NOT_ACTIVE`
const ERROR_SERVICE_NOT_ACTIVE: i32 = 1062;
/// `ERROR_SERVICE_ALREADY_RUNNING`
const ERROR_SERVICE_ALREADY_RUNNING: i32 = 1056;

/// Interval of the state queries while waiting.
const POLL_INTERVAL: Duration = Duration::from_millis(250);

/// State of a service as clients need it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceState {
    /// No service of that name.
    NotInstalled,
    /// Installed and stopped.
    Stopped,
    /// Starting, stopping, pausing or paused.
    Pending,
    /// Running in the given process.
    Running {
        /// Process of the service.
        process_id: u32,
    },
}

/// What [`install`] sets up.
#[derive(Debug, Clone)]
pub struct InstallConfig {
    /// Name of the service.
    pub name: String,
    /// Name shown in the services console.
    pub display_name: String,
    /// Description shown in the services console.
    pub description: String,
    /// Program of the service, started without arguments.
    pub executable: PathBuf,
}

fn to_io(error: windows_service::Error) -> io::Error {
    match error {
        windows_service::Error::Winapi(error) => error,
        other => io::Error::other(other),
    }
}

fn is_code(error: &io::Error, code: i32) -> bool {
    error.raw_os_error() == Some(code)
}

/// State of the service `name`. Needs no administrator rights.
pub fn query(name: &str) -> io::Result<ServiceState> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .map_err(to_io)?;
    let service = match manager.open_service(name, ServiceAccess::QUERY_STATUS) {
        Ok(service) => service,
        Err(error) => {
            let error = to_io(error);
            return if is_code(&error, ERROR_SERVICE_DOES_NOT_EXIST) {
                Ok(ServiceState::NotInstalled)
            } else {
                Err(error)
            };
        }
    };
    let status = service.query_status().map_err(to_io)?;
    Ok(match status.current_state {
        ScmState::Stopped => ServiceState::Stopped,
        ScmState::Running => match status.process_id {
            Some(process_id) => ServiceState::Running { process_id },
            None => ServiceState::Pending,
        },
        _ => ServiceState::Pending,
    })
}

/// Program of the installed service, from its configuration. Needs no
/// administrator rights; only administrators can change the configuration.
pub fn executable(name: &str) -> io::Result<PathBuf> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .map_err(to_io)?;
    let service = manager
        .open_service(name, ServiceAccess::QUERY_CONFIG)
        .map_err(to_io)?;
    let command = service.query_config().map_err(to_io)?.executable_path;
    Ok(program_of(&command.to_string_lossy()))
}

/// Program of a service command line: the quoted part, or everything.
fn program_of(command: &str) -> PathBuf {
    match command.strip_prefix('"') {
        Some(rest) => PathBuf::from(rest.split('"').next().unwrap_or(rest)),
        None => PathBuf::from(command),
    }
}

/// Installs the service, or updates the configuration of an installed one,
/// and starts it. A running service is stopped before the update.
///
/// Configuration: own process, LocalSystem, automatic start, restart after
/// failure after 5 s, 30 s and 60 s, failure count reset after one day, also
/// when the service ends with an error code of its own.
pub fn install(config: &InstallConfig, timeout: Duration) -> io::Result<()> {
    let manager = ServiceManager::local_computer(
        None::<&str>,
        ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE,
    )
    .map_err(to_io)?;
    let info = ServiceInfo {
        name: OsString::from(&config.name),
        display_name: OsString::from(&config.display_name),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: config.executable.clone(),
        launch_arguments: Vec::new(),
        dependencies: Vec::new(),
        account_name: None,
        account_password: None,
    };
    let access = ServiceAccess::QUERY_STATUS
        | ServiceAccess::QUERY_CONFIG
        | ServiceAccess::CHANGE_CONFIG
        | ServiceAccess::START
        | ServiceAccess::STOP;
    let service = match manager.open_service(&config.name, access) {
        Ok(service) => {
            stop_and_wait(&service, timeout)?;
            service.change_config(&info).map_err(to_io)?;
            service
        }
        Err(error) => {
            let error = to_io(error);
            if !is_code(&error, ERROR_SERVICE_DOES_NOT_EXIST) {
                return Err(error);
            }
            manager.create_service(&info, access).map_err(to_io)?
        }
    };
    service
        .set_description(&config.description)
        .map_err(to_io)?;
    let restart = |seconds| ServiceAction {
        action_type: ServiceActionType::Restart,
        delay: Duration::from_secs(seconds),
    };
    service
        .update_failure_actions(ServiceFailureActions {
            reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(24 * 60 * 60)),
            reboot_msg: None,
            command: None,
            actions: Some(vec![restart(5), restart(30), restart(60)]),
        })
        .map_err(to_io)?;
    service
        .set_failure_actions_on_non_crash_failures(true)
        .map_err(to_io)?;
    start_and_wait(&service, timeout)
}

/// Stops and removes the service. Succeeds if it is not installed.
pub fn uninstall(name: &str, timeout: Duration) -> io::Result<()> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .map_err(to_io)?;
    let access = ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::DELETE;
    let service = match manager.open_service(name, access) {
        Ok(service) => service,
        Err(error) => {
            let error = to_io(error);
            return if is_code(&error, ERROR_SERVICE_DOES_NOT_EXIST) {
                Ok(())
            } else {
                Err(error)
            };
        }
    };
    stop_and_wait(&service, timeout)?;
    service.delete().map_err(to_io)
}

/// Starts the service and waits until it runs.
pub fn start(name: &str, timeout: Duration) -> io::Result<()> {
    let service = open(name, ServiceAccess::QUERY_STATUS | ServiceAccess::START)?;
    start_and_wait(&service, timeout)
}

/// Stops the service and waits until it has stopped.
pub fn stop(name: &str, timeout: Duration) -> io::Result<()> {
    let service = open(name, ServiceAccess::QUERY_STATUS | ServiceAccess::STOP)?;
    stop_and_wait(&service, timeout)
}

fn open(name: &str, access: ServiceAccess) -> io::Result<windows_service::service::Service> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .map_err(to_io)?;
    manager.open_service(name, access).map_err(|error| {
        let error = to_io(error);
        if is_code(&error, ERROR_SERVICE_DOES_NOT_EXIST) {
            io::Error::new(
                io::ErrorKind::NotFound,
                tr!("scm.the-service-is-not-installed", name),
            )
        } else {
            error
        }
    })
}

fn start_and_wait(
    service: &windows_service::service::Service,
    timeout: Duration,
) -> io::Result<()> {
    if let Err(error) = service.start::<&str>(&[]) {
        let error = to_io(error);
        if !is_code(&error, ERROR_SERVICE_ALREADY_RUNNING) {
            return Err(error);
        }
    }
    wait_for(service, ScmState::Running, timeout)
}

fn stop_and_wait(service: &windows_service::service::Service, timeout: Duration) -> io::Result<()> {
    let state = service.query_status().map_err(to_io)?.current_state;
    if state == ScmState::Stopped {
        return Ok(());
    }
    if state != ScmState::StopPending
        && let Err(error) = service.stop()
    {
        let error = to_io(error);
        if !is_code(&error, ERROR_SERVICE_NOT_ACTIVE) {
            return Err(error);
        }
    }
    wait_for(service, ScmState::Stopped, timeout)
}

fn wait_for(
    service: &windows_service::service::Service,
    target: ScmState,
    timeout: Duration,
) -> io::Result<()> {
    let deadline = Instant::now() + timeout;
    loop {
        let state = service.query_status().map_err(to_io)?.current_state;
        if state == target {
            return Ok(());
        }
        // A service that ends right after its start never reaches Running.
        if target == ScmState::Running && state == ScmState::Stopped {
            return Err(io::Error::other(tr!("scm.the-service-stopped-right-after")));
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                tr!(
                    "scm.the-service-did-not-reach",
                    target = format_args!("{:?}", target),
                    timeout = timeout.as_secs()
                ),
            ));
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_service_is_not_installed() {
        assert_eq!(
            query("netmorph-test-not-installed").unwrap(),
            ServiceState::NotInstalled
        );
    }

    #[test]
    fn system_service_is_running_with_a_process() {
        // The RPC endpoint mapper runs on every Windows system.
        assert!(matches!(
            query("RpcEptMapper").unwrap(),
            ServiceState::Running { process_id } if process_id != 0
        ));
    }

    #[test]
    fn program_is_taken_from_the_command_line() {
        assert_eq!(
            program_of(r#""C:\Program Files\netmorph\netmorph-service.exe""#),
            PathBuf::from(r"C:\Program Files\netmorph\netmorph-service.exe")
        );
        assert_eq!(
            program_of(r#""C:\Program Files\x.exe" --flag"#),
            PathBuf::from(r"C:\Program Files\x.exe")
        );
        assert_eq!(
            program_of(r"C:\Windows\x.exe"),
            PathBuf::from(r"C:\Windows\x.exe")
        );
    }
}
