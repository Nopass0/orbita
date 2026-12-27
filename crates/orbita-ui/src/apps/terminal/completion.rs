//! Bounded, non-executing completion for the terminal prompt.

use alloc::{string::String, vec::Vec};
use crate::{input::{FrameInput, Key}, system::{SystemPort, join_path}, ui::TextEdit};

const DESKTOP_COMMANDS: &[&str] = &[
    "download", "speedtest", "account", "android", "java", "compat", "module", "lock", "passwd", "id", "whoami", "su",
    "accent", "anim", "blur", "glass", "edit", "exit", "fps", "layout", "locale", "nano", "notify",
    "battery", "sim", "airplane", "call", "sensors", "display", "brightness", "center", "developer", "open", "theme", "vim", "vsync", "wallpaper", "cursor", "dnd", "dock", "icon", "icons",
    "alerts", "scale", "launcher", "night", "panel", "play", "rate", "timezone", "ui",
    "history", "sound", "lang", "volume", "previews",
];
const DISPLAY_LIMIT: usize = 12;

/// Recognizes an unmodified, pressed Tab without stealing window shortcuts.
pub(super) fn pressed(input: &FrameInput) -> bool {
    input.keys.iter().any(|k| {
        k.down && k.key == Key::Tab && !(k.mods.ctrl || k.mods.alt || k.mods.logo || k.mods.shift)
    })
}

struct Word {
    start: usize,
    cursor: usize,
    first: String,
    second: String,
    index: usize,
    redirect: bool,
    value: String,
}

/// Finds a complete-to-the-cursor literal shell word. Malformed or expansion
/// syntax is left alone rather than guessing how to rewrite a command.
fn word_at(edit: &TextEdit) -> Option<Word> {
    if edit.cursor != edit.anchor {
        return None;
    }
    let cursor = edit.text.char_indices().nth(edit.cursor).map_or(edit.text.len(), |(i, _)| i);
    if edit.text[cursor..].chars().next().is_some_and(|c| !boundary(c)) {
        return None;
    }

    let mut word = Word { start: 0, cursor, first: String::new(), second: String::new(), index: 0, redirect: false, value: String::new() };
    let mut quoted = false;
    let mut escaped = false;
    let mut active = false;
    let mut redirect_word = false;
    for (i, c) in edit.text[..cursor].char_indices() {
        if escaped {
            word.value.push(c);
            escaped = false;
            continue;
        }
        if c == '\'' {
            quoted = !quoted;
            active = true;
            continue;
        }
        if quoted {
            if c.is_control() {
                return None;
            }
            word.value.push(c);
            continue;
        }
        match c {
            '\\' => {
                escaped = true;
                active = true;
            }
            '$' | '"' | '`' | '(' | ')' | '\r' | '\n' => return None,
            '#' if !active => return None,
            c if boundary(c) => {
                if active && !redirect_word {
                    if word.index == 0 {
                        word.first = core::mem::take(&mut word.value);
                    } else if word.index == 1 && word.first == "module" {
                        word.second = core::mem::take(&mut word.value);
                    }
                    word.index += 1;
                }
                if active {
                    redirect_word = false;
                }
                active = false;
                word.value.clear();
                word.start = i + c.len_utf8();
                match c {
                    ';' | '|' | '&' => {
                        word.first.clear();
                        word.second.clear();
                        word.index = 0;
                        redirect_word = false;
                    }
                    '>' | '<' => redirect_word = true,
                    _ => {}
                }
            }
            c => {
                if c.is_control() {
                    return None;
                }
                active = true;
                word.value.push(c);
            }
        }
    }
    if escaped {
        return None;
    }
    word.redirect = redirect_word;
    Some(word)
}

/// Matches the ASCII separators consumed by the shell tokenizer.
fn boundary(c: char) -> bool {
    matches!(c, ' ' | '\t' | ';' | '|' | '&' | '<' | '>')
}

/// Encodes a filesystem name as one shell literal, even if it contains
/// syntax, expansion markers, or apostrophes.
fn shell_literal(value: &str) -> String {
    if value.chars().all(|c| c.is_alphanumeric() || matches!(c, '/' | '.' | '_' | '-')) {
        return String::from(value);
    }
    let mut quoted = String::from("'");
    for c in value.chars() {
        if c == '\'' {
            quoted.push_str("'\\''");
        } else {
            quoted.push(c);
        }
    }
    quoted.push('\'');
    quoted
}

#[derive(Default)]
struct Matches {
    common: String,
    items: Vec<String>,
    count: usize,
    one_dir: bool,
}

impl Matches {
    /// Tracks a UTF-8-safe common prefix across all matches while retaining
    /// at most DISPLAY_LIMIT visible suggestions.
    fn add(&mut self, value: &str, dir: bool) {
        if self.count == 0 {
            self.common.push_str(value);
            self.one_dir = dir;
        } else {
            let common_len = self.common.chars().zip(value.chars())
                .take_while(|(a, b)| a == b).map(|(c, _)| c.len_utf8()).sum();
            self.common.truncate(common_len);
        }
        self.count += 1;
        if self.items.len() < DISPLAY_LIMIT {
            self.items.push(String::from(value));
        }
    }
}

/// Completes the word at a collapsed caret. The editable prompt is updated
/// with an unambiguous completion; ambiguous candidates are returned as a
/// bounded hint. SystemPort is used only for directory listing.
pub(super) fn complete(edit: &mut TextEdit, cwd: &str, system: &mut dyn SystemPort) -> Option<String> {
    complete_from(edit, cwd, |path, _, _| system.list_dir(path).ok())
}

fn request(path: &str, prefix: &str, folders: bool, cursor: usize, draft: &str) -> String {
    let kind = if folders { "folders" } else { "all" };
    alloc::format!("complete\n{path}\n{prefix}\n{kind}\n{cursor}\n{draft}")
}

/// Commands are known locally. A filesystem lookup is deferred to the worker
/// and tied to the exact draft and cursor that requested it.
pub(super) fn begin(edit: &mut TextEdit, cwd: &str, remote: &mut crate::apps::workspace::Endpoint) -> Option<String> {
    let cursor = edit.cursor;
    let draft = edit.text.clone();
    complete_from(edit, cwd, |path, prefix, folders| {
        remote.latest("complete\n", request(path, prefix, folders, cursor, &draft));
        None
    })
}

pub(super) fn finish(edit: &mut TextEdit, cwd: &str, sent: &str, response: &str) -> Option<String> {
    let cursor = edit.cursor;
    let draft = edit.text.clone();
    let ("matches", data) = orbita_sdk::view::workspace::split(response) else { return None };
    // A user edit after Tab may turn the input into a different command.
    // Only an exact draft/caret match may insert even a local completion.
    let (_, rest) = sent.split_once('\n')?;
    let (position, original) = rest.splitn(4, '\n').nth(3)?.split_once('\n')?;
    if position.parse::<usize>().ok()? != cursor || original != draft { return None; }
    complete_from(edit, cwd, |path, prefix, folders| {
        if request(path, prefix, folders, cursor, &draft) != sent { return None; }
        Some(data.lines().filter_map(|name| {
            let is_dir = name.ends_with('/');
            let name = name.trim_end_matches('/');
            if name.is_empty() || name.contains('/') || matches!(name, "." | "..") { return None; }
            Some(crate::system::DirEntry { name: String::from(name), is_dir, size: 0 })
        }).collect())
    })
}

fn complete_from(
    edit: &mut TextEdit, cwd: &str,
    list: impl FnOnce(&str, &str, bool) -> Option<Vec<crate::system::DirEntry>>,
) -> Option<String> {
    let word = word_at(edit)?;
    let prefix = word.value.as_str();
    let mut matches = Matches::default();

    if !word.redirect && word.index == 0 && !prefix.contains('/') {
        #[cfg(feature = "system")]
        for name in orbita_shell::builtin_command_names() {
            if !DESKTOP_COMMANDS.contains(name) && name.starts_with(prefix) {
                matches.add(name, false);
            }
        }
        for name in DESKTOP_COMMANDS {
            if name.starts_with(prefix) {
                matches.add(name, false);
            }
        }
    } else if !word.redirect && word.index == 1 && word.first == "history" {
        for arg in ["--find", "-c"] {
            if arg.starts_with(prefix) { matches.add(arg, false); }
        }
    } else if !word.redirect && word.first == "module" {
        if word.index == 1 {
            for verb in ["new", "edit", "build", "load", "reload", "run", "watch", "unwatch",
                         "stop", "eval", "list", "cancel", "sample"] {
                if verb.starts_with(prefix) {
                    matches.add(verb, false);
                }
            }
        } else if word.index == 2 {
            let extension = match word.second.as_str() {
                "edit" | "build" | "reload" | "watch" | "unwatch" => ".wat",
                "run" | "load" | "stop" | "eval" => ".wasm",
                _ => return None,
            };
            for item in list(orbita_modules::FOLDER, prefix, false)? {
                if !item.is_dir && let Some(name) = item.name.strip_suffix(extension)
                    && name.starts_with(prefix) && orbita_modules::identifier(name)
                {
                    matches.add(name, false);
                }
            }
        }
    } else if !word.redirect && word.index == 1 && word.first == "open" {
        for app in crate::apps::AppKind::ALL {
            if app.key().starts_with(prefix) {
                matches.add(app.key(), false);
            }
        }
    } else {
        // These desktop commands don't use shell tokenization for their
        // arguments. Do not insert shell-quoted filenames into them.
        if matches!(word.first.as_str(), "open" | "edit" | "nano" | "vim" | "notify") {
            return None;
        }
        let leaf_offset = prefix.rfind('/').map_or(0, |i| i + 1);
        let (dir, leaf) = prefix.split_at(leaf_offset);
        let lookup = if dir.starts_with('/') { String::from(dir) } else { join_path(cwd, dir) };
        let directories_only = !word.redirect && word.first == "cd";
        let entries = list(&lookup, leaf, directories_only)?;
        for entry in entries {
            if entry.name.starts_with(leaf) && !entry.name.chars().any(char::is_control)
                && (!directories_only || entry.is_dir)
            {
                let mut value = String::from(dir);
                value.push_str(&entry.name);
                if entry.is_dir {
                    value.push('/');
                }
                matches.add(&value, entry.is_dir);
            }
        }
    }

    if matches.count == 0 {
        return None;
    }
    if matches.count > 1 && matches.common.len() <= prefix.len() {
        let mut hint = matches.items.iter().map(|s| shell_literal(s)).collect::<Vec<_>>().join("  ");
        if matches.count > DISPLAY_LIMIT {
            hint.push_str("  …");
        }
        return Some(hint);
    }

    let mut candidate = shell_literal(&matches.common);
    if matches.count == 1 && !matches.one_dir && !edit.text[word.cursor..].starts_with([' ', '\t']) {
        candidate.push(' ');
    }
    edit.text.replace_range(word.start..word.cursor, &candidate);
    edit.cursor = edit.text[..word.start + candidate.len()].chars().count();
    edit.anchor = edit.cursor;
    None
}

#[cfg(all(test, feature = "system"))]
mod tests {
    use super::*;
    use crate::{input::{KeyEvent, Modifiers}, system::ShellPort};

    #[test]
    fn async_completion_does_not_clobber_edits_or_inject_shell_syntax() {
        let mut channel = crate::apps::workspace::Endpoint::default();
        let mut edit = TextEdit::new("cat до");
        begin(&mut edit, "/home", &mut channel);
        let sent = String::from_utf8(channel.take().unwrap()).unwrap();
        assert_eq!(sent, "complete\n/home/\nдо\nall\n6\ncat до");
        edit.set("cat до!");
        finish(&mut edit, "/home", &sent, "matches\nдокумент");
        assert_eq!(edit.text, "cat до!");
        edit.set("cat до");
        finish(&mut edit, "/home", &sent, "matches\nдокумент; echo test");
        assert_eq!(edit.text, "cat 'документ; echo test' ");
    }

    #[test]
    fn matches_plain_tab_not_a_desktop_shortcut() {
        let mut input = FrameInput::default();
        input.keys.push(KeyEvent { key: Key::Tab, down: true, mods: Modifiers::default() });
        assert!(pressed(&input));
        input.keys[0].mods.ctrl = true;
        assert!(!pressed(&input));
        input.keys[0].mods.ctrl = false;
        input.keys[0].down = false;
        assert!(!pressed(&input));
    }

    #[test]
    fn ambiguous_prefix_keeps_draft_until_a_command_is_unique() {
        let mut system = ShellPort::demo("test", "test");
        let mut edit = TextEdit::new("ca");
        let hint = complete(&mut edit, "/", &mut system).unwrap();
        assert!(hint.split_whitespace().any(|name| name == "call"));
        assert!(hint.split_whitespace().any(|name| name == "cat"));
        assert_eq!((edit.text.as_str(), edit.cursor, edit.anchor), ("ca", 2, 2));
        edit.set("cat");
        assert!(complete(&mut edit, "/", &mut system).is_none());
        assert_eq!((edit.text.as_str(), edit.cursor, edit.anchor), ("cat ", 4, 4));
    }

    #[test]
    fn completes_builtin_app_and_command_after_a_pipe() {
        let mut system = ShellPort::demo("test", "test");
        for (draft, expected) in [("memi", "meminfo "), ("open cal", "open calculator "), ("cat /etc/os-release | gre", "cat /etc/os-release | grep ")] {
            let mut edit = TextEdit::new(draft);
            assert!(complete(&mut edit, "/", &mut system).is_none());
            assert_eq!(edit.text, expected);
            assert_eq!(edit.cursor, edit.text.chars().count());
        }
    }

    #[test]
    fn completes_module_actions_and_only_suitable_literal_files() {
        let mut system = ShellPort::demo("test", "test");
        system.mkdir(orbita_modules::FOLDER).unwrap();
        for file in ["thermo.wat", "theme.wasm", "the &.wat", "theme.wat.old"] {
            system.write_file(&join_path(orbita_modules::FOLDER, file), b"").unwrap();
        }
        for (draft, expected) in [
            ("module wa", "module watch "),
            ("module edit the", "module edit thermo "),
            ("module eval the", "module eval theme "),
            ("module new the", "module new the"),
        ] {
            let mut edit = TextEdit::new(draft);
            assert_eq!(complete(&mut edit, "/", &mut system), None);
            assert_eq!(edit.text, expected);
        }
    }

    #[test]
    fn completes_relative_directory_and_a_literal_filename_with_shell_syntax() {
        let mut system = ShellPort::demo("test", "test");
        let cwd = "/home/user/work";
        let dir = "/home/user/work/new place";
        let path = "/home/user/work/new place/тест & '$cash.txt";
        system.mkdir(dir).unwrap();
        system.write_file(path, b"literal").unwrap();
        system.write_file("/home/user/work/new file", b"other").unwrap();
        let mut edit = TextEdit::new("cd ne");
        assert_eq!(complete(&mut edit, cwd, &mut system), None);
        assert_eq!(edit.text, "cd 'new place/'");

        let mut edit = TextEdit::new("cat new\\ place/те");
        assert_eq!(complete(&mut edit, cwd, &mut system), None);
        assert_eq!(edit.text, "cat 'new place/тест & '\\''$cash.txt' ");
        let mut cwd = String::from(cwd);
        let o = system.exec_at(&mut cwd, &edit.text);
        assert_eq!(o.status, 0);
        assert_eq!(o.lines, ["literal"]);
    }

    #[test]
    fn ambiguous_utf8_prefix_and_mid_line_completion_preserve_the_rest() {
        let mut system = ShellPort::demo("test", "test");
        for name in ["тест-a", "тест-b"] {
            system.write_file(&join_path("/tmp", name), b"").unwrap();
        }
        let mut edit = TextEdit::new("cat те > output");
        edit.cursor = "cat те".chars().count();
        edit.anchor = edit.cursor;
        assert_eq!(complete(&mut edit, "/tmp", &mut system), None);
        assert_eq!(edit.text, "cat тест- > output");
        assert_eq!(edit.cursor, "cat тест-".chars().count());
        assert_eq!(complete(&mut edit, "/tmp", &mut system).as_deref(), Some("тест-a  тест-b"));
        assert_eq!(edit.text, "cat тест- > output");
    }

    #[test]
    fn unsupported_or_unsafe_context_does_not_mutate_prompt() {
        let mut system = ShellPort::demo("test", "test");
        for draft in ["cat $(echo /etc)", "cat \"/et", "# memi", "cat new\\", "notify no"] {
            let mut edit = TextEdit::new(draft);
            assert_eq!(complete(&mut edit, "/", &mut system), None);
            assert_eq!(edit.text, draft);
        }
    }
}
