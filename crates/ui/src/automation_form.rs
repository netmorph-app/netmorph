// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The conditions of a profile as the side panel "Automation" edits them:
//! a row per condition with its kind, its choices and the text of its
//! fields as typed, checked when the profile is saved.
//!
//! A row keeps what was entered for every kind, so that choosing another
//! kind and coming back loses nothing; only the fields of the chosen kind
//! are shown and saved.

use std::collections::BTreeSet;

use netmorph_core::adapter::{AdapterReference, ConnectionKind, MacAddress};
use netmorph_core::automation::{
    AdapterCondition, Automation, Condition, ConditionKind, LinkState, MAX_CONDITIONS, MatchMode,
    any_adapter,
};
use netmorph_core::condition::{
    GatewayCondition, NetworkCondition, PingCondition, Reachability, TimeCondition, TimeOfDay,
    UserCondition, VpnCondition, Weekday, WifiCondition, WifiTest, category_label, host_problem,
};
use netmorph_core::network_category::ProfileCategory;
use netmorph_i18n::tr;

use crate::adapter_choice::same_choice;
use crate::ip_form::RowKey;

/// A text field of a condition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConditionField {
    /// Name of a Wi-Fi network.
    Ssid(RowKey),
    /// MAC address of an access point.
    Bssid(RowKey),
    /// Signal strength in dBm.
    Dbm(RowKey),
    /// Name of a network of Windows.
    NetworkName(RowKey),
    /// MAC address of a gateway.
    Mac(RowKey),
    /// Host of a ping.
    Host(RowKey),
    /// Name of a VPN.
    VpnName(RowKey),
    /// Start of a time window.
    From(RowKey),
    /// End of a time window.
    To(RowKey),
    /// Name of a user.
    UserName(RowKey),
}

impl ConditionField {
    /// The row of the field.
    pub fn key(self) -> RowKey {
        match self {
            Self::Ssid(key)
            | Self::Bssid(key)
            | Self::Dbm(key)
            | Self::NetworkName(key)
            | Self::Mac(key)
            | Self::Host(key)
            | Self::VpnName(key)
            | Self::From(key)
            | Self::To(key)
            | Self::UserName(key) => key,
        }
    }

    /// Example shown in the empty field.
    pub fn placeholder(self) -> &'static str {
        match self {
            Self::Ssid(_) => tr!("automation-form.name-ssid"),
            Self::Bssid(_) => tr!("automation-form.bssid-optional"),
            Self::Dbm(_) => "-70",
            Self::NetworkName(_) => tr!("automation-form.name-e-g-plant-example"),
            Self::Mac(_) => "00-11-22-33-44-55",
            Self::Host(_) => tr!("automation-form.192-168-0-1-or"),
            Self::VpnName(_) => tr!("automation-form.any-vpn"),
            Self::From(_) => "08:00",
            Self::To(_) => "17:00",
            Self::UserName(_) => tr!("automation-form.user-or-domain-user"),
        }
    }
}

/// One condition in the editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConditionRow {
    /// Key of the row, stable while the editor shows the profile.
    pub key: RowKey,
    /// The kind chosen.
    pub kind: ConditionKind,
    /// Adapter of an adapter condition.
    pub adapter: AdapterReference,
    /// State of an adapter, network, gateway or VPN condition.
    pub link: LinkState,
    /// Test of a Wi-Fi condition.
    pub wifi: WifiTest,
    /// State of a ping condition.
    pub reach: Reachability,
    /// Category of a network condition, `None` for any.
    pub category: Option<ProfileCategory>,
    /// Days of a time condition.
    pub days: BTreeSet<Weekday>,
    /// Name of a Wi-Fi network.
    pub ssid: String,
    /// MAC address of an access point.
    pub bssid: String,
    /// Signal strength in dBm.
    pub dbm: String,
    /// Name of a network of Windows.
    pub network_name: String,
    /// MAC address of a gateway.
    pub mac: String,
    /// Host of a ping.
    pub host: String,
    /// Name of a VPN.
    pub vpn_name: String,
    /// Start of a time window.
    pub from: String,
    /// End of a time window.
    pub to: String,
    /// Name of a user.
    pub user_name: String,
}

/// Why a row cannot be saved.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RowError {
    /// The field with the error, `None` if it is about the row as a whole.
    field: Option<ConditionField>,
    message: String,
}

impl RowError {
    fn row(message: String) -> Self {
        Self {
            field: None,
            message,
        }
    }

    fn field(field: ConditionField, message: impl Into<String>) -> Self {
        Self {
            field: Some(field),
            message: message.into(),
        }
    }
}

fn optional(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

impl ConditionRow {
    /// A row of the kind with the values a new condition starts with.
    fn new(key: RowKey, kind: ConditionKind) -> Self {
        Self {
            key,
            kind,
            adapter: any_adapter(ConnectionKind::Lan),
            link: LinkState::Connected,
            wifi: WifiTest::InRange,
            reach: Reachability::Reachable,
            category: None,
            days: Weekday::ALL[..5].iter().copied().collect(),
            ssid: String::new(),
            bssid: String::new(),
            dbm: "-70".to_owned(),
            network_name: String::new(),
            mac: String::new(),
            host: String::new(),
            vpn_name: String::new(),
            from: "08:00".to_owned(),
            to: "17:00".to_owned(),
            user_name: String::new(),
        }
    }

    fn of(key: RowKey, condition: &Condition) -> Self {
        let mut row = Self::new(key, condition.kind());
        match condition {
            Condition::Adapter(condition) => {
                row.adapter = condition.adapter.clone();
                row.link = condition.state;
            }
            Condition::Wifi(condition) => {
                row.ssid = condition.ssid.clone().unwrap_or_default();
                row.bssid = condition
                    .bssid
                    .map(|bssid| bssid.to_string())
                    .unwrap_or_default();
                row.wifi = condition.state;
                if let Some(dbm) = condition.dbm {
                    row.dbm = dbm.to_string();
                }
            }
            Condition::Network(condition) => {
                row.network_name = condition.name.clone().unwrap_or_default();
                row.category = condition.category;
                row.link = condition.state;
            }
            Condition::Gateway(condition) => {
                row.mac = condition.mac.to_string();
                row.link = condition.state;
            }
            Condition::Ping(condition) => {
                row.host.clone_from(&condition.host);
                row.reach = condition.state;
            }
            Condition::Vpn(condition) => {
                row.vpn_name = condition.name.clone().unwrap_or_default();
                row.link = condition.state;
            }
            Condition::Time(condition) => {
                row.days.clone_from(&condition.days);
                row.from = condition.from.to_string();
                row.to = condition.to.to_string();
            }
            Condition::User(condition) => row.user_name.clone_from(&condition.name),
        }
        row
    }

    /// The text fields of the kind chosen, in the order shown.
    pub fn fields(&self) -> Vec<(ConditionField, &str)> {
        let key = self.key;
        match self.kind {
            ConditionKind::Adapter => Vec::new(),
            ConditionKind::Wifi => {
                let mut fields = vec![
                    (ConditionField::Ssid(key), self.ssid.as_str()),
                    (ConditionField::Bssid(key), self.bssid.as_str()),
                ];
                if self.wifi.needs_dbm() {
                    fields.push((ConditionField::Dbm(key), self.dbm.as_str()));
                }
                fields
            }
            ConditionKind::Network => {
                vec![(ConditionField::NetworkName(key), self.network_name.as_str())]
            }
            ConditionKind::Gateway => vec![(ConditionField::Mac(key), self.mac.as_str())],
            ConditionKind::Ping => vec![(ConditionField::Host(key), self.host.as_str())],
            ConditionKind::Vpn => vec![(ConditionField::VpnName(key), self.vpn_name.as_str())],
            ConditionKind::Time => vec![
                (ConditionField::From(key), self.from.as_str()),
                (ConditionField::To(key), self.to.as_str()),
            ],
            ConditionKind::User => vec![(ConditionField::UserName(key), self.user_name.as_str())],
        }
    }

    /// The states the kind offers and the one chosen. A time and a user
    /// have none.
    pub fn states(&self) -> (Vec<&'static str>, usize) {
        fn choice<T: Copy + PartialEq>(
            all: &[T],
            current: T,
            label: impl Fn(T) -> &'static str,
        ) -> (Vec<&'static str>, usize) {
            (
                all.iter().map(|&state| label(state)).collect(),
                all.iter().position(|&state| state == current).unwrap_or(0),
            )
        }
        match self.kind {
            ConditionKind::Adapter
            | ConditionKind::Network
            | ConditionKind::Gateway
            | ConditionKind::Vpn => choice(&LinkState::ALL, self.link, LinkState::label),
            ConditionKind::Wifi => choice(&WifiTest::ALL, self.wifi, WifiTest::label),
            ConditionKind::Ping => choice(&Reachability::ALL, self.reach, Reachability::label),
            ConditionKind::Time | ConditionKind::User => (Vec::new(), 0),
        }
    }

    fn set_state(&mut self, index: usize) {
        match self.kind {
            ConditionKind::Adapter
            | ConditionKind::Network
            | ConditionKind::Gateway
            | ConditionKind::Vpn => {
                if let Some(&state) = LinkState::ALL.get(index) {
                    self.link = state;
                }
            }
            ConditionKind::Wifi => {
                if let Some(&state) = WifiTest::ALL.get(index) {
                    self.wifi = state;
                }
            }
            ConditionKind::Ping => {
                if let Some(&state) = Reachability::ALL.get(index) {
                    self.reach = state;
                }
            }
            ConditionKind::Time | ConditionKind::User => {}
        }
    }

    fn text_mut(&mut self, field: ConditionField) -> &mut String {
        match field {
            ConditionField::Ssid(_) => &mut self.ssid,
            ConditionField::Bssid(_) => &mut self.bssid,
            ConditionField::Dbm(_) => &mut self.dbm,
            ConditionField::NetworkName(_) => &mut self.network_name,
            ConditionField::Mac(_) => &mut self.mac,
            ConditionField::Host(_) => &mut self.host,
            ConditionField::VpnName(_) => &mut self.vpn_name,
            ConditionField::From(_) => &mut self.from,
            ConditionField::To(_) => &mut self.to,
            ConditionField::UserName(_) => &mut self.user_name,
        }
    }

    /// The condition the row stands for, or what keeps it from being one.
    fn condition(&self) -> Result<Condition, RowError> {
        let key = self.key;
        let mac = |field: ConditionField, text: &str| {
            text.trim()
                .parse::<MacAddress>()
                .map_err(|error| RowError::field(field, error.to_string()))
        };
        let time = |field: ConditionField, text: &str| {
            text.trim()
                .parse::<TimeOfDay>()
                .map_err(|error| RowError::field(field, error.to_string()))
        };
        let condition = match self.kind {
            ConditionKind::Adapter => Condition::Adapter(AdapterCondition {
                adapter: self.adapter.clone(),
                state: self.link,
            }),
            ConditionKind::Wifi => {
                let bssid = match self.bssid.trim() {
                    "" => None,
                    text => Some(mac(ConditionField::Bssid(key), text)?),
                };
                let dbm = if self.wifi.needs_dbm() {
                    Some(self.dbm.trim().parse::<i32>().map_err(|_| {
                        RowError::field(
                            ConditionField::Dbm(key),
                            tr!(
                                "automation-form.is-no-signal-strength-expected",
                                dbm = self.dbm.trim()
                            ),
                        )
                    })?)
                } else {
                    None
                };
                Condition::Wifi(WifiCondition {
                    // Spaces can be part of the name of a network.
                    ssid: (!self.ssid.is_empty()).then(|| self.ssid.clone()),
                    bssid,
                    state: self.wifi,
                    dbm,
                })
            }
            ConditionKind::Network => Condition::Network(NetworkCondition {
                name: optional(&self.network_name),
                category: self.category,
                state: self.link,
            }),
            ConditionKind::Gateway if self.mac.trim().is_empty() => {
                return Err(RowError::field(
                    ConditionField::Mac(key),
                    tr!("automation-form.a-gateway-condition-names-no"),
                ));
            }
            ConditionKind::Gateway => Condition::Gateway(GatewayCondition {
                mac: mac(ConditionField::Mac(key), &self.mac)?,
                state: self.link,
            }),
            ConditionKind::Ping => {
                if let Some(message) = host_problem(&self.host) {
                    return Err(RowError::field(ConditionField::Host(key), message));
                }
                Condition::Ping(PingCondition {
                    host: self.host.trim().to_owned(),
                    state: self.reach,
                })
            }
            ConditionKind::Vpn => Condition::Vpn(VpnCondition {
                name: optional(&self.vpn_name),
                state: self.link,
            }),
            ConditionKind::Time => Condition::Time(TimeCondition {
                days: self.days.clone(),
                from: time(ConditionField::From(key), &self.from)?,
                to: time(ConditionField::To(key), &self.to)?,
            }),
            ConditionKind::User => Condition::User(UserCondition {
                name: self.user_name.trim().to_owned(),
            }),
        };
        match condition.problem() {
            Some(message) => Err(RowError::row(message)),
            None => Ok(condition),
        }
    }
}

/// The categories a network condition offers, `None` for any, with their
/// texts.
pub fn category_choices() -> [(Option<ProfileCategory>, &'static str); 4] {
    [
        (None, tr!("automation-form.any-category")),
        (
            Some(ProfileCategory::Private),
            category_label(ProfileCategory::Private),
        ),
        (
            Some(ProfileCategory::Public),
            category_label(ProfileCategory::Public),
        ),
        (
            Some(ProfileCategory::Domain),
            category_label(ProfileCategory::Domain),
        ),
    ]
}

/// The conditions of a profile in the editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomationForm {
    apply: bool,
    match_mode: MatchMode,
    rows: Vec<ConditionRow>,
    next_key: RowKey,
}

impl Default for AutomationForm {
    fn default() -> Self {
        Self::new(&Automation::default())
    }
}

impl AutomationForm {
    /// The form filled from saved conditions.
    pub fn new(automation: &Automation) -> Self {
        let rows: Vec<ConditionRow> = (1..)
            .zip(&automation.conditions)
            .map(|(key, condition)| ConditionRow::of(key, condition))
            .collect();
        Self {
            apply: automation.apply,
            match_mode: automation.match_mode,
            next_key: rows.len() as RowKey + 1,
            rows,
        }
    }

    /// Whether the automation considers the profile.
    pub fn apply(&self) -> bool {
        self.apply
    }

    /// Switches the conditions of the profile on or off.
    pub fn set_apply(&mut self, apply: bool) {
        self.apply = apply;
    }

    /// How the conditions are combined.
    pub fn match_mode(&self) -> MatchMode {
        self.match_mode
    }

    /// Chooses how the conditions are combined.
    pub fn set_match_mode(&mut self, mode: MatchMode) {
        self.match_mode = mode;
    }

    /// The conditions in their order.
    pub fn rows(&self) -> &[ConditionRow] {
        &self.rows
    }

    /// Whether another condition fits.
    pub fn can_add(&self) -> bool {
        self.rows.len() < MAX_CONDITIONS
    }

    /// Adds a condition of the kind with its first values and returns the
    /// key of its row, `None` if the profile has the most conditions.
    pub fn add(&mut self, kind: ConditionKind) -> Option<RowKey> {
        if !self.can_add() {
            return None;
        }
        let key = self.next_key;
        self.next_key += 1;
        self.rows.push(ConditionRow::new(key, kind));
        Some(key)
    }

    /// Removes a condition.
    pub fn remove(&mut self, key: RowKey) {
        self.rows.retain(|row| row.key != key);
    }

    fn row_mut(&mut self, key: RowKey) -> Option<&mut ConditionRow> {
        self.rows.iter_mut().find(|row| row.key == key)
    }

    fn row(&self, key: RowKey) -> Option<&ConditionRow> {
        self.rows.iter().find(|row| row.key == key)
    }

    /// Chooses the kind of a condition. What was entered for other kinds
    /// stays in the row.
    pub fn set_kind(&mut self, key: RowKey, kind: ConditionKind) {
        if let Some(row) = self.row_mut(key) {
            row.kind = kind;
        }
    }

    /// Chooses the adapter of an adapter condition. Choosing the adapter
    /// it already has keeps the stored reference.
    pub fn set_adapter(&mut self, key: RowKey, adapter: AdapterReference) {
        if let Some(row) = self.row_mut(key)
            && !same_choice(Some(&row.adapter), Some(&adapter))
        {
            row.adapter = adapter;
        }
    }

    /// Chooses the state of a condition by its place in
    /// [`ConditionRow::states`].
    pub fn set_state(&mut self, key: RowKey, index: usize) {
        if let Some(row) = self.row_mut(key) {
            row.set_state(index);
        }
    }

    /// Chooses the category of a network condition, `None` for any.
    pub fn set_category(&mut self, key: RowKey, category: Option<ProfileCategory>) {
        if let Some(row) = self.row_mut(key) {
            row.category = category;
        }
    }

    /// Adds a day to a time condition or takes it away.
    pub fn toggle_day(&mut self, key: RowKey, day: Weekday) {
        if let Some(row) = self.row_mut(key)
            && !row.days.remove(&day)
        {
            row.days.insert(day);
        }
    }

    /// Takes the text of a field as typed.
    pub fn set_value(&mut self, field: ConditionField, text: &str) {
        if let Some(row) = self.row_mut(field.key()) {
            text.clone_into(row.text_mut(field));
        }
    }

    /// Every text field shown with its text.
    pub fn text_fields(&self) -> Vec<(ConditionField, &str)> {
        self.rows.iter().flat_map(ConditionRow::fields).collect()
    }

    /// Why the text of a field cannot be saved, `None` if it can.
    pub fn field_error(&self, field: ConditionField) -> Option<String> {
        let error = self.row(field.key())?.condition().err()?;
        (error.field == Some(field)).then_some(error.message)
    }

    /// Why a condition cannot be saved, whichever field it is about.
    pub fn row_error(&self, key: RowKey) -> Option<String> {
        self.row(key)?.condition().err().map(|error| error.message)
    }

    /// The conditions as the profile stores them, or the first error.
    pub fn to_automation(&self) -> Result<Automation, String> {
        let conditions = self
            .rows
            .iter()
            .map(|row| row.condition().map_err(|error| error.message))
            .collect::<Result<Vec<_>, _>>()?;
        let automation = Automation {
            apply: self.apply,
            match_mode: self.match_mode,
            conditions,
        };
        match automation.problem() {
            Some(message) => Err(message),
            None => Ok(automation),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form_with(kind: ConditionKind) -> (AutomationForm, RowKey) {
        let mut form = AutomationForm::default();
        let key = form.add(kind).unwrap();
        (form, key)
    }

    fn only(form: &AutomationForm) -> Condition {
        let mut automation = form.to_automation().unwrap();
        assert_eq!(automation.conditions.len(), 1);
        automation.conditions.remove(0)
    }

    #[test]
    fn a_new_form_has_no_conditions_and_is_switched_on() {
        let form = AutomationForm::default();
        assert!(form.apply());
        assert_eq!(form.match_mode(), MatchMode::All);
        assert!(form.rows().is_empty());
        assert_eq!(form.to_automation().unwrap(), Automation::default());
    }

    #[test]
    fn every_kind_starts_with_values_or_names_what_is_missing() {
        let (form, _) = form_with(ConditionKind::Adapter);
        assert_eq!(only(&form).describe(), "any LAN adapter connected");
        let (form, _) = form_with(ConditionKind::Vpn);
        assert_eq!(only(&form).describe(), "any VPN connected");
        let (form, _) = form_with(ConditionKind::Time);
        assert_eq!(
            only(&form).describe(),
            "Mon, Tue, Wed, Thu, Fri 08:00–17:00"
        );
        for (kind, message) in [
            (
                ConditionKind::Wifi,
                "a Wi-Fi condition names neither network nor access point",
            ),
            (
                ConditionKind::Network,
                "a network condition names neither name nor category",
            ),
            (
                ConditionKind::Gateway,
                "a gateway condition names no MAC address",
            ),
            (ConditionKind::Ping, "a ping names no host"),
            (ConditionKind::User, "the name of a user is empty"),
        ] {
            let (form, key) = form_with(kind);
            assert_eq!(form.to_automation().unwrap_err(), message, "{kind:?}");
            assert_eq!(form.row_error(key).as_deref(), Some(message));
        }
    }

    #[test]
    fn wifi_fields_follow_the_test_chosen() {
        let (mut form, key) = form_with(ConditionKind::Wifi);
        let fields = |form: &AutomationForm| -> Vec<ConditionField> {
            form.text_fields()
                .into_iter()
                .map(|(field, _)| field)
                .collect()
        };
        assert_eq!(
            fields(&form),
            [ConditionField::Ssid(key), ConditionField::Bssid(key)]
        );
        form.set_value(ConditionField::Ssid(key), "Plant Floor");
        assert_eq!(only(&form).describe(), "Wi-Fi \"Plant Floor\" in range");
        let (states, selected) = form.rows()[0].states();
        assert_eq!(states.len(), 6);
        assert_eq!(states[selected], "in range");
        form.set_state(key, 2);
        assert_eq!(fields(&form).last(), Some(&ConditionField::Dbm(key)));
        assert_eq!(
            only(&form).describe(),
            "Wi-Fi \"Plant Floor\" at -70 dBm or stronger"
        );
        form.set_value(ConditionField::Dbm(key), "strong");
        assert_eq!(
            form.field_error(ConditionField::Dbm(key)).as_deref(),
            Some("'strong' is no signal strength, expected e.g. -70")
        );
        assert_eq!(form.field_error(ConditionField::Ssid(key)), None);
        form.set_value(ConditionField::Dbm(key), "20");
        // Out of range: about the row, no field is marked alone.
        assert_eq!(form.field_error(ConditionField::Dbm(key)), None);
        assert!(form.row_error(key).unwrap().contains("outside"));
        form.set_value(ConditionField::Dbm(key), " -80 ");
        form.set_value(ConditionField::Bssid(key), "00:11:22:33:44:55");
        form.set_value(ConditionField::Ssid(key), "");
        assert_eq!(
            only(&form).describe(),
            "Wi-Fi 00-11-22-33-44-55 at -80 dBm or stronger"
        );
        form.set_value(ConditionField::Bssid(key), "0011");
        assert!(form.field_error(ConditionField::Bssid(key)).is_some());
        // The signal strength is not checked while no test uses it.
        form.set_value(ConditionField::Bssid(key), "");
        form.set_value(ConditionField::Ssid(key), "Plant");
        form.set_value(ConditionField::Dbm(key), "x");
        form.set_state(key, 4);
        assert_eq!(only(&form).describe(), "Wi-Fi \"Plant\" connected");
    }

    #[test]
    fn rows_of_the_other_kinds_become_conditions() {
        let (mut form, key) = form_with(ConditionKind::Network);
        form.set_category(key, Some(ProfileCategory::Private));
        form.set_state(key, 1);
        assert_eq!(only(&form).describe(), "a private network not connected");
        form.set_value(ConditionField::NetworkName(key), " plant.example ");
        form.set_category(key, None);
        assert_eq!(
            only(&form).describe(),
            "network \"plant.example\" not connected"
        );

        let (mut form, key) = form_with(ConditionKind::Gateway);
        form.set_value(ConditionField::Mac(key), "0011223344aa");
        assert_eq!(
            only(&form).describe(),
            "gateway 00-11-22-33-44-AA connected"
        );

        let (mut form, key) = form_with(ConditionKind::Ping);
        form.set_value(ConditionField::Host(key), " plc.plant.example ");
        form.set_state(key, 1);
        assert_eq!(
            only(&form).describe(),
            "plc.plant.example does not answer a ping"
        );
        form.set_value(ConditionField::Host(key), "two words");
        assert!(form.field_error(ConditionField::Host(key)).is_some());

        let (mut form, key) = form_with(ConditionKind::Vpn);
        form.set_value(ConditionField::VpnName(key), "Company");
        assert_eq!(only(&form).describe(), "VPN \"Company\" connected");

        let (mut form, key) = form_with(ConditionKind::Time);
        form.toggle_day(key, Weekday::Sat);
        form.toggle_day(key, Weekday::Mon);
        form.set_value(ConditionField::From(key), "22:00");
        form.set_value(ConditionField::To(key), "6:00");
        assert_eq!(
            only(&form).describe(),
            "Tue, Wed, Thu, Fri, Sat 22:00–06:00"
        );
        form.set_value(ConditionField::To(key), "6");
        assert_eq!(
            form.field_error(ConditionField::To(key)).as_deref(),
            Some("'6' is no time, expected e.g. 08:30")
        );
        form.set_value(ConditionField::To(key), "06:00");
        for day in Weekday::ALL {
            if form.rows()[0].days.contains(&day) {
                form.toggle_day(key, day);
            }
        }
        assert_eq!(
            form.row_error(key).as_deref(),
            Some("a time condition names no day")
        );
        assert_eq!(form.rows()[0].states().0, Vec::<&str>::new());

        let (mut form, key) = form_with(ConditionKind::User);
        form.set_value(ConditionField::UserName(key), r" PLANT\operator ");
        assert_eq!(only(&form).describe(), r"user PLANT\operator signed in");
    }

    #[test]
    fn saved_conditions_fill_the_form_and_come_back_unchanged() {
        let (mut form, wifi) = form_with(ConditionKind::Wifi);
        form.set_value(ConditionField::Ssid(wifi), "Plant");
        form.set_value(ConditionField::Bssid(wifi), "00-11-22-33-44-55");
        form.set_state(wifi, 3);
        form.set_value(ConditionField::Dbm(wifi), "-60");
        for kind in [
            ConditionKind::Adapter,
            ConditionKind::Vpn,
            ConditionKind::Time,
        ] {
            form.add(kind);
        }
        let network = form.add(ConditionKind::Network).unwrap();
        form.set_category(network, Some(ProfileCategory::Domain));
        let gateway = form.add(ConditionKind::Gateway).unwrap();
        form.set_value(ConditionField::Mac(gateway), "00-11-22-33-44-01");
        let ping = form.add(ConditionKind::Ping).unwrap();
        form.set_value(ConditionField::Host(ping), "10.0.0.1");
        let user = form.add(ConditionKind::User).unwrap();
        form.set_value(ConditionField::UserName(user), "operator");
        form.set_apply(false);
        form.set_match_mode(MatchMode::Any);
        let automation = form.to_automation().unwrap();
        assert_eq!(automation.conditions.len(), 8);
        assert!(!automation.apply);
        let again = AutomationForm::new(&automation);
        assert_eq!(again.to_automation().unwrap(), automation);
        assert_eq!(again.rows()[0].dbm, "-60");
        // New rows get keys the filled ones do not have.
        let mut again = again;
        assert_eq!(again.add(ConditionKind::Adapter), Some(9));
    }

    #[test]
    fn another_kind_keeps_what_was_entered() {
        let (mut form, key) = form_with(ConditionKind::Ping);
        form.set_value(ConditionField::Host(key), "10.0.0.1");
        form.set_kind(key, ConditionKind::User);
        assert_eq!(form.text_fields(), [(ConditionField::UserName(key), "")]);
        form.set_kind(key, ConditionKind::Ping);
        assert_eq!(only(&form).describe(), "10.0.0.1 answers a ping");
        form.remove(key);
        assert!(form.rows().is_empty());
        form.set_value(ConditionField::Host(key), "gone");
        assert_eq!(form.field_error(ConditionField::Host(key)), None);
    }

    #[test]
    fn the_adapter_and_the_number_of_conditions_are_kept_in_bounds() {
        let (mut form, key) = form_with(ConditionKind::Adapter);
        form.set_adapter(key, any_adapter(ConnectionKind::Wlan));
        form.set_state(key, 1);
        form.set_state(key, 9);
        assert_eq!(only(&form).describe(), "any WLAN adapter not connected");
        while form.add(ConditionKind::Adapter).is_some() {}
        assert_eq!(form.rows().len(), MAX_CONDITIONS);
        assert!(!form.can_add());
        assert_eq!(category_choices()[0], (None, "any category"));
        assert_eq!(category_choices()[3].1, "domain");
    }
}
