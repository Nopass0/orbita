//! One private browser tab for an installed Android caller. A callback
//! never enters navigation, JS changes, history, bookmarks or a Request.
use super::super::{
    Panel, Tab, client, profile,
    script::{DefaultAction, Event},
};
use super::{AppCx, BrowserApp, Request, SystemPort};
use alloc::boxed::Box;
use orbita_apk::{BrowserReply, BrowserRoute};
use orbita_web::Address;

pub(in crate::apps::browser) struct Visit {
    owner: u64,
    generation: u64,
    origin: Address,
    deadline: f64,
    route: Option<BrowserRoute>,
    reply: Option<BrowserReply>,
}

pub(crate) struct Answer {
    pub(crate) owner: u64,
    pub(crate) generation: u64,
    pub(crate) origin: Address,
    pub(crate) deadline: f64,
    pub(crate) reply: BrowserReply,
}

impl BrowserApp {
    pub(crate) fn android_visit(
        grant: (Address, BrowserRoute),
        owner: u64,
        generation: u64,
        now: f64,
        sys: &mut dyn SystemPort,
        settings: &crate::shell::Settings,
        phone: bool,
    ) -> Option<Self> {
        let (destination, route) = grant;
        if !destination.secure() || !now.is_finite() {
            return None;
        }
        let origin = destination.resolve("/")?;
        let mut tab = Tab::blank(0);
        tab.private = true;
        tab.owns_library = true;
        tab.language = settings.language;
        tab.device = client::Device::read(settings, phone);
        tab.apply_preferences(profile::Preferences::read(sys));
        tab.navigate(destination.as_str(), sys);
        tab.visit = Some(Box::new(Visit {
            owner,
            generation,
            origin,
            deadline: now + 300.,
            route: Some(route),
            reply: None,
        }));
        Some(Self::with_tab(tab))
    }

    pub(super) fn check_android_visit(&mut self, cx: &AppCx) {
        let tab = &mut self.tabs[self.active];
        if tab.visit.is_some() && (!cx.focused || self.overview || !tab.valid_visit(cx.ui.now)) {
            tab.visit = None;
        }
    }

    pub(super) fn return_to_android(&mut self, cx: &mut AppCx) {
        self.check_android_visit(cx);
        if self.tabs[self.active]
            .visit
            .as_ref()
            .is_some_and(|v| v.reply.is_some())
        {
            cx.requests.push(Request::AndroidReturn(cx.wid));
        }
    }

    pub(crate) fn take_android_answer(&mut self, now: f64) -> Option<Answer> {
        let tab = self.tabs.get_mut(self.active)?;
        if self.hidden || self.overview || !tab.valid_visit(now) {
            return None;
        }
        let visit = *tab.visit.take()?;
        Some(Answer {
            owner: visit.owner,
            generation: visit.generation,
            origin: visit.origin,
            deadline: visit.deadline,
            reply: visit.reply?,
        })
    }
}

impl Tab {
    fn valid_visit(&self, now: f64) -> bool {
        self.private
            && !self.session.hidden
            && self.panel == Panel::Page
            && self.problem.is_none()
            && self.visit.as_ref().is_some_and(|visit| {
                now <= visit.deadline
                    && Address::parse(self.url()).is_some_and(|u| visit.origin.same_origin(&u))
            })
    }

    // The event comes directly from the trusted pointer or keyboard
    // handler, before script execution. Do not accept any JS-provided
    // navigation target, simulated click, subframe or modified click.
    pub(in crate::apps::browser) fn activate_android(&mut self, event: &Event) -> bool {
        let DefaultAction::Click(key) = event.action else {
            return false;
        };
        if event.kind != "click"
            || event.target != key
            || self.pending.is_some()
            || self.child.is_some()
            || self.outgoing.is_some()
            || !self.valid_visit(self.session.now as f64 / 1000.)
        {
            return false;
        }
        let tree = &self.document.tree;
        let Some(mut i) = tree.index(key) else {
            return false;
        };
        while i > 0 {
            let node = &tree.nodes[i];
            if node.scope != 0 || node.has("disabled") {
                return false;
            }
            if node.tag == "a" {
                if node.has("download") || node.has("target") {
                    return false;
                }
                let Some(visit) = self.visit.as_mut() else {
                    return false;
                };
                let raw = node.get("href");
                if visit.route.as_ref().is_some_and(|route| route.accepts(raw)) {
                    visit.reply = visit.route.take().and_then(|route| route.receive(raw));
                    return visit.reply.is_some();
                }
                return false;
            }
            i = node.parent;
        }
        false
    }
}

#[cfg(all(test, feature = "system"))]
mod tests;
