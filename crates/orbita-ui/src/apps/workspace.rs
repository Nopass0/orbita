//! Host end of a process-bound SDK workspace. No synchronous IPC in the UI loop.
use alloc::{collections::VecDeque, string::String, sync::Arc, vec::Vec};
use crate::gfx::bitmap::BitmapWallpaper;
use orbita_sdk::view::workspace::LIMIT;
use super::App;
use crate::system::SystemPort;

/// A bounded FIFO, co-located with its window. The original request is retained
/// to authorize replies against user input, never against process-supplied paths.
#[derive(Default)]
pub struct Endpoint {
    queue: VecDeque<String>,
    pending: bool,
    response: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_never_replaces_an_inflight_request_or_accepts_two_replies() {
        let mut e = Endpoint::default();
        assert!(!e.post("x".repeat(LIMIT + 1)));
        e.reply(b"unsolicited".to_vec());
        assert!(e.received().is_none());
        assert!(e.post("change 1".into()));
        assert!(e.has_work());
        assert_eq!(e.take().unwrap(), b"change 1");
        assert!(e.latest("change ", "change 2".into()));
        assert!(e.latest("change ", "change 3".into()));
        assert!(!e.has_work());
        e.reply(b"ok".to_vec());
        e.reply(b"duplicate".to_vec());
        assert_eq!(e.take(), None);
        assert_eq!(e.received(), Some(("change 1".into(), "ok".into())));
        assert_eq!(e.take().unwrap(), b"change 3");
        e.reply(alloc::vec![0xff]);
        assert_eq!(e.received().unwrap().1, "error\ninvalid UTF-8");
        assert!(e.take().is_none());
    }

    #[test]
    fn surfaces_cannot_replace_an_unsent_or_completed_reply() {
        let mut app = App::remote("browser", None, &mut crate::system::NullSystem).unwrap();
        let image = Arc::new(BitmapWallpaper::from_rgb24(2, 1, &[0; 6]).unwrap());
        assert!(!app.workspace_reply(b"unsolicited".to_vec(), Some(image.clone())));
        assert_eq!(Arc::strong_count(&image), 1);
        assert!(app.endpoint_mut().unwrap().take().is_some());
        assert!(app.workspace_reply(b"page".to_vec(), Some(image.clone())));
        assert!(!app.workspace_reply(b"new".to_vec(), Some(image.clone())));
        assert_eq!(Arc::strong_count(&image), 2);
        assert_eq!(app.endpoint_mut().unwrap().received().unwrap().1, "page");
        drop(app);
        assert_eq!(Arc::strong_count(&image), 1);
        let mut editor = App::remote("editor", None, &mut crate::system::NullSystem).unwrap();
        assert!(editor.endpoint_mut().unwrap().take().is_some());
        assert!(!editor.workspace_reply(b"ok".to_vec(), Some(image.clone())));
        assert!(editor.workspace_reply(b"ok".to_vec(), None));
        assert_eq!(Arc::strong_count(&image), 1);
    }

    #[test]
    fn workspace_registration_is_separate_from_ordinary_desktop_apps() {
        let sys = &mut crate::system::NullSystem;
        assert!(App::remote("unregistered", None, sys).is_none());
        for name in ["editor", "terminal", "explorer", "preferences", "browser"] {
            let mut app = App::remote(name, None, sys).unwrap();
            assert!(app.endpoint_mut().unwrap().has_work());
            assert!(App::new(app.kind(), None, sys).endpoint_mut().is_none());
        }
    }
}

impl Endpoint {
    /// Low-priority work (e.g. thumbnails) may start only after all pending
    /// input and replies, including a directory change, have been applied.
    pub(super) fn idle(&self) -> bool { self.queue.is_empty() }

    pub(super) fn post(&mut self, request: String) -> bool {
        if request.is_empty() || request.len() > LIMIT || self.queue.len() >= 32 { return false; }
        self.queue.push_back(request);
        true
    }

    /// Replace only an unsent adjacent event of the same kind, e.g. the
    /// intermediate samples of a slider drag. Never replace a sent message.
    pub(super) fn latest(&mut self, prefix: &str, request: String) -> bool {
        if request.len() <= LIMIT && self.queue.len() > usize::from(self.pending)
            && self.queue.back().is_some_and(|last| last.starts_with(prefix)) {
            self.queue.pop_back();
        }
        self.post(request)
    }

    /// Send at most one request until its response has been applied to the UI.
    pub fn take(&mut self) -> Option<Vec<u8>> {
        if self.pending { return None; }
        let head = self.queue.front()?;
        self.pending = true;
        Some(head.as_bytes().to_vec())
    }

    /// Whether the next host poll can dispatch a new request immediately.
    /// Waiting for a process reply must not trigger a busy frame loop.
    pub fn has_work(&self) -> bool { !self.pending && !self.queue.is_empty() }

    /// Only accept a single response to a request that was actually sent.
    pub fn reply(&mut self, bytes: Vec<u8>) {
        if self.pending && self.response.is_none() && bytes.len() <= LIMIT {
            self.response = Some(String::from_utf8(bytes).unwrap_or_else(|_| String::from("error\ninvalid UTF-8")));
        }
    }

    pub(super) fn received(&mut self) -> Option<(String, String)> {
        let reply = self.response.take()?;
        self.pending = false;
        Some((self.queue.pop_front()?, reply))
    }
}

impl App {
    /// Construct only registered workspace controls. The package name comes
    /// from the kernel's launch record, never from the message payload.
    pub fn remote(name: &str, arg: Option<&str>, sys: &mut dyn SystemPort) -> Option<Self> {
        let mut channel = Endpoint::default();
        Some(match name {
            "browser" => Self::Browser(super::browser::BrowserApp::connect(arg)),
            "terminal" => {
                let mut t = super::terminal::TerminalApp::hosted(None, sys);
                let start = match arg {
                    Some(path) => alloc::format!("start\n{path}"),
                    None => String::from("start"),
                };
                if !channel.post(start) { return None; }
                t.remote = Some(channel);
                Self::Terminal(t)
            }
            "editor" => {
                Self::Editor(super::editor::EditorApp::connect(arg, sys)?)
            }
            "explorer" => {
                let mut e = super::sdk_explorer::ExplorerApp::empty(arg.unwrap_or("/home/user"));
                if !channel.post(alloc::format!("list\n{}", e.path)) { return None; }
                e.remote = Some(channel);
                Self::FilePanel(e)
            }
            "preferences" => {
                let mut s = super::sdk_settings::SettingsApp::new(arg);
                channel.post(alloc::format!("page\n{}", s.section_key()));
                s.remote = Some(channel);
                Self::Preferences(s)
            }
            _ => return None,
        })
    }

    /// Deliver a workspace response without displaying a surface under the
    /// previous address. A surface belongs only to a pending browser request.
    pub fn workspace_reply(&mut self, reply: Vec<u8>, image: Option<Arc<BitmapWallpaper>>) -> bool {
        let Some(channel) = self.endpoint_mut() else { return false };
        if !channel.pending || channel.response.is_some() || reply.len() > LIMIT {
            return false;
        }
        let payload = match (image, &mut *self) {
            (Some(image), Self::Browser(browser)) => {
                if browser.present_frame(image) { reply }
                else { b"error\ninvalid browser surface".to_vec() }
            }
            (Some(_), _) => return false,
            (None, _) => reply,
        };
        let Some(channel) = self.endpoint_mut() else { return false };
        channel.reply(payload);
        true
    }

    /// Private mailbox for this window, absent for ordinary OV01 views.
    pub fn endpoint_mut(&mut self) -> Option<&mut Endpoint> {
        match self {
            Self::Browser(b) => b.endpoint_mut(),
            Self::Terminal(t) => t.remote.as_mut(),
            Self::Editor(e) => e.remote.as_mut(),
            Self::FilePanel(e) => e.remote.as_mut(),
            Self::Preferences(s) => s.remote.as_mut(),
            _ => None,
        }
    }
}
