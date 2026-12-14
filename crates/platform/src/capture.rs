// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The current state of this computer for
//! [`netmorph_core::capture`].
//!
//! Reading needs no administrator rights and no service, so the app and the
//! command line capture settings themselves. Details in
//! `docs/network.md#capturing-the-current-settings`.

use netmorph_core::adapter::{AdapterId, NetworkAdapter};
use netmorph_core::bindings::Binding;
use netmorph_core::capture::StateReader;
use netmorph_core::default_printer::PrinterState;
use netmorph_core::dns::{DnsSuffixState, SystemDnsState};
use netmorph_core::driver::DriverProperty;
use netmorph_core::interface_metric::InterfaceMetricState;
use netmorph_core::ipv4::Ipv4State;
use netmorph_core::ipv6::Ipv6State;
use netmorph_core::mac_address::MacAddressState;
use netmorph_core::netbios::NetbiosMode;
use netmorph_core::network_category::NetworkProfile;
use netmorph_core::network_drives::MappedDrive;
use netmorph_core::proxy::{ProxySetting, WinhttpProxySetting};
use netmorph_core::routes::Route;
use netmorph_core::wifi_connection::{WifiDevice as _, WifiState};

use crate::{
    adapters, bindings, default_printer, dns, driver, hosts, interface_metric, ipv4, ipv6,
    mac_address, netbios, network_category, network_drives, proxy, routes, wifi_connection,
};

/// Reads the state of this computer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LocalState;

impl StateReader for LocalState {
    fn adapters(&self) -> Result<Vec<NetworkAdapter>, String> {
        adapters::list().map_err(|error| error.to_string())
    }

    fn ipv4(&self, adapter: AdapterId) -> Result<Ipv4State, String> {
        ipv4::read(adapter).map_err(|error| error.to_string())
    }

    fn ipv6(&self, adapter: AdapterId) -> Result<Ipv6State, String> {
        ipv6::read(adapter).map_err(|error| error.to_string())
    }

    fn dns_suffix(&self, adapter: AdapterId) -> Result<DnsSuffixState, String> {
        dns::read_suffix(adapter).map_err(|error| error.to_string())
    }

    fn netbios(&self, adapter: AdapterId) -> Result<NetbiosMode, String> {
        netbios::read(adapter).map_err(|error| error.to_string())
    }

    fn interface_metric(&self, adapter: AdapterId) -> Result<InterfaceMetricState, String> {
        interface_metric::read(adapter).map_err(|error| error.to_string())
    }

    fn routes(&self, adapter: AdapterId) -> Result<Vec<Route>, String> {
        routes::read(adapter).map_err(|error| error.to_string())
    }

    fn system_dns(&self) -> Result<SystemDnsState, String> {
        dns::read_system().map_err(|error| error.to_string())
    }

    fn hosts(&self) -> Result<Vec<u8>, String> {
        hosts::read().map_err(|error| error.to_string())
    }

    fn network_drives(&self) -> Result<Vec<MappedDrive>, String> {
        network_drives::read().map_err(|error| error.to_string())
    }

    fn printers(&self) -> Result<PrinterState, String> {
        default_printer::read().map_err(|error| error.to_string())
    }

    fn proxy(&self) -> Result<ProxySetting, String> {
        proxy::read().map_err(|error| error.to_string())
    }

    fn winhttp_proxy(&self) -> Result<WinhttpProxySetting, String> {
        proxy::read_winhttp().map_err(|error| error.to_string())
    }

    fn driver_properties(&self, adapter: AdapterId) -> Result<Vec<DriverProperty>, String> {
        driver::read(adapter).map_err(|error| error.to_string())
    }

    fn mac_address(&self, adapter: AdapterId) -> Result<MacAddressState, String> {
        mac_address::read(adapter).map_err(|error| error.to_string())
    }

    fn bindings(&self, adapter: AdapterId) -> Result<Vec<Binding>, String> {
        bindings::read(adapter, false).map_err(|error| error.to_string())
    }

    fn networks(&self, adapter: AdapterId) -> Result<Vec<NetworkProfile>, String> {
        network_category::read(adapter).map_err(|error| error.to_string())
    }

    fn wifi(&self, adapter: AdapterId) -> Result<WifiState, String> {
        wifi_connection::WifiAdapter(adapter).read()
    }
}
