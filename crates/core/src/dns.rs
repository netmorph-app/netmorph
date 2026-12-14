// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! DNS suffixes and DNS registration.
//!
//! - [`DnsSuffixSetting`] is the setting kind `dns-suffix`: the
//!   connection-specific DNS suffix of the adapter of its subprofile and
//!   whether the adapter registers its addresses in DNS.
//! - [`PrimaryDnsSuffixSetting`] is the setting kind `primary-dns-suffix`,
//!   the primary DNS suffix of the computer.
//! - [`DnsSearchListSetting`] is the setting kind `dns-search-list`, the
//!   suffixes the computer appends to names without a domain.
//!
//! The last two concern the computer, not an adapter. Each kind reads,
//! compares and writes through a trait that `netmorph-platform`
//! implements; unchanged values are skipped. Design:
//! `docs/network.md#setting-types`.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::activation::StepOutcome;
use crate::setting::{Plan, SettingIssue, Written, apply_changes};

/// Longest DNS name, without a trailing dot.
pub const MAX_NAME_LEN: usize = 253;

/// Longest label of a DNS name.
pub const MAX_LABEL_LEN: usize = 63;

/// Checks a DNS name such as a suffix: labels of letters, digits, hyphens
/// and underscores separated by dots, at most [`MAX_LABEL_LEN`] characters
/// each, not starting or ending with a hyphen, at most [`MAX_NAME_LEN`] in
/// all. International names are written in their ASCII form (`xn--…`).
pub fn check_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("the name is empty".to_owned());
    }
    if name.len() > MAX_NAME_LEN {
        return Err(format!("{name} is longer than {MAX_NAME_LEN} characters"));
    }
    for label in name.split('.') {
        if label.is_empty() {
            return Err(format!("{name} has an empty part between dots"));
        }
        if label.len() > MAX_LABEL_LEN {
            return Err(format!(
                "{name}: the part {label} is longer than {MAX_LABEL_LEN} characters"
            ));
        }
        if let Some(bad) = label
            .chars()
            .find(|c| !(c.is_ascii_alphanumeric() || *c == '-' || *c == '_'))
        {
            return Err(format!(
                "{name} contains '{bad}', only letters, digits, '-' and '_' are allowed"
            ));
        }
        if label.starts_with('-') || label.ends_with('-') {
            return Err(format!(
                "{name}: the part {label} starts or ends with a hyphen"
            ));
        }
    }
    Ok(())
}

/// Checks a suffix with [`check_name`]; an empty suffix, which stands for
/// none, passes.
pub fn check_suffix(suffix: &str) -> Result<(), String> {
    if suffix.is_empty() {
        Ok(())
    } else {
        check_name(suffix)
    }
}

/// Whether two DNS names are the same; case does not count.
pub fn same_name(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// A suffix for messages: the name, or `none` if it is empty.
fn shown(suffix: &str) -> &str {
    if suffix.is_empty() { "none" } else { suffix }
}

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

const fn yes() -> bool {
    true
}

// --- dns-suffix --------------------------------------------------------

/// The setting kind `dns-suffix`: DNS suffix and DNS registration of the
/// adapter of its subprofile. In the file:
///
/// ```json
/// { "kind": "dns-suffix", "suffix": "plant.example",
///   "registerAddresses": true, "useSuffixWhenRegistering": false,
///   "apply": true }
/// ```
///
/// Without `suffix` the adapter has no suffix of its own; one from DHCP
/// still applies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DnsSuffixSetting {
    /// The connection-specific DNS suffix; empty for none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub suffix: String,
    /// Whether the adapter registers its addresses in DNS.
    #[serde(default = "yes")]
    pub register_addresses: bool,
    /// Whether the registration also uses the name with the suffix of the
    /// adapter.
    #[serde(default)]
    pub use_suffix_when_registering: bool,
}

impl Default for DnsSuffixSetting {
    /// As Windows sets up an adapter: no suffix, addresses registered
    /// without the suffix of the adapter.
    fn default() -> Self {
        Self {
            suffix: String::new(),
            register_addresses: true,
            use_suffix_when_registering: false,
        }
    }
}

impl DnsSuffixSetting {
    /// Title of the step, e.g. `DNS suffix plant.example, registration on`.
    pub fn describe(&self) -> String {
        format!(
            "DNS suffix {}, registration {}",
            shown(&self.suffix),
            on_off(self.register_addresses)
        )
    }

    /// Errors and warnings of the setting.
    pub fn validate(&self) -> Vec<SettingIssue> {
        let mut issues = Vec::new();
        if let Err(error) = check_suffix(&self.suffix) {
            issues.push(SettingIssue::error(format!("DNS suffix: {error}")));
        }
        if self.use_suffix_when_registering && !self.register_addresses {
            issues.push(SettingIssue::warning(
                "using the suffix when registering has no effect while registration is off",
            ));
        }
        issues
    }

    /// The setting for a state read from an adapter.
    pub fn from_state(state: &DnsSuffixState) -> Result<(Self, Vec<String>), String> {
        let setting = Self {
            suffix: state.suffix.clone(),
            register_addresses: state.register_addresses,
            use_suffix_when_registering: state.use_suffix_when_registering,
        };
        if let Err(error) = check_suffix(&setting.suffix) {
            return Err(format!("the DNS suffix cannot be captured: {error}"));
        }
        Ok((setting, Vec::new()))
    }
}

/// DNS suffix and registration of an adapter, as the platform reads them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DnsSuffixState {
    /// The connection-specific suffix set for the adapter, empty for none.
    /// One from DHCP is not part of it.
    pub suffix: String,
    /// Whether the adapter registers its addresses.
    pub register_addresses: bool,
    /// Whether the registration uses the suffix of the adapter.
    pub use_suffix_when_registering: bool,
}

/// What to change; None leaves a part as it is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DnsSuffixChanges {
    /// New suffix, empty for none.
    pub suffix: Option<String>,
    /// Registration on or off.
    pub register_addresses: Option<bool>,
    /// Use of the suffix when registering on or off.
    pub use_suffix_when_registering: Option<bool>,
}

impl DnsSuffixChanges {
    /// The changes from `state` to `setting`.
    pub fn between(state: &DnsSuffixState, setting: &DnsSuffixSetting) -> Self {
        Self {
            suffix: (!same_name(&state.suffix, &setting.suffix)).then(|| setting.suffix.clone()),
            register_addresses: (state.register_addresses != setting.register_addresses)
                .then_some(setting.register_addresses),
            use_suffix_when_registering: (state.use_suffix_when_registering
                != setting.use_suffix_when_registering)
                .then_some(setting.use_suffix_when_registering),
        }
    }

    /// Whether there is nothing to change.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The changes for the step message, e.g.
    /// `DNS suffix plant.example; registration off`.
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if let Some(suffix) = &self.suffix {
            parts.push(format!("DNS suffix {}", shown(suffix)));
        }
        if let Some(on) = self.register_addresses {
            parts.push(format!("registration {}", on_off(on)));
        }
        if let Some(on) = self.use_suffix_when_registering {
            parts.push(format!("registration with suffix {}", on_off(on)));
        }
        parts.join("; ")
    }
}

/// Reads and changes the DNS suffix and registration of one adapter.
pub trait DnsSuffixInterface {
    /// The current values.
    fn read(&self) -> Result<DnsSuffixState, String>;

    /// Writes the parts that change.
    fn write(&self, changes: &DnsSuffixChanges) -> Result<(), String>;
}

/// Applies the setting to an adapter; unchanged values are skipped.
pub fn apply_suffix(
    setting: &DnsSuffixSetting,
    interface: &impl DnsSuffixInterface,
) -> StepOutcome {
    apply_changes(
        "the DNS suffix",
        setting.validate(),
        || interface.read(),
        |state| {
            let changes = DnsSuffixChanges::between(state, setting);
            Plan {
                changes: (!changes.is_empty()).then_some(changes),
                warnings: Vec::new(),
            }
        },
        |changes| {
            interface.write(changes)?;
            Ok(Written {
                summary: changes.summary(),
                warnings: Vec::new(),
            })
        },
    )
}

// --- primary-dns-suffix and dns-search-list -----------------------------

/// The setting kind `primary-dns-suffix`: the primary DNS suffix of the
/// computer. It applies to the computer, not to the adapter of the
/// subprofile. In the file:
///
/// ```json
/// { "kind": "primary-dns-suffix", "suffix": "corp.example", "apply": true }
/// ```
///
/// Without `suffix` the computer has no primary suffix.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PrimaryDnsSuffixSetting {
    /// The primary DNS suffix; empty for none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub suffix: String,
}

impl PrimaryDnsSuffixSetting {
    /// Title of the step, e.g. `Primary DNS suffix corp.example`.
    pub fn describe(&self) -> String {
        format!("Primary DNS suffix {}", shown(&self.suffix))
    }

    /// Errors of the setting.
    pub fn validate(&self) -> Vec<SettingIssue> {
        match check_suffix(&self.suffix) {
            Ok(()) => Vec::new(),
            Err(error) => vec![SettingIssue::error(format!("primary DNS suffix: {error}"))],
        }
    }

    /// The setting for the state of the computer.
    pub fn from_state(state: &SystemDnsState) -> Result<(Self, Vec<String>), String> {
        check_suffix(&state.primary_suffix)
            .map_err(|error| format!("the primary DNS suffix cannot be captured: {error}"))?;
        Ok((
            Self {
                suffix: state.primary_suffix.clone(),
            },
            Vec::new(),
        ))
    }
}

/// The setting kind `dns-search-list`: the DNS suffixes the computer
/// appends, in order, to a name without a domain. It applies to the
/// computer. In the file:
///
/// ```json
/// { "kind": "dns-search-list", "suffixes": ["plant.example", "corp.example"],
///   "apply": true }
/// ```
///
/// Without `suffixes` Windows appends the primary and the
/// connection-specific suffixes.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DnsSearchListSetting {
    /// The suffixes in the order they are tried; empty for the primary and
    /// connection-specific suffixes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suffixes: Vec<String>,
}

impl DnsSearchListSetting {
    /// Title of the step, e.g. `DNS search list plant.example +1`.
    pub fn describe(&self) -> String {
        match self.suffixes.as_slice() {
            [] => "DNS search list from the suffixes".to_owned(),
            [first] => format!("DNS search list {first}"),
            [first, rest @ ..] => format!("DNS search list {first} +{}", rest.len()),
        }
    }

    /// Errors of the setting.
    pub fn validate(&self) -> Vec<SettingIssue> {
        let mut issues = Vec::new();
        for suffix in &self.suffixes {
            if let Err(error) = check_name(suffix) {
                issues.push(SettingIssue::error(format!("DNS search list: {error}")));
            }
        }
        for (index, suffix) in self.suffixes.iter().enumerate() {
            let earlier = &self.suffixes[..index];
            let first = earlier.iter().all(|other| !same_name(other, suffix));
            let later_twice = self.suffixes[index + 1..]
                .iter()
                .any(|other| same_name(other, suffix));
            if first && later_twice {
                issues.push(SettingIssue::error(format!(
                    "DNS search list: {suffix} is listed twice"
                )));
            }
        }
        issues
    }

    /// The setting for the state of the computer. Invalid and repeated
    /// entries are left out.
    pub fn from_state(state: &SystemDnsState) -> Result<(Self, Vec<String>), String> {
        let mut suffixes: Vec<String> = Vec::new();
        let mut dropped = Vec::new();
        for suffix in &state.search_list {
            if let Err(error) = check_name(suffix) {
                dropped.push(format!("search list entry left out: {error}"));
            } else if suffixes.iter().any(|known| same_name(known, suffix)) {
                dropped.push(format!(
                    "{suffix} listed twice in the search list, second left out"
                ));
            } else {
                suffixes.push(suffix.clone());
            }
        }
        Ok((Self { suffixes }, dropped))
    }
}

/// The DNS settings of the computer, as the platform reads them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SystemDnsState {
    /// The primary DNS suffix, empty for none.
    pub primary_suffix: String,
    /// The search list as set; empty if Windows uses the primary and the
    /// connection-specific suffixes.
    pub search_list: Vec<String>,
    /// The DNS name of the domain the computer is a member of, if it is
    /// one.
    pub domain: Option<String>,
}

/// Reads and changes the DNS settings of the computer.
pub trait SystemDns {
    /// The current values.
    fn read(&self) -> Result<SystemDnsState, String>;

    /// Sets the primary DNS suffix; empty removes it.
    fn set_primary_suffix(&self, suffix: &str) -> Result<(), String>;

    /// Sets the search list; empty leaves it to the suffixes.
    fn set_search_list(&self, suffixes: &[String]) -> Result<(), String>;
}

/// Applies the primary DNS suffix; an unchanged one is skipped.
///
/// On a member of a domain a suffix other than the domain is set with a
/// warning. If Windows still reports the old suffix after writing, it takes
/// the new one after a restart; the step says so.
pub fn apply_primary_suffix(
    setting: &PrimaryDnsSuffixSetting,
    dns: &impl SystemDns,
) -> StepOutcome {
    apply_changes(
        "the primary DNS suffix",
        setting.validate(),
        || dns.read(),
        |state| {
            let warnings = match &state.domain {
                Some(domain) if !same_name(domain, &setting.suffix) => vec![format!(
                    "the computer is a member of the domain {domain}; another primary DNS suffix can disturb name resolution and registration in the domain"
                )],
                _ => Vec::new(),
            };
            Plan {
                changes: (!same_name(&state.primary_suffix, &setting.suffix))
                    .then(|| setting.suffix.clone()),
                warnings,
            }
        },
        |suffix| {
            dns.set_primary_suffix(suffix)?;
            let effective = dns.read().map(|state| state.primary_suffix);
            let warnings = match effective {
                Ok(effective) if same_name(&effective, suffix) => Vec::new(),
                Ok(_) => vec!["Windows uses the new suffix after a restart".to_owned()],
                Err(error) => vec![format!("cannot read the suffix back: {error}")],
            };
            Ok(Written {
                summary: format!("primary DNS suffix {}", shown(suffix)),
                warnings,
            })
        },
    )
}

/// Applies the search list; an unchanged one is skipped. Suffixes are
/// compared without regard to case, in order.
pub fn apply_search_list(setting: &DnsSearchListSetting, dns: &impl SystemDns) -> StepOutcome {
    apply_changes(
        "the DNS search list",
        setting.validate(),
        || dns.read(),
        |state| {
            let same = state.search_list.len() == setting.suffixes.len()
                && state
                    .search_list
                    .iter()
                    .zip(&setting.suffixes)
                    .all(|(a, b)| same_name(a, b));
            Plan {
                changes: (!same).then(|| setting.suffixes.clone()),
                warnings: Vec::new(),
            }
        },
        |suffixes| {
            dns.set_search_list(suffixes)?;
            Ok(Written {
                summary: match suffixes.as_slice() {
                    [] => "DNS search list from the primary and connection-specific suffixes"
                        .to_owned(),
                    suffixes => format!("DNS search list {}", suffixes.join(", ")),
                },
                warnings: Vec::new(),
            })
        },
    )
}

/// The suffixes of a search list as typed or stored: separated by commas,
/// semicolons or whitespace, empty entries left out.
pub fn split_list(text: &str) -> Vec<String> {
    text.split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .filter(|entry| !entry.is_empty())
        .map(str::to_owned)
        .collect()
}

impl fmt::Display for DnsSearchListSetting {
    /// The suffixes separated by commas.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.suffixes.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::activation::StepStatus;

    #[test]
    fn names_are_checked() {
        for name in [
            "plant.example",
            "a",
            "xn--bcher-kva.example",
            "_msdcs.corp",
            "a-b.c1",
        ] {
            assert_eq!(check_name(name), Ok(()), "{name}");
        }
        let long_label = "a".repeat(64);
        let long_name = vec!["a".repeat(63); 4].join(".");
        for (name, error) in [
            ("", "the name is empty"),
            ("plant..example", "has an empty part"),
            (".plant", "has an empty part"),
            ("plant.", "has an empty part"),
            ("pl ant", "contains ' '"),
            ("bücher.example", "contains 'ü'"),
            ("-plant.example", "starts or ends with a hyphen"),
            (long_label.as_str(), "longer than 63"),
            (long_name.as_str(), "longer than 253"),
        ] {
            let message = check_name(name).unwrap_err();
            assert!(message.contains(error), "{name}: {message}");
        }
    }

    #[test]
    fn dns_suffix_is_written_in_documented_layout() {
        let setting = DnsSuffixSetting {
            suffix: "plant.example".to_owned(),
            register_addresses: true,
            use_suffix_when_registering: true,
        };
        let json = serde_json::to_value(&setting).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "suffix": "plant.example",
                "registerAddresses": true,
                "useSuffixWhenRegistering": true
            })
        );
        assert_eq!(
            serde_json::from_value::<DnsSuffixSetting>(json).unwrap(),
            setting
        );
        let empty: DnsSuffixSetting = serde_json::from_str("{}").unwrap();
        assert_eq!(empty, DnsSuffixSetting::default());
        assert_eq!(
            serde_json::to_string(&empty).unwrap(),
            r#"{"registerAddresses":true,"useSuffixWhenRegistering":false}"#
        );
        assert!(serde_json::from_str::<DnsSuffixSetting>(r#"{"domain":"x"}"#).is_err());
    }

    #[test]
    fn dns_suffix_is_validated_and_described() {
        let mut setting = DnsSuffixSetting {
            suffix: "plant..example".to_owned(),
            ..DnsSuffixSetting::default()
        };
        assert!(setting.validate()[0].is_error());
        setting.suffix = "plant.example".to_owned();
        assert_eq!(setting.validate(), Vec::new());
        assert_eq!(
            setting.describe(),
            "DNS suffix plant.example, registration on"
        );
        setting.register_addresses = false;
        setting.use_suffix_when_registering = true;
        let issues = setting.validate();
        assert_eq!(issues.len(), 1);
        assert!(!issues[0].is_error());
        assert_eq!(
            DnsSuffixSetting::default().describe(),
            "DNS suffix none, registration on"
        );
    }

    struct FakeSuffix {
        state: RefCell<DnsSuffixState>,
        writes: RefCell<Vec<DnsSuffixChanges>>,
    }

    impl DnsSuffixInterface for FakeSuffix {
        fn read(&self) -> Result<DnsSuffixState, String> {
            Ok(self.state.borrow().clone())
        }

        fn write(&self, changes: &DnsSuffixChanges) -> Result<(), String> {
            let mut state = self.state.borrow_mut();
            if let Some(suffix) = &changes.suffix {
                suffix.clone_into(&mut state.suffix);
            }
            if let Some(on) = changes.register_addresses {
                state.register_addresses = on;
            }
            if let Some(on) = changes.use_suffix_when_registering {
                state.use_suffix_when_registering = on;
            }
            self.writes.borrow_mut().push(changes.clone());
            Ok(())
        }
    }

    #[test]
    fn dns_suffix_changes_only_what_differs() {
        let fake = FakeSuffix {
            state: RefCell::new(DnsSuffixState {
                suffix: "Plant.Example".to_owned(),
                register_addresses: true,
                use_suffix_when_registering: false,
            }),
            writes: RefCell::new(Vec::new()),
        };
        let mut setting = DnsSuffixSetting {
            suffix: "plant.example".to_owned(),
            ..DnsSuffixSetting::default()
        };
        assert_eq!(apply_suffix(&setting, &fake).status, StepStatus::Skipped);
        setting.register_addresses = false;
        let outcome = apply_suffix(&setting, &fake);
        assert_eq!(outcome.status, StepStatus::Succeeded);
        assert_eq!(outcome.message.as_deref(), Some("registration off"));
        setting.suffix.clear();
        setting.use_suffix_when_registering = true;
        let outcome = apply_suffix(&setting, &fake);
        assert_eq!(outcome.status, StepStatus::Warning);
        assert_eq!(
            outcome.message.as_deref(),
            Some(
                "DNS suffix none; registration with suffix on; using the suffix when registering has no effect while registration is off"
            )
        );
        assert_eq!(fake.writes.borrow().len(), 2);
        let (captured, dropped) = DnsSuffixSetting::from_state(&fake.state.borrow()).unwrap();
        assert_eq!(captured, setting);
        assert!(dropped.is_empty());
    }

    struct FakeSystem {
        state: RefCell<SystemDnsState>,
        /// Whether a new primary suffix only shows after a restart.
        delayed: bool,
    }

    impl SystemDns for FakeSystem {
        fn read(&self) -> Result<SystemDnsState, String> {
            Ok(self.state.borrow().clone())
        }

        fn set_primary_suffix(&self, suffix: &str) -> Result<(), String> {
            if !self.delayed {
                suffix.clone_into(&mut self.state.borrow_mut().primary_suffix);
            }
            Ok(())
        }

        fn set_search_list(&self, suffixes: &[String]) -> Result<(), String> {
            self.state.borrow_mut().search_list = suffixes.to_vec();
            Ok(())
        }
    }

    fn system(primary: &str, domain: Option<&str>, delayed: bool) -> FakeSystem {
        FakeSystem {
            state: RefCell::new(SystemDnsState {
                primary_suffix: primary.to_owned(),
                search_list: Vec::new(),
                domain: domain.map(str::to_owned),
            }),
            delayed,
        }
    }

    fn primary(suffix: &str) -> PrimaryDnsSuffixSetting {
        PrimaryDnsSuffixSetting {
            suffix: suffix.to_owned(),
        }
    }

    #[test]
    fn primary_suffix_is_set_and_skipped_when_unchanged() {
        let dns = system("", None, false);
        let outcome = apply_primary_suffix(&primary("corp.example"), &dns);
        assert_eq!(outcome.status, StepStatus::Succeeded);
        assert_eq!(
            outcome.message.as_deref(),
            Some("primary DNS suffix corp.example")
        );
        let outcome = apply_primary_suffix(&primary("CORP.example"), &dns);
        assert_eq!(outcome.status, StepStatus::Skipped);
        let outcome = apply_primary_suffix(&primary(""), &dns);
        assert_eq!(outcome.message.as_deref(), Some("primary DNS suffix none"));
        assert_eq!(serde_json::to_string(&primary("")).unwrap(), "{}");
    }

    #[test]
    fn primary_suffix_warns_on_a_domain_member_and_about_a_restart() {
        let dns = system("corp.example", Some("corp.example"), true);
        let outcome = apply_primary_suffix(&primary("plant.example"), &dns);
        assert_eq!(outcome.status, StepStatus::Warning);
        let message = outcome.message.unwrap();
        assert!(
            message.starts_with("primary DNS suffix plant.example; "),
            "{message}"
        );
        assert!(
            message.contains("member of the domain corp.example"),
            "{message}"
        );
        assert!(
            message.ends_with("Windows uses the new suffix after a restart"),
            "{message}"
        );
        // The suffix of the domain itself gives no warning.
        let outcome = apply_primary_suffix(&primary("corp.example"), &dns);
        assert_eq!(
            outcome,
            StepOutcome {
                status: StepStatus::Skipped,
                message: None
            }
        );
    }

    #[test]
    fn search_list_is_compared_in_order() {
        let dns = system("", None, false);
        let mut setting = DnsSearchListSetting {
            suffixes: vec!["a.example".to_owned(), "b.example".to_owned()],
        };
        assert_eq!(
            apply_search_list(&setting, &dns).status,
            StepStatus::Succeeded
        );
        assert_eq!(
            apply_search_list(&setting, &dns).status,
            StepStatus::Skipped
        );
        setting.suffixes.reverse();
        let outcome = apply_search_list(&setting, &dns);
        assert_eq!(
            outcome.message.as_deref(),
            Some("DNS search list b.example, a.example")
        );
        setting.suffixes.clear();
        let outcome = apply_search_list(&setting, &dns);
        assert_eq!(
            outcome.message.as_deref(),
            Some("DNS search list from the primary and connection-specific suffixes")
        );
        assert_eq!(setting.describe(), "DNS search list from the suffixes");
    }

    #[test]
    fn search_list_rejects_invalid_and_repeated_names() {
        let setting = DnsSearchListSetting {
            suffixes: vec![
                "a.example".to_owned(),
                "A.example".to_owned(),
                "a.example".to_owned(),
                "b..example".to_owned(),
            ],
        };
        let errors: Vec<String> = setting
            .validate()
            .into_iter()
            .map(|issue| issue.message)
            .collect();
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(errors[0].contains("b..example"));
        assert_eq!(errors[1], "DNS search list: a.example is listed twice");
        let state = SystemDnsState {
            search_list: setting.suffixes.clone(),
            ..SystemDnsState::default()
        };
        let (captured, dropped) = DnsSearchListSetting::from_state(&state).unwrap();
        assert_eq!(captured.suffixes, ["a.example"]);
        assert_eq!(dropped.len(), 3);
    }

    #[test]
    fn lists_are_split_leniently() {
        assert_eq!(
            split_list(" a.example, b.example;c.example  d.example,,"),
            ["a.example", "b.example", "c.example", "d.example"]
        );
        assert!(split_list(" , ").is_empty());
    }
}
