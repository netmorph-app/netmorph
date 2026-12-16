// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Display preferences of a user, such as hidden adapters and what a click
//! on the tray icon does.
//!
//! The file holds only what the user interface shows, a loss costs little.
//! It is therefore read leniently: unknown or invalid entries are ignored and
//! an unreadable file gives the defaults, which the next save writes over
//! it. Unknown properties of a newer program are kept when saving.

use std::collections::BTreeSet;
use std::io;
use std::path::Path;

use netmorph_i18n::Language;
use serde_json::{Map, Value};

use crate::adapter::AdapterId;
use crate::profile::ItemId;
use crate::scanner::Favorite;
use crate::wifi_options::WifiOptions;

/// Name of the property with the hidden adapters.
const HIDDEN_ADAPTERS: &str = "hiddenAdapters";

/// Name of the property for closing the activation dialog after success.
const CLOSE_ACTIVATION_ON_SUCCESS: &str = "closeActivationOnSuccess";

/// Name of the property with the action of a click on the tray icon.
const TRAY_CLICK: &str = "trayClick";

/// Name of the property with the action of a double click on the tray icon.
const TRAY_DOUBLE_CLICK: &str = "trayDoubleClick";

/// Name of the property for keeping the network info open.
const KEEP_NETWORK_INFO_OPEN: &str = "keepNetworkInfoOpen";

/// Name of the property with the order of the profile column.
const PROFILE_SORT: &str = "profileSort";

/// Name of the property with the groups shown collapsed.
const COLLAPSED_GROUPS: &str = "collapsedGroups";

/// Name of the property for Wi-Fi off while a LAN adapter is connected.
const WIFI_OFF_WITH_LAN: &str = "wifiOffWithLan";

/// Name of the property for moving to the strongest access point.
const WIFI_ROAM_TO_STRONGEST: &str = "wifiRoamToStrongest";

/// Name of the property for the log of the Wi-Fi adapters.
const WIFI_LOG: &str = "wifiLog";

/// Name of the property for the main switch of the automatic activation.
const AUTOMATION: &str = "automation";

/// Name of the property with what the user is told about an automatic
/// activation.
const AUTOMATION_NOTICE: &str = "automationNotice";

/// Name of the property with the favorites of the network scanner.
const SCANNER_FAVORITES: &str = "scannerFavorites";

/// Name of the property with the language of the texts.
const LANGUAGE: &str = "language";

/// Name of the property with the version a notification told about.
const NOTIFIED_UPDATE: &str = "notifiedUpdate";

/// What a click or double click on the tray icon does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrayAction {
    /// Show or hide the network info.
    NetworkInfo,
    /// Show the main window.
    MainWindow,
    /// Open the profile menu.
    ProfileMenu,
    /// Nothing.
    Nothing,
}

impl TrayAction {
    /// All actions in the order the settings offer them.
    pub const ALL: [Self; 4] = [
        Self::NetworkInfo,
        Self::MainWindow,
        Self::ProfileMenu,
        Self::Nothing,
    ];

    /// Name in the preferences file.
    pub const fn name(self) -> &'static str {
        match self {
            Self::NetworkInfo => "networkInfo",
            Self::MainWindow => "mainWindow",
            Self::ProfileMenu => "profileMenu",
            Self::Nothing => "nothing",
        }
    }

    /// The action with the given name.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|action| action.name() == name)
    }
}

/// What the user is told about an automatic activation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum AutomationNotice {
    /// A window counts down before the activation and offers to call it
    /// off; the result comes as a notification.
    Countdown,
    /// The result comes as a notification.
    #[default]
    Notification,
    /// Nothing; the result is in the log only.
    Silent,
}

impl AutomationNotice {
    /// All choices in the order the settings offer them.
    pub const ALL: [Self; 3] = [Self::Countdown, Self::Notification, Self::Silent];

    /// Name in the preferences file.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Countdown => "countdown",
            Self::Notification => "notification",
            Self::Silent => "silent",
        }
    }

    /// The choice with the given name.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|notice| notice.name() == name)
    }
}

/// Display preferences of a user.
#[derive(Debug, Clone, PartialEq)]
pub struct UserPreferences {
    /// Adapters the adapter list shows only with "show hidden adapters".
    /// Hiding affects only the display, not the activation.
    pub hidden_adapters: BTreeSet<AdapterId>,
    /// Whether the activation dialog closes by itself after a successful
    /// activation. Default off.
    pub close_activation_on_success: bool,
    /// What a click on the tray icon does. Default: network info.
    pub tray_click: TrayAction,
    /// What a double click on the tray icon does. Default: main window.
    pub tray_double_click: TrayAction,
    /// Whether the network info stays open until it is closed, instead of
    /// hiding when it loses the focus. Default off.
    pub keep_network_info_open: bool,
    /// Order of the profiles in the profile column by its name, e.g.
    /// `name`; `None` keeps the order of the profile file. The user
    /// interface knows the names.
    pub profile_sort: Option<String>,
    /// Groups the profile column shows collapsed.
    pub collapsed_groups: BTreeSet<ItemId>,
    /// What the app does with the Wi-Fi adapters while it runs. Default:
    /// nothing.
    pub wifi: WifiOptions,
    /// Whether the app activates profiles automatically while it runs, see
    /// [`crate::automation`]. Default off.
    pub automation: bool,
    /// What the user is told about an automatic activation. Default: a
    /// notification with the result.
    pub automation_notice: AutomationNotice,
    /// Hosts the user marked in the network scanner, in the order marked.
    pub scanner_favorites: Vec<Favorite>,
    /// Language of the texts. Default: that of Windows.
    pub language: Option<Language>,
    /// Version of netmorph a notification told about, so that it comes once
    /// per version.
    pub notified_update: Option<String>,
    /// Properties this program does not know, kept for a newer one.
    other: Map<String, Value>,
}

impl Default for UserPreferences {
    fn default() -> Self {
        Self {
            hidden_adapters: BTreeSet::new(),
            close_activation_on_success: false,
            tray_click: TrayAction::NetworkInfo,
            tray_double_click: TrayAction::MainWindow,
            keep_network_info_open: false,
            profile_sort: None,
            collapsed_groups: BTreeSet::new(),
            wifi: WifiOptions::default(),
            automation: false,
            automation_notice: AutomationNotice::default(),
            scanner_favorites: Vec::new(),
            language: None,
            notified_update: None,
            other: Map::new(),
        }
    }
}

impl UserPreferences {
    /// Reads the preferences from JSON. Never fails: whatever cannot be read
    /// is left at its default.
    pub fn from_json(text: &str) -> Self {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let Ok(Value::Object(mut other)) = serde_json::from_str(text) else {
            return Self::default();
        };
        let hidden_adapters = match other.remove(HIDDEN_ADAPTERS) {
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(Value::as_str)
                .filter_map(|id| id.parse().ok())
                .collect(),
            _ => BTreeSet::new(),
        };
        let collapsed_groups = match other.remove(COLLAPSED_GROUPS) {
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(Value::as_str)
                .filter_map(|id| id.parse().ok())
                .collect(),
            _ => BTreeSet::new(),
        };
        let scanner_favorites = match other.remove(SCANNER_FAVORITES) {
            Some(Value::Array(items)) => items.iter().filter_map(read_favorite).collect(),
            _ => Vec::new(),
        };
        let profile_sort = match other.remove(PROFILE_SORT) {
            Some(Value::String(name)) => Some(name),
            _ => None,
        };
        let notified_update = match other.remove(NOTIFIED_UPDATE) {
            Some(Value::String(version)) => Some(version),
            _ => None,
        };
        let mut flag = |name: &str| {
            other
                .remove(name)
                .and_then(|value| value.as_bool())
                .unwrap_or_default()
        };
        let close_activation_on_success = flag(CLOSE_ACTIVATION_ON_SUCCESS);
        let keep_network_info_open = flag(KEEP_NETWORK_INFO_OPEN);
        let wifi = WifiOptions {
            off_with_lan: flag(WIFI_OFF_WITH_LAN),
            roam_to_strongest: flag(WIFI_ROAM_TO_STRONGEST),
            log: flag(WIFI_LOG),
        };
        let automation = flag(AUTOMATION);
        let defaults = Self::default();
        // An unknown action, e.g. of a newer program, gives the default; it
        // is kept in the file until the user changes the setting.
        let mut action = |name: &str, default: TrayAction| match other.get(name) {
            Some(Value::String(text)) => match TrayAction::from_name(text) {
                Some(action) => {
                    other.remove(name);
                    action
                }
                None => default,
            },
            Some(_) => {
                other.remove(name);
                default
            }
            None => default,
        };
        let tray_click = action(TRAY_CLICK, defaults.tray_click);
        let tray_double_click = action(TRAY_DOUBLE_CLICK, defaults.tray_double_click);
        // Like the tray actions: an unknown name stays in the file.
        let automation_notice = match other.get(AUTOMATION_NOTICE) {
            Some(Value::String(text)) => match AutomationNotice::from_name(text) {
                Some(notice) => {
                    other.remove(AUTOMATION_NOTICE);
                    notice
                }
                None => defaults.automation_notice,
            },
            Some(_) => {
                other.remove(AUTOMATION_NOTICE);
                defaults.automation_notice
            }
            None => defaults.automation_notice,
        };
        // Likewise; a language without texts is that of Windows.
        let language = match other.get(LANGUAGE) {
            Some(Value::String(code)) => Language::from_code(code),
            _ => None,
        };
        if language.is_some() || other.get(LANGUAGE).is_some_and(|value| !value.is_string()) {
            other.remove(LANGUAGE);
        }
        Self {
            hidden_adapters,
            close_activation_on_success,
            tray_click,
            tray_double_click,
            keep_network_info_open,
            profile_sort,
            collapsed_groups,
            wifi,
            automation,
            automation_notice,
            scanner_favorites,
            language,
            notified_update,
            other,
        }
    }

    /// Writes the preferences as indented JSON with a final line break.
    pub fn to_json(&self) -> String {
        let mut root = self.other.clone();
        root.insert(
            HIDDEN_ADAPTERS.to_owned(),
            self.hidden_adapters
                .iter()
                .map(|id| Value::String(id.to_string()))
                .collect(),
        );
        if self.close_activation_on_success {
            root.insert(CLOSE_ACTIVATION_ON_SUCCESS.to_owned(), Value::Bool(true));
        }
        let defaults = Self::default();
        for (name, action, default) in [
            (TRAY_CLICK, self.tray_click, defaults.tray_click),
            (
                TRAY_DOUBLE_CLICK,
                self.tray_double_click,
                defaults.tray_double_click,
            ),
        ] {
            // Only a choice other than the default is written. An unknown
            // name kept from the file then stays for the newer program.
            if action != default {
                root.insert(name.to_owned(), Value::String(action.name().to_owned()));
            }
        }
        if self.keep_network_info_open {
            root.insert(KEEP_NETWORK_INFO_OPEN.to_owned(), Value::Bool(true));
        }
        for (name, on) in [
            (WIFI_OFF_WITH_LAN, self.wifi.off_with_lan),
            (WIFI_ROAM_TO_STRONGEST, self.wifi.roam_to_strongest),
            (WIFI_LOG, self.wifi.log),
            (AUTOMATION, self.automation),
        ] {
            if on {
                root.insert(name.to_owned(), Value::Bool(true));
            }
        }
        if self.automation_notice != defaults.automation_notice {
            root.insert(
                AUTOMATION_NOTICE.to_owned(),
                Value::String(self.automation_notice.name().to_owned()),
            );
        }
        if let Some(language) = self.language {
            root.insert(
                LANGUAGE.to_owned(),
                Value::String(language.code().to_owned()),
            );
        }
        if let Some(sort) = &self.profile_sort {
            root.insert(PROFILE_SORT.to_owned(), Value::String(sort.clone()));
        }
        if let Some(version) = &self.notified_update {
            root.insert(NOTIFIED_UPDATE.to_owned(), Value::String(version.clone()));
        }
        if !self.collapsed_groups.is_empty() {
            root.insert(
                COLLAPSED_GROUPS.to_owned(),
                self.collapsed_groups
                    .iter()
                    .map(|id| Value::String(id.to_string()))
                    .collect(),
            );
        }
        if !self.scanner_favorites.is_empty() {
            root.insert(
                SCANNER_FAVORITES.to_owned(),
                self.scanner_favorites.iter().map(write_favorite).collect(),
            );
        }
        let mut text = serde_json::to_string_pretty(&Value::Object(root))
            .expect("a JSON tree can always be written");
        text.push('\n');
        text
    }

    /// Reads the preferences file. A missing or unreadable file gives the
    /// defaults.
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .map(|text| Self::from_json(&text))
            .unwrap_or_default()
    }

    /// Writes the preferences file, creating its folder if needed. The file
    /// is replaced at once, so a crash leaves the old or the new content.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let mut temporary = path.as_os_str().to_owned();
        temporary.push(".tmp");
        std::fs::write(&temporary, self.to_json())?;
        std::fs::rename(&temporary, path)
    }

    /// Chooses the language of the texts, `None` for that of Windows. Also
    /// drops the code of an unknown language kept from the file.
    pub fn set_language(&mut self, language: Option<Language>) {
        self.language = language;
        self.other.remove(LANGUAGE);
    }

    /// Hides or shows an adapter. Returns whether this changed anything.
    pub fn set_adapter_hidden(&mut self, id: AdapterId, hidden: bool) -> bool {
        if hidden {
            self.hidden_adapters.insert(id)
        } else {
            self.hidden_adapters.remove(&id)
        }
    }
}

/// A favorite of the network scanner: `address`, optionally `mac` and
/// `name`. One without a valid address is skipped.
fn read_favorite(value: &Value) -> Option<Favorite> {
    let text = |name: &str| value.get(name).and_then(Value::as_str);
    Some(Favorite {
        address: text("address")?.parse().ok()?,
        mac: text("mac").and_then(|mac| mac.parse().ok()),
        name: text("name").map(str::to_owned),
    })
}

fn write_favorite(favorite: &Favorite) -> Value {
    let mut object = Map::new();
    object.insert(
        "address".to_owned(),
        Value::String(favorite.address.to_string()),
    );
    if let Some(mac) = favorite.mac {
        object.insert("mac".to_owned(), Value::String(mac.to_string()));
    }
    if let Some(name) = &favorite.name {
        object.insert("name".to_owned(), Value::String(name.clone()));
    }
    Value::Object(object)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID_A: &str = "3c4d5e6f-0000-4000-8000-000000000001";
    const ID_B: &str = "2b3c4d5e-0000-4000-8000-000000000001";

    fn id(text: &str) -> AdapterId {
        text.parse().unwrap()
    }

    #[test]
    fn the_version_told_about_round_trips() {
        let mut preferences = UserPreferences::default();
        assert!(!preferences.to_json().contains(NOTIFIED_UPDATE));
        preferences.notified_update = Some("0.2.0".to_owned());
        let read = UserPreferences::from_json(&preferences.to_json());
        assert_eq!(read, preferences);
        let read = UserPreferences::from_json(r#"{"notifiedUpdate": 2}"#);
        assert_eq!(read, UserPreferences::default());
    }

    #[test]
    fn hidden_adapters_round_trip() {
        let mut preferences = UserPreferences::default();
        assert!(preferences.set_adapter_hidden(id(ID_A), true));
        assert!(!preferences.set_adapter_hidden(id(ID_A), true));
        preferences.set_adapter_hidden(id(ID_B), true);
        let text = preferences.to_json();
        assert_eq!(
            text,
            format!("{{\n  \"hiddenAdapters\": [\n    \"{ID_B}\",\n    \"{ID_A}\"\n  ]\n}}\n")
        );
        assert_eq!(UserPreferences::from_json(&text), preferences);
        assert!(preferences.set_adapter_hidden(id(ID_A), false));
        assert_eq!(preferences.hidden_adapters.len(), 1);
    }

    #[test]
    fn view_of_the_profile_column_round_trips() {
        let group: ItemId = ID_A.parse().unwrap();
        let preferences = UserPreferences {
            profile_sort: Some("lastActivated".to_owned()),
            collapsed_groups: BTreeSet::from([group]),
            ..UserPreferences::default()
        };
        let text = preferences.to_json();
        assert!(
            text.contains("\"profileSort\": \"lastActivated\""),
            "{text}"
        );
        assert_eq!(UserPreferences::from_json(&text), preferences);
        let read = UserPreferences::from_json(
            r#"{"profileSort": 3, "collapsedGroups": ["x", "3c4d5e6f-0000-4000-8000-000000000001"]}"#,
        );
        assert_eq!(read.profile_sort, None);
        assert_eq!(read.collapsed_groups, BTreeSet::from([group]));
    }

    #[test]
    fn unreadable_content_gives_defaults() {
        for text in ["", "not json", "[1, 2]", r#"{"hiddenAdapters": "x"}"#] {
            assert_eq!(
                UserPreferences::from_json(text).hidden_adapters,
                BTreeSet::new(),
                "{text}"
            );
        }
    }

    #[test]
    fn invalid_entries_are_skipped_and_unknown_properties_kept() {
        let text = format!(
            "\u{feff}{{\"theme\": \"dark\", \"hiddenAdapters\": [\"{ID_A}\", 3, \"x\", \"{{{ID_B}}}\"]}}"
        );
        let preferences = UserPreferences::from_json(&text);
        assert_eq!(
            preferences.hidden_adapters,
            BTreeSet::from([id(ID_A), id(ID_B)])
        );
        assert!(preferences.to_json().contains("\"theme\": \"dark\""));
    }

    #[test]
    fn close_activation_on_success_is_written_only_when_set() {
        let mut preferences = UserPreferences::default();
        assert!(!preferences.to_json().contains(CLOSE_ACTIVATION_ON_SUCCESS));
        preferences.close_activation_on_success = true;
        let text = preferences.to_json();
        assert!(text.contains("\"closeActivationOnSuccess\": true"));
        assert_eq!(UserPreferences::from_json(&text), preferences);
        let text = r#"{"closeActivationOnSuccess": "yes"}"#;
        assert!(!UserPreferences::from_json(text).close_activation_on_success);
    }

    #[test]
    fn tray_settings_are_written_only_when_not_default() {
        let mut preferences = UserPreferences::default();
        let text = preferences.to_json();
        for name in [TRAY_CLICK, TRAY_DOUBLE_CLICK, KEEP_NETWORK_INFO_OPEN] {
            assert!(!text.contains(name), "{name}");
        }
        preferences.tray_click = TrayAction::ProfileMenu;
        preferences.tray_double_click = TrayAction::Nothing;
        preferences.keep_network_info_open = true;
        let text = preferences.to_json();
        assert!(text.contains("\"trayClick\": \"profileMenu\""));
        assert!(text.contains("\"trayDoubleClick\": \"nothing\""));
        assert!(text.contains("\"keepNetworkInfoOpen\": true"));
        assert_eq!(UserPreferences::from_json(&text), preferences);
    }

    #[test]
    fn language_is_written_only_when_chosen() {
        let mut preferences = UserPreferences::default();
        assert!(!preferences.to_json().contains(LANGUAGE));
        for language in Language::ALL {
            preferences.set_language(Some(language));
            let text = preferences.to_json();
            assert!(
                text.contains(&format!("\"language\": \"{}\"", language.code())),
                "{text}"
            );
            assert_eq!(UserPreferences::from_json(&text), preferences);
        }
        assert_eq!(
            UserPreferences::from_json(r#"{"language": 3}"#),
            UserPreferences::default()
        );
    }

    #[test]
    fn an_unknown_language_stays_until_another_is_chosen() {
        let mut preferences = UserPreferences::from_json(r#"{"language": "fr"}"#);
        assert_eq!(preferences.language, None);
        assert!(preferences.to_json().contains("\"language\": \"fr\""));
        preferences.set_language(None);
        assert!(!preferences.to_json().contains(LANGUAGE));
    }

    #[test]
    fn wifi_options_are_written_only_when_set() {
        let mut preferences = UserPreferences::default();
        let text = preferences.to_json();
        for name in [WIFI_OFF_WITH_LAN, WIFI_ROAM_TO_STRONGEST, WIFI_LOG] {
            assert!(!text.contains(name), "{name}");
        }
        preferences.wifi = WifiOptions {
            off_with_lan: true,
            roam_to_strongest: false,
            log: true,
        };
        let text = preferences.to_json();
        assert!(text.contains("\"wifiOffWithLan\": true"), "{text}");
        assert!(!text.contains(WIFI_ROAM_TO_STRONGEST), "{text}");
        assert!(text.contains("\"wifiLog\": true"), "{text}");
        assert_eq!(UserPreferences::from_json(&text), preferences);
        let read = UserPreferences::from_json(r#"{"wifiRoamToStrongest": true, "wifiLog": 1}"#);
        assert!(read.wifi.roam_to_strongest);
        assert!(!read.wifi.log);
    }

    #[test]
    fn automation_is_written_only_when_switched_on() {
        let mut preferences = UserPreferences::default();
        assert!(!preferences.automation);
        assert!(!preferences.to_json().contains(AUTOMATION));
        preferences.automation = true;
        let text = preferences.to_json();
        assert!(text.contains("\"automation\": true"), "{text}");
        assert_eq!(UserPreferences::from_json(&text), preferences);
    }

    #[test]
    fn the_notice_of_the_automation_is_written_only_when_not_default() {
        let mut preferences = UserPreferences::default();
        assert_eq!(
            preferences.automation_notice,
            AutomationNotice::Notification
        );
        assert!(!preferences.to_json().contains(AUTOMATION_NOTICE));
        for notice in [AutomationNotice::Countdown, AutomationNotice::Silent] {
            preferences.automation_notice = notice;
            let text = preferences.to_json();
            assert!(
                text.contains(&format!("\"automationNotice\": \"{}\"", notice.name())),
                "{text}"
            );
            assert_eq!(UserPreferences::from_json(&text), preferences);
        }
        for notice in AutomationNotice::ALL {
            assert_eq!(AutomationNotice::from_name(notice.name()), Some(notice));
        }
        // A name of a newer program gives the default and stays in the file
        // until the user chooses.
        let read = UserPreferences::from_json(r#"{"automationNotice": "banner"}"#);
        assert_eq!(read.automation_notice, AutomationNotice::Notification);
        assert!(read.to_json().contains("\"automationNotice\": \"banner\""));
        let read = UserPreferences::from_json(r#"{"automationNotice": 3}"#);
        assert!(!read.to_json().contains(AUTOMATION_NOTICE));
    }

    #[test]
    fn unknown_tray_action_gives_the_default_and_is_kept() {
        let text = r#"{"trayClick": "radar", "trayDoubleClick": 3, "hiddenAdapters": []}"#;
        let preferences = UserPreferences::from_json(text);
        assert_eq!(preferences.tray_click, TrayAction::NetworkInfo);
        assert_eq!(preferences.tray_double_click, TrayAction::MainWindow);
        let written = preferences.to_json();
        assert!(written.contains("\"trayClick\": \"radar\""));
        assert!(!written.contains(TRAY_DOUBLE_CLICK));

        let mut changed = preferences.clone();
        changed.tray_click = TrayAction::MainWindow;
        assert!(changed.to_json().contains("\"trayClick\": \"mainWindow\""));
    }

    #[test]
    fn tray_action_names_round_trip() {
        for action in TrayAction::ALL {
            assert_eq!(TrayAction::from_name(action.name()), Some(action));
        }
        assert_eq!(TrayAction::from_name("NetworkInfo"), None);
    }

    #[test]
    fn scanner_favorites_round_trip_and_invalid_ones_are_skipped() {
        let preferences = UserPreferences::from_json(
            r#"{"scannerFavorites": [
                {"address": "192.168.0.20", "mac": "00-11-22-33-44-55", "name": "nas"},
                {"address": "fd00::1"},
                {"address": "no address"},
                {"mac": "00-11-22-33-44-66"},
                "text"
            ]}"#,
        );
        assert_eq!(
            preferences.scanner_favorites,
            [
                Favorite {
                    address: "192.168.0.20".parse().unwrap(),
                    mac: Some("00-11-22-33-44-55".parse().unwrap()),
                    name: Some("nas".to_owned()),
                },
                Favorite {
                    address: "fd00::1".parse().unwrap(),
                    mac: None,
                    name: None,
                },
            ]
        );
        let json = preferences.to_json();
        assert_eq!(UserPreferences::from_json(&json), preferences);
        assert!(
            !UserPreferences::default()
                .to_json()
                .contains(SCANNER_FAVORITES)
        );
    }

    #[test]
    fn file_is_saved_and_loaded() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("netmorph").join("preferences.json");
        assert_eq!(UserPreferences::load(&path), UserPreferences::default());

        let mut preferences = UserPreferences::default();
        preferences.set_adapter_hidden(id(ID_A), true);
        preferences.save(&path).unwrap();
        preferences.set_adapter_hidden(id(ID_B), true);
        preferences.save(&path).unwrap();
        assert_eq!(UserPreferences::load(&path), preferences);
        assert!(!path.with_extension("json.tmp").exists());

        std::fs::write(&path, [0xff, 0xfe]).unwrap();
        assert_eq!(UserPreferences::load(&path), UserPreferences::default());
    }
}
