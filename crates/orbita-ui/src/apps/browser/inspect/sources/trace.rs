//! Display the read-only snapshot belonging to this suspended call.
//! Closing, resuming and navigating never evaluate a page expression.
use super::*;
use orbita_js::Trace;

#[derive(Default)]
pub(super) struct TraceView {
    pub open: bool,
    row: usize,
    offset: f32,
}

impl TraceView {
    pub fn reset(&mut self) {
        self.row = 0;
        self.offset = 0.;
    }

    pub fn toggle(&mut self, ui: &mut Ui, scope: u64) {
        self.open = !self.open;
        self.reset();
        ui.focus = Some(journal::table(scope, SOURCES));
        ui.hide_keyboard = true;
        ui.keys_taken = true;
        ui.anims.mark_active();
    }

    pub fn label(state: &str, l: Language) -> String {
        format!("{} · {}", state, l.text("Стек", "Stack"))
    }

    pub fn control(&mut self, ui: &mut Ui, scope: u64, l: Language, r: Rect, state: &str) {
        let id = id2(scope, 0x5430);
        let t = ui.theme;
        let hit = ui.interact(id, r);
        let hover = ui.hover_t(id, hit.hovered || self.open);
        ui.p.rect(
            r.inset_xy(0., 2.),
            8.,
            Paint::Solid(t.accent.fade(0.09 + hover * 0.09)),
        );
        let (caption, arrow) = r.inset_xy(7., 0.).split_right(20.);
        let full = Self::label(state, l);
        let label = if ui.p.measure(&text::LABEL_SM, &full) + 2. <= caption.w {
            full.as_str()
        } else {
            state
        };
        ui.p.text_in(caption, &text::LABEL_SM, label, t.accent_text, 0.5);
        ui.icon(
            if self.open {
                Icon::IChevU
            } else {
                Icon::IChevD
            },
            arrow.center_box(14., 14.),
            t.accent_text,
        );
        if hit.hovered {
            ui.cursor = CursorKind::Hand;
            ui.show_tooltip(
                l.text("Стек и локальные значения  F7", "Call stack and locals  F7"),
                r,
            );
        }
        if hit.clicked && !ui.panning() {
            self.toggle(ui, scope);
        }
    }

    fn function(frame: &orbita_js::CallSite) -> &str {
        if frame.function.is_empty() {
            "()"
        } else {
            &frame.function
        }
    }

    pub fn selected(&self, trace: &Trace) -> Option<String> {
        if let Some(frame) = trace.frames.get(self.row) {
            return Some(format!("{} · {}", Self::function(frame), frame.line));
        }
        let v = trace.locals.get(self.row - trace.frames.len())?;
        Some(format!("{} = {}", v.name, v.value))
    }

    pub fn panel(
        &mut self,
        ui: &mut Ui,
        scope: u64,
        body: Rect,
        trace: &Trace,
        l: Language,
    ) -> Rect {
        let d = ui.views.browser;
        let amount = ui.anim(
            id2(scope, 0x5431),
            if self.open { 1. } else { 0. },
            d.inspect_motion,
            Ease::Soft,
        );
        let count = trace.frames.len() + trace.locals.len();
        if count == 0 || amount < 0.01 {
            return body;
        }
        let step = d.code_line.max(if ui.touch { 33. } else { 25. });
        let max = if body.h < 150. { body.h } else { body.h * 0.69 };
        let height = (count as f32 * step + 27.).min(max) * amount;
        let (code, area) = body.split_bottom(height);
        let t = ui.theme;
        let (header, list) = area.split_top(27.);
        ui.push_clip(area, 0.);
        ui.p.rect(header, 0., Paint::Solid(t.accent.fade(0.07)));
        let title = format!(
            "{}  {}      {}  {}",
            l.text("Стек", "Call stack"),
            trace.frames.len(),
            l.text("Локальные", "Locals"),
            trace.locals.len()
        );
        ui.p.text_in(
            header.inset_xy(11., 0.),
            &text::LABEL_SM,
            &title,
            t.ink_muted,
            0.,
        );
        if list.h < 5. {
            ui.pop_clip();
            return code;
        }
        let focus = journal::table(scope, SOURCES);
        let last = count - 1;
        self.row = self.row.min(last);
        if self.open && ui.focus == Some(focus) && !ui.keys_taken {
            let keys = &ui.input;
            let page = ((list.h / step) as usize).max(1);
            let next = if keys.pressed(Key::Up) {
                Some(self.row.saturating_sub(1))
            } else if keys.pressed(Key::Down) {
                Some((self.row + 1).min(last))
            } else if keys.pressed(Key::Home) {
                Some(0)
            } else if keys.pressed(Key::End) {
                Some(last)
            } else if keys.pressed(Key::PageUp) {
                Some(self.row.saturating_sub(page))
            } else if keys.pressed(Key::PageDown) {
                Some((self.row + page).min(last))
            } else {
                None
            };
            if let Some(next) = next {
                self.row = next;
                let top = next as f32 * step;
                self.offset = self.offset.min(top).max(top + step - list.h);
                ui.keys_taken = true;
                ui.anims.mark_active();
            }
        }
        ui.push_clip(list, 0.);
        let rows = content(ui, id2(scope, 0x5432), list, &mut self.offset, count, step);
        for (i, r) in rows {
            let id = id2(scope, 0x5500 + i as u64);
            let hit = ui.interact(id, r);
            let hover = ui.hover_t(id, hit.hovered);
            if hit.clicked && !ui.panning() {
                self.row = i;
                ui.focus = Some(focus);
                ui.hide_keyboard = true;
            }
            if hit.hovered {
                ui.cursor = CursorKind::Hand;
            }
            ui.p.rect(
                r,
                0.,
                Paint::Solid(
                    t.accent
                        .fade(if self.row == i { 0.16 } else { hover * 0.07 }),
                ),
            );
            let (kind, rest) = r.inset_xy(10., 0.).split_left(40.);
            if let Some(frame) = trace.frames.get(i) {
                mono(ui, kind, "ƒ", t.accent_text);
                let (name, line) = rest.split_right(53.);
                mono(ui, name, Self::function(frame), t.ink);
                if frame.line != 0 {
                    ui.p.text_in(
                        line,
                        &text::MONO_SM,
                        &format!("{}", frame.line),
                        t.ink_muted,
                        1.,
                    );
                }
            } else {
                let v = &trace.locals[i - trace.frames.len()];
                mono(ui, kind, if v.argument { "arg" } else { "·" }, t.ink_muted);
                let (key, value) = rest.split_left((rest.w * 0.41).min(148.));
                mono(ui, key, &v.name, t.ink);
                mono(ui, value.inset_xy(3., 0.), &v.value, t.accent_text);
            }
        }
        ui.pop_clip();
        ui.pop_clip();
        code
    }
}
