// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The category of the networks of an adapter through the CIM class
//! `MSFT_NetConnectionProfile`, as `Get-NetConnectionProfile` and
//! `Set-NetConnectionProfile` use it. `NetworkCategory` is 0 for public, 1
//! for private and 2 for a domain network.

use std::io;

use netmorph_i18n::tr;
use serde::Deserialize;
use wmi::Variant;

use netmorph_core::adapter::AdapterId;
use netmorph_core::network_category::{NetworkCategory, NetworkProfile, ProfileCategory};

use super::cim::{STANDARD_CIMV2, cim_error, connect, context};
use super::tcpip::Interface;

const CLASS: &str = "MSFT_NetConnectionProfile";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ProfileRow {
    name: Option<String>,
    network_category: Option<u32>,
}

/// The networks Windows identified at the adapter, none if it is not
/// connected.
pub(crate) fn read(id: AdapterId) -> io::Result<Vec<NetworkProfile>> {
    let action = tr!("network-category.reading-the-network");
    let interface = Interface::new(id).map_err(|error| context(action, error))?;
    let cim = connect(STANDARD_CIMV2)?;
    let rows: Vec<ProfileRow> = cim
        .raw_query(format!(
            "SELECT Name, NetworkCategory FROM {CLASS} WHERE InterfaceIndex = {}",
            interface.index
        ))
        .map_err(|error| context(action, cim_error(error)))?;
    profiles(action, rows)
}

/// The networks Windows identified at all connected adapters.
pub(crate) fn read_all() -> io::Result<Vec<NetworkProfile>> {
    let action = tr!("network-category.reading-the-networks");
    let cim = connect(STANDARD_CIMV2)?;
    let rows: Vec<ProfileRow> = cim
        .raw_query(format!("SELECT Name, NetworkCategory FROM {CLASS}"))
        .map_err(|error| context(action, cim_error(error)))?;
    profiles(action, rows)
}

fn profiles(action: &str, rows: Vec<ProfileRow>) -> io::Result<Vec<NetworkProfile>> {
    rows.into_iter()
        .map(|row| {
            let category = match row.network_category {
                Some(0) => ProfileCategory::Public,
                Some(1) => ProfileCategory::Private,
                Some(2) => ProfileCategory::Domain,
                other => {
                    return Err(io::Error::other(tr!(
                        "network-category.unknown-network-category",
                        action,
                        kind = format_args!("{:?}", other)
                    )));
                }
            };
            Ok(NetworkProfile {
                name: row.name.unwrap_or_default(),
                category,
            })
        })
        .collect()
}

/// Gives every network of the adapter the category.
pub(crate) fn write(id: AdapterId, category: NetworkCategory) -> io::Result<()> {
    let action = tr!("network-category.setting-the-network-category");
    let interface = Interface::new(id).map_err(|error| context(action, error))?;
    let cim = connect(STANDARD_CIMV2)?;
    let query = format!(
        "SELECT * FROM {CLASS} WHERE InterfaceIndex = {}",
        interface.index
    );
    let instances = cim
        .exec_query(query.as_str())
        .map_err(|error| context(action, cim_error(error)))?;
    let value = match category {
        NetworkCategory::Public => 0,
        NetworkCategory::Private => 1,
    };
    let mut written = false;
    for instance in instances {
        let instance = instance.map_err(|error| context(action, cim_error(error)))?;
        // uint32 travels as VT_I4.
        instance
            .put_property("NetworkCategory", Variant::I4(value))
            .map_err(|error| context(action, cim_error(error)))?;
        cim.put_instance(&instance)
            .map_err(|error| context(action, cim_error(error)))?;
        written = true;
    }
    if written {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            tr!("network-category.the-adapter-is-not-connected"),
        ))
    }
}
