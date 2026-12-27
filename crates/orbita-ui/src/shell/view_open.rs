//! Typed, deferred launches requested by a native view.
use super::{AppKind, Desktop, Request};
use crate::apps::explorer::image_path;

/// A launch accepted by the desktop's fixed target and argument grammar.
/// Markup and the application never supply a command line.
pub struct ViewOpen(Request);

impl ViewOpen {
    /// Validate a VIEW_OPEN argument and copy it into a desktop-owned request.
    pub fn parse(target: &str, arg: &str) -> Option<Self> {
        if target == "settings" {
            return matches!(
                arg,
                "display" | "appearance" | "network" | "notifications" | "security"
                    | "account" | "about" | "language"
            )
            .then(|| Self(Request::Open(AppKind::Settings, Some(arg.into()))));
        }
        if !arg.starts_with('/') || arg.len() > 1024 || arg.chars().any(char::is_control) {
            return None;
        }
        let kind = match target {
            "explorer" => AppKind::Files,
            "terminal" => AppKind::Terminal,
            "video" => AppKind::Video,
            "file" if crate::apps::explorer::video_path(arg) => AppKind::Video,
            "images" => return Some(Self(Request::OpenImage(arg.into()))),
            "file" if image_path(arg) => return Some(Self(Request::OpenImage(arg.into()))),
            "file" if AppKind::document(arg) == AppKind::Native => AppKind::Native,
            "editor" | "file" => AppKind::Editor,
            _ => return None,
        };
        Some(Self(Request::Open(kind, Some(arg.into()))))
    }
}

impl Desktop {
    /// Schedule a validated launch for the next composition pass. The host can
    /// queue this while the filesystem is borrowed or a process lock is held.
    pub fn queue_view_open(&mut self, open: ViewOpen) {
        self.requests.push(open.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_preserve_arguments_and_share_explorer_associations() {
        let path = "/home/user/кошка '23.PNG";
        for target in ["file", "images"] {
            assert_eq!(ViewOpen::parse(target, path).unwrap().0, Request::OpenImage(path.into()));
        }
        for (target, arg, kind) in [
            ("editor", path, AppKind::Editor),
            ("video", "/home/user/v.mjpeg", AppKind::Video),
            ("file", "/home/user/Film.AVI", AppKind::Video),
            ("file", "/home/user/film.y4m", AppKind::Video),
            ("file", "/home/user/film.Mp4", AppKind::Video),
            ("file", "/home/user/film.H264", AppKind::Video),
            ("file", "/home/user/film.m4v", AppKind::Video),
            ("file", "/x.sh", AppKind::Editor),
            ("file", "/home/user/space & test.ORBPAINT", AppKind::Native),
            ("editor", "/home/user/test.orbpaint", AppKind::Editor),
            ("terminal", "/home/user", AppKind::Terminal),
            ("explorer", "/", AppKind::Files),
            ("settings", "language", AppKind::Settings),
        ] {
            assert_eq!(ViewOpen::parse(target, arg).unwrap().0, Request::Open(kind, Some(arg.into())));
        }
    }

    #[test]
    fn rejects_unknown_targets_commands_and_malformed_arguments() {
        for (target, arg) in [
            ("bg", "/app"),
            ("terminal", "ls /"),
            ("editor", ""),
            ("images", "/bad\nname.png"),
            ("settings", "/home"),
            ("settings", "unknown"),
        ] {
            assert!(ViewOpen::parse(target, arg).is_none());
        }
        assert!(ViewOpen::parse("explorer", &"/".repeat(1025)).is_none());
    }

    #[test]
    fn filesystem_access_and_window_creation_are_deferred() {
        let mut desktop = Desktop::new(crate::system::DemoSystem::boxed());
        desktop.queue_view_open(ViewOpen::parse("explorer", "/home").unwrap());
        assert!(desktop.windows.is_empty());
        desktop.frame(&crate::FrameInput { width: 1280, height: 800, scale: 1., ..Default::default() });
        assert!(matches!(&desktop.windows[0].app, crate::apps::App::Files(app) if app.path == "/home"));
    }
}
