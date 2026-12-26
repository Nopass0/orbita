//! The job has the only sending endpoint. A notification can return focus
//! to that window but cannot relaunch a package, open URLs or issue commands.
use super::{AppKind, Desktop, Notice, Status};
use crate::{
    color::Color,
    geom::{Rect, Vec2},
    gfx::Paint,
    icons::Icon,
    ui::Ui,
};
use alloc::{collections::VecDeque, format, string::String};
use orbita_abi::notification::valid;

/// The launcher's classification. App-controlled text cannot change this.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Channel {
    /// Installed packages, including user-provided ones.
    #[default]
    Orbita,
    /// Stock Linux compatibility host.
    Linux,
    /// The registered Telegram port selected at launch.
    Telegram,
}

impl Channel {
    /// Only the bundled loader and an exact fixed invocation may supply
    /// the Telegram badge. A downloaded package called 'elf' is still Orbita.
    pub fn launch(bundled: bool, package: &str, argv: &[u8]) -> Self {
        if !bundled || package != "elf" {
            return Self::Orbita;
        }
        match argv {
            b"elf\0--bundle\0telegram\0" | b"elf\0--offline\0telegram\0" | b"elf\0telegram\0" => {
                Self::Telegram
            }
            _ => Self::Linux,
        }
    }
    fn title(self, name: &str, summary: &str) -> String {
        match self {
            Self::Telegram => format!("Telegram · {summary}"),
            Self::Linux => format!("Linux · {summary}"),
            Self::Orbita => format!("{name} · {summary}"),
        }
    }
    pub(crate) fn bit(self) -> u8 {
        1 << self as u8
    }

    pub(crate) fn draw(self, ui: &mut Ui, r: Rect) {
        if self == Self::Orbita {
            crate::apps::draw_app_icon(ui, AppKind::Native, r, false);
        } else if self == Self::Linux {
            ui.p.rect(r, r.w * 0.28, Paint::Solid(ui.theme.ink));
            ui.icon(Icon::ITerminal, r.inset(r.w * 0.19), ui.theme.surface_base);
        } else {
            // A single paper fold, drawn at the actual display scale.
            ui.p.rect(
                r,
                r.w * 0.5,
                Paint::linear(165., Color::hex(0x4aafeaff), Color::hex(0x1684cfff)),
            );
            let point = |x: f32, y: f32| Vec2::new(r.x + r.w * x, r.y + r.h * y);
            ui.p.polyline(
                &[
                    point(0.16, 0.49),
                    point(0.80, 0.225),
                    point(0.68, 0.77),
                    point(0.46, 0.60),
                    point(0.67, 0.38),
                    point(0.365, 0.555),
                    point(0.16, 0.49),
                ],
                true,
                1.,
                0.5,
                Paint::Solid(Color::WHITE),
                r,
            );
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Ticket {
    window: u64,
    owner: u32,
    id: u32,
    pub(super) channel: Channel,
}

enum Change {
    Post(u32, bool, String, String),
    Close(u32),
}
impl Change {
    fn id(&self) -> u32 {
        match self {
            Self::Post(id, ..) | Self::Close(id) => *id,
        }
    }
}

/// Per-job queue. No global notice identifiers are exposed to applications.
/// Work is bounded independently of how often the caller yields.
#[derive(Default)]
pub struct Outbox {
    channel: Channel,
    allowed: bool,
    next: u32,
    pending: VecDeque<Change>,
    active: VecDeque<u32>,
    last_ms: Option<u64>,
    credit: u8,
}

impl Outbox {
    /// Initialize the queue. The shell refreshes permissions at synchronization.
    pub fn new(channel: Channel) -> Self {
        Self {
            channel,
            credit: 8,
            ..Self::default()
        }
    }
    /// Send text. Positive identifiers are process-local. No events or
    /// direct replies disclose whether a user has read a notification.
    pub fn post(&mut self, now_ms: u64, replace: u32, title: &str, body: &str) -> Result<u32, i64> {
        if !self.allowed {
            return Err(-12);
        }
        if !valid(title, body) || (replace != 0 && !self.active.contains(&replace)) {
            return Err(-5);
        }
        let last = self.last_ms.get_or_insert(now_ms);
        let steps = now_ms.saturating_sub(*last) / 250;
        self.credit = self.credit.saturating_add(steps.min(8) as u8).min(8);
        *last += steps * 250;
        if self.credit == 0 {
            return Err(-11);
        }
        // One redraw suffices for successive edits of a pending notice.
        if replace != 0
            && let Some(Change::Post(_, _, t, b)) =
                self.pending.iter_mut().find(|p| p.id() == replace)
        {
            self.credit -= 1;
            t.clear();
            t.push_str(title);
            b.clear();
            b.push_str(body);
            return Ok(replace);
        }
        if self.pending.len() >= 16 {
            return Err(-11);
        }
        let id = if replace == 0 {
            self.next = self.next.checked_add(1).ok_or(-11i64)?;
            if self.active.len() >= 64 {
                self.active.pop_front();
            }
            self.active.push_back(self.next);
            self.next
        } else {
            replace
        };
        self.credit -= 1;
        self.pending
            .push_back(Change::Post(id, replace == 0, title.into(), body.into()));
        Ok(id)
    }
    /// Close only an ID previously issued to this job.
    pub fn close(&mut self, id: u32) -> Result<(), i64> {
        let i = self.active.iter().position(|n| *n == id).ok_or(-5i64)?;
        if let Some(p) = self.pending.iter().position(|p| p.id() == id) {
            if let Some(Change::Post(_, true, ..)) = self.pending.remove(p) {
                self.active.remove(i);
                return Ok(());
            }
        }
        if self.pending.len() >= 16 {
            return Err(-11);
        }
        self.active.remove(i);
        self.pending.push_back(Change::Close(id));
        Ok(())
    }

    /// Called from the UI thread between quanta, never in a process address
    /// space. A missing, closing or reassigned window disarms its sender.
    pub fn sync(&mut self, d: &mut Desktop, owner: u32, window: u64, package: &str) -> bool {
        let channel = self.channel;
        self.allowed = d.settings.blocked_notices & channel.bit() == 0
            && d.windows
                .iter()
                .any(|w| w.id == window && w.owner == Some(owner) && !w.closing);
        if !self.allowed {
            self.pending.clear();
            self.active.clear();
            return false;
        }
        let mut dirty = false;
        for item in self.pending.drain(..) {
            let key = Ticket {
                owner,
                window,
                channel,
                id: item.id(),
            };
            let old = d.notices.iter().position(|n| n.origin == Some(key));
            match item {
                Change::Post(_, true, title, body) => {
                    let mut n = Notice::new(&channel.title(package, &title), &body, Status::Info)
                        .from_app(AppKind::Native);
                    n.origin = Some(key);
                    d.notify(n);
                    dirty = true;
                }
                Change::Post(_, false, title, body) => {
                    if let Some(i) = old {
                        d.notices[i].title = channel.title(package, &title);
                        d.notices[i].text = body;
                        dirty = true;
                    }
                }
                Change::Close(_) => {
                    if let Some(i) = old {
                        let n = d.notices.remove(i);
                        d.dismiss_toast(n.id);
                        dirty = true;
                    }
                }
            }
        }
        dirty
    }
}

pub(super) fn focus(d: &mut Desktop, ticket: Ticket) {
    if d.windows
        .iter()
        .any(|w| w.id == ticket.window && w.owner == Some(ticket.owner) && !w.closing)
    {
        d.set_minimized(ticket.window, false);
    }
    d.center_open = false;
}

#[cfg(all(test, feature = "system"))]
mod tests;
