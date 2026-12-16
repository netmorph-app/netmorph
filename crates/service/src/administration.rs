// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Administration mode: keeps the hash of the administrator password and the
//! rules, knows for whom the mode is unlocked and checks the operations.
//!
//! - The mode is unlocked per user and session, not per connection: the app
//!   and the command line open a connection for every request. It locks again
//!   [`UNLOCK_TIME`] after the last operation that needed it and with the end
//!   of the service.
//! - Wrong passwords are answered late and one after the other, so that all
//!   callers together get one try per [`FAILURE_DELAY`].
//! - A file that cannot be read protects everything.
//! - An elevated caller sets and removes the password without the old one:
//!   an administrator can delete the file anyway. A deployment replaces
//!   password and rules for the same reason.
//!
//! Design: `docs/service.md#administration-mode`.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher as _, PasswordVerifier as _};
use argon2::{Algorithm, Argon2, Params, Version};
use netmorph_core::administration::{
    AdministrationFile, Protection, Refusal, Rules, password_problem, unlock_hint,
};
use netmorph_core::log::{Level, LogEntry, Logger};
use netmorph_core::profile::ProfileDocument;
use netmorph_i18n::tr;
use netmorph_protocol::message::{
    Administration as View, AdministrationState, Caller, Fault, FaultCode, Password,
};
use serde_json::{Map, Value};

/// How long the mode stays unlocked after the last operation that needed it.
const UNLOCK_TIME: Duration = Duration::from_secs(10 * 60);

/// How long a wrong password delays the next try.
const FAILURE_DELAY: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 1000 });

/// Category of the log entries.
const ADMINISTRATION: &str = "administration";

/// The administration mode of the computer.
#[derive(Debug)]
pub struct Administration {
    inner: Mutex<Inner>,
    /// Held while a password is checked and after a wrong one.
    attempts: Arc<tokio::sync::Mutex<()>>,
}

#[derive(Debug)]
struct Inner {
    /// The file, `None` without data folder.
    path: Option<PathBuf>,
    mode: Mode,
    unlocked: Vec<Unlocked>,
}

#[derive(Debug)]
enum Mode {
    Off,
    On(AdministrationFile),
    /// The file cannot be read.
    Damaged(String),
}

/// A user and session that gave the password.
#[derive(Debug)]
struct Unlocked {
    sid: String,
    session_id: u32,
    last_used: Instant,
}

impl Unlocked {
    fn is_for(&self, caller: &Caller) -> bool {
        self.sid == caller.sid && self.session_id == caller.session_id
    }
}

impl Inner {
    fn rules(&self) -> Rules {
        match &self.mode {
            Mode::Off => Rules::default(),
            Mode::On(file) => file.rules.clone(),
            Mode::Damaged(_) => Rules::everything(),
        }
    }

    /// Drops what is out of date and tells whether the mode is unlocked for
    /// the caller.
    fn is_unlocked(&mut self, caller: &Caller, now: Instant) -> bool {
        self.unlocked
            .retain(|unlocked| now.duration_since(unlocked.last_used) < UNLOCK_TIME);
        self.unlocked.iter().any(|unlocked| unlocked.is_for(caller))
    }

    /// Unlocks the mode for the caller or starts the time anew.
    fn unlock(&mut self, caller: &Caller, now: Instant) {
        self.unlocked.retain(|unlocked| !unlocked.is_for(caller));
        self.unlocked.push(Unlocked {
            sid: caller.sid.clone(),
            session_id: caller.session_id,
            last_used: now,
        });
    }

    /// Runs `check` on the rules. If they refuse, the caller needs to have
    /// unlocked the mode.
    fn check(
        &mut self,
        caller: &Caller,
        now: Instant,
        check: impl FnOnce(&Rules) -> Result<(), Refusal>,
    ) -> Result<(), Fault> {
        let Err(refusal) = check(&self.rules()) else {
            return Ok(());
        };
        if self.is_unlocked(caller, now) {
            self.unlock(caller, now);
            return Ok(());
        }
        Err(protected(&refusal.to_string()))
    }

    /// Whether the caller may set or remove the password.
    fn check_password_change(&mut self, caller: &Caller, now: Instant) -> Result<(), Fault> {
        if matches!(self.mode, Mode::Off) || caller.elevated || self.is_unlocked(caller, now) {
            Ok(())
        } else {
            Err(protected(tr!(
                "administration.the-administrator-password-is-set"
            )))
        }
    }

    fn view(&mut self, caller: &Caller, now: Instant) -> Result<View, Fault> {
        let unlocked = self.is_unlocked(caller, now);
        let state = match &self.mode {
            Mode::Off => AdministrationState::Off,
            Mode::Damaged(reason) => AdministrationState::Damaged {
                reason: reason.clone(),
            },
            Mode::On(_) if unlocked => AdministrationState::Unlocked,
            Mode::On(_) => AdministrationState::Locked,
        };
        match serde_json::to_value(self.rules()) {
            Ok(Value::Object(rules)) => Ok(View { state, rules }),
            _ => Err(Fault::new(
                FaultCode::Internal,
                tr!("administration.the-rules-of-the-administration"),
            )),
        }
    }

    fn path(&self) -> Result<PathBuf, Fault> {
        self.path.clone().ok_or_else(|| {
            Fault::new(
                FaultCode::Unavailable,
                tr!("administration.the-data-folder-is-not"),
            )
        })
    }
}

/// The fault for an operation that needs the password.
fn protected(reason: &str) -> Fault {
    Fault::new(FaultCode::Protected, format!("{reason}{}", unlock_hint()))
}

fn not_saved(error: &std::io::Error) -> Fault {
    Fault::new(
        FaultCode::Unavailable,
        tr!("administration.the-administration-mode-cannot-be", error),
    )
}

/// The parameters for new hashes. Those of the crate follow the
/// recommendation of OWASP (19 MiB, 2 passes); the tests save time.
fn hasher() -> Argon2<'static> {
    let params = if cfg!(test) {
        Params::new(Params::MIN_M_COST, 1, 1, None).unwrap_or_default()
    } else {
        Params::default()
    };
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

/// Salted hash of the password as PHC string. Takes a moment by design.
async fn hash(password: Password) -> Result<String, Fault> {
    blocking(move || {
        hasher()
            .hash_password(password.text().as_bytes())
            .map(|hash| hash.to_string())
            .map_err(|error| error.to_string())
    })
    .await
}

/// Whether the password has this hash.
async fn verify(password: Password, hash: String) -> Result<bool, Fault> {
    blocking(move || {
        let hash = PasswordHash::new(&hash).map_err(|error| error.to_string())?;
        // The parameters come from the hash.
        Ok(hasher()
            .verify_password(password.text().as_bytes(), &hash)
            .is_ok())
    })
    .await
}

/// Whether the text is a password hash this program can check.
pub fn check_hash(hash: &str) -> Result<(), String> {
    match PasswordHash::new(hash) {
        Ok(hash) if hash.algorithm.as_str() == Algorithm::Argon2id.as_str() => Ok(()),
        Ok(_) => Err(tr!("administration.the-password-hash-is-not").to_owned()),
        Err(error) => Err(tr!("administration.the-password-hash-is-invalid", error)),
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, Fault> {
    let internal = |error: String| {
        Fault::new(
            FaultCode::Internal,
            tr!("administration.the-password-cannot-be-processed", error),
        )
    };
    tokio::task::spawn_blocking(netmorph_i18n::inherit(work))
        .await
        .map_err(|error| internal(error.to_string()))?
        .map_err(internal)
}

/// Drops locked profiles that the computer does not have.
fn retain_profiles(rules: &mut Rules, document: Option<&ProfileDocument>) {
    if let Some(document) = document {
        rules
            .locked_profiles
            .retain(|id| document.find_profile(*id).is_some());
    }
}

fn log(logger: &Logger, level: Level, caller: &Caller, message: impl Into<String>) {
    logger.log(
        LogEntry::new(level, ADMINISTRATION, message.into())
            .field("caller", caller.account.as_str()),
    );
}

impl Administration {
    /// Reads the file. Without data folder the mode is off and cannot be
    /// switched on; there are no profiles either then.
    pub fn open(path: Option<PathBuf>, logger: &Logger) -> Self {
        let mode = match path.as_deref().map(AdministrationFile::load) {
            None | Some(Ok(None)) => Mode::Off,
            Some(Ok(Some(file))) => Mode::On(file),
            Some(Err(error)) => {
                logger.error(
                    ADMINISTRATION,
                    tr!("administration.cannot-read-the-file-of", error),
                );
                Mode::Damaged(error.to_string())
            }
        };
        Self {
            inner: Mutex::new(Inner {
                path,
                mode,
                unlocked: Vec::new(),
            }),
            attempts: Arc::default(),
        }
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The mode as the caller sees it.
    pub fn view(&self, caller: &Caller) -> Result<View, Fault> {
        self.inner().view(caller, Instant::now())
    }

    /// Whether the caller may do this now.
    pub fn check(&self, caller: &Caller, protection: Protection) -> Result<(), Fault> {
        self.inner()
            .check(caller, Instant::now(), |rules| rules.check(protection))
    }

    /// Whether the caller may change the profiles this way now.
    pub fn check_change(
        &self,
        caller: &Caller,
        before: &ProfileDocument,
        after: &ProfileDocument,
    ) -> Result<(), Fault> {
        self.inner().check(caller, Instant::now(), |rules| {
            rules.check_change(before, after)
        })
    }

    /// Unlocks the mode for the user and session of the caller.
    pub async fn unlock(
        &self,
        logger: &Logger,
        caller: &Caller,
        password: Password,
    ) -> Result<View, Fault> {
        let attempt = Arc::clone(&self.attempts).lock_owned().await;
        let hash = match &self.inner().mode {
            Mode::Off => {
                return Err(Fault::new(
                    FaultCode::InvalidArguments,
                    tr!("administration.no-administrator-password-is-set"),
                ));
            }
            Mode::Damaged(reason) => {
                return Err(Fault::new(
                    FaultCode::Unavailable,
                    tr!("administration.the-file-with-the-administrator", reason),
                ));
            }
            Mode::On(file) => file.password_hash.clone(),
        };
        if !verify(password, hash.clone()).await? {
            log(
                logger,
                Level::Warning,
                caller,
                tr!("administration.wrong-administrator-password"),
            );
            // In a task of its own: a client that closes the connection does
            // not get the next try earlier.
            let delay = tokio::spawn(async move {
                tokio::time::sleep(FAILURE_DELAY).await;
                drop(attempt);
            });
            let _ = delay.await;
            return Err(Fault::new(
                FaultCode::Protected,
                tr!("administration.the-administrator-password-is-wrong"),
            ));
        }
        let now = Instant::now();
        let mut inner = self.inner();
        // The password can have changed while this one was checked.
        if !matches!(&inner.mode, Mode::On(file) if file.password_hash == hash) {
            return Err(Fault::new(
                FaultCode::Protected,
                tr!("administration.the-administrator-password-has-changed"),
            ));
        }
        inner.unlock(caller, now);
        log(
            logger,
            Level::Info,
            caller,
            tr!("administration.administration-mode-unlocked"),
        );
        inner.view(caller, now)
    }

    /// Locks the mode again for the user and session of the caller.
    pub fn lock(&self, logger: &Logger, caller: &Caller) -> Result<View, Fault> {
        let now = Instant::now();
        let mut inner = self.inner();
        if inner.is_unlocked(caller, now) {
            inner.unlocked.retain(|unlocked| !unlocked.is_for(caller));
            log(
                logger,
                Level::Info,
                caller,
                tr!("administration.administration-mode-locked"),
            );
        }
        inner.view(caller, now)
    }

    /// Sets the password or replaces it. Whoever else had unlocked the mode
    /// needs the new one; for the caller it is unlocked.
    pub async fn set_password(
        &self,
        logger: &Logger,
        caller: &Caller,
        password: Password,
    ) -> Result<View, Fault> {
        if let Some(problem) = password_problem(password.text()) {
            return Err(Fault::new(FaultCode::InvalidArguments, problem));
        }
        self.inner().check_password_change(caller, Instant::now())?;
        let password_hash = hash(password).await?;
        let now = Instant::now();
        let mut inner = self.inner();
        // Somebody else can have set a password in the meantime.
        inner.check_password_change(caller, now)?;
        let path = inner.path()?;
        let (rules, message) = match &inner.mode {
            Mode::Off => (
                Rules::default(),
                tr!("administration.administrator-password-set"),
            ),
            Mode::On(file) => (
                file.rules.clone(),
                tr!("administration.administrator-password-changed"),
            ),
            Mode::Damaged(_) => (
                Rules::default(),
                tr!("administration.administrator-password-reset"),
            ),
        };
        let file = AdministrationFile {
            password_hash,
            rules,
        };
        file.save(&path).map_err(|error| not_saved(&error))?;
        inner.mode = Mode::On(file);
        inner.unlocked.clear();
        inner.unlock(caller, now);
        log(logger, Level::Info, caller, message);
        inner.view(caller, now)
    }

    /// Removes the password and the rules.
    pub fn remove_password(&self, logger: &Logger, caller: &Caller) -> Result<View, Fault> {
        let now = Instant::now();
        let mut inner = self.inner();
        inner.check_password_change(caller, now)?;
        if !matches!(inner.mode, Mode::Off) {
            let path = inner.path()?;
            std::fs::remove_file(&path).map_err(|error| not_saved(&error))?;
            inner.mode = Mode::Off;
            inner.unlocked.clear();
            log(
                logger,
                Level::Info,
                caller,
                tr!("administration.administrator-password-removed-nothing-is"),
            );
        }
        inner.view(caller, now)
    }

    /// Password hash and rules for other computers, `None` while the mode
    /// is off.
    pub fn file(&self) -> Result<Option<AdministrationFile>, Fault> {
        match &self.inner().mode {
            Mode::Off => Ok(None),
            Mode::On(file) => Ok(Some(file.clone())),
            Mode::Damaged(reason) => Err(Fault::new(
                FaultCode::Unavailable,
                tr!(
                    "administration.the-file-with-the-administrator-password",
                    reason
                ),
            )),
        }
    }

    /// Takes over password hash and rules of another computer. Locked
    /// profiles that `document` does not have are left out. Whoever had
    /// unlocked the mode needs the password.
    pub fn deploy(
        &self,
        logger: &Logger,
        caller: &Caller,
        mut file: AdministrationFile,
        document: Option<&ProfileDocument>,
    ) -> Result<(), Fault> {
        retain_profiles(&mut file.rules, document);
        let mut inner = self.inner();
        if matches!(&inner.mode, Mode::On(current) if *current == file) {
            return Ok(());
        }
        file.save(&inner.path()?)
            .map_err(|error| not_saved(&error))?;
        inner.mode = Mode::On(file);
        inner.unlocked.clear();
        log(
            logger,
            Level::Info,
            caller,
            tr!("administration.administrator-password-and-rules-deployed"),
        );
        Ok(())
    }

    /// Changes the rules. Locked profiles that `document` does not have are
    /// left out.
    pub fn save_rules(
        &self,
        logger: &Logger,
        caller: &Caller,
        rules: Map<String, Value>,
        document: Option<&ProfileDocument>,
    ) -> Result<View, Fault> {
        let mut rules: Rules = serde_json::from_value(Value::Object(rules)).map_err(|error| {
            Fault::new(
                FaultCode::InvalidArguments,
                tr!("administration.the-rules-of-the-administration-mode", error),
            )
        })?;
        retain_profiles(&mut rules, document);
        let now = Instant::now();
        let mut inner = self.inner();
        let unlocked = inner.is_unlocked(caller, now);
        let file = match &inner.mode {
            Mode::Off => {
                return Err(Fault::new(
                    FaultCode::InvalidArguments,
                    tr!("administration.the-administration-mode-needs-a"),
                ));
            }
            Mode::On(file) if unlocked => AdministrationFile {
                rules,
                ..file.clone()
            },
            Mode::On(_) | Mode::Damaged(_) => {
                return Err(protected(tr!("administration.the-rules-are-protected")));
            }
        };
        file.save(&inner.path()?)
            .map_err(|error| not_saved(&error))?;
        let entry = LogEntry::new(
            Level::Info,
            ADMINISTRATION,
            tr!("administration.rules-changed"),
        )
        .field("caller", caller.account.as_str());
        logger.log(match serde_json::to_value(&file.rules) {
            Ok(rules) => entry.field("rules", rules),
            Err(_) => entry,
        });
        inner.mode = Mode::On(file);
        inner.unlock(caller, now);
        inner.view(caller, now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use netmorph_core::administration::FILE_NAME;

    fn caller(sid: &str, session_id: u32, elevated: bool) -> Caller {
        Caller {
            account: r"HOST\user".to_owned(),
            sid: sid.to_owned(),
            elevated,
            session_id,
            process_id: 7,
        }
    }

    fn user() -> Caller {
        caller("S-1", 1, false)
    }

    fn password(text: &str) -> Password {
        Password::new(text)
    }

    fn rules(protected: &[&str]) -> Map<String, Value> {
        let mut rules = Map::new();
        rules.insert("protected".to_owned(), protected.to_vec().into());
        rules
    }

    fn open(folder: &tempfile::TempDir) -> (Administration, Logger) {
        let logger = Logger::new(false);
        let administration = Administration::open(Some(folder.path().join(FILE_NAME)), &logger);
        (administration, logger)
    }

    /// With the password "correct horse" and activating protected.
    async fn protected_mode(folder: &tempfile::TempDir) -> (Administration, Logger) {
        let (administration, logger) = open(folder);
        administration
            .set_password(&logger, &user(), password("correct horse"))
            .await
            .unwrap();
        administration
            .save_rules(&logger, &user(), rules(&["activate"]), None)
            .unwrap();
        administration.lock(&logger, &user()).unwrap();
        (administration, logger)
    }

    fn code<T: std::fmt::Debug>(result: Result<T, Fault>) -> FaultCode {
        result.unwrap_err().code
    }

    #[tokio::test]
    async fn without_password_nothing_is_protected() {
        let folder = tempfile::tempdir().unwrap();
        let (administration, logger) = open(&folder);
        assert_eq!(
            administration.view(&user()).unwrap().state,
            AdministrationState::Off
        );
        for protection in Protection::ALL {
            assert_eq!(administration.check(&user(), protection), Ok(()));
        }
        assert_eq!(
            code(administration.save_rules(&logger, &user(), rules(&["exit"]), None)),
            FaultCode::InvalidArguments
        );
        let unlock = administration.unlock(&logger, &user(), password("x")).await;
        assert_eq!(code(unlock), FaultCode::InvalidArguments);
    }

    #[tokio::test]
    async fn the_password_is_kept_as_salted_argon2_hash() {
        let folder = tempfile::tempdir().unwrap();
        protected_mode(&folder).await;
        let path = folder.path().join(FILE_NAME);
        let first = std::fs::read_to_string(&path).unwrap();
        assert!(first.contains("$argon2id$v=19$"), "{first}");
        assert!(!first.contains("correct horse"));
        // The same password gets another salt.
        let other = tempfile::tempdir().unwrap();
        protected_mode(&other).await;
        assert_ne!(
            first,
            std::fs::read_to_string(other.path().join(FILE_NAME)).unwrap()
        );
    }

    #[tokio::test]
    async fn the_password_unlocks_one_user_in_one_session() {
        let folder = tempfile::tempdir().unwrap();
        let (administration, logger) = protected_mode(&folder).await;
        let check = |caller: &Caller| administration.check(caller, Protection::Activate);
        assert_eq!(code(check(&user())), FaultCode::Protected);
        assert_eq!(administration.check(&user(), Protection::Exit), Ok(()));
        let wrong = administration
            .unlock(&logger, &user(), password("wrong horse"))
            .await;
        assert_eq!(code(wrong), FaultCode::Protected);
        assert_eq!(code(check(&user())), FaultCode::Protected);

        let view = administration
            .unlock(&logger, &user(), password("correct horse"))
            .await
            .unwrap();
        assert_eq!(view.state, AdministrationState::Unlocked);
        assert_eq!(check(&user()), Ok(()));
        // Neither another user nor another session, elevated or not.
        for other in [caller("S-2", 1, true), caller("S-1", 2, false)] {
            assert_eq!(code(check(&other)), FaultCode::Protected);
            assert_eq!(
                administration.view(&other).unwrap().state,
                AdministrationState::Locked
            );
        }

        administration.lock(&logger, &user()).unwrap();
        assert_eq!(code(check(&user())), FaultCode::Protected);
    }

    #[tokio::test]
    async fn the_mode_locks_after_a_time_without_use() {
        let folder = tempfile::tempdir().unwrap();
        let (administration, _) = protected_mode(&folder).await;
        let mut inner = administration.inner();
        let start = Instant::now();
        inner.unlock(&user(), start);
        let check = |inner: &mut Inner, now| {
            inner
                .check(&user(), now, |rules| rules.check(Protection::Activate))
                .is_ok()
        };
        let later = start + UNLOCK_TIME - Duration::from_secs(1);
        // Looking at the mode does not keep it unlocked, using it does.
        assert!(inner.is_unlocked(&user(), later));
        assert!(check(&mut inner, later));
        assert!(check(&mut inner, start + UNLOCK_TIME));
        assert!(!check(
            &mut inner,
            start + UNLOCK_TIME + UNLOCK_TIME + Duration::from_secs(1)
        ));
    }

    #[tokio::test]
    async fn wrong_passwords_wait_for_each_other() {
        let folder = tempfile::tempdir().unwrap();
        let (administration, logger) = protected_mode(&folder).await;
        let start = Instant::now();
        let caller = user();
        let attempt = || administration.unlock(&logger, &caller, password("wrong"));
        let (a, b, c) = tokio::join!(attempt(), attempt(), attempt());
        assert!(a.is_err() && b.is_err() && c.is_err());
        assert!(start.elapsed() >= FAILURE_DELAY * 3);

        // A client that goes away does not shorten the delay.
        let logger = Arc::new(logger);
        let administration = Arc::new(administration);
        let gone = tokio::spawn({
            let (administration, logger) = (Arc::clone(&administration), Arc::clone(&logger));
            async move {
                let _ = administration
                    .unlock(&logger, &user(), password("wrong"))
                    .await;
            }
        });
        // Until the password is checked.
        while administration.attempts.try_lock().is_ok() {
            tokio::task::yield_now().await;
        }
        gone.abort();
        let right = administration
            .unlock(&logger, &user(), password("correct horse"))
            .await;
        assert!(right.is_ok());
    }

    #[tokio::test]
    async fn password_and_rules_need_the_unlocked_mode_or_an_administrator() {
        let folder = tempfile::tempdir().unwrap();
        let (administration, logger) = protected_mode(&folder).await;
        let set = administration
            .set_password(&logger, &user(), password("another one"))
            .await;
        assert_eq!(code(set), FaultCode::Protected);
        assert_eq!(
            code(administration.remove_password(&logger, &user())),
            FaultCode::Protected
        );
        assert_eq!(
            code(administration.save_rules(&logger, &user(), rules(&[]), None)),
            FaultCode::Protected
        );
        // Elevated alone does not change the rules, but resets the password.
        let administrator = caller("S-9", 1, true);
        assert_eq!(
            code(administration.save_rules(&logger, &administrator, rules(&[]), None)),
            FaultCode::Protected
        );
        let view = administration
            .set_password(&logger, &administrator, password("another one"))
            .await
            .unwrap();
        assert_eq!(view.state, AdministrationState::Unlocked);
        assert_eq!(view.rules, rules(&["activate"]));
        let old = administration
            .unlock(&logger, &user(), password("correct horse"))
            .await;
        assert_eq!(code(old), FaultCode::Protected);

        let view = administration
            .remove_password(&logger, &administrator)
            .unwrap();
        assert_eq!(view.state, AdministrationState::Off);
        assert!(!folder.path().join(FILE_NAME).exists());
        assert_eq!(administration.check(&user(), Protection::Activate), Ok(()));
    }

    #[tokio::test]
    async fn a_new_password_locks_everybody_else() {
        let folder = tempfile::tempdir().unwrap();
        let (administration, logger) = protected_mode(&folder).await;
        let other = caller("S-2", 2, false);
        for caller in [&user(), &other] {
            administration
                .unlock(&logger, caller, password("correct horse"))
                .await
                .unwrap();
        }
        administration
            .set_password(&logger, &user(), password("another one"))
            .await
            .unwrap();
        assert_eq!(administration.check(&user(), Protection::Activate), Ok(()));
        assert_eq!(
            code(administration.check(&other, Protection::Activate)),
            FaultCode::Protected
        );
    }

    #[tokio::test]
    async fn password_and_rules_outlast_the_service_but_not_the_unlocking() {
        let folder = tempfile::tempdir().unwrap();
        let (administration, logger) = protected_mode(&folder).await;
        administration
            .unlock(&logger, &user(), password("correct horse"))
            .await
            .unwrap();
        let (administration, logger) = open(&folder);
        let view = administration.view(&user()).unwrap();
        assert_eq!(view.state, AdministrationState::Locked);
        assert_eq!(view.rules, rules(&["activate"]));
        let unlocked = administration
            .unlock(&logger, &user(), password("correct horse"))
            .await;
        assert!(unlocked.is_ok());
    }

    #[tokio::test]
    async fn a_damaged_file_protects_everything_until_an_administrator_resets_it() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join(FILE_NAME), "{}").unwrap();
        let (administration, logger) = open(&folder);
        assert!(matches!(
            administration.view(&user()).unwrap().state,
            AdministrationState::Damaged { .. }
        ));
        for protection in Protection::ALL {
            assert_eq!(
                code(administration.check(&user(), protection)),
                FaultCode::Protected
            );
        }
        let unlock = administration
            .unlock(&logger, &user(), password("correct horse"))
            .await;
        assert_eq!(code(unlock), FaultCode::Unavailable);
        assert_eq!(
            code(administration.remove_password(&logger, &user())),
            FaultCode::Protected
        );
        let view = administration
            .remove_password(&logger, &caller("S-9", 1, true))
            .unwrap();
        assert_eq!(view.state, AdministrationState::Off);
    }

    #[tokio::test]
    async fn short_passwords_and_unknown_rules_are_refused() {
        let folder = tempfile::tempdir().unwrap();
        let (administration, logger) = open(&folder);
        let short = administration
            .set_password(&logger, &user(), password("short"))
            .await;
        assert_eq!(code(short), FaultCode::InvalidArguments);
        administration
            .set_password(&logger, &user(), password("correct horse"))
            .await
            .unwrap();
        assert_eq!(
            code(administration.save_rules(&logger, &user(), rules(&["fly"]), None)),
            FaultCode::InvalidArguments
        );
    }

    #[tokio::test]
    async fn without_data_folder_no_password_is_set() {
        let logger = Logger::new(false);
        let administration = Administration::open(None, &logger);
        let set = administration
            .set_password(&logger, &user(), password("correct horse"))
            .await;
        assert_eq!(code(set), FaultCode::Unavailable);
        assert_eq!(
            administration.view(&user()).unwrap().state,
            AdministrationState::Off
        );
    }
}
