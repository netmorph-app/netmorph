// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! DNS suffixes and DNS registration through IP Helper.
//!
//! The suffix and the registration of an adapter go through
//! `GetInterfaceDnsSettings` and `SetInterfaceDnsSettings`: `Domain` is the
//! connection-specific suffix, `RegistrationEnabled` registers the
//! addresses, `RegisterAdapterName` uses the suffix of the adapter when
//! registering. The primary suffix and the search list of the computer go
//! through `GetDnsSettings` and `SetDnsSettings`. Whether the computer is a
//! member of a domain says the CIM class `Win32_ComputerSystem`.

use std::io;

use netmorph_i18n::tr;
use serde::Deserialize;
use windows::Win32::NetworkManagement::IpHelper::{
    DNS_INTERFACE_SETTINGS, DNS_INTERFACE_SETTINGS_VERSION1, DNS_SETTING_DOMAIN,
    DNS_SETTING_REGISTER_ADAPTER_NAME, DNS_SETTING_REGISTRATION_ENABLED, DNS_SETTING_SEARCHLIST,
    DNS_SETTINGS, DNS_SETTINGS_VERSION1, FreeDnsSettings, GetDnsSettings, SetDnsSettings,
    SetInterfaceDnsSettings,
};
use windows::core::PWSTR;

use netmorph_core::adapter::AdapterId;
use netmorph_core::dns::{DnsSuffixChanges, DnsSuffixState, SystemDnsState, split_list};

use super::cim::{CIMV2, cim_error, connect, context};
use super::tcpip::{Interface, owned_string, read_interface_dns, win32};
use super::util::wide;

/// Reads the suffix and the registration of the adapter.
pub(crate) fn read_suffix(id: AdapterId) -> io::Result<DnsSuffixState> {
    let interface = Interface::new(id)?;
    read_interface_dns(&interface, 0, |settings| DnsSuffixState {
        // SAFETY: the string belongs to the settings, which are valid
        // during the call.
        suffix: unsafe { owned_string(settings.Domain) },
        register_addresses: settings.RegistrationEnabled != 0,
        use_suffix_when_registering: settings.RegisterAdapterName != 0,
    })
    .map_err(|error| context(tr!("dns.reading-the-dns-suffix"), error))
}

/// Writes the parts of the suffix and the registration that change.
pub(crate) fn write_suffix(id: AdapterId, changes: &DnsSuffixChanges) -> io::Result<()> {
    let interface = Interface::new(id)?;
    let mut flags = 0;
    let mut domain = wide(changes.suffix.as_deref().unwrap_or_default());
    if changes.suffix.is_some() {
        flags |= u64::from(DNS_SETTING_DOMAIN);
    }
    if changes.register_addresses.is_some() {
        flags |= u64::from(DNS_SETTING_REGISTRATION_ENABLED);
    }
    if changes.use_suffix_when_registering.is_some() {
        flags |= u64::from(DNS_SETTING_REGISTER_ADAPTER_NAME);
    }
    let settings = DNS_INTERFACE_SETTINGS {
        Version: DNS_INTERFACE_SETTINGS_VERSION1,
        Flags: flags,
        Domain: PWSTR(domain.as_mut_ptr()),
        RegistrationEnabled: u32::from(changes.register_addresses.unwrap_or_default()),
        RegisterAdapterName: u32::from(changes.use_suffix_when_registering.unwrap_or_default()),
        ..Default::default()
    };
    // SAFETY: settings is a valid version 1 structure whose Domain points to
    // a NUL-terminated string that outlives the call; the flags select the
    // members that are set.
    win32(unsafe { SetInterfaceDnsSettings(interface.guid, &settings) })
        .map_err(|error| context(tr!("dns.setting-the-dns-suffix"), error))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ComputerRow {
    part_of_domain: Option<bool>,
    domain: Option<String>,
}

/// Reads the primary suffix, the search list and the domain of the
/// computer.
pub(crate) fn read_system() -> io::Result<SystemDnsState> {
    let mut settings = DNS_SETTINGS {
        Version: DNS_SETTINGS_VERSION1,
        ..Default::default()
    };
    // SAFETY: settings is a valid version 1 structure; on success the system
    // allocates its strings, which are freed below.
    win32(unsafe { GetDnsSettings(&mut settings) })
        .map_err(|error| context(tr!("dns.reading-the-dns-settings"), error))?;
    // SAFETY: the strings belong to the settings, which are valid until
    // they are freed below.
    let (primary_suffix, search_list) = unsafe {
        (
            owned_string(settings.Domain),
            owned_string(settings.SearchList),
        )
    };
    // SAFETY: settings was filled by GetDnsSettings and is freed once; its
    // pointers are not used afterwards.
    unsafe { FreeDnsSettings(&mut settings) };
    Ok(SystemDnsState {
        primary_suffix,
        search_list: split_list(&search_list),
        domain: read_domain()?,
    })
}

/// The DNS name of the domain the computer is a member of.
fn read_domain() -> io::Result<Option<String>> {
    let cim = connect(CIMV2)?;
    let rows: Vec<ComputerRow> = cim
        .raw_query("SELECT PartOfDomain, Domain FROM Win32_ComputerSystem")
        .map_err(|error| context(tr!("dns.reading-the-domain-of-the"), cim_error(error)))?;
    Ok(rows
        .into_iter()
        .next()
        .filter(|row| row.part_of_domain == Some(true))
        .and_then(|row| row.domain)
        .filter(|domain| !domain.is_empty()))
}

/// Sets the primary DNS suffix; empty removes it.
pub(crate) fn set_primary_suffix(suffix: &str) -> io::Result<()> {
    let mut domain = wide(suffix);
    set_system(DNS_SETTINGS {
        Version: DNS_SETTINGS_VERSION1,
        Flags: u64::from(DNS_SETTING_DOMAIN),
        Domain: PWSTR(domain.as_mut_ptr()),
        ..Default::default()
    })
    .map_err(|error| context(tr!("dns.setting-the-primary-dns-suffix"), error))
}

/// Sets the search list; empty leaves it to the suffixes.
pub(crate) fn set_search_list(suffixes: &[String]) -> io::Result<()> {
    let mut list = wide(suffixes.join(","));
    set_system(DNS_SETTINGS {
        Version: DNS_SETTINGS_VERSION1,
        Flags: u64::from(DNS_SETTING_SEARCHLIST),
        SearchList: PWSTR(list.as_mut_ptr()),
        ..Default::default()
    })
    .map_err(|error| context(tr!("dns.setting-the-dns-search-list"), error))
}

fn set_system(settings: DNS_SETTINGS) -> io::Result<()> {
    // SAFETY: settings is a valid version 1 structure; the string its flags
    // select points to a NUL-terminated buffer of the caller that outlives
    // the call.
    win32(unsafe { SetDnsSettings(&settings) })
}
