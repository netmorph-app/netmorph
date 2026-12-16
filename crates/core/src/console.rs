// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The diagnostic commands of the console: `ping`, `tracert`, `nslookup`,
//! `netstat` and `ipconfig` of Windows.
//!
//! A [`Command`] holds what the user chose and makes the arguments of the
//! program from it. The program is one of five fixed names and gets its
//! arguments one by one, never through a command processor, so a target
//! cannot add a command. [`targets`] lists the addresses of the adapters
//! that are worth asking. Details in
//! `docs/tools.md#console`.

use std::collections::BTreeSet;
use std::fmt;
use std::net::IpAddr;

use netmorph_i18n::tr;

use crate::adapter::{AdapterId, AdapterStatus, NetworkAdapter};
use crate::addresses::{AdapterAddresses, is_link_local_v6, is_placeholder_dns};

/// Most characters of a host name.
pub const MAX_TARGET_LEN: usize = 253;

/// Largest payload `ping` sends, in bytes.
pub const MAX_PING_SIZE: u32 = 65_500;

/// Most hops `tracert` follows.
pub const MAX_HOPS: u32 = 255;

/// A program of the console.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Tool {
    /// Sends echo requests to a host.
    Ping,
    /// Shows the routers on the way to a host.
    Tracert,
    /// Asks a DNS server.
    Nslookup,
    /// Shows connections, listening ports, routes and statistics.
    Netstat,
    /// Shows the IP configuration of the adapters and the DNS cache.
    Ipconfig,
}

impl Tool {
    /// All programs, in the order of the console.
    pub const ALL: [Self; 5] = [
        Self::Ping,
        Self::Tracert,
        Self::Nslookup,
        Self::Netstat,
        Self::Ipconfig,
    ];

    /// Name of the program as shown, e.g. `Ping`.
    pub fn label(self) -> &'static str {
        match self {
            Self::Ping => "Ping",
            Self::Tracert => "Tracert",
            Self::Nslookup => "Nslookup",
            Self::Netstat => "Netstat",
            Self::Ipconfig => "Ipconfig",
        }
    }

    /// Name of the program in a command line, e.g. `ping`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Ping => "ping",
            Self::Tracert => "tracert",
            Self::Nslookup => "nslookup",
            Self::Netstat => "netstat",
            Self::Ipconfig => "ipconfig",
        }
    }

    /// File of the program in the system folder of Windows.
    pub fn file_name(self) -> &'static str {
        match self {
            Self::Ping => "ping.exe",
            Self::Tracert => "tracert.exe",
            Self::Nslookup => "nslookup.exe",
            Self::Netstat => "netstat.exe",
            Self::Ipconfig => "ipconfig.exe",
        }
    }
}

impl fmt::Display for Tool {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.label())
    }
}

/// Which IP version `ping` and `tracert` use.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Family {
    /// What the name resolves to first.
    #[default]
    Any,
    /// IPv4 only.
    V4,
    /// IPv6 only.
    V6,
}

impl Family {
    /// All choices, in the order shown.
    pub const ALL: [Self; 3] = [Self::Any, Self::V4, Self::V6];

    /// Text of the choice.
    pub fn label(self) -> &'static str {
        match self {
            Self::Any => tr!("console.any"),
            Self::V4 => "IPv4",
            Self::V6 => "IPv6",
        }
    }

    fn argument(self) -> Option<&'static str> {
        match self {
            Self::Any => None,
            Self::V4 => Some("-4"),
            Self::V6 => Some("-6"),
        }
    }
}

/// Echo requests to a host.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ping {
    /// Host name or IP address.
    pub target: String,
    /// Number of requests; the program sends four without one.
    pub count: Option<u32>,
    /// Sends until the user stops, instead of a number of requests.
    pub until_stopped: bool,
    /// Payload in bytes, at most [`MAX_PING_SIZE`]; 32 without one.
    pub size: Option<u32>,
    /// Time to wait for each answer in milliseconds.
    pub timeout_ms: Option<u32>,
    /// IP version.
    pub family: Family,
    /// Forbids routers to fragment the packet, IPv4 only.
    pub dont_fragment: bool,
    /// Resolves an address to its host name.
    pub resolve_name: bool,
}

/// The routers on the way to a host.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tracert {
    /// Host name or IP address.
    pub target: String,
    /// Most hops, at most [`MAX_HOPS`]; 30 without one.
    pub max_hops: Option<u32>,
    /// Time to wait for each answer in milliseconds.
    pub timeout_ms: Option<u32>,
    /// IP version.
    pub family: Family,
    /// Shows addresses without resolving them to names, which is faster.
    pub no_names: bool,
}

/// Type of the records `nslookup` asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordType {
    /// IPv4 address.
    A,
    /// IPv6 address.
    Aaaa,
    /// Every record the server gives.
    Any,
    /// Alias.
    Cname,
    /// Mail server.
    Mx,
    /// Name server.
    Ns,
    /// Name of an address.
    Ptr,
    /// Start of authority.
    Soa,
    /// Service.
    Srv,
    /// Text.
    Txt,
}

impl RecordType {
    /// All types, in the order shown.
    pub const ALL: [Self; 10] = [
        Self::A,
        Self::Aaaa,
        Self::Any,
        Self::Cname,
        Self::Mx,
        Self::Ns,
        Self::Ptr,
        Self::Soa,
        Self::Srv,
        Self::Txt,
    ];

    /// Name of the type, e.g. `AAAA`.
    pub fn label(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::Aaaa => "AAAA",
            Self::Any => "ANY",
            Self::Cname => "CNAME",
            Self::Mx => "MX",
            Self::Ns => "NS",
            Self::Ptr => "PTR",
            Self::Soa => "SOA",
            Self::Srv => "SRV",
            Self::Txt => "TXT",
        }
    }
}

/// A question to a DNS server.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Nslookup {
    /// Host name, or an IP address for its name.
    pub name: String,
    /// The server to ask; without one the first of the system.
    pub server: String,
    /// Type of the records; without one the addresses.
    pub record: Option<RecordType>,
}

/// Protocol `netstat` is limited to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    /// TCP over IPv4.
    Tcp,
    /// UDP over IPv4.
    Udp,
    /// TCP over IPv6.
    TcpV6,
    /// UDP over IPv6.
    UdpV6,
}

impl Protocol {
    /// All protocols, in the order shown.
    pub const ALL: [Self; 4] = [Self::Tcp, Self::Udp, Self::TcpV6, Self::UdpV6];

    /// Name of the protocol as the program takes it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Tcp => "TCP",
            Self::Udp => "UDP",
            Self::TcpV6 => "TCPv6",
            Self::UdpV6 => "UDPv6",
        }
    }
}

/// What `netstat` shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Netstat {
    /// Listening ports besides the connections.
    pub all: bool,
    /// Addresses and ports as numbers, which is much faster.
    pub numeric: bool,
    /// The process ID of each connection.
    pub process_ids: bool,
    /// The routing table.
    pub routes: bool,
    /// Statistics of the Ethernet interfaces.
    pub ethernet: bool,
    /// Statistics per protocol.
    pub statistics: bool,
    /// Only this protocol.
    pub protocol: Option<Protocol>,
}

/// What `ipconfig` does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Ipconfig {
    /// Addresses, subnet masks and gateways.
    #[default]
    Summary,
    /// The whole configuration of every adapter.
    All,
    /// The content of the DNS cache.
    DisplayDns,
    /// Empties the DNS cache.
    FlushDns,
}

impl Ipconfig {
    /// All choices, in the order shown.
    pub const ALL: [Self; 4] = [Self::Summary, Self::All, Self::DisplayDns, Self::FlushDns];

    /// Text of the choice.
    pub fn label(self) -> &'static str {
        match self {
            Self::Summary => tr!("console.summary"),
            Self::All => tr!("console.all-details"),
            Self::DisplayDns => tr!("console.show-the-dns-cache"),
            Self::FlushDns => tr!("console.empty-the-dns-cache"),
        }
    }

    fn argument(self) -> Option<&'static str> {
        match self {
            Self::Summary => None,
            Self::All => Some("/all"),
            Self::DisplayDns => Some("/displaydns"),
            Self::FlushDns => Some("/flushdns"),
        }
    }
}

/// A command of the console with what the user chose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// `ping`.
    Ping(Ping),
    /// `tracert`.
    Tracert(Tracert),
    /// `nslookup`.
    Nslookup(Nslookup),
    /// `netstat`.
    Netstat(Netstat),
    /// `ipconfig`.
    Ipconfig(Ipconfig),
}

/// Why a command cannot run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandError {
    /// No target is given.
    MissingTarget,
    /// The target is neither a host name nor an IP address.
    InvalidTarget,
    /// The DNS server is neither a host name nor an IP address.
    InvalidServer,
    /// The number of requests is 0.
    InvalidCount,
    /// The payload is larger than [`MAX_PING_SIZE`].
    InvalidSize,
    /// The number of hops is 0 or larger than [`MAX_HOPS`].
    InvalidHops,
    /// The timeout is 0.
    InvalidTimeout,
    /// "Don't fragment" is chosen together with IPv6.
    FragmentWithV6,
}

impl fmt::Display for CommandError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingTarget => formatter.write_str(tr!("console.enter-a-host-name-or")),
            Self::InvalidTarget => formatter.write_str(tr!("console.not-a-host-name-or")),
            Self::InvalidServer => formatter.write_str(tr!("console.the-server-is-not-a")),
            Self::InvalidCount => formatter.write_str(tr!("console.the-number-of-requests-is")),
            Self::InvalidSize => write!(
                formatter,
                "{}",
                tr!("console.the-size-is-at-most", max_ping_size = MAX_PING_SIZE)
            ),
            Self::InvalidHops => write!(
                formatter,
                "{}",
                tr!("console.the-number-of-hops-is", max_hops = MAX_HOPS)
            ),
            Self::InvalidTimeout => formatter.write_str(tr!("console.the-timeout-is-at-least")),
            Self::FragmentWithV6 => {
                formatter.write_str(tr!("console.dont-fragment-works-with-ipv4"))
            }
        }
    }
}

impl std::error::Error for CommandError {}

impl Command {
    /// The program of the command.
    pub fn tool(&self) -> Tool {
        match self {
            Self::Ping(_) => Tool::Ping,
            Self::Tracert(_) => Tool::Tracert,
            Self::Nslookup(_) => Tool::Nslookup,
            Self::Netstat(_) => Tool::Netstat,
            Self::Ipconfig(_) => Tool::Ipconfig,
        }
    }

    /// The arguments of the program, after `extra`: further options the
    /// user typed, which come before the target.
    pub fn arguments(&self, extra: &str) -> Result<Vec<String>, CommandError> {
        let mut arguments: Vec<String> = Vec::new();
        let mut push = |argument: &str| arguments.push(argument.to_owned());
        let mut last: Vec<String> = Vec::new();
        match self {
            Self::Ping(ping) => {
                let target = checked_target(&ping.target)?;
                if ping.dont_fragment && is_v6(ping.family, target) {
                    return Err(CommandError::FragmentWithV6);
                }
                if ping.until_stopped {
                    push("-t");
                } else if let Some(count) = ping.count {
                    check_count(count)?;
                    push("-n");
                    push(&count.to_string());
                }
                if let Some(size) = ping.size {
                    check_size(size)?;
                    push("-l");
                    push(&size.to_string());
                }
                if let Some(timeout) = ping.timeout_ms {
                    check_timeout(timeout)?;
                    push("-w");
                    push(&timeout.to_string());
                }
                if ping.dont_fragment {
                    push("-f");
                }
                if ping.resolve_name {
                    push("-a");
                }
                if let Some(family) = ping.family.argument() {
                    push(family);
                }
                last.push(target.to_owned());
            }
            Self::Tracert(tracert) => {
                let target = checked_target(&tracert.target)?;
                if tracert.no_names {
                    push("-d");
                }
                if let Some(hops) = tracert.max_hops {
                    check_hops(hops)?;
                    push("-h");
                    push(&hops.to_string());
                }
                if let Some(timeout) = tracert.timeout_ms {
                    check_timeout(timeout)?;
                    push("-w");
                    push(&timeout.to_string());
                }
                if let Some(family) = tracert.family.argument() {
                    push(family);
                }
                last.push(target.to_owned());
            }
            Self::Nslookup(lookup) => {
                let name = checked_target(&lookup.name)?;
                let server = lookup.server.trim();
                if !server.is_empty() && !is_target(server) {
                    return Err(CommandError::InvalidServer);
                }
                if let Some(record) = lookup.record {
                    push(&format!("-type={}", record.label()));
                }
                last.push(name.to_owned());
                if !server.is_empty() {
                    last.push(server.to_owned());
                }
            }
            Self::Netstat(netstat) => {
                for (on, argument) in [
                    (netstat.all, "-a"),
                    (netstat.numeric, "-n"),
                    (netstat.process_ids, "-o"),
                    (netstat.routes, "-r"),
                    (netstat.ethernet, "-e"),
                    (netstat.statistics, "-s"),
                ] {
                    if on {
                        push(argument);
                    }
                }
                if let Some(protocol) = netstat.protocol {
                    push("-p");
                    push(protocol.label());
                }
            }
            Self::Ipconfig(mode) => {
                if let Some(argument) = mode.argument() {
                    push(argument);
                }
            }
        }
        arguments.extend(extra.split_whitespace().map(str::to_owned));
        arguments.extend(last);
        Ok(arguments)
    }

    /// The command as the user would type it, e.g. `ping -n 4 192.168.0.1`.
    pub fn line(&self, extra: &str) -> Result<String, CommandError> {
        Ok(command_line(self.tool(), &self.arguments(extra)?))
    }
}

/// The command line of a program with its arguments, for showing.
pub fn command_line(tool: Tool, arguments: &[String]) -> String {
    let mut line = tool.name().to_owned();
    for argument in arguments {
        line.push(' ');
        line.push_str(argument);
    }
    line
}

/// Whether `ping` takes this number of requests.
pub fn check_count(count: u32) -> Result<(), CommandError> {
    if count == 0 {
        return Err(CommandError::InvalidCount);
    }
    Ok(())
}

/// Whether `ping` takes this payload in bytes.
pub fn check_size(size: u32) -> Result<(), CommandError> {
    if size > MAX_PING_SIZE {
        return Err(CommandError::InvalidSize);
    }
    Ok(())
}

/// Whether `tracert` takes this number of hops.
pub fn check_hops(hops: u32) -> Result<(), CommandError> {
    if hops == 0 || hops > MAX_HOPS {
        return Err(CommandError::InvalidHops);
    }
    Ok(())
}

/// Whether `ping` and `tracert` take this timeout in milliseconds.
pub fn check_timeout(timeout_ms: u32) -> Result<(), CommandError> {
    if timeout_ms == 0 {
        return Err(CommandError::InvalidTimeout);
    }
    Ok(())
}

/// The target without blanks around it, if it is one.
fn checked_target(text: &str) -> Result<&str, CommandError> {
    let target = text.trim();
    if target.is_empty() {
        Err(CommandError::MissingTarget)
    } else if is_target(target) {
        Ok(target)
    } else {
        Err(CommandError::InvalidTarget)
    }
}

/// Whether the text can be a host name or an IP address.
///
/// It must not begin like an option of the programs (`-` or `/`) and holds
/// only letters, digits and `.`, `-`, `_`, `:` and `%`, the last two for
/// IPv6 addresses with a zone.
pub fn is_target(text: &str) -> bool {
    !text.is_empty()
        && text.chars().count() <= MAX_TARGET_LEN
        && !text.starts_with(['-', '/'])
        && text
            .chars()
            .all(|character| character.is_alphanumeric() || ".-_:%".contains(character))
}

/// Whether the ping goes over IPv6 for sure: chosen or an IPv6 address.
fn is_v6(family: Family, target: &str) -> bool {
    family == Family::V6
        || (family == Family::Any
            && target
                .split('%')
                .next()
                .is_some_and(|address| address.parse::<std::net::Ipv6Addr>().is_ok()))
}

/// How a program of the console ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    /// It ended by itself with this exit code.
    Exited(i32),
    /// The user stopped it.
    Stopped,
}

/// A piece of the output of a program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputLine {
    /// The text of the line so far, without its line end.
    pub text: String,
    /// Whether the line is finished. A line that is not comes again with
    /// more text, e.g. the times of a hop of `tracert` one by one.
    pub complete: bool,
}

/// What an address of an adapter is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
    /// A default gateway.
    Gateway,
    /// A DNS server.
    DnsServer,
    /// An address of the adapter itself.
    Own,
}

impl TargetKind {
    /// Text beside the address.
    pub fn label(self) -> &'static str {
        match self {
            Self::Gateway => tr!("common.gateway"),
            Self::DnsServer => tr!("common.dns-server"),
            Self::Own => tr!("console.own-address"),
        }
    }
}

/// An address of an adapter that a command can take as target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// The address.
    pub address: IpAddr,
    /// What it is; a router is often gateway and DNS server.
    pub kinds: Vec<TargetKind>,
}

impl Target {
    /// Whether the address is of this kind.
    pub fn is(&self, kind: TargetKind) -> bool {
        self.kinds.contains(&kind)
    }

    /// Text of the target in a list, e.g. `192.168.0.1  Gateway, DNS
    /// server`.
    pub fn label(&self) -> String {
        let kinds: Vec<&str> = self.kinds.iter().map(|kind| kind.label()).collect();
        format!("{}  {}", self.address, kinds.join(", "))
    }
}

/// The targets of one adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetGroup {
    /// Name of the adapter.
    pub adapter: String,
    /// Its gateways, DNS servers and own addresses, in this order.
    pub targets: Vec<Target>,
}

/// The addresses a command can take as target: one group per connected
/// adapter of the adapter list that the user has not hidden and that has
/// any, in the order of the list.
///
/// Link-local IPv6 addresses are left out: they need the zone of the
/// adapter, which the addresses do not carry.
pub fn targets(
    adapters: &[NetworkAdapter],
    hidden: &BTreeSet<AdapterId>,
    addresses: &[AdapterAddresses],
) -> Vec<TargetGroup> {
    adapters
        .iter()
        .filter(|adapter| adapter.status == AdapterStatus::Connected)
        .filter(|adapter| !hidden.contains(&adapter.id))
        .filter_map(|adapter| {
            let current = addresses
                .iter()
                .find(|current| current.id == Some(adapter.id))?;
            let mut targets: Vec<Target> = Vec::new();
            let mut add = |address: IpAddr, kind: TargetKind| {
                if matches!(&address, IpAddr::V6(v6) if is_link_local_v6(v6)) {
                    return;
                }
                match targets.iter_mut().find(|target| target.address == address) {
                    Some(target) if target.is(kind) => {}
                    Some(target) => target.kinds.push(kind),
                    None => targets.push(Target {
                        address,
                        kinds: vec![kind],
                    }),
                }
            };
            for gateway in &current.gateways {
                add(*gateway, TargetKind::Gateway);
            }
            for server in &current.dns_servers {
                if !is_placeholder_dns(server) {
                    add(*server, TargetKind::DnsServer);
                }
            }
            for (address, _) in &current.ipv4 {
                add(IpAddr::V4(*address), TargetKind::Own);
            }
            for (address, _) in &current.ipv6 {
                add(IpAddr::V6(*address), TargetKind::Own);
            }
            (!targets.is_empty()).then(|| TargetGroup {
                adapter: adapter.name.clone(),
                targets,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arguments(command: &Command) -> Vec<String> {
        command.arguments("").unwrap()
    }

    fn ping(target: &str) -> Ping {
        Ping {
            target: target.to_owned(),
            ..Ping::default()
        }
    }

    #[test]
    fn ping_without_choices_has_only_the_target() {
        let command = Command::Ping(ping(" 192.168.0.1 "));
        assert_eq!(arguments(&command), ["192.168.0.1"]);
        assert_eq!(command.line("").unwrap(), "ping 192.168.0.1");
        assert_eq!(command.tool(), Tool::Ping);
    }

    #[test]
    fn ping_takes_every_choice() {
        let command = Command::Ping(Ping {
            count: Some(10),
            size: Some(1472),
            timeout_ms: Some(500),
            family: Family::V4,
            dont_fragment: true,
            resolve_name: true,
            ..ping("plc.example")
        });
        assert_eq!(
            command.line("").unwrap(),
            "ping -n 10 -l 1472 -w 500 -f -a -4 plc.example"
        );
    }

    #[test]
    fn ping_until_stopped_ignores_the_count() {
        let command = Command::Ping(Ping {
            count: Some(10),
            until_stopped: true,
            ..ping("192.168.0.1")
        });
        assert_eq!(arguments(&command), ["-t", "192.168.0.1"]);
    }

    #[test]
    fn ping_checks_its_numbers() {
        let error = |ping: Ping| Command::Ping(ping).arguments("").unwrap_err();
        assert_eq!(
            error(Ping {
                count: Some(0),
                ..ping("a")
            }),
            CommandError::InvalidCount
        );
        assert_eq!(
            error(Ping {
                size: Some(MAX_PING_SIZE + 1),
                ..ping("a")
            }),
            CommandError::InvalidSize
        );
        assert_eq!(
            error(Ping {
                timeout_ms: Some(0),
                ..ping("a")
            }),
            CommandError::InvalidTimeout
        );
        // Size 0 is an echo request without payload.
        assert!(
            Command::Ping(Ping {
                size: Some(0),
                ..ping("a")
            })
            .arguments("")
            .is_ok()
        );
    }

    #[test]
    fn dont_fragment_is_refused_for_ipv6() {
        let fragment = |target: &str, family: Family| {
            Command::Ping(Ping {
                dont_fragment: true,
                family,
                ..ping(target)
            })
            .arguments("")
        };
        assert_eq!(
            fragment("host", Family::V6),
            Err(CommandError::FragmentWithV6)
        );
        assert_eq!(
            fragment("2001:db8::1", Family::Any),
            Err(CommandError::FragmentWithV6)
        );
        assert_eq!(
            fragment("fe80::1%12", Family::Any),
            Err(CommandError::FragmentWithV6)
        );
        assert!(fragment("host", Family::Any).is_ok());
        assert!(fragment("192.168.0.1", Family::V4).is_ok());
    }

    #[test]
    fn targets_cannot_be_options_or_carry_other_characters() {
        for target in [
            "192.168.0.1",
            "plc-1.example.com",
            "2001:db8::1",
            "fe80::1%12",
            "münchen.example",
            "_srv._tcp.example",
        ] {
            assert!(is_target(target), "{target}");
        }
        for target in [
            "", "-t", "/all", "a b", "a&calc", "a|b", "\"a\"", "a;b", "a>b", "$(a)",
        ] {
            assert!(!is_target(target), "{target}");
        }
        assert!(is_target(&"a".repeat(MAX_TARGET_LEN)));
        assert!(!is_target(&"a".repeat(MAX_TARGET_LEN + 1)));

        let error = |target: &str| Command::Ping(ping(target)).arguments("").unwrap_err();
        assert_eq!(error("  "), CommandError::MissingTarget);
        assert_eq!(error("-t"), CommandError::InvalidTarget);
        assert_eq!(error("a & b"), CommandError::InvalidTarget);
    }

    #[test]
    fn tracert_takes_every_choice() {
        let command = Command::Tracert(Tracert {
            target: "example.com".to_owned(),
            max_hops: Some(12),
            timeout_ms: Some(1000),
            family: Family::V6,
            no_names: true,
        });
        assert_eq!(
            command.line("").unwrap(),
            "tracert -d -h 12 -w 1000 -6 example.com"
        );
        for hops in [0, MAX_HOPS + 1] {
            let command = Command::Tracert(Tracert {
                target: "a".to_owned(),
                max_hops: Some(hops),
                ..Tracert::default()
            });
            assert_eq!(command.arguments(""), Err(CommandError::InvalidHops));
        }
        assert_eq!(
            Command::Tracert(Tracert::default()).arguments(""),
            Err(CommandError::MissingTarget)
        );
    }

    #[test]
    fn nslookup_puts_the_type_first_and_the_server_last() {
        let command = Command::Nslookup(Nslookup {
            name: "example.com".to_owned(),
            server: " 192.168.0.1 ".to_owned(),
            record: Some(RecordType::Mx),
        });
        assert_eq!(
            command.line("").unwrap(),
            "nslookup -type=MX example.com 192.168.0.1"
        );
        let plain = Command::Nslookup(Nslookup {
            name: "192.168.0.10".to_owned(),
            ..Nslookup::default()
        });
        assert_eq!(arguments(&plain), ["192.168.0.10"]);
        let bad_server = Command::Nslookup(Nslookup {
            name: "example.com".to_owned(),
            server: "-querytype=any".to_owned(),
            record: None,
        });
        assert_eq!(bad_server.arguments(""), Err(CommandError::InvalidServer));
        // Without a name the program would wait for input.
        assert_eq!(
            Command::Nslookup(Nslookup::default()).arguments(""),
            Err(CommandError::MissingTarget)
        );
    }

    #[test]
    fn netstat_and_ipconfig_need_no_target() {
        assert!(arguments(&Command::Netstat(Netstat::default())).is_empty());
        let command = Command::Netstat(Netstat {
            all: true,
            numeric: true,
            process_ids: true,
            routes: true,
            ethernet: true,
            statistics: true,
            protocol: Some(Protocol::TcpV6),
        });
        assert_eq!(
            command.line("").unwrap(),
            "netstat -a -n -o -r -e -s -p TCPv6"
        );

        assert_eq!(
            Command::Ipconfig(Ipconfig::Summary).line("").unwrap(),
            "ipconfig"
        );
        assert_eq!(
            Command::Ipconfig(Ipconfig::All).line("").unwrap(),
            "ipconfig /all"
        );
        assert_eq!(
            arguments(&Command::Ipconfig(Ipconfig::DisplayDns)),
            ["/displaydns"]
        );
        assert_eq!(
            arguments(&Command::Ipconfig(Ipconfig::FlushDns)),
            ["/flushdns"]
        );
    }

    #[test]
    fn further_options_come_before_the_target() {
        let command = Command::Ping(Ping {
            count: Some(2),
            ..ping("192.168.0.1")
        });
        assert_eq!(
            command.arguments("  -i 5   -S 192.168.0.10 ").unwrap(),
            ["-n", "2", "-i", "5", "-S", "192.168.0.10", "192.168.0.1"]
        );
        assert_eq!(
            Command::Netstat(Netstat::default()).line("-q").unwrap(),
            "netstat -q"
        );
    }

    #[test]
    fn every_tool_has_names() {
        for tool in Tool::ALL {
            assert_eq!(tool.label().to_lowercase(), tool.name());
            assert_eq!(tool.file_name(), format!("{}.exe", tool.name()));
            assert_eq!(tool.to_string(), tool.label());
        }
        assert!(Family::ALL.iter().all(|family| !family.label().is_empty()));
        assert!(RecordType::ALL.iter().all(|kind| !kind.label().is_empty()));
        assert!(Protocol::ALL.iter().all(|kind| !kind.label().is_empty()));
        assert!(Ipconfig::ALL.iter().all(|mode| !mode.label().is_empty()));
    }

    #[test]
    fn errors_say_what_to_change() {
        for error in [
            CommandError::MissingTarget,
            CommandError::InvalidTarget,
            CommandError::InvalidServer,
            CommandError::InvalidCount,
            CommandError::InvalidSize,
            CommandError::InvalidHops,
            CommandError::InvalidTimeout,
            CommandError::FragmentWithV6,
        ] {
            assert!(!error.to_string().is_empty());
        }
        assert!(CommandError::InvalidSize.to_string().contains("65500"));
        assert!(CommandError::InvalidHops.to_string().contains("255"));
    }

    const ETHERNET: &str = "2b3c4d5e-0000-4000-8000-000000000001";
    const WIFI: &str = "3c4d5e6f-0000-4000-8000-000000000001";

    fn adapter(id: &str, name: &str, status: AdapterStatus) -> NetworkAdapter {
        NetworkAdapter {
            id: id.parse().unwrap(),
            name: name.to_owned(),
            description: String::new(),
            kind: crate::adapter::AdapterKind::Lan,
            status,
            mac_address: None,
            permanent_mac_address: None,
        }
    }

    fn addresses(id: &str, gateway: &str) -> AdapterAddresses {
        AdapterAddresses {
            id: Some(id.parse().unwrap()),
            // The name of the interface is not the one shown.
            name: "interface".to_owned(),
            gateways: vec![gateway.parse().unwrap()],
            ..AdapterAddresses::default()
        }
    }

    #[test]
    fn targets_are_gateways_dns_servers_and_own_addresses() {
        let mut ethernet = addresses(ETHERNET, "192.168.0.1");
        ethernet.ipv4 = vec![("192.168.0.10".parse().unwrap(), 24)];
        ethernet.ipv6 = vec![
            ("fe80::10".parse().unwrap(), 64),
            ("2001:db8::10".parse().unwrap(), 64),
        ];
        ethernet.gateways.push("fe80::1".parse().unwrap());
        ethernet.dns_servers = vec![
            // The router is gateway and DNS server: listed once as both.
            "192.168.0.1".parse().unwrap(),
            "192.168.0.53".parse().unwrap(),
            "fec0:0:0:ffff::1".parse().unwrap(),
        ];
        let adapters = [adapter(ETHERNET, "Ethernet", AdapterStatus::Connected)];

        let groups = targets(&adapters, &BTreeSet::new(), &[ethernet]);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].adapter, "Ethernet");
        let labels: Vec<String> = groups[0].targets.iter().map(Target::label).collect();
        assert_eq!(
            labels,
            [
                "192.168.0.1  Gateway, DNS server",
                "192.168.0.53  DNS server",
                "192.168.0.10  Own address",
                "2001:db8::10  Own address",
            ]
        );
        let servers: Vec<IpAddr> = groups[0]
            .targets
            .iter()
            .filter(|target| target.is(TargetKind::DnsServer))
            .map(|target| target.address)
            .collect();
        assert_eq!(servers.len(), 2);
    }

    #[test]
    fn only_connected_adapters_of_the_list_that_are_not_hidden_offer_targets() {
        let adapters = [
            adapter(WIFI, "Wi-Fi", AdapterStatus::Connected),
            adapter(ETHERNET, "Ethernet", AdapterStatus::Connected),
        ];
        let current = [
            addresses(ETHERNET, "192.168.0.1"),
            addresses(WIFI, "10.0.0.1"),
            // An interface that is not in the adapter list.
            AdapterAddresses {
                id: None,
                gateways: vec!["172.16.0.1".parse().unwrap()],
                ..AdapterAddresses::default()
            },
        ];
        let names = |adapters: &[NetworkAdapter], hidden: &BTreeSet<AdapterId>| -> Vec<String> {
            targets(adapters, hidden, &current)
                .into_iter()
                .map(|group| group.adapter)
                .collect()
        };
        // The order is the one of the adapter list.
        assert_eq!(names(&adapters, &BTreeSet::new()), ["Wi-Fi", "Ethernet"]);
        let hidden = BTreeSet::from([WIFI.parse().unwrap()]);
        assert_eq!(names(&adapters, &hidden), ["Ethernet"]);

        // The address of an adapter without a cable leads nowhere.
        let unplugged = [
            adapter(WIFI, "Wi-Fi", AdapterStatus::Disconnected),
            adapter(ETHERNET, "Ethernet", AdapterStatus::Disabled),
        ];
        assert!(names(&unplugged, &BTreeSet::new()).is_empty());
        // An adapter without addresses has no group.
        assert!(targets(&adapters, &BTreeSet::new(), &[]).is_empty());
    }
}
