//! Rolling unencrypted HLS after an explicit Play on a visible video.
//! A document owns one rolling source, one cancellable transfer or index
//! job, and a sliding request/byte budget that survives source changes.
mod quota;
mod window;
use super::{
    Document, Embedded, HttpProgress, Request, Resources, Role, Surface, SystemPort, Work,
    same_origin,
};
use crate::apps::video::hls::{Manifest, Prefix};
use alloc::{boxed::Box, string::String, sync::Arc, vec::Vec};
use core::task::Poll;
use quota::Quota;
use window::Window;

#[derive(Default)]
pub(super) struct Dispatcher {
    active: Option<Live>,
    quota: Quota,
}

struct Live {
    key: u32,
    source: String,
    playlist: String,
    inherited: bool,
    window: Window,
    init: Option<Arc<Vec<u8>>>,
    ticket: Option<Transfer>,
    work: Option<Work<Option<Prefix>>>,
    updated: u64,
    next: u64,
    idle_polls: u8,
    requested: bool,
    unmute_on_start: bool,
    visible: bool,
    running: bool,
    refresh_on_resume: bool,
    reset: bool,
}

#[derive(Clone, Copy)]
enum Kind {
    List,
    Map,
    Group,
}
impl Kind {
    fn cap(self) -> usize {
        match self {
            Self::List => 32 * 1024,
            Self::Map => 64 * 1024,
            Self::Group => 960 * 1024,
        }
    }
}
struct Transfer {
    id: u64,
    url: String,
    kind: Kind,
}
enum Step {
    Idle,
    Active,
    Deliver(Prefix, f64, bool),
    End,
}

impl Live {
    fn stop(&mut self, sys: &mut dyn SystemPort) {
        if let Some(t) = self.ticket.take() {
            sys.http_cancel(t.id);
        }
        self.work = None;
        self.running = false;
    }

    fn receive(&mut self, kind: Kind, url: &str, body: Vec<u8>, now: u64) -> Option<()> {
        match kind {
            Kind::Map => self.init = Some(Arc::new(body)),
            Kind::Group => {
                let mut parts = Vec::new();
                let mapped = self.window.map.is_some();
                if mapped {
                    parts.push(self.init.clone()?);
                }
                parts.push(Arc::new(body));
                self.work = Some(Work::new(move |_| Prefix::read(&parts, mapped)));
            }
            Kind::List => {
                let manifest = Manifest::rolling(&body, self.inherited)?;
                let mut next = Window::new(url, manifest)?;
                self.reset |= self.window.advance(&mut next, self.refresh_on_resume)?;
                self.refresh_on_resume = false;
                self.idle_polls = if next.current().is_none() && !next.complete() {
                    self.idle_polls.saturating_add(1)
                } else {
                    0
                };
                if self.idle_polls > 8 {
                    return None;
                }
                self.updated = now;
                self.next = now.saturating_add(next.delay());
                self.window = next;
            }
        }
        Some(())
    }

    fn tick(
        &mut self,
        sys: &mut dyn SystemPort,
        page: &str,
        client: orbita_web::BrowserClient,
        now: u64,
        budget: &mut Quota,
        room: bool,
    ) -> Option<Step> {
        if !self.running {
            self.running = true;
            self.refresh_on_resume = !self.window.list.ended
                && now.saturating_sub(self.updated) > self.window.delay() * 2;
        }
        if let Some(work) = &mut self.work {
            let Poll::Ready(result) = work.poll(sys) else {
                return Some(Step::Active);
            };
            self.work = None;
            let duration = self.window.take()?;
            return Some(Step::Deliver(
                result.ok()??,
                duration,
                core::mem::take(&mut self.reset),
            ));
        }
        if let Some(t) = self.ticket.take() {
            let cap = t.kind.cap();
            match sys.http_poll(t.id).ok()? {
                HttpProgress::Receiving { received, total } => {
                    if received > cap || total.is_some_and(|n| n > cap) {
                        sys.http_cancel(t.id);
                        return None;
                    }
                    self.ticket = Some(t);
                }
                HttpProgress::Complete {
                    url, body, status, ..
                } => {
                    if status != 200
                        || body.is_empty()
                        || body.len() > cap
                        || !Request::local(self.key, Role::Part, t.url)
                            .valid_reply(page, &url, false)
                    {
                        return None;
                    }
                    budget.received(body.len());
                    self.receive(t.kind, &url, body, now)?;
                }
            }
            return Some(Step::Active);
        }
        if self.window.complete() {
            return Some(Step::End);
        }
        if !room {
            return Some(Step::Idle);
        }
        let (kind, url) = if self.refresh_on_resume || self.window.current().is_none() {
            if !self.refresh_on_resume && now < self.next {
                return Some(Step::Idle);
            }
            (Kind::List, self.playlist.as_str())
        } else if let Some(init) = self.window.map.as_deref().filter(|_| self.init.is_none()) {
            (Kind::Map, init)
        } else {
            (Kind::Group, self.window.current()?)
        };
        if !budget.reserve(now, kind.cap()) {
            return Some(Step::Idle);
        }
        let url = same_origin(page, url)?;
        let id = sys
            .http_browser(
                &url,
                client,
                orbita_web::BrowserRequest::Asset(page, client.document),
            )
            .ok()?;
        self.ticket = Some(Transfer { id, url, kind });
        Some(Step::Active)
    }
}

impl Resources {
    pub(super) fn register_live(
        &mut self,
        key: u32,
        url: &str,
        raw: &[u8],
        inherited: bool,
    ) -> bool {
        if self.live.active.is_some() {
            return false;
        }
        let Some(manifest) = Manifest::rolling(raw, inherited).filter(|m| !m.ended) else {
            return false;
        };
        let Some(window) = Window::new(url, manifest) else {
            return false;
        };
        let Some(source) = self.seen.get(&(Role::Movie, key)).cloned() else {
            return false;
        };
        self.seen.remove(&(Role::Part, key));
        self.playlist = None;
        self.live.active = Some(Live {
            key,
            source,
            playlist: String::from(url),
            inherited,
            init: None,
            ticket: None,
            work: None,
            updated: self.now,
            next: self.now.saturating_add(window.delay()),
            window,
            idle_polls: 0,
            requested: false,
            unmute_on_start: false,
            visible: false,
            running: false,
            refresh_on_resume: false,
            reset: false,
        });
        true
    }

    pub(in crate::apps::browser) fn live_key(&self) -> Option<u32> {
        self.live.active.as_ref().map(|l| l.key)
    }

    pub(in crate::apps::browser) fn live_poster(&self, key: u32) -> Option<bool> {
        let l = self.live.active.as_ref().filter(|l| l.key == key)?;
        (!self.surfaces.contains_key(&key)).then_some(l.requested)
    }

    /// Called from native hit testing or a Play authorized by a native click.
    pub(in crate::apps::browser) fn start_live(&mut self, key: u32, yes: bool) {
        if let Some(l) = self.live.active.as_mut().filter(|l| l.key == key) {
            l.requested = yes;
            l.unmute_on_start = false;
        }
    }

    pub(in crate::apps::browser) fn live_notice(&self) -> Option<(u32, &str, bool)> {
        let l = self.live.active.as_ref()?;
        let requested = self.live_poster(l.key)?;
        Some((l.key, l.source.as_str(), requested))
    }

    /// Only an actual gesture delivered to the current document may
    /// start the visible stream and opt in to an audible first group.
    pub(in crate::apps::browser) fn play_live_script(&mut self, key: u32, audible: bool) {
        if let Some(l) = self
            .live
            .active
            .as_mut()
            .filter(|l| l.key == key && l.visible)
        {
            l.requested = true;
            l.unmute_on_start = audible;
        }
    }

    pub(in crate::apps::browser) fn show_live(&mut self, key: u32, visible: bool) {
        if let Some(l) = self.live.active.as_mut().filter(|l| l.key == key) {
            l.visible = visible;
        }
    }

    pub(in crate::apps::browser) fn hide_live(&mut self) {
        if let Some(l) = &mut self.live.active {
            l.visible = false;
            l.unmute_on_start = false;
        }
    }

    pub(super) fn close_live(&mut self, sys: &mut dyn SystemPort) {
        if let Some(mut l) = self.live.active.take() {
            l.stop(sys);
            self.surfaces.remove(&l.key);
        }
    }

    pub(super) fn poll_live(
        &mut self,
        sys: &mut dyn SystemPort,
        doc: &mut Document,
        page: &str,
    ) -> bool {
        let Some(mut live) = self.live.active.take() else {
            return false;
        };
        let key = live.key;
        if self.seen.get(&(Role::Movie, key)) != Some(&live.source) || doc.tree.index(key).is_none()
        {
            live.stop(sys);
            return false;
        }
        let client = self.identity();
        let current = match self.surfaces.get_mut(&key) {
            Some(Surface::Movie(m)) => Some(m),
            _ => None,
        };
        let active = live.visible && current.as_ref().map_or(live.requested, |m| m.playing());
        if !active {
            live.stop(sys);
            self.live.active = Some(live);
            return false;
        }
        let room = current.is_none_or(|m| m.live_room());
        let result = live.tick(sys, page, client, self.now, &mut self.live.quota, room);
        let mut closed = false;
        let mut failed = false;
        match result {
            Some(Step::Idle) => {
                self.live.active = Some(live);
                return false;
            }
            Some(Step::Active) => {}
            Some(Step::Deliver(index, duration, resync)) => {
                if let Some(Surface::Movie(clip)) = self.surfaces.get_mut(&key) {
                    failed = !clip.continue_live(index, duration, resync);
                } else if let Some(mut clip) = Embedded::begin_live(index, duration) {
                    if core::mem::take(&mut live.unmute_on_start) {
                        clip.set_muted(false);
                    }
                    doc.resize_media(key, clip.size());
                    self.surfaces.insert(key, Surface::Movie(Box::new(clip)));
                } else {
                    failed = true;
                }
                closed = live.window.complete();
            }
            Some(Step::End) => closed = true,
            None => failed = true,
        }
        if failed || closed {
            live.stop(sys);
            if let Some(Surface::Movie(clip)) = self.surfaces.get_mut(&key) {
                clip.finish_live();
            }
            if failed {
                self.failed(Request::local(key, Role::Movie, live.source));
            }
        } else {
            self.live.active = Some(live);
        }
        true
    }
}
