// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Setting `interface-metric`: the metric of the adapter of a subprofile,
//! automatic or fixed, for IPv4 and IPv6 alike.
//!
//! Windows adds the interface metric to the metric of every route of the
//! adapter; the adapter with the lower sum wins. [`apply`] compares and
//! writes through an [`InterfaceMetricInterface`], which
//! `netmorph-platform` implements. A family without IP interface on the
//! adapter is left out. Design:
//! `docs/network.md#setting-interface-metric`.

use netmorph_i18n::tr;
use serde::{Deserialize, Serialize};

use crate::activation::StepOutcome;
use crate::setting::{Plan, SettingIssue, Written, apply_changes};

/// Largest fixed interface metric, as Windows offers it.
pub const MAX_INTERFACE_METRIC: u32 = 9999;

/// The setting kind `interface-metric`. In the file:
///
/// ```json
/// { "kind": "interface-metric", "metric": 25, "apply": true }
/// ```
///
/// Without `metric` Windows chooses the metric from the speed of the link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InterfaceMetricSetting {
    /// Fixed metric, 1 to [`MAX_INTERFACE_METRIC`]; None is automatic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metric: Option<u32>,
}

impl InterfaceMetricSetting {
    /// Title of the step, e.g. `Interface metric 25`.
    pub fn describe(&self) -> String {
        tr!(
            "interface-metric.interface-metric",
            metric = shown(self.metric)
        )
    }

    /// Errors of the setting.
    pub fn validate(&self) -> Vec<SettingIssue> {
        match self.metric {
            Some(metric) if !(1..=MAX_INTERFACE_METRIC).contains(&metric) => {
                vec![SettingIssue::error(tr!(
                    "interface-metric.the-interface-metric-must-be",
                    max_interface_metric = MAX_INTERFACE_METRIC
                ))]
            }
            _ => Vec::new(),
        }
    }

    /// The setting for a state read from an adapter: the metric of IPv4,
    /// or of IPv6 if the adapter has no IPv4.
    pub fn from_state(state: &InterfaceMetricState) -> Result<(Self, Vec<String>), String> {
        let (first, second) = match (state.ipv4, state.ipv6) {
            (Some(ipv4), ipv6) => (ipv4, ipv6),
            (None, Some(ipv6)) => (ipv6, None),
            (None, None) => return Err(no_interface()),
        };
        let mut dropped = Vec::new();
        if let Some(second) = second
            && second.wanted() != first.wanted()
        {
            dropped.push(tr!(
                "interface-metric.ipv6-has-interface-metric-captured",
                wanted = shown(second.wanted()),
                wanted2 = shown(first.wanted())
            ));
        }
        let metric = match first.wanted() {
            Some(metric) if metric > MAX_INTERFACE_METRIC => {
                dropped.push(tr!(
                    "interface-metric.interface-metric-is-above-captured",
                    metric,
                    max_interface_metric = MAX_INTERFACE_METRIC
                ));
                None
            }
            metric => metric,
        };
        Ok((Self { metric }, dropped))
    }
}

fn shown(metric: Option<u32>) -> String {
    metric.map_or_else(
        || tr!("common.automatic-lower").to_owned(),
        |metric| metric.to_string(),
    )
}

fn no_interface() -> String {
    tr!("interface-metric.the-adapter-has-no-ipv4").to_owned()
}

/// The metric of one family of an adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FamilyMetric {
    /// Whether Windows chooses the metric.
    pub automatic: bool,
    /// The metric in use; with automatic metric the one Windows chose.
    pub metric: u32,
}

impl FamilyMetric {
    /// The metric as a setting has it: None if automatic.
    fn wanted(self) -> Option<u32> {
        (!self.automatic).then_some(self.metric)
    }
}

/// The interface metric of an adapter, as the platform reads it. A family
/// is None if the adapter has no interface for it, e.g. because IPv6 is
/// unbound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InterfaceMetricState {
    /// IPv4.
    pub ipv4: Option<FamilyMetric>,
    /// IPv6.
    pub ipv6: Option<FamilyMetric>,
}

/// What to change per family; None leaves the family, `Some(None)` makes
/// its metric automatic, `Some(Some(n))` fixed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(clippy::option_option)]
pub struct InterfaceMetricChanges {
    /// IPv4.
    pub ipv4: Option<Option<u32>>,
    /// IPv6.
    pub ipv6: Option<Option<u32>>,
}

impl InterfaceMetricChanges {
    /// The changes from `state` to `setting`.
    pub fn between(state: &InterfaceMetricState, setting: &InterfaceMetricSetting) -> Self {
        let change = |family: Option<FamilyMetric>| {
            family
                .filter(|family| family.wanted() != setting.metric)
                .map(|_| setting.metric)
        };
        Self {
            ipv4: change(state.ipv4),
            ipv6: change(state.ipv6),
        }
    }

    /// Whether there is nothing to change.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The changes for the step message, e.g. `IPv4 and IPv6 metric 25`.
    pub fn summary(&self) -> String {
        match (self.ipv4, self.ipv6) {
            (Some(ipv4), Some(ipv6)) if ipv4 == ipv6 => {
                tr!(
                    "interface-metric.ipv4-and-ipv6-metric",
                    metric = shown(ipv4)
                )
            }
            (ipv4, ipv6) => {
                let mut parts = Vec::new();
                if let Some(metric) = ipv4 {
                    parts.push(tr!("interface-metric.ipv4-metric", metric = shown(metric)));
                }
                if let Some(metric) = ipv6 {
                    parts.push(tr!("interface-metric.ipv6-metric", metric = shown(metric)));
                }
                parts.join("; ")
            }
        }
    }
}

/// Reads and changes the interface metric of one adapter.
pub trait InterfaceMetricInterface {
    /// The current metric of both families.
    fn read(&self) -> Result<InterfaceMetricState, String>;

    /// Writes the families that change.
    fn write(&self, changes: &InterfaceMetricChanges) -> Result<(), String>;
}

/// Applies the setting to an adapter; unchanged families are skipped. The
/// step fails if the adapter has no IP interface at all.
pub fn apply(
    setting: &InterfaceMetricSetting,
    interface: &impl InterfaceMetricInterface,
) -> StepOutcome {
    apply_changes(
        tr!("interface-metric.the-interface-metric"),
        setting.validate(),
        || {
            interface.read().and_then(|state| {
                if state.ipv4.is_none() && state.ipv6.is_none() {
                    Err(no_interface())
                } else {
                    Ok(state)
                }
            })
        },
        |state| {
            let changes = InterfaceMetricChanges::between(state, setting);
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

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::activation::StepStatus;

    const AUTOMATIC_25: FamilyMetric = FamilyMetric {
        automatic: true,
        metric: 25,
    };

    fn fixed(metric: u32) -> FamilyMetric {
        FamilyMetric {
            automatic: false,
            metric,
        }
    }

    struct Fake(Cell<InterfaceMetricState>);

    impl InterfaceMetricInterface for Fake {
        fn read(&self) -> Result<InterfaceMetricState, String> {
            Ok(self.0.get())
        }

        fn write(&self, changes: &InterfaceMetricChanges) -> Result<(), String> {
            let mut state = self.0.get();
            for (family, change) in [
                (&mut state.ipv4, changes.ipv4),
                (&mut state.ipv6, changes.ipv6),
            ] {
                if let (Some(family), Some(change)) = (family.as_mut(), change) {
                    *family = change.map_or(AUTOMATIC_25, fixed);
                }
            }
            self.0.set(state);
            Ok(())
        }
    }

    #[test]
    fn automatic_is_written_without_metric() {
        assert_eq!(
            serde_json::to_string(&InterfaceMetricSetting::default()).unwrap(),
            "{}"
        );
        let setting: InterfaceMetricSetting = serde_json::from_str(r#"{"metric":25}"#).unwrap();
        assert_eq!(setting.metric, Some(25));
        assert_eq!(setting.describe(), "Interface metric 25");
        assert_eq!(
            InterfaceMetricSetting::default().describe(),
            "Interface metric automatic"
        );
    }

    #[test]
    fn metric_must_be_in_range() {
        for metric in [0, MAX_INTERFACE_METRIC + 1] {
            let setting = InterfaceMetricSetting {
                metric: Some(metric),
            };
            assert!(setting.validate()[0].is_error(), "{metric}");
        }
        assert!(
            InterfaceMetricSetting { metric: Some(1) }
                .validate()
                .is_empty()
        );
    }

    #[test]
    fn both_families_are_set_and_then_skipped() {
        let fake = Fake(Cell::new(InterfaceMetricState {
            ipv4: Some(AUTOMATIC_25),
            ipv6: Some(fixed(25)),
        }));
        let setting = InterfaceMetricSetting { metric: Some(25) };
        let outcome = apply(&setting, &fake);
        assert_eq!(outcome.message.as_deref(), Some("IPv4 metric 25"));
        let outcome = apply(&InterfaceMetricSetting::default(), &fake);
        assert_eq!(
            outcome.message.as_deref(),
            Some("IPv4 and IPv6 metric automatic")
        );
        assert_eq!(
            apply(&InterfaceMetricSetting::default(), &fake).status,
            StepStatus::Skipped
        );
    }

    #[test]
    fn missing_families_are_left_out() {
        let fake = Fake(Cell::new(InterfaceMetricState {
            ipv4: Some(AUTOMATIC_25),
            ipv6: None,
        }));
        let outcome = apply(&InterfaceMetricSetting { metric: Some(5) }, &fake);
        assert_eq!(outcome.message.as_deref(), Some("IPv4 metric 5"));
        fake.0.set(InterfaceMetricState::default());
        let outcome = apply(&InterfaceMetricSetting { metric: Some(5) }, &fake);
        assert_eq!(
            outcome,
            StepOutcome::failed(
                "cannot read the interface metric: the adapter has no IPv4 or IPv6 interface"
            )
        );
    }

    #[test]
    fn capture_takes_ipv4_and_names_a_different_ipv6() {
        let capture =
            |ipv4, ipv6| InterfaceMetricSetting::from_state(&InterfaceMetricState { ipv4, ipv6 });
        assert_eq!(
            capture(Some(AUTOMATIC_25), Some(AUTOMATIC_25)),
            Ok((InterfaceMetricSetting::default(), Vec::new()))
        );
        assert_eq!(
            capture(None, Some(fixed(40))),
            Ok((InterfaceMetricSetting { metric: Some(40) }, Vec::new()))
        );
        let (setting, dropped) = capture(Some(fixed(10)), Some(AUTOMATIC_25)).unwrap();
        assert_eq!(setting.metric, Some(10));
        assert_eq!(
            dropped,
            ["IPv6 has interface metric automatic, captured 10 of IPv4"]
        );
        let (setting, dropped) = capture(Some(fixed(20000)), None).unwrap();
        assert_eq!(setting.metric, None);
        assert_eq!(dropped.len(), 1);
        assert!(capture(None, None).is_err());
    }
}
