// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! WLAN profiles of Windows: what a profile says, the XML of a new profile
//! and changes to the XML of an existing one.
//!
//! Windows keeps a profile as XML of the schema `WLANProfile`. This module
//! reads the parts netmorph shows, writes the XML of a profile without
//! 802.1X and changes single elements of an existing XML in place, so that
//! everything it does not know stays as it is. Details in
//! `docs/wifi.md#windows-wi-fi-profiles`.

use std::fmt;
use std::ops::Range;

use netmorph_i18n::tr;
use roxmltree::{Document, Node};

use crate::adapter::{AdapterId, MacAddress};
use crate::wifi::{AccessPoint, Cipher, Protocol, ScanError, Security};

/// Namespace of the profile as Windows writes it.
const NAMESPACE: &str = "http://www.microsoft.com/networking/WLAN/profile/v1";

/// Namespace of the element `transitionMode`.
const NAMESPACE_V4: &str = "http://www.microsoft.com/networking/WLAN/profile/v4";

/// Longest name of a profile in characters.
pub const MAX_NAME_LEN: usize = 255;

/// Longest SSID in bytes.
pub const MAX_SSID_LEN: usize = 32;

/// Why something with a WLAN profile did not work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileError {
    /// The service WLAN AutoConfig (`WlanSvc`) does not run.
    ServiceNotRunning,
    /// The computer has no Wi-Fi adapter, or not the one asked for.
    NoAdapter,
    /// Windows does not let the user do this with the profile.
    AccessDenied,
    /// There is no profile with this name.
    NotFound,
    /// A profile with this name exists and was not to be replaced.
    AlreadyExists,
    /// The XML is no valid profile; the reason as text.
    Invalid(String),
    /// The adapter cannot do what the profile asks for.
    NotSupported,
    /// The connection was not established; the reason of Windows as text.
    Connect(String),
    /// Windows did not report the end of the connection attempt in time.
    TimedOut,
    /// Any other error, as text.
    Other(String),
}

impl fmt::Display for ProfileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ServiceNotRunning => {
                f.write_str(tr!("wifi-profile.the-windows-service-wlan-autoconfig"))
            }
            Self::NoAdapter => f.write_str(tr!("wifi-profile.this-computer-has-no-such")),
            Self::AccessDenied => {
                f.write_str(tr!("wifi-profile.windows-denies-the-access-profiles"))
            }
            Self::NotFound => f.write_str(tr!("wifi-profile.there-is-no-wi-fi")),
            Self::AlreadyExists => f.write_str(tr!("wifi-profile.a-wi-fi-profile-with")),
            Self::Invalid(reason) => f.write_str(&tr!("wifi-profile.the-wi-fi-profile-is", reason)),
            Self::NotSupported => f.write_str(tr!("wifi-profile.the-wi-fi-adapter-does")),
            Self::Connect(reason) => {
                f.write_str(&tr!("wifi-profile.the-connection-failed", reason))
            }
            Self::TimedOut => f.write_str(tr!("wifi-profile.windows-did-not-report-the")),
            Self::Other(text) => f.write_str(text),
        }
    }
}

impl std::error::Error for ProfileError {}

impl From<ScanError> for ProfileError {
    fn from(error: ScanError) -> Self {
        match error {
            ScanError::ServiceNotRunning => Self::ServiceNotRunning,
            ScanError::NoAdapter => Self::NoAdapter,
            ScanError::LocationDenied => Self::AccessDenied,
            ScanError::Other(text) => Self::Other(text),
        }
    }
}

fn invalid(reason: impl Into<String>) -> ProfileError {
    ProfileError::Invalid(reason.into())
}

/// Who a profile belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProfileScope {
    /// Every user of the computer.
    AllUsers,
    /// Only the current user.
    User,
    /// Set by a group policy; it can be neither changed nor moved.
    GroupPolicy,
}

impl ProfileScope {
    /// Name as shown.
    pub fn label(self) -> &'static str {
        match self {
            Self::AllUsers => tr!("wifi-profile.all-users"),
            Self::User => tr!("wifi-profile.current-user"),
            Self::GroupPolicy => tr!("wifi-profile.group-policy"),
        }
    }

    /// Whether the profile can be changed, moved and deleted at all.
    pub const fn is_editable(self) -> bool {
        !matches!(self, Self::GroupPolicy)
    }
}

/// A Wi-Fi adapter with what it is connected to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiInterface {
    /// The adapter.
    pub id: AdapterId,
    /// Description of the adapter, the name of its device.
    pub description: String,
    /// Name of the profile it is connected with.
    pub connected_profile: Option<String>,
    /// The access point it is connected with, if Windows names it.
    pub connected_bssid: Option<MacAddress>,
}

/// A WLAN profile of an adapter. The position in the list of the adapter is
/// its preference: Windows tries the first profile first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WlanProfile {
    /// The adapter the profile belongs to.
    pub interface: AdapterId,
    /// Name of the profile, unique per adapter, case matters.
    pub name: String,
    /// Who it belongs to.
    pub scope: ProfileScope,
    /// What its XML says, `None` if it cannot be read.
    pub details: Option<ProfileDetails>,
}

impl WlanProfile {
    /// Whether the profile is for the network with this SSID.
    pub fn has_ssid(&self, ssid: &[u8]) -> bool {
        self.details
            .as_ref()
            .is_some_and(|details| details.ssids.iter().any(|known| known == ssid))
    }
}

/// The profile Windows would use for an access point: the first of its
/// adapter with the SSID. A hidden access point has none.
pub fn profile_for<'a>(
    profiles: &'a [WlanProfile],
    access_point: &AccessPoint,
) -> Option<&'a WlanProfile> {
    if access_point.ssid.is_empty() {
        return None;
    }
    profiles.iter().find(|profile| {
        profile.interface == access_point.interface
            && profile.has_ssid(access_point.ssid.as_bytes())
    })
}

/// The security of a profile netmorph can write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProfileSecurity {
    /// No encryption.
    Open,
    /// Encryption without password (OWE).
    EnhancedOpen,
    /// WEP with a key.
    Wep,
    /// WPA with a shared key.
    WpaPersonal,
    /// WPA2 with a shared key.
    Wpa2Personal,
    /// WPA3 with a password, WPA2 where the access point offers only that.
    Wpa3Transition,
    /// WPA3 with a password (SAE) only.
    Wpa3Personal,
    /// Anything else, such as 802.1X. Such a profile keeps its security.
    Other,
}

impl ProfileSecurity {
    /// The kinds to choose from, weakest first.
    pub const ALL: [Self; 7] = [
        Self::Open,
        Self::EnhancedOpen,
        Self::Wep,
        Self::WpaPersonal,
        Self::Wpa2Personal,
        Self::Wpa3Transition,
        Self::Wpa3Personal,
    ];

    /// Name as shown.
    pub fn label(self) -> &'static str {
        match self {
            Self::Open => tr!("common.open"),
            Self::EnhancedOpen => "Enhanced Open (OWE)",
            Self::Wep => "WEP",
            Self::WpaPersonal => "WPA-Personal",
            Self::Wpa2Personal => "WPA2-Personal",
            Self::Wpa3Transition => "WPA2/WPA3-Personal",
            Self::Wpa3Personal => "WPA3-Personal",
            Self::Other => tr!("common.other"),
        }
    }

    /// Whether the network asks for a key or password.
    pub const fn needs_key(self) -> bool {
        matches!(
            self,
            Self::Wep
                | Self::WpaPersonal
                | Self::Wpa2Personal
                | Self::Wpa3Transition
                | Self::Wpa3Personal
        )
    }

    /// The kind for an access point: the strongest way in that works with a
    /// password or without one. `None` if it only offers 802.1X or a way
    /// this program does not know.
    pub fn of_access_point(security: &Security) -> Option<Self> {
        let offers = |protocol| security.protocols.contains(&protocol);
        if offers(Protocol::Wpa3Personal) {
            Some(if offers(Protocol::Wpa2Personal) {
                Self::Wpa3Transition
            } else {
                Self::Wpa3Personal
            })
        } else if offers(Protocol::Wpa2Personal) {
            Some(Self::Wpa2Personal)
        } else if offers(Protocol::WpaPersonal) {
            Some(Self::WpaPersonal)
        } else if offers(Protocol::Owe) {
            Some(Self::EnhancedOpen)
        } else if offers(Protocol::Wep) {
            Some(Self::Wep)
        } else if offers(Protocol::Open) {
            Some(Self::Open)
        } else {
            None
        }
    }

    /// Values of the elements `authentication` and `encryption`.
    const fn elements(self, tkip: bool) -> Option<(&'static str, &'static str)> {
        let cipher = if tkip { "TKIP" } else { "AES" };
        match self {
            Self::Open => Some(("open", "none")),
            Self::EnhancedOpen => Some(("OWE", "AES")),
            Self::Wep => Some(("open", "WEP")),
            Self::WpaPersonal => Some(("WPAPSK", cipher)),
            Self::Wpa2Personal => Some(("WPA2PSK", cipher)),
            Self::Wpa3Transition | Self::Wpa3Personal => Some(("WPA3SAE", "AES")),
            Self::Other => None,
        }
    }

    /// Whether TKIP can be the cipher.
    const fn allows_tkip(self) -> bool {
        matches!(self, Self::WpaPersonal | Self::Wpa2Personal)
    }
}

impl fmt::Display for ProfileSecurity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// What the XML of a profile says, as far as netmorph shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileDetails {
    /// Name of the profile.
    pub name: String,
    /// The SSIDs of the network, as bytes.
    pub ssids: Vec<Vec<u8>>,
    /// Whether it is a network with access points (`ESS`), not ad hoc.
    pub infrastructure: bool,
    /// Whether Windows connects by itself when the network is in range.
    pub auto_connect: bool,
    /// Whether Windows connects even if the network hides its name.
    pub hidden: bool,
    /// Value of the element `authentication`, empty without one.
    pub authentication: String,
    /// Value of the element `encryption`, empty without one.
    pub encryption: String,
    /// Whether the network uses 802.1X.
    pub one_x: bool,
    /// Whether the profile also allows the previous generation of security.
    pub transition: bool,
    /// Whether the profile holds a key or password.
    pub has_key: bool,
}

impl ProfileDetails {
    /// Reads the XML of a profile.
    pub fn parse(xml: &str) -> Result<Self, ProfileError> {
        let document = parse_document(xml)?;
        let root = profile_root(&document)?;
        let text_of = |parent: Node<'_, '_>, name: &str| {
            child(parent, name)
                .and_then(|node| node.text())
                .map(str::trim)
                .unwrap_or_default()
                .to_owned()
        };
        let name = child(root, "name")
            .and_then(|node| node.text())
            .unwrap_or_default()
            .to_owned();
        if name.is_empty() {
            return Err(invalid(tr!("wifi-profile.it-has-no-name")));
        }
        let mut ssids = Vec::new();
        let mut hidden = false;
        for config in children(root, "SSIDConfig") {
            for ssid in children(config, "SSID") {
                // The bytes count; the name is only there for the reader.
                let bytes = match child(ssid, "hex").and_then(|node| node.text()) {
                    Some(hex) => decode_hex(hex.trim())
                        .ok_or_else(|| invalid(tr!("wifi-profile.an-ssid-is-not-written")))?,
                    None => child(ssid, "name")
                        .and_then(|node| node.text())
                        .unwrap_or_default()
                        .as_bytes()
                        .to_vec(),
                };
                if !bytes.is_empty() {
                    ssids.push(bytes);
                }
            }
            hidden |= text_of(config, "nonBroadcast") == "true";
        }
        let encryption = child(root, "MSM")
            .and_then(|msm| child(msm, "security"))
            .and_then(|security| child(security, "authEncryption"));
        let has_key = child(root, "MSM")
            .and_then(|msm| child(msm, "security"))
            .and_then(|security| child(security, "sharedKey"))
            .is_some();
        Ok(Self {
            name,
            ssids,
            infrastructure: text_of(root, "connectionType") != "IBSS",
            auto_connect: text_of(root, "connectionMode") != "manual",
            hidden,
            authentication: encryption
                .map(|node| text_of(node, "authentication"))
                .unwrap_or_default(),
            encryption: encryption
                .map(|node| text_of(node, "encryption"))
                .unwrap_or_default(),
            one_x: encryption.is_some_and(|node| text_of(node, "useOneX") == "true"),
            transition: encryption.is_some_and(|node| text_of(node, "transitionMode") == "true"),
            has_key,
        })
    }

    /// The SSID as shown: the first one, with the number of further ones.
    pub fn ssid_text(&self) -> String {
        match self.ssids.as_slice() {
            [] => String::new(),
            [only] => String::from_utf8_lossy(only).into_owned(),
            [first, rest @ ..] => {
                format!("{} (+{})", String::from_utf8_lossy(first), rest.len())
            }
        }
    }

    /// The security as netmorph can write it, [`ProfileSecurity::Other`]
    /// for everything else.
    pub fn security(&self) -> ProfileSecurity {
        if self.one_x {
            return ProfileSecurity::Other;
        }
        match (self.authentication.as_str(), self.encryption.as_str()) {
            ("open", "none") => ProfileSecurity::Open,
            ("open" | "shared", "WEP") => ProfileSecurity::Wep,
            ("OWE", _) => ProfileSecurity::EnhancedOpen,
            ("WPAPSK", _) => ProfileSecurity::WpaPersonal,
            ("WPA2PSK", _) => ProfileSecurity::Wpa2Personal,
            ("WPA3SAE", _) if self.transition => ProfileSecurity::Wpa3Transition,
            ("WPA3SAE", _) => ProfileSecurity::Wpa3Personal,
            _ => ProfileSecurity::Other,
        }
    }

    /// The security as shown.
    pub fn security_label(&self) -> String {
        match self.security() {
            ProfileSecurity::Other => match self.authentication.as_str() {
                "" => tr!("common.unknown").to_owned(),
                "WPA" => "WPA-Enterprise".to_owned(),
                "WPA2" => "WPA2-Enterprise".to_owned(),
                "WPA3ENT" => "WPA3-Enterprise".to_owned(),
                "WPA3" | "WPA3ENT192" => "WPA3-Enterprise 192-bit".to_owned(),
                "open" | "shared" => "802.1X".to_owned(),
                other => other.to_owned(),
            },
            security => security.label().to_owned(),
        }
    }
}

/// A field of the form for a profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProfileField {
    /// Name of the profile.
    Name,
    /// Name of the network.
    Ssid,
    /// Key or password.
    Key,
}

/// What the user sets for a profile.
#[derive(Clone, PartialEq, Eq)]
pub struct ProfileSettings {
    /// Name of the profile.
    pub name: String,
    /// Name of the network.
    pub ssid: String,
    /// The security.
    pub security: ProfileSecurity,
    /// TKIP instead of AES, for old WPA and WPA2 networks.
    pub tkip: bool,
    /// The key or password to set. Empty keeps the key of an existing
    /// profile.
    pub key: String,
    /// Whether Windows connects by itself when the network is in range.
    pub auto_connect: bool,
    /// Whether Windows connects even if the network hides its name.
    pub hidden: bool,
}

impl fmt::Debug for ProfileSettings {
    /// Without the key, so that it never reaches a log.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProfileSettings")
            .field("name", &self.name)
            .field("ssid", &self.ssid)
            .field("security", &self.security)
            .field("tkip", &self.tkip)
            .field("key", &if self.key.is_empty() { "" } else { "***" })
            .field("auto_connect", &self.auto_connect)
            .field("hidden", &self.hidden)
            .finish()
    }
}

impl ProfileSettings {
    /// An empty profile for a network with a password.
    pub fn new() -> Self {
        Self {
            name: String::new(),
            ssid: String::new(),
            security: ProfileSecurity::Wpa2Personal,
            tkip: false,
            key: String::new(),
            auto_connect: true,
            hidden: false,
        }
    }

    /// A profile for an access point, named like its network, with the
    /// security it announces. `None` for a hidden access point and one that
    /// only offers 802.1X.
    pub fn for_access_point(access_point: &AccessPoint) -> Option<Self> {
        if access_point.ssid.is_empty() {
            return None;
        }
        let security = ProfileSecurity::of_access_point(&access_point.security)?;
        let ciphers = &access_point.security.ciphers;
        Some(Self {
            name: access_point.ssid.clone(),
            ssid: access_point.ssid.clone(),
            security,
            tkip: security.allows_tkip()
                && ciphers.contains(&Cipher::Tkip)
                && !ciphers.contains(&Cipher::Ccmp),
            ..Self::new()
        })
    }

    /// The settings of an existing profile, without its key.
    pub fn of_details(details: &ProfileDetails) -> Self {
        Self {
            name: details.name.clone(),
            ssid: details
                .ssids
                .first()
                .map(|ssid| String::from_utf8_lossy(ssid).into_owned())
                .unwrap_or_default(),
            security: details.security(),
            tkip: details.encryption == "TKIP",
            key: String::new(),
            auto_connect: details.auto_connect,
            hidden: details.hidden,
        }
    }

    /// What is wrong with a field, `None` if it is fine. `has_key` says
    /// that the profile already holds a key, which an empty field keeps.
    pub fn problem(&self, field: ProfileField, has_key: bool) -> Option<String> {
        match field {
            ProfileField::Name => {
                let length = self.name.chars().count();
                if length == 0 {
                    Some(tr!("wifi-profile.the-profile-needs-a-name").to_owned())
                } else if length > MAX_NAME_LEN {
                    Some(tr!(
                        "wifi-profile.the-name-has-more-than",
                        max_name_len = MAX_NAME_LEN
                    ))
                } else {
                    None
                }
            }
            ProfileField::Ssid => {
                if self.ssid.is_empty() {
                    Some(tr!("wifi-profile.the-network-needs-a-name").to_owned())
                } else if self.ssid.len() > MAX_SSID_LEN {
                    Some(tr!(
                        "wifi-profile.the-ssid-is-longer-than",
                        max_ssid_len = MAX_SSID_LEN
                    ))
                } else {
                    None
                }
            }
            ProfileField::Key => self.key_problem(has_key),
        }
    }

    fn key_problem(&self, has_key: bool) -> Option<String> {
        if !self.security.needs_key() {
            return None;
        }
        if self.key.is_empty() {
            return (!has_key).then(|| {
                if self.security == ProfileSecurity::Wep {
                    tr!("wifi-profile.the-network-needs-a-key").to_owned()
                } else {
                    tr!("wifi-profile.the-network-needs-a-password").to_owned()
                }
            });
        }
        let length = self.key.chars().count();
        let hex = self.key.chars().all(|c| c.is_ascii_hexdigit());
        let printable = self.key.chars().all(|c| matches!(c, ' '..='~'));
        match self.security {
            ProfileSecurity::Wep => {
                let fits =
                    (printable && matches!(length, 5 | 13)) || (hex && matches!(length, 10 | 26));
                (!fits).then(|| tr!("wifi-profile.a-wep-key-has-5").to_owned())
            }
            ProfileSecurity::Wpa3Personal | ProfileSecurity::Wpa3Transition => (!(printable
                && (8..=63).contains(&length)))
            .then(|| tr!("wifi-profile.the-password-has-8-to").to_owned()),
            _ => {
                let fits = (printable && (8..=63).contains(&length)) || (hex && length == 64);
                (!fits).then(|| tr!("wifi-profile.the-password-has-8-to-63").to_owned())
            }
        }
    }

    /// The first problem of all fields.
    pub fn first_problem(&self, has_key: bool) -> Option<String> {
        [ProfileField::Name, ProfileField::Ssid, ProfileField::Key]
            .into_iter()
            .find_map(|field| self.problem(field, has_key))
    }

    /// The element `sharedKey` with the key in plain text; Windows encrypts
    /// it when it stores the profile.
    fn shared_key(&self, indent: &str) -> String {
        let passphrase = self.security != ProfileSecurity::Wep
            && !(self.key.len() == 64 && self.key.chars().all(|c| c.is_ascii_hexdigit()));
        format!(
            "<sharedKey>\n{indent}\t<keyType>{}</keyType>\n{indent}\t<protected>false</protected>\n\
             {indent}\t<keyMaterial>{}</keyMaterial>\n{indent}</sharedKey>",
            if passphrase {
                "passPhrase"
            } else {
                "networkKey"
            },
            escape(&self.key),
        )
    }

    /// The XML of a new profile. The settings must have no problem and a
    /// security other than [`ProfileSecurity::Other`].
    pub fn to_xml(&self) -> Result<String, ProfileError> {
        if let Some(problem) = self.first_problem(false) {
            return Err(invalid(problem));
        }
        let (authentication, encryption) = self
            .security
            .elements(self.tkip && self.security.allows_tkip())
            .ok_or_else(|| invalid(tr!("wifi-profile.netmorph-cannot-write-a-profile")))?;
        let mut xml = format!(
            "<?xml version=\"1.0\"?>\n<WLANProfile xmlns=\"{NAMESPACE}\">\n\
             \t<name>{}</name>\n\t<SSIDConfig>\n\t\t<SSID>\n\t\t\t<hex>{}</hex>\n\
             \t\t\t<name>{}</name>\n\t\t</SSID>\n",
            escape(&self.name),
            encode_hex(self.ssid.as_bytes()),
            escape(&self.ssid),
        );
        if self.hidden {
            xml.push_str("\t\t<nonBroadcast>true</nonBroadcast>\n");
        }
        xml.push_str(&format!(
            "\t</SSIDConfig>\n\t<connectionType>ESS</connectionType>\n\
             \t<connectionMode>{}</connectionMode>\n\t<MSM>\n\t\t<security>\n\
             \t\t\t<authEncryption>\n\t\t\t\t<authentication>{authentication}</authentication>\n\
             \t\t\t\t<encryption>{encryption}</encryption>\n\t\t\t\t<useOneX>false</useOneX>\n",
            if self.auto_connect { "auto" } else { "manual" },
        ));
        if self.security == ProfileSecurity::Wpa3Transition {
            xml.push_str(&format!("\t\t\t\t{}\n", transition_mode()));
        }
        xml.push_str("\t\t\t</authEncryption>\n");
        if self.security.needs_key() {
            xml.push_str(&format!("\t\t\t{}\n", self.shared_key("\t\t\t")));
        }
        xml.push_str("\t\t</security>\n\t</MSM>\n</WLANProfile>\n");
        Ok(xml)
    }

    /// The XML of an existing profile with these settings: connection mode,
    /// hidden network, security and key. Name and SSID stay, and so does
    /// everything else, byte for byte. A profile with a security netmorph
    /// cannot write keeps its security and key.
    pub fn apply_to(&self, xml: &str) -> Result<String, ProfileError> {
        let details = ProfileDetails::parse(xml)?;
        if let Some(problem) = self.problem(ProfileField::Key, details.has_key) {
            return Err(invalid(problem));
        }
        let document = parse_document(xml)?;
        let root = profile_root(&document)?;
        let mut edits = Edits::new(xml);

        if self.auto_connect != details.auto_connect {
            let mode = if self.auto_connect { "auto" } else { "manual" };
            match child(root, "connectionMode") {
                Some(node) => edits.set_text(node, mode),
                None => {
                    let before = child(root, "connectionType")
                        .ok_or_else(|| invalid(tr!("wifi-profile.it-has-no-connection-type")))?;
                    edits.insert_after(before, &format!("<connectionMode>{mode}</connectionMode>"));
                }
            }
        }

        if self.hidden != details.hidden {
            let value = if self.hidden { "true" } else { "false" };
            for config in children(root, "SSIDConfig") {
                match child(config, "nonBroadcast") {
                    Some(node) => edits.set_text(node, value),
                    None => {
                        let before = children(config, "SSID")
                            .last()
                            .ok_or_else(|| invalid(tr!("wifi-profile.it-has-no-ssid")))?;
                        edits
                            .insert_after(before, &format!("<nonBroadcast>{value}</nonBroadcast>"));
                    }
                }
            }
        }

        let current = details.security();
        let tkip = self.tkip && self.security.allows_tkip();
        if current != ProfileSecurity::Other && self.security != ProfileSecurity::Other {
            let security = child(root, "MSM")
                .and_then(|msm| child(msm, "security"))
                .ok_or_else(|| invalid(tr!("wifi-profile.it-has-no-security-settings")))?;
            let encryption = child(security, "authEncryption")
                .ok_or_else(|| invalid(tr!("wifi-profile.it-has-no-security-settings")))?;
            if self.security != current || tkip != (details.encryption == "TKIP") {
                let (authentication, cipher) = self.security.elements(tkip).ok_or_else(|| {
                    invalid(tr!("wifi-profile.netmorph-cannot-write-this-security"))
                })?;
                for (name, value) in [("authentication", authentication), ("encryption", cipher)] {
                    let node = child(encryption, name)
                        .ok_or_else(|| invalid(tr!("wifi-profile.it-has-no-security-settings")))?;
                    edits.set_text(node, value);
                }
                let wanted = self.security == ProfileSecurity::Wpa3Transition;
                match child(encryption, "transitionMode") {
                    Some(node) if !wanted => edits.remove(node),
                    None if wanted => {
                        let before = ["FIPSMode", "useOneX", "encryption"]
                            .into_iter()
                            .find_map(|name| child(encryption, name))
                            .ok_or_else(|| {
                                invalid(tr!("wifi-profile.it-has-no-security-settings"))
                            })?;
                        edits.insert_after(before, &transition_mode());
                    }
                    _ => {}
                }
            }
            let key = child(security, "sharedKey");
            if !self.security.needs_key() {
                if let Some(node) = key {
                    edits.remove(node);
                }
            } else if !self.key.is_empty() {
                match key {
                    Some(node) => {
                        let indent = edits.indent_of(node);
                        edits.replace(node, &self.shared_key(&indent));
                    }
                    None => {
                        let indent = edits.indent_of(encryption);
                        edits.insert_after(encryption, &self.shared_key(&indent));
                    }
                }
            }
        }

        let changed = edits.apply();
        // What Windows gets must still be a profile.
        ProfileDetails::parse(&changed)?;
        Ok(changed)
    }
}

impl Default for ProfileSettings {
    fn default() -> Self {
        Self::new()
    }
}

fn transition_mode() -> String {
    format!("<transitionMode xmlns=\"{NAMESPACE_V4}\">true</transitionMode>")
}

fn parse_document(xml: &str) -> Result<Document<'_>, ProfileError> {
    Document::parse(xml).map_err(|error| invalid(tr!("wifi-profile.the-xml-cannot-be-read", error)))
}

fn profile_root<'a, 'input>(
    document: &'a Document<'input>,
) -> Result<Node<'a, 'input>, ProfileError> {
    let root = document.root_element();
    if root.tag_name().name() == "WLANProfile" {
        Ok(root)
    } else {
        Err(invalid(tr!("wifi-profile.the-file-is-no-wlan")))
    }
}

/// The child elements with a name, whatever their namespace: Microsoft
/// writes the namespace with `http` and with `https`.
fn children<'a, 'input: 'a>(
    parent: Node<'a, 'input>,
    name: &'a str,
) -> impl Iterator<Item = Node<'a, 'input>> + 'a {
    parent
        .children()
        .filter(move |node| node.is_element() && node.tag_name().name() == name)
}

fn child<'a, 'input: 'a>(parent: Node<'a, 'input>, name: &'a str) -> Option<Node<'a, 'input>> {
    children(parent, name).next()
}

/// Changes to the text of an XML document, collected against one reading of
/// it and applied together.
struct Edits<'a> {
    source: &'a str,
    edits: Vec<(Range<usize>, String)>,
}

impl<'a> Edits<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            source,
            edits: Vec::new(),
        }
    }

    /// The white space a node is indented with, if it starts its line.
    fn indent_of(&self, node: Node<'_, '_>) -> String {
        let before = &self.source[..node.range().start];
        let line = before
            .rfind('\n')
            .map_or(before, |index| &before[index + 1..]);
        if line.chars().all(char::is_whitespace) {
            line.to_owned()
        } else {
            String::new()
        }
    }

    /// The name of an element as written, with its prefix.
    fn written_name(&self, node: Node<'_, '_>) -> &'a str {
        let text = &self.source[node.range()];
        let text = text.strip_prefix('<').unwrap_or(text);
        let end = text
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(text.len());
        &text[..end]
    }

    /// Sets the text of an element.
    fn set_text(&mut self, node: Node<'_, '_>, value: &str) {
        let mut content = node.children();
        match (content.next(), content.next()) {
            (Some(text), None) if text.is_text() => {
                self.edits.push((text.range(), escape(value)));
            }
            _ => {
                let name = self.written_name(node);
                self.replace(node, &format!("<{name}>{}</{name}>", escape(value)));
            }
        }
    }

    fn replace(&mut self, node: Node<'_, '_>, element: &str) {
        self.edits.push((node.range(), element.to_owned()));
    }

    /// Adds an element behind another one, on a line of its own with the
    /// same indentation.
    fn insert_after(&mut self, node: Node<'_, '_>, element: &str) {
        let end = node.range().end;
        let indent = self.indent_of(node);
        let line_end = if self.source[..end].contains('\n') || self.source[end..].contains('\n') {
            "\n"
        } else {
            ""
        };
        self.edits
            .push((end..end, format!("{line_end}{indent}{element}")));
    }

    /// Removes an element with the white space in front of it.
    fn remove(&mut self, node: Node<'_, '_>) {
        let range = node.range();
        let before = self.source[..range.start].trim_end();
        self.edits.push((before.len()..range.end, String::new()));
    }

    fn apply(mut self) -> String {
        // From the end, so that earlier positions stay valid.
        self.edits
            .sort_by(|a, b| b.0.start.cmp(&a.0.start).then(b.0.end.cmp(&a.0.end)));
        let mut text = self.source.to_owned();
        for (range, replacement) in self.edits {
            text.replace_range(range, &replacement);
        }
        text
    }
}

fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            c => escaped.push(c),
        }
    }
    escaped
}

fn encode_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02X}")).collect()
}

fn decode_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).ok())
        .collect()
}

/// The text of a profile file: UTF-8 with or without byte order mark, or
/// UTF-16 with one.
pub fn decode_file(bytes: &[u8]) -> Result<String, ProfileError> {
    let utf16 = |bytes: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| unit(*pair))
            .collect();
        String::from_utf16(&units).map_err(|_| invalid(tr!("wifi-profile.the-file-is-not-valid")))
    };
    match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8(rest.to_vec())
            .map_err(|_| invalid(tr!("wifi-profile.the-file-is-not-valid-utf"))),
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes),
        _ => String::from_utf8(bytes.to_vec())
            .map_err(|_| invalid(tr!("wifi-profile.the-file-is-not-valid-utf"))),
    }
}

/// The XML without its declaration. Windows takes the profile as text, so
/// an encoding named there would be wrong.
pub fn without_declaration(xml: &str) -> &str {
    let trimmed = xml.trim_start();
    if trimmed.starts_with("<?xml")
        && let Some(end) = trimmed.find("?>")
    {
        return trimmed[end + 2..].trim_start();
    }
    trimmed
}

/// Name of the file a profile is exported to, without characters Windows
/// does not allow in a file name. `attempt` 0 is the plain name, further
/// attempts add a number for a name that is taken.
pub fn export_file_name(profile: &str, attempt: usize) -> String {
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    let mut name: String = profile
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    name.truncate(name.trim_end_matches(['.', ' ']).len());
    let name = name.trim_start();
    let mut name = if name.is_empty() {
        "profile".to_owned()
    } else if RESERVED
        .iter()
        .any(|reserved| reserved.eq_ignore_ascii_case(name))
    {
        format!("_{name}")
    } else {
        name.to_owned()
    };
    // Leaves room for the number and the extension within 255 characters.
    if name.chars().count() > 200 {
        name = name.chars().take(200).collect();
    }
    if attempt == 0 {
        format!("{name}.xml")
    } else {
        format!("{name} ({}).xml", attempt + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::MacAddress;
    use crate::wifi::Standard;

    /// A profile as Windows returns it, with an encrypted key.
    const WPA2: &str = "<?xml version=\"1.0\"?>\r\n\
<WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\">\r\n\
\t<name>Plant &amp; Office</name>\r\n\
\t<SSIDConfig>\r\n\
\t\t<SSID>\r\n\
\t\t\t<hex>506C616E74</hex>\r\n\
\t\t\t<name>Plant</name>\r\n\
\t\t</SSID>\r\n\
\t</SSIDConfig>\r\n\
\t<connectionType>ESS</connectionType>\r\n\
\t<connectionMode>auto</connectionMode>\r\n\
\t<MSM>\r\n\
\t\t<security>\r\n\
\t\t\t<authEncryption>\r\n\
\t\t\t\t<authentication>WPA2PSK</authentication>\r\n\
\t\t\t\t<encryption>AES</encryption>\r\n\
\t\t\t\t<useOneX>false</useOneX>\r\n\
\t\t\t</authEncryption>\r\n\
\t\t\t<sharedKey>\r\n\
\t\t\t\t<keyType>passPhrase</keyType>\r\n\
\t\t\t\t<protected>true</protected>\r\n\
\t\t\t\t<keyMaterial>01000000D08C9DDF</keyMaterial>\r\n\
\t\t\t</sharedKey>\r\n\
\t\t</security>\r\n\
\t</MSM>\r\n\
\t<MacRandomization xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v3\">\r\n\
\t\t<enableRandomization>false</enableRandomization>\r\n\
\t</MacRandomization>\r\n\
</WLANProfile>\r\n";

    /// A profile with 802.1X, shortened.
    const ENTERPRISE: &str = "<?xml version=\"1.0\"?>\n\
<WLANProfile xmlns=\"https://www.microsoft.com/networking/WLAN/profile/v1\">\n\
  <name>Corp</name>\n\
  <SSIDConfig><SSID><name>Corp</name></SSID></SSIDConfig>\n\
  <connectionType>ESS</connectionType>\n\
  <MSM><security>\n\
    <authEncryption><authentication>WPA2</authentication><encryption>AES</encryption>\
<useOneX>true</useOneX></authEncryption>\n\
    <OneX xmlns=\"http://www.microsoft.com/networking/OneX/v1\"><authMode>user</authMode></OneX>\n\
  </security></MSM>\n\
</WLANProfile>\n";

    fn settings(security: ProfileSecurity, key: &str) -> ProfileSettings {
        ProfileSettings {
            name: "Plant".to_owned(),
            ssid: "Plant".to_owned(),
            security,
            key: key.to_owned(),
            ..ProfileSettings::new()
        }
    }

    fn access_point(ssid: &str, security: Security) -> AccessPoint {
        AccessPoint {
            interface: AdapterId::from_u128(1),
            ssid: ssid.to_owned(),
            bssid: MacAddress::new([0, 1, 2, 3, 4, 5]),
            signal_quality: 80,
            rssi_dbm: -60,
            frequency_khz: 5_180_000,
            standard: Standard::Ax,
            security,
            connected: false,
        }
    }

    fn security(protocols: &[Protocol], ciphers: &[Cipher]) -> Security {
        Security {
            protocols: protocols.to_vec(),
            ciphers: ciphers.to_vec(),
        }
    }

    #[test]
    fn details_are_read_from_the_xml_of_windows() {
        let details = ProfileDetails::parse(WPA2).unwrap();
        assert_eq!(details.name, "Plant & Office");
        assert_eq!(details.ssids, [b"Plant".to_vec()]);
        assert_eq!(details.ssid_text(), "Plant");
        assert!(details.infrastructure);
        assert!(details.auto_connect);
        assert!(!details.hidden);
        assert!(!details.one_x);
        assert!(details.has_key);
        assert_eq!(details.security(), ProfileSecurity::Wpa2Personal);
        assert_eq!(details.security_label(), "WPA2-Personal");
    }

    #[test]
    fn enterprise_profiles_are_read_but_not_understood() {
        let details = ProfileDetails::parse(ENTERPRISE).unwrap();
        assert_eq!(details.name, "Corp");
        assert_eq!(details.ssids, [b"Corp".to_vec()]);
        // Without the element Windows connects automatically.
        assert!(details.auto_connect);
        assert!(details.one_x);
        assert!(!details.has_key);
        assert_eq!(details.security(), ProfileSecurity::Other);
        assert_eq!(details.security_label(), "WPA2-Enterprise");
    }

    #[test]
    fn what_is_no_profile_is_refused() {
        for xml in [
            "",
            "no xml",
            "<other/>",
            "<WLANProfile><name></name></WLANProfile>",
            "<WLANProfile><name>a</name><SSIDConfig><SSID><hex>XY</hex></SSID></SSIDConfig></WLANProfile>",
        ] {
            assert!(
                matches!(ProfileDetails::parse(xml), Err(ProfileError::Invalid(_))),
                "{xml}"
            );
        }
    }

    #[test]
    fn several_ssids_are_counted() {
        let xml = "<WLANProfile><name>a</name><SSIDConfig><SSID><name>one</name></SSID>\
                   <SSID><hex>74776F</hex><name>ignored</name></SSID>\
                   <nonBroadcast>true</nonBroadcast></SSIDConfig>\
                   <connectionType>IBSS</connectionType>\
                   <connectionMode>manual</connectionMode></WLANProfile>";
        let details = ProfileDetails::parse(xml).unwrap();
        assert_eq!(details.ssids, [b"one".to_vec(), b"two".to_vec()]);
        assert_eq!(details.ssid_text(), "one (+1)");
        assert!(details.hidden);
        assert!(!details.infrastructure);
        assert!(!details.auto_connect);
        assert_eq!(details.security_label(), "Unknown");
    }

    #[test]
    fn new_profiles_are_read_back_as_they_were_set() {
        let cases = [
            (ProfileSecurity::Open, "", "open", "none"),
            (ProfileSecurity::EnhancedOpen, "", "OWE", "AES"),
            (ProfileSecurity::Wep, "abcde", "open", "WEP"),
            (ProfileSecurity::WpaPersonal, "password", "WPAPSK", "AES"),
            (ProfileSecurity::Wpa2Personal, "password", "WPA2PSK", "AES"),
            (
                ProfileSecurity::Wpa3Transition,
                "password",
                "WPA3SAE",
                "AES",
            ),
            (ProfileSecurity::Wpa3Personal, "password", "WPA3SAE", "AES"),
        ];
        for (kind, key, authentication, encryption) in cases {
            let xml = settings(kind, key).to_xml().unwrap();
            let details = ProfileDetails::parse(&xml).unwrap();
            assert_eq!(details.security(), kind, "{xml}");
            assert_eq!(details.authentication, authentication);
            assert_eq!(details.encryption, encryption);
            assert_eq!(details.has_key, kind.needs_key());
            assert_eq!(
                details.transition,
                kind == ProfileSecurity::Wpa3Transition,
                "{xml}"
            );
            assert_eq!(details.ssids, [b"Plant".to_vec()]);
            assert!(details.auto_connect);
            assert!(!details.hidden);
            assert_eq!(
                xml.contains("<keyType>passPhrase</keyType>"),
                kind.needs_key() && kind != ProfileSecurity::Wep
            );
        }
    }

    #[test]
    fn new_profiles_escape_names_and_keep_unicode() {
        let mut settings = settings(ProfileSecurity::Wpa2Personal, "a<b>&c d1");
        settings.name = "Halle <3> & Büro".to_owned();
        settings.ssid = "Büro".to_owned();
        settings.hidden = true;
        settings.auto_connect = false;
        settings.tkip = true;
        let xml = settings.to_xml().unwrap();
        assert!(xml.contains("<name>Halle &lt;3&gt; &amp; Büro</name>"));
        assert!(xml.contains("<hex>42C3BC726F</hex>"));
        assert!(xml.contains("<keyMaterial>a&lt;b&gt;&amp;c d1</keyMaterial>"));
        assert!(xml.contains("<protected>false</protected>"));
        let details = ProfileDetails::parse(&xml).unwrap();
        assert_eq!(details.name, "Halle <3> & Büro");
        assert_eq!(details.ssid_text(), "Büro");
        assert!(details.hidden);
        assert!(!details.auto_connect);
        assert_eq!(details.encryption, "TKIP");
        assert_eq!(ProfileSettings::of_details(&details), {
            let mut read = settings.clone();
            read.key.clear();
            read
        });
    }

    #[test]
    fn a_key_of_64_digits_is_a_network_key() {
        let key = "0123456789abcdef".repeat(4);
        let xml = settings(ProfileSecurity::Wpa2Personal, &key)
            .to_xml()
            .unwrap();
        assert!(xml.contains("<keyType>networkKey</keyType>"));
        assert!(
            settings(ProfileSecurity::Wpa3Personal, &key)
                .to_xml()
                .is_err()
        );
    }

    #[test]
    fn fields_are_checked() {
        let good = settings(ProfileSecurity::Wpa2Personal, "password");
        assert_eq!(good.first_problem(false), None);

        let mut bad = good.clone();
        bad.name.clear();
        assert!(bad.problem(ProfileField::Name, false).is_some());
        bad.name = "x".repeat(256);
        assert!(bad.problem(ProfileField::Name, false).is_some());
        bad.name = "ü".repeat(255);
        assert_eq!(bad.problem(ProfileField::Name, false), None);

        bad.ssid.clear();
        assert!(bad.problem(ProfileField::Ssid, false).is_some());
        bad.ssid = "ü".repeat(17);
        assert!(
            bad.problem(ProfileField::Ssid, false)
                .unwrap()
                .contains("32")
        );
        bad.ssid = "ü".repeat(16);
        assert_eq!(bad.problem(ProfileField::Ssid, false), None);

        let key = |security, key: &str, has_key| {
            settings(security, key).problem(ProfileField::Key, has_key)
        };
        assert!(key(ProfileSecurity::Wpa2Personal, "", false).is_some());
        // An existing profile keeps its key.
        assert_eq!(key(ProfileSecurity::Wpa2Personal, "", true), None);
        assert!(key(ProfileSecurity::Wpa2Personal, "short", true).is_some());
        assert!(key(ProfileSecurity::Wpa2Personal, &"x".repeat(64), false).is_some());
        assert_eq!(
            key(ProfileSecurity::Wpa2Personal, &"x".repeat(63), false),
            None
        );
        assert_eq!(
            key(ProfileSecurity::Wpa2Personal, &"a".repeat(64), false),
            None
        );
        assert!(key(ProfileSecurity::Wpa2Personal, "pässword", false).is_some());
        assert!(key(ProfileSecurity::Wpa3Transition, &"a".repeat(64), false).is_some());
        assert_eq!(key(ProfileSecurity::Wep, "abcde", false), None);
        assert_eq!(key(ProfileSecurity::Wep, "0123456789", false), None);
        assert_eq!(key(ProfileSecurity::Wep, &"a".repeat(26), false), None);
        assert!(key(ProfileSecurity::Wep, "abcdef", false).is_some());
        assert_eq!(key(ProfileSecurity::Open, "", false), None);
        assert_eq!(key(ProfileSecurity::Other, "", false), None);

        bad.name.clear();
        assert!(bad.to_xml().is_err());
        assert!(settings(ProfileSecurity::Other, "").to_xml().is_err());
    }

    #[test]
    fn the_key_is_not_shown_for_debugging() {
        let text = format!("{:?}", settings(ProfileSecurity::Wpa2Personal, "password"));
        assert!(!text.contains("password"), "{text}");
        assert!(text.contains("***"));
    }

    #[test]
    fn unchanged_settings_leave_the_xml_alone() {
        let details = ProfileDetails::parse(WPA2).unwrap();
        let settings = ProfileSettings::of_details(&details);
        assert_eq!(settings.apply_to(WPA2).unwrap(), WPA2);
    }

    #[test]
    fn connection_mode_and_hidden_network_change_in_place() {
        let mut settings = ProfileSettings::of_details(&ProfileDetails::parse(WPA2).unwrap());
        settings.auto_connect = false;
        settings.hidden = true;
        let changed = settings.apply_to(WPA2).unwrap();
        let expected = WPA2
            .replace(
                "<connectionMode>auto</connectionMode>",
                "<connectionMode>manual</connectionMode>",
            )
            .replace(
                "\t\t</SSID>\r\n",
                "\t\t</SSID>\n\t\t<nonBroadcast>true</nonBroadcast>\r\n",
            );
        assert_eq!(changed, expected);
        // And back: the element stays and says false.
        let details = ProfileDetails::parse(&changed).unwrap();
        assert!(details.hidden && !details.auto_connect);
        let mut back = ProfileSettings::of_details(&details);
        back.auto_connect = true;
        back.hidden = false;
        let restored = back.apply_to(&changed).unwrap();
        assert!(restored.contains("<nonBroadcast>false</nonBroadcast>"));
        assert!(restored.contains("<connectionMode>auto</connectionMode>"));
    }

    #[test]
    fn a_new_key_replaces_the_encrypted_one() {
        let mut settings = ProfileSettings::of_details(&ProfileDetails::parse(WPA2).unwrap());
        settings.key = "new password".to_owned();
        let changed = settings.apply_to(WPA2).unwrap();
        assert!(!changed.contains("01000000D08C9DDF"));
        assert!(changed.contains(
            "\t\t\t<sharedKey>\n\t\t\t\t<keyType>passPhrase</keyType>\n\
             \t\t\t\t<protected>false</protected>\n\
             \t\t\t\t<keyMaterial>new password</keyMaterial>\n\t\t\t</sharedKey>\r\n"
        ));
        // The rest is untouched.
        assert!(changed.contains("<enableRandomization>false</enableRandomization>"));
        assert!(changed.starts_with("<?xml version=\"1.0\"?>\r\n<WLANProfile"));
    }

    #[test]
    fn security_changes_keep_the_key_or_remove_it() {
        let details = ProfileDetails::parse(WPA2).unwrap();
        let mut settings = ProfileSettings::of_details(&details);
        settings.security = ProfileSecurity::Wpa3Transition;
        let transition = settings.apply_to(WPA2).unwrap();
        assert!(transition.contains("<authentication>WPA3SAE</authentication>"));
        assert!(transition.contains(
            "\t\t\t\t<useOneX>false</useOneX>\n\t\t\t\t<transitionMode xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v4\">true</transitionMode>\r\n"
        ));
        assert!(transition.contains("01000000D08C9DDF"));
        let read = ProfileDetails::parse(&transition).unwrap();
        assert_eq!(read.security(), ProfileSecurity::Wpa3Transition);

        // To WPA3 only: the element goes.
        let mut settings = ProfileSettings::of_details(&read);
        settings.security = ProfileSecurity::Wpa3Personal;
        let wpa3 = settings.apply_to(&transition).unwrap();
        assert!(!wpa3.contains("transitionMode"));
        assert_eq!(wpa3, WPA2.replace("WPA2PSK", "WPA3SAE"));

        // To an open network: the key goes.
        settings.security = ProfileSecurity::Open;
        let open = settings.apply_to(&wpa3).unwrap();
        assert!(!open.contains("sharedKey"));
        let read = ProfileDetails::parse(&open).unwrap();
        assert_eq!(read.security(), ProfileSecurity::Open);
        assert!(!read.has_key);

        // Back to a network with a password: it is asked for and added.
        let mut settings = ProfileSettings::of_details(&read);
        settings.security = ProfileSecurity::Wpa2Personal;
        settings.tkip = true;
        assert!(settings.apply_to(&open).is_err());
        settings.key = "password".to_owned();
        let secured = settings.apply_to(&open).unwrap();
        let read = ProfileDetails::parse(&secured).unwrap();
        assert_eq!(read.security(), ProfileSecurity::Wpa2Personal);
        assert_eq!(read.encryption, "TKIP");
        assert!(secured.contains(
            "\t\t\t</authEncryption>\n\t\t\t<sharedKey>\n\t\t\t\t<keyType>passPhrase</keyType>"
        ));
    }

    #[test]
    fn enterprise_profiles_keep_their_security() {
        let details = ProfileDetails::parse(ENTERPRISE).unwrap();
        let mut settings = ProfileSettings::of_details(&details);
        assert_eq!(settings.security, ProfileSecurity::Other);
        settings.auto_connect = false;
        settings.key = "ignored".to_owned();
        let changed = settings.apply_to(ENTERPRISE).unwrap();
        assert_eq!(
            changed,
            ENTERPRISE.replace(
                "<connectionType>ESS</connectionType>\n",
                "<connectionType>ESS</connectionType>\n<connectionMode>manual</connectionMode>\n"
            )
        );
        // Choosing a security for it changes nothing either.
        settings.security = ProfileSecurity::Open;
        assert_eq!(settings.apply_to(ENTERPRISE).unwrap(), changed);
    }

    #[test]
    fn empty_elements_get_their_text() {
        let xml = "<p:WLANProfile xmlns:p=\"x\"><p:name>a</p:name><p:SSIDConfig><p:SSID>\
                   <p:name>a</p:name></p:SSID><p:nonBroadcast/></p:SSIDConfig>\
                   <p:connectionType>ESS</p:connectionType></p:WLANProfile>";
        let mut settings = ProfileSettings::of_details(&ProfileDetails::parse(xml).unwrap());
        settings.hidden = true;
        let changed = settings.apply_to(xml).unwrap();
        assert!(changed.contains("<p:nonBroadcast>true</p:nonBroadcast>"));
        assert!(ProfileDetails::parse(&changed).unwrap().hidden);
    }

    #[test]
    fn security_is_proposed_from_the_access_point() {
        use Protocol::{Open, Owe, Wep, Wpa2Enterprise, Wpa2Personal, Wpa3Personal, WpaPersonal};
        let of = |protocols: &[Protocol]| {
            ProfileSecurity::of_access_point(&security(protocols, &[Cipher::Ccmp]))
        };
        assert_eq!(of(&[Open]), Some(ProfileSecurity::Open));
        assert_eq!(of(&[Owe]), Some(ProfileSecurity::EnhancedOpen));
        assert_eq!(of(&[Wep]), Some(ProfileSecurity::Wep));
        assert_eq!(of(&[WpaPersonal]), Some(ProfileSecurity::WpaPersonal));
        assert_eq!(
            of(&[WpaPersonal, Wpa2Personal]),
            Some(ProfileSecurity::Wpa2Personal)
        );
        assert_eq!(
            of(&[Wpa2Personal, Wpa3Personal]),
            Some(ProfileSecurity::Wpa3Transition)
        );
        assert_eq!(of(&[Wpa3Personal]), Some(ProfileSecurity::Wpa3Personal));
        assert_eq!(of(&[Wpa2Enterprise]), None);
        assert_eq!(of(&[Protocol::Unknown]), None);

        let old = access_point("Old", security(&[WpaPersonal], &[Cipher::Tkip]));
        let settings = ProfileSettings::for_access_point(&old).unwrap();
        assert_eq!(settings.name, "Old");
        assert_eq!(settings.ssid, "Old");
        assert!(settings.tkip);
        assert!(settings.auto_connect);
        let mixed = access_point(
            "Mixed",
            security(&[WpaPersonal, Wpa2Personal], &[Cipher::Tkip, Cipher::Ccmp]),
        );
        assert!(!ProfileSettings::for_access_point(&mixed).unwrap().tkip);
        let hidden = access_point("", security(&[Open], &[]));
        assert_eq!(ProfileSettings::for_access_point(&hidden), None);
        let corporate = access_point("Corp", security(&[Wpa2Enterprise], &[Cipher::Ccmp]));
        assert_eq!(ProfileSettings::for_access_point(&corporate), None);
    }

    #[test]
    fn the_first_profile_with_the_ssid_fits_an_access_point() {
        let profile = |interface: u128, name: &str, ssid: &str| WlanProfile {
            interface: AdapterId::from_u128(interface),
            name: name.to_owned(),
            scope: ProfileScope::AllUsers,
            details: ProfileDetails::parse(
                &ProfileSettings {
                    name: name.to_owned(),
                    ssid: ssid.to_owned(),
                    security: ProfileSecurity::Open,
                    ..ProfileSettings::new()
                }
                .to_xml()
                .unwrap(),
            )
            .ok(),
        };
        let mut unreadable = profile(1, "broken", "Plant");
        unreadable.details = None;
        let profiles = [
            profile(2, "other adapter", "Plant"),
            unreadable,
            profile(1, "office", "Office"),
            profile(1, "first", "Plant"),
            profile(1, "second", "Plant"),
        ];
        let open = || security(&[Protocol::Open], &[]);
        let found = profile_for(&profiles, &access_point("Plant", open())).unwrap();
        assert_eq!(found.name, "first");
        assert!(profile_for(&profiles, &access_point("plant", open())).is_none());
        assert!(profile_for(&profiles, &access_point("", open())).is_none());
    }

    #[test]
    fn files_are_decoded_by_their_byte_order_mark() {
        assert_eq!(decode_file(b"<a/>").unwrap(), "<a/>");
        assert_eq!(decode_file(b"\xEF\xBB\xBF<a/>").unwrap(), "<a/>");
        let le: Vec<u8> = [0xFF, 0xFE]
            .into_iter()
            .chain("<ä/>".encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        assert_eq!(decode_file(&le).unwrap(), "<ä/>");
        let be: Vec<u8> = [0xFE, 0xFF]
            .into_iter()
            .chain("<ä/>".encode_utf16().flat_map(u16::to_be_bytes))
            .collect();
        assert_eq!(decode_file(&be).unwrap(), "<ä/>");
        assert!(decode_file(b"\xFF\xFF\xFF").is_err());
    }

    #[test]
    fn the_declaration_is_cut_off() {
        assert_eq!(
            without_declaration("\n<?xml version=\"1.0\" encoding=\"US-ASCII\"?>\r\n<a/>"),
            "<a/>"
        );
        assert_eq!(without_declaration("<a/>"), "<a/>");
        assert!(without_declaration(WPA2).starts_with("<WLANProfile"));
    }

    #[test]
    fn file_names_avoid_what_windows_refuses() {
        assert_eq!(export_file_name("Plant", 0), "Plant.xml");
        assert_eq!(export_file_name("Plant", 1), "Plant (2).xml");
        assert_eq!(
            export_file_name("a/b\\c:d*e?f\"g<h>i|j", 0),
            "a_b_c_d_e_f_g_h_i_j.xml"
        );
        assert_eq!(export_file_name("  dots. . ", 0), "dots.xml");
        assert_eq!(export_file_name("...", 0), "profile.xml");
        assert_eq!(export_file_name("con", 0), "_con.xml");
        assert_eq!(export_file_name("Büro\t1", 0), "Büro_1.xml");
        assert_eq!(export_file_name(&"x".repeat(255), 2).chars().count(), 208);
    }

    #[test]
    fn errors_name_their_reason() {
        assert!(
            ProfileError::ServiceNotRunning
                .to_string()
                .contains("WlanSvc")
        );
        assert!(
            ProfileError::Connect("the key is wrong".to_owned())
                .to_string()
                .ends_with("the key is wrong")
        );
        assert!(ProfileScope::AllUsers.is_editable());
        assert!(!ProfileScope::GroupPolicy.is_editable());
    }
}
