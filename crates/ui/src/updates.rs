// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! New versions of netmorph in the user interface: what the service told
//! about them, the part "Updates" of the settings and the hint above the main
//! window. The service looks for them and installs them, see
//! `docs/installer.md#updates-through-the-service`.

use netmorph_core::log::display_time;
use netmorph_core::update::{Version, release_page};
use netmorph_i18n::tr;
use netmorph_protocol::message::{UpdateSource, Updates};

use crate::main_window::Notice;
use crate::settings::ServiceSwitch;

/// What the service does for the window right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Running {
    Check,
    Install,
}

/// Hint above the main window about a new version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateHint {
    /// Text shown to the user.
    pub text: String,
    /// Whether the user can install the version now.
    pub can_install: bool,
}

/// What the window knows about new versions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpdateInfo {
    updates: Option<Updates>,
    /// Switch for the daily check.
    check: ServiceSwitch,
    running: Option<Running>,
    /// Why the last request failed.
    error: Option<String>,
    /// Version a notification told about, also in an earlier run.
    notified: Option<String>,
    /// Version whose hint the user closed.
    dismissed: Option<String>,
    utc_offset_minutes: i32,
}

/// Text of the switch for the daily check.
pub fn update_check_label() -> &'static str {
    tr!("update.check-daily")
}

/// What the switch means, below it.
pub fn update_check_hint() -> &'static str {
    tr!("update.the-service-looks-once-a")
}

impl UpdateInfo {
    /// Nothing known yet. `notified` is the version a notification told
    /// about before, the offset that of the local time.
    pub fn new(notified: Option<String>, utc_offset_minutes: i32) -> Self {
        Self {
            notified,
            utc_offset_minutes,
            ..Self::default()
        }
    }

    /// The version that can be installed.
    pub fn available(&self) -> Option<&str> {
        self.updates.as_ref()?.available.as_deref()
    }

    /// The switch for the daily check.
    pub fn check_switch(&self) -> &ServiceSwitch {
        &self.check
    }

    pub(crate) fn check_switch_mut(&mut self) -> &mut ServiceSwitch {
        &mut self.check
    }

    /// Whether a policy switches the updates off.
    pub fn is_off(&self) -> bool {
        self.updates
            .as_ref()
            .is_some_and(|updates| updates.source == UpdateSource::Off)
    }

    /// Whether the user can ask for a check.
    pub fn can_check(&self) -> bool {
        self.updates.is_some() && !self.is_off() && !self.is_busy()
    }

    /// Whether the user can install the version found.
    pub fn can_install(&self) -> bool {
        self.available().is_some() && !self.is_busy()
    }

    /// Whether the window waits for a check.
    pub fn is_checking(&self) -> bool {
        self.running == Some(Running::Check)
    }

    /// Whether the window waits for the installation.
    pub fn is_installing(&self) -> bool {
        self.running == Some(Running::Install)
            || self
                .updates
                .as_ref()
                .is_some_and(|updates| updates.installing)
    }

    fn is_busy(&self) -> bool {
        self.running.is_some() || self.is_installing()
    }

    /// Page with the changes of the version found, for a release on GitHub.
    pub fn page(&self) -> Option<String> {
        let updates = self.updates.as_ref()?;
        let version = Version::parse(updates.available.as_deref()?).ok()?;
        (updates.source == UpdateSource::Releases).then(|| release_page(&version))
    }

    /// Where updates come from and which version is installed.
    pub fn source_text(&self) -> Option<String> {
        let updates = self.updates.as_ref()?;
        let installed = &updates.installed;
        Some(match &updates.source {
            UpdateSource::Releases => tr!("update.installed-from-releases", installed),
            UpdateSource::Folder { path } => tr!("update.installed-from-folder", installed, path),
            UpdateSource::Off => tr!("update.installed-and-off", installed),
        })
    }

    /// What the last check found or what runs now.
    pub fn status_text(&self) -> Option<String> {
        let updates = self.updates.as_ref()?;
        if self.is_installing() {
            return Some(tr!("update.loading-the-update").to_owned());
        }
        if self.is_checking() {
            return Some(tr!("update.looking-for-a-new-version").to_owned());
        }
        if self.is_off() {
            return None;
        }
        if let Some(version) = &updates.available {
            return Some(tr!("update.version-is-available", version));
        }
        let time = updates.last_check.as_deref()?;
        let time = display_time(time, self.utc_offset_minutes).unwrap_or_else(|| time.to_owned());
        Some(tr!("update.up-to-date-checked", time))
    }

    /// Why the last request, check or installation failed.
    pub fn problem(&self) -> Option<&str> {
        self.error.as_deref().or_else(|| {
            self.updates
                .as_ref()
                .and_then(|updates| updates.problem.as_deref())
        })
    }

    /// The hint above the main window.
    pub fn hint(&self) -> Option<UpdateHint> {
        let version = self.available()?;
        if self.is_installing() {
            return Some(UpdateHint {
                text: tr!("update.loading-the-update").to_owned(),
                can_install: false,
            });
        }
        (self.dismissed.as_deref() != Some(version)).then(|| UpdateHint {
            text: tr!("update.version-is-available-netmorph-restarts", version),
            can_install: self.can_install(),
        })
    }

    /// The user closed the hint; it comes back with the next version.
    pub(crate) fn dismiss(&mut self) {
        self.dismissed = self.available().map(str::to_owned);
    }

    pub(crate) fn start_check(&mut self) -> bool {
        let can = self.can_check();
        if can {
            self.running = Some(Running::Check);
            self.error = None;
        }
        can
    }

    /// Returns the version to install.
    pub(crate) fn start_install(&mut self) -> Option<String> {
        let version = self
            .can_install()
            .then(|| self.available().map(str::to_owned))
            .flatten()?;
        self.resume_install();
        Some(version)
    }

    /// The installation goes on after the password was given.
    pub(crate) fn resume_install(&mut self) {
        self.running = Some(Running::Install);
        self.error = None;
    }

    /// The installation waits for the password.
    pub(crate) fn pause_install(&mut self) {
        self.running = None;
    }

    /// Takes what the service told. Returns the notification about a version
    /// nobody was told about, with the version.
    pub(crate) fn loaded(&mut self, result: Result<Updates, String>) -> Option<(Notice, String)> {
        match result {
            Ok(updates) => {
                self.check.loaded(Ok(updates.automatic_check));
                self.error = None;
                self.updates = Some(updates);
            }
            Err(error) => {
                self.check.loaded(Err(error));
                return None;
            }
        }
        let version = self.new_version()?;
        let notice = Notice {
            tag: "update".to_owned(),
            title: tr!("update.version-is-available", version),
            body: tr!("update.open-netmorph-to-install-it").to_owned(),
        };
        Some((notice, version))
    }

    /// The answer to a check the user asked for. Returns a version found for
    /// the first time, which needs no notification then.
    pub(crate) fn checked(&mut self, result: Result<Updates, String>) -> Option<String> {
        self.running = None;
        match result {
            Ok(updates) => {
                self.error = None;
                self.dismissed = None;
                self.updates = Some(updates);
                self.new_version()
            }
            Err(error) => {
                self.error = Some(error);
                None
            }
        }
    }

    fn new_version(&mut self) -> Option<String> {
        let version = self.available()?.to_owned();
        if self.notified.as_ref() == Some(&version) {
            return None;
        }
        self.notified = Some(version.clone());
        Some(version)
    }

    /// The service saved the switch or told why it cannot.
    pub(crate) fn check_saved(&mut self, result: Result<Updates, String>) {
        match result {
            Ok(updates) => {
                self.check.saved(Ok(updates.automatic_check));
                self.updates = Some(updates);
            }
            Err(error) => self.check.saved(Err(error)),
        }
    }

    pub(crate) fn install_failed(&mut self, error: String) {
        self.running = None;
        self.error = Some(error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn updates(available: Option<&str>) -> Updates {
        Updates {
            installed: "0.1.0".to_owned(),
            source: UpdateSource::Releases,
            automatic_check: true,
            last_check: Some("2026-12-16T18:00:00.000Z".to_owned()),
            available: available.map(str::to_owned),
            problem: None,
            installing: false,
        }
    }

    #[test]
    fn a_new_version_is_told_once() {
        let mut info = UpdateInfo::new(Some("0.2.0".to_owned()), 0);
        assert_eq!(info.hint(), None);
        assert!(!info.can_check());
        // Told in an earlier run.
        assert_eq!(info.loaded(Ok(updates(Some("0.2.0")))), None);
        assert!(info.hint().unwrap().can_install);
        let (notice, version) = info.loaded(Ok(updates(Some("0.3.0")))).unwrap();
        assert_eq!(version, "0.3.0");
        assert!(notice.title.contains("0.3.0"));
        assert_eq!(info.loaded(Ok(updates(Some("0.3.0")))), None);
        assert_eq!(
            info.page().as_deref(),
            Some("https://github.com/netmorph-app/netmorph/releases/tag/v0.3.0")
        );
    }

    #[test]
    fn a_closed_hint_comes_back_with_the_next_version() {
        let mut info = UpdateInfo::default();
        info.loaded(Ok(updates(Some("0.2.0"))));
        info.dismiss();
        assert_eq!(info.hint(), None);
        assert!(info.can_install(), "still possible in the settings");
        info.loaded(Ok(updates(Some("0.3.0"))));
        assert!(info.hint().is_some());
    }

    #[test]
    fn a_check_runs_once_at_a_time() {
        let mut info = UpdateInfo::default();
        info.loaded(Ok(updates(None)));
        assert_eq!(
            info.status_text().unwrap(),
            "netmorph is up to date. Last check: 2026-12-16 18:00:00"
        );
        assert!(info.start_check());
        assert!(info.is_checking() && !info.start_check());
        // The user looks at the window; no notification then.
        assert_eq!(
            info.checked(Ok(updates(Some("0.2.0")))),
            Some("0.2.0".to_owned())
        );
        assert_eq!(info.loaded(Ok(updates(Some("0.2.0")))), None);

        assert!(info.start_check());
        info.checked(Err("no answer".to_owned()));
        assert_eq!(info.problem(), Some("no answer"));
        assert!(info.can_check());
    }

    #[test]
    fn switched_off_by_a_policy_nothing_is_offered() {
        let mut info = UpdateInfo::default();
        info.loaded(Ok(Updates {
            source: UpdateSource::Off,
            ..updates(None)
        }));
        assert!(info.is_off() && !info.can_check() && !info.can_install());
        assert_eq!(info.status_text(), None);
        assert!(info.source_text().unwrap().contains("policy"));
    }

    #[test]
    fn an_installation_blocks_the_rest_until_it_fails() {
        let mut info = UpdateInfo::default();
        info.loaded(Ok(updates(None)));
        assert_eq!(info.start_install(), None);
        info.loaded(Ok(updates(Some("0.2.0"))));
        assert_eq!(info.start_install().as_deref(), Some("0.2.0"));
        assert!(info.is_installing() && !info.can_check());
        assert!(!info.hint().unwrap().can_install);
        assert_eq!(info.start_install(), None);
        info.install_failed("wrong checksum".to_owned());
        assert!(info.can_install());
        assert_eq!(info.problem(), Some("wrong checksum"));
    }
}
