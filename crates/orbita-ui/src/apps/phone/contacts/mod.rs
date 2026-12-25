//! Contact browsing is local to the active profile. Only a dedicated tap
//! on the existing dialer's Call control can initiate an outgoing call.
use super::directory::{Book, NAME_BYTES, Person, Problem, acceptable};
use super::*;
use crate::{system::SystemPort, ui::TextEdit};
use alloc::vec::Vec;
mod card;
mod form;
mod list;
mod widgets;
pub(super) use widgets::initials;
use widgets::*;

#[derive(Default, PartialEq, Eq, Copy, Clone)]
enum Screen {
    #[default]
    List,
    Card,
    Form,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Scope {
    #[default]
    Names,
    Stars,
    Blocked,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Confirm {
    Block,
    Unblock,
    Remove,
}

#[derive(Default)]
pub(super) struct People {
    pub active: bool,
    view: Screen,
    shown: f64,
    book: Option<Book>,
    error: Option<Problem>,
    scope: Scope,
    query: TextEdit,
    applied: String,
    rows: Vec<usize>,
    offset: f32,
    selected: Option<Number>,
    pending: Option<Confirm>,
    name: TextEdit,
    number: TextEdit,
    message: Option<(&'static str, f64)>,
}

impl People {
    /// Explicit launcher entry. Return to the directory unless an unsaved
    /// edit must be preserved. Never resume a stale confirmation dialog.
    pub fn open(&mut self) {
        self.active = true;
        self.pending = None;
        if self.view != Screen::Form {
            self.view = Screen::List;
            self.selected = None;
            self.invalidate_if_clean();
        }
    }

    pub fn accepts_text(&self) -> bool {
        self.active && self.book.is_some() && self.view != Screen::Card
    }

    pub fn name(&self, number: Number) -> Option<&str> {
        self.book
            .as_ref()?
            .find(number)
            .filter(|p| p.named())
            .map(|p| p.name.as_str())
    }

    fn selected_person(&self) -> Option<&Person> {
        self.book.as_ref()?.find(self.selected?)
    }

    fn rows(&mut self) {
        self.rows.clear();
        self.applied.clone_from(&self.query.text);
        self.offset = 0.;
        let Some(book) = self.book.as_ref() else {
            return;
        };
        let query = self.query.text.trim().to_lowercase();
        for (i, p) in book.list().iter().enumerate() {
            let include = match self.scope {
                Scope::Names => p.named(),
                Scope::Stars => p.favorite,
                Scope::Blocked => p.blocked,
            };
            if include && p.matches(&query) {
                self.rows.push(i);
            }
        }
    }

    pub fn invalidate_if_clean(&mut self) {
        self.pending = None;
        if self.view == Screen::List {
            self.book = None;
            self.error = None;
        }
    }

    pub fn load(&mut self, sys: &mut dyn SystemPort) {
        if self.book.is_some() || self.error.is_some() {
            return;
        }
        match Book::read(sys) {
            Ok(book) => {
                self.book = Some(book);
                self.rows();
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn note(&mut self, cx: &AppCx, label: &'static str) {
        self.message = Some((label, cx.ui.now + 2.4));
    }

    fn navigate(&mut self, cx: &mut AppCx, view: Screen) {
        self.view = view;
        self.pending = None;
        self.shown = cx.ui.now;
        self.message = None;
        if cx.focused {
            cx.ui.focus = None;
            cx.ui.hide_keyboard = true;
        }
        cx.ui.anims.mark_active();
    }

    pub fn show(&mut self, cx: &mut AppCx, number: Option<Number>) {
        self.active = true;
        // Reload on a fresh visit. The form retains its original snapshot
        // across interruptions, so a stale edit cannot overwrite newer data.
        if number.is_none() && self.view == Screen::Form {
            return;
        }
        self.book = None;
        self.error = None;
        self.load(cx.sys);
        self.selected = number;
        self.navigate(
            cx,
            if number.is_some() {
                Screen::Card
            } else {
                Screen::List
            },
        );
    }

    pub fn leave(&mut self, cx: &mut AppCx) {
        if !self.active {
            return;
        }
        self.active = false;
        self.pending = None;
        cx.ui.focus = None;
        cx.ui.hide_keyboard = true;
    }

    fn back(&mut self, cx: &mut AppCx) {
        if self.pending.take().is_some() {
            return;
        }
        if self.view == Screen::Form && self.selected.is_some() {
            self.navigate(cx, Screen::Card);
        } else if self.view == Screen::List && !self.query.text.is_empty() {
            self.query = TextEdit::default();
            self.rows();
        } else {
            self.navigate(cx, Screen::List);
            self.show(cx, None);
        }
    }

    fn commit(&mut self, cx: &mut AppCx, person: Option<Person>) -> bool {
        let original = self.selected_person().map(|p| p.number);
        let Some(book) = &mut self.book else {
            return false;
        };
        let number = person.as_ref().map(|p| p.number);
        match book.change(cx.sys, original, person) {
            Ok(()) => {
                self.selected = number;
                self.pending = None;
                self.rows();
                self.error = None;
                true
            }
            Err(e) => {
                self.note(cx, e.message(cx.settings.language));
                self.pending = None;
                false
            }
        }
    }

    pub fn ui(&mut self, cx: &mut AppCx, mut area: Rect) -> Option<Number> {
        let t = cx.ui.theme;
        let l = cx.settings.language;
        if let Some(e) = self.error {
            let bar = area.center_box(area.w, 118f32.min(area.h));
            let (text, retry) = bar.split_top(bar.h * 0.5);
            fit(cx.ui, text, text::TITLE_MD, e.message(l), t.ink, 0.5);
            if button(
                cx,
                "contact-retry",
                retry,
                l.text("Повторить", "Retry"),
                t.accent_text,
                true,
            ) {
                self.error = None;
                self.load(cx.sys);
            }
            return None;
        }
        if cx.focused && cx.ui.input.pressed(Key::Escape) && cx.ui.popup.is_none() {
            self.back(cx);
            return None;
        }
        let k = if cx.ui.look.animations {
            let u = ((cx.ui.now - self.shown) as f32 / 0.21).clamp(0., 1.);
            1. - (1. - u) * (1. - u) * (1. - u)
        } else {
            1.
        };
        cx.ui.push_clip(area, 0.);
        if k < 1. {
            cx.ui.anims.mark_active();
            area = area.translate(Vec2::new(0., 9. * (1. - k)));
        }
        cx.ui.p.push_opacity(0.55 + k * 0.45);
        let result = match self.view {
            Screen::List => {
                self.list(cx, area);
                None
            }
            Screen::Card => self.card(cx, area),
            Screen::Form => {
                self.form(cx, area);
                None
            }
        };
        cx.ui.p.pop_opacity();
        cx.ui.pop_clip();
        result
    }
}
