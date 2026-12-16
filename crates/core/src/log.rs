// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Structured log in JSON Lines files.
//!
//! - [`Logger`] takes entries without ever blocking. Until [`Logger::open`]
//!   it keeps up to [`BUFFER_ENTRIES`] in memory, so that the service can log
//!   before its data folder is secured. After that a background thread writes
//!   them through a bounded queue. Entries that do not fit are counted and
//!   reported in the next entry written.
//! - Files are named `<prefix>-<yyyyMMdd>.jsonl` after the UTC date of their
//!   entries. From [`LogOptions::max_file_bytes`] on, further parts follow as
//!   `<prefix>-<yyyyMMdd>-<n>.jsonl`. Only the newest
//!   [`LogOptions::max_files`] files are kept.
//! - [`read`] returns the newest entries that match a [`LogQuery`], oldest
//!   first.
//!
//! Design: docs/architecture.md#activation-sequence.

use std::collections::VecDeque;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::SystemTime;

use netmorph_i18n::tr;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::activation::ActivationId;
use crate::timestamp;

/// Entries kept in memory until the log is opened.
pub const BUFFER_ENTRIES: usize = 1000;

/// Entries waiting for the writer thread at most.
pub const QUEUE_ENTRIES: usize = 4096;

/// Most entries [`read`] returns.
pub const MAX_QUERY_ENTRIES: usize = 1000;

/// Name of the log folder below the data folder.
pub const LOG_DIR_NAME: &str = "logs";

const FILE_EXTENSION: &str = "jsonl";

/// Importance of an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// Details for troubleshooting.
    Debug,
    /// Normal operation.
    Info,
    /// Something unexpected that did not stop the operation.
    Warning,
    /// An operation failed.
    Error,
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(match self {
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        })
    }
}

/// One entry, one line in the file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogEntry {
    /// UTC time, `yyyy-MM-ddTHH:mm:ss.fffZ`.
    pub time: String,
    /// Importance.
    pub level: Level,
    /// Part of the program that wrote the entry, such as `activation`.
    pub category: String,
    /// Text of the entry.
    pub message: String,
    /// Activation the entry belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activation_id: Option<String>,
    /// Further values, such as the profile or the status of a step.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub fields: Map<String, Value>,
}

impl LogEntry {
    /// An entry with the current time.
    pub fn new(level: Level, category: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            time: timestamp::format_millis(SystemTime::now()),
            level,
            category: category.into(),
            message: message.into(),
            activation_id: None,
            fields: Map::new(),
        }
    }

    /// Marks the entry as part of an activation.
    #[must_use]
    pub fn activation(mut self, id: ActivationId) -> Self {
        self.activation_id = Some(id.to_string());
        self
    }

    /// Adds a value.
    #[must_use]
    pub fn field(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.fields.insert(key.into(), value.into());
        self
    }

    /// One line for a console: time, level, category, text and values.
    pub fn to_line(&self) -> String {
        let mut line = format!(
            "{} {:<7} {}: {}",
            self.time, self.level, self.category, self.message
        );
        if let Some(id) = &self.activation_id {
            line.push_str(&tr!("common.activation", id));
        }
        for (key, value) in &self.fields {
            match value {
                Value::String(text) => line.push_str(&format!(" {key}={text:?}")),
                other => line.push_str(&format!(" {key}={other}")),
            }
        }
        line
    }

    /// UTC date of the entry as `yyyyMMdd`, if its time is valid.
    fn date(&self) -> Option<String> {
        timestamp::parse_millis(&self.time).map(timestamp::format_date)
    }
}

/// Where and how the log files are kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogOptions {
    /// Folder of the files. In the service `%ProgramData%\netmorph\logs`.
    pub dir: PathBuf,
    /// Start of every file name, such as `service`.
    pub prefix: String,
    /// Size from which a new part starts. Default 10 MiB.
    pub max_file_bytes: u64,
    /// Files kept, the newest. Default 30.
    pub max_files: usize,
}

impl LogOptions {
    /// Options with the default sizes.
    pub fn new(dir: impl Into<PathBuf>, prefix: impl Into<String>) -> Self {
        Self {
            dir: dir.into(),
            prefix: prefix.into(),
            max_file_bytes: 10 << 20,
            max_files: 30,
        }
    }
}

/// Takes log entries and writes them in the background.
///
/// Clones share the same log. Logging never blocks and never fails; entries
/// that cannot be written are lost and counted.
#[derive(Debug, Clone)]
pub struct Logger(Arc<Shared>);

#[derive(Debug)]
struct Shared {
    state: Mutex<State>,
    options: Mutex<Option<LogOptions>>,
    echo: bool,
    lost: Arc<AtomicU64>,
}

#[derive(Debug)]
enum State {
    Buffer(VecDeque<LogEntry>),
    Open {
        sender: SyncSender<LogEntry>,
        writer: JoinHandle<()>,
    },
    Closed,
}

impl Logger {
    /// A logger that buffers entries until [`Logger::open`]. With `echo`
    /// every entry also goes to stderr as one line.
    pub fn new(echo: bool) -> Self {
        Self(Arc::new(Shared {
            state: Mutex::new(State::Buffer(VecDeque::new())),
            options: Mutex::new(None),
            echo,
            lost: Arc::new(AtomicU64::new(0)),
        }))
    }

    /// Starts writing to files, the buffered entries first.
    ///
    /// Creates the folder if needed. Fails if the logger is already open or
    /// closed, or if the folder cannot be created or the thread not started.
    pub fn open(&self, options: LogOptions) -> io::Result<()> {
        let mut state = self.lock();
        let State::Buffer(buffer) = &mut *state else {
            return Err(io::Error::other(tr!("log.the-log-is-already-open")));
        };
        fs::create_dir_all(&options.dir)?;
        let (sender, receiver) = mpsc::sync_channel(QUEUE_ENTRIES);
        let writer = std::thread::Builder::new()
            .name("netmorph-log".to_owned())
            .spawn({
                let options = options.clone();
                let lost = Arc::clone(&self.0.lost);
                move || write_loop(&receiver, &options, &lost)
            })?;
        for entry in buffer.drain(..) {
            if sender.try_send(entry).is_err() {
                self.0.lost.fetch_add(1, Ordering::Relaxed);
            }
        }
        *state = State::Open { sender, writer };
        *self
            .0
            .options
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(options);
        Ok(())
    }

    /// Where the files are, once the log was opened; also after
    /// [`Logger::close`], for reading.
    pub fn options(&self) -> Option<LogOptions> {
        self.0
            .options
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Takes an entry.
    pub fn log(&self, entry: LogEntry) {
        if self.0.echo {
            eprintln!("{}", entry.to_line());
        }
        let mut state = self.lock();
        let kept = match &mut *state {
            State::Buffer(buffer) if buffer.len() < BUFFER_ENTRIES => {
                buffer.push_back(entry);
                true
            }
            State::Buffer(_) | State::Closed => false,
            State::Open { sender, .. } => match sender.try_send(entry) {
                Ok(()) => true,
                Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => false,
            },
        };
        if !kept {
            self.0.lost.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Logs a text at level debug.
    pub fn debug(&self, category: &str, message: impl Into<String>) {
        self.log(LogEntry::new(Level::Debug, category, message));
    }

    /// Logs a text at level info.
    pub fn info(&self, category: &str, message: impl Into<String>) {
        self.log(LogEntry::new(Level::Info, category, message));
    }

    /// Logs a text at level warning.
    pub fn warning(&self, category: &str, message: impl Into<String>) {
        self.log(LogEntry::new(Level::Warning, category, message));
    }

    /// Logs a text at level error.
    pub fn error(&self, category: &str, message: impl Into<String>) {
        self.log(LogEntry::new(Level::Error, category, message));
    }

    /// Writes the waiting entries and stops the writer. Later entries only go
    /// to stderr, if echoed.
    pub fn close(&self) {
        let state = std::mem::replace(&mut *self.lock(), State::Closed);
        if let State::Open { sender, writer, .. } = state {
            drop(sender);
            let _ = writer.join();
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Writes entries until all senders are gone; flushes whenever the queue is
/// empty.
fn write_loop(receiver: &Receiver<LogEntry>, options: &LogOptions, lost: &AtomicU64) {
    let mut writer = FileWriter::new(options);
    while let Ok(entry) = receiver.recv() {
        writer.write(entry, lost);
        while let Ok(entry) = receiver.try_recv() {
            writer.write(entry, lost);
        }
        writer.flush(lost);
    }
}

struct FileWriter<'a> {
    options: &'a LogOptions,
    current: Option<CurrentFile>,
}

struct CurrentFile {
    date: String,
    part: u32,
    size: u64,
    file: BufWriter<File>,
}

impl<'a> FileWriter<'a> {
    fn new(options: &'a LogOptions) -> Self {
        Self {
            options,
            current: None,
        }
    }

    fn write(&mut self, entry: LogEntry, lost: &AtomicU64) {
        let missing = lost.swap(0, Ordering::Relaxed);
        if missing > 0 {
            let notice = LogEntry {
                time: entry.time.clone(),
                ..LogEntry::new(
                    Level::Warning,
                    "log",
                    tr!("log.log-entries-were-lost", missing),
                )
            };
            self.write_line(&notice, lost);
        }
        self.write_line(&entry, lost);
    }

    fn write_line(&mut self, entry: &LogEntry, lost: &AtomicU64) {
        let mut line = serde_json::to_string(entry).expect("log entries always serialize");
        line.push('\n');
        let date = entry
            .date()
            .unwrap_or_else(|| timestamp::format_date(SystemTime::now()));
        let result = self.file_for(&date).and_then(|current| {
            current.file.write_all(line.as_bytes())?;
            current.size += line.len() as u64;
            Ok(())
        });
        if result.is_err() {
            self.current = None;
            lost.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn flush(&mut self, lost: &AtomicU64) {
        if let Some(current) = &mut self.current
            && current.file.flush().is_err()
        {
            self.current = None;
            lost.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// The file for entries of `date`; starts a new part when the current one
    /// is full or the date changed.
    fn file_for(&mut self, date: &str) -> io::Result<&mut CurrentFile> {
        let needs_new = match &self.current {
            Some(current) => current.date != date || current.size >= self.options.max_file_bytes,
            None => true,
        };
        if needs_new {
            let part = match self.current.take() {
                Some(current) if current.date == date => {
                    let mut file = current.file;
                    file.flush()?;
                    current.part + 1
                }
                Some(mut current) => {
                    current.file.flush()?;
                    self.last_part(date)
                }
                None => self.last_part(date),
            };
            let path = self
                .options
                .dir
                .join(file_name(&self.options.prefix, date, part));
            let file = OpenOptions::new().create(true).append(true).open(&path)?;
            let size = file.metadata()?.len();
            let mut current = CurrentFile {
                date: date.to_owned(),
                part,
                size,
                file: BufWriter::new(file),
            };
            if current.size >= self.options.max_file_bytes {
                // A full part from before a restart: go on with the next one.
                current.part += 1;
                let path =
                    self.options
                        .dir
                        .join(file_name(&self.options.prefix, date, current.part));
                let file = OpenOptions::new().create(true).append(true).open(&path)?;
                current.size = file.metadata()?.len();
                current.file = BufWriter::new(file);
            }
            self.current = Some(current);
            prune(self.options);
        }
        Ok(self.current.as_mut().expect("set above"))
    }

    /// Highest existing part for `date`, 1 if there is none.
    fn last_part(&self, date: &str) -> u32 {
        list_files(&self.options.dir, &self.options.prefix)
            .unwrap_or_default()
            .into_iter()
            .filter(|file| file.date == date)
            .map(|file| file.part)
            .max()
            .unwrap_or(1)
    }
}

/// A log file found in the folder.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LogFile {
    date: String,
    part: u32,
    path: PathBuf,
}

fn file_name(prefix: &str, date: &str, part: u32) -> String {
    if part <= 1 {
        format!("{prefix}-{date}.{FILE_EXTENSION}")
    } else {
        format!("{prefix}-{date}-{part}.{FILE_EXTENSION}")
    }
}

/// Date and part of a file name of this log, `None` for other files.
fn parse_file_name(prefix: &str, name: &str) -> Option<(String, u32)> {
    let rest = name
        .strip_prefix(prefix)?
        .strip_prefix('-')?
        .strip_suffix(FILE_EXTENSION)?
        .strip_suffix('.')?;
    let (date, part) = match rest.split_once('-') {
        Some((date, part)) => {
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let part: u32 = part.parse().ok()?;
            if part < 2 {
                return None;
            }
            (date, part)
        }
        None => (rest, 1),
    };
    timestamp::parse(&format!("{date}T000000Z"))?;
    Some((date.to_owned(), part))
}

/// Files of this log, oldest first.
fn list_files(dir: &Path, prefix: &str) -> io::Result<Vec<LogFile>> {
    let mut files = Vec::new();
    for item in fs::read_dir(dir)? {
        let item = item?;
        if !item.file_type()?.is_file() {
            continue;
        }
        let name = item.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if let Some((date, part)) = parse_file_name(prefix, name) {
            files.push(LogFile {
                date,
                part,
                path: item.path(),
            });
        }
    }
    files.sort_by(|a, b| (&a.date, a.part).cmp(&(&b.date, b.part)));
    Ok(files)
}

/// Removes the oldest files beyond [`LogOptions::max_files`].
fn prune(options: &LogOptions) {
    let Ok(files) = list_files(&options.dir, &options.prefix) else {
        return;
    };
    let excess = files.len().saturating_sub(options.max_files.max(1));
    for file in &files[..excess] {
        let _ = fs::remove_file(&file.path);
    }
}

/// A time as written in the log, `yyyy-MM-ddTHH:mm:ss.fffZ`.
pub fn format_time(time: SystemTime) -> String {
    timestamp::format_millis(time)
}

/// Reads a time as written in the log, `yyyy-MM-ddTHH:mm:ss.fffZ`, also
/// without or with up to nine digits of fractions.
pub fn parse_time(text: &str) -> Option<SystemTime> {
    timestamp::parse_millis(text)
}

/// A time as written in the log for display, `yyyy-MM-dd HH:mm:ss`,
/// shifted from UTC by `utc_offset_minutes` (local time = UTC + offset).
/// `None` if the text is no log time.
pub fn display_time(text: &str, utc_offset_minutes: i32) -> Option<String> {
    let time = timestamp::parse_millis(text)?;
    let shift = std::time::Duration::from_secs(u64::from(utc_offset_minutes.unsigned_abs()) * 60);
    let local = if utc_offset_minutes >= 0 {
        time.checked_add(shift)?
    } else {
        time.checked_sub(shift)?
    };
    let text = timestamp::format_millis(local);
    Some(format!("{} {}", &text[..10], &text[11..19]))
}

/// Filter for [`read`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogQuery {
    /// Lowest level returned.
    pub min_level: Level,
    /// Only entries of this activation.
    pub activation_id: Option<String>,
    /// Only entries from this time on.
    pub since: Option<SystemTime>,
    /// Most entries returned, at most [`MAX_QUERY_ENTRIES`].
    pub limit: usize,
}

impl Default for LogQuery {
    fn default() -> Self {
        Self {
            min_level: Level::Debug,
            activation_id: None,
            since: None,
            limit: MAX_QUERY_ENTRIES,
        }
    }
}

impl LogQuery {
    fn matches(&self, entry: &LogEntry) -> bool {
        entry.level >= self.min_level
            && self
                .activation_id
                .as_ref()
                .is_none_or(|id| entry.activation_id.as_ref() == Some(id))
            && self.since.is_none_or(|since| {
                timestamp::parse_millis(&entry.time).is_some_and(|time| time >= since)
            })
    }
}

/// The newest entries that match the query, oldest first.
///
/// Lines that cannot be read, such as a line the writer has not finished, are
/// skipped. A missing folder gives no entries.
pub fn read(dir: &Path, prefix: &str, query: &LogQuery) -> io::Result<Vec<LogEntry>> {
    let limit = query.limit.min(MAX_QUERY_ENTRIES);
    let files = match list_files(dir, prefix) {
        Ok(files) => files,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let since_date = query.since.map(timestamp::format_date);
    let mut entries = Vec::new();
    for file in files.iter().rev() {
        if entries.len() >= limit {
            break;
        }
        if since_date.as_ref().is_some_and(|since| file.date < *since) {
            break;
        }
        let bytes = match fs::read(&file.path) {
            Ok(bytes) => bytes,
            // Removed by the writer in the meantime.
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        let text = String::from_utf8_lossy(&bytes);
        for line in text.lines().rev() {
            if entries.len() >= limit {
                break;
            }
            if let Ok(entry) = serde_json::from_str::<LogEntry>(line)
                && query.matches(&entry)
            {
                entries.push(entry);
            }
        }
    }
    entries.reverse();
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry_at(time: &str, level: Level, message: &str) -> LogEntry {
        LogEntry {
            time: time.to_owned(),
            ..LogEntry::new(level, "test", message)
        }
    }

    fn messages(entries: &[LogEntry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.message.as_str()).collect()
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|item| item.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn display_time_is_shifted_to_local_time() {
        assert_eq!(
            display_time("2026-12-05T23:37:00.042Z", 60).as_deref(),
            Some("2026-12-06 00:37:00")
        );
        assert_eq!(
            display_time("2026-12-05T00:10:00Z", -300).as_deref(),
            Some("2026-12-04 19:10:00")
        );
        assert_eq!(display_time("yesterday", 0), None);
    }

    #[test]
    fn entry_is_one_json_line() {
        let entry = entry_at("2026-12-05T11:37:00.042Z", Level::Info, "Step 1 succeeded")
            .activation(ActivationId::random())
            .field("status", "succeeded");
        let json = serde_json::to_string(&entry).unwrap();
        assert!(json.starts_with(
            r#"{"time":"2026-12-05T11:37:00.042Z","level":"info","category":"test","message":"Step 1 succeeded","activationId":""#
        ), "{json}");
        assert!(
            json.ends_with(r#""fields":{"status":"succeeded"}}"#),
            "{json}"
        );
        assert_eq!(serde_json::from_str::<LogEntry>(&json).unwrap(), entry);
        let plain = entry_at("2026-12-05T11:37:00.042Z", Level::Error, "x");
        assert_eq!(
            serde_json::to_string(&plain).unwrap(),
            r#"{"time":"2026-12-05T11:37:00.042Z","level":"error","category":"test","message":"x"}"#
        );
    }

    #[test]
    fn console_line_shows_values() {
        let entry = entry_at("2026-12-05T11:37:00.042Z", Level::Warning, "slow")
            .field("step", 2)
            .field("title", "IPv4 LAN");
        assert_eq!(
            entry.to_line(),
            r#"2026-12-05T11:37:00.042Z warning test: slow step=2 title="IPv4 LAN""#
        );
    }

    #[test]
    fn buffered_entries_are_written_on_open() {
        let dir = tempfile::tempdir().unwrap();
        let logger = Logger::new(false);
        logger.log(entry_at("2026-12-05T08:00:00.000Z", Level::Info, "early"));
        assert_eq!(logger.options(), None);
        let options = LogOptions::new(dir.path().join(LOG_DIR_NAME), "service");
        logger.open(options.clone()).unwrap();
        logger.log(entry_at("2026-12-05T08:00:01.000Z", Level::Info, "late"));
        logger.close();
        assert_eq!(logger.options(), Some(options.clone()));
        assert_eq!(names(&options.dir), ["service-20261205.jsonl"]);
        let entries = read(&options.dir, "service", &LogQuery::default()).unwrap();
        assert_eq!(messages(&entries), ["early", "late"]);
        assert!(logger.open(options).is_err());
    }

    #[test]
    fn files_follow_the_date_and_roll_over_by_size() {
        let dir = tempfile::tempdir().unwrap();
        let options = LogOptions {
            max_file_bytes: 150,
            ..LogOptions::new(dir.path(), "service")
        };
        let logger = Logger::new(false);
        logger.open(options.clone()).unwrap();
        for (index, time) in [
            "2026-12-04T23:59:59.000Z",
            "2026-12-05T00:00:00.000Z",
            "2026-12-05T00:00:01.000Z",
            "2026-12-05T00:00:02.000Z",
        ]
        .into_iter()
        .enumerate()
        {
            logger.log(entry_at(time, Level::Info, &format!("entry {index}")));
        }
        logger.close();
        // Each entry is about 100 bytes, so every part holds two.
        assert_eq!(
            names(dir.path()),
            [
                "service-20261204.jsonl",
                "service-20261205-2.jsonl",
                "service-20261205.jsonl",
            ]
        );
        let entries = read(dir.path(), "service", &LogQuery::default()).unwrap();
        assert_eq!(
            messages(&entries),
            ["entry 0", "entry 1", "entry 2", "entry 3"]
        );
    }

    #[test]
    fn writing_resumes_in_the_last_part_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let options = LogOptions::new(dir.path(), "service");
        fs::write(dir.path().join("service-20261205-3.jsonl"), "").unwrap();
        let logger = Logger::new(false);
        logger.open(options).unwrap();
        logger.log(entry_at("2026-12-05T10:00:00.000Z", Level::Info, "again"));
        logger.close();
        assert!(
            fs::read_to_string(dir.path().join("service-20261205-3.jsonl"))
                .unwrap()
                .contains("again")
        );
    }

    #[test]
    fn only_the_newest_files_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        for day in 1..=4 {
            fs::write(dir.path().join(format!("service-2026120{day}.jsonl")), "").unwrap();
        }
        fs::write(dir.path().join("other.txt"), "").unwrap();
        let options = LogOptions {
            max_files: 3,
            ..LogOptions::new(dir.path(), "service")
        };
        let logger = Logger::new(false);
        logger.open(options).unwrap();
        logger.log(entry_at("2026-12-05T10:00:00.000Z", Level::Info, "new"));
        logger.close();
        assert_eq!(
            names(dir.path()),
            [
                "other.txt",
                "service-20261203.jsonl",
                "service-20261204.jsonl",
                "service-20261205.jsonl",
            ]
        );
    }

    #[test]
    fn entries_beyond_the_buffer_are_lost_and_reported() {
        let dir = tempfile::tempdir().unwrap();
        let logger = Logger::new(false);
        for index in 0..BUFFER_ENTRIES + 2 {
            logger.log(entry_at(
                "2026-12-05T10:00:00.000Z",
                Level::Debug,
                &format!("entry {index}"),
            ));
        }
        logger.open(LogOptions::new(dir.path(), "service")).unwrap();
        logger.close();
        let entries = read(dir.path(), "service", &LogQuery::default()).unwrap();
        assert_eq!(entries.len(), BUFFER_ENTRIES.min(MAX_QUERY_ENTRIES));
        let notice = read(
            dir.path(),
            "service",
            &LogQuery {
                min_level: Level::Warning,
                ..LogQuery::default()
            },
        )
        .unwrap();
        assert_eq!(messages(&notice), ["2 log entries were lost"]);
    }

    #[test]
    fn query_filters_by_level_activation_time_and_limit() {
        let dir = tempfile::tempdir().unwrap();
        let id = ActivationId::random();
        let logger = Logger::new(false);
        logger.open(LogOptions::new(dir.path(), "service")).unwrap();
        logger.log(entry_at(
            "2026-12-04T10:00:00.000Z",
            Level::Error,
            "old error",
        ));
        logger.log(entry_at("2026-12-05T10:00:00.000Z", Level::Debug, "detail"));
        logger.log(entry_at("2026-12-05T10:00:01.000Z", Level::Info, "start").activation(id));
        logger.log(entry_at("2026-12-05T10:00:02.000Z", Level::Warning, "step").activation(id));
        logger.log(entry_at("2026-12-05T10:00:03.000Z", Level::Info, "other"));
        logger.close();

        let query = |query: LogQuery| {
            messages(&read(dir.path(), "service", &query).unwrap())
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            query(LogQuery {
                min_level: Level::Info,
                ..LogQuery::default()
            }),
            ["old error", "start", "step", "other"]
        );
        assert_eq!(
            query(LogQuery {
                activation_id: Some(id.to_string()),
                ..LogQuery::default()
            }),
            ["start", "step"]
        );
        assert_eq!(
            query(LogQuery {
                since: timestamp::parse_millis("2026-12-05T10:00:01.000Z"),
                ..LogQuery::default()
            }),
            ["start", "step", "other"]
        );
        assert_eq!(
            query(LogQuery {
                limit: 2,
                ..LogQuery::default()
            }),
            ["step", "other"]
        );
    }

    #[test]
    fn unreadable_lines_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let good =
            serde_json::to_string(&entry_at("2026-12-05T10:00:00.000Z", Level::Info, "good"))
                .unwrap();
        fs::write(
            dir.path().join("service-20261205.jsonl"),
            format!("garbage\n{good}\n{{\"time\":"),
        )
        .unwrap();
        let entries = read(dir.path(), "service", &LogQuery::default()).unwrap();
        assert_eq!(messages(&entries), ["good"]);
    }

    #[test]
    fn missing_folder_gives_no_entries() {
        let dir = tempfile::tempdir().unwrap();
        let entries = read(&dir.path().join("none"), "service", &LogQuery::default()).unwrap();
        assert!(entries.is_empty());
    }

    #[test]
    fn file_names_are_recognized() {
        assert_eq!(
            parse_file_name("service", "service-20261205.jsonl"),
            Some(("20261205".to_owned(), 1))
        );
        assert_eq!(
            parse_file_name("service", "service-20261205-12.jsonl"),
            Some(("20261205".to_owned(), 12))
        );
        for name in [
            "service-20261205-1.jsonl",
            "service-20261205-.jsonl",
            "service-20261305.jsonl",
            "service-20261205.json",
            "app-20261205.jsonl",
            "service-20261205-x.jsonl",
        ] {
            assert_eq!(parse_file_name("service", name), None, "{name}");
        }
        assert_eq!(
            file_name("service", "20261205", 1),
            "service-20261205.jsonl"
        );
        assert_eq!(
            file_name("service", "20261205", 2),
            "service-20261205-2.jsonl"
        );
    }
}
