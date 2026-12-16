// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Bindings of an adapter through the CIM class
//! `MSFT_NetAdapterBindingSettingData` and its methods `Enable` and
//! `Disable`, as `Get-NetAdapterBinding`, `Enable-NetAdapterBinding` and
//! `Disable-NetAdapterBinding` use them. Without query options the class
//! lists the bindings of components that are not hidden.

use std::io;

use netmorph_i18n::tr;
use serde::Deserialize;
use wmi::Variant;

use netmorph_core::adapter::AdapterId;
use netmorph_core::bindings::Binding;

use super::cim::{STANDARD_CIMV2, cim_error, connect, context};

const CLASS: &str = "MSFT_NetAdapterBindingSettingData";

/// Query option that lists the hidden components too.
const ALL_BINDINGS: &str = "AllBindings";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct BindingRow {
    #[serde(rename = "InstanceID")]
    instance_id: Option<String>,
    #[serde(rename = "ComponentID")]
    component_id: Option<String>,
    display_name: Option<String>,
    enabled: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct PathRow {
    #[serde(rename = "__PATH")]
    path: String,
}

/// WQL condition for the bindings of the adapter.
fn of_adapter(id: AdapterId) -> String {
    // CIM writes the GUID in braces and upper case.
    let guid = format!("{{{id}}}").to_uppercase();
    format!("InstanceID LIKE '{guid}::%'")
}

/// The bindings of the adapter; with `hidden` also those of hidden
/// components.
pub(crate) fn read(id: AdapterId, hidden: bool) -> io::Result<Vec<Binding>> {
    let action = tr!("bindings.reading-the-bindings");
    let mut cim = connect(STANDARD_CIMV2)?;
    if hidden {
        cim.ctx()
            .set_value(ALL_BINDINGS, true)
            .map_err(|error| context(action, cim_error(error)))?;
    }
    let rows: Vec<BindingRow> = cim
        .raw_query(format!(
            "SELECT InstanceID, ComponentID, DisplayName, Enabled FROM {CLASS} WHERE {}",
            of_adapter(id)
        ))
        .map_err(|error| context(action, cim_error(error)))?;
    Ok(rows.into_iter().filter_map(BindingRow::binding).collect())
}

/// The bindings of all adapters to components that are not hidden, each
/// with its adapter.
pub(crate) fn read_all() -> io::Result<Vec<(AdapterId, Binding)>> {
    let cim = connect(STANDARD_CIMV2)?;
    let rows: Vec<BindingRow> = cim
        .raw_query(format!(
            "SELECT InstanceID, ComponentID, DisplayName, Enabled FROM {CLASS}"
        ))
        .map_err(|error| context(tr!("bindings.reading-the-bindings"), cim_error(error)))?;
    Ok(rows
        .into_iter()
        .filter_map(|row| {
            let adapter = instance_adapter(row.instance_id.as_deref()?)?;
            Some((adapter, row.binding()?))
        })
        .collect())
}

/// The adapter of an instance ID of the setting data classes,
/// `{GUID}::name`.
pub(crate) fn instance_adapter(instance_id: &str) -> Option<AdapterId> {
    instance_id.split_once("::")?.0.parse().ok()
}

impl BindingRow {
    fn binding(self) -> Option<Binding> {
        let component = self.component_id.filter(|id| !id.is_empty())?;
        Some(Binding {
            name: self
                .display_name
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| component.clone()),
            component,
            enabled: self.enabled.unwrap_or(false),
        })
    }
}

/// Binds or unbinds a component.
pub(crate) fn set(id: AdapterId, component: &str, enabled: bool) -> io::Result<()> {
    let (method, action) = if enabled {
        ("Enable", tr!("bindings.binding", component))
    } else {
        ("Disable", tr!("bindings.unbinding", component))
    };
    let mut cim = connect(STANDARD_CIMV2)?;
    cim.ctx()
        .set_value(ALL_BINDINGS, true)
        .map_err(|error| context(&action, cim_error(error)))?;
    let guid = format!("{{{id}}}").to_uppercase();
    let instance_id = format!("{guid}::{component}").replace('\'', "\\'");
    let rows: Vec<PathRow> = cim
        .raw_query(format!(
            "SELECT __PATH FROM {CLASS} WHERE InstanceID = '{instance_id}'"
        ))
        .map_err(|error| context(&action, cim_error(error)))?;
    let row = rows.first().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            tr!("bindings.the-adapter-has-no-such", action),
        )
    })?;
    let output = cim
        .exec_method(&row.path, method, None)
        .map_err(|error| context(&action, cim_error(error)))?;
    match output.map(|output| output.get_property("ReturnValue")) {
        Some(Ok(Variant::UI4(0) | Variant::I4(0))) | None => Ok(()),
        Some(Ok(code)) => Err(io::Error::other(tr!(
            "bindings.returned",
            action,
            class = CLASS,
            method,
            code = format_args!("{:?}", code)
        ))),
        Some(Err(error)) => Err(context(&action, cim_error(error))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapter_is_read_from_the_instance_id() {
        let id = instance_adapter("{1A2B3C4D-0000-4000-8000-000000000079}::ms_tcpip").unwrap();
        assert_eq!(id.to_string(), "1a2b3c4d-0000-4000-8000-000000000079");
        assert_eq!(instance_adapter("ms_tcpip"), None);
        assert_eq!(instance_adapter("x::ms_tcpip"), None);
    }
}
