//! Requests from page links never pass a system command or a private
//! document to another process. A child is a new HTTP(S) navigation with
//! no opener. Script may request one same-origin tab per real click.
use super::super::{Panel, forms::Status as Feedback, location, resources, script::DefaultAction};
use super::{AppCx, BrowserApp, Notice, Request, Status, Tab};
use crate::apps::AppKind;
use alloc::string::String;
use orbita_web::Address;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::apps::browser) enum Destination {
    Foreground,
    Background,
    Window,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::apps::browser) enum Gesture {
    Control = 1,
    ControlShift = 2,
    Shift = 3,
    Middle = 4,
    MiddleShift = 5,
}

impl Gesture {
    pub fn destination(self) -> Destination {
        match self {
            Self::Control | Self::Middle => Destination::Background,
            Self::ControlShift | Self::MiddleShift => Destination::Foreground,
            Self::Shift => Destination::Window,
        }
    }
}

pub(in crate::apps::browser) struct Child {
    target: String,
    mode: Destination,
}

impl Tab {
    pub(in crate::apps::browser) fn popup(&mut self, action: DefaultAction, url: &str) -> bool {
        if !matches!(action, DefaultAction::Click(_)) || self.session.hidden {
            return false;
        }
        let Some(url) = resources::same_origin(self.url(), url)
            .and_then(|u| location::with_anchor(u, url).ok())
        else {
            self.session
                .console
                .push(self.session.now, 3, "window.open · same origin required");
            return false;
        };
        self.child(url, Destination::Foreground)
    }

    pub(in crate::apps::browser) fn child(&mut self, target: String, mode: Destination) -> bool {
        if self.child.is_some()
            || self.session.hidden
            || self.panel != Panel::Page
            || self.pending.is_some()
            || Address::parse(self.url()).is_none()
            || Address::parse(&target).is_none()
            || self.url().starts_with("https://") && !target.starts_with("https://")
        {
            self.forms.status = Some(Feedback::Link);
            return false;
        }
        self.child = Some(Child { target, mode });
        true
    }
}

impl BrowserApp {
    pub(in crate::apps::browser) fn follow_child(&mut self, cx: &mut AppCx) {
        let Some(child) = self.tabs[self.active].child.take() else {
            return;
        };
        if !cx.focused
            || self.overview
            || self.hidden
            || self.tabs[self.active].panel != Panel::Page
        {
            return;
        }
        let private = self.tabs[self.active].private;
        if !private && !cx.ui.touch && child.mode == Destination::Window {
            cx.requests
                .push(Request::Open(AppKind::Browser, Some(child.target)));
            return;
        }
        let Some(index) = self.push_tab(private) else {
            let l = cx.settings.language;
            cx.notify(Notice::new(
                l.text("Вкладки", "Tabs"),
                l.text("Открыто 24 вкладки", "24 tabs open"),
                Status::Info,
            ));
            return;
        };
        let foreground = child.mode != Destination::Background;
        if foreground {
            self.select(index);
            cx.ui.focus = None;
            cx.ui.hide_keyboard = true;
            cx.ui.keys_taken = true;
        }
        let tab = &mut self.tabs[index];
        tab.session.hidden = !foreground;
        tab.navigate(&child.target, cx.sys);
        cx.ui.anims.mark_active();
    }
}
