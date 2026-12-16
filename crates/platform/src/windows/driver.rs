// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Advanced properties of the driver of an adapter through the CIM class
//! `MSFT_NetAdapterAdvancedPropertySettingData`, as
//! `Get-NetAdapterAdvancedProperty` and `Set-NetAdapterAdvancedProperty`
//! use it. Without query options the class lists the properties with an
//! entry below `Ndi\params` of the driver and a known type.

use std::io;

use netmorph_i18n::tr;
use serde::Deserialize;

use netmorph_core::adapter::AdapterId;
use netmorph_core::driver::{Choice, DriverProperty, ValueRange};

use super::cim::{STANDARD_CIMV2, cim_error, connect, context};
use super::driver_key;

const CLASS: &str = "MSFT_NetAdapterAdvancedPropertySettingData";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PropertyRow {
    #[serde(rename = "InstanceID")]
    instance_id: Option<String>,
    registry_keyword: Option<String>,
    display_name: Option<String>,
    registry_value: Option<Vec<String>>,
    default_registry_value: Option<String>,
    display_parameter_type: Option<u32>,
    valid_registry_values: Option<Vec<String>>,
    valid_display_values: Option<Vec<String>>,
    numeric_parameter_min_value: Option<String>,
    numeric_parameter_max_value: Option<String>,
    numeric_parameter_step_value: Option<String>,
    numeric_parameter_base_value: Option<String>,
}

impl PropertyRow {
    fn into_property(self) -> Option<DriverProperty> {
        let keyword = self
            .registry_keyword
            .filter(|keyword| !keyword.is_empty())?;
        let name = self
            .display_name
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| keyword.clone());
        let number = |text: Option<String>| text.and_then(|text| text.trim().parse::<i64>().ok());
        let range = match self.display_parameter_type {
            Some(5) => ValueRange::Choice(
                self.valid_registry_values
                    .unwrap_or_default()
                    .into_iter()
                    .zip(
                        self.valid_display_values
                            .unwrap_or_default()
                            .into_iter()
                            .map(Some)
                            .chain(std::iter::repeat(None)),
                    )
                    .map(|(value, name)| Choice {
                        name: name.unwrap_or_else(|| value.clone()),
                        value,
                    })
                    .collect(),
            ),
            Some(1..=4) => match (
                number(self.numeric_parameter_min_value),
                number(self.numeric_parameter_max_value),
            ) {
                (Some(min), Some(max)) => ValueRange::Number {
                    min,
                    max,
                    step: number(self.numeric_parameter_step_value)
                        .filter(|step| *step > 0)
                        .unwrap_or(1),
                    base: if number(self.numeric_parameter_base_value) == Some(16) {
                        16
                    } else {
                        10
                    },
                },
                _ => ValueRange::Text,
            },
            _ => ValueRange::Text,
        };
        Some(DriverProperty {
            keyword,
            name,
            value: self
                .registry_value
                .and_then(|values| values.into_iter().next())
                .filter(|value| !value.is_empty()),
            default: self
                .default_registry_value
                .filter(|value| !value.is_empty()),
            range,
        })
    }
}

/// WQL condition for the properties of the adapter.
fn of_adapter(id: AdapterId) -> String {
    // CIM writes the GUID in braces and upper case; `_` and `[` do not occur
    // in it, so LIKE matches it literally.
    let guid = format!("{{{id}}}").to_uppercase();
    format!("InstanceID LIKE '{guid}::%'")
}

/// The properties the driver offers.
pub(crate) fn read(id: AdapterId) -> io::Result<Vec<DriverProperty>> {
    let cim = connect(STANDARD_CIMV2)?;
    let rows: Vec<PropertyRow> = cim
        .raw_query(format!("SELECT * FROM {CLASS} WHERE {}", of_adapter(id)))
        .map_err(|error| {
            context(
                tr!("driver.reading-the-driver-properties"),
                cim_error(error),
            )
        })?;
    Ok(rows
        .into_iter()
        .filter_map(PropertyRow::into_property)
        .collect())
}

/// The properties the drivers of all adapters offer, each with its adapter.
pub(crate) fn read_all() -> io::Result<Vec<(AdapterId, DriverProperty)>> {
    let cim = connect(STANDARD_CIMV2)?;
    let rows: Vec<PropertyRow> =
        cim.raw_query(format!("SELECT * FROM {CLASS}"))
            .map_err(|error| {
                context(
                    tr!("driver.reading-the-driver-properties"),
                    cim_error(error),
                )
            })?;
    Ok(rows
        .into_iter()
        .filter_map(|row| {
            let adapter = super::bindings::instance_adapter(row.instance_id.as_deref()?)?;
            Some((adapter, row.into_property()?))
        })
        .collect())
}

/// Writes one value into the driver key without restarting the adapter, as
/// the provider does for `Set-NetAdapterAdvancedProperty -NoRestart`. The
/// type of an existing value is kept. `PutInstance` is no way here: the
/// provider takes it as `CreateInstance` and answers "already exists".
pub(crate) fn write(id: AdapterId, property: &DriverProperty, value: &str) -> io::Result<()> {
    let action = tr!("driver.setting", name = property.name);
    driver_key::find(id)
        .and_then(|key| driver_key::write_keeping_type(&key, &property.keyword, value))
        .map_err(|error| context(&action, error))
}

/// Deletes the value of a property from the driver key, so that the driver
/// uses its default. For the tests.
#[cfg(test)]
pub(crate) fn delete_value(id: AdapterId, keyword: &str) -> io::Result<()> {
    let key = driver_key::find(id)?;
    driver_key::delete_value(&key, keyword)
}
