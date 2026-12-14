// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Programs of the user session: starting them and ending their processes.
//!
//! Programs run in the session of the user with the rights of the calling
//! program, so the app and the command line apply the settings
//! `stop-programs` and `start-programs` themselves, through [`apply_stop`]
//! and [`apply_start`]. The service never starts programs. Details in
//! `docs/workplace.md#scripts-and-programs`.

use std::io;
use std::time::Duration;

use netmorph_core::activation::StepOutcome;
use netmorph_core::programs::{
    self, Launch, Processes, ProgramLauncher, ProgramStart, StartProgramsSetting,
    StopProgramsSetting, Stopped,
};

use crate::imp;

/// Starts a program in the session of the user and waits for its end if it
/// asks for that. A program that is to run with administrator rights is
/// started after the prompt of the system.
///
/// On systems without an implementation the error kind is
/// [`io::ErrorKind::Unsupported`].
pub fn start(program: &ProgramStart) -> io::Result<Launch> {
    imp::programs::start(program)
}

/// Ends the processes of a program, named by file name or path, in the
/// session of the user: asks their windows to close, waits at most `grace`
/// and ends those that still run.
pub fn stop(process: &str, grace: Duration) -> io::Result<Stopped> {
    imp::programs::stop(process, grace)
}

/// The programs of this session for [`netmorph_core::programs::start`] and
/// [`netmorph_core::programs::stop`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SessionPrograms;

impl ProgramLauncher for SessionPrograms {
    fn start(&self, program: &ProgramStart) -> Result<Launch, String> {
        start(program).map_err(|error| error.to_string())
    }
}

impl Processes for SessionPrograms {
    fn stop(&self, process: &str, grace: Duration) -> Result<Stopped, String> {
        stop(process, grace).map_err(|error| error.to_string())
    }
}

/// Starts the programs of the setting in the session of the calling user.
/// Blocks while a program is waited for; call it on a thread for blocking
/// work.
pub fn apply_start(setting: &StartProgramsSetting) -> StepOutcome {
    programs::start(setting, &SessionPrograms)
}

/// Ends the programs of the setting in the session of the calling user.
/// Blocks while programs close; call it on a thread for blocking work.
pub fn apply_stop(setting: &StopProgramsSetting) -> StepOutcome {
    programs::stop(setting, &SessionPrograms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(windows))]
    fn other_systems_are_not_supported() {
        assert_eq!(
            start(&ProgramStart::new("true")).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
        assert_eq!(
            stop("true", Duration::ZERO).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
    }

    #[cfg(windows)]
    mod windows {
        use std::path::PathBuf;

        use netmorph_core::activation::StepStatus;
        use netmorph_core::programs::{ProgramStop, WindowState};

        use super::*;

        fn hidden(path: &str, arguments: &str, wait_seconds: Option<u32>) -> ProgramStart {
            ProgramStart {
                arguments: arguments.to_owned(),
                window: WindowState::Hidden,
                wait_seconds,
                ..ProgramStart::new(path)
            }
        }

        /// Name of the test below that only waits, as the test program
        /// knows it.
        const HELPER: &str = "programs::tests::windows::helper_waits_to_be_ended";

        /// Not a test: the process the test below starts and ends. It is
        /// this test program, started again to run only this function, so
        /// that ending it by name or path meets no other program.
        #[test]
        #[ignore = "helper process of the test that ends programs"]
        fn helper_waits_to_be_ended() {
            std::thread::sleep(Duration::from_secs(120));
        }

        /// This test program as a program to start and to end. Ends what is
        /// left of it when dropped.
        struct Helper(PathBuf);

        impl Helper {
            fn new() -> Self {
                Self(std::env::current_exe().unwrap())
            }

            fn path(&self) -> &str {
                self.0.to_str().unwrap()
            }

            fn name(&self) -> &str {
                self.0.file_name().unwrap().to_str().unwrap()
            }

            fn start(&self, wait_seconds: Option<u32>) -> Launch {
                let arguments = format!("--ignored --exact {HELPER}");
                start(&hidden(self.path(), &arguments, wait_seconds)).unwrap()
            }
        }

        impl Drop for Helper {
            fn drop(&mut self) {
                let _ = stop(self.path(), Duration::ZERO);
            }
        }

        #[test]
        fn a_program_is_waited_for_and_reports_its_exit_code() {
            let launch = start(&hidden(
                r"%SystemRoot%\System32\cmd.exe",
                "/c exit 3",
                Some(60),
            ));
            assert_eq!(launch.unwrap(), Launch::Exited(3));
            let launch = start(&hidden("cmd.exe", "/c exit 0", Some(60)));
            assert_eq!(launch.unwrap(), Launch::Exited(0));
        }

        #[test]
        fn a_program_that_is_missing_cannot_be_started() {
            let error = start(&hidden(r"C:\netmorph-no-such-program.exe", "", None)).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::NotFound, "{error}");

            let outcome = apply_start(&StartProgramsSetting {
                programs: vec![hidden(r"C:\netmorph-no-such-program.exe", "", None)],
            });
            assert_eq!(outcome.status, StepStatus::Failed);
            assert!(
                outcome
                    .message
                    .as_deref()
                    .is_some_and(|message| message.starts_with("netmorph-no-such-program.exe: ")),
                "{outcome:?}"
            );
        }

        /// One test for path and name, because both mean the same file:
        /// two tests would end the processes of each other.
        #[test]
        fn running_programs_are_ended_by_path_and_by_name() {
            let helper = Helper::new();
            // This process itself is never ended.
            assert_eq!(
                stop(helper.path(), Duration::ZERO).unwrap(),
                Stopped::default()
            );

            assert_eq!(helper.start(Some(1)), Launch::StillRunning);
            assert_eq!(helper.start(None), Launch::Started);
            // A hidden program has no window to ask, so the time to close
            // is not waited.
            let stopped = stop(&helper.path().to_uppercase(), Duration::from_secs(30)).unwrap();
            assert_eq!(
                stopped,
                Stopped {
                    closed: 0,
                    ended: 2
                }
            );
            assert_eq!(
                stop(helper.path(), Duration::ZERO).unwrap(),
                Stopped::default()
            );

            assert_eq!(helper.start(None), Launch::Started);
            let setting = StopProgramsSetting {
                programs: vec![
                    ProgramStop::new("netmorph-no-such-program"),
                    ProgramStop {
                        grace_seconds: 0,
                        ..ProgramStop::new(helper.name())
                    },
                ],
            };
            let outcome = apply_stop(&setting);
            assert_eq!(outcome.status, StepStatus::Succeeded, "{outcome:?}");
            assert_eq!(outcome.message, Some(format!("{} ended", helper.name())));
            assert_eq!(apply_stop(&setting), StepOutcome::skipped());
        }
    }
}
