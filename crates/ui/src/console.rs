// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The console in the area "Tools": a form for `ping`, `tracert`,
//! `nslookup`, `netstat` and `ipconfig`, the command it makes and the output
//! of the programs that ran.
//!
//! The form keeps the texts of its fields as typed and makes a
//! [`Command`] from them; the application runs it and hands the output
//! back. Details in `docs/tools.md#console`.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use netmorph_core::console::{
    Command, CommandError, Ending, Family, Ipconfig, Netstat, Nslookup, OutputLine, Ping, Protocol,
    RecordType, Tool, Tracert, check_count, check_hops, check_size, check_timeout, command_line,
    is_target,
};
use netmorph_i18n::tr;

/// Most lines of output the console keeps; older ones go.
pub const MAX_CONSOLE_LINES: usize = 5000;

/// Most targets the console remembers for choosing them again.
pub const MAX_RECENT_TARGETS: usize = 8;

/// A text field of the form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ConsoleField {
    /// Host of `ping` and `tracert`, name of `nslookup`.
    Target,
    /// Number of requests of `ping`.
    Count,
    /// Payload of `ping` in bytes.
    Size,
    /// Time `ping` and `tracert` wait for an answer, in milliseconds.
    Timeout,
    /// Most hops of `tracert`.
    Hops,
    /// DNS server `nslookup` asks.
    Server,
    /// Further options of a program, as the user types them.
    Options(Tool),
}

impl ConsoleField {
    /// Every field, for creating the inputs.
    pub const ALL: [Self; 11] = [
        Self::Target,
        Self::Count,
        Self::Size,
        Self::Timeout,
        Self::Hops,
        Self::Server,
        Self::Options(Tool::Ping),
        Self::Options(Tool::Tracert),
        Self::Options(Tool::Nslookup),
        Self::Options(Tool::Netstat),
        Self::Options(Tool::Ipconfig),
    ];

    /// The fields of a program, in the order of the form.
    pub fn of(tool: Tool) -> &'static [Self] {
        match tool {
            Tool::Ping => &[
                Self::Target,
                Self::Count,
                Self::Size,
                Self::Timeout,
                Self::Options(Tool::Ping),
            ],
            Tool::Tracert => &[
                Self::Target,
                Self::Hops,
                Self::Timeout,
                Self::Options(Tool::Tracert),
            ],
            Tool::Nslookup => &[Self::Target, Self::Server, Self::Options(Tool::Nslookup)],
            Tool::Netstat => &[Self::Options(Tool::Netstat)],
            Tool::Ipconfig => &[Self::Options(Tool::Ipconfig)],
        }
    }

    /// Text beside the field in the form of a program.
    pub fn label(self, tool: Tool) -> &'static str {
        match self {
            Self::Target if tool == Tool::Nslookup => tr!("common.name"),
            Self::Target => tr!("console.target"),
            Self::Count => tr!("console.count"),
            Self::Size => tr!("console.size"),
            Self::Timeout => tr!("common.timeout"),
            Self::Hops => tr!("console.hops"),
            Self::Server => tr!("console.server"),
            Self::Options(_) => tr!("console.further-options"),
        }
    }

    /// Text in the empty field: what the program does without a value,
    /// for the further options an example.
    pub fn placeholder(self) -> &'static str {
        match self {
            Self::Target => tr!("console.host-name-or-ip-address"),
            Self::Count => "4",
            Self::Size => tr!("console.32-bytes"),
            Self::Timeout => "4000 ms",
            Self::Hops => "30",
            Self::Server => tr!("console.server-of-the-system"),
            Self::Options(Tool::Ping) => tr!("console.as-ping-takes-them-e"),
            Self::Options(Tool::Tracert) => tr!("console.as-tracert-takes-them"),
            Self::Options(Tool::Nslookup) => tr!("console.as-nslookup-takes-them-e"),
            Self::Options(Tool::Netstat) => tr!("console.as-netstat-takes-them-e"),
            Self::Options(Tool::Ipconfig) => tr!("console.as-ipconfig-takes-them-e"),
        }
    }
}

/// A switch of the form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ConsoleSwitch {
    /// `ping -t`.
    UntilStopped,
    /// `ping -f`.
    DontFragment,
    /// `ping -a`.
    ResolveName,
    /// `tracert -d`.
    NoNames,
    /// `netstat -a`.
    All,
    /// `netstat -n`.
    Numeric,
    /// `netstat -o`.
    ProcessIds,
    /// `netstat -r`.
    Routes,
    /// `netstat -e`.
    Ethernet,
    /// `netstat -s`.
    Statistics,
}

impl ConsoleSwitch {
    /// The switches of a program, in the order of the form.
    pub fn of(tool: Tool) -> &'static [Self] {
        match tool {
            Tool::Ping => &[Self::UntilStopped, Self::DontFragment, Self::ResolveName],
            Tool::Tracert => &[Self::NoNames],
            Tool::Netstat => &[
                Self::All,
                Self::Numeric,
                Self::ProcessIds,
                Self::Routes,
                Self::Ethernet,
                Self::Statistics,
            ],
            Tool::Nslookup | Tool::Ipconfig => &[],
        }
    }

    /// Text of the switch.
    pub fn label(self) -> &'static str {
        match self {
            Self::UntilStopped => tr!("console.until-stopped"),
            Self::DontFragment => tr!("console.dont-fragment"),
            Self::ResolveName => tr!("console.resolve-the-address-to-a"),
            Self::NoNames => tr!("console.addresses-without-names"),
            Self::All => tr!("console.listening-ports"),
            Self::Numeric => tr!("console.numbers-instead-of-names"),
            Self::ProcessIds => tr!("console.process-ids"),
            Self::Routes => tr!("console.routing-table"),
            Self::Ethernet => tr!("console.ethernet-statistics"),
            Self::Statistics => tr!("console.statistics-per-protocol"),
        }
    }

    /// The option of the program behind the switch, for its tooltip.
    pub fn option(self) -> &'static str {
        match self {
            Self::UntilStopped => "-t",
            Self::DontFragment => "-f",
            Self::ResolveName | Self::All => "-a",
            Self::NoNames => "-d",
            Self::Numeric => "-n",
            Self::ProcessIds => "-o",
            Self::Routes => "-r",
            Self::Ethernet => "-e",
            Self::Statistics => "-s",
        }
    }
}

/// Why the form makes no command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsoleProblem {
    /// The field to change, if it is one.
    pub field: Option<ConsoleField>,
    /// What to change.
    pub message: String,
}

/// What a line of the output is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    /// The command that ran, after `> `.
    Command,
    /// A line the program wrote.
    Output,
    /// How the program ended, if not with exit code 0.
    Note,
    /// The program could not be started.
    Error,
}

/// A line of the output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsoleLine {
    /// What the line is.
    pub kind: LineKind,
    /// Its text.
    pub text: String,
}

/// A program to run for the console; the answers are
/// [`Console::add_output`] and [`Console::ended`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsoleRun {
    /// The program.
    pub tool: Tool,
    /// Its arguments.
    pub arguments: Vec<String>,
}

/// State behind the console.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Console {
    tool: Tool,
    texts: BTreeMap<ConsoleField, String>,
    switches: BTreeSet<ConsoleSwitch>,
    family: Family,
    record: Option<RecordType>,
    protocol: Option<Protocol>,
    ipconfig: Ipconfig,
    lines: VecDeque<ConsoleLine>,
    /// Whether the last line is unfinished output that the next piece
    /// replaces.
    open_line: bool,
    running: Option<Tool>,
    stopping: bool,
    recent: Vec<String>,
}

impl Default for Console {
    fn default() -> Self {
        Self {
            tool: Tool::Ping,
            texts: BTreeMap::new(),
            // Without names netstat answers at once instead of after
            // many seconds.
            switches: BTreeSet::from([ConsoleSwitch::All, ConsoleSwitch::Numeric]),
            family: Family::Any,
            record: None,
            protocol: None,
            ipconfig: Ipconfig::Summary,
            lines: VecDeque::new(),
            open_line: false,
            running: None,
            stopping: false,
            recent: Vec::new(),
        }
    }
}

impl Console {
    /// The program the form is for.
    pub fn tool(&self) -> Tool {
        self.tool
    }

    /// Shows the form of another program. The fields both have keep their
    /// text, e.g. the target.
    pub fn set_tool(&mut self, tool: Tool) {
        self.tool = tool;
    }

    /// The text of a field as typed.
    pub fn value(&self, field: ConsoleField) -> &str {
        self.texts.get(&field).map_or("", String::as_str)
    }

    /// Takes the text of a field.
    pub fn set_value(&mut self, field: ConsoleField, text: &str) {
        if text.is_empty() {
            self.texts.remove(&field);
        } else {
            self.texts.insert(field, text.to_owned());
        }
    }

    /// Whether a switch is on.
    pub fn is_on(&self, switch: ConsoleSwitch) -> bool {
        self.switches.contains(&switch)
    }

    /// Switches an option on or off.
    pub fn set_switch(&mut self, switch: ConsoleSwitch, on: bool) {
        if on {
            self.switches.insert(switch);
        } else {
            self.switches.remove(&switch);
        }
    }

    /// Whether a field is used now. The number of requests is not while
    /// `ping` runs until stopped.
    pub fn is_field_used(&self, field: ConsoleField) -> bool {
        field != ConsoleField::Count || !self.is_on(ConsoleSwitch::UntilStopped)
    }

    /// IP version of `ping` and `tracert`.
    pub fn family(&self) -> Family {
        self.family
    }

    /// Chooses the IP version of `ping` and `tracert`.
    pub fn set_family(&mut self, family: Family) {
        self.family = family;
    }

    /// Type of the records `nslookup` asks for; without one the addresses.
    pub fn record(&self) -> Option<RecordType> {
        self.record
    }

    /// Chooses the type of the records.
    pub fn set_record(&mut self, record: Option<RecordType>) {
        self.record = record;
    }

    /// Protocol `netstat` is limited to.
    pub fn protocol(&self) -> Option<Protocol> {
        self.protocol
    }

    /// Chooses the protocol of `netstat`.
    pub fn set_protocol(&mut self, protocol: Option<Protocol>) {
        self.protocol = protocol;
    }

    /// What `ipconfig` does.
    pub fn ipconfig(&self) -> Ipconfig {
        self.ipconfig
    }

    /// Chooses what `ipconfig` does.
    pub fn set_ipconfig(&mut self, mode: Ipconfig) {
        self.ipconfig = mode;
    }

    /// The number in a field; `None` in an empty one.
    fn number(&self, field: ConsoleField) -> Result<Option<u32>, ConsoleProblem> {
        let text = self.value(field).trim();
        if text.is_empty() {
            return Ok(None);
        }
        let problem = |message: String| ConsoleProblem {
            field: Some(field),
            message,
        };
        let number: u32 = text.parse().map_err(|_| {
            problem(tr!(
                "console.is-not-a-number",
                tool = field.label(self.tool)
            ))
        })?;
        match field {
            ConsoleField::Count => check_count(number),
            ConsoleField::Size => check_size(number),
            ConsoleField::Timeout => check_timeout(number),
            ConsoleField::Hops => check_hops(number),
            ConsoleField::Target | ConsoleField::Server | ConsoleField::Options(_) => Ok(()),
        }
        .map_err(|error| problem(error.to_string()))?;
        Ok(Some(number))
    }

    /// What is wrong with the form: first the target and the server, then
    /// the fields with a text that is no number or a number out of range, so
    /// that every such field is marked. Empty if the form makes a command.
    fn problems(&self) -> Vec<ConsoleProblem> {
        let mut problems: Vec<ConsoleProblem> = Vec::new();
        let mut check = |field: ConsoleField, missing: Option<CommandError>, invalid| {
            let text = self.value(field).trim();
            let error = if text.is_empty() {
                missing
            } else {
                (!is_target(text)).then_some(invalid)
            };
            if let Some(error) = error {
                problems.push(ConsoleProblem {
                    field: Some(field),
                    message: error.to_string(),
                });
            }
        };
        if matches!(self.tool, Tool::Ping | Tool::Tracert | Tool::Nslookup) {
            check(
                ConsoleField::Target,
                Some(CommandError::MissingTarget),
                CommandError::InvalidTarget,
            );
        }
        if self.tool == Tool::Nslookup {
            check(ConsoleField::Server, None, CommandError::InvalidServer);
        }
        let numbers: &[ConsoleField] = match self.tool {
            Tool::Ping => &[
                ConsoleField::Count,
                ConsoleField::Size,
                ConsoleField::Timeout,
            ],
            Tool::Tracert => &[ConsoleField::Hops, ConsoleField::Timeout],
            _ => &[],
        };
        problems.extend(
            numbers
                .iter()
                .filter(|&&field| self.is_field_used(field))
                .filter_map(|&field| self.number(field).err()),
        );
        if problems.is_empty()
            && let Err(problem) = self.command()
        {
            problems.push(problem);
        }
        problems
    }

    /// The command the form makes. [`Self::problems`] checks the fields one
    /// by one before; a problem from here belongs to no field.
    fn command(&self) -> Result<(Command, Vec<String>), ConsoleProblem> {
        let target = || self.value(ConsoleField::Target).to_owned();
        let until_stopped = self.is_on(ConsoleSwitch::UntilStopped);
        let command = match self.tool {
            Tool::Ping => Command::Ping(Ping {
                target: target(),
                count: if until_stopped {
                    None
                } else {
                    self.number(ConsoleField::Count)?
                },
                until_stopped,
                size: self.number(ConsoleField::Size)?,
                timeout_ms: self.number(ConsoleField::Timeout)?,
                family: self.family,
                dont_fragment: self.is_on(ConsoleSwitch::DontFragment),
                resolve_name: self.is_on(ConsoleSwitch::ResolveName),
            }),
            Tool::Tracert => Command::Tracert(Tracert {
                target: target(),
                max_hops: self.number(ConsoleField::Hops)?,
                timeout_ms: self.number(ConsoleField::Timeout)?,
                family: self.family,
                no_names: self.is_on(ConsoleSwitch::NoNames),
            }),
            Tool::Nslookup => Command::Nslookup(Nslookup {
                name: target(),
                server: self.value(ConsoleField::Server).to_owned(),
                record: self.record,
            }),
            Tool::Netstat => Command::Netstat(Netstat {
                all: self.is_on(ConsoleSwitch::All),
                numeric: self.is_on(ConsoleSwitch::Numeric),
                process_ids: self.is_on(ConsoleSwitch::ProcessIds),
                routes: self.is_on(ConsoleSwitch::Routes),
                ethernet: self.is_on(ConsoleSwitch::Ethernet),
                statistics: self.is_on(ConsoleSwitch::Statistics),
                protocol: self.protocol,
            }),
            Tool::Ipconfig => Command::Ipconfig(self.ipconfig),
        };
        let extra = self.value(ConsoleField::Options(self.tool));
        let arguments = command.arguments(extra).map_err(|error| ConsoleProblem {
            field: None,
            message: error.to_string(),
        })?;
        Ok((command, arguments))
    }

    /// The command line the form makes, e.g. `ping -n 4 192.168.0.1`, or
    /// what to change first.
    pub fn preview(&self) -> Result<String, String> {
        match self.problems().into_iter().next() {
            Some(problem) => Err(problem.message),
            None => self
                .command()
                .map(|(command, arguments)| command_line(command.tool(), &arguments))
                .map_err(|problem| problem.message),
        }
    }

    /// What is wrong with a field, to mark it. An empty target is not
    /// marked; [`Self::preview`] asks for it.
    pub fn field_error(&self, field: ConsoleField) -> Option<String> {
        if field == ConsoleField::Target && self.value(field).trim().is_empty() {
            return None;
        }
        self.problems()
            .into_iter()
            .find(|problem| problem.field == Some(field))
            .map(|problem| problem.message)
    }

    /// The program that runs.
    pub fn running(&self) -> Option<Tool> {
        self.running
    }

    /// Whether the running program was asked to stop.
    pub fn is_stopping(&self) -> bool {
        self.stopping
    }

    /// Whether "Run" would start a program.
    pub fn can_run(&self) -> bool {
        self.running.is_none() && self.problems().is_empty()
    }

    /// "Run": writes the command into the output and returns the program
    /// to start. `None` while a program runs or the form makes no command.
    pub fn start(&mut self) -> Option<ConsoleRun> {
        if self.running.is_some() || !self.problems().is_empty() {
            return None;
        }
        let (command, arguments) = self.command().ok()?;
        let tool = command.tool();
        if matches!(tool, Tool::Ping | Tool::Tracert | Tool::Nslookup) {
            self.remember(self.value(ConsoleField::Target).trim().to_owned());
        }
        self.push(
            LineKind::Command,
            format!("> {}", command_line(tool, &arguments)),
        );
        self.running = Some(tool);
        self.stopping = false;
        Some(ConsoleRun { tool, arguments })
    }

    /// Puts a target at the top of the remembered ones.
    fn remember(&mut self, target: String) {
        self.recent
            .retain(|known| !known.eq_ignore_ascii_case(&target));
        self.recent.insert(0, target);
        self.recent.truncate(MAX_RECENT_TARGETS);
    }

    /// The targets of the commands that ran, the last one first.
    pub fn recent_targets(&self) -> &[String] {
        &self.recent
    }

    /// "Stop": returns whether the running program has to be told.
    pub fn stop(&mut self) -> bool {
        let stop = self.running.is_some() && !self.stopping;
        self.stopping |= stop;
        stop
    }

    /// Takes output of the running program. An unfinished line stays the
    /// last one until its next piece replaces it.
    pub fn add_output(&mut self, lines: Vec<OutputLine>) {
        for line in lines {
            if self.open_line
                && let Some(last) = self.lines.back_mut()
            {
                last.text = line.text;
            } else {
                self.push(LineKind::Output, line.text);
            }
            self.open_line = !line.complete;
        }
    }

    /// The program ended or could not be started.
    pub fn ended(&mut self, result: Result<Ending, String>) {
        let Some(tool) = self.running.take() else {
            return;
        };
        self.stopping = false;
        match result {
            Ok(Ending::Exited(0)) => self.open_line = false,
            Ok(Ending::Exited(code)) => self.push(LineKind::Note, tr!("console.exit-code", code)),
            Ok(Ending::Stopped) => self.push(LineKind::Note, tr!("console.stopped").to_owned()),
            Err(error) => self.push(
                LineKind::Error,
                tr!("console.cannot-be-started", tool = tool.name(), error),
            ),
        }
    }

    /// Adds a finished line and drops the oldest beyond
    /// [`MAX_CONSOLE_LINES`].
    fn push(&mut self, kind: LineKind, text: String) {
        self.open_line = false;
        self.lines.push_back(ConsoleLine { kind, text });
        while self.lines.len() > MAX_CONSOLE_LINES {
            self.lines.pop_front();
        }
    }

    /// Number of lines of the output.
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// A line of the output, the oldest is 0.
    pub fn line(&self, index: usize) -> Option<&ConsoleLine> {
        self.lines.get(index)
    }

    /// Empties the output.
    pub fn clear(&mut self) {
        self.lines.clear();
        self.open_line = false;
    }

    /// The output as text for the clipboard; `None` without output.
    pub fn copy_text(&self) -> Option<String> {
        (!self.lines.is_empty()).then(|| {
            let mut text = String::new();
            for line in &self.lines {
                text.push_str(&line.text);
                text.push('\n');
            }
            text
        })
    }

    /// A sentence about the running program, beside "Stop".
    pub fn status(&self) -> Option<String> {
        let tool = self.running?;
        Some(if self.stopping {
            tr!("console.stopping", tool = tool.name())
        } else {
            tr!("console.is-running", tool = tool.name())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn console(tool: Tool, target: &str) -> Console {
        let mut console = Console::default();
        console.set_tool(tool);
        console.set_value(ConsoleField::Target, target);
        console
    }

    fn output(text: &str, complete: bool) -> OutputLine {
        OutputLine {
            text: text.to_owned(),
            complete,
        }
    }

    fn texts(console: &Console) -> Vec<&str> {
        (0..console.line_count())
            .map(|index| console.line(index).unwrap().text.as_str())
            .collect()
    }

    #[test]
    fn the_form_starts_with_ping_and_asks_for_a_target() {
        let console = Console::default();
        assert_eq!(console.tool(), Tool::Ping);
        assert_eq!(
            console.preview(),
            Err("Enter a host name or an IP address".to_owned())
        );
        assert!(!console.can_run());
        // The empty field is not marked.
        assert_eq!(console.field_error(ConsoleField::Target), None);
    }

    #[test]
    fn ping_takes_fields_and_switches() {
        let mut console = console(Tool::Ping, "192.168.0.1");
        assert_eq!(console.preview(), Ok("ping 192.168.0.1".to_owned()));
        console.set_value(ConsoleField::Count, "10");
        console.set_value(ConsoleField::Size, " 1472 ");
        console.set_value(ConsoleField::Timeout, "500");
        console.set_value(ConsoleField::Options(Tool::Ping), "-i 5");
        console.set_switch(ConsoleSwitch::DontFragment, true);
        console.set_family(Family::V4);
        assert_eq!(
            console.preview(),
            Ok("ping -n 10 -l 1472 -w 500 -f -4 -i 5 192.168.0.1".to_owned())
        );
        assert!(console.can_run());

        console.set_switch(ConsoleSwitch::UntilStopped, true);
        assert!(!console.is_field_used(ConsoleField::Count));
        assert!(console.is_field_used(ConsoleField::Size));
        assert!(console.preview().unwrap().starts_with("ping -t -l 1472"));
    }

    #[test]
    fn wrong_fields_are_marked_and_named() {
        let mut console = console(Tool::Ping, "192.168.0.1");
        console.set_value(ConsoleField::Count, "four");
        console.set_value(ConsoleField::Size, "70000");
        assert_eq!(console.preview(), Err("Count is not a number".to_owned()));
        assert!(console.field_error(ConsoleField::Count).is_some());
        assert!(console.field_error(ConsoleField::Size).is_some());
        assert!(!console.can_run());
        assert_eq!(console.start(), None);

        console.set_value(ConsoleField::Count, "");
        assert!(console.preview().unwrap_err().contains("65500"));

        // A count that is not used does not stand in the way.
        console.set_value(ConsoleField::Size, "");
        console.set_value(ConsoleField::Count, "four");
        console.set_switch(ConsoleSwitch::UntilStopped, true);
        assert_eq!(console.preview(), Ok("ping -t 192.168.0.1".to_owned()));
        assert_eq!(console.field_error(ConsoleField::Count), None);

        // A wrong target and a wrong number are both marked.
        console.set_switch(ConsoleSwitch::UntilStopped, false);
        console.set_value(ConsoleField::Target, "a & b");
        assert_eq!(
            console.field_error(ConsoleField::Target).as_deref(),
            Some("Not a host name or an IP address")
        );
        assert!(console.field_error(ConsoleField::Count).is_some());
        assert_eq!(
            console.preview(),
            Err("Not a host name or an IP address".to_owned())
        );
    }

    #[test]
    fn every_number_out_of_range_is_marked() {
        // Without a target the numbers are checked all the same.
        let mut console = Console::default();
        console.set_value(ConsoleField::Count, "0");
        console.set_value(ConsoleField::Size, "65501");
        console.set_value(ConsoleField::Timeout, "0");
        for target in ["", "a & b", "192.168.0.1"] {
            console.set_value(ConsoleField::Target, target);
            for field in [
                ConsoleField::Count,
                ConsoleField::Size,
                ConsoleField::Timeout,
            ] {
                assert!(console.field_error(field).is_some(), "{field:?} {target:?}");
            }
        }
        // The limits themselves are in range.
        console.set_value(ConsoleField::Count, "1");
        console.set_value(ConsoleField::Size, "65500");
        console.set_value(ConsoleField::Timeout, "1");
        assert!(console.can_run());

        console.set_tool(Tool::Tracert);
        console.set_value(ConsoleField::Target, "");
        console.set_value(ConsoleField::Timeout, "soon");
        for hops in ["0", "256"] {
            console.set_value(ConsoleField::Hops, hops);
            assert!(console.field_error(ConsoleField::Hops).is_some(), "{hops}");
            assert!(console.field_error(ConsoleField::Timeout).is_some());
        }
        console.set_value(ConsoleField::Hops, "255");
        assert_eq!(console.field_error(ConsoleField::Hops), None);
    }

    #[test]
    fn a_problem_without_a_field_marks_none() {
        let mut console = console(Tool::Ping, "2001:db8::1");
        console.set_switch(ConsoleSwitch::DontFragment, true);
        assert!(console.preview().unwrap_err().contains("IPv4"));
        for field in ConsoleField::ALL {
            assert_eq!(console.field_error(field), None, "{field:?}");
        }
    }

    #[test]
    fn the_target_stays_when_the_program_changes() {
        let mut console = console(Tool::Ping, "example.com");
        console.set_value(ConsoleField::Options(Tool::Ping), "-i 5");
        console.set_value(ConsoleField::Timeout, "200");
        console.set_tool(Tool::Tracert);
        console.set_switch(ConsoleSwitch::NoNames, true);
        console.set_value(ConsoleField::Hops, "5");
        assert_eq!(
            console.preview(),
            Ok("tracert -d -h 5 -w 200 example.com".to_owned())
        );
        console.set_tool(Tool::Nslookup);
        console.set_value(ConsoleField::Server, "192.168.0.1");
        console.set_record(Some(RecordType::Aaaa));
        assert_eq!(console.record(), Some(RecordType::Aaaa));
        assert_eq!(
            console.preview(),
            Ok("nslookup -type=AAAA example.com 192.168.0.1".to_owned())
        );
        console.set_value(ConsoleField::Server, "/x");
        assert!(console.field_error(ConsoleField::Server).is_some());
    }

    #[test]
    fn netstat_and_ipconfig_run_without_a_target() {
        let mut console = Console::default();
        console.set_tool(Tool::Netstat);
        assert_eq!(console.preview(), Ok("netstat -a -n".to_owned()));
        console.set_switch(ConsoleSwitch::All, false);
        console.set_switch(ConsoleSwitch::Routes, true);
        console.set_protocol(Some(Protocol::Tcp));
        assert_eq!(console.protocol(), Some(Protocol::Tcp));
        assert_eq!(console.preview(), Ok("netstat -n -r -p TCP".to_owned()));

        console.set_tool(Tool::Ipconfig);
        assert_eq!(console.preview(), Ok("ipconfig".to_owned()));
        console.set_ipconfig(Ipconfig::All);
        assert_eq!(console.ipconfig(), Ipconfig::All);
        assert_eq!(console.preview(), Ok("ipconfig /all".to_owned()));
        assert!(console.can_run());
    }

    #[test]
    fn a_run_writes_command_output_and_end() {
        let mut console = console(Tool::Ping, " 192.168.0.1 ");
        let run = console.start().unwrap();
        assert_eq!(run.tool, Tool::Ping);
        assert_eq!(run.arguments, ["192.168.0.1"]);
        assert_eq!(console.running(), Some(Tool::Ping));
        assert_eq!(console.status().as_deref(), Some("ping is running…"));
        assert!(!console.can_run());
        assert_eq!(console.start(), None);
        assert_eq!(console.line(0).unwrap().kind, LineKind::Command);

        console.add_output(vec![
            output("", true),
            output("Reply from 192.168.0.1", true),
        ]);
        console.ended(Ok(Ending::Exited(0)));
        assert_eq!(console.running(), None);
        assert_eq!(console.status(), None);
        assert_eq!(
            texts(&console),
            ["> ping 192.168.0.1", "", "Reply from 192.168.0.1"]
        );
        assert_eq!(
            console.copy_text().as_deref(),
            Some("> ping 192.168.0.1\n\nReply from 192.168.0.1\n")
        );

        // The next run follows in the same output.
        console.start().unwrap();
        console.add_output(vec![output("Request timed out.", true)]);
        console.ended(Ok(Ending::Exited(1)));
        let last = console.line(console.line_count() - 1).unwrap();
        assert_eq!(last.kind, LineKind::Note);
        assert_eq!(last.text, "Exit code 1");
        // An end without a run changes nothing.
        let lines = console.line_count();
        console.ended(Ok(Ending::Exited(1)));
        assert_eq!(console.line_count(), lines);

        console.clear();
        assert_eq!(console.line_count(), 0);
        assert_eq!(console.copy_text(), None);
    }

    #[test]
    fn unfinished_lines_are_replaced_by_their_next_piece() {
        let mut console = console(Tool::Tracert, "192.168.0.1");
        console.start().unwrap();
        console.add_output(vec![output("  1    <1 ms", false)]);
        assert_eq!(texts(&console), ["> tracert 192.168.0.1", "  1    <1 ms"]);
        console.add_output(vec![
            output("  1    <1 ms    <1 ms", false),
            output("  1    <1 ms    <1 ms  192.168.0.1", true),
            output("  2     *", false),
        ]);
        assert_eq!(
            texts(&console),
            [
                "> tracert 192.168.0.1",
                "  1    <1 ms    <1 ms  192.168.0.1",
                "  2     *"
            ]
        );
        // The note about the end does not replace the unfinished line.
        console.stop();
        console.ended(Ok(Ending::Stopped));
        assert_eq!(texts(&console)[2..], ["  2     *", "Stopped"]);
        // Nor does the output of the next run.
        console.start().unwrap();
        console.add_output(vec![output("first", true)]);
        assert_eq!(texts(&console)[4..], ["> tracert 192.168.0.1", "first"]);
    }

    #[test]
    fn stop_is_told_once() {
        let mut console = console(Tool::Ping, "192.168.0.1");
        assert!(!console.stop());
        console.set_switch(ConsoleSwitch::UntilStopped, true);
        console.start().unwrap();
        assert!(console.stop());
        assert!(console.is_stopping());
        assert_eq!(console.status().as_deref(), Some("Stopping ping…"));
        assert!(!console.stop());
        console.ended(Ok(Ending::Stopped));
        assert!(!console.is_stopping());
        assert!(console.can_run());
    }

    #[test]
    fn a_program_that_cannot_start_is_reported() {
        let mut console = Console::default();
        console.set_tool(Tool::Ipconfig);
        console.start().unwrap();
        console.ended(Err("file not found".to_owned()));
        let last = console.line(1).unwrap();
        assert_eq!(last.kind, LineKind::Error);
        assert_eq!(last.text, "ipconfig cannot be started: file not found");
        assert!(console.can_run());
    }

    #[test]
    fn the_oldest_lines_go() {
        let mut console = Console::default();
        console.set_tool(Tool::Netstat);
        console.start().unwrap();
        let lines = (0..MAX_CONSOLE_LINES + 10)
            .map(|index| output(&index.to_string(), true))
            .collect();
        console.add_output(lines);
        assert_eq!(console.line_count(), MAX_CONSOLE_LINES);
        assert_eq!(console.line(0).unwrap().text, "10");
    }

    #[test]
    fn targets_that_ran_are_remembered() {
        let mut console = Console::default();
        for index in 0..MAX_RECENT_TARGETS + 2 {
            console.set_value(ConsoleField::Target, &format!("host{index}"));
            console.start().unwrap();
            console.ended(Ok(Ending::Exited(0)));
        }
        assert_eq!(console.recent_targets().len(), MAX_RECENT_TARGETS);
        assert_eq!(console.recent_targets()[0], "host9");
        // A target used again moves to the top, whatever its case.
        console.set_value(ConsoleField::Target, "HOST5");
        console.start().unwrap();
        console.ended(Ok(Ending::Exited(0)));
        assert_eq!(console.recent_targets()[0], "HOST5");
        assert_eq!(
            console
                .recent_targets()
                .iter()
                .filter(|target| target.eq_ignore_ascii_case("host5"))
                .count(),
            1
        );
        // Netstat has no target to remember.
        console.set_tool(Tool::Netstat);
        console.set_value(ConsoleField::Target, "other");
        console.start().unwrap();
        assert_eq!(console.recent_targets()[0], "HOST5");
    }

    #[test]
    fn every_field_and_switch_has_texts() {
        for tool in Tool::ALL {
            for &field in ConsoleField::of(tool) {
                assert!(ConsoleField::ALL.contains(&field));
                assert!(!field.label(tool).is_empty());
                assert!(!field.placeholder().is_empty());
            }
            assert!(ConsoleField::of(tool).contains(&ConsoleField::Options(tool)));
            for switch in ConsoleSwitch::of(tool) {
                assert!(!switch.label().is_empty());
                assert!(switch.option().starts_with('-'));
            }
        }
        assert_eq!(ConsoleField::Target.label(Tool::Nslookup), "Name");
        assert_eq!(ConsoleField::Target.label(Tool::Ping), "Target");
    }
}
