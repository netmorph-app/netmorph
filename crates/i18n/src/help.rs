// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Help and error messages of the command lines in the language of
//! [`language`](crate::language).
//!
//! The English help is the documentation of the commands and arguments, as
//! `clap` takes it. The texts for both languages are in the locale files
//! under `help-<program>.<command>` and `help-<program>.<command>--<argument>`,
//! with `program` for the program itself. [`differences`] lists for a test
//! of the program where the documentation and the English text differ.

use std::ffi::OsString;

use clap::builder::StyledStr;
use clap::error::{ContextKind, ContextValue, ErrorKind};
use clap::{Arg, ArgAction, ArgMatches, Command, CommandFactory, FromArgMatches};

use crate::tr;

/// Name of the program itself in the keys.
const PROGRAM: &str = "program";

/// Name of the command and of the option for the help.
const HELP: &str = "help";

/// Parses the arguments, as `Parser::try_parse_from` with help and messages
/// in the language of now.
pub fn parse<P, I>(arguments: I) -> Result<P, Failure>
where
    P: CommandFactory + FromArgMatches,
    I: IntoIterator,
    I::Item: Into<OsString>,
{
    let command = localize(P::command());
    let arguments = without_help_command(&command, arguments.into_iter().map(Into::into).collect());
    command
        .try_get_matches_from(arguments)
        .and_then(|matches: ArgMatches| P::from_arg_matches(&matches))
        .map_err(Failure)
}

/// `help <command>` as `<command> --help`: the command `help` is in the list
/// of the commands, but the programs do not know it.
fn without_help_command(command: &Command, mut arguments: Vec<OsString>) -> Vec<OsString> {
    let mut command = command;
    for index in 1..arguments.len() {
        let name = arguments[index].clone();
        if name == HELP && command.find_subcommand(HELP).is_some() {
            arguments.remove(index);
            arguments.push(OsString::from("--help"));
            break;
        }
        match command
            .get_subcommands()
            .find(|known| name == known.get_name())
        {
            Some(subcommand) => command = subcommand,
            None => break,
        }
    }
    arguments
}

/// Why [`parse`] gives no arguments; also asking for the help or the version.
#[derive(Debug)]
pub struct Failure(clap::Error);

impl Failure {
    /// Whether the arguments are wrong, rather than asking for help.
    pub fn is_error(&self) -> bool {
        self.0.use_stderr()
    }

    /// Prints the help to stdout or the message to stderr.
    pub fn print(&self) {
        match message(&self.0) {
            Some(text) => eprintln!("{text}"),
            None => {
                let _ = self.0.print();
            }
        }
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match message(&self.0) {
            Some(text) => f.write_str(&text),
            None => write!(f, "{}", self.0.render()),
        }
    }
}

/// The message for an error of the arguments; `None` for help, version and
/// what has no text of its own.
fn message(error: &clap::Error) -> Option<String> {
    let context = |kind| match error.get(kind)? {
        ContextValue::String(text) => Some(text.clone()),
        ContextValue::Strings(texts) => Some(texts.join(", ")),
        ContextValue::StyledStr(text) => Some(text.to_string()),
        ContextValue::StyledStrs(texts) => Some(
            texts
                .iter()
                .map(StyledStr::to_string)
                .collect::<Vec<_>>()
                .join(", "),
        ),
        ContextValue::Number(number) => Some(number.to_string()),
        _ => None,
    };
    let argument = || context(ContextKind::InvalidArg);
    let mut text = match error.kind() {
        ErrorKind::UnknownArgument => {
            tr!("help.unknown-argument", argument = argument()?)
        }
        ErrorKind::InvalidSubcommand => tr!(
            "help.unknown-command",
            command = context(ContextKind::InvalidSubcommand)?
        ),
        ErrorKind::MissingSubcommand => tr!("help.missing-command").to_owned(),
        ErrorKind::MissingRequiredArgument => {
            tr!("help.missing-argument", argument = argument()?)
        }
        ErrorKind::ArgumentConflict => match context(ContextKind::PriorArg) {
            Some(other) if Some(&other) != argument().as_ref() => {
                tr!("help.conflict", argument = argument()?, other)
            }
            _ => tr!("help.given-twice", argument = argument()?),
        },
        ErrorKind::InvalidValue | ErrorKind::ValueValidation | ErrorKind::TooFewValues => {
            match context(ContextKind::InvalidValue).filter(|value| !value.is_empty()) {
                Some(value) => tr!("help.invalid-value", value, argument = argument()?),
                None => tr!("help.missing-value", argument = argument()?),
            }
        }
        _ => return None,
    };
    for (kind, heading) in [
        (ContextKind::ValidValue, tr!("help.possible-values")),
        (ContextKind::ValidSubcommand, tr!("help.commands")),
        (ContextKind::SuggestedValue, tr!("help.similar")),
        (ContextKind::SuggestedSubcommand, tr!("help.similar")),
        (ContextKind::SuggestedArg, tr!("help.similar")),
    ] {
        if let Some(values) = context(kind).filter(|values| !values.is_empty()) {
            text.push_str(&format!("\n  {heading}: {values}"));
        }
    }
    Some(format!(
        "{}: {text}\n\n{}",
        tr!("help.error"),
        tr!("help.more")
    ))
}

/// The command with help in the language of now.
pub fn localize(command: Command) -> Command {
    let section = format!("help-{}", command.get_name());
    localize_command(command, &section, &[], true)
}

fn localize_command(command: Command, section: &str, path: &[String], root: bool) -> Command {
    let style = *command.get_styles().get_usage();
    let template = format!(
        "{{before-help}}{{about-with-newline}}\n{style}{}{style:#} {{usage}}\n\n{{all-args}}{{after-help}}",
        tr!("help.usage")
    );
    let mut command = command
        .help_template(template)
        .subcommand_help_heading(tr!("help.commands"))
        .disable_help_flag(true)
        .disable_help_subcommand(true)
        .disable_version_flag(true)
        .arg(
            Arg::new(HELP)
                .short('h')
                .long(HELP)
                .action(ArgAction::Help)
                .help(tr!("help.print-help")),
        );
    if root {
        command = command.arg(
            Arg::new("version")
                .short('V')
                .long("version")
                .action(ArgAction::Version)
                .help(tr!("help.print-version")),
        );
    }
    if let Some(text) = crate::lookup(&command_key(section, path)) {
        let (short, long) = split(text);
        command = command.about(short);
        if let Some(long) = long {
            command = command.long_about(long);
        }
    }
    let command = command
        .mut_args(|argument| localize_argument(argument, section, path))
        .mut_subcommands(|subcommand| {
            let mut path = path.to_vec();
            path.push(subcommand.get_name().to_owned());
            localize_command(subcommand, section, &path, false)
        });
    if command.has_subcommands() {
        command.subcommand(Command::new(HELP).about(tr!("help.help-command")))
    } else {
        command
    }
}

fn localize_argument(mut argument: Arg, section: &str, path: &[String]) -> Arg {
    let mut help = match crate::lookup(&argument_key(section, path, &argument)) {
        Some(text) => split(text).0.to_owned(),
        None => argument
            .get_help()
            .map(StyledStr::to_string)
            .unwrap_or_default(),
    };
    // Values and defaults follow the text, as `clap` writes them in English.
    let takes_value = argument.get_action().takes_values();
    let values: Vec<String> = argument
        .get_possible_values()
        .iter()
        .filter(|value| !value.is_hide_set())
        .map(|value| value.get_name().to_owned())
        .collect();
    let defaults: Vec<String> = argument
        .get_default_values()
        .iter()
        .map(|value| value.to_string_lossy().into_owned())
        .collect();
    for (heading, values) in [
        (tr!("help.default"), defaults),
        (tr!("help.possible-values"), values),
    ] {
        if takes_value && !values.is_empty() {
            help.push_str(&format!(" [{heading}: {}]", values.join(", ")));
        }
    }
    let heading = if argument.is_positional() {
        tr!("help.arguments")
    } else {
        tr!("help.options")
    };
    argument = argument.help(help).help_heading(heading);
    if takes_value {
        argument = argument.hide_default_value(true).hide_possible_values(true);
    }
    argument
}

/// A text as `clap` splits the documentation: the first paragraph without
/// its full stop and, if there are more, the whole.
fn split(text: &str) -> (&str, Option<&str>) {
    match text.split_once("\n\n") {
        Some((first, _)) => (without_stop(first), Some(text)),
        None => (without_stop(text), None),
    }
}

fn without_stop(text: &str) -> &str {
    match text.strip_suffix('.') {
        Some(rest) if !rest.ends_with('.') => rest,
        _ => text,
    }
}

fn command_key(section: &str, path: &[String]) -> String {
    if path.is_empty() {
        format!("{section}.{PROGRAM}")
    } else {
        format!("{section}.{}", path.join("-"))
    }
}

fn argument_key(section: &str, path: &[String], argument: &Arg) -> String {
    let id = argument.get_id().as_str().replace('_', "-");
    format!("{}--{id}", command_key(section, path))
}

/// Where the documentation of the commands and arguments differs from the
/// English texts, as `key: documentation`; also texts without a command or
/// argument. Empty if all is well.
pub fn differences(command: &Command) -> Vec<String> {
    let section = format!("help-{}", command.get_name());
    let mut known = Vec::new();
    collect(command, &section, &[], &mut known);
    let mut differences: Vec<String> = known
        .iter()
        .filter(|(key, text)| {
            crate::with_language(crate::Language::English, || crate::lookup(key)).is_none_or(
                |known| {
                    let (short, long) = split(known);
                    long.unwrap_or(short) != text
                },
            )
        })
        .map(|(key, text)| format!("{key}: {text}"))
        .collect();
    let prefix = format!("{section}.");
    differences.extend(
        crate::keys()
            .filter(|key| key.starts_with(&prefix) && !known.iter().any(|(known, _)| known == key))
            .map(|key| format!("{key}: no such command or argument")),
    );
    differences
}

fn collect(command: &Command, section: &str, path: &[String], texts: &mut Vec<(String, String)>) {
    let about = command.get_long_about().or(command.get_about());
    texts.push((
        command_key(section, path),
        about.map(StyledStr::to_string).unwrap_or_default(),
    ));
    for argument in command.get_arguments() {
        let help = argument.get_long_help().or(argument.get_help());
        texts.push((
            argument_key(section, path, argument),
            help.map(StyledStr::to_string).unwrap_or_default(),
        ));
        for value in argument.get_possible_values() {
            if let Some(help) = value.get_help() {
                // Not shown: the name of a value speaks for itself.
                texts.push((
                    format!(
                        "{}={}",
                        argument_key(section, path, argument),
                        value.get_name()
                    ),
                    help.to_string(),
                ));
            }
        }
    }
    for subcommand in command.get_subcommands() {
        let mut path = path.to_vec();
        path.push(subcommand.get_name().to_owned());
        collect(subcommand, section, &path, texts);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Language, with_language};

    #[derive(Debug, clap::Parser)]
    #[command(name = "sample", version = "1")]
    struct Sample {
        /// Number of things.
        #[arg(long, default_value_t = 3)]
        count: u32,
        #[command(subcommand)]
        command: Option<Sub>,
    }

    #[derive(Debug, Clone, PartialEq, clap::Subcommand)]
    enum Sub {
        /// Runs it.
        Run {
            /// What to run.
            #[arg(value_parser = ["a", "b"])]
            name: String,
        },
    }

    fn failure(arguments: &[&str]) -> String {
        parse::<Sample, _>(std::iter::once("sample").chain(arguments.iter().copied()))
            .unwrap_err()
            .to_string()
    }

    #[test]
    fn help_has_no_english_heading_in_german() {
        with_language(Language::German, || {
            let help = failure(&["--help"]);
            for part in [
                "Aufruf: sample",
                "Befehle:",
                "Optionen:",
                "[Standard: 3]",
                "Hilfe",
                "Version",
            ] {
                assert!(help.contains(part), "{part} in {help}");
            }
            for part in ["Usage", "Commands:", "Options:", "default", "Print"] {
                assert!(!help.contains(part), "{part} in {help}");
            }
            let help = failure(&["run", "--help"]);
            assert!(help.contains("Argumente:"), "{help}");
            assert!(help.contains("[Mögliche Werte: a, b]"), "{help}");
        });
    }

    #[test]
    fn errors_are_in_the_language_of_now() {
        for (arguments, english, german) in [
            (&["--color"][..], "unknown argument", "unbekanntes Argument"),
            (&["walk"], "unknown command", "unbekannter Befehl"),
            (&["run"], "missing", "fehlt"),
            (&["run", "c"], "invalid value", "ungültiger Wert"),
            (&["--count", "x"], "invalid value", "ungültiger Wert"),
            (&["--count"], "needs a value", "braucht einen Wert"),
        ] {
            let text = failure(arguments);
            assert!(text.contains(english), "{text}");
            let text = with_language(Language::German, || failure(arguments));
            assert!(text.contains(german), "{text}");
            assert!(text.starts_with("Fehler: "), "{text}");
        }
    }

    #[test]
    fn help_is_also_a_command() {
        let help = failure(&["help"]);
        assert_eq!(help, failure(&["--help"]));
        assert!(
            help.contains("Print this help or that of a command"),
            "{help}"
        );
        assert_eq!(failure(&["help", "run"]), failure(&["run", "--help"]));
        // Not where `help` is a value.
        assert!(failure(&["run", "help"]).contains("invalid value"));
    }

    #[test]
    fn arguments_are_parsed_in_every_language() {
        for language in Language::ALL {
            let sample: Sample =
                with_language(language, || parse(["sample", "--count", "5", "run", "a"])).unwrap();
            assert_eq!(sample.count, 5);
            assert_eq!(
                sample.command,
                Some(Sub::Run {
                    name: "a".to_owned()
                })
            );
        }
    }

    #[test]
    fn differences_are_reported() {
        use clap::CommandFactory as _;
        let differences = differences(&Sample::command());
        assert!(
            differences.contains(&"help-sample.run--name: What to run".to_owned()),
            "{differences:?}"
        );
    }
}
