//! The Orbita scripting language interpreter.
//!
//! Scripts are plain text files (`/etc/*.sh`, `./demo.sh`, …) whose every
//! statement is a **shell command** — the same ones available
//! interactively (see `docs/scripting.md`). The interpreter adds the
//! Linux-familiar control flow around them:
//!
//! ```sh
//! # comments with '#'
//! count=3
//! for name in /etc /home /usr
//! do
//!     echo "dir: $name"
//! done
//! if test -f /etc/orbita.conf
//! then
//!     echo "config present"
//! elif test -d /etc
//! then
//!     echo "etc exists"
//! else
//!     echo "no etc"
//! fi
//! test -d /etc && echo "and-ok" || echo "and-fail"
//! i=0
//! while test $i -lt 3
//! do
//!     i=$((i+1))
//! done
//! exit 0
//! ```
//!
//! Loop iterations and nested script and function calls are bounded.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::command::CommandArg;
use crate::runtime::ShellRuntime;
use crate::{ShellEnvironment, ShellOutput, ShellHost};
use orbita_fs::MemoryVolume;

/// Hard bound on one loop's iterations (the OS has no preemptive kill
/// for a spinning script yet).
pub const MAX_LOOP_ITERATIONS: usize = 10_000;
/// Hard bound on script-in-script nesting (`sh` calling `sh`).
pub const MAX_SCRIPT_DEPTH: usize = 8;

enum Frame {
    /// `if … then … elif … else … fi`
    If { parents: bool, active: bool, taken: bool },
    /// `while/until COND … done` — `cond` is the index of the loop line.
    While { parents: bool, active: bool, cond: usize, iterations: usize, until: bool },
    /// `for VAR in WORDS … done`
    For {
        parents: bool,
        var: String,
        words: Vec<String>,
        next: usize,
        body: usize,
    },
    /// `case WORD in … esac`.
    Case {
        parents: bool,
        word: String,
        matched: bool,
        in_branch: bool,
    },
}

impl Frame {
    /// Whether code inside this frame's branch currently executes.
    fn effective(&self) -> bool {
        match self {
            Frame::If { parents, active, .. } => *parents && *active,
            Frame::While { parents, active, .. } => *parents && *active,
            Frame::For { parents, .. } => *parents,
            Frame::Case { parents, in_branch, .. } => *parents && *in_branch,
        }
    }

    #[allow(dead_code)] // diagnostic helper for future scripting work
    fn parents(&self) -> bool {
        match self {
            Frame::If { parents, .. }
            | Frame::While { parents, .. }
            | Frame::For { parents, .. }
            | Frame::Case { parents, .. } => *parents,
        }
    }
}

/// Runs a whole script text and returns its exit status (`exit N` or the
/// last command's status).
pub fn run_script<O: ShellOutput>(
    runtime: &ShellRuntime,
    env: &mut ShellEnvironment,
    fs: &mut MemoryVolume,
    output: &mut O,
    host: &mut dyn ShellHost,
    text: &str,
    depth: usize,
) -> u32 {
    if depth.max(env.script_nesting) >= MAX_SCRIPT_DEPTH {
        output.write_line("script: nesting too deep");
        return 1;
    }
    let previous = env.script_nesting;
    env.script_nesting = depth.max(previous) + 1;
    env.set_last_status(0);
    let status = run_body(runtime, env, fs, output, host, text);
    env.script_nesting = previous;
    env.set_last_status(status);
    status
}

pub(crate) fn run_invocation<O: ShellOutput>(
    runtime: &ShellRuntime,
    env: &mut ShellEnvironment,
    fs: &mut MemoryVolume,
    output: &mut O,
    host: &mut dyn ShellHost,
    script: &str,
    params: &[String],
) -> u32 {
    let saved = stash_positional(env, params);
    let status = run_script(runtime, env, fs, output, host, script, 0);
    restore_positional(env, &saved);
    status
}

fn run_body<O: ShellOutput>(
    runtime: &ShellRuntime,
    env: &mut ShellEnvironment,
    fs: &mut MemoryVolume,
    output: &mut O,
    host: &mut dyn ShellHost,
    text: &str,
) -> u32 {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let lines = split_statements(text);
    let mut stack: Vec<Frame> = Vec::new();
    let mut index = 0usize;

    while index < lines.len() {
        let line = lines[index];
        if line.is_empty() || line.starts_with('#') {
            index += 1;
            continue;
        }
        let executing = stack.iter().all(Frame::effective);
        let (keyword, rest) = split_keyword(line);

        match keyword {
            Some("if") => {
                let cond_ok = executing && run_cond(runtime, env, fs, output, host, rest);
                stack.push(Frame::If {
                    parents: executing,
                    active: cond_ok,
                    taken: cond_ok,
                });
            }
            Some("elif") => match stack.last_mut() {
                Some(Frame::If { parents, active, taken }) => {
                    let parent_ok = *parents;
                    let cond_ok = parent_ok && !*taken && run_cond(runtime, env, fs, output, host, rest);
                    *active = cond_ok;
                    *taken = *taken || cond_ok;
                }
                _ => output.write_line("script: elif without if"),
            },
            Some("else") => match stack.last_mut() {
                Some(Frame::If { parents, active, taken }) => {
                    *active = *parents && !*taken;
                    *taken = true;
                }
                _ => output.write_line("script: else without if"),
            },
            Some("fi") => {
                if !matches!(stack.pop(), Some(Frame::If { .. })) {
                    output.write_line("script: fi without if");
                    return 2;
                }
            }
            Some("while") | Some("until") => {
                let until = keyword == Some("until");
                // `until` loops while the condition is FALSE.
                let cond_ok = executing && (run_cond(runtime, env, fs, output, host, rest) != until);
                stack.push(Frame::While {
                    parents: executing,
                    active: cond_ok,
                    cond: index,
                    iterations: 0,
                    until,
                });
            }
            Some("for") => {
                // `for VAR in w1 w2 …`
                let Some((var, words)) = parse_for_head(runtime, env, rest) else {
                    output.write_line("script: for expects 'for VAR in WORDS'");
                    return 2;
                };
                let active = executing && !words.is_empty();
                if active {
                    env.set_var(var.clone(), words[0].clone());
                }
                stack.push(Frame::For { parents: active, var, words, next: 1, body: index + 1 });
            }
            Some("done") => match stack.last_mut() {
                Some(Frame::While { parents, active, cond, iterations, until }) => {
                    let parent_ok = *parents;
                    let cond_line = *cond;
                    let invert = *until;
                    if parent_ok && *active {
                        let iters = *iterations + 1;
                        *iterations = iters;
                        if iters >= MAX_LOOP_ITERATIONS {
                            output.write_line("script: loop iteration limit reached");
                            return 1;
                        } else {
                            let cond_ok = run_line_at(
                                runtime, env, fs, output, host, &lines, cond_line, invert,
                            );
                            *active = cond_ok;
                            if cond_ok {
                                index = cond_line + 1;
                                continue;
                            }
                            stack.pop();
                        }
                    } else {
                        stack.pop();
                    }
                }
                Some(Frame::For { parents, var, words, next, body }) => {
                    let parent_ok = *parents;
                    if parent_ok && *next < words.len() {
                        env.set_var(var.clone(), words[*next].clone());
                        *next += 1;
                        let body = *body;
                        index = body;
                        continue;
                    }
                    stack.pop();
                }
                _ => {
                    output.write_line("script: done without loop");
                    return 2;
                }
            },
            Some("do") | Some("then") => { // structural no-ops: bodies follow
            }
            Some("break") if executing => {
                // Pop frames until a loop frame is popped, then skip past
                // its matching `done`.
                let Some(loop_frame) = stack.iter().rposition(is_loop) else {
                    output.write_line("script: break outside loop");
                    return 2;
                };
                let Some(done) = find_matching_done(&lines, index) else {
                    output.write_line("script: unterminated loop");
                    return 2;
                };
                stack.truncate(loop_frame);
                index = done + 1;
                continue;
            }
            Some("continue") if executing => {
                // Pop non-loop frames down to the nearest loop first:
                // the loop's `done` handler must be the stack top.
                let Some(loop_frame) = stack.iter().rposition(is_loop) else {
                    output.write_line("script: continue outside loop");
                    return 2;
                };
                let Some(done) = find_matching_done(&lines, index) else {
                    output.write_line("script: unterminated loop");
                    return 2;
                };
                stack.truncate(loop_frame + 1);
                index = done;
                continue;
            }
            Some("exit") if executing => {
                let code = rest.trim().parse::<i32>().map(|c| c as u32).unwrap_or(env.last_status());
                return code;
            }
            Some("return") if executing => {
                // Function/script body exit: stops this run_script scope.
                return rest.trim().parse::<i32>().map(|c| c as u32).unwrap_or(env.last_status());
            }
            Some("case") if rest.ends_with("in") => {
                // `case WORD in`
                let word_raw = rest.strip_suffix("in").unwrap_or(rest).trim_end().trim();
                let word = crate::runtime::expand_argument(
                    env,
                    &CommandArg::new(word_raw.to_string(), false, true),
                );
                stack.push(Frame::Case {
                    parents: executing,
                    word,
                    matched: false,
                    in_branch: false,
                });
            }
            Some("esac") => {
                if !matches!(stack.pop(), Some(Frame::Case { .. })) {
                    output.write_line("script: esac without case");
                    return 2;
                }
            }
            _ => {
                // `case` pattern lines: matched against the frame word even
                // when the frame is not executing (to find the branch).
                if let Some(Frame::Case { parents: true, word, matched, in_branch }) = stack.last_mut() {
                    if !*in_branch {
                        if let Some((pattern, tail)) = split_case_pattern(line) {
                            let word = word.clone();
                            if !*matched && case_pattern_matches(&word, &pattern) {
                                *matched = true;
                                let tail = tail.trim();
                                let one_line = tail.ends_with(";;");
                                let tail = tail.strip_suffix(";;").unwrap_or(tail).trim();
                                if !tail.is_empty() {
                                    run_cond(runtime, env, fs, output, host, tail);
                                }
                                // `pat) cmd ;;` closes the branch inline.
                                *in_branch = !one_line;
                            }
                            index += 1;
                            continue;
                        }
                    }
                }
                if let Some(name) = parse_function_head(line) {
                    let Some(close) = lines[index + 1..].iter().position(|line| *line == "}") else {
                        output.write_line("script: unterminated function");
                        return 2;
                    };
                    let close = index + 1 + close;
                    if executing {
                        env.set_function(name, lines[index + 1..close].join("\n"));
                        env.set_last_status(0);
                    }
                    index = close + 1;
                    continue;
                }
                if executing {
                    // `case` pattern line? (`pat) body ;;` / `pat)`)
                    // `;;` closes the current case branch.
                    if line == ";;" {
                        if let Some(Frame::Case { in_branch, .. }) = stack.last_mut() {
                            *in_branch = false;
                        }
                        index += 1;
                        continue;
                    }
                    // Trailing `;;` on a body line ends the branch.
                    let mut body = line;
                    let mut closed_branch = false;
                    if let Some(stripped) = line.strip_suffix(";;") {
                        body = stripped.trim();
                        closed_branch = true;
                    }
                    if !body.is_empty() {
                        run_cond(runtime, env, fs, output, host, body);
                    }
                    if closed_branch {
                        if let Some(Frame::Case { in_branch, .. }) = stack.last_mut() {
                            *in_branch = false;
                        }
                    }
                }
            }
        }
        index += 1;
    }

    if !stack.is_empty() {
        output.write_line("script: unterminated block");
        return 2;
    }
    env.last_status()
}

/// Runs one condition/statement line through the normal shell machinery
/// and returns its exit status.
fn run_cond<O: ShellOutput>(
    runtime: &ShellRuntime,
    env: &mut ShellEnvironment,
    fs: &mut MemoryVolume,
    output: &mut O,
    host: &mut dyn ShellHost,
    line: &str,
) -> bool {
    match runtime.parser.parse_script(line) {
        Ok(script) => {
            runtime.execute_script(env, fs, output, host, &script);
            env.last_status() == 0
        }
        Err(_) => {
            output.write_line("script: parse error");
            env.set_last_status(2);
            false
        }
    }
}

/// Re-runs the `while` condition stored at `cond_index` (used by `done`).
fn run_line_at<O: ShellOutput>(
    runtime: &ShellRuntime,
    env: &mut ShellEnvironment,
    fs: &mut MemoryVolume,
    output: &mut O,
    host: &mut dyn ShellHost,
    lines: &[&str],
    cond_index: usize,
    invert: bool,
) -> bool {
    // Returns "keep looping?": `until` inverts the condition.
    let line = lines[cond_index];
    let rest = line
        .strip_prefix("while")
        .or_else(|| line.strip_prefix("until"))
        .unwrap_or(line)
        .trim();
    let cond_ok = run_cond(runtime, env, fs, output, host, rest);
    cond_ok != invert
}

fn split_statements(text: &str) -> Vec<&str> {
    fn push_statement<'a>(lines: &mut Vec<&'a str>, statement: &'a str) {
        let statement = statement.trim();
        if statement.is_empty() {
            return;
        }
        if let Some((word @ ("do" | "then" | "else"), body)) = statement.split_once(char::is_whitespace) {
            lines.push(word);
            lines.push(body.trim());
        } else {
            lines.push(statement);
        }
    }

    let mut lines = Vec::new();
    for line in text.lines() {
        if !line.contains(';') {
            push_statement(&mut lines, line);
            continue;
        }
        let Ok(offsets) = crate::parser::semicolon_offsets(line) else {
            // The ordinary parser reports invalid quoting when executed.
            push_statement(&mut lines, line);
            continue;
        };
        let mut separators = offsets.into_iter().peekable();
        let mut start = 0;
        while let Some(offset) = separators.next() {
            if separators.peek() == Some(&(offset + 1)) {
                // A case terminator belongs to the preceding branch.
                let _ = separators.next();
                push_statement(&mut lines, &line[start..offset + 2]);
                start = offset + 2;
            } else {
                push_statement(&mut lines, &line[start..offset]);
                start = offset + 1;
            }
        }
        push_statement(&mut lines, &line[start..]);
    }
    lines
}

/// Splits `keyword rest` when the line starts with a control keyword.
fn split_keyword(line: &str) -> (Option<&str>, &str) {
    let (first, rest) = match line.split_once(char::is_whitespace) {
        Some((first, rest)) => (first, rest.trim()),
        None => (line, ""),
    };
    const KEYWORDS: &[&str] = &[
        "if", "then", "elif", "else", "fi", "while", "until", "do", "done", "for", "break",
        "continue", "exit", "return", "case", "esac",
    ];
    if KEYWORDS.contains(&first) {
        (Some(first), rest)
    } else {
        (None, line)
    }
}

/// Parses `VAR in w1 w2 …` with `$var` expansion over the words.
fn parse_for_head(
    runtime: &ShellRuntime,
    env: &ShellEnvironment,
    rest: &str,
) -> Option<(String, Vec<String>)> {
    let (var, words) = rest.split_once(char::is_whitespace)?;
    let words = words.trim_start();
    let words = match words.split_once(char::is_whitespace) {
        Some(("in", words)) => words,
        None if words == "in" => "",
        _ => return None,
    };
    let mut chars = var.chars();
    if !chars.next().is_some_and(|c| c == '_' || c.is_ascii_alphabetic())
        || !chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
    {
        return None;
    }
    // Reuse the shell tokenizer so quoted items and escaped spaces survive.
    let script = runtime.parser.parse_script(&format!("words {words}")).ok()?;
    let [pipeline] = script.pipelines.as_slice() else { return None };
    let [command] = pipeline.commands.as_slice() else { return None };
    if !command.redirects.is_empty() {
        return None;
    }
    let expanded = command.args.iter().map(|arg| crate::runtime::expand_argument(env, arg)).collect();
    Some((var.to_string(), expanded))
}

/// Finds the `done` matching a loop body that starts at `from`
/// (nesting-aware forward scan over control keywords).
fn is_loop(frame: &Frame) -> bool {
    matches!(frame, Frame::While { .. } | Frame::For { .. })
}

fn find_matching_done(lines: &[&str], from: usize) -> Option<usize> {
    let mut depth = 1usize;
    for (offset, line) in lines.iter().enumerate().skip(from + 1) {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (keyword, _) = split_keyword(line);
        match keyword {
            Some("while") | Some("until") | Some("for") => depth += 1,
            Some("done") => {
                depth -= 1;
                if depth == 0 {
                    return Some(offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// `name() {` — function definition head; returns the name.
pub(crate) fn parse_function_head(line: &str) -> Option<&str> {
    let (head, tail) = line.split_once("() ")?; // "name() {"
    if tail.trim() != "{" || head.contains(' ') || head.is_empty() {
        return None;
    }
    let mut chars = head.chars();
    let valid = {
        let Some(first) = chars.next() else { return None };
        (first == '_' || first.is_ascii_alphabetic())
            && chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
    };
    valid.then_some(head)
}

/// Splits a `case` pattern line `pattern) tail` (no leading keyword).
/// Alternatives use `|` inside the pattern (`a|b)`).
fn split_case_pattern(line: &str) -> Option<(&str, &str)> {
    let close = line.find(')')?;
    let pattern = line[..close].trim();
    if pattern.is_empty() {
        return None;
    }
    Some((pattern, &line[close + 1..]))
}

/// `case` pattern match: `*` wildcard anywhere (prefix/suffix segments),
/// `|`-alternatives. No `?`/`[]` (documented).
fn case_pattern_matches(word: &str, pattern: &str) -> bool {
    pattern.split('|').any(|alt| {
        let alt = alt.trim();
        if alt == "*" {
            return true;
        }
        match alt.split_once('*') {
            None => word == alt,
            Some((prefix, suffix)) => {
                word.len() >= prefix.len() + suffix.len()
                    && word.starts_with(prefix)
                    && word.ends_with(suffix)
            }
        }
    })
}

/// Sets `$1..$9`, `$#` for a function/script invocation; returns the
/// previous values for restoration.
fn stash_positional(env: &mut ShellEnvironment, params: &[String]) -> Vec<(String, Option<String>)> {
    let mut saved = Vec::new();
    for slot in 1..=9u32 {
        let name = slot.to_string();
        saved.push((name.clone(), env.vars().get(&name).cloned()));
        let value = params.get(slot as usize - 1).cloned().unwrap_or_default();
        env.set_var(name, value);
    }
    saved.push((String::from("#"), env.vars().get("#").cloned()));
    env.set_var("#", params.len().to_string());
    saved
}

/// Restores positional parameters after a function/script body ran.
fn restore_positional(env: &mut ShellEnvironment, saved: &[(String, Option<String>)]) {
    for (name, value) in saved {
        match value {
            Some(text) => env.set_var(name.clone(), text.clone()),
            None => env.unset_var(name),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{NoopShellHost, ShellSystemInfo};
    use crate::ShellOutput;
    use orbita_fs::{BlockSize, FsCapabilities, VolumeId};

    #[derive(Default)]
    struct Collect {
        text: String,
    }

    impl ShellOutput for Collect {
        fn write_line(&mut self, line: &str) {
            self.text.push_str(line);
            self.text.push('\n');
        }
        fn set_status(&mut self, _status: &str) {}
        fn clear(&mut self) {}
    }

    fn fixture(script: &str) -> (Collect, String, u32) {
        let mut fs = MemoryVolume::new(
            VolumeId(0x00AA_0001),
            BlockSize(4096),
            1024,
            FsCapabilities { block_size: BlockSize(4096), features: &[] },
        );
        let _ = fs.create_dir_all("/etc");
        let _ = fs.create_dir_all("/tmp");
        let _ = fs.create_file_path("/etc/orbita.conf", b"hostname=orbita\n");
        let runtime = ShellRuntime::new();
        let mut env = ShellEnvironment::new(ShellSystemInfo::new(
            "orbita-test", "test-gpu", "1M", "80x25", 1,
        ));
        let mut out = Collect::default();
        let mut host = NoopShellHost;
        let status = run_script(&runtime, &mut env, &mut fs, &mut out, &mut host, script, 0);
        let text = out.text.clone();
        (out, text, status)
    }

    #[test]
    fn legacy_hello_script_runs_inline_loop() {
        let (_, text, status) = fixture("echo \"Orbita shell\"\nfor i in 1 2 3; do echo \"step $i\"; done\n");
        assert_eq!(status, 0);
        assert_eq!(text, "Orbita shell\nstep 1\nstep 2\nstep 3\n");
    }

    #[test]
    fn inline_compounds_respect_quoted_and_escaped_semicolons() {
        let (_, text, status) = fixture(
            r#"if test "two;words" = 'two;words'; then echo a\;b; else echo bad; fi; echo after"#,
        );
        assert_eq!(status, 0);
        assert_eq!(text, "a;b\nafter\n");
        assert_eq!(
            split_statements("echo $(echo one; echo two); echo three # ; echo ignored"),
            ["echo $(echo one; echo two)", "echo three # ; echo ignored"],
        );
    }

    #[test]
    fn if_else_takes_matching_branch() {
        let (_, text, _) = fixture(
            "if test -f /etc/orbita.conf\nthen\n  echo yes-conf\nelse\n  echo no-conf\nfi\necho after\n",
        );
        assert!(text.contains("yes-conf"));
        assert!(!text.contains("no-conf"));
        assert!(text.contains("after"));
    }

    #[test]
    fn elif_chain_and_else() {
        let (_, text, _) = fixture(
            "if test -f /nope\nthen\n  echo a\nelif test -f /etc/orbita.conf\nthen\n  echo b\nelse\n  echo c\nfi\n",
        );
        assert!(text.contains("b"));
        assert!(!text.contains("a"));
        assert!(!text.contains("c"));
    }

    #[test]
    fn for_loop_iterates_and_expands() {
        let (_, text, _) = fixture(
            "folder='/two words'\nfor name in /etc /home /usr \"$folder\"\ndo\n  echo dir:$name\ndone\n",
        );
        assert!(text.contains("dir:/etc"));
        assert!(text.contains("dir:/home"));
        assert!(text.contains("dir:/usr"));
        assert!(text.contains("dir:/two words\n"));
    }

    #[test]
    fn while_loop_with_state_flip() {
        // The body removes the marker: exactly one iteration must run.
        let (_, text, _) = fixture(
            "fs_marker=1\nwrite /tmp/marker on\nwhile test -f /tmp/marker\ndo\n  echo spin\n  rm /tmp/marker\ndone\necho done-spinning\n",
        );
        assert_eq!(text.matches("spin").count() - text.matches("done-spinning").count(), 1);
        assert!(text.contains("done-spinning"));
    }

    #[test]
    fn and_or_chains() {
        let (_, text, _) = fixture(
            "test -f /etc/orbita.conf && echo and-ok\ntest -f /nope || echo or-ok\ntest -f /nope && echo not-run\n",
        );
        assert!(text.contains("and-ok"));
        assert!(text.contains("or-ok"));
        assert!(!text.contains("not-run"));
    }

    #[test]
    fn exit_status_propagates_and_stops() {
        let (_, text, status) = fixture("echo before\nexit 7\necho after\n");
        assert_eq!(status, 7);
        assert!(text.contains("before"));
        assert!(!text.contains("after"));
    }

    #[test]
    fn nested_if_inside_for() {
        let (_, text, _) = fixture(
            "for d in /etc /nope\ndo\n  if test -f $d/orbita.conf\n  then\n    echo found:$d\n  fi\ndone\n",
        );
        assert!(text.contains("found:/etc"));
        assert!(!text.contains("found:/nope"));
    }

    #[test]
    fn break_and_continue() {
        let (_, text, _) = fixture(
            "for d in a b c d\ndo\n  if test $d = b\n  then\n    continue\n  fi\n  if test $d = d\n  then\n    break\n  fi\n  echo item:$d\ndone\necho after-loop\n",
        );
        assert!(text.contains("item:a"));
        assert!(text.contains("item:c"));
        assert!(!text.contains("item:b"));
        assert!(!text.contains("item:d"));
        assert!(text.contains("after-loop"));
    }

    #[test]
    fn while_iteration_limit_is_enforced() {
        let (_, text, _) = fixture("write /tmp/spin x\nwhile test -f /tmp/spin\ndo\n  echo tick\ndone\n");
        // The loop cannot make progress: the limit must stop it, not hang.
        assert!(text.contains("iteration limit") || !text.contains("tick"));
    }

    #[test]
    fn arithmetic_counter_loop() {
        // The classic counter loop — impossible before $(( )).
        let (_, text, _) = fixture(
            "i=0\nwhile test $i -lt 3\ndo\n  echo tick:$i\n  i=$((i+1))\ndone\necho final:$i\n",
        );
        assert!(text.contains("tick:0"));
        assert!(text.contains("tick:1"));
        assert!(text.contains("tick:2"));
        assert!(text.contains("final:3"));
        assert!(!text.contains("tick:3"));
    }

    #[test]
    fn command_substitution_splices_output() {
        let (_, text, _) = fixture(
            "name=$(echo orbita)\necho hello-$name\necho host:$(uname)\n",
        );
        assert!(text.contains("hello-orbita"), "GOT: {text}");
        assert!(text.contains("host:orbita-test"));
    }

    #[test]
    fn arithmetic_with_variables_and_precedence() {
        let (_, text, _) = fixture("a=6\nb=7\necho $((a*b)) $(( (a+b)/2 )) $((a < b))\n");
        assert!(text.contains("42 6 1"));
    }

    #[test]
    fn functions_define_call_and_positionals() {
        let (_, text, _) = fixture(
            "greet() {\n  echo hello-$1 count=$#\n}\ngreet world\ngreet a b\n",
        );
        assert!(text.contains("hello-world count=1"), "GOT: {text}");
        assert!(text.contains("hello-a count=2"), "GOT: {text}");
    }

    #[test]
    fn writes_appends_and_runs_nested_scripts_with_arguments() {
        let (_, text, status) = fixture(
            r#"
mkdir /tmp/scripts
echo '#!/bin/sh' > /tmp/scripts/inner.sh
echo 'echo inner:$1 count:$#' >> /tmp/scripts/inner.sh
echo 'exit 7' >> /tmp/scripts/inner.sh
touch /tmp/scripts/inner.sh
echo 'scripts/inner.sh "$1" || echo child-exit:$?' > /tmp/outer.sh
echo 'echo outer:$1 count:$#' >> /tmp/outer.sh
cd /tmp
sh outer.sh "two words" extra
"#,
        );
        assert!(text.contains("inner:two words count:1\n"), "{text}");
        assert!(text.contains("child-exit:7\n"), "{text}");
        assert!(text.contains("outer:two words count:2\n"), "{text}");
        assert_eq!(status, 0);
    }

    #[test]
    fn guards_recursive_sources_and_resumes_shell_after_failure() {
        let (_, text, status) = fixture(
            "echo 'source /tmp/self.sh' > /tmp/self.sh\n. /tmp/self.sh || echo recursion-detected\necho after\n",
        );
        assert_eq!(text.matches("script: nesting too deep").count(), 1);
        assert!(text.contains("recursion-detected\nafter\n"), "{text}");
        assert_eq!(status, 0);
    }

    #[test]
    fn redirect_keeps_original_directory_and_handles_failure() {
        let (_, text, status) = fixture(
            "echo 'cd /etc; echo saved' > /tmp/change.sh\ncd /tmp\nsh ./change.sh > result.txt\ncat /tmp/result.txt\necho data > /missing/script.sh || echo save-failed\n",
        );
        assert!(text.contains("saved\n"), "{text}");
        assert!(text.contains("save-failed\n"), "{text}");
        assert_eq!(status, 0);
    }

    #[test]
    fn functions_take_quoted_arguments_and_return_status_to_pipeline() {
        let (_, text, status) = fixture(
            "probe() {\n  echo \"value:$1 count:$#\"\n  return 7\n}\nprobe \"two words\" || echo failed:$?\nprobe hello | grep value\n",
        );
        assert!(text.contains("value:two words count:1\nfailed:7\n"), "{text}");
        assert!(text.contains("value:hello count:1\n"), "{text}");
        assert_eq!(status, 0);
    }

    #[test]
    fn skipped_for_keeps_original_variable_and_break_skips_nested_until() {
        let (_, text, status) = fixture(
            "x=keep\nif false\nthen\n  for x in changed\n  do\n    echo skipped\n  done\nfi\nfor x in\n do\n  echo empty\ndone\necho $x\nfor n in 1 2\ndo\n  break\n  until true\n  do\n    echo unreachable\n  done\n  echo also-unreachable\ndone\necho reached\n",
        );
        assert!(!text.contains("skipped") && !text.contains("empty") && !text.contains("unreachable"), "{text}");
        assert!(text.contains("keep\nreached\n"), "{text}");
        assert_eq!(status, 0);
    }

    #[test]
    fn function_with_control_flow_and_return() {
        let (_, text, _) = fixture(
            "classify() {\n  if test $1 = bad\n  then\n    return 1\n  fi\n  echo good:$1\n}\nclassify ok\nclassify bad\necho after\n",
        );
        assert!(text.contains("good:ok"), "GOT: {text}");
        assert!(!text.contains("good:bad"), "GOT: {text}");
        assert!(text.contains("after"), "GOT: {text}");
    }

    #[test]
    fn case_dispatch_with_wildcard_and_alternatives() {
        let (_, text, _) = fixture(
            "for f in a.txt b.c z q\n\ndo\n  case $f in\n    *.txt) echo text:$f ;;\n    *.c|q) echo alt:$f ;;\n    *) echo other:$f ;;\n  esac\ndone\n",
        );
        assert!(text.contains("text:a.txt"), "GOT: {text}");
        assert!(text.contains("alt:b.c"), "GOT: {text}");
        assert!(text.contains("alt:q"), "GOT: {text}");
        assert!(text.contains("other:z"), "GOT: {text}");
    }

    #[test]
    fn until_loop_runs_until_true() {
        let (_, text, _) = fixture(
            "n=0\nuntil test $n -ge 2\ndo\n  n=$((n+1))\ndone\necho n=$n\n",
        );
        assert!(text.contains("n=2"), "GOT: {text}");
    }

    #[test]
    fn paren_after_arith_survives() {
        let (_, text, _) = fixture("echo \"ok (6*6=$(( 6 * 6 )))\"\n");
        assert!(text.contains("(6*6=36)"), "GOT: {text:?}");
    }
}
