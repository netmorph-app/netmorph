// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Static routes of an adapter.
//!
//! Reading needs no administrator rights, changing does. The service
//! applies the setting `routes` through [`AdapterRoutes`] and keeps the
//! routes it created in the file [`ledger_path`]. Details in
//! `docs/network.md#setting-routes`.

use std::io;
use std::path::PathBuf;

use netmorph_core::adapter::AdapterId;
use netmorph_core::routes::{Route, RouteKey, RouteTable};

use crate::imp;

/// The file with the routes netmorph created, in the data folder of the
/// service.
pub fn ledger_path() -> io::Result<PathBuf> {
    crate::data_dir().map(|dir| dir.join("routes.json"))
}

/// The static routes of the adapter, both families, without default routes.
///
/// On systems without an implementation the error kind is
/// [`io::ErrorKind::Unsupported`].
pub fn read(adapter: AdapterId) -> io::Result<Vec<Route>> {
    imp::routes::read(adapter)
}

/// Creates a route over the adapter.
pub fn add(adapter: AdapterId, route: &Route) -> io::Result<()> {
    imp::routes::add(adapter, route)
}

/// Removes a static route of the adapter, persistent or temporary.
pub fn remove(adapter: AdapterId, key: &RouteKey) -> io::Result<()> {
    imp::routes::remove(adapter, key)
}

/// The routes of one adapter for [`netmorph_core::routes::apply`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdapterRoutes(pub AdapterId);

impl RouteTable for AdapterRoutes {
    fn read(&self) -> Result<Vec<Route>, String> {
        read(self.0).map_err(|error| error.to_string())
    }

    fn add(&self, route: &Route) -> Result<(), String> {
        add(self.0, route).map_err(|error| error.to_string())
    }

    fn remove(&self, key: &RouteKey) -> Result<(), String> {
        remove(self.0, key).map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(windows))]
    fn other_systems_are_not_supported() {
        let id = "1a2b3c4d-0000-4000-8000-000000000079".parse().unwrap();
        assert_eq!(read(id).unwrap_err().kind(), io::ErrorKind::Unsupported);
    }

    /// Changes the test adapter, see `scripts/Install-TestAdapter.ps1`.
    #[cfg(windows)]
    mod test_adapter {
        use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

        use netmorph_core::activation::StepStatus;
        use netmorph_core::routes::{IpNetwork, RouteLedger, RoutesSetting, apply};

        use super::*;

        /// Networks from 198.18.0.0/15 and 2001:2::/48, the ranges for
        /// network tests.
        fn v4(third: u8, prefix_length: u8) -> IpNetwork {
            IpNetwork::new(IpAddr::V4(Ipv4Addr::new(198, 19, third, 0)), prefix_length)
        }

        fn gateway() -> IpAddr {
            IpAddr::V4(Ipv4Addr::new(198, 18, 0, 1))
        }

        fn sorted(mut routes: Vec<Route>) -> Vec<Route> {
            routes.sort_by_key(Route::key);
            routes
        }

        fn applied(
            setting: &RoutesSetting,
            adapter: AdapterId,
            ledger: &mut RouteLedger,
            expected: StepStatus,
        ) {
            let outcome = apply(setting, adapter, &AdapterRoutes(adapter), ledger);
            assert_eq!(outcome.status, expected, "{:?}", outcome.message);
        }

        #[test]
        fn own_routes_are_changed_and_foreign_ones_stay() {
            let Some((adapter, _lock)) =
                crate::test_adapter::find("routes::own_routes_are_changed_and_foreign_ones_stay")
            else {
                return;
            };
            let foreign = Route::new(v4(90, 24), Some(gateway()));
            let mut ledger = RouteLedger::default();
            // Start without routes, whatever an earlier run left.
            for route in read(adapter).unwrap() {
                remove(adapter, &route.key()).unwrap();
            }
            add(adapter, &foreign).unwrap();

            let mut setting = RoutesSetting {
                routes: vec![
                    Route {
                        metric: Some(7),
                        ..Route::new(v4(10, 24), Some(gateway()))
                    },
                    Route {
                        persistent: false,
                        ..Route::new(v4(20, 24), None)
                    },
                    Route::new(
                        IpNetwork::new(
                            IpAddr::V6(Ipv6Addr::new(0x2001, 2, 0, 0x10, 0, 0, 0, 0)),
                            64,
                        ),
                        Some(IpAddr::V6(Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 1))),
                    ),
                    foreign,
                ],
            };
            applied(&setting, adapter, &mut ledger, StepStatus::Succeeded);
            assert_eq!(ledger.routes.len(), 3);
            assert_eq!(
                sorted(read(adapter).unwrap()),
                sorted(setting.routes.clone())
            );
            applied(&setting, adapter, &mut ledger, StepStatus::Skipped);
            assert_eq!(
                RoutesSetting::from_state(&read(adapter).unwrap())
                    .unwrap()
                    .0
                    .routes,
                sorted(setting.routes.clone()),
                "captured"
            );

            // A restart of the adapter keeps the persistent routes and drops
            // the temporary one, which the next activation adds again.
            crate::test_adapter::restart(adapter);
            let left: Vec<Route> = setting
                .routes
                .iter()
                .filter(|route| route.persistent)
                .copied()
                .collect();
            assert_eq!(sorted(read(adapter).unwrap()), sorted(left));
            applied(&setting, adapter, &mut ledger, StepStatus::Succeeded);
            assert_eq!(ledger.routes.len(), 3);

            // Change metric and persistence, drop a route.
            setting.routes[0].metric = None;
            setting.routes[1].persistent = true;
            setting.routes.remove(2);
            applied(&setting, adapter, &mut ledger, StepStatus::Succeeded);
            assert_eq!(
                sorted(read(adapter).unwrap()),
                sorted(setting.routes.clone())
            );

            // An empty setting removes only what netmorph created.
            applied(
                &RoutesSetting::default(),
                adapter,
                &mut ledger,
                StepStatus::Succeeded,
            );
            assert_eq!(read(adapter).unwrap(), [foreign]);
            assert!(ledger.routes.is_empty());
            remove(adapter, &foreign.key()).unwrap();
            assert_eq!(read(adapter).unwrap(), []);
        }
    }
}
