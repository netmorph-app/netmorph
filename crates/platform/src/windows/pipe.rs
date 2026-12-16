// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Named pipe between the service and its clients.
//!
//! The service creates the first instance of the pipe and keeps one instance
//! waiting at all times. The access list lets SYSTEM, Administrators and
//! interactively logged-on users connect, refuses access over the network and
//! does not let users create instances of their own. The service identifies
//! each client from its connection; the client checks that the pipe belongs to
//! the service before it sends anything.

use std::io;
use std::os::windows::io::{AsRawHandle as _, IntoRawHandle as _};
use std::time::{Duration, Instant};

use netmorph_i18n::tr;
use netmorph_protocol::ServiceUnavailable;
use netmorph_protocol::message::Caller;
use tokio::net::windows::named_pipe::{NamedPipeClient, NamedPipeServer, PipeMode, ServerOptions};
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, HANDLE,
};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{
    GetTokenInformation, PSID, RevertToSelf, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    TokenUser,
};
use windows::Win32::Security::{LookupAccountSidW, SID_NAME_USE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_FLAGS_AND_ATTRIBUTES, FILE_GENERIC_READ,
    FILE_SHARE_NONE, FILE_WRITE_ATTRIBUTES, FILE_WRITE_DATA, OPEN_EXISTING,
    SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
};
use windows::Win32::System::Pipes::{
    GetNamedPipeClientProcessId, GetNamedPipeClientSessionId, GetNamedPipeServerProcessId,
    ImpersonateNamedPipeClient,
};
use windows::Win32::System::Threading::{GetCurrentThread, OpenThreadToken};
use windows::core::{PCWSTR, PWSTR};

use super::scm::{self, ServiceState};
use super::security::token_is_admin;
use super::util::{LocalString, SecurityDescriptor, io_error, owned, wide};

/// Name of the pipe of the installed service.
pub const PIPE_NAME: &str = r"\\.\pipe\netmorph";

/// Access list of the pipe:
/// - network logons (`NU`) denied,
/// - SYSTEM and Administrators full access,
/// - interactive users (`IU`) read and write, but without
///   `FILE_CREATE_PIPE_INSTANCE` (0x4), so they cannot add instances.
///
/// 0x0012019B = `FILE_GENERIC_READ | FILE_GENERIC_WRITE` without
/// `FILE_APPEND_DATA`/`FILE_CREATE_PIPE_INSTANCE`.
const PIPE_SDDL: &str = "D:P(D;;GA;;;NU)(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x0012019b;;;IU)";

/// Rights the client asks for, all within the access of interactive users.
const CLIENT_ACCESS: u32 = FILE_GENERIC_READ.0 | FILE_WRITE_DATA.0 | FILE_WRITE_ATTRIBUTES.0;

/// How long a client waits for a free instance of the pipe.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a client waits for a service that is starting or stopping.
const PENDING_TIMEOUT: Duration = Duration::from_secs(10);

/// Interval of the state queries while the service is starting.
const POLL_INTERVAL: Duration = Duration::from_millis(250);

/// Server end: holds the waiting instance of the pipe.
#[derive(Debug)]
pub struct PipeListener {
    name: String,
    waiting: NamedPipeServer,
}

impl PipeListener {
    /// Creates the first instance of the pipe.
    ///
    /// Fails with [`io::ErrorKind::AlreadyExists`] if another process holds
    /// the name.
    pub fn bind(name: &str) -> io::Result<Self> {
        let waiting = create_instance(name, true).map_err(|error| {
            if error.raw_os_error() == Some(ERROR_ACCESS_DENIED.0.cast_signed()) {
                io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    tr!("pipe.the-pipe-already-exists", name),
                )
            } else {
                error
            }
        })?;
        Ok(Self {
            name: name.to_owned(),
            waiting,
        })
    }

    /// Waits for the next client.
    ///
    /// A new waiting instance exists before the connected one is returned, so
    /// the name is never free while the service runs.
    pub async fn accept(&mut self) -> io::Result<NamedPipeServer> {
        self.waiting.connect().await?;
        let next = create_instance(&self.name, false)?;
        Ok(std::mem::replace(&mut self.waiting, next))
    }
}

fn create_instance(name: &str, first: bool) -> io::Result<NamedPipeServer> {
    let descriptor = SecurityDescriptor::from_sddl(PIPE_SDDL)?;
    let mut attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0.0,
        bInheritHandle: false.into(),
    };
    // SAFETY: attributes is a valid SECURITY_ATTRIBUTES whose descriptor
    // lives until the call returns; the pipe copies it.
    unsafe {
        ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .pipe_mode(PipeMode::Byte)
            .create_with_security_attributes_raw(name, (&raw mut attributes).cast())
    }
}

/// Identifies the client of a connected pipe.
///
/// Call it only after reading from the pipe; Windows refuses the
/// impersonation before. The service imitates the client only to take its
/// token, at identification level, and reverts at once. Account lookup and
/// group check run in the context of the service.
pub fn identify_client(pipe: &NamedPipeServer) -> io::Result<Caller> {
    let handle = HANDLE(pipe.as_raw_handle());
    // SAFETY: handle is a connected pipe that was read from.
    unsafe { ImpersonateNamedPipeClient(handle) }.map_err(io_error)?;
    let mut token = HANDLE::default();
    // SAFETY: The thread impersonates the client; the token is opened with
    // the rights of the service (open as self) and only for queries.
    let opened = unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, true, &mut token) };
    // SAFETY: RevertToSelf has no preconditions. If it fails, the thread
    // would keep acting as the client; ending the process is the only safe
    // reaction.
    if unsafe { RevertToSelf() }.is_err() {
        std::process::abort();
    }
    opened.map_err(io_error)?;
    let token = owned(token);
    let token = HANDLE(token.as_raw_handle());

    let user = token_user(token)?;
    // SAFETY: GetTokenInformation filled the buffer with a TOKEN_USER whose
    // SID points into the same buffer, which lives until the end of this
    // function.
    let sid = unsafe { user.as_ptr().cast::<TOKEN_USER>().read_unaligned() }
        .User
        .Sid;
    let sid_string = sid_to_string(sid)?;
    if sid_string == ANONYMOUS_SID {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            tr!("pipe.anonymous-client"),
        ));
    }
    let account = account_name(sid).unwrap_or_else(|_| sid_string.clone());
    let elevated = token_is_admin(Some(token))?;

    let mut session_id = 0;
    let mut process_id = 0;
    // SAFETY: handle is a connected pipe, the outputs are writable.
    unsafe { GetNamedPipeClientSessionId(handle, &mut session_id) }.map_err(io_error)?;
    // SAFETY: as above.
    unsafe { GetNamedPipeClientProcessId(handle, &mut process_id) }.map_err(io_error)?;
    Ok(Caller {
        account,
        sid: sid_string,
        elevated,
        session_id,
        process_id,
    })
}

/// SID of anonymous logons.
const ANONYMOUS_SID: &str = "S-1-5-7";

fn token_user(token: HANDLE) -> io::Result<Vec<u8>> {
    let mut len = 0;
    // SAFETY: Size query without buffer; fails with the needed length.
    let _ = unsafe { GetTokenInformation(token, TokenUser, None, 0, &mut len) };
    let mut buffer = vec![0u8; len as usize];
    // SAFETY: buffer has len writable bytes.
    unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            len,
            &mut len,
        )
    }
    .map_err(io_error)?;
    Ok(buffer)
}

fn sid_to_string(sid: PSID) -> io::Result<String> {
    let mut text = PWSTR::null();
    // SAFETY: sid is valid; text receives a LocalAlloc'd string.
    unsafe { ConvertSidToStringSidW(sid, &mut text) }.map_err(io_error)?;
    Ok(LocalString(text).to_string_lossy())
}

fn account_name(sid: PSID) -> io::Result<String> {
    let mut name = [0u16; 256];
    let mut domain = [0u16; 256];
    let mut name_len = name.len() as u32;
    let mut domain_len = domain.len() as u32;
    let mut kind = SID_NAME_USE::default();
    // SAFETY: Both buffers are writable with the given lengths in characters.
    unsafe {
        LookupAccountSidW(
            PCWSTR::null(),
            sid,
            Some(PWSTR(name.as_mut_ptr())),
            &mut name_len,
            Some(PWSTR(domain.as_mut_ptr())),
            &mut domain_len,
            &mut kind,
        )
    }
    .map_err(io_error)?;
    let name = String::from_utf16_lossy(&name[..name_len as usize]);
    let domain = String::from_utf16_lossy(&domain[..domain_len as usize]);
    Ok(if domain.is_empty() {
        name
    } else {
        format!(r"{domain}\{name}")
    })
}

/// Which process the client expects at the other end of the pipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerCheck {
    /// The installed service of this name, as the service control manager
    /// reports it.
    Service(&'static str),
    /// A given process, for tests.
    Process(u32),
}

/// Opens the pipe and checks that the expected process holds it.
///
/// For [`ServerCheck::Service`] the state of the service is checked first,
/// so that a missing or stopped service is reported as such.
pub async fn open_verified(
    name: &str,
    check: ServerCheck,
) -> Result<NamedPipeClient, ServiceUnavailable> {
    if let ServerCheck::Service(service) = check {
        wait_until_running(service).await?;
    }
    let client = open_client(name).await?;
    let server = server_process_id(&client).map_err(failed)?;
    let trusted = match check {
        ServerCheck::Process(pid) => server == pid,
        // The service may have been restarted between both queries; ask a
        // second time before refusing.
        ServerCheck::Service(service) => {
            service_pid(service)? == Some(server) || service_pid(service)? == Some(server)
        }
    };
    if trusted {
        Ok(client)
    } else {
        Err(ServiceUnavailable::Untrusted)
    }
}

fn failed(error: io::Error) -> ServiceUnavailable {
    ServiceUnavailable::Failed(error.to_string())
}

fn service_pid(service: &str) -> Result<Option<u32>, ServiceUnavailable> {
    match scm::query(service).map_err(failed)? {
        ServiceState::Running { process_id } => Ok(Some(process_id)),
        _ => Ok(None),
    }
}

async fn wait_until_running(service: &str) -> Result<(), ServiceUnavailable> {
    let deadline = Instant::now() + PENDING_TIMEOUT;
    loop {
        match scm::query(service).map_err(failed)? {
            ServiceState::Running { .. } => return Ok(()),
            ServiceState::NotInstalled => return Err(ServiceUnavailable::NotInstalled),
            ServiceState::Stopped => return Err(ServiceUnavailable::Stopped),
            ServiceState::Pending if Instant::now() < deadline => {
                tokio::time::sleep(POLL_INTERVAL).await;
            }
            ServiceState::Pending => return Err(ServiceUnavailable::Pending),
        }
    }
}

async fn open_client(name: &str) -> Result<NamedPipeClient, ServiceUnavailable> {
    let deadline = Instant::now() + BUSY_TIMEOUT;
    loop {
        match try_open(name) {
            Ok(client) => return Ok(client),
            Err(error) => match error.raw_os_error().map(|code| code.cast_unsigned()) {
                Some(code) if code == ERROR_PIPE_BUSY.0 && Instant::now() < deadline => {
                    tokio::time::sleep(POLL_INTERVAL / 5).await;
                }
                Some(code) if code == ERROR_PIPE_BUSY.0 || code == ERROR_FILE_NOT_FOUND.0 => {
                    return Err(ServiceUnavailable::NotResponding);
                }
                Some(code) if code == ERROR_ACCESS_DENIED.0 => {
                    return Err(ServiceUnavailable::AccessDenied);
                }
                _ => return Err(failed(error)),
            },
        }
    }
}

fn try_open(name: &str) -> io::Result<NamedPipeClient> {
    let name = wide(name);
    // Identification level: the service can read the token of the client but
    // cannot act in its name.
    let flags = FILE_FLAGS_AND_ATTRIBUTES(
        FILE_FLAG_OVERLAPPED.0 | SECURITY_SQOS_PRESENT.0 | SECURITY_IDENTIFICATION.0,
    );
    // SAFETY: name is a NUL-terminated string that outlives the call.
    let handle = unsafe {
        CreateFileW(
            PCWSTR(name.as_ptr()),
            CLIENT_ACCESS,
            FILE_SHARE_NONE,
            None,
            OPEN_EXISTING,
            flags,
            None,
        )
    }
    .map_err(io_error)?;
    let handle = owned(handle);
    // SAFETY: handle is a pipe opened for overlapped I/O and owned here; the
    // client takes it over.
    unsafe { NamedPipeClient::from_raw_handle(handle.into_raw_handle()) }
}

fn server_process_id(client: &NamedPipeClient) -> io::Result<u32> {
    let mut pid = 0;
    // SAFETY: the handle is an open pipe client, pid is writable.
    unsafe { GetNamedPipeServerProcessId(HANDLE(client.as_raw_handle()), &mut pid) }
        .map_err(io_error)?;
    Ok(pid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use netmorph_protocol::connection::{self, Connection, Handler, Peer};
    use netmorph_protocol::message::{
        Fault, FaultCode, Outcome, Request, Response, ServiceInfo, StoreState,
    };

    fn unique_name(test: &str) -> String {
        format!(
            r"\\.\pipe\netmorph-test-{test}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )
    }

    struct Info(Caller);

    impl Handler for Info {
        async fn handle(&self, request: Request, _: Peer) -> Outcome {
            match request {
                Request::GetServiceInfo => Outcome::Ok(Response::GetServiceInfo(ServiceInfo {
                    version: "test".to_owned(),
                    protocol_version: netmorph_protocol::PROTOCOL_VERSION,
                    caller: self.0.clone(),
                    store: StoreState::Loaded { profiles: 0 },
                    central: None,
                })),
                _ => Outcome::Error(Fault::new(FaultCode::Internal, "not in this test")),
            }
        }
    }

    async fn serve_one(mut listener: PipeListener) {
        let mut pipe = listener.accept().await.unwrap();
        let (caller, _) = connection::accept(&mut pipe, identify_client)
            .await
            .unwrap();
        connection::serve(&mut pipe, &Info(caller)).await.unwrap();
    }

    #[tokio::test]
    async fn service_identifies_the_client() {
        let name = unique_name("identify");
        let listener = PipeListener::bind(&name).unwrap();
        let server = tokio::spawn(serve_one(listener));

        let stream = open_verified(&name, ServerCheck::Process(std::process::id()))
            .await
            .unwrap();
        let mut connection = Connection::open(stream).await.unwrap();
        let info = connection.service_info().await.unwrap();
        assert_eq!(info.caller.process_id, std::process::id());
        assert!(info.caller.sid.starts_with("S-1-5-"));
        assert!(
            info.caller.account.contains('\\'),
            "{}",
            info.caller.account
        );
        assert_eq!(
            info.caller.elevated,
            super::super::security::is_elevated_admin().unwrap()
        );
        drop(connection);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn pipe_of_another_process_is_untrusted() {
        let name = unique_name("untrusted");
        let _listener = PipeListener::bind(&name).unwrap();
        let result = open_verified(&name, ServerCheck::Process(std::process::id() + 1)).await;
        assert_eq!(result.unwrap_err(), ServiceUnavailable::Untrusted);
    }

    #[tokio::test]
    async fn second_listener_on_the_same_name_fails() {
        let name = unique_name("twice");
        let _first = PipeListener::bind(&name).unwrap();
        let error = PipeListener::bind(&name).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    }

    #[tokio::test]
    async fn missing_pipe_does_not_respond() {
        let name = unique_name("missing");
        let result = open_verified(&name, ServerCheck::Process(std::process::id())).await;
        assert_eq!(result.unwrap_err(), ServiceUnavailable::NotResponding);
    }

    #[tokio::test]
    async fn listener_keeps_an_instance_while_serving() {
        let name = unique_name("instances");
        let mut listener = PipeListener::bind(&name).unwrap();
        let first = open_verified(&name, ServerCheck::Process(std::process::id()));
        let (connected, first) = tokio::join!(listener.accept(), first);
        let (_connected, _first) = (connected.unwrap(), first.unwrap());
        // The name stays taken and a second client can connect at once.
        assert_eq!(
            PipeListener::bind(&name).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        open_verified(&name, ServerCheck::Process(std::process::id()))
            .await
            .unwrap();
    }

    #[test]
    fn missing_service_is_not_installed() {
        let result = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(open_verified(
                &unique_name("scm"),
                ServerCheck::Service("netmorph-test-not-installed"),
            ));
        assert_eq!(result.unwrap_err(), ServiceUnavailable::NotInstalled);
    }
}
