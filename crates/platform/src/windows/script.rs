// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Runs a script of the user with the command processor or Windows
//! PowerShell.
//!
//! The text goes into a file in the temporary folder of the user, which is
//! removed after the run. The script runs without a window in a job, so that
//! a timeout ends it together with the programs it started. Its output is
//! read while it runs.

use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write as _};
use std::os::windows::io::AsRawHandle as _;
use std::os::windows::process::CommandExt as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, TerminateJobObject,
};
use windows::Win32::System::Threading::{CREATE_NO_WINDOW, WaitForSingleObject};
use windows::core::PCWSTR;

use netmorph_core::script::{ScriptEnding, ScriptLanguage, ScriptRun};

use super::util::{console_text, owned, system_directory};

/// Most bytes kept of the output of a script: its end.
const MAX_OUTPUT: usize = 64 * 1024;

/// How long the output is read after the script ended. A program the
/// script started may hold the pipe open for as long as it runs.
const OUTPUT_GRACE: Duration = Duration::from_secs(2);

/// Exit code given to a script that is ended after its timeout.
const TIMEOUT_EXIT_CODE: u32 = 1;

/// Counts the script files of this process, for their names.
static NEXT_FILE: AtomicU32 = AtomicU32::new(0);

/// Runs the script and waits for its end, at most `timeout`.
pub(crate) fn run(
    language: ScriptLanguage,
    script: &str,
    timeout: Duration,
) -> io::Result<ScriptRun> {
    let file = ScriptFile::create(language, script)?;
    let system = system_directory()?;
    let mut command = match language {
        ScriptLanguage::Batch => {
            let mut command = Command::new(system.join("cmd.exe"));
            // The file is UTF-8, so the command processor reads it with
            // that code page. With /s it removes the outer quotes only.
            command.raw_arg(format!(
                "/d /s /c \"chcp 65001 >nul & \"{}\"\"",
                file.path.display()
            ));
            command
        }
        ScriptLanguage::Powershell => {
            let mut command = Command::new(system.join(r"WindowsPowerShell\v1.0\powershell.exe"));
            command
                .args([
                    "-NoLogo",
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                ])
                .arg(&file.path);
            command
        }
    };
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()?;
    let process = HANDLE(child.as_raw_handle());

    // The job takes the script and every program it starts from now on.
    // Without a job only the script itself can be ended.
    // SAFETY: No attributes and no name are passed.
    let job = unsafe { CreateJobObjectW(None, PCWSTR::null()) }
        .ok()
        .map(owned)
        .filter(|job| {
            // SAFETY: Both handles are valid and owned here.
            unsafe { AssignProcessToJobObject(HANDLE(job.as_raw_handle()), process) }.is_ok()
        });

    let output = Arc::new(Mutex::new(Vec::new()));
    let (done, readers) = mpsc::channel::<()>();
    let pipes: [Option<Box<dyn Read + Send>>; 2] = [
        child.stdout.take().map(|pipe| Box::new(pipe) as _),
        child.stderr.take().map(|pipe| Box::new(pipe) as _),
    ];
    let mut reading = 0;
    for pipe in pipes.into_iter().flatten() {
        let output = Arc::clone(&output);
        let done = done.clone();
        thread::spawn(move || {
            collect(pipe, &output);
            let _ = done.send(());
        });
        reading += 1;
    }
    drop(done);

    let milliseconds = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX - 1);
    // SAFETY: process is the valid handle of the child, which lives until
    // the end of this function.
    let waited = unsafe { WaitForSingleObject(process, milliseconds) };
    let ending = if waited == WAIT_OBJECT_0 {
        ScriptEnding::Exited(child.wait()?.code().unwrap_or(-1))
    } else if waited == WAIT_TIMEOUT {
        let ended_job = job.as_ref().is_some_and(|job| {
            // SAFETY: job is a valid job handle owned here.
            unsafe { TerminateJobObject(HANDLE(job.as_raw_handle()), TIMEOUT_EXIT_CODE) }.is_ok()
        });
        if !ended_job {
            child.kill()?;
        }
        child.wait()?;
        ScriptEnding::TimedOut
    } else {
        let error = io::Error::last_os_error();
        let _ = child.kill();
        return Err(error);
    };

    for _ in 0..reading {
        if readers.recv_timeout(OUTPUT_GRACE).is_err() {
            break;
        }
    }
    let bytes = output
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    Ok(ScriptRun {
        ending,
        output: console_text(&bytes),
    })
}

/// Reads a pipe to its end and keeps the last [`MAX_OUTPUT`] bytes.
fn collect(mut pipe: impl Read, output: &Mutex<Vec<u8>>) {
    let mut chunk = [0_u8; 4096];
    loop {
        match pipe.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(count) => {
                let mut output = output.lock().unwrap_or_else(PoisonError::into_inner);
                output.extend_from_slice(&chunk[..count]);
                if output.len() > MAX_OUTPUT {
                    let surplus = output.len() - MAX_OUTPUT;
                    output.drain(..surplus);
                }
            }
        }
    }
}

/// The file of a script, removed when dropped.
struct ScriptFile {
    path: PathBuf,
}

impl ScriptFile {
    /// Writes the script into a new file in the temporary folder of the
    /// user: UTF-8 with Windows line ends, for PowerShell with a byte
    /// order mark, without which it reads the file in the ANSI code page.
    fn create(language: ScriptLanguage, script: &str) -> io::Result<Self> {
        let text = script.replace("\r\n", "\n").replace('\n', "\r\n");
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |time| time.subsec_nanos());
        let path = std::env::temp_dir().join(format!(
            "netmorph-{}-{}-{nanos}{}",
            std::process::id(),
            NEXT_FILE.fetch_add(1, Ordering::Relaxed),
            language.extension()
        ));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        let created = Self { path };
        if language == ScriptLanguage::Powershell {
            file.write_all(b"\xEF\xBB\xBF")?;
        }
        file.write_all(text.as_bytes())?;
        if !text.ends_with("\r\n") {
            file.write_all(b"\r\n")?;
        }
        Ok(created)
    }
}

impl Drop for ScriptFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}
