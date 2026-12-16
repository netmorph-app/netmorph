// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Asks for a password in the console without showing what is typed.

use std::io::{self, IsTerminal as _, Write as _};

use netmorph_i18n::tr;

use crate::imp::password_prompt::EchoOff;

/// Shows `prompt` on stderr and reads a line from the console without echo.
/// Without a console the line comes from stdin, so that a script can pipe
/// the password; nothing is shown then. The end of the input is
/// [`io::ErrorKind::UnexpectedEof`].
pub fn read(prompt: &str) -> io::Result<String> {
    let stdin = io::stdin();
    if !stdin.is_terminal() {
        return read_line(&mut stdin.lock());
    }
    let mut stderr = io::stderr();
    write!(stderr, "{prompt}: ")?;
    stderr.flush()?;
    let line = {
        let _echo = EchoOff::new()?;
        read_line(&mut stdin.lock())
    };
    // The line break of the user was not shown either.
    writeln!(stderr)?;
    line
}

/// One line without its line break.
fn read_line(input: &mut impl io::BufRead) -> io::Result<String> {
    let mut line = String::new();
    if input.read_line(&mut line)? == 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            tr!("password-prompt.no-password-given"),
        ));
    }
    let end = line.trim_end_matches(['\r', '\n']).len();
    line.truncate(end);
    Ok(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_lose_only_their_line_break() {
        let mut input = &b" two words \r\nnext\nlast"[..];
        assert_eq!(read_line(&mut input).unwrap(), " two words ");
        assert_eq!(read_line(&mut input).unwrap(), "next");
        assert_eq!(read_line(&mut input).unwrap(), "last");
        assert_eq!(
            read_line(&mut input).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }
}
