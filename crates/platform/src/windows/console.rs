// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Runs a program of the console and hands on its output while it runs.
//!
//! The program is started by its full path in the system folder, without a
//! window and without a command processor. It runs in a job that ends with
//! its handle, so a program still running when netmorph ends goes with it.

use std::io::{self, Read};
use std::os::windows::io::{AsRawHandle as _, OwnedHandle};
use std::os::windows::process::CommandExt as _;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::core::PCWSTR;

use netmorph_core::console::{Ending, OutputLine, Tool};

use super::util::{console_text, owned, system_directory};

/// How often the run looks for a stop and the end of the program while no
/// output arrives.
const POLL: Duration = Duration::from_millis(50);

/// How long the output is read after the program ended.
const OUTPUT_GRACE: Duration = Duration::from_secs(2);

/// Most lines handed on at once, so that a stop is noticed in a flood of
/// output.
const MAX_BATCH: usize = 500;

/// A line without an end is handed on as finished after this many bytes.
const MAX_LINE: usize = 16 * 1024;

/// Exit code given to a program the user stopped.
const STOP_EXIT_CODE: u32 = 1;

/// Runs the program and waits for its end.
pub(crate) fn run(
    tool: Tool,
    arguments: &[String],
    stop: &AtomicBool,
    output: &mut dyn FnMut(Vec<OutputLine>),
) -> io::Result<Ending> {
    let program = system_directory()?.join(tool.file_name());
    // Output and errors share one pipe, so that their lines keep the order
    // the program wrote them in.
    let (pipe, writer) = io::pipe()?;
    let mut command = Command::new(program);
    command
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(writer.try_clone()?)
        .stderr(writer)
        .creation_flags(CREATE_NO_WINDOW.0);
    let mut child = command.spawn()?;
    // The command holds the writing end; the pipe ends only once the
    // program is the last one that has it.
    drop(command);
    let job = job_for(&child);

    let (sender, lines) = mpsc::channel::<OutputLine>();
    thread::spawn(move || read_lines(pipe, &sender));

    let mut reading = true;
    let mut stopped = false;
    let mut exited: Option<Instant> = None;
    loop {
        if reading {
            match lines.recv_timeout(POLL) {
                Ok(first) => {
                    let mut batch = vec![first];
                    batch.extend(lines.try_iter().take(MAX_BATCH - 1));
                    output(batch);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => reading = false,
            }
        } else {
            thread::sleep(POLL);
        }
        if exited.is_none() {
            // Read before asking for the end: a program that ended before
            // the stop keeps its exit code.
            let asked = stop.load(Ordering::Relaxed);
            if child.try_wait()?.is_some() {
                exited = Some(Instant::now());
            } else if asked && !stopped {
                stopped = true;
                end(job.as_ref(), &mut child);
            }
        }
        // A program started by this one may hold the pipes open.
        if exited.is_some_and(|at| !reading || at.elapsed() > OUTPUT_GRACE) {
            break;
        }
    }
    let status = child.wait()?;
    Ok(if stopped {
        Ending::Stopped
    } else {
        Ending::Exited(status.code().unwrap_or(-1))
    })
}

/// A job with the program that ends everything in it when its handle is
/// closed, also when netmorph ends without closing it. `None` if the system
/// refuses; then only the program itself can be ended.
fn job_for(child: &Child) -> Option<OwnedHandle> {
    // SAFETY: No attributes and no name are passed.
    let job = unsafe { CreateJobObjectW(None, PCWSTR::null()) }
        .ok()
        .map(owned)?;
    let handle = HANDLE(job.as_raw_handle());
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    let size = u32::try_from(size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>()).ok()?;
    // Without the limit the job still ends the program on a stop.
    // SAFETY: handle is a valid job; limits is a readable structure of the
    // class and size passed.
    let _ = unsafe {
        SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size,
        )
    };
    // SAFETY: Both handles are valid and owned by the caller and this
    // function.
    unsafe { AssignProcessToJobObject(handle, HANDLE(child.as_raw_handle())) }.ok()?;
    Some(job)
}

/// Ends the program and what it started.
fn end(job: Option<&OwnedHandle>, child: &mut Child) {
    let ended = job.is_some_and(|job| {
        // SAFETY: job is a valid job handle owned by the caller.
        unsafe { TerminateJobObject(HANDLE(job.as_raw_handle()), STOP_EXIT_CODE) }.is_ok()
    });
    if !ended {
        // The program may have ended by itself just now.
        let _ = child.kill();
    }
}

/// Reads a pipe to its end and sends its lines. A line without its end is
/// sent as far as it is after each reading, so that the times of a hop of
/// `tracert` appear one by one.
fn read_lines(mut pipe: impl Read, lines: &mpsc::Sender<OutputLine>) {
    let send = |bytes: &[u8], complete: bool| {
        lines
            .send(OutputLine {
                text: line_text(bytes),
                complete,
            })
            .is_ok()
    };
    let mut line: Vec<u8> = Vec::new();
    let mut chunk = [0_u8; 4096];
    loop {
        let count = match pipe.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(count) => count,
        };
        for &byte in &chunk[..count] {
            if byte != b'\n' {
                line.push(byte);
            }
            if byte == b'\n' || line.len() >= MAX_LINE {
                if !send(&line, true) {
                    return;
                }
                line.clear();
            }
        }
        if !line_text(&line).is_empty() && !send(&line, false) {
            return;
        }
    }
    if !line.is_empty() {
        send(&line, true);
    }
}

/// The text of a line without the carriage returns at its end; some
/// programs write more than one.
fn line_text(bytes: &[u8]) -> String {
    let end = bytes
        .iter()
        .rposition(|&byte| byte != b'\r')
        .map_or(0, |last| last + 1);
    console_text(&bytes[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines_of(chunks: &[&[u8]]) -> Vec<(String, bool)> {
        /// Hands out one chunk per reading.
        struct Chunks(Vec<Vec<u8>>);
        impl Read for Chunks {
            fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
                if self.0.is_empty() {
                    return Ok(0);
                }
                let chunk = self.0.remove(0);
                buffer[..chunk.len()].copy_from_slice(&chunk);
                Ok(chunk.len())
            }
        }
        let (sender, lines) = mpsc::channel();
        read_lines(
            Chunks(chunks.iter().map(|chunk| chunk.to_vec()).collect()),
            &sender,
        );
        drop(sender);
        lines
            .iter()
            .map(|line| (line.text, line.complete))
            .collect()
    }

    fn line(text: &str, complete: bool) -> (String, bool) {
        (text.to_owned(), complete)
    }

    #[test]
    fn lines_end_at_the_line_feed() {
        assert_eq!(
            lines_of(&[b"first\r\nsecond\r\r\n\r\nlast"]),
            [
                line("first", true),
                line("second", true),
                line("", true),
                // The end of the output finishes the last line.
                line("last", false),
                line("last", true)
            ]
        );
    }

    #[test]
    fn unfinished_lines_come_again_with_more_text() {
        assert_eq!(
            lines_of(&[b"  1    <1 ms", b"    <1 ms", b"  192.168.0.1\r\n"]),
            [
                line("  1    <1 ms", false),
                line("  1    <1 ms    <1 ms", false),
                line("  1    <1 ms    <1 ms  192.168.0.1", true),
            ]
        );
        // A carriage return alone is no text yet.
        assert_eq!(
            lines_of(&[b"a\r", b"\n"]),
            [line("a", false), line("a", true)]
        );
        assert_eq!(lines_of(&[b"\r", b"\n"]), [line("", true)]);
    }

    #[test]
    fn text_of_the_console_code_page_is_read() {
        // No valid UTF-8; what it reads as depends on the code page.
        assert_eq!(
            lines_of(&[b"f\x81r\r\n"]),
            [line(&console_text(b"f\x81r"), true)]
        );
    }

    #[test]
    fn a_line_without_end_is_cut() {
        let long = vec![b'a'; MAX_LINE + 10];
        let lines: Vec<_> = lines_of(&[
            &long[..4096],
            &long[4096..8192],
            &long[8192..12288],
            &long[12288..16384],
            &long[16384..],
        ])
        .into_iter()
        .filter(|(_, complete)| *complete)
        .collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].0.len(), MAX_LINE);
        assert_eq!(lines[1].0.len(), 10);
    }
}
