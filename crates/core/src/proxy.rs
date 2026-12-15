// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Settings `proxy` and `winhttp-proxy`: the proxy of the user session and
//! the proxy of WinHTTP for the computer.
//!
//! Windows keeps the proxy of a user in three parts that can be on
//! together: automatic detection, a setup script and a proxy server with
//! its exceptions. None of them is a direct connection. WinHTTP, which
//! services use, keeps its own proxy for the computer: a server with
//! exceptions or none.
//!
//! - [`ProxySetting`] and [`WinhttpProxySetting`] describe the wanted
//!   state, their `validate` finds errors.
//! - [`apply`] and [`apply_winhttp`] compare and change through a
//!   [`ProxySession`] or a [`ComputerProxy`], which `netmorph-platform`
//!   implements.
//!
//! Design: `docs/workplace.md#setting-proxy`.

use serde::{Deserialize, Serialize};

use crate::activation::StepOutcome;
use crate::setting::SettingIssue;

/// Entry of the exceptions of Windows that stands for all names without a
/// dot. In a setting it is the property `bypassLocal`.
pub const LOCAL: &str = "<local>";

/// Protocols a proxy server can be named for, as in `http=proxy:8080`.
const PROTOCOLS: [&str; 4] = ["http", "https", "ftp", "socks"];

/// Longest address of a setup script Windows takes.
const MAX_SCRIPT_LENGTH: usize = 2083;

/// The setting kind `proxy`: the proxy of the user session. In the file,
/// with every part or as a direct connection:
///
/// ```json
/// { "kind": "proxy", "autoDetect": true, "script": "http://proxy.example/proxy.pac",
///   "server": "proxy.example:8080", "exceptions": ["*.plant.example", "10.*"],
///   "bypassLocal": true, "apply": true }
/// { "kind": "proxy", "apply": true }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProxySetting {
    /// Whether Windows looks for the proxy itself (WPAD).
    #[serde(default, skip_serializing_if = "is_false")]
    pub auto_detect: bool,
    /// Address of a setup script (PAC file); empty for none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub script: String,
    /// Proxy server as Windows writes it: `proxy.example:8080`, or one per
    /// protocol as in `http=proxy.example:8080;https=secure.example:8443`.
    /// Empty for none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub server: String,
    /// Addresses that are reached without the proxy server, e.g.
    /// `*.plant.example` or `10.*`. Used only with a server.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exceptions: Vec<String>,
    /// Whether names without a dot are reached without the proxy server.
    /// Used only with a server.
    #[serde(default, skip_serializing_if = "is_false")]
    pub bypass_local: bool,
}

/// The setting kind `winhttp-proxy`: the proxy of WinHTTP for the
/// computer. In the file, with a server or as a direct connection:
///
/// ```json
/// { "kind": "winhttp-proxy", "server": "proxy.example:8080",
///   "exceptions": ["*.plant.example"], "bypassLocal": true, "apply": true }
/// { "kind": "winhttp-proxy", "apply": true }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WinhttpProxySetting {
    /// Proxy server as in [`ProxySetting::server`]; empty for none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub server: String,
    /// Addresses that are reached without the proxy server.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exceptions: Vec<String>,
    /// Whether names without a dot are reached without the proxy server.
    #[serde(default, skip_serializing_if = "is_false")]
    pub bypass_local: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl ProxySetting {
    /// A setting with a proxy server only.
    pub fn server(server: impl Into<String>) -> Self {
        Self {
            server: server.into(),
            ..Self::default()
        }
    }

    /// The setting as it is compared and written: without spaces around
    /// its texts, and without exceptions if there is no server.
    #[must_use]
    pub fn normalized(&self) -> Self {
        let (server, exceptions, bypass_local) =
            normalized_server(&self.server, &self.exceptions, self.bypass_local);
        Self {
            auto_detect: self.auto_detect,
            script: self.script.trim().to_owned(),
            server,
            exceptions,
            bypass_local,
        }
    }

    /// Whether the setting is a direct connection.
    pub fn is_direct(&self) -> bool {
        !self.auto_detect && self.script.trim().is_empty() && self.server.trim().is_empty()
    }

    /// Whether both settings mean the same proxy. Windows ignores the case
    /// of servers and exceptions.
    pub fn same(&self, other: &Self) -> bool {
        let (left, right) = (self.normalized(), other.normalized());
        left.auto_detect == right.auto_detect
            && left.script == right.script
            && same_server(
                (&left.server, &left.exceptions, left.bypass_local),
                (&right.server, &right.exceptions, right.bypass_local),
            )
    }

    /// The parts in a line, e.g. `automatic detection, server
    /// proxy.example:8080 with 2 exceptions` or `direct connection`.
    pub fn summary(&self) -> String {
        let setting = self.normalized();
        let mut parts: Vec<String> = Vec::new();
        if setting.auto_detect {
            parts.push("automatic detection".to_owned());
        }
        if !setting.script.is_empty() {
            parts.push(format!("script {}", setting.script));
        }
        if !setting.server.is_empty() {
            parts.push(server_summary(
                &setting.server,
                &setting.exceptions,
                setting.bypass_local,
            ));
        }
        if parts.is_empty() {
            "direct connection".to_owned()
        } else {
            parts.join(", ")
        }
    }

    /// Title of the step, e.g. `Proxy: server proxy.example:8080`.
    pub fn describe(&self) -> String {
        format!("Proxy: {}", self.summary())
    }

    /// Errors and warnings of the setting.
    pub fn validate(&self) -> Vec<SettingIssue> {
        let mut issues = Vec::new();
        let script = self.script.trim();
        if script.chars().any(|c| c.is_control() || c.is_whitespace()) {
            issues.push(SettingIssue::error(
                "the address of the setup script contains a space or control character",
            ));
        } else if script.len() > MAX_SCRIPT_LENGTH {
            issues.push(SettingIssue::error(format!(
                "the address of the setup script is longer than {MAX_SCRIPT_LENGTH} characters"
            )));
        } else if has_password(script) {
            issues.push(SettingIssue::warning(
                "the address of the setup script contains a password, which every user of the \
                 computer and every export shows",
            ));
        }
        issues.extend(server_issues(
            &self.server,
            &self.exceptions,
            self.bypass_local,
        ));
        issues
    }
}

impl WinhttpProxySetting {
    /// A setting with a proxy server and no exceptions.
    pub fn server(server: impl Into<String>) -> Self {
        Self {
            server: server.into(),
            ..Self::default()
        }
    }

    /// The setting as it is compared and written, see
    /// [`ProxySetting::normalized`].
    #[must_use]
    pub fn normalized(&self) -> Self {
        let (server, exceptions, bypass_local) =
            normalized_server(&self.server, &self.exceptions, self.bypass_local);
        Self {
            server,
            exceptions,
            bypass_local,
        }
    }

    /// Whether the setting is a direct connection.
    pub fn is_direct(&self) -> bool {
        self.server.trim().is_empty()
    }

    /// Whether both settings mean the same proxy.
    pub fn same(&self, other: &Self) -> bool {
        let (left, right) = (self.normalized(), other.normalized());
        same_server(
            (&left.server, &left.exceptions, left.bypass_local),
            (&right.server, &right.exceptions, right.bypass_local),
        )
    }

    /// The setting in a line, e.g. `server proxy.example:8080 with 1
    /// exception` or `direct connection`.
    pub fn summary(&self) -> String {
        let setting = self.normalized();
        if setting.server.is_empty() {
            "direct connection".to_owned()
        } else {
            server_summary(&setting.server, &setting.exceptions, setting.bypass_local)
        }
    }

    /// Title of the step, e.g. `WinHTTP proxy: direct connection`.
    pub fn describe(&self) -> String {
        format!("WinHTTP proxy: {}", self.summary())
    }

    /// Errors and warnings of the setting.
    pub fn validate(&self) -> Vec<SettingIssue> {
        server_issues(&self.server, &self.exceptions, self.bypass_local)
    }
}

fn normalized_server(
    server: &str,
    exceptions: &[String],
    bypass_local: bool,
) -> (String, Vec<String>, bool) {
    let server = server.trim().to_owned();
    if server.is_empty() {
        return (server, Vec::new(), false);
    }
    let exceptions = exceptions
        .iter()
        .map(|exception| exception.trim().to_owned())
        .filter(|exception| !exception.is_empty())
        .collect();
    (server, exceptions, bypass_local)
}

fn same_server(left: (&str, &[String], bool), right: (&str, &[String], bool)) -> bool {
    left.0.eq_ignore_ascii_case(right.0)
        && left.2 == right.2
        && left.1.len() == right.1.len()
        && left
            .1
            .iter()
            .zip(right.1)
            .all(|(left, right)| left.eq_ignore_ascii_case(right))
}

fn server_summary(server: &str, exceptions: &[String], bypass_local: bool) -> String {
    let count = exceptions.len() + usize::from(bypass_local);
    match count {
        0 => format!("server {server}"),
        1 => format!("server {server} with 1 exception"),
        count => format!("server {server} with {count} exceptions"),
    }
}

fn server_issues(server: &str, exceptions: &[String], bypass_local: bool) -> Vec<SettingIssue> {
    let mut issues = Vec::new();
    let server = server.trim();
    if let Err(error) = check_server(server) {
        issues.push(SettingIssue::error(error));
    }
    for exception in exceptions {
        let exception = exception.trim();
        if exception.is_empty() {
            continue;
        }
        if exception.eq_ignore_ascii_case(LOCAL) {
            issues.push(SettingIssue::error(format!(
                "the exception {LOCAL} is the property bypassLocal"
            )));
        } else if exception
            .chars()
            .any(|c| c == ';' || c.is_control() || c.is_whitespace())
        {
            issues.push(SettingIssue::error(format!(
                "the exception '{exception}' contains a space, semicolon or control character"
            )));
        }
    }
    let has_exceptions = bypass_local || exceptions.iter().any(|entry| !entry.trim().is_empty());
    if server.is_empty() && has_exceptions {
        issues.push(SettingIssue::warning(
            "the exceptions are not used without a proxy server",
        ));
    }
    issues
}

/// Whether an address names a password, as in `http://user:password@host/`.
fn has_password(address: &str) -> bool {
    address
        .split_once("://")
        .and_then(|(_, rest)| rest.split(['/', '?', '#']).next())
        .and_then(|authority| authority.rsplit_once('@'))
        .is_some_and(|(user, _)| user.contains(':'))
}

/// Checks a proxy server in the notation of Windows: `host`, `host:port`,
/// or one of them per protocol as in `http=host:port;https=host:port`.
/// An empty text is no server and passes.
pub fn check_server(server: &str) -> Result<(), String> {
    if server.is_empty() {
        return Ok(());
    }
    if server.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("the proxy server contains a space or control character".to_owned());
    }
    for entry in server.split(';') {
        let address = match entry.split_once('=') {
            Some((protocol, address)) => {
                if !PROTOCOLS.contains(&protocol.to_ascii_lowercase().as_str()) {
                    return Err(format!(
                        "the proxy server names the unknown protocol '{protocol}'; known are {}",
                        PROTOCOLS.join(", ")
                    ));
                }
                address
            }
            None => entry,
        };
        // Windows also takes a scheme before the host, as in
        // http=http://proxy:8080.
        let address = match address.split_once("://") {
            Some((scheme, rest)) if scheme.chars().all(|c| c.is_ascii_alphanumeric()) => rest,
            _ => address,
        };
        let (host, port) = if let Some(rest) = address.strip_prefix('[') {
            // An IPv6 address in brackets.
            match rest.split_once(']') {
                Some((host, "")) => (host, None),
                Some((host, port)) => (host, port.strip_prefix(':').or(Some(""))),
                None => (address, None),
            }
        } else {
            match address.rsplit_once(':') {
                Some((host, port)) => (host, Some(port)),
                None => (address, None),
            }
        };
        if host.is_empty() || host.contains(['/', '=', '[', ']']) {
            return Err(format!("'{entry}' is not a proxy server like proxy:8080"));
        }
        if !address.starts_with('[') && host.contains(':') {
            return Err(format!(
                "'{entry}' is not a proxy server like proxy:8080; an IPv6 address goes in brackets"
            ));
        }
        if let Some(port) = port
            && !port.parse::<u16>().is_ok_and(|port| port != 0)
        {
            return Err(format!(
                "the port of the proxy server '{entry}' is not a number from 1 to 65535"
            ));
        }
    }
    Ok(())
}

/// Address and port of a server that is one `host:port` for all protocols,
/// for two fields; a server of another form goes whole into the address.
pub fn split_server(server: &str) -> (String, String) {
    let server = server.trim();
    let whole = || (server.to_owned(), String::new());
    if server.contains(['=', ';']) || server.contains("://") {
        return whole();
    }
    match server.rsplit_once(':') {
        Some((host, port))
            if !host.is_empty()
                && !port.is_empty()
                && port.chars().all(|c| c.is_ascii_digit())
                && (host.ends_with(']') || !host.contains(':')) =>
        {
            (host.to_owned(), port.to_owned())
        }
        _ => whole(),
    }
}

/// The server of an address and a port as typed in two fields; without a
/// port the address is the server.
pub fn join_server(address: &str, port: &str) -> String {
    let (address, port) = (address.trim(), port.trim());
    if port.is_empty() {
        address.to_owned()
    } else {
        format!("{address}:{port}")
    }
}

/// The exceptions as Windows keeps them: separated by semicolons,
/// [`LOCAL`] last.
pub fn bypass_list(exceptions: &[String], bypass_local: bool) -> String {
    let mut entries: Vec<&str> = exceptions
        .iter()
        .map(|exception| exception.trim())
        .filter(|exception| !exception.is_empty())
        .collect();
    if bypass_local {
        entries.push(LOCAL);
    }
    entries.join(";")
}

/// The exceptions of a list of Windows, separated by semicolons or spaces,
/// and whether [`LOCAL`] is among them.
pub fn parse_bypass_list(list: &str) -> (Vec<String>, bool) {
    let mut bypass_local = false;
    let mut exceptions = Vec::new();
    for entry in list.split(|c: char| c == ';' || c.is_whitespace()) {
        if entry.eq_ignore_ascii_case(LOCAL) {
            bypass_local = true;
        } else if !entry.is_empty() {
            exceptions.push(entry.to_owned());
        }
    }
    (exceptions, bypass_local)
}

/// Reads and changes the proxy of the user session.
pub trait ProxySession {
    /// The proxy of the user; parts that are off are empty.
    fn read(&self) -> Result<ProxySetting, String>;

    /// Sets the proxy of the user and tells the running programs.
    fn write(&self, proxy: &ProxySetting) -> Result<(), String>;
}

/// Reads and changes the proxy of WinHTTP for the computer.
pub trait ComputerProxy {
    /// The proxy of WinHTTP.
    fn read(&self) -> Result<WinhttpProxySetting, String>;

    /// Sets the proxy of WinHTTP.
    fn write(&self, proxy: &WinhttpProxySetting) -> Result<(), String>;
}

/// Applies the setting to the user session: every part is switched on or
/// off as the setting says. A proxy that is already as wanted is
/// [`StepStatus::Skipped`](crate::activation::StepStatus::Skipped); a
/// changed one reports what it was, e.g. `was direct connection`. After
/// writing the proxy is read again; if it differs, e.g. because a policy
/// sets it, the step fails.
pub fn apply(setting: &ProxySetting, session: &impl ProxySession) -> StepOutcome {
    if let Some(error) = setting.validate().into_iter().find(SettingIssue::is_error) {
        return StepOutcome::failed(error.message);
    }
    let wanted = setting.normalized();
    change(
        &wanted,
        || session.read(),
        |proxy| session.write(proxy),
        ProxySetting::same,
        ProxySetting::summary,
        "the proxy",
    )
}

/// Applies the setting to WinHTTP of the computer, see [`apply`].
pub fn apply_winhttp(setting: &WinhttpProxySetting, computer: &impl ComputerProxy) -> StepOutcome {
    if let Some(error) = setting.validate().into_iter().find(SettingIssue::is_error) {
        return StepOutcome::failed(error.message);
    }
    let wanted = setting.normalized();
    change(
        &wanted,
        || computer.read(),
        |proxy| computer.write(proxy),
        WinhttpProxySetting::same,
        WinhttpProxySetting::summary,
        "the proxy of WinHTTP",
    )
}

fn change<S>(
    wanted: &S,
    read: impl Fn() -> Result<S, String>,
    write: impl FnOnce(&S) -> Result<(), String>,
    same: impl Fn(&S, &S) -> bool,
    summary: impl Fn(&S) -> String,
    what: &str,
) -> StepOutcome {
    let before = match read() {
        Ok(state) if same(&state, wanted) => return StepOutcome::skipped(),
        Ok(state) => state,
        Err(error) => return StepOutcome::failed(format!("cannot read {what}: {error}")),
    };
    if let Err(error) = write(wanted) {
        return StepOutcome::failed(format!("setting {what} failed: {error}"));
    }
    match read() {
        Ok(state) if same(&state, wanted) => StepOutcome {
            message: Some(format!("was {}", summary(&before))),
            ..StepOutcome::succeeded()
        },
        Ok(state) => StepOutcome::failed(format!(
            "Windows did not take {what} over, it is: {}",
            summary(&state)
        )),
        Err(error) => StepOutcome::failed(format!("cannot read {what} after setting it: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::activation::StepStatus;

    fn errors(issues: Vec<SettingIssue>) -> Vec<String> {
        issues
            .into_iter()
            .filter(SettingIssue::is_error)
            .map(|issue| issue.message)
            .collect()
    }

    fn full() -> ProxySetting {
        ProxySetting {
            auto_detect: true,
            script: "http://proxy.example/proxy.pac".to_owned(),
            server: "proxy.example:8080".to_owned(),
            exceptions: vec!["*.plant.example".to_owned(), "10.*".to_owned()],
            bypass_local: true,
        }
    }

    /// A session in memory. With `fixed` it ignores what is written, like
    /// a proxy set by a policy.
    #[derive(Debug, Default)]
    struct FakeSession {
        state: RefCell<ProxySetting>,
        writes: RefCell<u32>,
        unreadable: bool,
        locked: bool,
        fixed: bool,
    }

    impl ProxySession for FakeSession {
        fn read(&self) -> Result<ProxySetting, String> {
            if self.unreadable {
                return Err("no access".to_owned());
            }
            Ok(self.state.borrow().clone())
        }

        fn write(&self, proxy: &ProxySetting) -> Result<(), String> {
            if self.locked {
                return Err("access denied".to_owned());
            }
            *self.writes.borrow_mut() += 1;
            if !self.fixed {
                *self.state.borrow_mut() = proxy.clone();
            }
            Ok(())
        }
    }

    #[derive(Debug, Default)]
    struct FakeComputer {
        state: RefCell<WinhttpProxySetting>,
        locked: bool,
    }

    impl ComputerProxy for FakeComputer {
        fn read(&self) -> Result<WinhttpProxySetting, String> {
            Ok(self.state.borrow().clone())
        }

        fn write(&self, proxy: &WinhttpProxySetting) -> Result<(), String> {
            if self.locked {
                return Err("access denied".to_owned());
            }
            *self.state.borrow_mut() = proxy.clone();
            Ok(())
        }
    }

    fn applied(outcome: StepOutcome) -> (StepStatus, String) {
        (outcome.status, outcome.message.unwrap_or_default())
    }

    #[test]
    fn settings_are_written_in_documented_layout() {
        let text = serde_json::to_string(&full()).unwrap();
        assert_eq!(
            text,
            r#"{"autoDetect":true,"script":"http://proxy.example/proxy.pac","server":"proxy.example:8080","exceptions":["*.plant.example","10.*"],"bypassLocal":true}"#
        );
        assert_eq!(serde_json::from_str::<ProxySetting>(&text).unwrap(), full());
        let direct = ProxySetting::default();
        assert_eq!(serde_json::to_string(&direct).unwrap(), "{}");
        assert_eq!(serde_json::from_str::<ProxySetting>("{}").unwrap(), direct);
        assert!(serde_json::from_str::<ProxySetting>(r#"{"port":8080}"#).is_err());

        let winhttp = WinhttpProxySetting {
            server: "proxy.example:8080".to_owned(),
            exceptions: vec!["*.plant.example".to_owned()],
            bypass_local: true,
        };
        let text = serde_json::to_string(&winhttp).unwrap();
        assert_eq!(
            text,
            r#"{"server":"proxy.example:8080","exceptions":["*.plant.example"],"bypassLocal":true}"#
        );
        assert_eq!(
            serde_json::from_str::<WinhttpProxySetting>(&text).unwrap(),
            winhttp
        );
        assert_eq!(
            serde_json::to_string(&WinhttpProxySetting::default()).unwrap(),
            "{}"
        );
        assert!(serde_json::from_str::<WinhttpProxySetting>(r#"{"autoDetect":true}"#).is_err());
    }

    #[test]
    fn settings_are_described() {
        assert_eq!(
            ProxySetting::default().describe(),
            "Proxy: direct connection"
        );
        assert!(ProxySetting::default().is_direct());
        assert_eq!(
            full().describe(),
            "Proxy: automatic detection, script http://proxy.example/proxy.pac, server \
             proxy.example:8080 with 3 exceptions"
        );
        assert!(!full().is_direct());
        assert_eq!(
            ProxySetting {
                bypass_local: true,
                ..ProxySetting::server(" proxy:80 ")
            }
            .summary(),
            "server proxy:80 with 1 exception"
        );
        assert_eq!(
            WinhttpProxySetting::default().describe(),
            "WinHTTP proxy: direct connection"
        );
        assert!(WinhttpProxySetting::default().is_direct());
        assert_eq!(
            WinhttpProxySetting::server("proxy:80").describe(),
            "WinHTTP proxy: server proxy:80"
        );
    }

    #[test]
    fn servers_are_checked() {
        for server in [
            "",
            "proxy",
            "proxy.example:8080",
            "10.0.0.1:3128",
            "[fd00::1]:8080",
            "[fd00::1]",
            "http=proxy:80;https=secure:443;ftp=proxy:21;socks=socks:1080",
            "HTTP=http://proxy:8080",
        ] {
            assert_eq!(check_server(server), Ok(()), "{server}");
        }
        for (server, error) in [
            (
                "proxy :80",
                "the proxy server contains a space or control character",
            ),
            (
                "proxy:port",
                "the port of the proxy server 'proxy:port' is not a number from 1 to 65535",
            ),
            (
                "proxy:0",
                "the port of the proxy server 'proxy:0' is not a number from 1 to 65535",
            ),
            (
                "proxy:70000",
                "the port of the proxy server 'proxy:70000' is not a number from 1 to 65535",
            ),
            (
                "[fd00::1]8080",
                "the port of the proxy server '[fd00::1]8080' is not a number from 1 to 65535",
            ),
            (
                "gopher=proxy:70",
                "the proxy server names the unknown protocol 'gopher'; known are http, https, \
                 ftp, socks",
            ),
            (
                "fd00::1:8080",
                "'fd00::1:8080' is not a proxy server like proxy:8080; an IPv6 address goes in \
                 brackets",
            ),
            (":8080", "':8080' is not a proxy server like proxy:8080"),
            ("proxy:80;", "'' is not a proxy server like proxy:8080"),
            (
                "proxy/path:80",
                "'proxy/path:80' is not a proxy server like proxy:8080",
            ),
        ] {
            assert_eq!(check_server(server), Err(error.to_owned()), "{server}");
        }
    }

    #[test]
    fn settings_are_checked() {
        assert_eq!(full().validate(), Vec::new());
        assert_eq!(ProxySetting::default().validate(), Vec::new());
        assert_eq!(
            errors(
                ProxySetting {
                    script: "http://proxy.example/my proxy.pac".to_owned(),
                    ..ProxySetting::default()
                }
                .validate()
            ),
            ["the address of the setup script contains a space or control character"]
        );
        assert_eq!(
            errors(
                ProxySetting {
                    script: format!("http://proxy.example/{}", "a".repeat(2100)),
                    ..ProxySetting::default()
                }
                .validate()
            ),
            ["the address of the setup script is longer than 2083 characters"]
        );
        let setting = WinhttpProxySetting {
            exceptions: vec![
                "<LOCAL>".to_owned(),
                "a;b".to_owned(),
                "a b".to_owned(),
                " ".to_owned(),
                "*.ok".to_owned(),
            ],
            ..WinhttpProxySetting::server("proxy:x")
        };
        assert_eq!(
            errors(setting.validate()),
            [
                "the port of the proxy server 'proxy:x' is not a number from 1 to 65535",
                "the exception <local> is the property bypassLocal",
                "the exception 'a;b' contains a space, semicolon or control character",
                "the exception 'a b' contains a space, semicolon or control character",
            ]
        );
        let unused = ProxySetting {
            auto_detect: true,
            bypass_local: true,
            ..ProxySetting::default()
        };
        assert_eq!(
            unused.validate(),
            [SettingIssue::warning(
                "the exceptions are not used without a proxy server"
            )]
        );
        assert_eq!(
            unused.normalized(),
            ProxySetting {
                auto_detect: true,
                ..ProxySetting::default()
            }
        );
    }

    #[test]
    fn servers_are_split_for_two_fields() {
        for (server, address, port) in [
            ("proxy.example:8080", "proxy.example", "8080"),
            (" proxy ", "proxy", ""),
            ("[fd00::1]:8080", "[fd00::1]", "8080"),
            ("[fd00::1]", "[fd00::1]", ""),
            (
                "http=proxy:80;https=secure:443",
                "http=proxy:80;https=secure:443",
                "",
            ),
            ("http://proxy:80", "http://proxy:80", ""),
            ("proxy:port", "proxy:port", ""),
            ("fd00::1:8080", "fd00::1:8080", ""),
            ("", "", ""),
        ] {
            assert_eq!(
                split_server(server),
                (address.to_owned(), port.to_owned()),
                "{server}"
            );
            assert_eq!(join_server(address, port), server.trim(), "{server}");
        }
        assert_eq!(join_server(" proxy ", " 80 "), "proxy:80");
    }

    #[test]
    fn exceptions_are_kept_as_windows_lists() {
        let exceptions = vec![
            "*.plant.example".to_owned(),
            " ".to_owned(),
            "10.*".to_owned(),
        ];
        assert_eq!(
            bypass_list(&exceptions, true),
            "*.plant.example;10.*;<local>"
        );
        assert_eq!(bypass_list(&exceptions, false), "*.plant.example;10.*");
        assert_eq!(bypass_list(&[], true), "<local>");
        assert_eq!(bypass_list(&[], false), "");
        assert_eq!(
            parse_bypass_list("*.plant.example;<LOCAL>; 10.* localhost;"),
            (
                vec![
                    "*.plant.example".to_owned(),
                    "10.*".to_owned(),
                    "localhost".to_owned()
                ],
                true
            )
        );
        assert_eq!(parse_bypass_list(""), (Vec::new(), false));
    }

    #[test]
    fn the_proxy_is_set_and_then_skipped() {
        let session = FakeSession::default();
        assert_eq!(
            applied(apply(&full(), &session)),
            (StepStatus::Succeeded, "was direct connection".to_owned())
        );
        assert_eq!(*session.state.borrow(), full());
        assert_eq!(
            applied(apply(&full(), &session)),
            (StepStatus::Skipped, String::new())
        );
        let other_case = ProxySetting {
            server: " PROXY.example:8080".to_owned(),
            exceptions: vec!["*.PLANT.example".to_owned(), "10.*".to_owned()],
            ..full()
        };
        assert_eq!(apply(&other_case, &session).status, StepStatus::Skipped);
        assert_eq!(*session.writes.borrow(), 1);

        assert_eq!(
            applied(apply(&ProxySetting::default(), &session)),
            (StepStatus::Succeeded, format!("was {}", full().summary()))
        );
        assert_eq!(*session.state.borrow(), ProxySetting::default());
        // Exceptions without a server are not written and not compared.
        let unused = ProxySetting {
            exceptions: vec!["10.*".to_owned()],
            ..ProxySetting::default()
        };
        assert_eq!(apply(&unused, &session).status, StepStatus::Skipped);
    }

    #[test]
    fn failures_name_what_happened() {
        let session = FakeSession::default();
        assert_eq!(
            applied(apply(&ProxySetting::server("proxy:x"), &session)),
            (
                StepStatus::Failed,
                "the port of the proxy server 'proxy:x' is not a number from 1 to 65535".to_owned()
            )
        );
        assert_eq!(*session.writes.borrow(), 0);
        let unreadable = FakeSession {
            unreadable: true,
            ..FakeSession::default()
        };
        assert_eq!(
            applied(apply(&full(), &unreadable)),
            (
                StepStatus::Failed,
                "cannot read the proxy: no access".to_owned()
            )
        );
        let locked = FakeSession {
            locked: true,
            ..FakeSession::default()
        };
        assert_eq!(
            applied(apply(&full(), &locked)),
            (
                StepStatus::Failed,
                "setting the proxy failed: access denied".to_owned()
            )
        );
        let fixed = FakeSession {
            fixed: true,
            state: RefCell::new(ProxySetting {
                auto_detect: true,
                ..ProxySetting::default()
            }),
            ..FakeSession::default()
        };
        assert_eq!(
            applied(apply(&ProxySetting::server("proxy:80"), &fixed)),
            (
                StepStatus::Failed,
                "Windows did not take the proxy over, it is: automatic detection".to_owned()
            )
        );
    }

    #[test]
    fn the_proxy_of_winhttp_is_set_and_then_skipped() {
        let computer = FakeComputer::default();
        let setting = WinhttpProxySetting {
            exceptions: vec!["*.plant.example".to_owned()],
            ..WinhttpProxySetting::server("proxy.example:8080")
        };
        assert_eq!(
            applied(apply_winhttp(&setting, &computer)),
            (StepStatus::Succeeded, "was direct connection".to_owned())
        );
        assert_eq!(*computer.state.borrow(), setting);
        assert_eq!(
            apply_winhttp(&setting, &computer).status,
            StepStatus::Skipped
        );
        assert_eq!(
            applied(apply_winhttp(&WinhttpProxySetting::default(), &computer)),
            (
                StepStatus::Succeeded,
                "was server proxy.example:8080 with 1 exception".to_owned()
            )
        );
        assert_eq!(
            apply_winhttp(&WinhttpProxySetting::default(), &computer).status,
            StepStatus::Skipped
        );
        let locked = FakeComputer {
            locked: true,
            ..FakeComputer::default()
        };
        assert_eq!(
            applied(apply_winhttp(&setting, &locked)),
            (
                StepStatus::Failed,
                "setting the proxy of WinHTTP failed: access denied".to_owned()
            )
        );
        assert_eq!(
            applied(apply_winhttp(
                &WinhttpProxySetting::server("gopher=proxy"),
                &computer
            )),
            (
                StepStatus::Failed,
                "the proxy server names the unknown protocol 'gopher'; known are http, https, \
                 ftp, socks"
                    .to_owned()
            )
        );
    }

    #[test]
    fn a_password_in_the_script_address_is_a_warning() {
        let issues = |script: &str| {
            ProxySetting {
                script: script.to_owned(),
                ..ProxySetting::default()
            }
            .validate()
        };
        for script in [
            "http://proxy.example/proxy.pac",
            "http://user@proxy.example/proxy.pac",
            "http://proxy.example:8080/a:b@c",
        ] {
            assert!(issues(script).is_empty(), "{script}");
        }
        let found = issues("http://user:word@proxy.example/proxy.pac");
        assert_eq!(found.len(), 1);
        assert!(!found[0].is_error());
        assert!(found[0].message.contains("password"));
        // A server with a password is an error.
        assert!(check_server("user:word@proxy.example:8080").is_err());
        assert!(check_server("http=http://user:word@proxy.example:8080").is_err());
    }
}
