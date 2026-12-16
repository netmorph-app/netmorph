// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The interface metric through the properties `AutomaticMetric` and
//! `InterfaceMetric` of the CIM class `MSFT_NetIPInterface`, per family.
//! They are written per store, like the switches of the IP settings.
//!
//! IPv4 keeps a fixed metric also in the registry value `InterfaceMetric`
//! of the interface below `Tcpip\Parameters\Interfaces`. Switching to the
//! automatic metric through CIM leaves it, and at the next restart of the
//! adapter it fixes the metric again; so it is deleted.

use std::io;

use netmorph_i18n::tr;
use serde::Deserialize;
use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RegDeleteKeyValueW};
use windows::core::PCWSTR;
use wmi::{Variant, WMIConnection};

use netmorph_core::adapter::AdapterId;
use netmorph_core::interface_metric::{FamilyMetric, InterfaceMetricChanges, InterfaceMetricState};

use super::cim::{STANDARD_CIMV2, cim_error, connect, context};
use super::tcpip::{Family, Interface, set_properties, win32};
use super::util::wide;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct MetricRow {
    automatic_metric: Option<u32>,
    interface_metric: Option<u32>,
}

/// Reads the metric of both families; a family without interface is None.
pub(crate) fn read(id: AdapterId) -> io::Result<InterfaceMetricState> {
    let interface = Interface::new(id)?;
    let cim = connect(STANDARD_CIMV2)?;
    Ok(InterfaceMetricState {
        ipv4: read_family(&cim, &interface, Family::Ipv4)?,
        ipv6: read_family(&cim, &interface, Family::Ipv6)?,
    })
}

fn read_family(
    cim: &WMIConnection,
    interface: &Interface,
    family: Family,
) -> io::Result<Option<FamilyMetric>> {
    let rows: Vec<MetricRow> = cim
        .raw_query(format!(
            "SELECT AutomaticMetric, InterfaceMetric FROM MSFT_NetIPInterface WHERE {}",
            interface.of(family)
        ))
        .map_err(|error| {
            context(
                tr!("interface-metric.reading-the-interface-metric"),
                cim_error(error),
            )
        })?;
    Ok(rows.first().map(|row| FamilyMetric {
        automatic: row.automatic_metric != Some(0),
        metric: row.interface_metric.unwrap_or_default(),
    }))
}

/// Writes the families that change, in the active and the persistent store.
pub(crate) fn write(id: AdapterId, changes: &InterfaceMetricChanges) -> io::Result<()> {
    let interface = Interface::new(id)?;
    let mut cim = connect(STANDARD_CIMV2)?;
    for (family, change) in [(Family::Ipv4, changes.ipv4), (Family::Ipv6, changes.ipv6)] {
        let Some(metric) = change else {
            continue;
        };
        let action = tr!("interface-metric.setting-the-interface-metric");
        // uint8 travels as VT_UI1, uint32 as VT_I4.
        let properties: Vec<(&str, Variant)> = match metric {
            None => vec![("AutomaticMetric", Variant::UI1(1))],
            Some(metric) => vec![
                ("AutomaticMetric", Variant::UI1(0)),
                (
                    "InterfaceMetric",
                    Variant::I4(i32::try_from(metric).map_err(io::Error::other)?),
                ),
            ],
        };
        set_properties(&mut cim, &interface, family, &properties, action)?;
        if metric.is_none() && family == Family::Ipv4 {
            remove_legacy_metric(&interface).map_err(|error| context(action, error))?;
        }
    }
    Ok(())
}

/// Deletes the registry value that keeps a fixed IPv4 metric; a missing
/// value is no error.
fn remove_legacy_metric(interface: &Interface) -> io::Result<()> {
    let key = wide(format!(
        r"SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces\{}",
        interface.braced_guid()
    ));
    let value = wide("InterfaceMetric");
    // SAFETY: key and value are NUL-terminated and outlive the call.
    match unsafe {
        RegDeleteKeyValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key.as_ptr()),
            PCWSTR(value.as_ptr()),
        )
    } {
        ERROR_FILE_NOT_FOUND => Ok(()),
        error => win32(error),
    }
}
