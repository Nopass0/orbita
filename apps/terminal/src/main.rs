//! Terminal controller. The desktop renders the prompt and selection and
//! executes authorized service calls. Command routing and history live here.
use orbita_sdk::view::workspace;
use std::collections::VecDeque;

fn suggestions(mut entries: Vec<String>, prefix: &str, folders: bool) -> String {
    entries.retain(|entry| {
        let name = entry.trim_end_matches('/');
        (!folders || entry.ends_with('/')) && name.starts_with(prefix)
            && !name.is_empty() && !name.contains('/') && !name.chars().any(char::is_control)
    });
    entries.sort_by(|a, b| b.ends_with('/').cmp(&a.ends_with('/')).then(a.cmp(b)));
    format!("matches\n{}", entries.join("\n"))
}

#[derive(Default)]
struct Session {
    history: VecDeque<String>,
}

impl Session {
    fn handle(&mut self, event: &str, line: &str) -> String {
        match event {
            "start" => return if line.is_empty() || (line.starts_with('/')
                && !line.chars().any(char::is_control)
                && std::fs::metadata(line).is_ok_and(|m| m.is_dir())) {
                "ready".into()
            } else { "missing".into() },
            "reverse" => {
                // A 128-bit answer covers the entire history without sending
                // command text back into the editable terminal control.
                let mut hits = 0u128;
                if !line.is_empty() && line.len() <= 256 {
                    for (i, command) in self.history.iter().enumerate() {
                        if command.contains(line) { hits |= 1 << i; }
                    }
                }
                return format!("matches\n{hits:x}");
            }
            "complete" => {
                let (dir, rest) = workspace::split(line);
                let (prefix, rest) = workspace::split(rest);
                let (kind, _) = workspace::split(rest);
                return match orbita_sdk::sys::fs::list_dir(dir) {
                    Ok(entries) => suggestions(entries, prefix, kind == "folders"),
                    Err(_) => "matches".into(),
                };
            }
            "execute" => {}
            _ => return "error".into(),
        }
        let line = line.trim();
        if line.is_empty() { return "empty".into(); }
        workspace::history::record(&mut self.history, line);
        let (command, args) = line.split_once(' ').unwrap_or((line, ""));
        match command {
            "exit" => "close".into(),
            "open" => format!("launch\n{}", args.trim()),
            "edit" | "nano" | "vim" => format!("edit\n{}", args.trim()),
            "notify" => format!("notify\n{}", args.trim()),
            "history" => format!("output\n{}", workspace::history::listing(&self.history, args)),
            _ => match line.split_whitespace().next().unwrap_or_default() {
                "panel" | "launcher" | "sound" | "timezone" | "cursor" | "theme" | "lang" |
                "icons" | "previews" | "volume" |
                "wallpaper" | "accent" | "fps" | "vsync" | "blur" | "anim" => "desktop".into(),
                _ => "interpreter".into(),
            },
        }
    }
}

fn main() {
    let mut session = Session::default();
    workspace::run(|event, value| session.handle(event, value));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn startup_rejects_relative_and_control_paths_before_the_prompt() {
        let mut session = Session::default();
        assert_eq!(session.handle("start", ""), "ready");
        assert_eq!(session.handle("start", "relative"), "missing");
        assert_eq!(session.handle("start", "/line\nseparator"), "missing");
        assert!(session.history.is_empty());
    }

    #[test]
    fn reverse_search_covers_only_the_retained_history_without_adding_to_it() {
        let mut s = Session::default();
        for i in 0..130 { s.handle("execute", &format!("echo поиск {i}")); }
        assert_eq!(s.handle("reverse", "поиск"), format!("matches\n{:x}", u128::MAX));
        assert_eq!(s.handle("reverse", "поиск 129"), format!("matches\n{:x}", 1u128 << 127));
        assert_eq!(s.handle("reverse", "поиск 0"), "matches\n0");
        assert_eq!(s.handle("reverse", ""), "matches\n0");
        assert_eq!(s.history.len(), 128);
    }

    #[test]
    fn completion_filters_before_sending_and_keeps_literal_names() {
        let entries = vec!["файл & foo".into(), "фото/".into(), "пропустить".into(), "ф\nb".into()];
        assert_eq!(suggestions(entries.clone(), "ф", true), "matches\nфото/");
        assert_eq!(suggestions(entries, "ф", false), "matches\nфото/\nфайл & foo");
    }

    #[test]
    fn literals_and_pipelines_do_not_become_desktop_actions() {
        let mut s = Session::default();
        assert_eq!(s.handle("execute", "echo 'edit x' | cat"), "interpreter");
        assert_eq!(s.handle("execute", "open editor /a b"), "launch\neditor /a b");
        assert_eq!(s.handle("execute", "nano  заметки.txt"), "edit\nзаметки.txt");
        assert_eq!(s.handle("execute", "theme\tlight"), "desktop");
        for command in ["icons tinted", "volume 18", "previews hide"] {
            assert_eq!(s.handle("execute", command), "desktop");
        }
        assert_eq!(s.handle("execute", "echo volume 100"), "interpreter");
        assert_eq!(s.handle("execute", "exit"), "close");
    }
    #[test]
    fn history_queries_are_private_and_clear_resets_reverse_search() {
        let mut s = Session::default();
        s.handle("execute", "echo привет");
        s.handle("execute", "ls");
        assert_eq!(s.handle("execute", "history --find привет"), "output\n  1  echo привет");
        assert_eq!(s.handle("execute", "history 1"), "output\n  2  ls");
        assert_eq!(s.handle("execute", "history -c"), "output\n");
        assert_eq!(s.handle("reverse", "привет"), "matches\n0");
    }

    #[test]
    fn command_history_is_bounded_deduplicated_and_private() {
        let mut s = Session::default();
        for i in 0..130 { s.handle("execute", &format!("echo {i}")); }
        s.handle("execute", "echo 129");
        let result = s.handle("execute", "history");
        assert!(!result.contains("echo 0\n"));
        assert_eq!(result.matches("echo 129").count(), 1);
        assert_eq!(result.lines().count(), 129);
        assert_eq!(Session::default().handle("execute", "history"), "output\n  1  history");
    }
}
