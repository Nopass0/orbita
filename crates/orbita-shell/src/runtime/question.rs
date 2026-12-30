//! Foreground plain-text questions for one graphical terminal tab.
//! No input descriptor, line expansion, file, or background job supplies a reply.
use super::*;
use crate::interp::{Entry, Pause};
use alloc::boxed::Box;

/// A fresh command or the one-shot reply to a question returned by this terminal.
pub enum TerminalInput<'a> {
    /// The original command entered by the user.
    Line(&'a str),
    /// Resume a suspended condition. The tab consumes its only copy.
    Reply(Box<Question>, bool),
}

/// A non-clonable, pending request. Dropping it abandons the script.
pub struct Question {
    owner: Option<accounts::Identity>,
    cwd: String,
    state: [u8; 32],
    kind: Kind,
}

enum Kind {
    Direct(Display),
    Script(String, Pause),
}

pub(crate) struct Display {
    title: String,
    text: String,
    ok: Option<String>,
    cancel: Option<String>,
}

// Keep neither private variable values nor copies of potentially large function
// bodies while a tab is inactive. Ordered, length-prefixed maps are unambiguous.
fn state(env: &ShellEnvironment) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    for map in [&env.vars, &env.functions] {
        digest.update(map.len().to_le_bytes());
        for (key, value) in map {
            for item in [key, value] {
                digest.update(item.len().to_le_bytes());
                digest.update(item.as_bytes());
            }
        }
    }
    digest.finalize().into()
}

impl Question {
    fn new(env: &ShellEnvironment, kind: Kind) -> Box<Self> {
        Box::new(Self {
            owner: env.identity.clone(),
            cwd: env.cwd.clone(),
            state: state(env),
            kind,
        })
    }

    fn matches(&self, env: &ShellEnvironment) -> bool {
        self.owner == env.identity
            && self.cwd == env.cwd
            && self.state == state(env)
            && env.source_depth == 0
    }

    fn display(&self) -> &Display {
        match &self.kind {
            Kind::Direct(display) => display,
            Kind::Script(_, pause) => &pause.display,
        }
    }

    /// Plain title supplied by the script. Never a trusted publisher name.
    pub fn title(&self) -> &str {
        &self.display().title
    }
    /// Literal text. Only newlines are accepted as control characters.
    pub fn text(&self) -> &str {
        &self.display().text
    }
    /// Optional script label for the affirmative action.
    pub fn affirmative(&self) -> Option<&str> {
        self.display().ok.as_deref()
    }
    /// Optional script label for cancellation, always the default action.
    pub fn cancel(&self) -> Option<&str> {
        self.display().cancel.as_deref()
    }
}

fn single(script: &ShellScript) -> Option<(&SimpleCommand, bool)> {
    let [p] = script.pipelines.as_slice() else {
        return None;
    };
    let [cmd] = p.commands.as_slice() else {
        return None;
    };
    if p.connector != crate::Connector::Always
        || !cmd.assignments.is_empty()
        || !cmd.redirects.is_empty()
        || cmd.stdout_to_stderr
        || cmd.discard_stderr
        || cmd
            .args
            .iter()
            .any(|a| a.expand && (a.word.contains("$(") || a.word.contains('`')))
    {
        return None;
    }
    Some((cmd, p.negated))
}

fn plain(s: &str, count: usize, lines: usize) -> Option<String> {
    if s.trim().is_empty()
        || s.chars().count() > count
        || s.lines().count() > lines
        || s.chars().any(|c| {
            c.is_control() && !(lines > 1 && c == '\n')
                || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{feff}')
        })
    {
        return None;
    }
    Some(s.into())
}

// Restrict the interface to plain questions whose default is cancellation.
// Icon names are data only; never resolve a path or load a script-supplied icon.
fn parse(cmd: &SimpleCommand, env: &ShellEnvironment) -> Option<Display> {
    let name = &cmd.name.as_ref()?.word;
    let name = if cmd.expand_name {
        expand_argument(env, &CommandArg::new(name, true, true))
    } else {
        name.clone()
    };
    if name != "yad" || cmd.args.len() > 12 {
        return None;
    }
    let (mut title, mut text, mut ok, mut cancel) = (None, None, None, None);
    let (mut question, mut literal, mut default) = (false, false, false);
    let (mut icon, mut width) = (false, false);
    for arg in &cmd.args {
        let word = expand_argument(env, arg);
        if word.is_empty() && arg.expand && !arg.quoted {
            continue;
        }
        match word.split_once('=') {
            None => match word.as_str() {
                "--question" if !question => question = true,
                "--no-markup" if !literal => literal = true,
                "--default-cancel" if !default => default = true,
                _ => return None,
            },
            Some(("--title", value)) if title.is_none() => title = Some(plain(value, 80, 1)?),
            Some(("--text", value)) if text.is_none() => text = Some(plain(value, 1024, 12)?),
            Some(("--ok-label", value)) if ok.is_none() => ok = Some(plain(value, 32, 1)?),
            Some(("--cancel-label", value)) if cancel.is_none() => {
                cancel = Some(plain(value, 32, 1)?)
            }
            Some(("--icon-name", value))
                if !icon
                    && (1..=64).contains(&value.len())
                    && value
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) =>
            {
                icon = true
            }
            Some(("--width", value))
                if !width
                    && value.bytes().all(|b| b.is_ascii_digit())
                    && (1..=8192).contains(&value.parse::<u16>().ok()?) =>
            {
                width = true
            }
            _ => return None,
        }
    }
    if !(question && literal && default) {
        return None;
    }
    Some(Display {
        title: title.unwrap_or_else(|| "yad".into()),
        text: text?,
        ok,
        cancel,
    })
}

pub(crate) fn condition(
    runtime: &ShellRuntime,
    env: &ShellEnvironment,
    line: &str,
) -> Option<(Display, bool)> {
    if !line.contains("--question") {
        return None;
    }
    let script = runtime.parser.parse_batch(line).ok()?;
    let (cmd, negated) = single(&script)?;
    Some((parse(cmd, env)?, negated))
}

impl ShellRuntime {
    /// Execute an attached terminal line. Only an unredirected direct command
    /// or an outer `sh FILE` condition can suspend. If returned, a question
    /// belongs to this tab until explicitly answered or dropped on close.
    pub fn execute_terminal<O: ShellOutput>(
        &self,
        env: &mut ShellEnvironment,
        fs: &mut MemoryVolume,
        output: &mut O,
        host: &mut dyn ShellHost,
        input: TerminalInput<'_>,
    ) -> Option<Box<Question>> {
        let (path, entry);
        let owned;
        let source;
        match input {
            TerminalInput::Reply(request, yes) => {
                if !request.matches(env) {
                    output.write_line("yad: shell session changed");
                    env.last_status = 125;
                    return None;
                }
                match request.kind {
                    Kind::Direct(_) => {
                        env.last_status = u32::from(!yes);
                        return None;
                    }
                    Kind::Script(name, pause) => {
                        path = name;
                        entry = Entry::Answer(pause, yes);
                    }
                }
            }
            TerminalInput::Line(line) => {
                if !matches!(line.split_whitespace().next(), Some("sh" | "yad")) {
                    self.execute_line(env, fs, output, host, line);
                    return None;
                }
                let parsed = self.parser.parse_script(line).ok();
                let command = parsed
                    .as_ref()
                    .and_then(single)
                    .filter(|(_, n)| !n && env.source_depth == 0);
                if let Some((cmd, _)) = command
                    && let Some(display) = parse(cmd, env)
                {
                    return Some(Question::new(env, Kind::Direct(display)));
                }
                let Some((cmd, _)) = command.filter(|(cmd, _)| {
                    cmd.name.as_ref().is_some_and(|name| name.word == "sh") && cmd.args.len() == 1
                }) else {
                    self.execute_line(env, fs, output, host, line);
                    return None;
                };
                path = expand_argument(env, &cmd.args[0]);
                env.history.push(line.into());
                match fs.read_file_path(&resolve_path(env.cwd(), &path)) {
                    Ok(bytes) => owned = bytes,
                    Err(err) => {
                        env.last_status = 1;
                        output.write_line(&format!("source: {err:?}"));
                        output.set_status("source failed");
                        return None;
                    }
                }
                source = String::from_utf8_lossy(&owned);
                entry = Entry::Start(&source);
            }
        }
        let mut waiting = None;
        let previous = env.vars.insert("0".into(), path.clone());
        env.source_depth = 1;
        let status =
            crate::interp::run_inner(self, env, fs, output, host, 0, entry, Some(&mut waiting));
        env.source_depth = 0;
        if let Some(value) = previous {
            env.set_var("0", value);
        } else {
            env.vars.remove("0");
        }
        if let Some(pause) = waiting {
            return Some(Question::new(env, Kind::Script(path, pause)));
        }
        env.last_status = status;
        None
    }
}

#[cfg(test)]
mod tests;
