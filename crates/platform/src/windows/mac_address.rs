// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The own MAC address of an adapter: the value `NetworkAddress` of its
//! driver key, twelve hex digits without separators, which the driver takes
//! up when the adapter starts. The address in use and the one of the
//! hardware come from the adapter list.

use std::io;

use netmorph_core::adapter::{AdapterId, MacAddress};
use netmorph_core::mac_address::MacAddressState;
use netmorph_i18n::tr;

use super::driver_key;

/// Name of the registry value.
const NETWORK_ADDRESS: &str = "NetworkAddress";

pub(crate) fn read(id: AdapterId) -> io::Result<MacAddressState> {
    let key = driver_key::find(id)?;
    let configured =
        driver_key::read_string(&key, NETWORK_ADDRESS)?.filter(|text| !text.trim().is_empty());
    let adapter = crate::adapters::list()?
        .into_iter()
        .find(|adapter| adapter.id == id)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                tr!("mac-address.the-adapter-is-not-installed"),
            )
        })?;
    Ok(MacAddressState {
        configured,
        current: adapter.mac_address,
        hardware: adapter.permanent_mac_address,
    })
}

pub(crate) fn write(id: AdapterId, address: Option<MacAddress>) -> io::Result<()> {
    let key = driver_key::find(id)?;
    match address {
        Some(address) => {
            let digits: String = address
                .bytes()
                .iter()
                .map(|byte| format!("{byte:02X}"))
                .collect();
            driver_key::write_string(&key, NETWORK_ADDRESS, &digits)
        }
        None => driver_key::delete_value(&key, NETWORK_ADDRESS),
    }
}
