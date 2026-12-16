// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Automatic activation: the conditions of a profile and the engine that
//! decides which profile to activate.
//!
//! A profile carries its conditions in the property `automation`. They are
//! checked against [`Facts`], what is known about the computer right now.
//! [`choose`] picks the first profile in the order of the profile file whose
//! conditions are met; [`Engine`] turns a sequence of such choices into
//! activations: a choice has to last before it counts, and a profile is not
//! activated again right after its last automatic activation, so that
//! conditions that flicker do not switch profiles back and forth.
//!
//! Times are milliseconds of any monotonic clock the caller chooses; the
//! functions only compare them. Details in
//! `docs/automation.md#engine`.

use std::collections::{BTreeSet, HashMap};

use netmorph_i18n::tr;
use serde::{Deserialize, Serialize};

use crate::adapter::{
    AdapterId, AdapterReference, AdapterStatus, ConnectionKind, NetworkAdapter, Resolution,
};
pub use crate::condition::ConditionKind;
use crate::condition::{
    GatewayCondition, LocalTime, NetworkCondition, Observed, PingCondition, TimeCondition,
    UserCondition, VpnCondition, WifiCondition, host_problem,
};
use crate::profile::{ItemId, ProfileDocument};

/// Time the choice of a profile has to last before it is acted upon.
pub const SETTLE_MS: u64 = 5_000;

/// Time after the automatic activation of a profile within which the engine
/// does not activate the same profile again.
pub const REPEAT_MS: u64 = 60_000;

/// Most conditions of one profile.
pub const MAX_CONDITIONS: usize = 32;

/// When and whether a profile is activated automatically.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Automation {
    /// Whether the automation considers the profile. Without it the
    /// conditions are kept but not checked.
    pub apply: bool,
    /// How the conditions are combined.
    #[serde(rename = "match")]
    pub match_mode: MatchMode,
    /// The conditions. Without one the profile is never activated
    /// automatically.
    #[serde(default)]
    pub conditions: Vec<Condition>,
}

impl Default for Automation {
    fn default() -> Self {
        Self {
            apply: true,
            match_mode: MatchMode::All,
            conditions: Vec::new(),
        }
    }
}

/// How the conditions of a profile are combined.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MatchMode {
    /// Every condition has to be met.
    #[default]
    All,
    /// At least one condition has to be met.
    Any,
}

impl MatchMode {
    /// Both modes, in the order of the choice.
    pub const ALL: [Self; 2] = [Self::All, Self::Any];

    /// Text of the choice.
    pub fn label(self) -> &'static str {
        match self {
            Self::All => tr!("automation.all-conditions"),
            Self::Any => tr!("automation.at-least-one-condition"),
        }
    }
}

/// One condition of a profile. The set of kinds is closed like the one of
/// the settings; in the profile file the property `kind` names the variant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Condition {
    /// A network adapter is connected or not.
    Adapter(AdapterCondition),
    /// A Wi-Fi network is in range, received with some strength or
    /// connected.
    Wifi(WifiCondition),
    /// An adapter is connected with a network Windows identified.
    Network(NetworkCondition),
    /// A default gateway has a MAC address.
    Gateway(GatewayCondition),
    /// A host answers a ping.
    Ping(PingCondition),
    /// A VPN is connected.
    Vpn(VpnCondition),
    /// The local time is within a window.
    Time(TimeCondition),
    /// A user is signed in.
    User(UserCondition),
}

/// Condition on the connection of a network adapter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AdapterCondition {
    /// The adapter: a chosen one, or any adapter of the kinds named by
    /// "first connected".
    pub adapter: AdapterReference,
    /// The state the adapter has to have.
    pub state: LinkState,
}

/// Whether an adapter is connected to a network.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkState {
    /// Connected to a network.
    #[default]
    Connected,
    /// Anything else: no cable, disabled, not present.
    Disconnected,
}

impl LinkState {
    /// Both states, in the order of the choice.
    pub const ALL: [Self; 2] = [Self::Connected, Self::Disconnected];

    /// Text of the choice and of descriptions.
    pub fn label(self) -> &'static str {
        match self {
            Self::Connected => tr!("common.connected-lower"),
            Self::Disconnected => tr!("common.not-connected"),
        }
    }
}

/// What is known about the computer when the conditions are checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Facts<'a> {
    /// The network adapters, `None` until they have been read.
    pub adapters: Option<&'a [NetworkAdapter]>,
    /// Adapters the user has hidden. They do not count for a condition on
    /// any adapter of a kind; a condition on a chosen adapter sees them.
    pub hidden: &'a BTreeSet<AdapterId>,
    /// What was read for the other kinds of conditions.
    pub observed: &'a Observed,
    /// Day and time in the time zone of the computer, `None` if unknown.
    pub time: Option<LocalTime>,
    /// The user who is signed in.
    pub user: SignedIn<'a>,
}

/// Who is signed in, as the program that checks the conditions sees it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SignedIn<'a> {
    /// Not known.
    #[default]
    Unknown,
    /// Nobody: the service checks the conditions before sign-in.
    Nobody,
    /// The user of the program that checks, written `DOMAIN\name`.
    User(&'a str),
}

impl<'a> From<Option<&'a str>> for SignedIn<'a> {
    /// A name is that user, no name is unknown.
    fn from(user: Option<&'a str>) -> Self {
        user.map_or(Self::Unknown, Self::User)
    }
}

impl Facts<'static> {
    /// Nothing is known.
    pub const UNKNOWN: Self = Self {
        adapters: None,
        hidden: &BTreeSet::new(),
        observed: &Observed::new(),
        time: None,
        user: SignedIn::Unknown,
    };
}

/// Result of checking a condition or the conditions of a profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Verdict {
    /// Met.
    Met,
    /// Not met.
    NotMet,
    /// Cannot be told from the facts, e.g. before the adapters are read.
    Unknown,
}

impl From<bool> for Verdict {
    fn from(met: bool) -> Self {
        if met { Self::Met } else { Self::NotMet }
    }
}

impl Condition {
    /// Checks the condition.
    pub fn evaluate(&self, facts: &Facts<'_>) -> Verdict {
        match self {
            Self::Adapter(condition) => condition.evaluate(facts),
            Self::Wifi(condition) => condition.evaluate(facts),
            Self::Network(condition) => condition.evaluate(facts),
            Self::Gateway(condition) => condition.evaluate(facts),
            Self::Ping(condition) => condition.evaluate(facts),
            Self::Vpn(condition) => condition.evaluate(facts),
            Self::Time(condition) => condition.evaluate(facts),
            Self::User(condition) => condition.evaluate(facts),
        }
    }

    /// The kind of the condition.
    pub fn kind(&self) -> ConditionKind {
        match self {
            Self::Adapter(_) => ConditionKind::Adapter,
            Self::Wifi(_) => ConditionKind::Wifi,
            Self::Network(_) => ConditionKind::Network,
            Self::Gateway(_) => ConditionKind::Gateway,
            Self::Ping(_) => ConditionKind::Ping,
            Self::Vpn(_) => ConditionKind::Vpn,
            Self::Time(_) => ConditionKind::Time,
            Self::User(_) => ConditionKind::User,
        }
    }

    /// Short text for lists and the log, e.g. `Ethernet 2 connected`.
    pub fn describe(&self) -> String {
        match self {
            Self::Adapter(condition) => condition.describe(),
            Self::Wifi(condition) => condition.describe(),
            Self::Network(condition) => condition.describe(),
            Self::Gateway(condition) => condition.describe(),
            Self::Ping(condition) => condition.describe(),
            Self::Vpn(condition) => condition.describe(),
            Self::Time(condition) => condition.describe(),
            Self::User(condition) => condition.describe(),
        }
    }

    /// Why the condition cannot be saved, `None` if it can.
    pub fn problem(&self) -> Option<String> {
        match self {
            Self::Adapter(condition) => match &condition.adapter {
                AdapterReference::Fixed(fixed) if fixed.name.trim().is_empty() => {
                    Some(tr!("automation.a-condition-names-an-adapter").to_owned())
                }
                AdapterReference::FirstConnected(kinds) if kinds.is_empty() => {
                    Some(tr!("automation.a-condition-names-no-kind").to_owned())
                }
                _ => None,
            },
            Self::Wifi(condition) => condition.problem(),
            Self::Network(condition) => condition.problem(),
            Self::Gateway(_) => None,
            Self::Ping(condition) => host_problem(&condition.host),
            Self::Vpn(condition) => condition.problem(),
            Self::Time(condition) => condition.problem(),
            Self::User(condition) => condition.problem(),
        }
    }
}

impl AdapterCondition {
    /// Whether the adapter is connected, `None` if that cannot be told.
    fn connected(&self, facts: &Facts<'_>) -> Option<bool> {
        let adapters = facts.adapters?;
        match &self.adapter {
            AdapterReference::Fixed(_) => match self.adapter.resolve(adapters) {
                Resolution::Found { adapter, .. } => {
                    Some(adapter.status == AdapterStatus::Connected)
                }
                Resolution::NotFound => Some(false),
                Resolution::Ambiguous => None,
            },
            AdapterReference::FirstConnected(kinds) => Some(adapters.iter().any(|adapter| {
                adapter.status == AdapterStatus::Connected
                    && !facts.hidden.contains(&adapter.id)
                    && kinds.iter().any(|kind| kind.adapter_kind() == adapter.kind)
            })),
        }
    }

    fn evaluate(&self, facts: &Facts<'_>) -> Verdict {
        match self.connected(facts) {
            Some(connected) => (connected == (self.state == LinkState::Connected)).into(),
            None => Verdict::Unknown,
        }
    }

    fn describe(&self) -> String {
        format!(
            "{} {}",
            any_adapter_label(&self.adapter),
            self.state.label()
        )
    }
}

/// Name of the adapter of a condition: the name of a chosen adapter or
/// `any LAN adapter`.
pub fn any_adapter_label(reference: &AdapterReference) -> String {
    match reference {
        AdapterReference::Fixed(fixed) => fixed.name.clone(),
        AdapterReference::FirstConnected(kinds) => {
            let kinds: Vec<String> = kinds.iter().map(ToString::to_string).collect();
            tr!(
                "automation.any-adapter",
                kinds = kinds.join(tr!("common.or"))
            )
        }
    }
}

/// The reference a condition on any adapter of one kind stores.
pub fn any_adapter(kind: ConnectionKind) -> AdapterReference {
    AdapterReference::FirstConnected(vec![kind])
}

impl Automation {
    /// Whether the automation considers the profile at all: switched on and
    /// with at least one condition.
    pub fn is_active(&self) -> bool {
        self.apply && !self.conditions.is_empty()
    }

    /// Checks the conditions. A profile that is switched off or has no
    /// condition is never met.
    ///
    /// With "all" one condition that is not met decides, with "any" one that
    /// is met; an unknown condition only matters if no other decides.
    pub fn evaluate(&self, facts: &Facts<'_>) -> Verdict {
        if !self.is_active() {
            return Verdict::NotMet;
        }
        let verdicts: Vec<Verdict> = self
            .conditions
            .iter()
            .map(|condition| condition.evaluate(facts))
            .collect();
        let (decides, otherwise) = match self.match_mode {
            MatchMode::All => (Verdict::NotMet, Verdict::Met),
            MatchMode::Any => (Verdict::Met, Verdict::NotMet),
        };
        if verdicts.contains(&decides) {
            decides
        } else if verdicts.contains(&Verdict::Unknown) {
            Verdict::Unknown
        } else {
            otherwise
        }
    }

    /// The conditions that cannot be told from the facts, described, for
    /// the log.
    pub fn unknown(&self, facts: &Facts<'_>) -> Vec<String> {
        self.conditions
            .iter()
            .filter(|condition| condition.evaluate(facts) == Verdict::Unknown)
            .map(Condition::describe)
            .collect()
    }

    /// The conditions as one line, e.g. `Ethernet 2 connected and any WLAN
    /// adapter not connected`.
    pub fn describe(&self) -> String {
        let word = match self.match_mode {
            MatchMode::All => tr!("automation.and"),
            MatchMode::Any => tr!("common.or"),
        };
        self.conditions
            .iter()
            .map(Condition::describe)
            .collect::<Vec<_>>()
            .join(word)
    }

    /// Why the automation cannot be saved, `None` if it can.
    pub fn problem(&self) -> Option<String> {
        if self.conditions.len() > MAX_CONDITIONS {
            return Some(tr!(
                "automation.conditions-allowed-are-up-to",
                count = self.conditions.len(),
                max_conditions = MAX_CONDITIONS
            ));
        }
        self.conditions.iter().find_map(Condition::problem)
    }
}

/// The profile the automation wants active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Choice {
    /// The first profile whose conditions are met.
    Profile(ItemId),
    /// No profile has its conditions met.
    None,
    /// A profile that would come first cannot be told yet.
    Unknown,
}

/// Picks the profile to activate: the first in the order of the profile
/// file whose conditions are met, see [`ProfileDocument::all_profiles`].
/// Profiles further down do not matter then. If the conditions of a profile
/// cannot be told before one is met, nothing is chosen.
pub fn choose(document: &ProfileDocument, facts: &Facts<'_>) -> Choice {
    for profile in document.all_profiles() {
        let Some(automation) = &profile.automation else {
            continue;
        };
        match automation.evaluate(facts) {
            Verdict::Met => return Choice::Profile(profile.id),
            Verdict::Unknown => return Choice::Unknown,
            Verdict::NotMet => {}
        }
    }
    Choice::None
}

/// The first profile in the order of the profile file whose conditions
/// cannot be told, with those conditions: what [`choose`] waits for when it
/// answers [`Choice::Unknown`].
pub fn waiting_for(document: &ProfileDocument, facts: &Facts<'_>) -> Option<(ItemId, Vec<String>)> {
    document.all_profiles().into_iter().find_map(|profile| {
        let automation = profile.automation.as_ref()?;
        (automation.evaluate(facts) == Verdict::Unknown)
            .then(|| (profile.id, automation.unknown(facts)))
    })
}

/// How a profile with conditions stands in the choice of the automation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Standing {
    /// The automation does not consider the profile: it is switched off or
    /// has no condition.
    Off,
    /// Its conditions are met and no profile comes first: the choice.
    Chosen,
    /// Its conditions are met, but this profile further up is chosen.
    Outranked(ItemId),
    /// Its conditions are met, but those of this profile further up cannot
    /// be told yet.
    Waiting(ItemId),
    /// Its conditions are not met.
    NotMet,
    /// Its conditions cannot be told from the facts.
    Unknown,
}

/// Every profile with conditions in the order of the profile file with its
/// standing. A profile is [`Standing::Chosen`] exactly if [`choose`] picks
/// it.
pub fn standings(document: &ProfileDocument, facts: &Facts<'_>) -> Vec<(ItemId, Standing)> {
    let mut chosen = None;
    let mut unknown = None;
    document
        .all_profiles()
        .into_iter()
        .filter_map(|profile| {
            let automation = profile.automation.as_ref()?;
            let standing = if !automation.is_active() {
                Standing::Off
            } else {
                match (automation.evaluate(facts), chosen, unknown) {
                    (Verdict::NotMet, ..) => Standing::NotMet,
                    (Verdict::Unknown, ..) => {
                        unknown.get_or_insert(profile.id);
                        Standing::Unknown
                    }
                    (Verdict::Met, Some(first), _) => Standing::Outranked(first),
                    (Verdict::Met, None, Some(first)) => Standing::Waiting(first),
                    (Verdict::Met, None, None) => {
                        chosen = Some(profile.id);
                        Standing::Chosen
                    }
                }
            };
            Some((profile.id, standing))
        })
        .collect()
}

/// What the engine asks for after a step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Activate this profile. The caller answers with [`Engine::started`]
    /// or [`Engine::deferred`].
    Activate(ItemId),
    /// The conditions of the profile activated last are not met any more
    /// and no other profile takes its place. Nothing is activated.
    Released(ItemId),
    /// The profile is chosen again but was activated automatically less
    /// than [`REPEAT_MS`] ago; it is activated once that time has passed.
    /// Reported once per wait.
    Held {
        /// The profile.
        profile: ItemId,
        /// Time left in milliseconds.
        wait_ms: u64,
    },
}

/// A choice that has to last before it counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Pending {
    target: Option<ItemId>,
    since: u64,
    held: bool,
}

/// Turns the choices of [`choose`] into activations.
///
/// The engine remembers the profile it activated last. It acts when another
/// choice has lasted for the settle time, and only then: what the user
/// activates by hand in between is left alone until the conditions change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Engine {
    settle_ms: u64,
    repeat_ms: u64,
    /// The profile activated last whose conditions still hold.
    current: Option<ItemId>,
    pending: Option<Pending>,
    /// When each profile was activated automatically the last time.
    activated: HashMap<ItemId, u64>,
}

impl Default for Engine {
    fn default() -> Self {
        Self::new(SETTLE_MS, REPEAT_MS)
    }
}

impl Engine {
    /// An engine that has not activated anything yet.
    pub fn new(settle_ms: u64, repeat_ms: u64) -> Self {
        Self {
            settle_ms,
            repeat_ms,
            current: None,
            pending: None,
            activated: HashMap::new(),
        }
    }

    /// The profile the engine activated last, while its conditions hold.
    pub fn current(&self) -> Option<ItemId> {
        self.current
    }

    /// Takes the choice at the time `now`. While `busy`, e.g. during an
    /// activation, nothing is decided and the settle time starts anew
    /// afterwards: an activation changes the network itself.
    pub fn step(&mut self, now: u64, choice: Choice, busy: bool) -> Option<Decision> {
        let target = match choice {
            Choice::Profile(id) if !busy => Some(id),
            Choice::None if !busy => None,
            _ => {
                self.pending = None;
                return None;
            }
        };
        if target == self.current {
            self.pending = None;
            return None;
        }
        let pending = match &mut self.pending {
            Some(pending) if pending.target == target => pending,
            pending => pending.insert(Pending {
                target,
                since: now,
                held: false,
            }),
        };
        if now.saturating_sub(pending.since) < self.settle_ms {
            return None;
        }
        let Some(id) = target else {
            self.pending = None;
            return self.current.take().map(Decision::Released);
        };
        let wait_ms = self
            .activated
            .get(&id)
            .map_or(0, |last| (last + self.repeat_ms).saturating_sub(now));
        if wait_ms == 0 {
            return Some(Decision::Activate(id));
        }
        if pending.held {
            return None;
        }
        pending.held = true;
        Some(Decision::Held {
            profile: id,
            wait_ms,
        })
    }

    /// The activation asked for with [`Decision::Activate`] has started.
    pub fn started(&mut self, now: u64, profile: ItemId) {
        self.current = Some(profile);
        self.activated.insert(profile, now);
        self.pending = None;
    }

    /// The activation asked for could not start, e.g. because the service
    /// does not answer. The engine asks again after the settle time.
    pub fn deferred(&mut self, now: u64) {
        if let Some(pending) = &mut self.pending {
            pending.since = now;
        }
    }

    /// The user called the activation asked for off. The profile counts as
    /// handled like an activated one: the engine does not ask for it again
    /// until the choice changes. The repeat time does not start.
    pub fn dismissed(&mut self, profile: ItemId) {
        self.current = Some(profile);
        self.pending = None;
    }

    /// The profile the engine waits to ask for and the time left in
    /// milliseconds: the rest of the settle time or of the repeat time,
    /// whichever is longer. 0 once it asks.
    pub fn due_in(&self, now: u64) -> Option<(ItemId, u64)> {
        let pending = self.pending.as_ref()?;
        let id = pending.target?;
        let settle = (pending.since + self.settle_ms).saturating_sub(now);
        let repeat = self
            .activated
            .get(&id)
            .map_or(0, |last| (last + self.repeat_ms).saturating_sub(now));
        Some((id, settle.max(repeat)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::{AdapterKind, FixedAdapter};
    use crate::profile::{Profile, ProfileGroup};

    fn adapter(
        number: u128,
        name: &str,
        kind: AdapterKind,
        status: AdapterStatus,
    ) -> NetworkAdapter {
        NetworkAdapter {
            id: AdapterId::from_u128(number),
            name: name.to_owned(),
            description: format!("{name} card"),
            kind,
            status,
            mac_address: None,
            permanent_mac_address: None,
        }
    }

    fn adapters() -> Vec<NetworkAdapter> {
        vec![
            adapter(1, "Ethernet", AdapterKind::Lan, AdapterStatus::Connected),
            adapter(
                2,
                "Ethernet 2",
                AdapterKind::Lan,
                AdapterStatus::Disconnected,
            ),
            adapter(3, "Wi-Fi", AdapterKind::Wlan, AdapterStatus::Disabled),
        ]
    }

    fn fixed(adapter: &NetworkAdapter, state: LinkState) -> Condition {
        Condition::Adapter(AdapterCondition {
            adapter: AdapterReference::Fixed(FixedAdapter::from_adapter(adapter)),
            state,
        })
    }

    fn any(kind: ConnectionKind, state: LinkState) -> Condition {
        Condition::Adapter(AdapterCondition {
            adapter: any_adapter(kind),
            state,
        })
    }

    fn automation(match_mode: MatchMode, conditions: Vec<Condition>) -> Automation {
        Automation {
            apply: true,
            match_mode,
            conditions,
        }
    }

    fn profile(name: &str, conditions: Vec<Condition>) -> Profile {
        let mut profile = Profile::new(name);
        profile.automation = Some(automation(MatchMode::All, conditions));
        profile
    }

    fn facts(adapters: &[NetworkAdapter]) -> Facts<'_> {
        Facts {
            adapters: Some(adapters),
            ..Facts::UNKNOWN
        }
    }

    #[test]
    fn automation_is_one_property_of_the_profile() {
        let list = adapters();
        let automation = automation(
            MatchMode::Any,
            vec![
                fixed(&list[0], LinkState::Connected),
                any(ConnectionKind::Wlan, LinkState::Disconnected),
            ],
        );
        let json = serde_json::to_value(&automation).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "apply": true,
                "match": "any",
                "conditions": [
                    {
                        "kind": "adapter",
                        "adapter": {
                            "id": "00000000-0000-0000-0000-000000000001",
                            "name": "Ethernet",
                            "description": "Ethernet card"
                        },
                        "state": "connected"
                    },
                    {
                        "kind": "adapter",
                        "adapter": { "firstConnected": ["wlan"] },
                        "state": "disconnected"
                    }
                ]
            })
        );
        assert_eq!(
            serde_json::from_value::<Automation>(json).unwrap(),
            automation
        );
        // Unknown kinds and properties are refused like those of settings.
        for text in [
            r#"{"apply": true, "match": "all", "conditions": [{"kind": "moon"}]}"#,
            r#"{"apply": true, "match": "all", "extra": 1}"#,
            r#"{"apply": true, "match": "some"}"#,
            r#"{"match": "all"}"#,
        ] {
            assert!(serde_json::from_str::<Automation>(text).is_err(), "{text}");
        }
    }

    #[test]
    fn adapter_conditions_follow_the_adapter_list() {
        let list = adapters();
        let facts = facts(&list);
        let met = |condition: Condition| condition.evaluate(&facts);
        assert_eq!(met(fixed(&list[0], LinkState::Connected)), Verdict::Met);
        assert_eq!(
            met(fixed(&list[0], LinkState::Disconnected)),
            Verdict::NotMet
        );
        assert_eq!(met(fixed(&list[1], LinkState::Connected)), Verdict::NotMet);
        // Disabled counts as not connected, a missing adapter as well.
        assert_eq!(met(fixed(&list[2], LinkState::Disconnected)), Verdict::Met);
        let gone = adapter(9, "USB", AdapterKind::Lan, AdapterStatus::Connected);
        assert_eq!(met(fixed(&gone, LinkState::Disconnected)), Verdict::Met);
        assert_eq!(met(fixed(&gone, LinkState::Connected)), Verdict::NotMet);
        assert_eq!(
            met(any(ConnectionKind::Lan, LinkState::Connected)),
            Verdict::Met
        );
        assert_eq!(
            met(any(ConnectionKind::Wlan, LinkState::Connected)),
            Verdict::NotMet
        );
        assert_eq!(
            met(any(ConnectionKind::Wlan, LinkState::Disconnected)),
            Verdict::Met
        );
    }

    #[test]
    fn hidden_adapters_count_only_when_chosen() {
        let list = adapters();
        let hidden = BTreeSet::from([list[0].id]);
        let facts = Facts {
            adapters: Some(&list),
            hidden: &hidden,
            ..Facts::UNKNOWN
        };
        assert_eq!(
            any(ConnectionKind::Lan, LinkState::Connected).evaluate(&facts),
            Verdict::NotMet
        );
        assert_eq!(
            fixed(&list[0], LinkState::Connected).evaluate(&facts),
            Verdict::Met
        );
    }

    #[test]
    fn nothing_is_known_before_the_adapters_are_read() {
        let list = adapters();
        let facts = Facts::UNKNOWN;
        assert_eq!(
            fixed(&list[0], LinkState::Connected).evaluate(&facts),
            Verdict::Unknown
        );
        // Two adapters with the name of the chosen one: not told apart.
        let twins = vec![
            adapter(7, "Ethernet", AdapterKind::Lan, AdapterStatus::Connected),
            adapter(8, "Ethernet", AdapterKind::Lan, AdapterStatus::Disconnected),
        ];
        let facts = Facts {
            adapters: Some(&twins),
            ..Facts::UNKNOWN
        };
        assert_eq!(
            fixed(&list[0], LinkState::Connected).evaluate(&facts),
            Verdict::Unknown
        );
    }

    #[test]
    fn conditions_are_combined_with_all_or_any() {
        let list = adapters();
        let facts = facts(&list);
        let yes = fixed(&list[0], LinkState::Connected);
        let no = fixed(&list[1], LinkState::Connected);
        let check =
            |mode, conditions: Vec<Condition>| automation(mode, conditions).evaluate(&facts);
        assert_eq!(
            check(MatchMode::All, vec![yes.clone(), yes.clone()]),
            Verdict::Met
        );
        assert_eq!(
            check(MatchMode::All, vec![yes.clone(), no.clone()]),
            Verdict::NotMet
        );
        assert_eq!(
            check(MatchMode::Any, vec![yes.clone(), no.clone()]),
            Verdict::Met
        );
        assert_eq!(
            check(MatchMode::Any, vec![no.clone(), no.clone()]),
            Verdict::NotMet
        );
        // Without conditions or switched off a profile is never chosen.
        assert_eq!(check(MatchMode::All, Vec::new()), Verdict::NotMet);
        assert_eq!(check(MatchMode::Any, Vec::new()), Verdict::NotMet);
        let mut off = automation(MatchMode::All, vec![yes.clone()]);
        off.apply = false;
        assert_eq!(off.evaluate(&facts), Verdict::NotMet);
        assert!(!off.is_active());

        // An unknown condition matters only if no other decides.
        let twins = vec![
            list[0].clone(),
            adapter(7, "Twin", AdapterKind::Lan, AdapterStatus::Connected),
            adapter(8, "Twin", AdapterKind::Lan, AdapterStatus::Disconnected),
        ];
        let unknown = fixed(
            &adapter(9, "Twin", AdapterKind::Lan, AdapterStatus::Connected),
            LinkState::Connected,
        );
        let facts = Facts {
            adapters: Some(&twins),
            ..Facts::UNKNOWN
        };
        let check =
            |mode, conditions: Vec<Condition>| automation(mode, conditions).evaluate(&facts);
        let no = fixed(&list[1], LinkState::Connected);
        assert_eq!(
            check(MatchMode::All, vec![yes.clone(), unknown.clone()]),
            Verdict::Unknown
        );
        assert_eq!(
            check(MatchMode::All, vec![no.clone(), unknown.clone()]),
            Verdict::NotMet
        );
        assert_eq!(
            check(MatchMode::Any, vec![yes, unknown.clone()]),
            Verdict::Met
        );
        assert_eq!(check(MatchMode::Any, vec![no, unknown]), Verdict::Unknown);
    }

    #[test]
    fn conditions_are_described_in_one_line() {
        let list = adapters();
        let mut automation = automation(
            MatchMode::All,
            vec![
                fixed(&list[1], LinkState::Connected),
                any(ConnectionKind::Wlan, LinkState::Disconnected),
            ],
        );
        assert_eq!(
            automation.describe(),
            "Ethernet 2 connected and any WLAN adapter not connected"
        );
        automation.match_mode = MatchMode::Any;
        assert_eq!(
            automation.describe(),
            "Ethernet 2 connected or any WLAN adapter not connected"
        );
        assert_eq!(automation.problem(), None);
        automation.conditions = vec![any(ConnectionKind::Lan, LinkState::Connected); 33];
        assert_eq!(
            automation.problem().as_deref(),
            Some("33 conditions, allowed are up to 32")
        );
    }

    #[test]
    fn the_first_profile_in_the_order_of_the_file_wins() {
        let list = adapters();
        let lan = any(ConnectionKind::Lan, LinkState::Connected);
        let wlan = any(ConnectionKind::Wlan, LinkState::Connected);
        let in_group = profile("In group", vec![lan.clone()]);
        let top = profile("Top", vec![lan.clone()]);
        let never = profile("Never", vec![wlan]);
        let mut group = ProfileGroup::new("Group");
        group.profiles = vec![never.clone(), in_group.clone()];
        let mut document = ProfileDocument {
            groups: vec![group],
            profiles: vec![Profile::new("Manual"), top.clone()],
        };
        // Groups come before the profiles of their level.
        assert_eq!(
            choose(&document, &facts(&list)),
            Choice::Profile(in_group.id)
        );
        document.groups.clear();
        assert_eq!(choose(&document, &facts(&list)), Choice::Profile(top.id));
        document.profiles = vec![never];
        assert_eq!(choose(&document, &facts(&list)), Choice::None);
        // What cannot be told yet keeps profiles further down from winning.
        document.profiles.push(top);
        let unread = Facts::UNKNOWN;
        assert_eq!(choose(&document, &unread), Choice::Unknown);
    }

    fn ids() -> (ItemId, ItemId) {
        (ItemId::random(), ItemId::random())
    }

    #[test]
    fn a_choice_has_to_last_before_it_is_activated() {
        let (a, _) = ids();
        let mut engine = Engine::new(5_000, 60_000);
        assert_eq!(engine.step(0, Choice::Profile(a), false), None);
        assert_eq!(engine.step(4_999, Choice::Profile(a), false), None);
        assert_eq!(
            engine.step(5_000, Choice::Profile(a), false),
            Some(Decision::Activate(a))
        );
        engine.started(5_000, a);
        assert_eq!(engine.current(), Some(a));
        // Nothing more while the choice stays.
        assert_eq!(engine.step(100_000, Choice::Profile(a), false), None);
    }

    #[test]
    fn flickering_conditions_activate_nothing() {
        let (a, b) = ids();
        let mut engine = Engine::new(5_000, 60_000);
        for round in 0..20 {
            let now = round * 3_000;
            let choice = if round % 2 == 0 { a } else { b };
            assert_eq!(engine.step(now, Choice::Profile(choice), false), None);
        }
        // An unknown choice starts the time anew as well.
        assert_eq!(engine.step(100_000, Choice::Profile(a), false), None);
        assert_eq!(engine.step(103_000, Choice::Unknown, false), None);
        assert_eq!(engine.step(106_000, Choice::Profile(a), false), None);
        assert_eq!(
            engine.step(111_000, Choice::Profile(a), false),
            Some(Decision::Activate(a))
        );
    }

    #[test]
    fn only_one_profile_is_activated_and_a_change_switches() {
        let (a, b) = ids();
        let mut engine = Engine::new(5_000, 60_000);
        engine.step(0, Choice::Profile(a), false);
        engine.step(5_000, Choice::Profile(a), false);
        engine.started(5_000, a);
        assert_eq!(engine.step(10_000, Choice::Profile(b), false), None);
        assert_eq!(
            engine.step(15_000, Choice::Profile(b), false),
            Some(Decision::Activate(b))
        );
        engine.started(15_000, b);
        assert_eq!(engine.current(), Some(b));
    }

    #[test]
    fn a_profile_whose_conditions_end_is_released_without_activation() {
        let (a, _) = ids();
        let mut engine = Engine::new(5_000, 60_000);
        engine.step(0, Choice::Profile(a), false);
        engine.step(5_000, Choice::Profile(a), false);
        engine.started(5_000, a);
        assert_eq!(engine.step(70_000, Choice::None, false), None);
        assert_eq!(
            engine.step(75_000, Choice::None, false),
            Some(Decision::Released(a))
        );
        assert_eq!(engine.current(), None);
        assert_eq!(engine.step(80_000, Choice::None, false), None);
        // Met again: activated again.
        assert_eq!(engine.step(90_000, Choice::Profile(a), false), None);
        assert_eq!(
            engine.step(95_000, Choice::Profile(a), false),
            Some(Decision::Activate(a))
        );
    }

    #[test]
    fn a_profile_is_not_activated_again_within_the_repeat_time() {
        let (a, _) = ids();
        let mut engine = Engine::new(5_000, 60_000);
        engine.step(0, Choice::Profile(a), false);
        engine.step(5_000, Choice::Profile(a), false);
        engine.started(5_000, a);
        engine.step(10_000, Choice::None, false);
        assert_eq!(
            engine.step(15_000, Choice::None, false),
            Some(Decision::Released(a))
        );
        engine.step(20_000, Choice::Profile(a), false);
        assert_eq!(
            engine.step(25_000, Choice::Profile(a), false),
            Some(Decision::Held {
                profile: a,
                wait_ms: 40_000
            })
        );
        // Reported once, activated when the time has passed.
        assert_eq!(engine.step(40_000, Choice::Profile(a), false), None);
        assert_eq!(engine.step(64_999, Choice::Profile(a), false), None);
        assert_eq!(
            engine.step(65_000, Choice::Profile(a), false),
            Some(Decision::Activate(a))
        );
    }

    #[test]
    fn nothing_is_decided_while_busy_and_the_time_starts_anew() {
        let (a, _) = ids();
        let mut engine = Engine::new(5_000, 60_000);
        engine.step(0, Choice::Profile(a), false);
        assert_eq!(engine.step(6_000, Choice::Profile(a), true), None);
        assert_eq!(engine.step(7_000, Choice::Profile(a), false), None);
        assert_eq!(engine.step(11_999, Choice::Profile(a), false), None);
        assert_eq!(
            engine.step(12_000, Choice::Profile(a), false),
            Some(Decision::Activate(a))
        );
    }

    #[test]
    fn an_activation_that_cannot_start_is_asked_for_again() {
        let (a, _) = ids();
        let mut engine = Engine::new(5_000, 60_000);
        engine.step(0, Choice::Profile(a), false);
        assert_eq!(
            engine.step(5_000, Choice::Profile(a), false),
            Some(Decision::Activate(a))
        );
        engine.deferred(5_000);
        assert_eq!(engine.current(), None);
        assert_eq!(engine.step(9_000, Choice::Profile(a), false), None);
        assert_eq!(
            engine.step(10_000, Choice::Profile(a), false),
            Some(Decision::Activate(a))
        );
    }

    #[test]
    fn a_dismissed_profile_is_not_asked_for_until_the_choice_changes() {
        let (a, b) = ids();
        let mut engine = Engine::new(5_000, 60_000);
        engine.step(0, Choice::Profile(a), false);
        assert_eq!(
            engine.step(5_000, Choice::Profile(a), false),
            Some(Decision::Activate(a))
        );
        engine.dismissed(a);
        assert_eq!(engine.current(), Some(a));
        assert_eq!(engine.step(100_000, Choice::Profile(a), false), None);
        // The repeat time did not start: back at once after another choice.
        engine.step(101_000, Choice::Profile(b), false);
        engine.step(102_000, Choice::Profile(a), false);
        engine.step(103_000, Choice::Profile(b), false);
        assert_eq!(
            engine.step(108_000, Choice::Profile(b), false),
            Some(Decision::Activate(b))
        );
        engine.dismissed(b);
        engine.step(110_000, Choice::Profile(a), false);
        assert_eq!(
            engine.step(115_000, Choice::Profile(a), false),
            Some(Decision::Activate(a))
        );
    }

    #[test]
    fn the_engine_tells_how_long_it_waits() {
        let (a, _) = ids();
        let mut engine = Engine::new(5_000, 60_000);
        assert_eq!(engine.due_in(0), None);
        engine.step(0, Choice::Profile(a), false);
        assert_eq!(engine.due_in(0), Some((a, 5_000)));
        assert_eq!(engine.due_in(3_000), Some((a, 2_000)));
        engine.step(5_000, Choice::Profile(a), false);
        assert_eq!(engine.due_in(5_000), Some((a, 0)));
        engine.started(5_000, a);
        assert_eq!(engine.due_in(6_000), None);
        // Released and chosen again: the repeat time is the longer one.
        engine.step(10_000, Choice::None, false);
        assert_eq!(engine.due_in(10_000), None);
        engine.step(15_000, Choice::None, false);
        engine.step(20_000, Choice::Profile(a), false);
        assert_eq!(engine.due_in(21_000), Some((a, 44_000)));
    }

    #[test]
    fn every_profile_with_conditions_has_a_standing() {
        let list = adapters();
        let lan = any(ConnectionKind::Lan, LinkState::Connected);
        let wlan = any(ConnectionKind::Wlan, LinkState::Connected);
        let never = profile("Never", vec![wlan]);
        let first = profile("First", vec![lan.clone()]);
        let second = profile("Second", vec![lan.clone()]);
        let mut off = profile("Off", vec![lan.clone()]);
        off.automation.as_mut().unwrap().apply = false;
        let empty = profile("Empty", Vec::new());
        // Nobody has pinged yet: the condition cannot be told.
        let unread = profile(
            "Unread",
            vec![Condition::Ping(PingCondition {
                host: "10.0.0.1".to_owned(),
                state: crate::condition::Reachability::Reachable,
            })],
        );
        let answers = Observed {
            pings: [("10.0.0.1".to_owned(), true)].into(),
            ..Observed::default()
        };
        let answered = Facts {
            observed: &answers,
            ..facts(&list)
        };
        let document = ProfileDocument {
            groups: Vec::new(),
            profiles: vec![
                Profile::new("Manual"),
                never.clone(),
                off.clone(),
                first.clone(),
                empty.clone(),
                second.clone(),
                unread.clone(),
            ],
        };
        assert_eq!(
            standings(&document, &answered),
            [
                (never.id, Standing::NotMet),
                (off.id, Standing::Off),
                (first.id, Standing::Chosen),
                (empty.id, Standing::Off),
                (second.id, Standing::Outranked(first.id)),
                (unread.id, Standing::Outranked(first.id)),
            ]
        );
        // What cannot be told further up keeps the met ones waiting.
        let mut document = document;
        document.profiles.swap(1, 6);
        assert_eq!(
            standings(&document, &facts(&list)),
            [
                (unread.id, Standing::Unknown),
                (off.id, Standing::Off),
                (first.id, Standing::Waiting(unread.id)),
                (empty.id, Standing::Off),
                (second.id, Standing::Waiting(unread.id)),
                (never.id, Standing::NotMet),
            ]
        );
        assert_eq!(choose(&document, &facts(&list)), Choice::Unknown);
        // Chosen is what `choose` picks.
        for facts in [facts(&list), answered, Facts::UNKNOWN] {
            let chosen = standings(&document, &facts)
                .into_iter()
                .find(|(_, standing)| *standing == Standing::Chosen)
                .map(|(id, _)| id);
            match choose(&document, &facts) {
                Choice::Profile(id) => assert_eq!(chosen, Some(id)),
                _ => assert_eq!(chosen, None),
            }
        }
    }
}
