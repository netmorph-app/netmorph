// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The programs of the console: `ping`, `tracert`, `nslookup`, `netstat`
//! and `ipconfig`.
//!
//! They run in the session of the user with the rights of the calling
//! program; the service never starts them. Details in
//! `docs/tools.md#console`.

use std::io;
use std::sync::atomic::AtomicBool;

use netmorph_core::console::{Ending, OutputLine, Tool};

use crate::imp;

/// Runs a program of the console without a window and waits for its end.
///
/// The arguments come from [`netmorph_core::console::Command::arguments`].
/// `output` gets the lines while the program runs; an unfinished line comes
/// again with more text. Setting `stop` ends the program and what it
/// started. Blocks until the end; call it on a thread for blocking work.
///
/// On systems without an implementation the error kind is
/// [`io::ErrorKind::Unsupported`].
pub fn run(
    tool: Tool,
    arguments: &[String],
    stop: &AtomicBool,
    output: &mut dyn FnMut(Vec<OutputLine>),
) -> io::Result<Ending> {
    imp::console::run(tool, arguments, stop, output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(windows))]
    fn other_systems_are_not_supported() {
        let error = run(Tool::Ipconfig, &[], &AtomicBool::new(false), &mut |_| {}).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
    }

    #[cfg(windows)]
    mod windows {
        use std::sync::atomic::Ordering;
        use std::time::{Duration, Instant};

        use netmorph_core::console::{Command, Ipconfig, Ping};

        use super::*;

        /// Runs a command and returns its end and its finished lines.
        fn run_command(command: &Command, stop: &AtomicBool) -> (Ending, Vec<String>) {
            run_watched(command, stop, |_| {})
        }

        /// Like [`run_command`]; `watch` sees every batch of lines first.
        fn run_watched(
            command: &Command,
            stop: &AtomicBool,
            mut watch: impl FnMut(&[OutputLine]),
        ) -> (Ending, Vec<String>) {
            let mut lines: Vec<String> = Vec::new();
            let mut open = false;
            let ending = run(
                command.tool(),
                &command.arguments("").unwrap(),
                stop,
                &mut |batch| {
                    watch(&batch);
                    for line in batch {
                        if std::mem::replace(&mut open, !line.complete) {
                            lines.pop();
                        }
                        lines.push(line.text);
                    }
                },
            )
            .unwrap();
            (ending, lines)
        }

        fn ping(target: &str) -> Ping {
            Ping {
                target: target.to_owned(),
                ..Ping::default()
            }
        }

        #[test]
        fn ipconfig_reports_its_output_and_exit_code() {
            let (ending, lines) = run_command(
                &Command::Ipconfig(Ipconfig::Summary),
                &AtomicBool::new(false),
            );
            assert_eq!(ending, Ending::Exited(0));
            assert!(
                lines.iter().any(|line| line.contains("Windows")),
                "{lines:?}"
            );
            assert!(lines.iter().all(|line| !line.contains('\r')), "{lines:?}");
        }

        #[test]
        fn ping_answers_from_the_loopback_address() {
            let command = Command::Ping(Ping {
                count: Some(1),
                ..ping("127.0.0.1")
            });
            let (ending, lines) = run_command(&command, &AtomicBool::new(false));
            assert_eq!(ending, Ending::Exited(0));
            assert!(
                lines
                    .iter()
                    .filter(|line| line.contains("127.0.0.1"))
                    .count()
                    >= 2,
                "{lines:?}"
            );
        }

        /// One `ping` to a name with a label that no name may have.
        fn unknown_host() -> Command {
            Command::Ping(Ping {
                count: Some(1),
                ..ping("no..such.host.invalid")
            })
        }

        #[test]
        fn a_failed_command_reports_its_exit_code() {
            let (ending, lines) = run_command(&unknown_host(), &AtomicBool::new(false));
            assert_eq!(ending, Ending::Exited(1));
            assert!(!lines.is_empty());
        }

        #[test]
        fn a_stop_after_the_end_keeps_the_exit_code() {
            let stop = AtomicBool::new(false);
            let (ending, _) = run_watched(&unknown_host(), &stop, |_| {
                // The program ends right after its message; the run learns
                // of the end and of the stop only after this call.
                if !stop.swap(true, Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_secs(1));
                }
            });
            assert!(stop.load(Ordering::Relaxed));
            assert_eq!(ending, Ending::Exited(1));
        }

        #[test]
        fn a_running_command_is_stopped() {
            let command = Command::Ping(Ping {
                until_stopped: true,
                ..ping("127.0.0.1")
            });
            let stop = AtomicBool::new(false);
            let start = Instant::now();
            let (ending, lines) = run_watched(&command, &stop, |batch| {
                // The first answer shows that the program runs.
                if batch.iter().any(|line| line.text.contains("127.0.0.1")) {
                    stop.store(true, Ordering::Relaxed);
                }
            });
            assert_eq!(ending, Ending::Stopped);
            assert!(!lines.is_empty());
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "{:?}",
                start.elapsed()
            );
        }
    }
}
