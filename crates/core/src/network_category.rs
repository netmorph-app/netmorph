// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Setting `network-category`: whether Windows treats the network of the
//! adapter of a subprofile as private or public, which decides the firewall
//! profile.
//!
//! The category belongs to the network Windows identified at the adapter,
//! not to the adapter. Design:
//! `docs/network.md#setting-network-category`.

use std::fmt;

use netmorph_i18n::tr;
use serde::{Deserialize, Serialize};

use crate::activation::{StepOutcome, StepStatus};

/// Category a network can be given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NetworkCategory {
    /// Trusted network, e.g. at home or in a plant.
    #[default]
    Private,
    /// Untrusted network.
    Public,
}

impl NetworkCategory {
    /// All categories, in the order the editor offers them.
    pub const ALL: [Self; 2] = [Self::Private, Self::Public];
}

impl fmt::Display for NetworkCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Private => tr!("network-category.private"),
            Self::Public => tr!("network-category.public"),
        })
    }
}

/// The setting kind `network-category`. In the file:
///
/// ```json
/// { "kind": "network-category", "category": "private", "apply": true }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NetworkCategorySetting {
    /// Private or public.
    pub category: NetworkCategory,
}

impl NetworkCategorySetting {
    /// A setting with the given category.
    pub fn new(category: NetworkCategory) -> Self {
        Self { category }
    }

    /// Title of the step, e.g. `Network category private`.
    pub fn describe(&self) -> String {
        tr!(
            "network-category.network-category",
            category = phrase(self.category)
        )
    }

    /// The setting for the current state. Fails without a network and for a
    /// domain network.
    pub fn from_state(networks: &[NetworkProfile]) -> Result<(Self, Vec<String>), String> {
        let Some(first) = networks.first() else {
            return Err(tr!("network-category.the-adapter-is-not-connected").to_owned());
        };
        let category = match first.category {
            ProfileCategory::Private => NetworkCategory::Private,
            ProfileCategory::Public => NetworkCategory::Public,
            ProfileCategory::Domain => {
                return Err(tr!(
                    "network-category.is-a-domain-network-windows",
                    name = first.name
                ));
            }
        };
        let dropped = networks[1..]
            .iter()
            .filter(|other| other.category != first.category)
            .map(|other| {
                tr!(
                    "network-category.is-already",
                    name = other.name,
                    category = other.category
                )
            })
            .collect();
        Ok((Self::new(category), dropped))
    }
}

fn phrase(category: NetworkCategory) -> &'static str {
    match category {
        NetworkCategory::Private => tr!("common.private"),
        NetworkCategory::Public => tr!("common.public"),
    }
}

/// Category of a network as Windows reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProfileCategory {
    /// Private.
    Private,
    /// Public.
    Public,
    /// Authenticated at a domain controller; Windows decides it.
    Domain,
}

impl fmt::Display for ProfileCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Private => tr!("common.private"),
            Self::Public => tr!("common.public"),
            Self::Domain => tr!("network-category.a-domain-network"),
        })
    }
}

/// A network Windows identified at an adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkProfile {
    /// Name Windows shows, e.g. `Unidentified network`.
    pub name: String,
    /// Its category.
    pub category: ProfileCategory,
}

/// Reads and changes the category of the networks of one adapter.
pub trait NetworkCategoryInterface {
    /// The networks of the adapter. Waits a while for one if there is none
    /// yet, as right after the adapter started.
    fn networks(&self) -> Result<Vec<NetworkProfile>, String>;

    /// Gives every network of the adapter the category. Tries again for a
    /// while if Windows is still identifying the network.
    fn write(&self, category: NetworkCategory) -> Result<(), String>;
}

/// Applies the setting to an adapter.
///
/// Fails without a network and for a domain network. Skipped if every
/// network has the category already.
pub fn apply(
    setting: &NetworkCategorySetting,
    interface: &impl NetworkCategoryInterface,
) -> StepOutcome {
    let networks = match interface.networks() {
        Ok(networks) => networks,
        Err(error) => return StepOutcome::failed(tr!("common.cannot-read-the-network", error)),
    };
    if networks.is_empty() {
        return StepOutcome::failed(tr!("network-category.the-adapter-is-not-connected"));
    }
    if let Some(domain) = networks
        .iter()
        .find(|network| network.category == ProfileCategory::Domain)
    {
        return StepOutcome::failed(tr!(
            "network-category.is-a-domain-network-windows",
            name = domain.name
        ));
    }
    let wanted = match setting.category {
        NetworkCategory::Private => ProfileCategory::Private,
        NetworkCategory::Public => ProfileCategory::Public,
    };
    let names: Vec<&str> = networks
        .iter()
        .map(|network| network.name.as_str())
        .collect();
    if networks.iter().all(|network| network.category == wanted) {
        return StepOutcome {
            status: StepStatus::Skipped,
            message: Some(tr!(
                "network-category.is-now",
                names = names.join(", "),
                wanted
            )),
        };
    }
    match interface.write(setting.category) {
        Ok(()) => StepOutcome {
            status: StepStatus::Succeeded,
            message: Some(format!(
                "{}: {}",
                names.join(", "),
                phrase(setting.category)
            )),
        },
        Err(error) => StepOutcome::failed(tr!(
            "network-category.changing-the-category-of-failed",
            names = names.join(", "),
            error
        )),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    struct Fake(RefCell<Vec<NetworkProfile>>);

    impl NetworkCategoryInterface for Fake {
        fn networks(&self) -> Result<Vec<NetworkProfile>, String> {
            Ok(self.0.borrow().clone())
        }

        fn write(&self, category: NetworkCategory) -> Result<(), String> {
            for network in self.0.borrow_mut().iter_mut() {
                network.category = match category {
                    NetworkCategory::Private => ProfileCategory::Private,
                    NetworkCategory::Public => ProfileCategory::Public,
                };
            }
            Ok(())
        }
    }

    fn network(category: ProfileCategory) -> NetworkProfile {
        NetworkProfile {
            name: "Plant".to_owned(),
            category,
        }
    }

    #[test]
    fn category_is_required_and_written_in_lowercase() {
        let setting = NetworkCategorySetting::new(NetworkCategory::Public);
        assert_eq!(
            serde_json::to_string(&setting).unwrap(),
            r#"{"category":"public"}"#
        );
        assert!(serde_json::from_str::<NetworkCategorySetting>("{}").is_err());
        assert!(
            serde_json::from_str::<NetworkCategorySetting>(r#"{"category":"domain"}"#).is_err()
        );
        assert_eq!(setting.describe(), "Network category public");
    }

    #[test]
    fn category_is_changed_once() {
        let fake = Fake(RefCell::new(vec![network(ProfileCategory::Public)]));
        let setting = NetworkCategorySetting::new(NetworkCategory::Private);
        assert_eq!(
            apply(&setting, &fake),
            StepOutcome {
                status: StepStatus::Succeeded,
                message: Some("Plant: private".to_owned()),
            }
        );
        let again = apply(&setting, &fake);
        assert_eq!(again.status, StepStatus::Skipped);
        assert_eq!(again.message.as_deref(), Some("Plant is private"));
    }

    #[test]
    fn no_network_and_a_domain_network_fail() {
        let setting = NetworkCategorySetting::default();
        let none = Fake(RefCell::new(Vec::new()));
        assert_eq!(
            apply(&setting, &none),
            StepOutcome::failed("the adapter is not connected to a network")
        );
        let domain = Fake(RefCell::new(vec![network(ProfileCategory::Domain)]));
        assert_eq!(apply(&setting, &domain).status, StepStatus::Failed);
        assert!(NetworkCategorySetting::from_state(&[network(ProfileCategory::Domain)]).is_err());
        assert!(NetworkCategorySetting::from_state(&[]).is_err());
    }

    #[test]
    fn capturing_takes_the_first_network() {
        let (setting, dropped) = NetworkCategorySetting::from_state(&[
            network(ProfileCategory::Public),
            NetworkProfile {
                name: "Other".to_owned(),
                category: ProfileCategory::Private,
            },
        ])
        .unwrap();
        assert_eq!(setting.category, NetworkCategory::Public);
        assert_eq!(dropped, ["Other is private"]);
    }
}
