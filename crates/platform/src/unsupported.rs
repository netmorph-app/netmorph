// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Fallback for operating systems without an implementation yet.

use std::io;
use std::path::PathBuf;

use crate::PlatformInfo;

pub(crate) const INFO: PlatformInfo = PlatformInfo {
    name: std::env::consts::OS,
    supported: false,
};

pub(crate) fn shared_data_root() -> io::Result<PathBuf> {
    Err(unsupported("no data folder defined"))
}

pub(crate) fn user_data_root() -> io::Result<PathBuf> {
    Err(unsupported("no user data folder defined"))
}

pub(crate) fn utc_offset_minutes() -> i32 {
    0
}

fn unsupported(what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!("{what} for {}", std::env::consts::OS),
    )
}

pub(crate) mod language {
    pub(crate) fn of_user() -> Option<String> {
        None
    }

    pub(crate) fn of_system() -> Option<String> {
        None
    }
}

pub(crate) mod adapters {
    use std::io;
    use std::sync::mpsc::Sender;

    use netmorph_core::adapter::NetworkAdapter;

    pub(crate) fn list() -> io::Result<Vec<NetworkAdapter>> {
        Err(super::unsupported(
            "reading network adapters is not implemented",
        ))
    }

    #[derive(Debug)]
    pub(crate) struct Subscription;

    pub(crate) fn subscribe(_sender: Sender<()>) -> io::Result<Subscription> {
        Err(super::unsupported(
            "watching network adapters is not implemented",
        ))
    }
}

pub(crate) mod adapter_details {
    use std::io;

    use netmorph_core::adapter::NetworkAdapter;
    use netmorph_core::adapter_details::AdapterDetails;

    pub(crate) fn read(_adapters: Vec<NetworkAdapter>) -> io::Result<Vec<AdapterDetails>> {
        Err(super::unsupported(
            "reading the details of network adapters is not implemented",
        ))
    }
}

pub(crate) mod adapter_state {
    use std::io;

    use netmorph_core::adapter::AdapterId;
    use netmorph_core::adapter_state::AdapterAction;

    pub(crate) fn switch(_adapter: AdapterId, _action: AdapterAction) -> io::Result<()> {
        Err(super::unsupported(
            "switching network adapters is not implemented",
        ))
    }
}

pub(crate) mod ipv4 {
    use std::io;

    use netmorph_core::adapter::AdapterId;
    use netmorph_core::ipv4::{Ipv4Changes, Ipv4State};

    pub(crate) fn read(_adapter: AdapterId) -> io::Result<Ipv4State> {
        Err(super::unsupported(
            "reading the IPv4 configuration is not implemented",
        ))
    }

    pub(crate) fn write(_adapter: AdapterId, _changes: &Ipv4Changes) -> io::Result<()> {
        Err(super::unsupported(
            "changing the IPv4 configuration is not implemented",
        ))
    }
}

pub(crate) mod ipv6 {
    use std::io;

    use netmorph_core::adapter::AdapterId;
    use netmorph_core::ipv6::{Ipv6Changes, Ipv6State};

    pub(crate) fn read(_adapter: AdapterId) -> io::Result<Ipv6State> {
        Err(super::unsupported(
            "reading the IPv6 configuration is not implemented",
        ))
    }

    pub(crate) fn write(_adapter: AdapterId, _changes: &Ipv6Changes) -> io::Result<()> {
        Err(super::unsupported(
            "changing the IPv6 configuration is not implemented",
        ))
    }
}

pub(crate) mod default_printer {
    use std::io;

    use netmorph_core::default_printer::PrinterState;

    pub(crate) fn read() -> io::Result<PrinterState> {
        Err(super::unsupported("reading printers is not implemented"))
    }

    pub(crate) fn set_default(_printer: &str) -> io::Result<()> {
        Err(super::unsupported(
            "setting the default printer is not implemented",
        ))
    }

    pub(crate) fn set_managed_by_windows(_managed: bool) -> io::Result<()> {
        Err(super::unsupported(
            "setting the default printer is not implemented",
        ))
    }
}

pub(crate) mod proxy {
    use std::io;

    use netmorph_core::proxy::{ProxySetting, WinhttpProxySetting};

    pub(crate) fn read() -> io::Result<ProxySetting> {
        Err(super::unsupported("reading the proxy is not implemented"))
    }

    pub(crate) fn write(_proxy: &ProxySetting) -> io::Result<()> {
        Err(super::unsupported("setting the proxy is not implemented"))
    }

    pub(crate) fn read_winhttp() -> io::Result<WinhttpProxySetting> {
        Err(super::unsupported("reading the proxy is not implemented"))
    }

    pub(crate) fn write_winhttp(_proxy: &WinhttpProxySetting) -> io::Result<()> {
        Err(super::unsupported("setting the proxy is not implemented"))
    }
}

pub(crate) mod console {
    use std::io;
    use std::sync::atomic::AtomicBool;

    use netmorph_core::console::{Ending, OutputLine, Tool};

    pub(crate) fn run(
        _tool: Tool,
        _arguments: &[String],
        _stop: &AtomicBool,
        _output: &mut dyn FnMut(Vec<OutputLine>),
    ) -> io::Result<Ending> {
        Err(super::unsupported(
            "running diagnostic programs is not implemented",
        ))
    }
}

pub(crate) mod script {
    use std::io;
    use std::time::Duration;

    use netmorph_core::script::{ScriptLanguage, ScriptRun};

    pub(crate) fn run(
        _language: ScriptLanguage,
        _script: &str,
        _timeout: Duration,
    ) -> io::Result<ScriptRun> {
        Err(super::unsupported("running scripts is not implemented"))
    }
}

pub(crate) mod programs {
    use std::io;
    use std::time::Duration;

    use netmorph_core::programs::{Launch, ProgramStart, Stopped};

    pub(crate) fn start(_program: &ProgramStart) -> io::Result<Launch> {
        Err(super::unsupported("starting programs is not implemented"))
    }

    pub(crate) fn stop(_process: &str, _grace: Duration) -> io::Result<Stopped> {
        Err(super::unsupported("ending programs is not implemented"))
    }
}

pub(crate) mod network_drives {
    use std::io;

    use netmorph_core::network_drives::{DriveLetter, MappedDrive, NetworkDrive};

    pub(crate) fn read() -> io::Result<Vec<MappedDrive>> {
        Err(super::unsupported(
            "reading network drives is not implemented",
        ))
    }

    pub(crate) fn connect(_drive: &NetworkDrive) -> io::Result<()> {
        Err(super::unsupported(
            "connecting network drives is not implemented",
        ))
    }

    pub(crate) fn disconnect(_letter: DriveLetter) -> io::Result<()> {
        Err(super::unsupported(
            "disconnecting network drives is not implemented",
        ))
    }

    pub(crate) fn has_password(_path: &str, _user_name: &str) -> io::Result<bool> {
        Err(super::unsupported("no credential store defined"))
    }

    pub(crate) fn store_password(_path: &str, _user_name: &str, _password: &str) -> io::Result<()> {
        Err(super::unsupported("no credential store defined"))
    }

    pub(crate) fn remove_password(_path: &str, _user_name: &str) -> io::Result<bool> {
        Err(super::unsupported("no credential store defined"))
    }
}

pub(crate) mod hosts {
    use std::io;
    use std::path::{Path, PathBuf};

    pub(crate) fn path() -> io::Result<PathBuf> {
        Err(super::unsupported("no hosts file defined"))
    }

    pub(crate) fn read_file(_path: &Path) -> io::Result<Vec<u8>> {
        Err(super::unsupported(
            "reading the hosts file is not implemented",
        ))
    }

    pub(crate) fn write_file(_path: &Path, _content: &[u8]) -> io::Result<()> {
        Err(super::unsupported(
            "changing the hosts file is not implemented",
        ))
    }

    pub(crate) fn clear_dns_cache() -> io::Result<()> {
        Err(super::unsupported(
            "clearing the DNS cache is not implemented",
        ))
    }
}

pub(crate) mod dns {
    use std::io;

    use netmorph_core::adapter::AdapterId;
    use netmorph_core::dns::{DnsSuffixChanges, DnsSuffixState, SystemDnsState};

    pub(crate) fn read_suffix(_adapter: AdapterId) -> io::Result<DnsSuffixState> {
        Err(super::unsupported(
            "reading the DNS suffix is not implemented",
        ))
    }

    pub(crate) fn write_suffix(_adapter: AdapterId, _changes: &DnsSuffixChanges) -> io::Result<()> {
        Err(super::unsupported(
            "changing the DNS suffix is not implemented",
        ))
    }

    pub(crate) fn read_system() -> io::Result<SystemDnsState> {
        Err(super::unsupported(
            "reading the DNS settings is not implemented",
        ))
    }

    pub(crate) fn set_primary_suffix(_suffix: &str) -> io::Result<()> {
        Err(super::unsupported(
            "changing the primary DNS suffix is not implemented",
        ))
    }

    pub(crate) fn set_search_list(_suffixes: &[String]) -> io::Result<()> {
        Err(super::unsupported(
            "changing the DNS search list is not implemented",
        ))
    }
}

pub(crate) mod netbios {
    use std::io;

    use netmorph_core::adapter::AdapterId;
    use netmorph_core::netbios::NetbiosMode;

    pub(crate) fn read(_adapter: AdapterId) -> io::Result<NetbiosMode> {
        Err(super::unsupported("reading NetBIOS is not implemented"))
    }

    pub(crate) fn write(_adapter: AdapterId, _mode: NetbiosMode) -> io::Result<bool> {
        Err(super::unsupported("changing NetBIOS is not implemented"))
    }
}

pub(crate) mod interface_metric {
    use std::io;

    use netmorph_core::adapter::AdapterId;
    use netmorph_core::interface_metric::{InterfaceMetricChanges, InterfaceMetricState};

    pub(crate) fn read(_adapter: AdapterId) -> io::Result<InterfaceMetricState> {
        Err(super::unsupported(
            "reading the interface metric is not implemented",
        ))
    }

    pub(crate) fn write(_adapter: AdapterId, _changes: &InterfaceMetricChanges) -> io::Result<()> {
        Err(super::unsupported(
            "changing the interface metric is not implemented",
        ))
    }
}

pub(crate) mod routes {
    use std::io;

    use netmorph_core::adapter::AdapterId;
    use netmorph_core::routes::{Route, RouteKey};

    pub(crate) fn read(_adapter: AdapterId) -> io::Result<Vec<Route>> {
        Err(super::unsupported("reading routes is not implemented"))
    }

    pub(crate) fn add(_adapter: AdapterId, _route: &Route) -> io::Result<()> {
        Err(super::unsupported("adding routes is not implemented"))
    }

    pub(crate) fn remove(_adapter: AdapterId, _key: &RouteKey) -> io::Result<()> {
        Err(super::unsupported("removing routes is not implemented"))
    }
}

pub(crate) mod addresses {
    use std::io;

    use netmorph_core::addresses::AdapterAddresses;

    pub(crate) fn read() -> io::Result<Vec<AdapterAddresses>> {
        Err(super::unsupported(
            "reading the current addresses is not implemented",
        ))
    }
}

pub(crate) mod autostart {
    use std::io;

    use crate::autostart::AutostartEntry;

    #[derive(Debug)]
    pub(crate) struct Keys;

    impl Keys {
        pub(crate) fn current_user() -> Self {
            Self
        }
    }

    pub(crate) fn read(_keys: &Keys) -> io::Result<Option<AutostartEntry>> {
        Err(super::unsupported(
            "the start with the system is not implemented",
        ))
    }

    pub(crate) fn read_all_users(_keys: &Keys) -> io::Result<Option<AutostartEntry>> {
        Err(super::unsupported(
            "the start with the system is not implemented",
        ))
    }

    pub(crate) fn enable(_keys: &Keys, _command: &str) -> io::Result<()> {
        Err(super::unsupported(
            "the start with the system is not implemented",
        ))
    }

    pub(crate) fn disable(_keys: &Keys) -> io::Result<()> {
        Err(super::unsupported(
            "the start with the system is not implemented",
        ))
    }
}

pub(crate) mod policy {
    use std::io;

    pub(crate) fn read_text(_name: &str) -> io::Result<Option<String>> {
        Err(super::unsupported("reading policies is not implemented"))
    }

    pub(crate) fn read_number(_name: &str) -> io::Result<Option<u32>> {
        Err(super::unsupported("reading policies is not implemented"))
    }
}

pub(crate) mod driver {
    use std::io;

    use netmorph_core::adapter::AdapterId;
    use netmorph_core::driver::DriverProperty;

    pub(crate) fn read(_adapter: AdapterId) -> io::Result<Vec<DriverProperty>> {
        Err(super::unsupported(
            "reading driver properties is not implemented",
        ))
    }

    pub(crate) fn write(
        _adapter: AdapterId,
        _property: &DriverProperty,
        _value: &str,
    ) -> io::Result<()> {
        Err(super::unsupported(
            "changing driver properties is not implemented",
        ))
    }
}

pub(crate) mod mac_address {
    use std::io;

    use netmorph_core::adapter::{AdapterId, MacAddress};
    use netmorph_core::mac_address::MacAddressState;

    pub(crate) fn read(_adapter: AdapterId) -> io::Result<MacAddressState> {
        Err(super::unsupported(
            "reading the MAC address is not implemented",
        ))
    }

    pub(crate) fn write(_adapter: AdapterId, _address: Option<MacAddress>) -> io::Result<()> {
        Err(super::unsupported(
            "changing the MAC address is not implemented",
        ))
    }
}

pub(crate) mod bindings {
    use std::io;

    use netmorph_core::adapter::AdapterId;
    use netmorph_core::bindings::Binding;

    pub(crate) fn read(_adapter: AdapterId, _hidden: bool) -> io::Result<Vec<Binding>> {
        Err(super::unsupported("reading bindings is not implemented"))
    }

    pub(crate) fn set(_adapter: AdapterId, _component: &str, _enabled: bool) -> io::Result<()> {
        Err(super::unsupported("changing bindings is not implemented"))
    }
}

pub(crate) mod network_category {
    use std::io;

    use netmorph_core::adapter::AdapterId;
    use netmorph_core::network_category::{NetworkCategory, NetworkProfile};

    pub(crate) fn read(_adapter: AdapterId) -> io::Result<Vec<NetworkProfile>> {
        Err(super::unsupported(
            "reading the network category is not implemented",
        ))
    }

    pub(crate) fn write(_adapter: AdapterId, _category: NetworkCategory) -> io::Result<()> {
        Err(super::unsupported(
            "changing the network category is not implemented",
        ))
    }

    pub(crate) fn read_all() -> io::Result<Vec<NetworkProfile>> {
        Err(super::unsupported(
            "reading the networks is not implemented",
        ))
    }
}

pub(crate) mod conditions {
    use std::io;
    use std::net::SocketAddr;
    use std::time::Duration;

    use netmorph_core::adapter::MacAddress;
    use netmorph_core::condition::LocalTime;

    pub(crate) fn gateway_macs() -> io::Result<Vec<MacAddress>> {
        Err(super::unsupported(
            "reading the gateways is not implemented",
        ))
    }

    pub(crate) fn vpn_connections() -> io::Result<Vec<String>> {
        Err(super::unsupported(
            "reading the VPN connections is not implemented",
        ))
    }

    pub(crate) fn ping(_target: SocketAddr, _timeout: Duration) -> io::Result<bool> {
        Err(super::unsupported("a ping is not implemented"))
    }

    pub(crate) fn local_time() -> Option<LocalTime> {
        None
    }

    pub(crate) fn user_name() -> io::Result<String> {
        Err(super::unsupported("reading the user is not implemented"))
    }
}

pub(crate) mod connections {
    use std::io;

    use netmorph_core::connections::Connection;

    pub(crate) fn read() -> io::Result<Vec<Connection>> {
        Err(super::unsupported(
            "reading the connections is not implemented",
        ))
    }
}

pub(crate) mod scanner {
    use std::io;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use std::time::Duration;

    use netmorph_core::adapter::MacAddress;
    use netmorph_core::scanner::Arp;

    pub(crate) fn arp(_address: Ipv4Addr) -> Arp {
        Arp::NotLocal
    }

    pub(crate) fn ping(_target: SocketAddr, _timeout: Duration) -> io::Result<Option<u32>> {
        Err(super::unsupported("a ping is not implemented"))
    }

    pub(crate) fn neighbors() -> io::Result<Vec<(IpAddr, MacAddress)>> {
        Err(super::unsupported(
            "reading the neighbor cache is not implemented",
        ))
    }

    pub(crate) fn name(_address: IpAddr) -> Option<String> {
        None
    }

    pub(crate) fn shares(_address: IpAddr) -> io::Result<Vec<String>> {
        Err(super::unsupported("reading shares is not implemented"))
    }
}

pub(crate) mod http {
    use std::io;
    use std::time::Duration;

    pub(crate) fn get(
        _host: &str,
        _path: &str,
        _timeout: Duration,
        _limit: usize,
    ) -> io::Result<Vec<u8>> {
        Err(super::unsupported("downloads are not implemented"))
    }

    pub(crate) fn redirection(_host: &str, _path: &str, _timeout: Duration) -> io::Result<String> {
        Err(super::unsupported("downloads are not implemented"))
    }
}

pub(crate) mod sessions {
    use std::io;

    pub(crate) fn signed_in_users() -> io::Result<Vec<String>> {
        Err(super::unsupported(
            "reading who is signed in is not implemented",
        ))
    }

    pub(crate) fn running_in(_program: &str) -> io::Result<Vec<u32>> {
        Err(super::unsupported("listing processes is not implemented"))
    }

    pub(crate) fn start_in(
        _session: u32,
        _program: &std::path::Path,
        _arguments: &str,
    ) -> io::Result<()> {
        Err(super::unsupported(
            "starting programs in a session is not implemented",
        ))
    }
}

pub(crate) mod wifi {
    use std::time::Duration;

    use netmorph_core::wifi::{AccessPoint, ScanError};

    fn unsupported() -> ScanError {
        ScanError::Other(format!(
            "listing access points is not implemented for {}",
            std::env::consts::OS
        ))
    }

    pub(crate) fn access_points() -> Result<Vec<AccessPoint>, ScanError> {
        Err(unsupported())
    }

    pub(crate) fn scan(_timeout: Duration) -> Result<Vec<AccessPoint>, ScanError> {
        Err(unsupported())
    }

    pub(crate) mod profiles {
        use std::time::Duration;

        use netmorph_core::adapter::{AdapterId, MacAddress};
        use netmorph_core::wifi_options::WifiLink;
        use netmorph_core::wifi_profile::{ProfileError, ProfileScope, WifiInterface, WlanProfile};

        fn unsupported() -> ProfileError {
            ProfileError::Other(format!(
                "Wi-Fi profiles are not implemented for {}",
                std::env::consts::OS
            ))
        }

        pub(crate) fn interfaces() -> Result<Vec<WifiInterface>, ProfileError> {
            Err(unsupported())
        }

        pub(crate) fn profiles() -> Result<Vec<WlanProfile>, ProfileError> {
            Err(unsupported())
        }

        pub(crate) fn profile_xml(
            _interface: AdapterId,
            _name: &str,
        ) -> Result<String, ProfileError> {
            Err(unsupported())
        }

        pub(crate) fn set_profile(
            _interface: AdapterId,
            _xml: &str,
            _scope: ProfileScope,
            _overwrite: bool,
        ) -> Result<(), ProfileError> {
            Err(unsupported())
        }

        pub(crate) fn delete_profile(
            _interface: AdapterId,
            _name: &str,
        ) -> Result<(), ProfileError> {
            Err(unsupported())
        }

        pub(crate) fn move_profile(
            _interface: AdapterId,
            _name: &str,
            _position: u32,
        ) -> Result<(), ProfileError> {
            Err(unsupported())
        }

        pub(crate) fn connect(
            _interface: AdapterId,
            _profile: &str,
            _bssid: Option<MacAddress>,
            _timeout: Duration,
        ) -> Result<(), ProfileError> {
            Err(unsupported())
        }

        pub(crate) fn disconnect(
            _interface: AdapterId,
            _timeout: Duration,
        ) -> Result<(), ProfileError> {
            Err(unsupported())
        }

        pub(crate) fn links() -> Result<Vec<WifiLink>, ProfileError> {
            Err(unsupported())
        }

        pub(crate) fn set_radio(_interface: AdapterId, _on: bool) -> Result<(), ProfileError> {
            Err(unsupported())
        }
    }
}

pub(crate) mod windows_pages {
    use std::io;

    use netmorph_core::windows_pages::WindowsPage;

    pub(crate) fn open(_page: WindowsPage) -> io::Result<()> {
        Err(super::unsupported(
            "opening the Windows settings is not implemented",
        ))
    }
}

pub(crate) mod password_prompt {
    use std::io;

    pub(crate) struct EchoOff;

    impl EchoOff {
        pub(crate) fn new() -> io::Result<Self> {
            Err(super::unsupported("no hidden input"))
        }
    }
}

pub(crate) mod data_protection {
    use std::io;

    pub(crate) fn encrypt(_plain: &[u8]) -> io::Result<Vec<u8>> {
        Err(super::unsupported("encryption is not implemented"))
    }

    pub(crate) fn decrypt(_encrypted: &[u8]) -> io::Result<Vec<u8>> {
        Err(super::unsupported("decryption is not implemented"))
    }
}
