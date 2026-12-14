// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Wi-Fi access points in range of the Wi-Fi adapters of the computer.
//!
//! Reading needs no administrator rights, the app and the command line do
//! it themselves. Details in `docs/wifi.md#scan-and-network-list`.

use std::io;
use std::path::PathBuf;
use std::time::Duration;

use netmorph_core::wifi::{AccessPoint, ScanError, sort_by_signal};

use crate::imp;

/// How long [`scan`] waits for the adapters by default. Windows asks
/// drivers to finish a scan within four seconds.
pub const SCAN_TIMEOUT: Duration = Duration::from_secs(5);

/// The access points the system knows from its last scan, strongest signal
/// first. Returns at once.
///
/// On systems without an implementation the error is [`ScanError::Other`].
pub fn access_points() -> Result<Vec<AccessPoint>, ScanError> {
    let mut access_points = imp::wifi::access_points()?;
    sort_by_signal(&mut access_points);
    Ok(access_points)
}

/// Lets every Wi-Fi adapter scan, waits until all have finished or
/// `timeout` has passed and returns the access points, strongest signal
/// first.
pub fn scan(timeout: Duration) -> Result<Vec<AccessPoint>, ScanError> {
    let mut access_points = imp::wifi::scan(timeout)?;
    sort_by_signal(&mut access_points);
    Ok(access_points)
}

/// File with the notes of the current user about access points, see
/// [`netmorph_core::wifi::Notes`].
pub fn notes_path() -> io::Result<PathBuf> {
    crate::user_data_dir().map(|dir| dir.join("access-points.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(windows))]
    fn other_systems_are_not_supported() {
        assert!(matches!(access_points(), Err(ScanError::Other(_))));
        assert!(matches!(
            scan(Duration::from_millis(1)),
            Err(ScanError::Other(_))
        ));
        assert_eq!(notes_path().unwrap_err().kind(), io::ErrorKind::Unsupported);
    }

    #[test]
    #[cfg(windows)]
    fn notes_are_below_local_app_data() {
        let path = notes_path().unwrap();
        assert!(path.is_absolute());
        assert!(path.ends_with("netmorph/access-points.json"));
    }

    /// Whatever the computer has: the list is read or the reason is one of
    /// the known ones, and what is read makes sense.
    #[test]
    #[cfg(windows)]
    fn access_points_are_read_or_the_reason_is_known() {
        match access_points() {
            Ok(access_points) => {
                for access_point in &access_points {
                    assert!(access_point.signal_quality <= 100, "{access_point:?}");
                    assert!(access_point.rssi_dbm < 0, "{access_point:?}");
                    assert!(
                        !access_point.security.protocols.is_empty(),
                        "{access_point:?}"
                    );
                    assert!(access_point.band().is_some(), "{access_point:?}");
                }
                let mut sorted = access_points.clone();
                sort_by_signal(&mut sorted);
                assert_eq!(sorted, access_points);
            }
            Err(
                ScanError::NoAdapter | ScanError::ServiceNotRunning | ScanError::LocationDenied,
            ) => {}
            Err(error) => panic!("{error}"),
        }
    }

    /// Scans only on request, because a scan interrupts the radio shortly.
    #[test]
    #[cfg(windows)]
    fn scan_finishes_within_its_time() {
        if std::env::var_os("NETMORPH_TEST_WIFI_SCAN").is_none() {
            eprintln!("skipped: set NETMORPH_TEST_WIFI_SCAN=1 to scan");
            return;
        }
        let start = std::time::Instant::now();
        let access_points = scan(SCAN_TIMEOUT).unwrap();
        assert!(start.elapsed() < SCAN_TIMEOUT + Duration::from_secs(2));
        assert!(!access_points.is_empty());
    }
}
