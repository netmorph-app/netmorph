// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Fields of the settings of the driver and the network of the adapter of a
//! tab under "Further settings": driver properties, MAC address, protocol
//! bindings, Wi-Fi connection and network category. What the driver offers
//! is read from the adapter ([`DriverInfo`]). Design:
//! `docs/network.md#setting-types`,
//! `docs/wifi.md#setting-wifi-connection`.

use std::fmt;

use netmorph_core::adapter::{AdapterId, MacAddress};
use netmorph_core::bindings::{Binding, BindingValue, BindingsSetting};
use netmorph_core::driver::{DriverPropertiesSetting, DriverProperty, PropertyValue, ValueRange};
use netmorph_core::mac_address::MacAddressSetting;
use netmorph_core::network_category::{NetworkCategory, NetworkCategorySetting};
use netmorph_core::profile::Subprofile;
use netmorph_core::setting::{SettingIssue, SettingKind};
use netmorph_core::wifi_connection::WifiConnectionSetting;
use netmorph_core::wifi_profile::{WifiInterface, WlanProfile};
use netmorph_i18n::tr;

use crate::ip_form::RowKey;

/// One of the settings of the driver and the network of the adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AdapterSetting {
    /// `driver-properties`.
    DriverProperties,
    /// `mac-address`.
    MacAddress,
    /// `bindings`.
    Bindings,
    /// `wifi-connection`.
    WifiConnection,
    /// `network-category`.
    NetworkCategory,
}

impl AdapterSetting {
    /// All, in the order of their rows.
    pub const ALL: [Self; 5] = [
        Self::DriverProperties,
        Self::MacAddress,
        Self::Bindings,
        Self::WifiConnection,
        Self::NetworkCategory,
    ];

    /// Name of the row.
    pub fn label(self) -> &'static str {
        match self {
            Self::DriverProperties => tr!("common.driver-properties"),
            Self::MacAddress => tr!("common.mac-address"),
            Self::Bindings => tr!("common.protocol-bindings"),
            Self::WifiConnection => tr!("common.wi-fi-connection"),
            Self::NetworkCategory => tr!("common.network-category"),
        }
    }

    /// Name of its setting kind in the profile file, e.g. for "Copy
    /// setting".
    pub fn kind_name(self) -> &'static str {
        self.default_kind().name()
    }

    /// Whether the setting is edited in the side panel; the others are
    /// edited in their row.
    pub fn has_panel(self) -> bool {
        matches!(self, Self::DriverProperties | Self::Bindings)
    }

    fn index(self) -> usize {
        match self {
            Self::DriverProperties => 0,
            Self::MacAddress => 1,
            Self::Bindings => 2,
            Self::NetworkCategory => 3,
            Self::WifiConnection => 4,
        }
    }

    pub(crate) fn of(kind: &SettingKind) -> Option<Self> {
        Some(match kind {
            SettingKind::DriverProperties(_) => Self::DriverProperties,
            SettingKind::MacAddress(_) => Self::MacAddress,
            SettingKind::Bindings(_) => Self::Bindings,
            SettingKind::WifiConnection(_) => Self::WifiConnection,
            SettingKind::NetworkCategory(_) => Self::NetworkCategory,
            _ => return None,
        })
    }

    fn default_kind(self) -> SettingKind {
        match self {
            Self::DriverProperties => {
                SettingKind::DriverProperties(DriverPropertiesSetting::default())
            }
            Self::MacAddress => SettingKind::MacAddress(MacAddressSetting::default()),
            Self::Bindings => SettingKind::Bindings(BindingsSetting::default()),
            Self::WifiConnection => SettingKind::WifiConnection(WifiConnectionSetting::default()),
            Self::NetworkCategory => {
                SettingKind::NetworkCategory(NetworkCategorySetting::default())
            }
        }
    }
}

impl fmt::Display for AdapterSetting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// A text field of the settings of the adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AdapterField {
    /// The own MAC address, empty for the hardware address.
    MacAddress,
    /// The access point of the Wi-Fi connection, empty for any of the
    /// network.
    WifiBssid,
    /// The value of a driver property that is a number or a text.
    PropertyValue(RowKey),
}

/// A driver property the setting sets, as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropertyRow {
    /// Key of the row, stays while the row exists.
    pub key: RowKey,
    /// Keyword of the property.
    pub keyword: String,
    /// The value as typed or chosen.
    pub value: String,
    /// Name of the property the driver showed.
    pub name: Option<String>,
    /// Name of the value the driver showed.
    pub value_name: Option<String>,
}

impl PropertyRow {
    /// Name of the property for the user.
    pub fn label(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.keyword)
    }
}

/// What was read from the adapter of a tab for the side panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriverInfo {
    /// Name of the adapter for messages.
    pub adapter: String,
    /// The properties the driver offers, in the order to show them.
    pub properties: Result<Vec<DriverProperty>, String>,
    /// The bindings of the adapter, without hidden components.
    pub bindings: Result<Vec<Binding>, String>,
}

/// A WLAN profile the Wi-Fi connection can take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiChoice {
    /// Text of the entry: the name and what is special about the profile.
    pub label: String,
    /// Name of the profile.
    pub profile: String,
    /// Whether the setting names this profile.
    pub chosen: bool,
}

/// The WLAN profiles to choose from for the Wi-Fi connection of a tab.
///
/// `adapter` is the adapter of the tab on this computer, if it is found.
/// For a Wi-Fi adapter these are its profiles in the order of Windows.
/// Otherwise, e.g. for "first connected adapter", the profiles of all Wi-Fi
/// adapters are offered, each name once. The profile the adapter is
/// connected with is marked, and so is a chosen profile that does not
/// exist here: the profile may be meant for another computer.
pub fn wifi_choices(
    chosen: &str,
    adapter: Option<AdapterId>,
    interfaces: &[WifiInterface],
    profiles: &[WlanProfile],
) -> Vec<WifiChoice> {
    let adapter = adapter.filter(|id| interfaces.iter().any(|interface| interface.id == *id));
    let connected = |name: &str| {
        interfaces.iter().any(|interface| {
            adapter.is_none_or(|id| interface.id == id)
                && interface.connected_profile.as_deref() == Some(name)
        })
    };
    let mut choices: Vec<WifiChoice> = Vec::new();
    for profile in profiles {
        if adapter.is_some_and(|id| profile.interface != id)
            || choices.iter().any(|choice| choice.profile == profile.name)
        {
            continue;
        }
        choices.push(WifiChoice {
            label: if connected(&profile.name) {
                tr!("adapter-form.connected", name = profile.name)
            } else {
                profile.name.clone()
            },
            profile: profile.name.clone(),
            chosen: profile.name == chosen,
        });
    }
    if !chosen.is_empty() && !choices.iter().any(|choice| choice.chosen) {
        choices.insert(
            0,
            WifiChoice {
                label: tr!("adapter-form.no-such-profile-here", chosen),
                profile: chosen.to_owned(),
                chosen: true,
            },
        );
    }
    choices
}

/// Why a setting cannot be stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterFormError {
    /// The setting.
    pub setting: AdapterSetting,
    /// What is wrong.
    pub message: String,
}

/// The settings of the driver and the network of a tab as typed.
#[derive(Debug, Clone, PartialEq)]
pub struct AdapterForm {
    apply: [bool; 5],
    properties: Vec<PropertyRow>,
    next_key: RowKey,
    mac_address: String,
    bindings: Vec<BindingValue>,
    category: NetworkCategory,
    wifi_profile: String,
    wifi_bssid: String,
}

impl Default for AdapterForm {
    fn default() -> Self {
        Self {
            apply: [false; 5],
            properties: Vec::new(),
            next_key: 1,
            mac_address: String::new(),
            bindings: Vec::new(),
            category: NetworkCategory::default(),
            wifi_profile: String::new(),
            wifi_bssid: String::new(),
        }
    }
}

impl AdapterForm {
    /// The fields of the first setting of each kind of the subprofile.
    pub fn from_subprofile(subprofile: &Subprofile) -> Self {
        let mut form = Self::default();
        let mut seen = [false; 5];
        for setting in &subprofile.settings {
            if let Some(which) = AdapterSetting::of(&setting.kind)
                && !seen[which.index()]
            {
                seen[which.index()] = true;
                form.set_content(&setting.kind);
                form.apply[which.index()] = setting.apply;
            }
        }
        form
    }

    /// Replaces the content of the setting of this kind, keeping its switch.
    /// False for another kind.
    pub fn set_content(&mut self, kind: &SettingKind) -> bool {
        match kind {
            SettingKind::DriverProperties(setting) => {
                self.properties.clear();
                for property in &setting.properties {
                    let key = self.take_key();
                    self.properties.push(PropertyRow {
                        key,
                        keyword: property.keyword.clone(),
                        value: property.value.clone(),
                        name: property.name.clone(),
                        value_name: property.value_name.clone(),
                    });
                }
            }
            SettingKind::MacAddress(setting) => {
                self.mac_address = setting
                    .address
                    .map(|address| address.to_string())
                    .unwrap_or_default();
            }
            SettingKind::Bindings(setting) => self.bindings.clone_from(&setting.bindings),
            SettingKind::NetworkCategory(setting) => self.category = setting.category,
            SettingKind::WifiConnection(setting) => {
                self.wifi_profile.clone_from(&setting.profile);
                self.wifi_bssid = setting
                    .bssid
                    .map(|bssid| bssid.to_string())
                    .unwrap_or_default();
            }
            _ => return false,
        }
        true
    }

    fn take_key(&mut self) -> RowKey {
        let key = self.next_key;
        self.next_key += 1;
        key
    }

    // --- switches -----------------------------------------------------

    /// Whether the setting is applied.
    pub fn applies(&self, setting: AdapterSetting) -> bool {
        self.apply[setting.index()]
    }

    /// Switches the setting on or off; the content is kept.
    pub fn set_apply(&mut self, setting: AdapterSetting, apply: bool) {
        self.apply[setting.index()] = apply;
    }

    /// How many of the settings are applied.
    pub fn applied_count(&self) -> usize {
        self.apply.iter().filter(|apply| **apply).count()
    }

    // --- network category ---------------------------------------------

    /// The network category.
    pub fn category(&self) -> NetworkCategory {
        self.category
    }

    /// Chooses the network category.
    pub fn set_category(&mut self, category: NetworkCategory) {
        self.category = category;
    }

    // --- Wi-Fi connection ---------------------------------------------

    /// The WLAN profile the adapter connects with; empty to disconnect.
    pub fn wifi_profile(&self) -> &str {
        &self.wifi_profile
    }

    /// Chooses the WLAN profile; an empty name disconnects.
    pub fn set_wifi_profile(&mut self, profile: &str) {
        profile.clone_into(&mut self.wifi_profile);
    }

    // --- driver properties --------------------------------------------

    /// The properties the setting sets.
    pub fn properties(&self) -> &[PropertyRow] {
        &self.properties
    }

    /// The row of a property, compared without case.
    pub fn property(&self, keyword: &str) -> Option<&PropertyRow> {
        self.properties
            .iter()
            .find(|row| row.keyword.eq_ignore_ascii_case(keyword))
    }

    /// Sets the property of the driver, with its value in effect, or stops
    /// setting it.
    pub fn set_property_checked(&mut self, property: &DriverProperty, checked: bool) {
        if !checked {
            self.properties
                .retain(|row| !row.keyword.eq_ignore_ascii_case(&property.keyword));
            return;
        }
        if self.property(&property.keyword).is_some() {
            return;
        }
        let value = property
            .current()
            .map(str::to_owned)
            .or_else(|| match &property.range {
                ValueRange::Choice(choices) => choices.first().map(|choice| choice.value.clone()),
                ValueRange::Number { min, .. } => Some(min.to_string()),
                ValueRange::Text => None,
            })
            .unwrap_or_default();
        let key = self.take_key();
        let row = property.value(&value);
        self.properties.push(PropertyRow {
            key,
            keyword: row.keyword,
            value: row.value,
            name: row.name,
            value_name: row.value_name,
        });
    }

    /// Chooses the value of a property from the choices of its driver.
    pub fn choose_property_value(&mut self, property: &DriverProperty, value: &str) {
        if let Some(row) = self
            .properties
            .iter_mut()
            .find(|row| row.keyword.eq_ignore_ascii_case(&property.keyword))
        {
            let chosen = property.value(value);
            row.value = chosen.value;
            row.name = chosen.name;
            row.value_name = chosen.value_name;
        }
    }

    /// Removes a property, e.g. one the driver does not offer.
    pub fn remove_property(&mut self, key: RowKey) {
        self.properties.retain(|row| row.key != key);
    }

    /// Problems of the properties with the driver that was read: a property
    /// it does not offer or a value out of its range. Warnings, because the
    /// profile may be meant for another adapter.
    pub fn property_issues(&self, offered: &[DriverProperty]) -> Vec<(RowKey, String)> {
        self.properties
            .iter()
            .filter_map(|row| {
                let message = match netmorph_core::driver::find(offered, &row.keyword) {
                    None => tr!("adapter-form.is-not-offered-by-this", row = row.label()),
                    Some(property) => property.check(&row.value).err()?,
                };
                Some((row.key, message))
            })
            .collect()
    }

    // --- bindings -----------------------------------------------------

    /// The components the setting switches.
    pub fn bindings(&self) -> &[BindingValue] {
        &self.bindings
    }

    /// What the setting does with a component: None leaves it unchanged.
    pub fn binding(&self, component: &str) -> Option<bool> {
        self.bindings
            .iter()
            .find(|binding| binding.component.eq_ignore_ascii_case(component))
            .map(|binding| binding.enabled)
    }

    /// Switches a component on or off, or leaves it unchanged with None.
    pub fn set_binding(&mut self, binding: &Binding, enabled: Option<bool>) {
        let position = self
            .bindings
            .iter()
            .position(|value| value.component.eq_ignore_ascii_case(&binding.component));
        match (position, enabled) {
            (Some(index), None) => {
                self.bindings.remove(index);
            }
            (Some(index), Some(enabled)) => {
                self.bindings[index] = BindingValue {
                    enabled,
                    ..binding.value()
                };
            }
            (None, Some(enabled)) => self.bindings.push(BindingValue {
                enabled,
                ..binding.value()
            }),
            (None, None) => {}
        }
    }

    /// Stops switching a component, e.g. one the adapter does not have.
    pub fn remove_binding(&mut self, component: &str) {
        self.bindings
            .retain(|binding| !binding.component.eq_ignore_ascii_case(component));
    }

    // --- text fields --------------------------------------------------

    /// Every text field with its text.
    pub fn text_fields(&self) -> Vec<(AdapterField, &str)> {
        let mut fields = vec![
            (AdapterField::MacAddress, self.mac_address.as_str()),
            (AdapterField::WifiBssid, self.wifi_bssid.as_str()),
        ];
        for row in &self.properties {
            fields.push((AdapterField::PropertyValue(row.key), row.value.as_str()));
        }
        fields
    }

    /// The text of a field; None for a removed property.
    pub fn value(&self, field: AdapterField) -> Option<&str> {
        match field {
            AdapterField::MacAddress => Some(&self.mac_address),
            AdapterField::WifiBssid => Some(&self.wifi_bssid),
            AdapterField::PropertyValue(key) => self
                .properties
                .iter()
                .find(|row| row.key == key)
                .map(|row| row.value.as_str()),
        }
    }

    /// Changes the text of a field. False for a removed property.
    pub fn set_value(&mut self, field: AdapterField, text: &str) -> bool {
        match field {
            AdapterField::MacAddress => text.clone_into(&mut self.mac_address),
            AdapterField::WifiBssid => text.clone_into(&mut self.wifi_bssid),
            AdapterField::PropertyValue(key) => {
                let Some(row) = self.properties.iter_mut().find(|row| row.key == key) else {
                    return false;
                };
                if row.value != text {
                    text.clone_into(&mut row.value);
                    // The name the driver showed belongs to the old value.
                    row.value_name = None;
                }
            }
        }
        true
    }

    /// What is wrong with the text of a field, if it cannot be stored.
    pub fn field_error(&self, field: AdapterField) -> Option<String> {
        let text = self.value(field)?.trim();
        match field {
            AdapterField::MacAddress => parse_mac(text).err(),
            AdapterField::WifiBssid => parse_bssid(text).err(),
            AdapterField::PropertyValue(_) => text
                .is_empty()
                .then(|| tr!("adapter-form.enter-a-value").to_owned()),
        }
    }

    /// The setting as stored, or the first field that cannot be read.
    pub fn to_kind(&self, setting: AdapterSetting) -> Result<SettingKind, AdapterFormError> {
        let error = |message: String| AdapterFormError { setting, message };
        Ok(match setting {
            AdapterSetting::DriverProperties => {
                let mut properties = Vec::with_capacity(self.properties.len());
                for row in &self.properties {
                    if let Some(message) = self.field_error(AdapterField::PropertyValue(row.key)) {
                        return Err(error(format!("{}: {message}", row.label())));
                    }
                    properties.push(PropertyValue {
                        keyword: row.keyword.clone(),
                        value: row.value.trim().to_owned(),
                        name: row.name.clone(),
                        value_name: row.value_name.clone(),
                    });
                }
                SettingKind::DriverProperties(DriverPropertiesSetting { properties })
            }
            AdapterSetting::MacAddress => SettingKind::MacAddress(MacAddressSetting::new(
                parse_mac(self.mac_address.trim()).map_err(error)?,
            )),
            AdapterSetting::Bindings => SettingKind::Bindings(BindingsSetting {
                bindings: self.bindings.clone(),
            }),
            AdapterSetting::NetworkCategory => {
                SettingKind::NetworkCategory(NetworkCategorySetting::new(self.category))
            }
            AdapterSetting::WifiConnection => SettingKind::WifiConnection(WifiConnectionSetting {
                profile: self.wifi_profile.clone(),
                bssid: parse_bssid(self.wifi_bssid.trim()).map_err(error)?,
            }),
        })
    }

    /// Errors and warnings of the setting: a field that cannot be read, or
    /// the result of checking the setting.
    pub fn issues(&self, setting: AdapterSetting) -> Vec<SettingIssue> {
        match self.to_kind(setting) {
            Ok(kind) => kind.validate(),
            Err(error) => vec![SettingIssue::error(error.message)],
        }
    }

    /// Whether the setting holds its default content.
    pub fn is_default(&self, setting: AdapterSetting) -> bool {
        self.to_kind(setting)
            .is_ok_and(|kind| kind == setting.default_kind())
    }

    /// Whether no setting is applied and all hold their default content.
    pub fn is_empty(&self) -> bool {
        AdapterSetting::ALL
            .iter()
            .all(|&setting| !self.applies(setting) && self.is_default(setting))
    }

    /// Whether an own MAC address is entered, for the hint below its row.
    pub fn has_own_mac_address(&self) -> bool {
        !self.mac_address.trim().is_empty()
    }

    /// One line about the content, e.g. `2 properties` or `IPv6 off`.
    pub fn summary(&self, setting: AdapterSetting) -> String {
        match setting {
            AdapterSetting::DriverProperties => match self.properties.as_slice() {
                [] => tr!("adapter-form.none-the-driver-keeps-its").to_owned(),
                [row] => format!(
                    "{} {}",
                    row.label(),
                    row.value_name.as_deref().unwrap_or(row.value.trim())
                ),
                rows => tr!("adapter-form.properties", count = rows.len()),
            },
            AdapterSetting::Bindings => match self.bindings.as_slice() {
                [] => tr!("adapter-form.none-the-bindings-stay").to_owned(),
                [binding] => binding.label(),
                bindings => tr!("adapter-form.components", count = bindings.len()),
            },
            AdapterSetting::MacAddress => match self.mac_address.trim() {
                "" => tr!("common.hardware-address").to_owned(),
                address => address.to_owned(),
            },
            AdapterSetting::NetworkCategory => self.category.to_string(),
            AdapterSetting::WifiConnection => {
                match (self.wifi_profile.as_str(), self.wifi_bssid.trim()) {
                    ("", _) => tr!("common.disconnect").to_owned(),
                    (profile, "") => profile.to_owned(),
                    (profile, bssid) => tr!("common.over", profile, bssid),
                }
            }
        }
    }
}

/// Nothing for an empty text, otherwise the MAC address.
fn parse_mac(text: &str) -> Result<Option<MacAddress>, String> {
    if text.is_empty() {
        return Ok(None);
    }
    text.parse()
        .map(Some)
        .map_err(|_| tr!("adapter-form.enter-a-mac-address-like").to_owned())
}

/// Nothing for an empty text, otherwise the address of an access point.
fn parse_bssid(text: &str) -> Result<Option<MacAddress>, String> {
    if text.is_empty() {
        return Ok(None);
    }
    text.parse()
        .map(Some)
        .map_err(|_| tr!("adapter-form.enter-the-address-of-an").to_owned())
}

#[cfg(test)]
mod tests {
    use netmorph_core::driver::Choice;
    use netmorph_core::setting::Setting;

    use super::*;

    fn speed() -> DriverProperty {
        DriverProperty {
            keyword: "*SpeedDuplex".to_owned(),
            name: "Speed & Duplex".to_owned(),
            value: Some("0".to_owned()),
            default: Some("0".to_owned()),
            range: ValueRange::Choice(vec![
                Choice {
                    value: "0".to_owned(),
                    name: "Auto".to_owned(),
                },
                Choice {
                    value: "6".to_owned(),
                    name: "1 Gbps Full".to_owned(),
                },
            ]),
        }
    }

    fn jumbo() -> DriverProperty {
        DriverProperty {
            keyword: "*JumboPacket".to_owned(),
            name: "Jumbo Packet".to_owned(),
            value: None,
            default: Some("1514".to_owned()),
            range: ValueRange::Number {
                min: 1514,
                max: 9014,
                step: 1,
                base: 10,
            },
        }
    }

    fn ipv6() -> Binding {
        Binding {
            component: "ms_tcpip6".to_owned(),
            name: "IPv6".to_owned(),
            enabled: true,
        }
    }

    #[test]
    fn a_new_form_is_empty_and_holds_the_defaults() {
        let form = AdapterForm::default();
        assert!(form.is_empty());
        for setting in AdapterSetting::ALL {
            assert_eq!(form.to_kind(setting).unwrap(), setting.default_kind());
            assert!(form.issues(setting).is_empty(), "{setting}");
        }
    }

    #[test]
    fn properties_are_chosen_from_the_driver() {
        let mut form = AdapterForm::default();
        form.set_property_checked(&speed(), true);
        form.set_property_checked(&jumbo(), true);
        form.set_property_checked(&jumbo(), true);
        assert_eq!(form.properties().len(), 2);
        assert_eq!(
            form.summary(AdapterSetting::DriverProperties),
            "2 properties"
        );
        form.choose_property_value(&speed(), "6");
        let jumbo_key = form.property("*jumbopacket").unwrap().key;
        assert!(form.set_value(AdapterField::PropertyValue(jumbo_key), "9014"));
        let Ok(SettingKind::DriverProperties(setting)) =
            form.to_kind(AdapterSetting::DriverProperties)
        else {
            panic!();
        };
        assert_eq!(setting.properties[0].label(), "Speed & Duplex 1 Gbps Full");
        assert_eq!(setting.properties[1].value, "9014");
        assert_eq!(setting.properties[1].value_name, None);
        assert!(form.property_issues(&[speed(), jumbo()]).is_empty());
        assert!(form.set_value(AdapterField::PropertyValue(jumbo_key), "20000"));
        assert_eq!(
            form.property_issues(&[speed(), jumbo()]),
            [(
                jumbo_key,
                "Jumbo Packet takes 1514 to 9014, not 20000".to_owned()
            )]
        );
        assert_eq!(
            form.property_issues(&[speed()])[0].1,
            "Jumbo Packet is not offered by this driver"
        );
        assert!(form.set_value(AdapterField::PropertyValue(jumbo_key), " "));
        assert_eq!(
            form.to_kind(AdapterSetting::DriverProperties)
                .unwrap_err()
                .message,
            "Jumbo Packet: Enter a value"
        );
        form.set_property_checked(&jumbo(), false);
        assert_eq!(form.properties().len(), 1);
    }

    #[test]
    fn mac_address_is_read_and_checked() {
        let mut form = AdapterForm::default();
        form.set_value(AdapterField::MacAddress, "02:00:4c:4f:4f:51");
        assert_eq!(
            form.to_kind(AdapterSetting::MacAddress).unwrap(),
            SettingKind::MacAddress(MacAddressSetting::new(Some(
                "02-00-4C-4F-4F-51".parse().unwrap()
            )))
        );
        assert!(form.has_own_mac_address());
        form.set_value(AdapterField::MacAddress, "00-11-22-33-44-55");
        assert!(!form.issues(AdapterSetting::MacAddress)[0].is_error());
        form.set_value(AdapterField::MacAddress, "01-11-22-33-44-55");
        assert!(form.issues(AdapterSetting::MacAddress)[0].is_error());
        form.set_value(AdapterField::MacAddress, "zz");
        assert!(form.field_error(AdapterField::MacAddress).is_some());
        assert!(form.to_kind(AdapterSetting::MacAddress).is_err());
    }

    #[test]
    fn the_wifi_connection_takes_a_profile_and_an_access_point() {
        let wifi = AdapterSetting::WifiConnection;
        let mut form = AdapterForm::default();
        assert_eq!(wifi.kind_name(), "wifi-connection");
        assert!(!wifi.has_panel());
        assert_eq!(form.summary(wifi), "Disconnect");
        assert!(form.is_default(wifi));

        form.set_wifi_profile("Plant");
        assert_eq!(form.wifi_profile(), "Plant");
        assert_eq!(form.summary(wifi), "Plant");
        assert_eq!(
            form.to_kind(wifi).unwrap(),
            SettingKind::WifiConnection(WifiConnectionSetting::connect("Plant"))
        );
        form.set_value(AdapterField::WifiBssid, " 02:1a:2b:3c:4d:5e ");
        assert_eq!(
            form.to_kind(wifi).unwrap(),
            SettingKind::WifiConnection(WifiConnectionSetting::connect_to(
                "Plant",
                "02-1A-2B-3C-4D-5E".parse().unwrap()
            ))
        );
        assert!(form.issues(wifi).is_empty());
        form.set_value(AdapterField::WifiBssid, "zz");
        assert!(form.field_error(AdapterField::WifiBssid).is_some());
        assert!(form.to_kind(wifi).is_err());
        assert!(form.issues(wifi)[0].is_error());

        // An access point without a profile cannot be stored.
        form.set_wifi_profile("");
        form.set_value(AdapterField::WifiBssid, "02-1A-2B-3C-4D-5E");
        assert!(form.issues(wifi)[0].is_error());

        let setting =
            WifiConnectionSetting::connect_to("Plant", "02-1A-2B-3C-4D-5E".parse().unwrap());
        assert!(form.set_content(&SettingKind::WifiConnection(setting.clone())));
        assert_eq!(form.summary(wifi), "Plant over 02-1A-2B-3C-4D-5E");
        assert_eq!(
            form.to_kind(wifi).unwrap(),
            SettingKind::WifiConnection(setting)
        );
    }

    #[test]
    fn wifi_profiles_are_offered_for_the_adapter_of_the_tab() {
        use netmorph_core::wifi_profile::ProfileScope;

        let interface = |id: u128, connected: Option<&str>| WifiInterface {
            id: AdapterId::from_u128(id),
            description: format!("Wi-Fi {id}"),
            connected_profile: connected.map(str::to_owned),
            connected_bssid: None,
        };
        let profile = |interface: u128, name: &str| WlanProfile {
            interface: AdapterId::from_u128(interface),
            name: name.to_owned(),
            scope: ProfileScope::AllUsers,
            details: None,
        };
        let interfaces = [interface(1, Some("Plant")), interface(2, Some("Office"))];
        let profiles = [
            profile(1, "Plant"),
            profile(1, "Guest"),
            profile(2, "Office"),
            profile(2, "Plant"),
        ];
        let labels = |chosen: &str, adapter: Option<u128>| -> Vec<(String, bool)> {
            wifi_choices(
                chosen,
                adapter.map(AdapterId::from_u128),
                &interfaces,
                &profiles,
            )
            .into_iter()
            .map(|choice| (choice.label, choice.chosen))
            .collect()
        };
        let entry = |label: &str, chosen: bool| (label.to_owned(), chosen);
        assert_eq!(
            labels("Guest", Some(1)),
            [entry("Plant (connected)", false), entry("Guest", true)]
        );
        assert_eq!(
            labels("Guest", Some(2)),
            [
                entry("Guest (no such profile here)", true),
                entry("Office (connected)", false),
                entry("Plant", false),
            ]
        );
        // An adapter without Wi-Fi or none: every profile once.
        for adapter in [None, Some(3)] {
            assert_eq!(
                labels("", adapter),
                [
                    entry("Plant (connected)", false),
                    entry("Guest", false),
                    entry("Office (connected)", false),
                ]
            );
        }
        // The names of profiles differ by case.
        assert_eq!(
            labels("plant", Some(1))[0],
            entry("plant (no such profile here)", true)
        );
    }

    #[test]
    fn bindings_are_switched_or_left_unchanged() {
        let mut form = AdapterForm::default();
        assert_eq!(form.binding("ms_tcpip6"), None);
        form.set_binding(&ipv6(), Some(false));
        assert_eq!(form.binding("MS_TCPIP6"), Some(false));
        assert_eq!(form.summary(AdapterSetting::Bindings), "IPv6 off");
        form.set_binding(&ipv6(), Some(true));
        assert_eq!(form.bindings().len(), 1);
        form.set_binding(&ipv6(), None);
        assert!(form.is_default(AdapterSetting::Bindings));
        form.set_binding(&ipv6(), Some(false));
        form.remove_binding("ms_tcpip6");
        assert!(form.bindings().is_empty());
    }

    #[test]
    fn the_first_setting_of_each_kind_is_shown_and_stored_as_it_was() {
        let mut subprofile = Subprofile::new("LAN");
        let driver = DriverPropertiesSetting {
            properties: vec![speed().value("6")],
        };
        subprofile
            .settings
            .push(Setting::new(SettingKind::DriverProperties(driver.clone())));
        subprofile.settings.push(Setting {
            apply: false,
            ..Setting::new(SettingKind::NetworkCategory(NetworkCategorySetting::new(
                NetworkCategory::Public,
            )))
        });
        let form = AdapterForm::from_subprofile(&subprofile);
        assert!(form.applies(AdapterSetting::DriverProperties));
        assert!(!form.applies(AdapterSetting::NetworkCategory));
        assert_eq!(form.category(), NetworkCategory::Public);
        assert_eq!(
            form.to_kind(AdapterSetting::DriverProperties).unwrap(),
            SettingKind::DriverProperties(driver)
        );
        assert_eq!(form.applied_count(), 1);
        assert!(!form.is_empty());
    }
}
