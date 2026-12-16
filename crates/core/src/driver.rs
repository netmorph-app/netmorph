// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Setting `driver-properties`: advanced properties of the driver of the
//! adapter of a subprofile, such as speed and duplex or jumbo packets.
//!
//! The driver says which properties it has and which values they take
//! ([`DriverProperty`]). [`apply`] checks the wanted values against them,
//! writes only those that differ and restarts the adapter once, so that the
//! driver takes them up. Design:
//! `docs/network.md#setting-driver-properties`.

use std::fmt;

use netmorph_i18n::tr;
use serde::{Deserialize, Serialize};

use crate::activation::{StepOutcome, StepStatus};
use crate::setting::SettingIssue;

/// Keywords of the properties named in R-18, in the order the editor shows
/// them on top and capturing takes them. Compared without case.
pub const COMMON_KEYWORDS: [&str; 4] = ["*SpeedDuplex", "*JumboPacket", "*FlowControl", "VlanID"];

/// Keyword of the MAC address, which has a setting kind of its own.
pub const NETWORK_ADDRESS_KEYWORD: &str = "NetworkAddress";

/// One property the setting sets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PropertyValue {
    /// Name of the value in the registry, e.g. `*JumboPacket`.
    pub keyword: String,
    /// The value as the registry holds it, e.g. `9014`.
    pub value: String,
    /// Name of the property the driver showed, for display only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Name of the value the driver showed, for display only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_name: Option<String>,
}

impl PropertyValue {
    /// A property without display names.
    pub fn new(keyword: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            keyword: keyword.into(),
            value: value.into(),
            name: None,
            value_name: None,
        }
    }

    /// Name and value for the user, e.g. `Jumbo Packet 9014 Bytes`.
    pub fn label(&self) -> String {
        format!(
            "{} {}",
            self.name.as_deref().unwrap_or(&self.keyword),
            self.value_name.as_deref().unwrap_or(&self.value)
        )
    }
}

/// The setting kind `driver-properties`. In the file:
///
/// ```json
/// { "kind": "driver-properties", "properties": [
///     { "keyword": "*JumboPacket", "value": "9014", "name": "Jumbo Packet", "valueName": "9014 Bytes" }
///   ], "apply": true }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DriverPropertiesSetting {
    /// The properties to set; the others stay as they are.
    #[serde(default)]
    pub properties: Vec<PropertyValue>,
}

impl DriverPropertiesSetting {
    /// Title of the step, e.g. `Driver properties Jumbo Packet 9014 Bytes +1`.
    pub fn describe(&self) -> String {
        match self.properties.as_slice() {
            [] => tr!("driver.driver-properties-none").to_owned(),
            [first] => tr!("driver.first", first = first.label()),
            [first, rest @ ..] => tr!(
                "driver.first-and-more",
                first = first.label(),
                count = rest.len()
            ),
        }
    }

    /// Errors of the setting.
    pub fn validate(&self) -> Vec<SettingIssue> {
        let mut issues = Vec::new();
        for (index, property) in self.properties.iter().enumerate() {
            let keyword = property.keyword.trim();
            if keyword.is_empty() {
                issues.push(SettingIssue::error(tr!(
                    "driver.driver-property-has-no-keyword",
                    index = index + 1
                )));
                continue;
            }
            if keyword.chars().any(|c| c.is_control() || c == '\\') {
                issues.push(SettingIssue::error(tr!(
                    "driver.driver-property-has-a-keyword",
                    keyword
                )));
            }
            if keyword.eq_ignore_ascii_case(NETWORK_ADDRESS_KEYWORD) {
                issues.push(SettingIssue::error(tr!("driver.the-mac-address-is-set")));
            }
            if property.value.trim().is_empty() {
                issues.push(SettingIssue::error(tr!(
                    "driver.driver-property-has-no-value",
                    keyword
                )));
            }
            let first = self.properties[..index]
                .iter()
                .all(|other| !other.keyword.trim().eq_ignore_ascii_case(keyword));
            if first
                && self.properties[index + 1..]
                    .iter()
                    .any(|other| other.keyword.trim().eq_ignore_ascii_case(keyword))
            {
                issues.push(SettingIssue::error(tr!(
                    "driver.driver-property-is-listed-twice",
                    keyword
                )));
            }
        }
        issues
    }

    /// The setting for the current state: the [`COMMON_KEYWORDS`] the driver
    /// has, with their value or the default of the driver. Fails if the
    /// driver has none of them.
    pub fn from_driver(properties: &[DriverProperty]) -> Result<(Self, Vec<String>), String> {
        let mut taken = Vec::new();
        let mut dropped = Vec::new();
        for keyword in COMMON_KEYWORDS {
            let Some(property) = find(properties, keyword) else {
                continue;
            };
            match property.current() {
                Some(value) => taken.push(property.value(value)),
                None => dropped.push(tr!("driver.has-no-value", name = property.name)),
            }
        }
        if taken.is_empty() && dropped.is_empty() {
            return Err(tr!("driver.the-driver-has-none-of").to_owned());
        }
        Ok((Self { properties: taken }, dropped))
    }
}

/// Which values a property of the driver takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValueRange {
    /// One of a list.
    Choice(Vec<Choice>),
    /// A whole number from `min` to `max` in steps of `step` from `min`,
    /// written in the registry with `base` 10 or 16.
    Number {
        /// Smallest value.
        min: i64,
        /// Largest value.
        max: i64,
        /// Distance between two allowed values, at least 1.
        step: i64,
        /// 10 or 16.
        base: u32,
    },
    /// Any text.
    Text,
}

/// One value of a [`ValueRange::Choice`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// As the registry holds it.
    pub value: String,
    /// As the driver shows it.
    pub name: String,
}

/// A property the driver of an adapter offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriverProperty {
    /// Name of the value in the registry.
    pub keyword: String,
    /// Name the driver shows.
    pub name: String,
    /// The value in the registry, None if it has none and the driver uses
    /// its default.
    pub value: Option<String>,
    /// The default of the driver.
    pub default: Option<String>,
    /// The values the property takes.
    pub range: ValueRange,
}

impl DriverProperty {
    /// The value in effect: the one in the registry, or the default.
    pub fn current(&self) -> Option<&str> {
        self.value.as_deref().or(self.default.as_deref())
    }

    /// Whether `value` is allowed, otherwise why not.
    pub fn check(&self, value: &str) -> Result<(), String> {
        let value = value.trim();
        match &self.range {
            ValueRange::Choice(choices) => {
                if choices.iter().any(|choice| choice.value == value) {
                    Ok(())
                } else {
                    let names: Vec<String> = choices
                        .iter()
                        .map(|choice| format!("{} ({})", choice.value, choice.name))
                        .collect();
                    Err(tr!(
                        "driver.takes-values-not",
                        name = self.name,
                        names = names.join(", "),
                        value
                    ))
                }
            }
            &ValueRange::Number {
                min,
                max,
                step,
                base,
            } => {
                let range = if step > 1 {
                    tr!("driver.to-in-steps-of", min, max, step)
                } else {
                    tr!("driver.to", min, max)
                };
                match parse_number(value, base) {
                    Some(number)
                        if (min..=max).contains(&number) && (number - min) % step.max(1) == 0 =>
                    {
                        Ok(())
                    }
                    _ => Err(tr!(
                        "driver.takes-range-not",
                        name = self.name,
                        range,
                        value
                    )),
                }
            }
            ValueRange::Text => Ok(()),
        }
    }

    /// Whether `value` is the value in effect.
    pub fn holds(&self, value: &str) -> bool {
        let Some(current) = self.current() else {
            return false;
        };
        match self.range {
            ValueRange::Number { base, .. } => {
                match (
                    parse_number(current, base),
                    parse_number(value.trim(), base),
                ) {
                    (Some(current), Some(wanted)) => current == wanted,
                    _ => current.trim() == value.trim(),
                }
            }
            _ => current.trim() == value.trim(),
        }
    }

    /// How the driver shows `value`: the name of a choice, else the value.
    pub fn show(&self, value: &str) -> String {
        if let ValueRange::Choice(choices) = &self.range
            && let Some(choice) = choices.iter().find(|choice| choice.value == value.trim())
        {
            return choice.name.clone();
        }
        value.trim().to_owned()
    }

    /// `value` as a [`PropertyValue`] of this property, with its names.
    pub fn value(&self, value: &str) -> PropertyValue {
        PropertyValue {
            keyword: self.keyword.clone(),
            value: value.trim().to_owned(),
            name: Some(self.name.clone()),
            value_name: Some(self.show(value)),
        }
    }

    /// Whether the property is one of [`COMMON_KEYWORDS`].
    pub fn is_common(&self) -> bool {
        common_rank(&self.keyword).is_some()
    }
}

/// Position of a keyword in [`COMMON_KEYWORDS`].
pub fn common_rank(keyword: &str) -> Option<usize> {
    COMMON_KEYWORDS
        .iter()
        .position(|common| common.eq_ignore_ascii_case(keyword))
}

/// The properties in the order the editor shows them: those of
/// [`COMMON_KEYWORDS`] first, the others by name.
pub fn sort_for_display(properties: &mut [DriverProperty]) {
    properties.sort_by(|a, b| {
        let rank = |property: &DriverProperty| common_rank(&property.keyword).unwrap_or(usize::MAX);
        rank(a)
            .cmp(&rank(b))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
}

/// The property with this keyword, compared without case.
pub fn find<'a>(properties: &'a [DriverProperty], keyword: &str) -> Option<&'a DriverProperty> {
    properties
        .iter()
        .find(|property| property.keyword.eq_ignore_ascii_case(keyword.trim()))
}

fn parse_number(text: &str, base: u32) -> Option<i64> {
    i64::from_str_radix(text.trim(), if base == 16 { 16 } else { 10 }).ok()
}

/// Reads and changes the advanced properties of the driver of one adapter.
pub trait DriverInterface {
    /// The properties the driver offers.
    fn read(&self) -> Result<Vec<DriverProperty>, String>;

    /// Writes one value without restarting the adapter.
    fn write(&self, property: &DriverProperty, value: &str) -> Result<(), String>;

    /// Restarts the adapter, so that the driver takes up the values.
    fn restart(&self) -> Result<(), String>;
}

/// Applies the setting to an adapter.
///
/// Fails without writing if the driver lacks a property or a value is out
/// of its range. Writes only what differs, then restarts the adapter once.
/// With nothing to change the step is skipped.
pub fn apply(setting: &DriverPropertiesSetting, driver: &impl DriverInterface) -> StepOutcome {
    if let Some(error) = setting.validate().into_iter().find(SettingIssue::is_error) {
        return StepOutcome::failed(error.message);
    }
    let properties = match driver.read() {
        Ok(properties) => properties,
        Err(error) => {
            return StepOutcome::failed(tr!("common.cannot-read-the-properties-of", error));
        }
    };
    let mut changes = Vec::new();
    let mut problems = Vec::new();
    for wanted in &setting.properties {
        let Some(property) = find(&properties, &wanted.keyword) else {
            problems.push(tr!(
                "driver.the-driver-has-no-property",
                keyword = wanted.name.as_deref().unwrap_or(wanted.keyword.trim())
            ));
            continue;
        };
        if let Err(error) = property.check(&wanted.value) {
            problems.push(error);
            continue;
        }
        if !property.holds(&wanted.value) {
            changes.push((property, wanted.value.trim()));
        }
    }
    if !problems.is_empty() {
        return StepOutcome::failed(tr!(
            "driver.nothing-changed",
            problems = problems.join("; ")
        ));
    }
    if changes.is_empty() {
        return StepOutcome {
            status: StepStatus::Skipped,
            message: None,
        };
    }
    let mut written = Vec::new();
    for (property, value) in &changes {
        if let Err(error) = driver.write(property, value) {
            let done = if written.is_empty() {
                String::new()
            } else {
                tr!("driver.changed-before", written = written.join(", "))
            };
            return StepOutcome::failed(tr!(
                "driver.setting-failed",
                name = property.name,
                error,
                done
            ));
        }
        written.push(format!("{} {}", property.name, property.show(value)));
    }
    let summary = written.join(", ");
    match driver.restart() {
        Ok(()) => StepOutcome {
            status: StepStatus::Succeeded,
            message: Some(tr!("driver.adapter-restarted", summary)),
        },
        Err(error) => StepOutcome::warning(tr!(
            "driver.restarting-the-adapter-failed-the",
            summary,
            error
        )),
    }
}

impl fmt::Display for PropertyValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    fn choice() -> DriverProperty {
        DriverProperty {
            keyword: "*SpeedDuplex".to_owned(),
            name: "Speed & Duplex".to_owned(),
            value: Some("0".to_owned()),
            default: Some("0".to_owned()),
            range: ValueRange::Choice(vec![
                Choice {
                    value: "0".to_owned(),
                    name: "Auto Negotiation".to_owned(),
                },
                Choice {
                    value: "6".to_owned(),
                    name: "1.0 Gbps Full Duplex".to_owned(),
                },
            ]),
        }
    }

    fn number() -> DriverProperty {
        DriverProperty {
            keyword: "*JumboPacket".to_owned(),
            name: "Jumbo Packet".to_owned(),
            value: None,
            default: Some("1514".to_owned()),
            range: ValueRange::Number {
                min: 1514,
                max: 9014,
                step: 500,
                base: 10,
            },
        }
    }

    struct Fake {
        properties: RefCell<Vec<DriverProperty>>,
        restarts: RefCell<u32>,
        fail_write: bool,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                properties: RefCell::new(vec![choice(), number()]),
                restarts: RefCell::new(0),
                fail_write: false,
            }
        }
    }

    impl DriverInterface for Fake {
        fn read(&self) -> Result<Vec<DriverProperty>, String> {
            Ok(self.properties.borrow().clone())
        }

        fn write(&self, property: &DriverProperty, value: &str) -> Result<(), String> {
            if self.fail_write {
                return Err("access denied".to_owned());
            }
            for candidate in self.properties.borrow_mut().iter_mut() {
                if candidate.keyword == property.keyword {
                    candidate.value = Some(value.to_owned());
                }
            }
            Ok(())
        }

        fn restart(&self) -> Result<(), String> {
            *self.restarts.borrow_mut() += 1;
            Ok(())
        }
    }

    fn setting(values: &[(&str, &str)]) -> DriverPropertiesSetting {
        DriverPropertiesSetting {
            properties: values
                .iter()
                .map(|&(keyword, value)| PropertyValue::new(keyword, value))
                .collect(),
        }
    }

    #[test]
    fn names_are_written_only_if_known() {
        let setting = DriverPropertiesSetting {
            properties: vec![PropertyValue::new("*FlowControl", "3"), choice().value("6")],
        };
        let text = serde_json::to_string(&setting).unwrap();
        assert_eq!(
            text,
            r#"{"properties":[{"keyword":"*FlowControl","value":"3"},{"keyword":"*SpeedDuplex","value":"6","name":"Speed & Duplex","valueName":"1.0 Gbps Full Duplex"}]}"#
        );
        assert_eq!(
            serde_json::from_str::<DriverPropertiesSetting>(&text).unwrap(),
            setting
        );
        assert_eq!(
            serde_json::from_str::<DriverPropertiesSetting>("{}").unwrap(),
            DriverPropertiesSetting::default()
        );
        assert_eq!(setting.describe(), "Driver properties *FlowControl 3 +1");
    }

    #[test]
    fn keywords_and_values_are_checked() {
        let messages = |setting: DriverPropertiesSetting| -> Vec<String> {
            setting
                .validate()
                .into_iter()
                .map(|issue| {
                    assert!(issue.is_error());
                    issue.message
                })
                .collect()
        };
        assert!(messages(setting(&[("*JumboPacket", "9014")])).is_empty());
        assert_eq!(
            messages(setting(&[
                (" ", "1"),
                ("A\\B", "1"),
                ("networkaddress", "1")
            ])),
            [
                "driver property 1 has no keyword",
                "driver property 'A\\B' has a keyword with a control character or '\\'",
                "the MAC address is set with the setting 'mac-address', not as a driver property",
            ]
        );
        assert_eq!(
            messages(setting(&[
                ("VlanID", " "),
                ("vlanid", "1"),
                ("VLANID", "2")
            ])),
            [
                "driver property 'VlanID' has no value",
                "driver property 'VlanID' is listed twice",
            ]
        );
    }

    #[test]
    fn values_are_checked_against_the_driver() {
        assert_eq!(choice().check("6"), Ok(()));
        assert_eq!(
            choice().check("5").unwrap_err(),
            "Speed & Duplex takes 0 (Auto Negotiation), 6 (1.0 Gbps Full Duplex), not 5"
        );
        assert_eq!(number().check("4014"), Ok(()));
        assert_eq!(
            number().check("4000").unwrap_err(),
            "Jumbo Packet takes 1514 to 9014 in steps of 500, not 4000"
        );
        assert!(number().check("9514").is_err());
        assert!(number().check("big").is_err());
        let hex = DriverProperty {
            range: ValueRange::Number {
                min: 0,
                max: 0xFF,
                step: 1,
                base: 16,
            },
            ..number()
        };
        assert_eq!(hex.check("FF"), Ok(()));
        assert!(hex.check("100").is_err());
        assert!(number().holds("1514"), "the default is in effect");
        assert!(number().holds(" 01514"));
    }

    #[test]
    fn only_differing_values_are_written_and_the_adapter_restarts_once() {
        let fake = Fake::new();
        let wanted = setting(&[("*speedduplex", "6"), ("*JumboPacket", "9014")]);
        let outcome = apply(&wanted, &fake);
        assert_eq!(outcome.status, StepStatus::Succeeded, "{outcome:?}");
        assert_eq!(
            outcome.message.as_deref(),
            Some("Speed & Duplex 1.0 Gbps Full Duplex, Jumbo Packet 9014; adapter restarted")
        );
        assert_eq!(*fake.restarts.borrow(), 1);
        let again = apply(&wanted, &fake);
        assert_eq!(again.status, StepStatus::Skipped);
        assert_eq!(*fake.restarts.borrow(), 1);
    }

    #[test]
    fn unknown_properties_and_values_out_of_range_change_nothing() {
        let fake = Fake::new();
        let outcome = apply(
            &setting(&[
                ("*SpeedDuplex", "6"),
                ("*FlowControl", "3"),
                ("*JumboPacket", "1"),
            ]),
            &fake,
        );
        assert_eq!(
            outcome,
            StepOutcome::failed(
                "the driver has no property '*FlowControl'; Jumbo Packet takes 1514 to 9014 in \
                 steps of 500, not 1; nothing changed"
            )
        );
        assert_eq!(fake.properties.borrow()[0].value.as_deref(), Some("0"));
        assert_eq!(*fake.restarts.borrow(), 0);
    }

    #[test]
    fn a_failed_write_fails_the_step() {
        let fake = Fake {
            fail_write: true,
            ..Fake::new()
        };
        let outcome = apply(&setting(&[("*SpeedDuplex", "6")]), &fake);
        assert_eq!(
            outcome,
            StepOutcome::failed("setting Speed & Duplex failed: access denied")
        );
    }

    #[test]
    fn capturing_takes_the_common_properties() {
        let mut other = choice();
        other.keyword = "*WakeOnMagicPacket".to_owned();
        let (setting, dropped) =
            DriverPropertiesSetting::from_driver(&[other.clone(), number(), choice()]).unwrap();
        assert!(dropped.is_empty());
        assert_eq!(
            setting.properties,
            [choice().value("0"), number().value("1514")]
        );
        assert!(DriverPropertiesSetting::from_driver(&[other]).is_err());
    }

    #[test]
    fn common_properties_are_shown_first() {
        let mut other = choice();
        other.keyword = "*WakeOnMagicPacket".to_owned();
        other.name = "Wake on Magic Packet".to_owned();
        let mut properties = vec![other, number(), choice()];
        sort_for_display(&mut properties);
        let keywords: Vec<&str> = properties.iter().map(|p| p.keyword.as_str()).collect();
        assert_eq!(
            keywords,
            ["*SpeedDuplex", "*JumboPacket", "*WakeOnMagicPacket"]
        );
    }
}
