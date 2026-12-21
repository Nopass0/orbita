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
            "start" => return "ready".into(),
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
        if line.len() <= 4096 && self.history.back().is_none_or(|s| s != line) {
            if self.history.len() == 128 { self.history.pop_front(); }
            self.history.push_back(line.to_owned());
        }
        let (command, args) = line.split_once(' ').unwrap_or((line, ""));
        match command {
            "exit" => "close".into(),
            "open" => format!("launch\n{}", args.trim()),
            "edit" | "nano" | "vim" => format!("edit\n{}", args.trim()),
            "notify" => format!("notify\n{}", args.trim()),
            "history" if args.is_empty() => {
                let lines = self.history.iter().enumerate().map(|(i, s)| format!("{:3}  {s}", i + 1))
                    .collect::<Vec<_>>().join("\n");
                format!("output\n{lines}")
            }
            _ => match line.split_whitespace().next().unwrap_or_default() {
                "panel" | "launcher" | "sound" | "timezone" | "cursor" | "theme" | "lang" |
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
        assert_eq!(s.handle("execute", "exit"), "close");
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
