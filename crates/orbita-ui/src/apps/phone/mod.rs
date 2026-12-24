//! The number editor never dials on paste, session restore or a link. Call
//! state comes exclusively from the modem, not a local timer or a button.
use super::{AppCx, AppKind, Request, ShellDesign};
use crate::{
    anim::Ease,
    color::Color,
    geom::{Rect, Vec2},
    gfx::Paint,
    icons::Icon,
    input::Key,
    system::WallClock,
    tokens::{TextStyle, text},
    ui::{Ui, id2},
};
use alloc::{format, string::String};
use orbita_abi::appearance::Language;
use orbita_mobile::{Action, Call, End, Number, Phase, Radio, Tone};
mod contacts;
mod controls;
mod directory;
mod number;
pub(crate) use directory::blocked;
pub(crate) use number::display_number;
pub(crate) mod design;
mod history;
mod keypad;
mod line;
use controls::*;

#[derive(Clone, Copy, Debug)]
/// One finished call, retained only for the active desktop session.
pub struct Record {
    /// The direction, peer and confirmed connection time.
    pub call: Call,
    /// Unavailable on loss of the transport.
    pub end: Option<End>,
    /// Monotonic time in milliseconds.
    pub finished: u64,
    /// Local time at termination, if provided by the system.
    pub clock: Option<WallClock>,
}

impl Record {
    pub(crate) fn missed(&self) -> bool {
        self.call.incoming && self.call.connected.is_none() && self.end != Some(End::Local)
    }
    pub(crate) fn number(&self, l: Language) -> &str {
        self.call
            .number
            .as_ref()
            .map(Number::as_str)
            .unwrap_or_else(|| l.text("Скрытый номер", "Private number"))
    }
    pub(crate) fn duration(self) -> Option<u64> {
        self.call
            .connected
            .map(|start| self.finished.saturating_sub(start) / 1000)
    }
}

#[derive(Default)]
/// One call controller shared across launches of Phone in the current session.
pub struct PhoneApp {
    number: String,
    people: contacts::People,
    history: bool,
    scroll: f32,
    confirm: bool,
    tones: bool,
    line: Option<(u64, u64)>,
    erase: Option<(f64, bool)>,
    status: Option<(&'static str, f64)>,
    sent: usize,
}

impl PhoneApp {
    pub(super) fn new(arg: Option<&str>) -> Self {
        let mut app = Self::default();
        app.prepare(arg);
        app
    }

    pub(crate) fn contacts_input(&self) -> bool {
        self.line.is_none() && self.people.accepts_text()
    }

    pub(crate) fn prepare(&mut self, arg: Option<&str>) {
        if arg == Some("contacts") {
            self.people.open();
            self.history = false;
        } else if arg.is_some() {
            self.people.active = false;
        }
        if arg == Some("history") {
            self.history = true;
            self.scroll = 0.;
        } else if let Some(n) = arg.and_then(Number::parse) {
            self.number = n.as_str().into();
            self.history = false;
        }
        self.confirm = false;
    }

    fn style(cx: &mut AppCx) {
        cx.requests
            .push(Request::AppDesign(AppKind::Phone, ShellDesign::Edit));
    }

    fn message(&mut self, cx: &mut AppCx, s: &'static str) {
        self.status = Some((s, cx.ui.now + 2.8));
    }

    fn copy(&mut self, cx: &mut AppCx, number: Option<Number>) {
        if let Some(number) = number {
            let l = cx.settings.language;
            if cx.ui.clipboard.set_text(number.as_str()).is_ok() {
                self.message(cx, l.text("Номер скопирован", "Number copied"));
            }
        }
    }

    fn paste(&mut self, cx: &mut AppCx) {
        if let Some(n) = Number::parse(cx.ui.clipboard.text()) {
            self.number = n.as_str().into();
            self.history = false;
            self.status = None;
        } else {
            let l = cx.settings.language;
            self.message(
                cx,
                l.text("Скопируйте номер телефона", "Copy a phone number first"),
            );
        }
    }

    fn dial(&mut self, cx: &mut AppCx, radio: Option<Radio>) {
        if self.number.is_empty() {
            // First press restores the most recent outgoing number for review.
            if let Some(n) = cx
                .stats
                .recent_calls
                .iter()
                .find(|r| !r.call.incoming)
                .and_then(|r| r.call.number)
            {
                self.number = n.as_str().into();
                self.status = None;
            }
        } else if let Some(action) = Number::parse(&self.number).map(Action::Dial)
            && radio.is_some_and(|r| action.allowed(r))
        {
            cx.requests.push(Request::Mobile(action));
        }
    }

    fn input(&mut self, c: char) {
        if (c.is_ascii_digit() && self.number.trim_start_matches('+').len() < 20)
            || (c == '+' && self.number.is_empty())
        {
            self.status = None;
            self.number.push(c);
        }
    }

    fn keyboard(&mut self, cx: &mut AppCx, r: Option<Radio>) {
        if !cx.focused || cx.ui.popup.is_some() {
            return;
        }
        let i = &cx.ui.input;
        if i.ctrl('v') {
            self.paste(cx);
        } else if i.ctrl('c') && !self.history {
            self.copy(cx, Number::parse(&self.number));
        } else if i.pressed(Key::Tab) {
            self.history = !self.history;
            self.confirm = false;
        } else if !self.history {
            if i.pressed(Key::Backspace) {
                self.number.pop();
            }
            if i.pressed(Key::Delete) {
                self.number.clear();
            }
            for c in i.text.chars().take(21) {
                self.input(c);
            }
            if i.pressed(Key::Enter) && i.text.is_empty() {
                self.dial(cx, r);
            }
        } else if i.pressed(Key::Escape) {
            self.confirm = false;
        }
    }

    pub(super) fn ui(&mut self, cx: &mut AppCx, area: Rect) {
        let d = cx.ui.views.phone;
        if area.w < 100. || area.h < 100. {
            return;
        }
        cx.ui
            .p
            .rect(area, 0., Paint::Solid(d.surface.color(cx.ui.theme)));
        let r = cx.stats.devices.radio;
        let call = r.and_then(|r| r.call);
        let identity = call.map(|c| (c.began, c.sequence));
        if identity != self.line {
            self.people.invalidate_if_clean();
            if self.line.is_some() && call.is_none() {
                let l = cx.settings.language;
                let desc = match r.and_then(|r| r.ended) {
                    Some(End::Busy) => l.text("Занято", "Busy"),
                    Some(End::Unanswered) => l.text("Нет ответа", "No answer"),
                    Some(End::Timeout) => l.text("Связь потеряна", "Connection lost"),
                    Some(End::Failed) => l.text("Ошибка вызова", "Call failed"),
                    _ => l.text("Вызов завершён", "Call ended"),
                };
                self.message(cx, desc);
            } else {
                self.status = None;
                if call.is_some_and(|c| !c.incoming) {
                    self.number.clear();
                }
            }
            self.line = identity;
            self.tones = false;
            self.sent = 0;
            self.erase = None;
            self.confirm = false;
        }
        if self.status.is_some_and(|(_, until)| cx.ui.now >= until) {
            self.status = None;
        }
        self.people.load(cx.sys);
        let area = area.inset_xy(d.inset.min(area.w * 0.07), d.inset.min(area.h * 0.018));
        if let (Some(r), Some(call)) = (r, call) {
            self.call_view(cx, area, r, call);
        } else {
            if !self.people.active {
                self.keyboard(cx, r);
            }
            let h = d.bar.min(area.h * 0.146);
            let (main, bar) = if d.bottom {
                area.split_bottom(h)
            } else {
                let (a, b) = area.split_top(h);
                (b, a)
            };
            let previous = (self.history, self.people.active);
            self.tabs(cx, bar);
            if (self.history, self.people.active) != previous {
                self.confirm = false;
                self.erase = None;
            }
            if self.people.active {
                if let Some(number) = self.people.ui(cx, main) {
                    self.number = number.as_str().into();
                    self.history = false;
                    self.people.active = false;
                    self.status = None;
                }
            } else if self.history {
                self.recents(cx, main);
            } else {
                self.keypad(cx, main, r);
            }
        }
    }
}

fn duration(s: u64) -> String {
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

fn carrier(r: Option<Radio>, l: Language) -> String {
    match r {
        None => l.text("Модем не подключён", "No modem connected").into(),
        Some(r) if r.online() => {
            let name = r.operator.as_str();
            let label = if name.is_empty() {
                l.text("Сотовая сеть", "Cellular")
            } else {
                name
            };
            format!("{}  {}", label, r.access.label())
        }
        Some(r) => crate::shell::indicators::radio_text(r, l),
    }
}

#[cfg(test)]
mod tests;
