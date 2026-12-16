// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Settings `stop-programs` and `start-programs`: programs of the user
//! session that an activation ends or starts.
//!
//! Both run in the session of the user who activates, with the rights of
//! the program that activates, never in the service. A program that is to
//! run with administrator rights is started after the prompt of Windows.
//!
//! - [`StopProgramsSetting`] names programs by the name or the path of
//!   their file; [`stop`] ends them through [`Processes`].
//! - [`StartProgramsSetting`] lists programs with arguments, folder, window
//!   and rights; [`start`] starts them through a [`ProgramLauncher`] and can
//!   wait for their exit code.
//!
//! `netmorph-platform` implements both traits.
//!
//! Design: `docs/workplace.md#scripts-and-programs`.

use std::time::Duration;

use netmorph_i18n::tr;
use serde::{Deserialize, Serialize};

use crate::activation::{StepOutcome, StepStatus};
use crate::script::exit_code;
use crate::setting::SettingIssue;

/// Most programs of one setting.
pub const MAX_PROGRAMS: usize = 32;

/// Longest wait for the end of a started program in seconds.
pub const MAX_WAIT_SECONDS: u32 = 3600;

/// Seconds a program gets to close by itself if the setting names none.
pub const DEFAULT_GRACE_SECONDS: u32 = 5;

/// Longest time a program gets to close by itself in seconds.
pub const MAX_GRACE_SECONDS: u32 = 300;

/// Longest path, arguments or folder of a program in characters.
const MAX_TEXT_LEN: usize = 2048;

/// Window of a started program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WindowState {
    /// As the program opens it.
    #[default]
    Normal,
    /// Minimized to the taskbar.
    Minimized,
    /// Maximized.
    Maximized,
    /// Without a window.
    Hidden,
}

impl WindowState {
    /// All, in the order of the choice in the editor.
    pub const ALL: [Self; 4] = [Self::Normal, Self::Minimized, Self::Maximized, Self::Hidden];

    /// Name for the user.
    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => tr!("programs.normal-window"),
            Self::Minimized => tr!("programs.minimized"),
            Self::Maximized => tr!("programs.maximized"),
            Self::Hidden => tr!("programs.hidden"),
        }
    }
}

/// A program to start.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProgramStart {
    /// Path of the program, a name Windows finds, or a document.
    /// Environment variables such as `%ProgramFiles%` are replaced.
    pub path: String,
    /// Arguments as on a command line.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub arguments: String,
    /// Folder the program starts in; empty for the one of netmorph.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub working_directory: String,
    /// Window of the program.
    #[serde(default, skip_serializing_if = "is_default_window")]
    pub window: WindowState,
    /// Whether the program runs with administrator rights. Windows asks
    /// the user before.
    #[serde(default, skip_serializing_if = "is_false")]
    pub elevated: bool,
    /// Seconds the step waits for the end of the program, 1 to
    /// [`MAX_WAIT_SECONDS`]. Without it the step does not wait.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_seconds: Option<u32>,
}

fn is_default_window(window: &WindowState) -> bool {
    *window == WindowState::default()
}

#[allow(clippy::trivially_copy_pass_by_ref, reason = "signature of serde")]
fn is_false(value: &bool) -> bool {
    !*value
}

impl ProgramStart {
    /// A program without arguments, in a normal window, with the rights of
    /// the user, not waited for.
    pub fn new(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            ..Self::default()
        }
    }

    /// How long the step waits for the end of the program.
    pub fn wait(&self) -> Option<Duration> {
        self.wait_seconds
            .map(|seconds| Duration::from_secs(u64::from(seconds)))
    }

    /// Name for messages: the file name of the path.
    pub fn name(&self) -> &str {
        file_name(&self.path)
    }
}

/// The part behind the last separator of a path, without quotes.
fn file_name(path: &str) -> &str {
    let path = path.trim().trim_matches('"');
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// The setting kind `start-programs`: programs to start. In the file:
///
/// ```json
/// { "kind": "start-programs", "programs": [
///     { "path": "C:\\Tools\\monitor.exe", "arguments": "--plant 3",
///       "window": "minimized" },
///     { "path": "%SystemRoot%\\System32\\ncpa.cpl", "elevated": true },
///     { "path": "C:\\Tools\\check.exe", "waitSeconds": 30 } ],
///   "apply": true }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartProgramsSetting {
    /// The programs, started in this order.
    #[serde(default)]
    pub programs: Vec<ProgramStart>,
}

impl StartProgramsSetting {
    /// Title of the step, e.g. `Start monitor.exe, check.exe`.
    pub fn describe(&self) -> String {
        match Names::new(self.programs.iter().map(ProgramStart::name)) {
            Names::None => tr!("programs.start-programs").to_owned(),
            Names::All(names) => tr!("programs.start-names", names),
            Names::Many(first, second, count) => {
                tr!("programs.start-names-and-more", first, second, count)
            }
        }
    }

    /// Short text for the row of the editor.
    pub fn summary(&self) -> String {
        summary(self.programs.iter().map(ProgramStart::name))
    }

    /// Errors of the setting: too many programs, a missing path, control
    /// characters, a wait out of range.
    pub fn validate(&self) -> Vec<SettingIssue> {
        let mut issues = too_many(self.programs.len());
        for (index, program) in self.programs.iter().enumerate() {
            let number = index + 1;
            if program.path.trim().is_empty() {
                issues.push(SettingIssue::error(tr!(
                    "programs.program-has-no-path",
                    number
                )));
            }
            for (name, text) in [
                (tr!("common.path"), &program.path),
                (tr!("programs.arguments"), &program.arguments),
                (tr!("programs.folder"), &program.working_directory),
            ] {
                if let Some(problem) = text_problem(text) {
                    issues.push(SettingIssue::error(tr!(
                        "programs.the-of-program",
                        name,
                        number,
                        problem
                    )));
                }
            }
            if program
                .wait_seconds
                .is_some_and(|seconds| !(1..=MAX_WAIT_SECONDS).contains(&seconds))
            {
                issues.push(SettingIssue::error(tr!(
                    "programs.the-wait-for-program-must",
                    number,
                    max_wait_seconds = MAX_WAIT_SECONDS
                )));
            }
        }
        issues
    }
}

/// A program to end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProgramStop {
    /// File name of the program, e.g. `monitor.exe`, or its whole path.
    /// A name without extension means `.exe`. Environment variables such
    /// as `%ProgramFiles%` are replaced.
    pub process: String,
    /// Seconds the program gets to close by itself after its windows were
    /// asked to, 0 to [`MAX_GRACE_SECONDS`]. After that it is ended. 0
    /// ends it at once.
    #[serde(default = "default_grace", skip_serializing_if = "is_default_grace")]
    pub grace_seconds: u32,
}

fn default_grace() -> u32 {
    DEFAULT_GRACE_SECONDS
}

fn is_default_grace(seconds: &u32) -> bool {
    *seconds == DEFAULT_GRACE_SECONDS
}

impl Default for ProgramStop {
    fn default() -> Self {
        Self {
            process: String::new(),
            grace_seconds: DEFAULT_GRACE_SECONDS,
        }
    }
}

impl ProgramStop {
    /// A program that gets the default time to close.
    pub fn new(process: impl Into<String>) -> Self {
        Self {
            process: process.into(),
            ..Self::default()
        }
    }

    /// The time the program gets to close by itself.
    pub fn grace(&self) -> Duration {
        Duration::from_secs(u64::from(self.grace_seconds))
    }

    /// Name for messages: the file name.
    pub fn name(&self) -> &str {
        file_name(&self.process)
    }
}

/// The setting kind `stop-programs`: programs to end. In the file:
///
/// ```json
/// { "kind": "stop-programs", "programs": [
///     { "process": "monitor.exe" },
///     { "process": "C:\\Tools\\sync.exe", "graceSeconds": 0 } ],
///   "apply": true }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StopProgramsSetting {
    /// The programs, ended in this order.
    #[serde(default)]
    pub programs: Vec<ProgramStop>,
}

impl StopProgramsSetting {
    /// Title of the step, e.g. `Stop monitor.exe, sync.exe`.
    pub fn describe(&self) -> String {
        match Names::new(self.programs.iter().map(ProgramStop::name)) {
            Names::None => tr!("programs.stop-programs").to_owned(),
            Names::All(names) => tr!("programs.stop-names", names),
            Names::Many(first, second, count) => {
                tr!("programs.stop-names-and-more", first, second, count)
            }
        }
    }

    /// Short text for the row of the editor.
    pub fn summary(&self) -> String {
        summary(self.programs.iter().map(ProgramStop::name))
    }

    /// Errors of the setting: too many programs, a missing name, control
    /// characters, a time out of range.
    pub fn validate(&self) -> Vec<SettingIssue> {
        let mut issues = too_many(self.programs.len());
        for (index, program) in self.programs.iter().enumerate() {
            let number = index + 1;
            if program.process.trim().is_empty() {
                issues.push(SettingIssue::error(tr!(
                    "programs.program-has-no-name",
                    number
                )));
            }
            if let Some(problem) = text_problem(&program.process) {
                issues.push(SettingIssue::error(tr!(
                    "programs.the-name-of-program",
                    number,
                    problem
                )));
            }
            if program.grace_seconds > MAX_GRACE_SECONDS {
                issues.push(SettingIssue::error(tr!(
                    "programs.the-time-to-close-of",
                    number,
                    max_grace_seconds = MAX_GRACE_SECONDS
                )));
            }
        }
        issues
    }
}

fn too_many(count: usize) -> Vec<SettingIssue> {
    if count > MAX_PROGRAMS {
        vec![SettingIssue::error(tr!(
            "programs.more-than-programs",
            max_programs = MAX_PROGRAMS
        ))]
    } else {
        Vec::new()
    }
}

fn text_problem(text: &str) -> Option<&'static str> {
    if text.chars().any(char::is_control) {
        Some(tr!("programs.contains-a-control-character"))
    } else if text.chars().count() > MAX_TEXT_LEN {
        Some(tr!("programs.is-too-long"))
    } else {
        None
    }
}

/// Names of programs for the title of a step.
enum Names {
    /// No program has a name.
    None,
    /// All names in one text.
    All(String),
    /// The first two names and the number of the others.
    Many(String, String, usize),
}

impl Names {
    fn new<'a>(names: impl Iterator<Item = &'a str>) -> Self {
        let names: Vec<&str> = names.filter(|name| !name.is_empty()).collect();
        match names.len() {
            0 => Self::None,
            1..=3 => Self::All(names.join(", ")),
            count => Self::Many(names[0].to_owned(), names[1].to_owned(), count - 2),
        }
    }
}

fn summary<'a>(names: impl Iterator<Item = &'a str>) -> String {
    let names: Vec<&str> = names.collect();
    match names.len() {
        0 => tr!("programs.no-programs").to_owned(),
        1..=3 => names.join(", "),
        count => tr!("programs.count-programs", count),
    }
}

/// What a name or path of [`ProgramStop`] means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessTarget {
    /// Every process of a file with this name, e.g. `monitor.exe`.
    Name(String),
    /// Every process of the file at this path.
    Path(String),
}

impl ProcessTarget {
    /// Reads a name or a path, after its environment variables were
    /// replaced. Text with a separator or a drive is a path. A name
    /// without extension gets `.exe`.
    pub fn parse(text: &str) -> Self {
        let text = text.trim().trim_matches('"').trim();
        if text.contains(['\\', '/', ':']) {
            Self::Path(text.replace('/', "\\"))
        } else if text.contains('.') {
            Self::Name(text.to_owned())
        } else {
            Self::Name(format!("{text}.exe"))
        }
    }

    /// Whether a process of the file with this name and path is meant.
    /// Windows ignores case. A path that is not known never matches a
    /// path.
    pub fn matches(&self, name: &str, path: Option<&str>) -> bool {
        match self {
            Self::Name(wanted) => wanted.to_lowercase() == name.to_lowercase(),
            Self::Path(wanted) => {
                path.is_some_and(|path| wanted.to_lowercase() == path.to_lowercase())
            }
        }
    }
}

/// Processes that were ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stopped {
    /// Processes that closed by themselves after their windows were asked
    /// to.
    pub closed: usize,
    /// Processes that were ended.
    pub ended: usize,
}

/// Ends processes of the session of the user.
pub trait Processes {
    /// Ends the processes of the program in the session of the user: asks
    /// their windows to close, waits at most `grace` and ends those that
    /// still run. Without such a process nothing happens. Fails if a
    /// process cannot be ended.
    fn stop(&self, process: &str, grace: Duration) -> Result<Stopped, String>;
}

/// Ends the programs of the setting.
///
/// Every program is tried, also after a failure. Without a running
/// program the step is [`StepStatus::Skipped`]. A program that cannot be
/// ended fails the step.
pub fn stop(setting: &StopProgramsSetting, processes: &impl Processes) -> StepOutcome {
    if let Some(error) = setting.validate().into_iter().find(SettingIssue::is_error) {
        return StepOutcome::failed(error.message);
    }
    let mut parts = Parts::default();
    for program in &setting.programs {
        let name = program.name();
        match processes.stop(&program.process, program.grace()) {
            Ok(Stopped {
                closed: 0,
                ended: 0,
            }) => {}
            Ok(stopped) => {
                let count = stopped.closed + stopped.ended;
                parts.done(match (stopped.ended == 0, count) {
                    (true, 1) => tr!("programs.closed", name),
                    (true, _) => tr!("programs.closed-processes", name, count),
                    (false, 1) => tr!("programs.ended", name),
                    (false, _) => tr!("programs.ended-processes", name, count),
                });
            }
            Err(error) => parts.failed(format!("{name}: {error}")),
        }
    }
    parts.outcome()
}

/// How starting a program went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Launch {
    /// The program runs; the step did not wait for it.
    Started,
    /// The program ended with this exit code while the step waited.
    Exited(i32),
    /// The program still ran when the wait ended. It goes on running.
    StillRunning,
    /// The program was started, but Windows gave no process to wait for,
    /// for example because a running program took the document over.
    NotWaitable,
}

/// Starts programs in the session of the user.
pub trait ProgramLauncher {
    /// Starts the program and waits for its end if it asks for that.
    /// Fails if the program cannot be started or the user declined the
    /// administrator rights.
    fn start(&self, program: &ProgramStart) -> Result<Launch, String>;
}

/// Starts the programs of the setting.
///
/// Every program is tried, also after a failure. Without programs the step
/// is [`StepStatus::Skipped`]. A program that cannot be started or that
/// ends with another exit code than 0 fails the step. A program that still
/// runs after its wait is a warning; it is not ended.
pub fn start(setting: &StartProgramsSetting, launcher: &impl ProgramLauncher) -> StepOutcome {
    if let Some(error) = setting.validate().into_iter().find(SettingIssue::is_error) {
        return StepOutcome::failed(error.message);
    }
    let mut parts = Parts::default();
    for program in &setting.programs {
        let name = program.name();
        match launcher.start(program) {
            Ok(Launch::Started) => parts.done(tr!("programs.started", name)),
            Ok(Launch::Exited(0)) => parts.done(tr!("programs.succeeded", name)),
            Ok(Launch::Exited(code)) => {
                parts.failed(tr!("programs.exit-code", name, code = exit_code(code)));
            }
            Ok(Launch::StillRunning) => parts.warning(tr!(
                "programs.still-runs-after-s",
                name,
                seconds = program.wait_seconds.unwrap_or_default()
            )),
            Ok(Launch::NotWaitable) => {
                parts.warning(tr!("programs.started-but-windows-gave-no", name))
            }
            Err(error) => parts.failed(format!("{name}: {error}")),
        }
    }
    parts.outcome()
}

/// The results of the programs of one step.
#[derive(Debug, Default)]
struct Parts {
    messages: Vec<String>,
    worst: Option<StepStatus>,
}

impl Parts {
    fn done(&mut self, message: String) {
        self.push(message, StepStatus::Succeeded);
    }

    fn warning(&mut self, message: String) {
        self.push(message, StepStatus::Warning);
    }

    fn failed(&mut self, message: String) {
        self.push(message, StepStatus::Failed);
    }

    fn push(&mut self, message: String, status: StepStatus) {
        self.messages.push(message);
        self.worst = Some(match (self.worst, status) {
            (Some(StepStatus::Failed), _) | (_, StepStatus::Failed) => StepStatus::Failed,
            (Some(StepStatus::Warning), _) | (_, StepStatus::Warning) => StepStatus::Warning,
            _ => StepStatus::Succeeded,
        });
    }

    /// Skipped if nothing happened, otherwise the worst status with all
    /// messages.
    fn outcome(self) -> StepOutcome {
        match self.worst {
            None => StepOutcome::skipped(),
            Some(status) => StepOutcome {
                status,
                message: Some(self.messages.join("; ")),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use super::*;

    fn errors(issues: Vec<SettingIssue>) -> Vec<String> {
        issues
            .into_iter()
            .filter(SettingIssue::is_error)
            .map(|issue| issue.message)
            .collect()
    }

    /// Answers per program; a program without answer is not running or
    /// starts without waiting.
    #[derive(Default)]
    struct Fake {
        stops: HashMap<&'static str, Result<Stopped, String>>,
        launches: HashMap<&'static str, Result<Launch, String>>,
        calls: RefCell<Vec<String>>,
    }

    impl Processes for Fake {
        fn stop(&self, process: &str, grace: Duration) -> Result<Stopped, String> {
            self.calls
                .borrow_mut()
                .push(format!("{process} {}", grace.as_secs()));
            self.stops
                .get(process)
                .cloned()
                .unwrap_or(Ok(Stopped::default()))
        }
    }

    impl ProgramLauncher for Fake {
        fn start(&self, program: &ProgramStart) -> Result<Launch, String> {
            self.calls.borrow_mut().push(program.path.clone());
            self.launches
                .get(program.path.as_str())
                .cloned()
                .unwrap_or(Ok(Launch::Started))
        }
    }

    #[test]
    fn the_file_holds_only_what_differs_from_the_defaults() {
        let setting = StartProgramsSetting {
            programs: vec![
                ProgramStart::new(r"C:\Tools\monitor.exe"),
                ProgramStart {
                    arguments: "--plant 3".to_owned(),
                    working_directory: r"C:\Tools".to_owned(),
                    window: WindowState::Minimized,
                    elevated: true,
                    wait_seconds: Some(30),
                    ..ProgramStart::new("check.exe")
                },
            ],
        };
        let json = concat!(
            r#"{"programs":[{"path":"C:\\Tools\\monitor.exe"},"#,
            r#"{"path":"check.exe","arguments":"--plant 3","workingDirectory":"C:\\Tools","#,
            r#""window":"minimized","elevated":true,"waitSeconds":30}]}"#
        );
        assert_eq!(serde_json::to_string(&setting).unwrap(), json);
        assert_eq!(
            serde_json::from_str::<StartProgramsSetting>(json).unwrap(),
            setting
        );
        assert!(
            serde_json::from_str::<StartProgramsSetting>(r#"{"programs":[{"file":"x"}]}"#).is_err()
        );

        let setting = StopProgramsSetting {
            programs: vec![
                ProgramStop::new("monitor.exe"),
                ProgramStop {
                    grace_seconds: 0,
                    ..ProgramStop::new(r"C:\Tools\sync.exe")
                },
            ],
        };
        let json = concat!(
            r#"{"programs":[{"process":"monitor.exe"},"#,
            r#"{"process":"C:\\Tools\\sync.exe","graceSeconds":0}]}"#
        );
        assert_eq!(serde_json::to_string(&setting).unwrap(), json);
        assert_eq!(
            serde_json::from_str::<StopProgramsSetting>(json).unwrap(),
            setting
        );
    }

    #[test]
    fn titles_and_summaries_name_the_files() {
        let mut setting = StartProgramsSetting::default();
        assert_eq!(setting.describe(), "Start programs");
        assert_eq!(setting.summary(), "no programs");
        setting.programs = vec![
            ProgramStart::new(r#""C:\Program Files\Tool\monitor.exe""#),
            ProgramStart::new("C:/Tools/check.exe"),
        ];
        assert_eq!(setting.describe(), "Start monitor.exe, check.exe");
        assert_eq!(setting.summary(), "monitor.exe, check.exe");
        setting
            .programs
            .extend(["a.exe", "b.exe"].map(ProgramStart::new));
        assert_eq!(
            setting.describe(),
            "Start monitor.exe, check.exe and 2 more"
        );
        assert_eq!(setting.summary(), "4 programs");

        let setting = StopProgramsSetting {
            programs: vec![ProgramStop::new(r"C:\Tools\sync.exe")],
        };
        assert_eq!(setting.describe(), "Stop sync.exe");
    }

    #[test]
    fn programs_to_start_are_checked() {
        assert!(errors(StartProgramsSetting::default().validate()).is_empty());
        let setting = StartProgramsSetting {
            programs: vec![
                ProgramStart::new("  "),
                ProgramStart {
                    arguments: "a\tb".to_owned(),
                    wait_seconds: Some(0),
                    ..ProgramStart::new("tool.exe")
                },
                ProgramStart {
                    working_directory: "x".repeat(MAX_TEXT_LEN + 1),
                    wait_seconds: Some(MAX_WAIT_SECONDS + 1),
                    ..ProgramStart::new("tool.exe")
                },
            ],
        };
        assert_eq!(
            errors(setting.validate()),
            [
                "program 1 has no path",
                "the arguments of program 2 contains a control character",
                "the wait for program 2 must be 1 to 3600 seconds",
                "the folder of program 3 is too long",
                "the wait for program 3 must be 1 to 3600 seconds",
            ]
        );
        let many = StartProgramsSetting {
            programs: vec![ProgramStart::new("tool.exe"); MAX_PROGRAMS + 1],
        };
        assert_eq!(errors(many.validate()), ["more than 32 programs"]);
    }

    #[test]
    fn programs_to_stop_are_checked() {
        let setting = StopProgramsSetting {
            programs: vec![
                ProgramStop::new(""),
                ProgramStop {
                    grace_seconds: MAX_GRACE_SECONDS + 1,
                    ..ProgramStop::new("a\nb")
                },
            ],
        };
        assert_eq!(
            errors(setting.validate()),
            [
                "program 1 has no name",
                "the name of program 2 contains a control character",
                "the time to close of program 2 must be 0 to 300 seconds",
            ]
        );
    }

    #[test]
    fn a_target_is_a_name_or_a_path() {
        assert_eq!(
            ProcessTarget::parse(" monitor "),
            ProcessTarget::Name("monitor.exe".to_owned())
        );
        assert_eq!(
            ProcessTarget::parse("tool.com"),
            ProcessTarget::Name("tool.com".to_owned())
        );
        assert_eq!(
            ProcessTarget::parse(r#""C:/Tools/sync.exe""#),
            ProcessTarget::Path(r"C:\Tools\sync.exe".to_owned())
        );

        let name = ProcessTarget::parse("Monitor.EXE");
        assert!(name.matches("monitor.exe", None));
        assert!(name.matches("MONITOR.exe", Some(r"D:\monitor.exe")));
        assert!(!name.matches("monitor2.exe", None));

        let path = ProcessTarget::parse(r"c:\tools\SYNC.exe");
        assert!(path.matches("sync.exe", Some(r"C:\Tools\sync.exe")));
        assert!(!path.matches("sync.exe", Some(r"D:\Tools\sync.exe")));
        assert!(!path.matches("sync.exe", None));
    }

    #[test]
    fn stopping_reports_each_program_and_skips_without_one() {
        let setting = StopProgramsSetting {
            programs: vec![
                ProgramStop::new("idle.exe"),
                ProgramStop::new("monitor.exe"),
                ProgramStop {
                    grace_seconds: 0,
                    ..ProgramStop::new(r"C:\Tools\sync.exe")
                },
            ],
        };
        let none = Fake::default();
        assert_eq!(stop(&setting, &none), StepOutcome::skipped());
        assert_eq!(
            *none.calls.borrow(),
            ["idle.exe 5", "monitor.exe 5", r"C:\Tools\sync.exe 0"]
        );

        let mut some = Fake::default();
        some.stops.insert(
            "monitor.exe",
            Ok(Stopped {
                closed: 1,
                ended: 0,
            }),
        );
        some.stops.insert(
            r"C:\Tools\sync.exe",
            Ok(Stopped {
                closed: 1,
                ended: 2,
            }),
        );
        let outcome = stop(&setting, &some);
        assert_eq!(outcome.status, StepStatus::Succeeded);
        assert_eq!(
            outcome.message.as_deref(),
            Some("monitor.exe closed; sync.exe ended (3 processes)")
        );

        some.stops
            .insert("idle.exe", Err("Access is denied.".to_owned()));
        let outcome = stop(&setting, &some);
        assert_eq!(outcome.status, StepStatus::Failed);
        assert_eq!(
            outcome.message.as_deref(),
            Some("idle.exe: Access is denied.; monitor.exe closed; sync.exe ended (3 processes)")
        );
    }

    #[test]
    fn starting_reports_exit_codes_and_waits() {
        let program = |path: &str, wait| ProgramStart {
            wait_seconds: wait,
            ..ProgramStart::new(path)
        };
        let mut setting = StartProgramsSetting {
            programs: vec![program("a.exe", None), program("b.exe", Some(10))],
        };
        let mut fake = Fake::default();
        fake.launches.insert("b.exe", Ok(Launch::Exited(0)));
        let outcome = start(&setting, &fake);
        assert_eq!(outcome.status, StepStatus::Succeeded);
        assert_eq!(
            outcome.message.as_deref(),
            Some("a.exe started; b.exe exit code 0")
        );
        assert_eq!(*fake.calls.borrow(), ["a.exe", "b.exe"]);

        fake.launches.insert("b.exe", Ok(Launch::StillRunning));
        let outcome = start(&setting, &fake);
        assert_eq!(outcome.status, StepStatus::Warning);
        assert_eq!(
            outcome.message.as_deref(),
            Some("a.exe started; b.exe still runs after 10 s")
        );

        setting.programs.push(program("c.exe", Some(5)));
        fake.launches.insert("c.exe", Ok(Launch::Exited(2)));
        fake.launches.insert(
            "a.exe",
            Err("the administrator rights were declined".to_owned()),
        );
        let outcome = start(&setting, &fake);
        assert_eq!(outcome.status, StepStatus::Failed);
        assert_eq!(
            outcome.message.as_deref(),
            Some(
                "a.exe: the administrator rights were declined; b.exe still runs after 10 s; \
                 c.exe: exit code 2"
            )
        );

        fake.launches.clear();
        fake.launches.insert("a.exe", Ok(Launch::NotWaitable));
        let outcome = start(
            &StartProgramsSetting {
                programs: vec![program("a.exe", Some(1))],
            },
            &fake,
        );
        assert_eq!(outcome.status, StepStatus::Warning);

        assert_eq!(
            start(&StartProgramsSetting::default(), &fake),
            StepOutcome::skipped()
        );
    }

    #[test]
    fn errors_of_the_setting_fail_without_touching_programs() {
        let fake = Fake::default();
        let outcome = start(
            &StartProgramsSetting {
                programs: vec![ProgramStart::new("")],
            },
            &fake,
        );
        assert_eq!(outcome, StepOutcome::failed("program 1 has no path"));
        let outcome = stop(
            &StopProgramsSetting {
                programs: vec![ProgramStop::new("")],
            },
            &fake,
        );
        assert_eq!(outcome, StepOutcome::failed("program 1 has no name"));
        assert!(fake.calls.borrow().is_empty());
    }
}
