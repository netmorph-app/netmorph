// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Enabling, disabling and restarting an adapter through the methods
//! `Enable`, `Disable` and `Restart` of the CIM class `MSFT_NetAdapter`,
//! which `Enable-NetAdapter`, `Disable-NetAdapter` and `Restart-NetAdapter`
//! use as well. The methods return once the adapter is switched.

use std::io;

use netmorph_core::adapter::AdapterId;
use netmorph_core::adapter_state::AdapterAction;
use serde::Deserialize;
use wmi::Variant;

use super::cim::{STANDARD_CIMV2, cim_error, connect, context};

#[derive(Debug, Deserialize)]
struct AdapterRow {
    #[serde(rename = "__PATH")]
    path: String,
}

pub(crate) fn switch(id: AdapterId, action: AdapterAction) -> io::Result<()> {
    let (method, doing) = match action {
        AdapterAction::Enable => ("Enable", "enabling the adapter"),
        AdapterAction::Disable => ("Disable", "disabling the adapter"),
        AdapterAction::Restart => ("Restart", "restarting the adapter"),
    };
    let cim = connect(STANDARD_CIMV2)?;
    // CIM writes the GUID in braces and upper case.
    let guid = format!("{{{id}}}").to_uppercase();
    let rows: Vec<AdapterRow> = cim
        .raw_query(format!(
            "SELECT __PATH FROM MSFT_NetAdapter WHERE InterfaceGuid = '{guid}'"
        ))
        .map_err(|error| context(doing, cim_error(error)))?;
    let row = rows.first().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("{doing}: the adapter is not installed"),
        )
    })?;
    let output = cim
        .exec_method(&row.path, method, None)
        .map_err(|error| context(doing, cim_error(error)))?;
    match output.map(|output| output.get_property("ReturnValue")) {
        Some(Ok(Variant::UI4(0) | Variant::I4(0))) | None => Ok(()),
        Some(Ok(code)) => Err(io::Error::other(format!(
            "{doing}: MSFT_NetAdapter.{method} returned {code:?}"
        ))),
        Some(Err(error)) => Err(context(doing, cim_error(error))),
    }
}
