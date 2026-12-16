// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Settings `script-before` and `script-after`: a script of the user that
//! runs before or after the other steps of an activation.
//!
//! The script is text in the profile. It runs in the session of the user who
//! activates, with the rights of the program that activates, never in the
//! service. The step waits for the script: its exit code and a timeout
//! decide how the step ends.
//!
//! - [`ScriptSetting`] holds language, text and timeout,
//!   [`ScriptSetting::validate`] finds errors.
//! - [`apply`] runs the script through a [`ScriptRunner`], which
//!   `netmorph-platform` implements.
//!
//! Design: `docs/workplace.md#scripts-and-programs`.

use std::fmt;
use std::time::Duration;

use netmorph_i18n::tr;
use serde::{Deserialize, Serialize};

use crate::activation::StepOutcome;
use crate::setting::SettingIssue;

/// Seconds a script may run if the setting names no timeout.
pub const DEFAULT_TIMEOUT_SECONDS: u32 = 60;

/// Longest timeout of a script in seconds.
pub const MAX_TIMEOUT_SECONDS: u32 = 3600;

/// Longest text of a script in bytes.
pub const MAX_SCRIPT_LEN: usize = 64 * 1024;

/// Most characters of the output of a script in the message of its step.
const MAX_OUTPUT_CHARS: usize = 400;

/// Most lines of the output of a failed script in the message of its step.
const MAX_OUTPUT_LINES: usize = 5;

/// When a script runs among the steps of an activation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScriptTime {
    /// Before the other steps: kind `script-before`.
    Before,
    /// After the other steps: kind `script-after`.
    After,
}

/// Language of a script: the program that runs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ScriptLanguage {
    /// Batch file, run by the command processor of Windows.
    #[default]
    Batch,
    /// PowerShell script, run by Windows PowerShell.
    Powershell,
}

impl ScriptLanguage {
    /// All, in the order of the choice in the editor.
    pub const ALL: [Self; 2] = [Self::Batch, Self::Powershell];

    /// Name for the user.
    pub fn label(self) -> &'static str {
        match self {
            Self::Batch => tr!("script.batch"),
            Self::Powershell => "PowerShell",
        }
    }

    /// Extension of a file with a script of this language, with the dot.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Batch => ".cmd",
            Self::Powershell => ".ps1",
        }
    }
}

impl fmt::Display for ScriptLanguage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// The setting kinds `script-before` and `script-after`: a script of the
/// user. In the file:
///
/// ```json
/// { "kind": "script-before", "script": "net stop Spooler", "apply": true }
/// { "kind": "script-after", "language": "powershell",
///   "script": "Restart-Service Spooler", "timeoutSeconds": 120, "apply": true }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScriptSetting {
    /// Language of the script; a batch file if missing.
    #[serde(default, skip_serializing_if = "is_default_language")]
    pub language: ScriptLanguage,
    /// Text of the script. Empty for no script: the step is skipped.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub script: String,
    /// Seconds the script may run, 1 to [`MAX_TIMEOUT_SECONDS`]. After
    /// that it is ended and the step fails.
    #[serde(
        default = "default_timeout",
        skip_serializing_if = "is_default_timeout"
    )]
    pub timeout_seconds: u32,
}

fn is_default_language(language: &ScriptLanguage) -> bool {
    *language == ScriptLanguage::default()
}

fn default_timeout() -> u32 {
    DEFAULT_TIMEOUT_SECONDS
}

fn is_default_timeout(seconds: &u32) -> bool {
    *seconds == DEFAULT_TIMEOUT_SECONDS
}

impl Default for ScriptSetting {
    fn default() -> Self {
        Self {
            language: ScriptLanguage::default(),
            script: String::new(),
            timeout_seconds: DEFAULT_TIMEOUT_SECONDS,
        }
    }
}

impl ScriptSetting {
    /// A script of the language with the default timeout.
    pub fn new(language: ScriptLanguage, script: impl Into<String>) -> Self {
        Self {
            language,
            script: script.into(),
            ..Self::default()
        }
    }

    /// Whether there is no script to run.
    pub fn is_empty(&self) -> bool {
        self.script.trim().is_empty()
    }

    /// The timeout as a duration.
    pub fn timeout(&self) -> Duration {
        Duration::from_secs(u64::from(self.timeout_seconds))
    }

    /// Title of the step, e.g. `Script before the changes (PowerShell)`.
    pub fn describe(&self, time: ScriptTime) -> String {
        let time = match time {
            ScriptTime::Before => tr!("script.before"),
            ScriptTime::After => tr!("script.after"),
        };
        tr!("script.script-the-changes", time, language = self.language)
    }

    /// Short text for the row of the editor, e.g. `PowerShell, 3 lines`.
    pub fn summary(&self) -> String {
        if self.is_empty() {
            return tr!("script.no-script").to_owned();
        }
        let lines = self.script.trim().lines().count();
        let lines = if lines == 1 {
            tr!("script.1-line").to_owned()
        } else {
            tr!("script.lines", lines)
        };
        format!("{}, {lines}", self.language)
    }

    /// Errors of the setting: a timeout out of range, a text that is too
    /// long or holds a NUL character.
    pub fn validate(&self) -> Vec<SettingIssue> {
        let mut issues = Vec::new();
        if !(1..=MAX_TIMEOUT_SECONDS).contains(&self.timeout_seconds) {
            issues.push(SettingIssue::error(tr!(
                "script.the-timeout-of-the-script",
                max_timeout_seconds = MAX_TIMEOUT_SECONDS
            )));
        }
        if self.script.len() > MAX_SCRIPT_LEN {
            issues.push(SettingIssue::error(tr!(
                "script.the-script-is-longer-than",
                max_script_len = MAX_SCRIPT_LEN
            )));
        }
        if self.script.contains('\0') {
            issues.push(SettingIssue::error(tr!("script.the-script-contains-a-nul")));
        }
        issues
    }
}

/// How a script ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptEnding {
    /// The script ended by itself with this exit code.
    Exited(i32),
    /// The script ran longer than its timeout and was ended.
    TimedOut,
}

/// A script that ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptRun {
    /// How it ended.
    pub ending: ScriptEnding,
    /// What it wrote to standard output and standard error.
    pub output: String,
}

/// Runs scripts in the session of the user.
pub trait ScriptRunner {
    /// Runs the script and waits for its end, at most `timeout`; after
    /// that the script and the programs it started are ended. Fails if the
    /// script cannot be started.
    fn run(
        &self,
        language: ScriptLanguage,
        script: &str,
        timeout: Duration,
    ) -> Result<ScriptRun, String>;
}

/// Runs the script of the setting.
///
/// - Without a script the step is
///   [`StepStatus::Skipped`](crate::activation::StepStatus::Skipped).
/// - Exit code 0 is a success, any other a failure. The message names the
///   exit code and the end of the output.
/// - A script that runs longer than its timeout is ended and fails the
///   step.
pub fn apply(setting: &ScriptSetting, runner: &impl ScriptRunner) -> StepOutcome {
    if let Some(error) = setting.validate().into_iter().find(SettingIssue::is_error) {
        return StepOutcome::failed(error.message);
    }
    if setting.is_empty() {
        return StepOutcome::skipped();
    }
    let run = match runner.run(setting.language, &setting.script, setting.timeout()) {
        Ok(run) => run,
        Err(error) => return StepOutcome::failed(tr!("script.cannot-run-the-script", error)),
    };
    match run.ending {
        ScriptEnding::Exited(0) => StepOutcome {
            message: Some(with_output(tr!("script.succeeded"), &run.output, 1)),
            ..StepOutcome::succeeded()
        },
        ScriptEnding::Exited(code) => StepOutcome::failed(with_output(
            &tr!("script.exit-code", code = exit_code(code)),
            &run.output,
            MAX_OUTPUT_LINES,
        )),
        ScriptEnding::TimedOut => StepOutcome::failed(with_output(
            &tr!(
                "script.ended-after-the-timeout-of",
                seconds = setting.timeout_seconds
            ),
            &run.output,
            MAX_OUTPUT_LINES,
        )),
    }
}

/// An exit code for a message: small codes as they are, others also in
/// hexadecimal, as Windows documents them, e.g. `-1073741510 (0xC000013A)`.
pub fn exit_code(code: i32) -> String {
    if (0..=0xFFFF).contains(&code) {
        code.to_string()
    } else {
        format!("{code} ({:#010X})", code.cast_unsigned())
    }
}

/// The result with the last non-empty lines of the output behind it.
fn with_output(result: &str, output: &str, lines: usize) -> String {
    let mut tail: Vec<&str> = output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .rev()
        .take(lines)
        .collect();
    if tail.is_empty() {
        return result.to_owned();
    }
    tail.reverse();
    let text: String = tail
        .join(" | ")
        .chars()
        .filter(|character| !character.is_control())
        .collect();
    let count = text.chars().count();
    let text = if count > MAX_OUTPUT_CHARS {
        let kept: String = text.chars().skip(count - MAX_OUTPUT_CHARS).collect();
        format!("…{kept}")
    } else {
        text
    };
    format!("{result}: {text}")
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::activation::StepStatus;

    /// A runner that answers as told and notes what it ran.
    struct FakeRunner {
        answer: Result<ScriptRun, String>,
        ran: RefCell<Vec<(ScriptLanguage, String, Duration)>>,
    }

    impl FakeRunner {
        fn new(ending: ScriptEnding, output: &str) -> Self {
            Self {
                answer: Ok(ScriptRun {
                    ending,
                    output: output.to_owned(),
                }),
                ran: RefCell::new(Vec::new()),
            }
        }
    }

    impl ScriptRunner for FakeRunner {
        fn run(
            &self,
            language: ScriptLanguage,
            script: &str,
            timeout: Duration,
        ) -> Result<ScriptRun, String> {
            self.ran
                .borrow_mut()
                .push((language, script.to_owned(), timeout));
            self.answer.clone()
        }
    }

    fn errors(setting: &ScriptSetting) -> Vec<String> {
        setting
            .validate()
            .into_iter()
            .filter(SettingIssue::is_error)
            .map(|issue| issue.message)
            .collect()
    }

    #[test]
    fn the_file_holds_only_what_differs_from_the_defaults() {
        let setting = ScriptSetting::new(ScriptLanguage::Batch, "echo hello");
        assert_eq!(
            serde_json::to_string(&setting).unwrap(),
            r#"{"script":"echo hello"}"#
        );
        let setting = ScriptSetting {
            timeout_seconds: 120,
            ..ScriptSetting::new(ScriptLanguage::Powershell, "Get-Date")
        };
        let json = r#"{"language":"powershell","script":"Get-Date","timeoutSeconds":120}"#;
        assert_eq!(serde_json::to_string(&setting).unwrap(), json);
        assert_eq!(
            serde_json::from_str::<ScriptSetting>(json).unwrap(),
            setting
        );
        assert_eq!(
            serde_json::from_str::<ScriptSetting>("{}").unwrap(),
            ScriptSetting::default()
        );
        assert!(serde_json::from_str::<ScriptSetting>(r#"{"shell":"x"}"#).is_err());
    }

    #[test]
    fn title_and_summary_name_time_and_language() {
        let setting = ScriptSetting::new(ScriptLanguage::Powershell, "a\nb\n\n");
        assert_eq!(
            setting.describe(ScriptTime::Before),
            "Script before the changes (PowerShell)"
        );
        assert_eq!(
            ScriptSetting::default().describe(ScriptTime::After),
            "Script after the changes (Batch)"
        );
        assert_eq!(setting.summary(), "PowerShell, 2 lines");
        assert_eq!(
            ScriptSetting::new(ScriptLanguage::Batch, "exit 0").summary(),
            "Batch, 1 line"
        );
        assert_eq!(ScriptSetting::default().summary(), "no script");
    }

    #[test]
    fn timeout_and_text_are_checked() {
        assert!(errors(&ScriptSetting::default()).is_empty());
        for seconds in [0, MAX_TIMEOUT_SECONDS + 1] {
            let setting = ScriptSetting {
                timeout_seconds: seconds,
                ..ScriptSetting::default()
            };
            assert_eq!(
                errors(&setting),
                ["the timeout of the script must be 1 to 3600 seconds"]
            );
        }
        let long = ScriptSetting::new(ScriptLanguage::Batch, "x".repeat(MAX_SCRIPT_LEN + 1));
        assert_eq!(errors(&long), ["the script is longer than 65536 bytes"]);
        let nul = ScriptSetting::new(ScriptLanguage::Batch, "echo \0");
        assert_eq!(errors(&nul), ["the script contains a NUL character"]);
    }

    #[test]
    fn exit_code_zero_succeeds_and_names_the_last_line() {
        let runner = FakeRunner::new(ScriptEnding::Exited(0), "first\r\n  done  \r\n\r\n");
        let setting = ScriptSetting {
            timeout_seconds: 5,
            ..ScriptSetting::new(ScriptLanguage::Powershell, "Write-Output done")
        };
        let outcome = apply(&setting, &runner);
        assert_eq!(outcome.status, StepStatus::Succeeded);
        assert_eq!(outcome.message.as_deref(), Some("exit code 0: done"));
        assert_eq!(
            *runner.ran.borrow(),
            [(
                ScriptLanguage::Powershell,
                "Write-Output done".to_owned(),
                Duration::from_secs(5)
            )]
        );

        let silent = FakeRunner::new(ScriptEnding::Exited(0), "\r\n");
        assert_eq!(
            apply(&setting, &silent).message.as_deref(),
            Some("exit code 0")
        );
    }

    #[test]
    fn another_exit_code_fails_with_the_end_of_the_output() {
        let runner = FakeRunner::new(ScriptEnding::Exited(3), "1\n2\n3\n4\n5\n6\n7");
        let outcome = apply(
            &ScriptSetting::new(ScriptLanguage::Batch, "exit 3"),
            &runner,
        );
        assert_eq!(outcome.status, StepStatus::Failed);
        assert_eq!(
            outcome.message.as_deref(),
            Some("exit code 3: 3 | 4 | 5 | 6 | 7")
        );

        let long = "x".repeat(1000);
        let runner = FakeRunner::new(ScriptEnding::Exited(1), &long);
        let message = apply(
            &ScriptSetting::new(ScriptLanguage::Batch, "exit 1"),
            &runner,
        )
        .message
        .unwrap();
        assert!(message.starts_with("exit code 1: …xxx"), "{message}");
        assert_eq!(
            message.chars().count(),
            "exit code 1: …".chars().count() + 400
        );
    }

    #[test]
    fn a_timeout_fails_the_step() {
        let runner = FakeRunner::new(ScriptEnding::TimedOut, "waiting");
        let setting = ScriptSetting {
            timeout_seconds: 2,
            ..ScriptSetting::new(ScriptLanguage::Batch, "pause")
        };
        let outcome = apply(&setting, &runner);
        assert_eq!(outcome.status, StepStatus::Failed);
        assert_eq!(
            outcome.message.as_deref(),
            Some("ended after the timeout of 2 s: waiting")
        );
    }

    #[test]
    fn no_script_is_skipped_and_errors_fail_without_running() {
        let runner = FakeRunner::new(ScriptEnding::Exited(0), "");
        let outcome = apply(
            &ScriptSetting::new(ScriptLanguage::Batch, " \r\n "),
            &runner,
        );
        assert_eq!(outcome, StepOutcome::skipped());

        let invalid = ScriptSetting {
            timeout_seconds: 0,
            ..ScriptSetting::new(ScriptLanguage::Batch, "echo")
        };
        assert_eq!(apply(&invalid, &runner).status, StepStatus::Failed);
        assert!(runner.ran.borrow().is_empty());

        let broken = FakeRunner {
            answer: Err("no command processor".to_owned()),
            ran: RefCell::new(Vec::new()),
        };
        let outcome = apply(&ScriptSetting::new(ScriptLanguage::Batch, "echo"), &broken);
        assert_eq!(
            outcome,
            StepOutcome::failed("cannot run the script: no command processor")
        );
    }

    #[test]
    fn large_exit_codes_are_also_shown_in_hexadecimal() {
        assert_eq!(exit_code(0), "0");
        assert_eq!(exit_code(65535), "65535");
        assert_eq!(exit_code(-1_073_741_510), "-1073741510 (0xC000013A)");
        assert_eq!(exit_code(65536), "65536 (0x00010000)");
    }
}
