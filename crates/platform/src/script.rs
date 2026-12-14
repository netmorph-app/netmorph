// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Scripts of the user.
//!
//! A script runs in the session of the user with the rights of the calling
//! program, so the app and the command line apply the settings
//! `script-before` and `script-after` themselves, through [`apply`]. The
//! service never runs scripts. Details in
//! `docs/workplace.md#scripts-and-programs`.

use std::io;
use std::time::Duration;

use netmorph_core::activation::StepOutcome;
use netmorph_core::script::{self, ScriptLanguage, ScriptRun, ScriptRunner, ScriptSetting};

use crate::imp;

/// Runs a script without a window and waits for its end, at most
/// `timeout`; after that the script and the programs it started are ended.
///
/// On systems without an implementation the error kind is
/// [`io::ErrorKind::Unsupported`].
pub fn run(language: ScriptLanguage, script: &str, timeout: Duration) -> io::Result<ScriptRun> {
    imp::script::run(language, script, timeout)
}

/// Runs scripts in this session for [`netmorph_core::script::apply`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SessionScripts;

impl ScriptRunner for SessionScripts {
    fn run(
        &self,
        language: ScriptLanguage,
        script: &str,
        timeout: Duration,
    ) -> Result<ScriptRun, String> {
        run(language, script, timeout).map_err(|error| error.to_string())
    }
}

/// Runs the script of the setting in the session of the calling user.
/// Blocks until the script ends or its timeout; call it on a thread for
/// blocking work.
pub fn apply(setting: &ScriptSetting) -> StepOutcome {
    script::apply(setting, &SessionScripts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(windows))]
    fn other_systems_are_not_supported() {
        let error = run(ScriptLanguage::Batch, "exit 0", Duration::from_secs(1)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
    }

    #[cfg(windows)]
    mod windows {
        use std::time::Instant;

        use netmorph_core::activation::StepStatus;
        use netmorph_core::script::ScriptEnding;

        use super::*;

        const TIMEOUT: Duration = Duration::from_secs(60);

        #[test]
        fn a_batch_file_reports_exit_code_and_output() {
            let run = run(
                ScriptLanguage::Batch,
                "@echo off\necho first\necho second 1>&2\nexit /b 7",
                TIMEOUT,
            )
            .unwrap();
            assert_eq!(run.ending, ScriptEnding::Exited(7));
            assert!(run.output.contains("first"), "{run:?}");
            assert!(run.output.contains("second"), "{run:?}");

            let run = run_ok(ScriptLanguage::Batch, "@echo off\necho done");
            assert_eq!(run.output.trim(), "done");
        }

        #[test]
        fn a_batch_file_keeps_labels_and_text_beyond_ascii() {
            // Labels need Windows line ends, the text the UTF-8 code page.
            let run = run_ok(
                ScriptLanguage::Batch,
                "@echo off\ngoto end\necho skipped\n:end\necho Grüße aus Köln",
            );
            assert_eq!(run.output.trim(), "Grüße aus Köln");
        }

        #[test]
        fn a_powershell_script_reports_exit_code_and_output() {
            let run = run(
                ScriptLanguage::Powershell,
                "Write-Output 'Grüße'\nexit 5",
                TIMEOUT,
            )
            .unwrap();
            assert_eq!(run.ending, ScriptEnding::Exited(5));
            assert_eq!(run.output.trim(), "Grüße");

            let thrown = super::run(ScriptLanguage::Powershell, "throw 'broken'", TIMEOUT).unwrap();
            assert_eq!(thrown.ending, ScriptEnding::Exited(1));
            assert!(thrown.output.contains("broken"), "{thrown:?}");
        }

        #[test]
        fn a_script_that_runs_too_long_is_ended_with_what_it_started() {
            let start = Instant::now();
            // The ping is a program the script starts and waits for.
            let run = run(
                ScriptLanguage::Batch,
                "@echo off\necho waiting\nping -n 60 127.0.0.1 >nul",
                Duration::from_secs(2),
            )
            .unwrap();
            assert_eq!(run.ending, ScriptEnding::TimedOut);
            assert_eq!(run.output.trim(), "waiting");
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "{:?}",
                start.elapsed()
            );
        }

        #[test]
        fn the_step_names_exit_code_and_output() {
            let outcome = apply(&ScriptSetting::new(
                ScriptLanguage::Batch,
                "@echo off\necho no route\nexit /b 2",
            ));
            assert_eq!(outcome.status, StepStatus::Failed);
            assert_eq!(outcome.message.as_deref(), Some("exit code 2: no route"));

            let outcome = apply(&ScriptSetting::new(ScriptLanguage::Powershell, "'ok'"));
            assert_eq!(outcome.status, StepStatus::Succeeded);
            assert_eq!(outcome.message.as_deref(), Some("exit code 0: ok"));
        }

        #[test]
        fn the_file_of_the_script_is_removed() {
            let run = run_ok(ScriptLanguage::Batch, "@echo off\necho %~f0");
            let path = std::path::PathBuf::from(run.output.trim());
            assert!(path.is_absolute(), "{run:?}");
            assert_eq!(path.extension().unwrap(), "cmd");
            assert!(!path.exists(), "{path:?}");
        }

        fn run_ok(language: ScriptLanguage, script: &str) -> ScriptRun {
            let run = run(language, script, TIMEOUT).unwrap();
            assert_eq!(run.ending, ScriptEnding::Exited(0), "{run:?}");
            run
        }
    }
}
