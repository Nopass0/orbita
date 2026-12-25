//! Bounded, per-session requests from interpreted shell code to the UI.
//! Never reparse arguments as commands in the desktop. No action is sent
//! to background server shells or carried into the next user's session.
use super::*;

const PENDING: usize = 16;
const SETTINGS: &[&str] = &[
    "panel",
    "icon",
    "icons",
    "dock",
    "glass",
    "brightness",
    "night",
    "rate",
    "dnd",
    "alerts",
    "launcher",
    "mixer",
    "sound",
    "timezone",
    "cursor",
    "theme",
    "lang",
    "wallpaper",
    "accent",
    "fps",
    "vsync",
    "blur",
    "anim",
    "center",
    "developer",
    "module",
    "sensors",
];

impl ShellEnvironment {
    /// Queue a single expanded action on a GUI session, preserving argv
    /// boundaries. The return value indicates acceptance, not completion.
    pub fn request_ui(&mut self, name: &str, args: &[String]) -> Result<(), &'static str> {
        if !self.interactive_accounts {
            return Err("graphical session required");
        }
        if self.ui_actions.len() >= PENDING {
            return Err("too many pending UI actions");
        }
        if name.is_empty()
            || name.len() > 32
            || !name.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
            || args.len() > 32
            || args
                .iter()
                .any(|a| a.len() > 1024 || a.chars().any(char::is_control))
            || args.iter().map(String::len).sum::<usize>() > 2048
        {
            return Err("invalid UI action or arguments");
        }
        self.ui_actions.push_back((name.into(), args.to_vec()));
        Ok(())
    }

    /// Only the desktop can consume an already validated request.
    pub fn take_ui_action(&mut self) -> Option<(String, Vec<String>)> {
        self.ui_actions.pop_front()
    }
}

pub(super) fn command(env: &mut ShellEnvironment, name: &str, args: &[String]) -> CommandResult {
    let (name, args) = if name == "ui" {
        let Some((first, tail)) = args.split_first() else {
            return CommandResult::ok(SETTINGS.join(" "), None);
        };
        (first.as_str(), tail)
    } else {
        (name, args)
    };
    // File names and library entries may contain spaces. Keep the final
    // quoted argument intact, and never send it through the UI parser.
    if name == "icon" {
        let valid_key = |s: &str| !s.is_empty()
            && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        let valid = match args {
            [key, value] => valid_key(key) && !matches!(key.as_str(), "file" | "tag")
                && !value.trim().is_empty(),
            [scope, key, value] => matches!(scope.as_str(), "file" | "tag") && valid_key(key)
                && !value.trim().is_empty(),
            _ => false,
        };
        if !valid {
            return CommandResult::err("icon: expected a target and one source", None);
        }
    } else if !SETTINGS.contains(&name)
        || args
            .iter()
            .any(|a| a.is_empty() || a.chars().any(char::is_whitespace))
    {
        return CommandResult::err("ui: expected a setting and separate arguments", None);
    }
    // Granting the outgoing session requires an interactive action.
    if name == "developer" && args == ["usb", "on"] {
        return CommandResult::err("developer: enable USB interactively in settings", None);
    }
    match env.request_ui(name, args) {
        Ok(()) => CommandResult::ok(format!("ui: queued {name}"), None),
        Err(error) => CommandResult::err(error, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbita_fs::{BlockSize, FsCapabilities, VolumeId};

    #[test]
    fn interpreter_expands_ordered_settings_but_cannot_start_a_usb_session() {
        let mut session =
            ShellEnvironment::new(ShellSystemInfo::new("test", "gpu", "1M", "80x25", 1));
        let block_size = BlockSize(4096);
        let mut volume = MemoryVolume::new(
            VolumeId(1),
            block_size,
            1024,
            FsCapabilities {
                block_size,
                features: &[],
            },
        );
        let mut run = |s: &mut ShellEnvironment, line: &str| {
            let mut output = CapturedOutput::default();
            ShellRuntime::new().execute_line(s, &mut volume, &mut output, &mut NoopShellHost, line);
            s.last_status()
        };
        assert_ne!(run(&mut session, "glass 30"), 0);
        assert_ne!(run(&mut session, "module run sample 5"), 0);
        session.enable_account_controls();
        session.set_var("entry", "sample");
        assert_eq!(run(&mut session, "module reload $entry 5"), 0);
        assert_eq!(session.take_ui_action(), Some(("module".into(), vec!["reload".into(), "sample".into(), "5".into()])));
        assert_ne!(run(&mut session, "module 'stop sample'"), 0);
        session.set_var("mode", "dark");
        assert_eq!(
            run(
                &mut session,
                "ui icons clear $mode && glass 64 && center edit notices"
            ),
            0
        );
        assert_eq!(
            session.take_ui_action(),
            Some(("icons".into(), vec!["clear".into(), "dark".into()]))
        );
        assert_eq!(
            session.take_ui_action(),
            Some(("glass".into(), vec!["64".into()]))
        );
        assert_eq!(
            session.take_ui_action(),
            Some(("center".into(), vec!["edit".into(), "notices".into()]))
        );
        for invalid in [
            "ui su",
            "developer usb on",
            "ui developer usb on",
            "ui developer 'usb on'",
            "ui unknown",
        ] {
            assert_ne!(run(&mut session, invalid), 0, "{invalid}");
        }
        assert!(session.take_ui_action().is_none());
        for _ in 0..PENDING {
            session.request_ui("icons", &[]).unwrap();
        }
        assert!(session.request_ui("icons", &[]).is_err());
        session.enter_account("jen", 1003, false, "jen");
        assert!(session.take_ui_action().is_none());
        for a in [
            vec!["a".repeat(1025)],
            vec!["one\ntwo".into()],
            vec!["".into(); 33],
        ] {
            assert!(session.request_ui("icons", &a).is_err());
        }
    }
}
