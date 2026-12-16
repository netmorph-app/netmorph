// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Fields of the scripts and programs of a tab under "Further settings":
//! the script before and after the changes, programs to stop and programs
//! to start, each with its delay. Part of
//! [`TcpipForm`](crate::tcpip_form::TcpipForm). Design:
//! `docs/workplace.md#scripts-and-programs`.

use netmorph_core::programs::{
    DEFAULT_GRACE_SECONDS, MAX_GRACE_SECONDS, MAX_PROGRAMS, MAX_WAIT_SECONDS, ProgramStart,
    ProgramStop, StartProgramsSetting, StopProgramsSetting, WindowState,
};
use netmorph_core::script::{
    DEFAULT_TIMEOUT_SECONDS, MAX_TIMEOUT_SECONDS, ScriptLanguage, ScriptSetting, ScriptTime,
};
use netmorph_core::setting::{MAX_DELAY_SECONDS, SettingKind};
use netmorph_i18n::tr;

use crate::ip_form::RowKey;

/// One of the settings that run something.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RunSetting {
    /// `script-before`.
    ScriptBefore,
    /// `stop-programs`.
    StopPrograms,
    /// `start-programs`.
    StartPrograms,
    /// `script-after`.
    ScriptAfter,
}

impl RunSetting {
    /// All, in the order they run.
    pub const ALL: [Self; 4] = [
        Self::ScriptBefore,
        Self::StopPrograms,
        Self::StartPrograms,
        Self::ScriptAfter,
    ];

    fn index(self) -> usize {
        match self {
            Self::ScriptBefore => 0,
            Self::StopPrograms => 1,
            Self::StartPrograms => 2,
            Self::ScriptAfter => 3,
        }
    }

    /// The setting of a kind, if it is one of these.
    pub fn of(kind: &SettingKind) -> Option<Self> {
        Some(match kind {
            SettingKind::ScriptBefore(_) => Self::ScriptBefore,
            SettingKind::StopPrograms(_) => Self::StopPrograms,
            SettingKind::StartPrograms(_) => Self::StartPrograms,
            SettingKind::ScriptAfter(_) => Self::ScriptAfter,
            _ => return None,
        })
    }

    /// The setting of the script of a time.
    pub fn script(time: ScriptTime) -> Self {
        match time {
            ScriptTime::Before => Self::ScriptBefore,
            ScriptTime::After => Self::ScriptAfter,
        }
    }

    /// When the setting runs without a delay, for the help text of its
    /// panel.
    pub fn default_time(self) -> &'static str {
        match self {
            Self::ScriptBefore => tr!("run-form.before-all-other-steps"),
            Self::StopPrograms => tr!("run-form.before-the-settings-after-the"),
            Self::StartPrograms => tr!("run-form.after-the-settings-before-the"),
            Self::ScriptAfter => tr!("run-form.after-all-other-steps"),
        }
    }
}

/// A text field of the scripts and programs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RunField {
    /// Text of a script, with several lines.
    Script(ScriptTime),
    /// Timeout of a script in seconds, empty for the default.
    ScriptTimeout(ScriptTime),
    /// Delay of a setting in seconds, negative for before the network
    /// changes, empty for none.
    Delay(RunSetting),
    /// Path of a program to start.
    StartPath(RowKey),
    /// Arguments of a program to start.
    StartArguments(RowKey),
    /// Folder a program starts in.
    StartFolder(RowKey),
    /// Seconds to wait for the end of a started program, empty for no
    /// wait.
    StartWait(RowKey),
    /// Name or path of a program to stop.
    StopProcess(RowKey),
    /// Seconds a program gets to close, empty for the default.
    StopGrace(RowKey),
}

impl RunField {
    /// Whether the field holds text of several lines.
    pub fn is_multiline(self) -> bool {
        matches!(self, Self::Script(_))
    }
}

/// A script as typed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct ScriptFields {
    language: ScriptLanguage,
    text: String,
    timeout: String,
}

/// A program to start as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartRow {
    /// Key of the row, stays while the row exists.
    pub key: RowKey,
    /// Path as typed.
    pub path: String,
    /// Arguments as typed.
    pub arguments: String,
    /// Folder as typed.
    pub folder: String,
    /// Window of the program.
    pub window: WindowState,
    /// Whether the program runs with administrator rights.
    pub elevated: bool,
    /// Seconds to wait as typed.
    pub wait: String,
}

/// A program to stop as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StopRow {
    /// Key of the row, stays while the row exists.
    pub key: RowKey,
    /// Name or path as typed.
    pub process: String,
    /// Seconds to close as typed.
    pub grace: String,
}

/// The scripts and programs of a tab as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunForm {
    scripts: [ScriptFields; 2],
    delays: [String; 4],
    starts: Vec<StartRow>,
    stops: Vec<StopRow>,
    next_key: RowKey,
}

impl Default for RunForm {
    fn default() -> Self {
        Self {
            scripts: Default::default(),
            delays: Default::default(),
            starts: Vec::new(),
            stops: Vec::new(),
            next_key: 1,
        }
    }
}

fn script_index(time: ScriptTime) -> usize {
    match time {
        ScriptTime::Before => 0,
        ScriptTime::After => 1,
    }
}

/// A number typed into a field; None for an empty field.
fn parse_number(text: &str, range: std::ops::RangeInclusive<u32>) -> Result<Option<u32>, ()> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    match text.parse::<u32>() {
        Ok(number) if range.contains(&number) => Ok(Some(number)),
        _ => Err(()),
    }
}

fn parse_delay(text: &str) -> Result<i32, ()> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(0);
    }
    match text.parse::<i32>() {
        Ok(seconds) if (-MAX_DELAY_SECONDS..=MAX_DELAY_SECONDS).contains(&seconds) => Ok(seconds),
        _ => Err(()),
    }
}

impl RunForm {
    /// Replaces the content of the setting of this kind. False for another
    /// kind.
    pub(crate) fn set_content(&mut self, kind: &SettingKind) -> bool {
        match kind {
            SettingKind::ScriptBefore(setting) | SettingKind::ScriptAfter(setting) => {
                let time = if matches!(kind, SettingKind::ScriptBefore(_)) {
                    ScriptTime::Before
                } else {
                    ScriptTime::After
                };
                self.scripts[script_index(time)] = ScriptFields {
                    language: setting.language,
                    text: setting.script.clone(),
                    timeout: if setting.timeout_seconds == DEFAULT_TIMEOUT_SECONDS {
                        String::new()
                    } else {
                        setting.timeout_seconds.to_string()
                    },
                };
            }
            SettingKind::StartPrograms(setting) => {
                self.starts.clear();
                for program in &setting.programs {
                    let key = self.take_key();
                    self.starts.push(StartRow {
                        key,
                        path: program.path.clone(),
                        arguments: program.arguments.clone(),
                        folder: program.working_directory.clone(),
                        window: program.window,
                        elevated: program.elevated,
                        wait: program
                            .wait_seconds
                            .map(|seconds| seconds.to_string())
                            .unwrap_or_default(),
                    });
                }
            }
            SettingKind::StopPrograms(setting) => {
                self.stops.clear();
                for program in &setting.programs {
                    let key = self.take_key();
                    self.stops.push(StopRow {
                        key,
                        process: program.process.clone(),
                        grace: if program.grace_seconds == DEFAULT_GRACE_SECONDS {
                            String::new()
                        } else {
                            program.grace_seconds.to_string()
                        },
                    });
                }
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

    /// The delay of a setting in seconds; 0 while its field cannot be
    /// read.
    pub fn delay_seconds(&self, setting: RunSetting) -> i32 {
        parse_delay(&self.delays[setting.index()]).unwrap_or_default()
    }

    /// Sets the delay of a setting.
    pub(crate) fn set_delay_seconds(&mut self, setting: RunSetting, seconds: i32) {
        self.delays[setting.index()] = if seconds == 0 {
            String::new()
        } else {
            seconds.to_string()
        };
    }

    /// Language of a script.
    pub fn language(&self, time: ScriptTime) -> ScriptLanguage {
        self.scripts[script_index(time)].language
    }

    /// Sets the language of a script.
    pub fn set_language(&mut self, time: ScriptTime, language: ScriptLanguage) {
        self.scripts[script_index(time)].language = language;
    }

    /// The programs to start as typed.
    pub fn starts(&self) -> &[StartRow] {
        &self.starts
    }

    /// Whether another program to start can be added.
    pub fn can_add_start(&self) -> bool {
        self.starts.len() < MAX_PROGRAMS
    }

    /// Adds a program to start and returns its key.
    pub fn add_start(&mut self) -> Option<RowKey> {
        if !self.can_add_start() {
            return None;
        }
        let key = self.take_key();
        self.starts.push(StartRow {
            key,
            path: String::new(),
            arguments: String::new(),
            folder: String::new(),
            window: WindowState::default(),
            elevated: false,
            wait: String::new(),
        });
        Some(key)
    }

    /// Removes a program to start.
    pub fn remove_start(&mut self, key: RowKey) {
        self.starts.retain(|row| row.key != key);
    }

    /// Sets the window of a program to start.
    pub fn set_start_window(&mut self, key: RowKey, window: WindowState) {
        if let Some(row) = self.starts.iter_mut().find(|row| row.key == key) {
            row.window = window;
        }
    }

    /// Whether a program to start runs with administrator rights.
    pub fn set_start_elevated(&mut self, key: RowKey, elevated: bool) {
        if let Some(row) = self.starts.iter_mut().find(|row| row.key == key) {
            row.elevated = elevated;
        }
    }

    /// The programs to stop as typed.
    pub fn stops(&self) -> &[StopRow] {
        &self.stops
    }

    /// Whether another program to stop can be added.
    pub fn can_add_stop(&self) -> bool {
        self.stops.len() < MAX_PROGRAMS
    }

    /// Adds a program to stop and returns its key.
    pub fn add_stop(&mut self) -> Option<RowKey> {
        if !self.can_add_stop() {
            return None;
        }
        let key = self.take_key();
        self.stops.push(StopRow {
            key,
            process: String::new(),
            grace: String::new(),
        });
        Some(key)
    }

    /// Removes a program to stop.
    pub fn remove_stop(&mut self, key: RowKey) {
        self.stops.retain(|row| row.key != key);
    }

    /// Every text field with its text.
    pub(crate) fn text_fields(&self) -> Vec<(RunField, &str)> {
        let mut fields = Vec::new();
        for time in [ScriptTime::Before, ScriptTime::After] {
            let script = &self.scripts[script_index(time)];
            fields.push((RunField::Script(time), script.text.as_str()));
            fields.push((RunField::ScriptTimeout(time), script.timeout.as_str()));
        }
        for setting in RunSetting::ALL {
            fields.push((
                RunField::Delay(setting),
                self.delays[setting.index()].as_str(),
            ));
        }
        for row in &self.starts {
            fields.push((RunField::StartPath(row.key), row.path.as_str()));
            fields.push((RunField::StartArguments(row.key), row.arguments.as_str()));
            fields.push((RunField::StartFolder(row.key), row.folder.as_str()));
            fields.push((RunField::StartWait(row.key), row.wait.as_str()));
        }
        for row in &self.stops {
            fields.push((RunField::StopProcess(row.key), row.process.as_str()));
            fields.push((RunField::StopGrace(row.key), row.grace.as_str()));
        }
        fields
    }

    /// Changes the text of a field. False for a removed row.
    pub(crate) fn set_value(&mut self, field: RunField, text: &str) -> bool {
        let target = match field {
            RunField::Script(time) => &mut self.scripts[script_index(time)].text,
            RunField::ScriptTimeout(time) => &mut self.scripts[script_index(time)].timeout,
            RunField::Delay(setting) => &mut self.delays[setting.index()],
            RunField::StartPath(key)
            | RunField::StartArguments(key)
            | RunField::StartFolder(key)
            | RunField::StartWait(key) => {
                let Some(row) = self.starts.iter_mut().find(|row| row.key == key) else {
                    return false;
                };
                match field {
                    RunField::StartPath(_) => &mut row.path,
                    RunField::StartArguments(_) => &mut row.arguments,
                    RunField::StartFolder(_) => &mut row.folder,
                    _ => &mut row.wait,
                }
            }
            RunField::StopProcess(key) | RunField::StopGrace(key) => {
                let Some(row) = self.stops.iter_mut().find(|row| row.key == key) else {
                    return false;
                };
                match field {
                    RunField::StopProcess(_) => &mut row.process,
                    _ => &mut row.grace,
                }
            }
        };
        text.clone_into(target);
        true
    }

    /// What is wrong with the text of a field, if it cannot be read.
    pub(crate) fn field_error(&self, field: RunField, text: &str) -> Option<String> {
        match field {
            RunField::Script(_) | RunField::StartArguments(_) | RunField::StartFolder(_) => None,
            RunField::ScriptTimeout(_) => {
                parse_number(text, 1..=MAX_TIMEOUT_SECONDS).err().map(|()| {
                    tr!(
                        "run-form.enter-seconds-from-1-to",
                        max_timeout_seconds = MAX_TIMEOUT_SECONDS,
                        default_timeout_seconds = DEFAULT_TIMEOUT_SECONDS
                    )
                })
            }
            RunField::Delay(_) => parse_delay(text).err().map(|()| {
                tr!(
                    "run-form.enter-seconds-from-to-or",
                    max_delay_seconds = MAX_DELAY_SECONDS
                )
            }),
            RunField::StartPath(_) => text
                .trim()
                .is_empty()
                .then(|| tr!("run-form.enter-a-program-or-a").to_owned()),
            RunField::StartWait(_) => parse_number(text, 1..=MAX_WAIT_SECONDS).err().map(|()| {
                tr!(
                    "run-form.enter-seconds-from-1-to-or",
                    max_wait_seconds = MAX_WAIT_SECONDS
                )
            }),
            RunField::StopProcess(_) => text
                .trim()
                .is_empty()
                .then(|| tr!("run-form.enter-a-file-name-such").to_owned()),
            RunField::StopGrace(_) => parse_number(text, 0..=MAX_GRACE_SECONDS).err().map(|()| {
                tr!(
                    "run-form.enter-seconds-from-0-to",
                    max_grace_seconds = MAX_GRACE_SECONDS,
                    default_grace_seconds = DEFAULT_GRACE_SECONDS
                )
            }),
        }
    }

    /// The setting as stored, or the first field that cannot be read. The
    /// delay is checked too; [`RunForm::delay_seconds`] gives it.
    pub(crate) fn to_kind(&self, setting: RunSetting) -> Result<SettingKind, String> {
        let check = |field: RunField, text: &str, name: &str| {
            self.field_error(field, text)
                .map_or(Ok(()), |message| Err(format!("{name}: {message}")))
        };
        check(
            RunField::Delay(setting),
            &self.delays[setting.index()],
            tr!("common.delay"),
        )?;
        Ok(match setting {
            RunSetting::ScriptBefore | RunSetting::ScriptAfter => {
                let time = if setting == RunSetting::ScriptBefore {
                    ScriptTime::Before
                } else {
                    ScriptTime::After
                };
                let fields = &self.scripts[script_index(time)];
                check(
                    RunField::ScriptTimeout(time),
                    &fields.timeout,
                    tr!("common.timeout"),
                )?;
                let script = ScriptSetting {
                    language: fields.language,
                    // Only the end is trimmed: the first line may be
                    // indented on purpose.
                    script: fields.text.trim_end().to_owned(),
                    timeout_seconds: parse_number(&fields.timeout, 1..=MAX_TIMEOUT_SECONDS)
                        .ok()
                        .flatten()
                        .unwrap_or(DEFAULT_TIMEOUT_SECONDS),
                };
                match time {
                    ScriptTime::Before => SettingKind::ScriptBefore(script),
                    ScriptTime::After => SettingKind::ScriptAfter(script),
                }
            }
            RunSetting::StartPrograms => {
                let mut programs = Vec::with_capacity(self.starts.len());
                for (index, row) in self.starts.iter().enumerate() {
                    let number = index + 1;
                    check(
                        RunField::StartPath(row.key),
                        &row.path,
                        &tr!("run-form.program-path", number),
                    )?;
                    check(
                        RunField::StartWait(row.key),
                        &row.wait,
                        &tr!("run-form.program-wait", number),
                    )?;
                    programs.push(ProgramStart {
                        path: row.path.trim().to_owned(),
                        arguments: row.arguments.trim().to_owned(),
                        working_directory: row.folder.trim().to_owned(),
                        window: row.window,
                        elevated: row.elevated,
                        wait_seconds: parse_number(&row.wait, 1..=MAX_WAIT_SECONDS).ok().flatten(),
                    });
                }
                SettingKind::StartPrograms(StartProgramsSetting { programs })
            }
            RunSetting::StopPrograms => {
                let mut programs = Vec::with_capacity(self.stops.len());
                for (index, row) in self.stops.iter().enumerate() {
                    let number = index + 1;
                    check(
                        RunField::StopProcess(row.key),
                        &row.process,
                        &tr!("run-form.program-name", number),
                    )?;
                    check(
                        RunField::StopGrace(row.key),
                        &row.grace,
                        &tr!("run-form.program-time-to-close", number),
                    )?;
                    programs.push(ProgramStop {
                        process: row.process.trim().to_owned(),
                        grace_seconds: parse_number(&row.grace, 0..=MAX_GRACE_SECONDS)
                            .ok()
                            .flatten()
                            .unwrap_or(DEFAULT_GRACE_SECONDS),
                    });
                }
                SettingKind::StopPrograms(StopProgramsSetting { programs })
            }
        })
    }

    /// One line about the content and the delay, e.g. `Batch, 3 lines, 10
    /// s earlier`.
    pub(crate) fn summary(&self, setting: RunSetting) -> String {
        let content = match self.to_kind(setting) {
            Ok(SettingKind::ScriptBefore(script) | SettingKind::ScriptAfter(script)) => {
                script.summary()
            }
            Ok(SettingKind::StartPrograms(programs)) => programs.summary(),
            Ok(SettingKind::StopPrograms(programs)) => programs.summary(),
            _ => return String::new(),
        };
        match self.delay_seconds(setting) {
            0 => content,
            seconds if seconds < 0 => tr!("run-form.s-earlier", content, seconds = -seconds),
            seconds => tr!("run-form.s-later", content, seconds),
        }
    }
}
