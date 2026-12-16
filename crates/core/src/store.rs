// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Profile store: loads the profile file, saves every change at once and
//! keeps backups.
//!
//! - Writing is atomic: the content goes to a temporary file in the same
//!   folder, is flushed to disk and then replaces the profile file.
//! - Before a save, the current file is copied to the backup folder if the
//!   newest backup is at least [`StoreOptions::backup_interval`] old. Only the
//!   newest [`StoreOptions::backup_count`] of these backups are kept.
//! - A file with an older schema version is backed up, migrated and written
//!   back when it is loaded. These backups are never deleted.
//! - Changes are only possible after a successful [`ProfileStore::load`], so
//!   a file that could not be read is never overwritten.
//! - An encrypted file stays encrypted on every save, its backups as well.
//!   [`ProfileStore::set_encrypted`] switches both.
//! - The copy of the central profiles ([`crate::central`]) is a file of its
//!   own, encrypted like the profile file.
//!
//! Only the service uses the store. The folder comes from the platform layer
//! (`netmorph_platform::data_dir`).

use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use crate::cipher::{self, Cipher, NoCipher};
use crate::format::{Format, FormatError};
use crate::profile::ProfileDocument;
use crate::timestamp;

/// Name of the profile file.
pub const FILE_NAME: &str = "profiles.json";

/// Name of the file with the copy of the central profiles.
pub const CENTRAL_FILE_NAME: &str = "central.json";

/// Name of the backup folder below the store folder.
pub const BACKUP_DIR_NAME: &str = "backup";

const FILE_STEM: &str = "profiles";
const TEMP_SUFFIX: &str = ".tmp";

/// Source of the current time, replaceable in tests.
pub trait Clock: fmt::Debug + Send + Sync {
    /// The current time.
    fn now(&self) -> SystemTime;
}

/// The system clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> SystemTime {
        SystemTime::now()
    }
}

/// Where the store keeps its files and how it rotates backups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreOptions {
    /// Folder of the profile file. Under Windows `%ProgramData%\netmorph`.
    pub dir: PathBuf,
    /// Least age of the newest backup before a save makes another one.
    pub backup_interval: Duration,
    /// Number of rotating backups kept. 0 turns them off.
    pub backup_count: usize,
}

impl StoreOptions {
    /// Default interval between rotating backups: one day.
    pub const DEFAULT_BACKUP_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

    /// Default number of rotating backups.
    pub const DEFAULT_BACKUP_COUNT: usize = 14;

    /// Options with the default backup rotation for the given folder.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            backup_interval: Self::DEFAULT_BACKUP_INTERVAL,
            backup_count: Self::DEFAULT_BACKUP_COUNT,
        }
    }
}

/// Why the store failed.
#[derive(Debug)]
pub enum StoreError {
    /// No successful [`ProfileStore::load`] yet, nothing is written.
    NotLoaded,
    /// Reading or writing a file failed.
    Io {
        /// File or folder concerned.
        path: PathBuf,
        /// The error of the operating system.
        source: io::Error,
    },
    /// The profile file cannot be read, or the changed document is invalid.
    Format {
        /// The profile file.
        path: PathBuf,
        /// What is wrong.
        source: FormatError,
    },
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotLoaded => f.write_str(
                "the profile file has not been loaded successfully and is not overwritten",
            ),
            Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Self::Format { path, source } => write!(f, "{}: {source}", path.display()),
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::NotLoaded => None,
            Self::Io { source, .. } => Some(source),
            Self::Format { source, .. } => Some(source),
        }
    }
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> StoreError + '_ {
    move |source| StoreError::Io {
        path: path.to_owned(),
        source,
    }
}

/// Writes to a temporary file next to `path`, flushes it to disk and renames
/// it over `path`.
fn replace_file(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let mut temp = path.as_os_str().to_owned();
    temp.push(TEMP_SUFFIX);
    let result = (|| {
        let mut file = fs::File::create(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)
    })();
    if let Err(error) = result {
        // The old file is unchanged; the temporary file is useless.
        let _ = fs::remove_file(&temp);
        return Err(io_error(path)(error));
    }
    Ok(())
}

/// Kind of a backup by its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BackupKind {
    /// `profiles-<yyyyMMddTHHmmssZ>.json`, at this time.
    Rotating(SystemTime),
    /// `profiles-<yyyyMMddTHHmmssZ>-schema<n>.json`, made before a
    /// migration.
    Migration,
}

impl BackupKind {
    /// The kind of the file with this name, `None` if the store did not
    /// make it.
    fn of(name: &str) -> Option<Self> {
        let stamp = name
            .strip_prefix(FILE_STEM)?
            .strip_prefix('-')?
            .strip_suffix(".json")?;
        match stamp.split_once("-schema") {
            None => timestamp::parse(stamp).map(Self::Rotating),
            Some((stamp, version)) => {
                timestamp::parse(stamp)?;
                version.parse::<u32>().ok().map(|_| Self::Migration)
            }
        }
    }
}

/// The profile file with the document loaded from it.
#[derive(Debug)]
pub struct ProfileStore {
    options: StoreOptions,
    format: Format,
    clock: Arc<dyn Clock>,
    cipher: Arc<dyn Cipher>,
    /// Whether the profile file is encrypted.
    encrypted: bool,
    document: Option<ProfileDocument>,
}

impl ProfileStore {
    /// Creates a store. Nothing is read before [`load`](Self::load).
    pub fn new(options: StoreOptions) -> Self {
        Self {
            options,
            format: Format::CURRENT,
            clock: Arc::new(SystemClock),
            cipher: Arc::new(NoCipher),
            encrypted: false,
            document: None,
        }
    }

    /// Replaces the clock used for backup names and rotation.
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// Sets what encrypts and decrypts the files. Without it, encrypted
    /// files cannot be read.
    pub fn with_cipher(mut self, cipher: Arc<dyn Cipher>) -> Self {
        self.cipher = cipher;
        self
    }

    /// Replaces the format, for tests of migrations.
    #[cfg(test)]
    pub(crate) fn with_format(mut self, format: Format) -> Self {
        self.format = format;
        self
    }

    /// Path of the profile file.
    pub fn file_path(&self) -> PathBuf {
        self.options.dir.join(FILE_NAME)
    }

    /// Path of the backup folder.
    pub fn backup_dir(&self) -> PathBuf {
        self.options.dir.join(BACKUP_DIR_NAME)
    }

    /// The loaded document, `None` before a successful [`load`](Self::load).
    pub fn document(&self) -> Option<&ProfileDocument> {
        self.document.as_ref()
    }

    /// Whether the profile file is encrypted.
    pub fn is_encrypted(&self) -> bool {
        self.encrypted
    }

    /// Loads the profile file. A missing file gives an empty document.
    ///
    /// A file with an older schema version is copied to
    /// `backup/profiles-<time>-schema<n>.json`, migrated and written back.
    /// If loading fails, the store holds no document and refuses changes.
    pub fn load(&mut self) -> Result<&ProfileDocument, StoreError> {
        self.document = None;
        self.encrypted = false;
        let path = self.file_path();
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(self.document.insert(ProfileDocument::default()));
            }
            Err(error) => return Err(io_error(&path)(error)),
        };
        let decrypted = cipher::open(&*self.cipher, &bytes).map_err(io_error(&path))?;
        self.encrypted = decrypted.is_some();
        let decoded = self
            .format
            .from_json(decrypted.as_deref().unwrap_or(&bytes))
            .map_err(|source| StoreError::Format {
                path: path.clone(),
                source,
            })?;

        if decoded.was_migrated(&self.format) {
            let stamp = timestamp::format(self.clock.now());
            let backup = self.backup_dir().join(format!(
                "{FILE_STEM}-{stamp}-schema{}.json",
                decoded.source_version
            ));
            self.create_backup_dir()?;
            fs::write(&backup, &bytes).map_err(io_error(&backup))?;
            self.write_document(&decoded.document, self.encrypted)?;
        }
        Ok(self.document.insert(decoded.document))
    }

    /// Changes the document and saves it at once.
    ///
    /// `change` works on a copy. Only if the result is valid and written does
    /// it replace the loaded document; otherwise the loaded document and the
    /// file stay as they were.
    pub fn update<R>(
        &mut self,
        change: impl FnOnce(&mut ProfileDocument) -> R,
    ) -> Result<R, StoreError> {
        let mut document = self.document.clone().ok_or(StoreError::NotLoaded)?;
        let result = change(&mut document);
        self.save(&document)?;
        self.document = Some(document);
        Ok(result)
    }

    /// Encrypts the profile file, its backups and the copy of the central
    /// profiles, or decrypts them. The profile file is written even if there
    /// are no profiles yet, because it holds the choice. On failure the
    /// profile file stays as it was.
    ///
    /// Encrypting starts with the other files, so that no readable one is left
    /// once the profile file is encrypted. Decrypting skips those that
    /// cannot be decrypted and returns their paths.
    pub fn set_encrypted(&mut self, encrypted: bool) -> Result<Vec<PathBuf>, StoreError> {
        let document = self.document.as_ref().ok_or(StoreError::NotLoaded)?;
        if encrypted == self.encrypted {
            return Ok(Vec::new());
        }
        let mut skipped = Vec::new();
        if encrypted {
            for path in self.copies()? {
                self.encrypt_copy(&path)?;
            }
            self.write_document(document, true)?;
        } else {
            self.write_document(document, false)?;
            self.encrypted = false;
            for path in self.copies()? {
                if self.decrypt_copy(&path).is_err() {
                    skipped.push(path);
                }
            }
        }
        self.encrypted = encrypted;
        Ok(skipped)
    }

    fn encrypt_copy(&self, path: &Path) -> Result<(), StoreError> {
        let bytes = fs::read(path).map_err(io_error(path))?;
        if cipher::is_encrypted(&bytes) {
            return Ok(());
        }
        let sealed = cipher::seal(&*self.cipher, &bytes).map_err(io_error(path))?;
        replace_file(path, &sealed)
    }

    fn decrypt_copy(&self, path: &Path) -> Result<(), StoreError> {
        let bytes = fs::read(path).map_err(io_error(path))?;
        match cipher::open(&*self.cipher, &bytes).map_err(io_error(path))? {
            Some(plain) => replace_file(path, &plain),
            None => Ok(()),
        }
    }

    /// Path of the copy of the central profiles.
    pub fn central_path(&self) -> PathBuf {
        self.options.dir.join(CENTRAL_FILE_NAME)
    }

    /// Reads the copy of the central profiles, `None` if there is none.
    pub fn read_central(&self) -> Result<Option<ProfileDocument>, StoreError> {
        let path = self.central_path();
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(io_error(&path)(error)),
        };
        let decrypted = cipher::open(&*self.cipher, &bytes).map_err(io_error(&path))?;
        match self
            .format
            .from_json(decrypted.as_deref().unwrap_or(&bytes))
        {
            Ok(decoded) => Ok(Some(decoded.document)),
            Err(source) => Err(StoreError::Format { path, source }),
        }
    }

    /// Writes the copy of the central profiles, or removes it for `None`.
    pub fn write_central(&self, document: Option<&ProfileDocument>) -> Result<(), StoreError> {
        let path = self.central_path();
        match document {
            Some(document) => {
                let bytes = self.encode(document, self.encrypted)?;
                fs::create_dir_all(&self.options.dir).map_err(io_error(&self.options.dir))?;
                replace_file(&path, &bytes)
            }
            None => match fs::remove_file(&path) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => {
                    Err(io_error(&path)(error))
                }
                _ => Ok(()),
            },
        }
    }

    /// The files encrypted together with the profile file: its backups and
    /// the copy of the central profiles.
    fn copies(&self) -> Result<Vec<PathBuf>, StoreError> {
        let mut paths: Vec<PathBuf> = self
            .own_backups()?
            .into_iter()
            .map(|(path, _)| path)
            .collect();
        let central = self.central_path();
        if central.exists() {
            paths.push(central);
        }
        Ok(paths)
    }

    /// Rotating backups, newest first. Backups before a migration are not
    /// listed.
    pub fn backups(&self) -> Result<Vec<PathBuf>, StoreError> {
        Ok(self
            .rotating_backups()?
            .into_iter()
            .map(|(path, _)| path)
            .collect())
    }

    fn save(&self, document: &ProfileDocument) -> Result<(), StoreError> {
        // Serialize first: an invalid document leaves everything untouched.
        let bytes = self.encode(document, self.encrypted)?;
        self.back_up_if_due()?;
        self.write(&bytes)
    }

    fn write_document(
        &self,
        document: &ProfileDocument,
        encrypted: bool,
    ) -> Result<(), StoreError> {
        self.write(&self.encode(document, encrypted)?)
    }

    /// The content of the profile file with this document.
    fn encode(&self, document: &ProfileDocument, encrypted: bool) -> Result<Vec<u8>, StoreError> {
        let text = self.serialize(document)?;
        if encrypted {
            cipher::seal(&*self.cipher, text.as_bytes()).map_err(io_error(&self.file_path()))
        } else {
            Ok(text.into_bytes())
        }
    }

    fn serialize(&self, document: &ProfileDocument) -> Result<String, StoreError> {
        self.format
            .to_json(document)
            .map_err(|source| StoreError::Format {
                path: self.file_path(),
                source,
            })
    }

    fn write(&self, bytes: &[u8]) -> Result<(), StoreError> {
        fs::create_dir_all(&self.options.dir).map_err(io_error(&self.options.dir))?;
        replace_file(&self.file_path(), bytes)
    }

    fn back_up_if_due(&self) -> Result<(), StoreError> {
        let path = self.file_path();
        if self.options.backup_count == 0 || !path.exists() {
            return Ok(());
        }
        let now = self.clock.now();
        let backups = self.rotating_backups()?;
        if let Some((_, newest)) = backups.first() {
            // A backup dated in the future (clock set back) does not block
            // new backups.
            let due = match now.duration_since(*newest) {
                Ok(age) => age >= self.options.backup_interval,
                Err(_) => true,
            };
            if !due {
                return Ok(());
            }
        }

        self.create_backup_dir()?;
        let backup = self
            .backup_dir()
            .join(format!("{FILE_STEM}-{}.json", timestamp::format(now)));
        fs::copy(&path, &backup).map_err(io_error(&backup))?;

        for (old, _) in self
            .rotating_backups()?
            .into_iter()
            .skip(self.options.backup_count)
        {
            fs::remove_file(&old).map_err(io_error(&old))?;
        }
        Ok(())
    }

    /// The rotating backups with their time, newest first.
    fn rotating_backups(&self) -> Result<Vec<(PathBuf, SystemTime)>, StoreError> {
        let mut backups: Vec<_> = self
            .own_backups()?
            .into_iter()
            .filter_map(|(path, kind)| match kind {
                BackupKind::Rotating(time) => Some((path, time)),
                BackupKind::Migration => None,
            })
            .collect();
        backups.sort_by_key(|(_, time)| std::cmp::Reverse(*time));
        Ok(backups)
    }

    /// The files in the backup folder the store made, in any order.
    fn own_backups(&self) -> Result<Vec<(PathBuf, BackupKind)>, StoreError> {
        let dir = self.backup_dir();
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(io_error(&dir)(error)),
        };
        let mut backups = Vec::new();
        for entry in entries {
            let entry = entry.map_err(io_error(&dir))?;
            if let Some(kind) = entry.file_name().to_str().and_then(BackupKind::of) {
                backups.push((entry.path(), kind));
            }
        }
        Ok(backups)
    }

    fn create_backup_dir(&self) -> Result<(), StoreError> {
        let dir = self.backup_dir();
        fs::create_dir_all(&dir).map_err(io_error(&dir))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::time::UNIX_EPOCH;

    use super::*;
    use crate::cipher::TestCipher;
    use crate::format::Migration;
    use crate::profile::Profile;

    /// Clock that only moves when told.
    #[derive(Debug)]
    struct TestClock(Mutex<SystemTime>);

    impl TestClock {
        fn at(seconds: u64) -> Arc<Self> {
            Arc::new(Self(Mutex::new(UNIX_EPOCH + Duration::from_secs(seconds))))
        }

        fn advance(&self, duration: Duration) {
            *self.0.lock().unwrap() += duration;
        }

        fn set(&self, seconds: u64) {
            *self.0.lock().unwrap() = UNIX_EPOCH + Duration::from_secs(seconds);
        }
    }

    impl Clock for TestClock {
        fn now(&self) -> SystemTime {
            *self.0.lock().unwrap()
        }
    }

    // 2026-12-05T11:37:00Z
    const START: u64 = 1_796_470_620;
    const HOUR: Duration = Duration::from_secs(3600);
    const DAY: Duration = Duration::from_secs(24 * 3600);

    fn store(dir: &Path, clock: &Arc<TestClock>) -> ProfileStore {
        ProfileStore::new(StoreOptions::new(dir)).with_clock(clock.clone())
    }

    fn add_profile(store: &mut ProfileStore, name: &str) {
        store
            .update(|document| document.profiles.push(Profile::new(name)))
            .unwrap();
    }

    fn names(document: &ProfileDocument) -> Vec<&str> {
        document.profiles.iter().map(|p| p.name.as_str()).collect()
    }

    fn file_names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = match fs::read_dir(dir) {
            Ok(entries) => entries
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect(),
            Err(_) => Vec::new(),
        };
        names.sort();
        names
    }

    #[test]
    fn missing_file_gives_empty_document_and_nothing_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let clock = TestClock::at(START);
        let mut store = store(dir.path(), &clock);
        assert_eq!(store.load().unwrap(), &ProfileDocument::default());
        assert!(file_names(dir.path()).is_empty());
    }

    #[test]
    fn the_copy_of_the_central_profiles_follows_the_encryption() {
        let dir = tempfile::tempdir().unwrap();
        let clock = TestClock::at(START);
        let mut store = store(dir.path(), &clock).with_cipher(Arc::new(TestCipher(1)));
        store.load().unwrap();
        assert_eq!(store.read_central().unwrap(), None);
        store.write_central(None).unwrap();

        let document = ProfileDocument {
            profiles: vec![Profile::new("Line 1")],
            ..ProfileDocument::default()
        };
        let is_encrypted =
            |store: &ProfileStore| cipher::is_encrypted(&fs::read(store.central_path()).unwrap());
        store.write_central(Some(&document)).unwrap();
        assert!(!is_encrypted(&store));
        store.set_encrypted(true).unwrap();
        assert!(is_encrypted(&store));
        assert_eq!(store.read_central().unwrap().as_ref(), Some(&document));
        store.write_central(Some(&document)).unwrap();
        assert!(is_encrypted(&store));
        assert!(store.set_encrypted(false).unwrap().is_empty());
        assert!(!is_encrypted(&store));

        store.write_central(None).unwrap();
        assert_eq!(file_names(dir.path()), [FILE_NAME]);
        fs::write(store.central_path(), "{}").unwrap();
        assert!(store.read_central().is_err());
    }

    #[test]
    fn every_change_is_saved_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let clock = TestClock::at(START);
        let mut store = store(dir.path(), &clock);
        store.load().unwrap();
        add_profile(&mut store, "Machine 1");

        let mut other = ProfileStore::new(StoreOptions::new(dir.path()));
        assert_eq!(names(other.load().unwrap()), ["Machine 1"]);
        assert_eq!(file_names(dir.path()), [FILE_NAME]);
    }

    #[test]
    fn folder_is_created_on_first_save() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("netmorph");
        let clock = TestClock::at(START);
        let mut store = store(&nested, &clock);
        store.load().unwrap();
        add_profile(&mut store, "Machine 1");
        assert!(nested.join(FILE_NAME).is_file());
    }

    #[test]
    fn update_returns_result_of_change() {
        let dir = tempfile::tempdir().unwrap();
        let clock = TestClock::at(START);
        let mut store = store(dir.path(), &clock);
        store.load().unwrap();
        let id = store
            .update(|document| {
                let profile = Profile::new("Machine 1");
                let id = profile.id;
                document.profiles.push(profile);
                id
            })
            .unwrap();
        assert_eq!(store.document().unwrap().profiles[0].id, id);
    }

    #[test]
    fn changes_are_refused_before_load() {
        let dir = tempfile::tempdir().unwrap();
        let clock = TestClock::at(START);
        let mut store = store(dir.path(), &clock);
        assert!(store.document().is_none());
        assert!(matches!(
            store.update(|document| document.profiles.push(Profile::new("x"))),
            Err(StoreError::NotLoaded)
        ));
        assert!(file_names(dir.path()).is_empty());
    }

    #[test]
    fn unreadable_file_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        fs::write(&path, "{ not json").unwrap();
        let clock = TestClock::at(START);
        let mut store = store(dir.path(), &clock);

        assert!(matches!(store.load(), Err(StoreError::Format { .. })));
        assert!(matches!(
            store.update(|document| document.profiles.push(Profile::new("x"))),
            Err(StoreError::NotLoaded)
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), "{ not json");
    }

    #[test]
    fn failed_reload_blocks_changes_again() {
        let dir = tempfile::tempdir().unwrap();
        let clock = TestClock::at(START);
        let mut store = store(dir.path(), &clock);
        store.load().unwrap();
        add_profile(&mut store, "Machine 1");
        fs::write(dir.path().join(FILE_NAME), "[]").unwrap();

        assert!(store.load().is_err());
        assert!(store.document().is_none());
        assert!(matches!(store.update(|_| ()), Err(StoreError::NotLoaded)));
    }

    #[test]
    fn invalid_change_leaves_document_and_file_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let clock = TestClock::at(START);
        let mut store = store(dir.path(), &clock);
        store.load().unwrap();
        add_profile(&mut store, "Machine 1");
        let before = fs::read(dir.path().join(FILE_NAME)).unwrap();

        let result = store.update(|document| {
            let copy = document.profiles[0].clone();
            document.profiles.push(copy);
        });
        assert!(matches!(result, Err(StoreError::Format { .. })));
        assert_eq!(names(store.document().unwrap()), ["Machine 1"]);
        assert_eq!(fs::read(dir.path().join(FILE_NAME)).unwrap(), before);
    }

    #[test]
    fn failed_write_keeps_old_file_and_removes_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let clock = TestClock::at(START);
        let mut store = store(dir.path(), &clock);
        store.load().unwrap();
        add_profile(&mut store, "Machine 1");
        let before = fs::read(dir.path().join(FILE_NAME)).unwrap();

        // A folder in place of the temporary file makes the write fail.
        let temp = dir.path().join(format!("{FILE_NAME}{TEMP_SUFFIX}"));
        fs::create_dir(&temp).unwrap();
        assert!(matches!(
            store.update(|document| document.profiles.push(Profile::new("x"))),
            Err(StoreError::Io { .. })
        ));
        assert_eq!(names(store.document().unwrap()), ["Machine 1"]);
        assert_eq!(fs::read(dir.path().join(FILE_NAME)).unwrap(), before);

        // Once the obstacle is gone, saving works again.
        fs::remove_dir(&temp).unwrap();
        add_profile(&mut store, "Machine 2");
        assert_eq!(file_names(dir.path()), [BACKUP_DIR_NAME, FILE_NAME]);
    }

    #[test]
    fn stale_temporary_file_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join(format!("{FILE_NAME}{TEMP_SUFFIX}")),
            "garbage",
        )
        .unwrap();
        let clock = TestClock::at(START);
        let mut store = store(dir.path(), &clock);
        store.load().unwrap();
        add_profile(&mut store, "Machine 1");
        assert_eq!(file_names(dir.path()), [FILE_NAME]);
    }

    #[test]
    fn first_change_of_a_day_backs_up_the_previous_state() {
        let dir = tempfile::tempdir().unwrap();
        let clock = TestClock::at(START);
        let mut store = store(dir.path(), &clock);
        store.load().unwrap();
        // No file yet, so no backup.
        add_profile(&mut store, "Machine 1");
        assert!(store.backups().unwrap().is_empty());

        clock.advance(HOUR);
        add_profile(&mut store, "Machine 2");
        clock.advance(HOUR);
        add_profile(&mut store, "Machine 3");

        let backups = store.backups().unwrap();
        assert_eq!(backups.len(), 1);
        assert!(backups[0].ends_with("profiles-20261205T123700Z.json"));
        let text = fs::read(&backups[0]).unwrap();
        let document = Format::CURRENT.from_json(&text).unwrap().document;
        assert_eq!(names(&document), ["Machine 1"]);

        // A day after the last backup the next one is due.
        clock.advance(DAY);
        add_profile(&mut store, "Machine 4");
        assert_eq!(store.backups().unwrap().len(), 2);
    }

    #[test]
    fn only_the_newest_backups_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let clock = TestClock::at(START);
        let mut options = StoreOptions::new(dir.path());
        options.backup_count = 3;
        let mut store = ProfileStore::new(options).with_clock(clock.clone());
        store.load().unwrap();
        for day in 0..6 {
            add_profile(&mut store, &format!("Day {day}"));
            clock.advance(DAY);
        }

        let names: Vec<String> = store
            .backups()
            .unwrap()
            .iter()
            .map(|path| path.file_name().unwrap().to_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            names,
            [
                "profiles-20261210T113700Z.json",
                "profiles-20261209T113700Z.json",
                "profiles-20261208T113700Z.json",
            ]
        );
    }

    #[test]
    fn backup_count_zero_turns_backups_off() {
        let dir = tempfile::tempdir().unwrap();
        let clock = TestClock::at(START);
        let mut options = StoreOptions::new(dir.path());
        options.backup_count = 0;
        let mut store = ProfileStore::new(options).with_clock(clock.clone());
        store.load().unwrap();
        add_profile(&mut store, "a");
        clock.advance(DAY);
        add_profile(&mut store, "b");
        assert!(!store.backup_dir().exists());
    }

    #[test]
    fn backup_dated_in_the_future_does_not_block_backups() {
        let dir = tempfile::tempdir().unwrap();
        let clock = TestClock::at(START);
        let mut store = store(dir.path(), &clock);
        store.load().unwrap();
        add_profile(&mut store, "a");
        clock.advance(DAY);
        add_profile(&mut store, "b");
        assert_eq!(store.backups().unwrap().len(), 1);

        // Clock set back by a year.
        clock.set(START - 365 * 24 * 3600);
        add_profile(&mut store, "c");
        assert_eq!(store.backups().unwrap().len(), 2);
    }

    #[test]
    fn other_files_in_backup_folder_are_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let backup_dir = dir.path().join(BACKUP_DIR_NAME);
        fs::create_dir_all(&backup_dir).unwrap();
        for name in [
            "profiles-20200101T000000Z-schema1.json",
            "profiles-20200101T000000Z-replaced.json",
            "notes.txt",
        ] {
            fs::write(backup_dir.join(name), "x").unwrap();
        }
        let clock = TestClock::at(START);
        let mut options = StoreOptions::new(dir.path());
        options.backup_count = 1;
        let mut store = ProfileStore::new(options).with_clock(clock.clone());
        store.load().unwrap();
        for _ in 0..3 {
            add_profile(&mut store, "p");
            clock.advance(DAY);
        }
        assert_eq!(
            file_names(&backup_dir),
            [
                "notes.txt",
                "profiles-20200101T000000Z-replaced.json",
                "profiles-20200101T000000Z-schema1.json",
                "profiles-20261207T113700Z.json",
            ]
        );
    }

    fn add_note(root: &mut serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
        if let Some(serde_json::Value::Array(profiles)) = root.get_mut("profiles") {
            for profile in profiles {
                profile
                    .as_object_mut()
                    .ok_or("profile is no object")?
                    .insert("note".to_owned(), "migrated".into());
            }
        }
        Ok(())
    }

    const NEXT_FORMAT: Format = Format::new(
        crate::format::SCHEMA_VERSION + 1,
        &[Migration {
            from: crate::format::SCHEMA_VERSION,
            apply: add_note,
        }],
    );

    #[test]
    fn older_file_is_backed_up_migrated_and_written_back() {
        let dir = tempfile::tempdir().unwrap();
        let clock = TestClock::at(START);
        let mut old = store(dir.path(), &clock);
        old.load().unwrap();
        add_profile(&mut old, "Machine 1");
        let old_text = fs::read(dir.path().join(FILE_NAME)).unwrap();

        let mut store = store(dir.path(), &clock).with_format(NEXT_FORMAT);
        let document = store.load().unwrap();
        assert_eq!(document.profiles[0].note.as_deref(), Some("migrated"));

        let backup = dir.path().join(BACKUP_DIR_NAME).join(format!(
            "profiles-20261205T113700Z-schema{}.json",
            crate::format::SCHEMA_VERSION
        ));
        assert_eq!(fs::read(&backup).unwrap(), old_text);
        let written = fs::read(dir.path().join(FILE_NAME)).unwrap();
        let decoded = NEXT_FORMAT.from_json(&written).unwrap();
        assert!(!decoded.was_migrated(&NEXT_FORMAT));
        assert_eq!(decoded.document, *store.document().unwrap());
        // The migration backup is not a rotating backup.
        assert!(store.backups().unwrap().is_empty());
    }

    #[test]
    fn file_of_newer_program_is_not_touched() {
        let dir = tempfile::tempdir().unwrap();
        let clock = TestClock::at(START);
        let mut newer = store(dir.path(), &clock).with_format(NEXT_FORMAT);
        newer.load().unwrap();
        add_profile(&mut newer, "Machine 1");
        let text = fs::read(dir.path().join(FILE_NAME)).unwrap();

        let mut store = store(dir.path(), &clock);
        assert!(matches!(
            store.load(),
            Err(StoreError::Format {
                source: FormatError::NewerSchemaVersion { .. },
                ..
            })
        ));
        assert_eq!(fs::read(dir.path().join(FILE_NAME)).unwrap(), text);
        assert_eq!(file_names(dir.path()), [FILE_NAME]);
    }

    fn encrypting_store(dir: &Path, clock: &Arc<TestClock>, key: u8) -> ProfileStore {
        store(dir, clock).with_cipher(Arc::new(TestCipher(key)))
    }

    /// Whether the profile file and every file of the backup folder are
    /// encrypted.
    fn all_encrypted(dir: &Path) -> Vec<bool> {
        let backups = dir.join(BACKUP_DIR_NAME);
        std::iter::once(dir.join(FILE_NAME))
            .chain(
                file_names(&backups)
                    .into_iter()
                    .map(|name| backups.join(name)),
            )
            .map(|path| cipher::is_encrypted(&fs::read(path).unwrap()))
            .collect()
    }

    #[test]
    fn encryption_covers_file_and_backups_and_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let clock = TestClock::at(START);
        let mut first = encrypting_store(dir.path(), &clock, 1);
        first.load().unwrap();
        add_profile(&mut first, "a");
        clock.advance(DAY);
        add_profile(&mut first, "b");
        let migration = dir
            .path()
            .join(BACKUP_DIR_NAME)
            .join("profiles-20200101T000000Z-schema1.json");
        fs::write(&migration, "old").unwrap();
        assert_eq!(all_encrypted(dir.path()), [false; 3]);

        assert!(first.set_encrypted(true).unwrap().is_empty());
        assert!(first.is_encrypted());
        assert_eq!(all_encrypted(dir.path()), [true; 3]);
        assert_eq!(file_names(dir.path()), [BACKUP_DIR_NAME, FILE_NAME]);

        // The next start learns it from the file; saving and the next
        // backup keep it.
        let mut second = encrypting_store(dir.path(), &clock, 1);
        assert_eq!(names(second.load().unwrap()), ["a", "b"]);
        assert!(second.is_encrypted());
        clock.advance(DAY);
        add_profile(&mut second, "c");
        assert_eq!(all_encrypted(dir.path()), [true; 4]);

        assert!(second.set_encrypted(false).unwrap().is_empty());
        assert!(!second.is_encrypted());
        assert_eq!(all_encrypted(dir.path()), [false; 4]);
        assert_eq!(fs::read_to_string(&migration).unwrap(), "old");
        let mut third = store(dir.path(), &clock);
        assert_eq!(names(third.load().unwrap()), ["a", "b", "c"]);
        assert!(!third.is_encrypted());
    }

    #[test]
    fn encryption_without_profiles_is_remembered() {
        let dir = tempfile::tempdir().unwrap();
        let clock = TestClock::at(START);
        let mut first = encrypting_store(dir.path(), &clock, 1);
        assert!(matches!(
            first.set_encrypted(true),
            Err(StoreError::NotLoaded)
        ));
        first.load().unwrap();
        first.set_encrypted(true).unwrap();
        let mut second = encrypting_store(dir.path(), &clock, 1);
        second.load().unwrap();
        assert!(second.is_encrypted());
    }

    #[test]
    fn a_failed_encryption_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let clock = TestClock::at(START);
        let mut store = store(dir.path(), &clock);
        store.load().unwrap();
        add_profile(&mut store, "a");
        let before = fs::read(dir.path().join(FILE_NAME)).unwrap();
        // Without a cipher.
        assert!(store.set_encrypted(true).is_err());
        assert!(!store.is_encrypted());
        assert_eq!(fs::read(dir.path().join(FILE_NAME)).unwrap(), before);
        add_profile(&mut store, "b");
    }

    #[test]
    fn a_file_encrypted_elsewhere_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let clock = TestClock::at(START);
        let mut other = encrypting_store(dir.path(), &clock, 2);
        other.load().unwrap();
        add_profile(&mut other, "a");
        other.set_encrypted(true).unwrap();
        let before = fs::read(dir.path().join(FILE_NAME)).unwrap();

        let mut store = encrypting_store(dir.path(), &clock, 1);
        let error = store.load().unwrap_err();
        assert!(error.to_string().contains("cannot be decrypted"), "{error}");
        assert!(matches!(store.update(|_| ()), Err(StoreError::NotLoaded)));
        assert!(matches!(
            store.set_encrypted(false),
            Err(StoreError::NotLoaded)
        ));
        assert_eq!(fs::read(dir.path().join(FILE_NAME)).unwrap(), before);
    }

    #[test]
    fn decryption_leaves_out_foreign_backups() {
        let dir = tempfile::tempdir().unwrap();
        let clock = TestClock::at(START);
        let mut store = encrypting_store(dir.path(), &clock, 1);
        store.load().unwrap();
        store.set_encrypted(true).unwrap();
        let foreign = dir
            .path()
            .join(BACKUP_DIR_NAME)
            .join("profiles-20200101T000000Z.json");
        fs::create_dir_all(foreign.parent().unwrap()).unwrap();
        let content = cipher::seal(&TestCipher(2), b"{}").unwrap();
        fs::write(&foreign, &content).unwrap();

        assert_eq!(
            store.set_encrypted(false).unwrap(),
            std::slice::from_ref(&foreign)
        );
        assert!(!store.is_encrypted());
        assert_eq!(fs::read(&foreign).unwrap(), content);
    }

    #[test]
    fn an_encrypted_file_stays_encrypted_when_migrated() {
        let dir = tempfile::tempdir().unwrap();
        let clock = TestClock::at(START);
        let mut old = encrypting_store(dir.path(), &clock, 1);
        old.load().unwrap();
        add_profile(&mut old, "a");
        old.set_encrypted(true).unwrap();

        let mut store = encrypting_store(dir.path(), &clock, 1).with_format(NEXT_FORMAT);
        let document = store.load().unwrap();
        assert_eq!(document.profiles[0].note.as_deref(), Some("migrated"));
        assert_eq!(all_encrypted(dir.path()), [true; 2]);
    }
}
