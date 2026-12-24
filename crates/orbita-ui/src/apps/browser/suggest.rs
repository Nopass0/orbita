//! Browser-owned local completions. A page cannot populate the panel with
//! labels, receive drafts or observe the user's selection in the address bar.
use super::{Tab, location, profile};
use crate::{
    anim::Ease,
    apps::AppCx,
    color::Color,
    geom::Rect,
    gfx::{Paint, Shadow},
    icons::Icon,
    input::Key,
    tokens::{motion, text},
    ui::{CursorKind, Id, Ui, id2},
};
use alloc::{string::String, vec::Vec};

struct Suggestion {
    url: String,
    favorite: bool,
}

fn matches(input: &str, saved: &[String], visits: &[String], limit: usize) -> Vec<Suggestion> {
    let key = input.trim().to_lowercase();
    if key.is_empty() || key.len() > location::LIMIT || limit == 0 {
        return Vec::new();
    }
    // Resolve ties in recency order. Do not retain a second copy of the
    // history: only the visible rows are owned by this short-lived panel.
    let mut best = Vec::<(u8, &str, bool)>::with_capacity(limit + 1);
    for (items, favorite) in [(saved, true), (visits, false)] {
        for url in items.iter().rev() {
            if url == input || url == location::HOME || best.iter().any(|(_, seen, _)| *seen == url)
            {
                continue;
            }
            let shown = profile::short_title(url);
            let rank = if shown.to_lowercase().starts_with(&key) {
                0
            } else {
                let full = url.to_lowercase();
                let rest = full.split_once("://").map_or(full.as_str(), |(_, s)| s);
                if rest.starts_with(&key) || full.starts_with(&key) {
                    1
                } else if rest.contains(&key) {
                    2
                } else {
                    continue;
                }
            };
            let at = best.partition_point(|&(n, _, _)| n <= rank);
            if at < limit {
                best.insert(at, (rank, url, favorite));
                best.truncate(limit);
            }
        }
    }
    best.into_iter()
        .map(|(_, url, favorite)| Suggestion {
            url: url.into(),
            favorite,
        })
        .collect()
}

#[derive(Default)]
pub(super) struct Suggestions {
    pub anchor: Rect,
    edit: Option<Id>,
    body: Rect,
    text: String,
    choices: Vec<Suggestion>,
    selection: Option<usize>,
    popup: Rect,
    step: f32,
    shown: usize,
    above: bool,
    recording: bool,
    limit: usize,
}

impl Suggestions {
    fn item(&self, index: usize) -> Rect {
        Rect::new(
            self.popup.x + 5.,
            self.popup.y + 5. + index as f32 * self.step,
            self.popup.w - 10.,
            self.step,
        )
    }

    fn mark(&mut self, next: bool) {
        self.selection = match (self.selection, next) {
            (None, true) => Some(0),
            (None, false) => Some(self.shown - 1),
            (Some(i), true) => (i + 1 < self.shown).then_some(i + 1),
            (Some(i), false) => i.checked_sub(1),
        };
    }

    fn place(&mut self, body: Rect, touch: bool) {
        let edge = body.inset(6.);
        let after = (edge.bottom() - self.anchor.bottom() - 5.).max(0.);
        let before = (self.anchor.y - 5. - edge.y).max(0.);
        self.step = if touch { 56. } else { 48. };
        self.above = before > after && after < 10. + self.step * self.choices.len() as f32;
        let room = if self.above { before } else { after };
        self.shown = self.choices.len().min(((room - 10.) / self.step) as usize);
        if self.selection.is_some_and(|i| i >= self.shown) {
            self.selection = None;
        }
        let w = self.anchor.w.max(310.).min(edge.w);
        let h = 10. + self.shown as f32 * self.step;
        let x = (self.anchor.center().x - w / 2.)
            .max(edge.x)
            .min(edge.right() - w);
        let y = if self.above {
            self.anchor.y - 5. - h
        } else {
            self.anchor.bottom() + 5.
        };
        self.popup = Rect::new(x, y, w, h);
    }

    // A pointer inside this card must never land on the page beneath it.
    // Interpret only rows that have actually been drawn for this field,
    // viewport and history preference.
    fn select(&mut self, ui: &mut Ui, scope: Id) -> (bool, Option<usize>) {
        if self.shown == 0 {
            return (false, None);
        }
        if !ui.keys_taken && !ui.input.mods.ctrl && !ui.input.mods.alt {
            if ui.input.pressed(Key::Down) || ui.input.pressed(Key::Up) {
                self.mark(ui.input.pressed(Key::Down));
                ui.keys_taken = true;
                ui.anims.mark_active();
            }
            if ui.input.pressed(Key::Enter) && self.selection.is_some() {
                ui.keys_taken = true;
                return (true, self.selection);
            }
        }
        let mut captured = ui.hovering(self.popup)
            && (ui.left_pressed()
                || ui.left_released()
                || ui.right_pressed()
                || ui.input.wheel.length() > 0.);
        for i in 0..self.shown {
            let id = id2(scope, i as u64);
            captured |= ui.active == Some(id);
            let hit = ui.interact(id, self.item(i));
            if hit.hovered {
                ui.cursor = CursorKind::Hand;
            }
            if hit.clicked {
                return (true, Some(i));
            }
        }
        (captured, None)
    }

    fn paint(&self, ui: &mut Ui, scope: Id) {
        if self.shown == 0 {
            return;
        }
        let d = ui.views.browser;
        let t = ui.theme;
        let shape = d.address_radius.min(22.);
        let open = ui.anim(id2(scope, 80), 1., d.motion.min(motion::FAST), Ease::Soft);
        ui.p.push_opacity(0.66 + 0.34 * open);
        let r = self.popup;
        ui.p.shadow(
            r,
            shape,
            Shadow::new(
                0.,
                if self.above { -3. } else { 5. },
                18.,
                -4.,
                Color::BLACK.fade(0.28),
            ),
        );
        let fill = d.bar.color(t);
        if d.toolbar_glass {
            ui.p.fresh_lenses();
            ui.lens(r, shape, fill.fade(0.95));
        } else {
            ui.p.rect(r, shape, Paint::Solid(fill));
        }
        ui.p.stroke_rect(r, shape, 1., t.stroke_subtle);
        for (i, row) in self.choices.iter().take(self.shown).enumerate() {
            let id = id2(scope, i as u64);
            let cell = self.item(i);
            let current = self.selection == Some(i);
            let hover = ui.hover_t(id, current || ui.hovering(cell));
            let down = ui.anim(
                id2(id, 38),
                if ui.active == Some(id) { 1. } else { 0. },
                motion::FAST,
                Ease::Soft,
            );
            let inner = cell.inset(down * 1.5);
            ui.p.rect(
                inner,
                (shape - 5.).max(0.),
                Paint::Solid(t.accent_soft.fade(0.84 * hover + 0.16 * down)),
            );
            let (symbol, line) = inner.split_left(43.);
            let (line, access) = line.split_right(30.);
            let glyph = if row.favorite {
                Icon::IStarSolid
            } else {
                Icon::IHistory
            };
            ui.icon(
                glyph,
                symbol.center_box(18., 18.),
                if row.favorite {
                    t.accent_text
                } else {
                    t.ink_muted
                },
            );
            let (title, detail) = line.center_box(line.w, 37.).split_top(20.);
            ui.p.text_in(
                title,
                &text::LABEL_MD,
                profile::short_title(&row.url),
                t.ink,
                0.,
            );
            ui.p.text_in(detail, &text::LABEL_SM, &row.url, t.ink_muted, 0.);
            ui.icon(
                Icon::IForward,
                access.center_box(15., 15.),
                t.ink_muted.mix(t.accent_text, hover),
            );
        }
        ui.p.pop_opacity();
    }
}

impl Tab {
    pub fn ui(&mut self, cx: &mut AppCx, body: Rect) {
        let scope = id2(cx.id("omnibox"), self.slot);
        let id = cx.id("browser");
        let address = id2(id, 1);
        let home = id2(id, 3);
        let limit = cx.ui.views.browser.suggestions;
        let enabled =
            limit > 0 && cx.focused && cx.ui.popup.is_none() && body.w >= 164. && body.h >= 110.;
        let visible = enabled
            && self.suggestions.edit.is_some()
            && self.suggestions.edit == cx.ui.focus
            && self.suggestions.limit == limit
            && self.suggestions.text
                == if self.suggestions.edit == Some(home) {
                    self.query.text.as_str()
                } else {
                    self.address.text.as_str()
                }
            && self.suggestions.body == body
            && self.suggestions.recording == self.prefs.record
            && self.suggestions.choices.iter().all(|row| {
                if row.favorite {
                    self.bookmarks.contains(&row.url)
                } else {
                    self.prefs.record && self.visited.contains(&row.url)
                }
            });
        let (capture, action) = if visible {
            self.suggestions.select(cx.ui, scope)
        } else {
            (false, None)
        };
        let destination = action
            .and_then(|i| self.suggestions.choices.get(i))
            .map(|row| row.url.clone());
        let hold = capture.then(|| cx.ui.hold_input());
        self.suggestions.anchor = Rect::ZERO;
        self.content(cx, body);
        if let Some(saved) = hold {
            cx.ui.resume_input(saved);
        }
        if let Some(url) = destination {
            self.suggestions = Suggestions::default();
            cx.ui.focus = None;
            cx.ui.hide_keyboard = true;
            cx.ui.keys_taken = true;
            self.navigate(&url, cx.sys);
            cx.ui.anims.mark_active();
            return;
        }
        if !enabled || cx.ui.popup.is_some() || self.suggestions.anchor == Rect::ZERO {
            self.suggestions = Suggestions::default();
            return;
        }
        let input = if cx.ui.focus == Some(home) {
            self.query.text.as_str()
        } else if cx.ui.focus == Some(address) && self.address.text != self.url() {
            self.address.text.as_str()
        } else {
            ""
        };
        if input.trim().is_empty() || input.len() > location::LIMIT {
            self.suggestions = Suggestions::default();
            return;
        }
        let panel = &mut self.suggestions;
        if !visible || panel.text != input || panel.limit != limit {
            let opening = panel.shown == 0;
            panel.choices = matches(
                input,
                &self.bookmarks,
                if self.prefs.record {
                    &self.visited
                } else {
                    &[]
                },
                limit,
            );
            panel.text = String::from(input);
            panel.edit = cx.ui.focus;
            panel.selection = None;
            panel.body = body;
            panel.recording = self.prefs.record;
            panel.limit = limit;
            let duration = cx.ui.views.browser.motion.min(motion::FAST);
            if opening && !panel.choices.is_empty() && duration > 0. && cx.ui.look.animations {
                cx.ui
                    .anims
                    .start(id2(scope, 80), 0., 1., duration, Ease::Soft, cx.ui.now);
            }
        }
        panel.place(body, cx.ui.touch);
        panel.paint(cx.ui, scope);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        apps::browser::tests::Transport,
        geom::Vec2,
        input::{FrameInput, KeyEvent, MouseButtons},
        shell::{Settings, Stats},
        system::DemoSystem,
    };
    use alloc::vec;
    #[test]
    fn local_predictions_are_ranked_unique_and_bounded() {
        let saved = [
            "https://docs.test/bay".into(),
            "https://www.bay.test/a".into(),
        ];
        let history = [
            "https://www.bay.test/a".into(),
            "https://bayarea.test/".into(),
            "/home/user/Билет.txt".into(),
        ];
        let hits = matches("  BAY  ", &saved, &history, 3);
        assert_eq!(hits.len(), 3);
        assert_eq!(hits[0].url, saved[1]);
        assert!(hits[0].favorite);
        assert_eq!(hits[1].url, history[1]);
        assert_eq!(hits[2].url, saved[0]);
        assert_eq!(matches("би", &saved, &history, 1)[0].url, history[2]);
        assert!(matches("  ", &saved, &history, 3).is_empty());
        assert!(matches("bay", &saved, &history, 0).is_empty());
        assert_eq!(matches("bay", &saved, &[], 7).len(), 2);
    }

    fn draw(t: &mut Tab, sys: &mut Transport, ui: &mut Ui, input: FrameInput) {
        let (width, height) = if ui.touch { (390, 520) } else { (920, 720) };
        ui.begin(&FrameInput {
            time: ui.now + 0.12,
            width,
            height,
            scale: 1.,
            ..input
        });
        t.ui(
            &mut AppCx {
                ui,
                sys,
                settings: &mut Settings::default(),
                stats: &Stats::default(),
                requests: &mut Vec::new(),
                focused: true,
                wid: 301,
            },
            Rect::new(0., 0., width as f32, height as f32),
        );
        ui.end();
    }

    fn frame(key: Key) -> FrameInput {
        FrameInput {
            keys: vec![KeyEvent {
                key,
                down: true,
                mods: Default::default(),
            }],
            ..Default::default()
        }
    }
    fn pointer(at: Vec2, pressed: bool) -> FrameInput {
        FrameInput {
            mouse: Some(at),
            buttons: MouseButtons(if pressed { MouseButtons::LEFT } else { 0 }),
            ..Default::default()
        }
    }
    #[test]
    fn only_committed_keyboard_or_touch_results_start_requests() {
        for (touch, field) in [(false, 3), (false, 1), (true, 1), (true, 3)] {
            let mut t = Tab::blank(49);
            let mut sys = Transport {
                inner: DemoSystem::boxed(),
                ticket: 0,
                polls: 0,
                cancelled: Vec::new(),
            };
            let mut ui = Ui::new();
            ui.touch = touch;
            t.visited.push("https://archipelago.test/guides".into());
            t.bookmarks.push("https://archive.test/guides".into());
            ui.focus = Some(id2(id2(301, crate::ui::id("browser")), field));
            draw(
                &mut t,
                &mut sys,
                &mut ui,
                FrameInput {
                    text: "arch".into(),
                    ..Default::default()
                },
            );
            assert_eq!(t.suggestions.shown, 2, "{field} {touch}");
            assert_eq!(t.suggestions.above, touch && field == 1);
            let pt = t.suggestions.item(1).center();
            if touch {
                draw(&mut t, &mut sys, &mut ui, pointer(pt, true));
            } else {
                draw(&mut t, &mut sys, &mut ui, frame(Key::Down));
                draw(&mut t, &mut sys, &mut ui, frame(Key::Down));
            }
            assert_eq!(sys.ticket, 0);
            draw(
                &mut t,
                &mut sys,
                &mut ui,
                if touch {
                    pointer(pt, false)
                } else {
                    frame(Key::Enter)
                },
            );
            assert_eq!(sys.ticket, 1);
            assert_eq!(t.url(), "https://archipelago.test/guides");
            assert!(ui.focus.is_none() && ui.hide_keyboard && t.suggestions.shown == 0);
        }
    }
    #[test]
    fn disappearing_choices_cancel_the_press_and_escape_stays_local() {
        let mut sys = Transport {
            inner: DemoSystem::boxed(),
            ticket: 0,
            polls: 0,
            cancelled: Vec::new(),
        };
        let mut t = Tab::blank(2);
        let mut ui = Ui::new();
        ui.touch = true;
        let address = id2(id2(301, crate::ui::id("browser")), 1);
        ui.focus = Some(address);
        t.visited.push("https://example.org/harbor".into());
        draw(
            &mut t,
            &mut sys,
            &mut ui,
            FrameInput {
                text: "/har".into(),
                ..Default::default()
            },
        );
        assert_eq!(t.suggestions.shown, 1);
        let pt = t.suggestions.item(0).center();
        draw(&mut t, &mut sys, &mut ui, pointer(pt, true));
        t.prefs.record = false;
        draw(&mut t, &mut sys, &mut ui, pointer(pt, false));
        assert_eq!(t.suggestions.shown, 0);
        assert_eq!(t.url(), location::HOME);
        t.bookmarks.push("https://example.org/harbor".into());
        t.suggestions = Default::default();
        ui.focus = Some(address);
        draw(&mut t, &mut sys, &mut ui, FrameInput::default());
        assert_eq!(t.suggestions.shown, 1);
        draw(&mut t, &mut sys, &mut ui, frame(Key::Up));
        assert_eq!(t.suggestions.selection, Some(0));
        draw(&mut t, &mut sys, &mut ui, frame(Key::Escape));
        assert_eq!(t.suggestions.shown, 0);
        assert_eq!(sys.ticket, 0);
        assert!(ui.focus.is_none() && t.address.text.is_empty());
    }
}
