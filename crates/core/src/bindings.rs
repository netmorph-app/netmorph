// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Setting `bindings`: protocols and services bound to the adapter of a
//! subprofile, such as IPv6 or file and printer sharing.
//!
//! [`apply`] switches only the listed components that differ; the others
//! stay as they are. Design:
//! `docs/network.md#setting-bindings`.

use netmorph_i18n::tr;
use serde::{Deserialize, Serialize};

use crate::activation::{StepOutcome, StepStatus};
use crate::setting::SettingIssue;

/// Component of IPv4.
pub const IPV4_COMPONENT: &str = "ms_tcpip";

/// Component of IPv6.
pub const IPV6_COMPONENT: &str = "ms_tcpip6";

/// One component the setting switches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BindingValue {
    /// ID of the component, e.g. `ms_tcpip6`.
    pub component: String,
    /// Whether it is bound to the adapter.
    pub enabled: bool,
    /// Name Windows showed, for display only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl BindingValue {
    /// A component without display name.
    pub fn new(component: impl Into<String>, enabled: bool) -> Self {
        Self {
            component: component.into(),
            enabled,
            name: None,
        }
    }

    /// Name and state for the user, e.g. `ms_tcpip6 off`.
    pub fn label(&self) -> String {
        format!(
            "{} {}",
            self.name.as_deref().unwrap_or(&self.component),
            on_off(self.enabled)
        )
    }
}

fn on_off(enabled: bool) -> &'static str {
    if enabled {
        tr!("common.on-lower")
    } else {
        tr!("common.off-lower")
    }
}

/// The setting kind `bindings`. In the file:
///
/// ```json
/// { "kind": "bindings", "bindings": [
///     { "component": "ms_tcpip6", "enabled": false, "name": "Internet Protocol Version 6 (TCP/IPv6)" }
///   ], "apply": true }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BindingsSetting {
    /// The components to switch; the others stay as they are.
    #[serde(default)]
    pub bindings: Vec<BindingValue>,
}

impl BindingsSetting {
    /// Title of the step, e.g. `Bindings ms_tcpip6 off +1`.
    pub fn describe(&self) -> String {
        match self.bindings.as_slice() {
            [] => tr!("bindings.bindings-none").to_owned(),
            [first] => tr!("bindings.first", first = first.label()),
            [first, rest @ ..] => tr!(
                "bindings.first-and-more",
                first = first.label(),
                count = rest.len()
            ),
        }
    }

    /// Errors and warnings of the setting.
    pub fn validate(&self) -> Vec<SettingIssue> {
        let mut issues = Vec::new();
        for (index, binding) in self.bindings.iter().enumerate() {
            let component = binding.component.trim();
            if component.is_empty() {
                issues.push(SettingIssue::error(tr!(
                    "bindings.binding-has-no-component",
                    index = index + 1
                )));
                continue;
            }
            let first = self.bindings[..index]
                .iter()
                .all(|other| !other.component.trim().eq_ignore_ascii_case(component));
            if first
                && self.bindings[index + 1..]
                    .iter()
                    .any(|other| other.component.trim().eq_ignore_ascii_case(component))
            {
                issues.push(SettingIssue::error(tr!(
                    "bindings.component-is-listed-twice",
                    component
                )));
            }
        }
        let disabled = |component: &str| {
            self.bindings.iter().any(|binding| {
                binding.component.trim().eq_ignore_ascii_case(component) && !binding.enabled
            })
        };
        if disabled(IPV4_COMPONENT) && disabled(IPV6_COMPONENT) {
            issues.push(SettingIssue::warning(tr!(
                "bindings.neither-ipv4-nor-ipv6-stays"
            )));
        }
        issues
    }

    /// The setting for the current state: every binding with its state.
    pub fn from_state(bindings: &[Binding]) -> Self {
        Self {
            bindings: bindings.iter().map(Binding::value).collect(),
        }
    }
}

/// A component bound to an adapter, as Windows reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    /// ID of the component.
    pub component: String,
    /// Name Windows shows.
    pub name: String,
    /// Whether it is bound.
    pub enabled: bool,
}

impl Binding {
    /// The binding as a [`BindingValue`] with its name.
    pub fn value(&self) -> BindingValue {
        BindingValue {
            component: self.component.clone(),
            enabled: self.enabled,
            name: Some(self.name.clone()),
        }
    }
}

/// The binding of a component, compared without case.
pub fn find<'a>(bindings: &'a [Binding], component: &str) -> Option<&'a Binding> {
    bindings
        .iter()
        .find(|binding| binding.component.eq_ignore_ascii_case(component.trim()))
}

/// Reads and switches the bindings of one adapter.
pub trait BindingsInterface {
    /// All bindings of the adapter, hidden components included.
    fn read(&self) -> Result<Vec<Binding>, String>;

    /// Binds or unbinds a component.
    fn set(&self, component: &str, enabled: bool) -> Result<(), String>;
}

/// Applies the setting to an adapter.
///
/// Fails without switching anything if the adapter lacks a component.
/// Switches only what differs; with nothing to switch the step is skipped.
pub fn apply(setting: &BindingsSetting, interface: &impl BindingsInterface) -> StepOutcome {
    let issues = setting.validate();
    if let Some(error) = issues.iter().find(|issue| issue.is_error()) {
        return StepOutcome::failed(error.message.clone());
    }
    let bindings = match interface.read() {
        Ok(bindings) => bindings,
        Err(error) => return StepOutcome::failed(tr!("common.cannot-read-the-bindings", error)),
    };
    let mut changes = Vec::new();
    let mut missing = Vec::new();
    for wanted in &setting.bindings {
        match find(&bindings, &wanted.component) {
            Some(binding) if binding.enabled != wanted.enabled => {
                changes.push((binding, wanted.enabled));
            }
            Some(_) => {}
            None => missing.push(format!(
                "'{}'",
                wanted.name.as_deref().unwrap_or(wanted.component.trim())
            )),
        }
    }
    if !missing.is_empty() {
        return StepOutcome::failed(tr!(
            "bindings.the-adapter-has-no-binding",
            missing = missing.join(", ")
        ));
    }
    let warnings: Vec<String> = issues.into_iter().map(|issue| issue.message).collect();
    if changes.is_empty() {
        return StepOutcome {
            status: StepStatus::Skipped,
            message: (!warnings.is_empty()).then(|| warnings.join("; ")),
        };
    }
    let mut done = Vec::new();
    for (binding, enabled) in changes {
        if let Err(error) = interface.set(&binding.component, enabled) {
            let before = if done.is_empty() {
                String::new()
            } else {
                tr!("bindings.switched-before", done = done.join(", "))
            };
            return StepOutcome::failed(tr!(
                "bindings.switching-failed",
                name = binding.name,
                state = on_off(enabled),
                error,
                before
            ));
        }
        done.push(format!("{} {}", binding.name, on_off(enabled)));
    }
    let summary = done.join(", ");
    if warnings.is_empty() {
        StepOutcome {
            status: StepStatus::Succeeded,
            message: Some(summary),
        }
    } else {
        StepOutcome::warning(format!("{summary}; {}", warnings.join("; ")))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    fn binding(component: &str, name: &str, enabled: bool) -> Binding {
        Binding {
            component: component.to_owned(),
            name: name.to_owned(),
            enabled,
        }
    }

    struct Fake(RefCell<Vec<Binding>>);

    impl Fake {
        fn new() -> Self {
            Self(RefCell::new(vec![
                binding("ms_tcpip", "IPv4", true),
                binding("ms_tcpip6", "IPv6", true),
                binding("ms_server", "File and printer sharing", true),
            ]))
        }
    }

    impl BindingsInterface for Fake {
        fn read(&self) -> Result<Vec<Binding>, String> {
            Ok(self.0.borrow().clone())
        }

        fn set(&self, component: &str, enabled: bool) -> Result<(), String> {
            for binding in self.0.borrow_mut().iter_mut() {
                if binding.component == component {
                    binding.enabled = enabled;
                }
            }
            Ok(())
        }
    }

    fn setting(values: &[(&str, bool)]) -> BindingsSetting {
        BindingsSetting {
            bindings: values
                .iter()
                .map(|&(component, enabled)| BindingValue::new(component, enabled))
                .collect(),
        }
    }

    #[test]
    fn name_is_written_only_if_known() {
        let setting = BindingsSetting {
            bindings: vec![
                BindingValue::new("ms_tcpip6", false),
                binding("ms_server", "Sharing", true).value(),
            ],
        };
        let text = serde_json::to_string(&setting).unwrap();
        assert_eq!(
            text,
            r#"{"bindings":[{"component":"ms_tcpip6","enabled":false},{"component":"ms_server","enabled":true,"name":"Sharing"}]}"#
        );
        assert_eq!(
            serde_json::from_str::<BindingsSetting>(&text).unwrap(),
            setting
        );
        assert_eq!(setting.describe(), "Bindings ms_tcpip6 off +1");
    }

    #[test]
    fn components_are_checked() {
        let issues = setting(&[(" ", true), ("ms_tcpip", false), ("MS_TCPIP", true)]).validate();
        let messages: Vec<&str> = issues.iter().map(|issue| issue.message.as_str()).collect();
        assert_eq!(
            messages,
            [
                "binding 1 has no component",
                "component 'ms_tcpip' is listed twice"
            ]
        );
        let both = setting(&[("ms_tcpip", false), ("ms_tcpip6", false)]).validate();
        assert_eq!(both.len(), 1);
        assert!(!both[0].is_error());
    }

    #[test]
    fn only_differing_components_are_switched() {
        let fake = Fake::new();
        let wanted = setting(&[("MS_TCPIP6", false), ("ms_tcpip", true)]);
        assert_eq!(
            apply(&wanted, &fake),
            StepOutcome {
                status: StepStatus::Succeeded,
                message: Some("IPv6 off".to_owned()),
            }
        );
        assert!(!fake.0.borrow()[1].enabled);
        assert_eq!(apply(&wanted, &fake).status, StepStatus::Skipped);
    }

    #[test]
    fn a_missing_component_changes_nothing() {
        let fake = Fake::new();
        let outcome = apply(
            &setting(&[("ms_tcpip6", false), ("ms_lltdio", true)]),
            &fake,
        );
        assert_eq!(
            outcome,
            StepOutcome::failed("the adapter has no binding for 'ms_lltdio'; nothing changed")
        );
        assert!(fake.0.borrow()[1].enabled);
    }

    #[test]
    fn capturing_takes_every_binding() {
        let state = [
            binding("ms_tcpip", "IPv4", true),
            binding("ms_lldp", "LLDP", false),
        ];
        let setting = BindingsSetting::from_state(&state);
        assert_eq!(setting.bindings.len(), 2);
        assert_eq!(setting.bindings[1].label(), "LLDP off");
    }
}
