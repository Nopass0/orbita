//! Adaptive calculator. Key order and geometry come from the validated SDK profile.
pub(crate) mod design;
mod history;
mod hosted;
use super::hosted::Panel;
mod keys;
mod state;

use self::{design::Design, state::State};
use super::AppCx;
use crate::{
    anim::Ease,
    color::Color,
    geom::{Rect, Vec2},
    gfx::Paint,
    icons::Icon,
    input::Key,
    tokens::{TextStyle, text},
    ui::{CursorKind, Ui, id2},
};
use alloc::string::String;
use orbita_abi::{appearance::Language, shell_actions as sdk};
use orbita_calc::Mode;

/// Decimal and scientific calculator with a private history and memory.
pub struct CalculatorApp {
    pub(super) panel: Panel<hosted::Action>,
    hosted: bool,
    rendered: Option<Language>,
    function_page: usize,
    state: State,
    second: bool,
    hyperbolic: bool,
    radians: bool,
    history: Option<bool>,
    offset: f32,
    last_display: String,
    last_failed: bool,
    copied_until: f64,
}

impl CalculatorApp {
    /// Update the focused editor, the responsive keypad and the optional side pane.
    pub fn ui(&mut self, cx: &mut AppCx, body: Rect) {
        if self.hosted {
            self.draw_hosted(cx, body);
            return;
        }
        if body.w < 128. || body.h < 130. {
            return;
        }
        let scope = cx.id("calculator");
        let ui = &mut cx.ui;
        let d = ui.views.calculator;
        let lang = cx.settings.language;
        let before = self.state.mode();
        let mut l = d.layout(body, ui.touch, before != Mode::Decimal, self.history);
        if cx.focused && !ui.keys_taken && ui.popup.is_none() {
            if ui.input.ctrl('h') {
                self.history = Some(l.history.is_none());
            } else if l.overlay && ui.input.pressed(Key::Escape) {
                self.history = Some(false);
            } else {
                self.state.keyboard(&ui.input, &mut ui.clipboard);
                if l.overlay && (!ui.input.text.is_empty() || ui.input.pressed(Key::Enter)) {
                    self.history = Some(false);
                }
                if ui.input.ctrl('c') && !self.state.expression().is_empty() {
                    self.copied_until = ui.now + 1.;
                }
            }
            ui.keys_taken = true;
        }
        self.toolbar(ui, scope, l.top, lang, d, l.history.is_some());
        let mode = self.state.mode();
        if mode != Mode::Decimal {
            self.radians = mode == Mode::Radians;
        }
        let science = mode != Mode::Decimal;
        l = d.layout(body, ui.touch, science, self.history);
        let reveal = ui.anim(
            id2(scope, 0x291),
            if l.history.is_some() { 1. } else { 0. },
            0.18,
            Ease::Out,
        );
        let change = ui.anim(
            id2(scope, 0x292),
            if science { 1. } else { 0. },
            0.18,
            Ease::Out,
        );
        if !l.overlay {
            self.readout(ui, scope, l.display, lang, l.readout);
            if l.memory.h > 1. {
                self.memory_bar(ui, scope, l.memory, lang, d);
            }
            let factor = if science { change } else { 1. - change };
            if factor < 1. {
                ui.p.push_opacity(0.65 + 0.35 * factor);
                ui.p.push_transform(
                    body.center(),
                    0.988 + factor * 0.012,
                    Vec2::new(0., 3. * (1. - factor)),
                );
            }
            if science {
                for (pos, n) in d.science.iter().enumerate() {
                    self.key(
                        ui,
                        scope,
                        l.keypad,
                        pos,
                        sdk::CALCULATOR_SCIENCE[n],
                        lang,
                        d,
                    );
                }
            } else {
                for (pos, n) in d.standard.iter().enumerate() {
                    self.key(
                        ui,
                        scope,
                        l.keypad,
                        pos,
                        sdk::CALCULATOR_STANDARD[n],
                        lang,
                        d,
                    );
                }
            }
            if factor < 1. {
                ui.p.pop_transform();
                ui.p.pop_opacity();
            }
        }
        if let Some(r) = l.history {
            ui.p.push_opacity(0.35 + 0.65 * reveal);
            ui.p.push_transform(r.center(), 1., Vec2::new(0., 9. * (1. - reveal)));
            self.history_view(ui, scope, r, d, lang, l.overlay);
            ui.p.pop_transform();
            ui.p.pop_opacity();
        }
    }

    fn toolbar(
        &mut self,
        ui: &mut Ui,
        scope: u64,
        mut r: Rect,
        lang: Language,
        d: Design,
        history: bool,
    ) {
        let t = ui.theme;
        let mode = self.state.mode();
        let pro = mode != Mode::Decimal;
        let count = d.tools.iter().len() - if pro { 1 } else { 2 };
        let side = (r.w / (count as f32 + 2.3)).min(if ui.touch { 44. } else { 38. });
        let angle = if pro { (side * 1.25).min(52.) } else { 0. };
        let label = r.w - count as f32 * side - (angle - side).max(0.);
        for n in d.tools.iter() {
            if n == 1 && !pro {
                continue;
            }
            let width = match n {
                0 => label,
                1 => angle,
                _ => side,
            };
            let (item, rest) = r.split_left(width);
            r = rest;
            let id = id2(scope, 10 + n as u64);
            let resp = ui.interact(id, item);
            let h = ui.hover_t(id, resp.hovered);
            if resp.hovered {
                ui.cursor = CursorKind::Hand;
            }
            let icon_color = if n == 3 && history {
                t.accent_text
            } else {
                t.ink.mix(t.accent_text, h)
            };
            ui.p.rect(
                item.inset(1.),
                9.,
                Paint::Solid(t.ink.with_alpha(0.065 * h)),
            );
            let hint = match n {
                0 => {
                    let name = if pro {
                        lang.text("Инженерный", "Scientific")
                    } else {
                        lang.text("Обычный", "Standard")
                    };
                    let compact = item.w < 112.;
                    let style = if compact {
                        text::TITLE_SM
                    } else {
                        text::TITLE_MD
                    };
                    let value = if ui.p.measure(&style, name) + 36. > item.w {
                        if pro { "SCI" } else { "DEC" }
                    } else {
                        name
                    };
                    let content = item.inset_xy(7., 0.);
                    ui.p.text_in(content, &style, value, icon_color, 0.);
                    let x = content.x + ui.p.measure(&style, value) + 8.;
                    if x + 14. <= item.right() {
                        ui.icon(
                            Icon::IChevD,
                            Rect::new(x, item.center().y - 7., 14., 14.),
                            t.ink_muted,
                        );
                    }
                    if resp.clicked {
                        self.state.set_mode(if pro {
                            Mode::Decimal
                        } else if self.radians {
                            Mode::Radians
                        } else {
                            Mode::Degrees
                        });
                        self.second = false;
                        self.hyperbolic = false;
                        if history {
                            self.history = None;
                        }
                    }
                    lang.text("Сменить режим · Ctrl+M", "Switch mode · Ctrl+M")
                }
                1 => {
                    let rad = mode == Mode::Radians;
                    ui.p.text_in(
                        item,
                        &text::LABEL_SM,
                        if rad { "RAD" } else { "DEG" },
                        t.accent_text,
                        0.5,
                    );
                    if resp.clicked {
                        self.state
                            .set_mode(if rad { Mode::Degrees } else { Mode::Radians });
                    }
                    lang.text("Единица угла", "Angle unit")
                }
                2 => {
                    let copied = ui.now < self.copied_until;
                    let s = if ui.touch { 20. } else { 18. };
                    if copied {
                        ui.anims.mark_active();
                    }
                    ui.icon(
                        if copied { Icon::ICheck } else { Icon::ICopy },
                        item.center_box(s, s),
                        if copied { t.success } else { icon_color },
                    );
                    if resp.clicked {
                        if self.state.expression().is_empty() {
                            let _ = ui.clipboard.set_text("0");
                        } else {
                            self.state.activate("Копия", &mut ui.clipboard);
                        }
                        self.copied_until = ui.now + 1.;
                    }
                    lang.text("Копировать · Ctrl+C", "Copy · Ctrl+C")
                }
                _ => {
                    let s = if ui.touch { 22. } else { 19. };
                    ui.icon(Icon::IClock, item.center_box(s, s), icon_color);
                    if resp.clicked {
                        self.history = Some(!history);
                    }
                    lang.text("История · Ctrl+H", "History · Ctrl+H")
                }
            };
            if resp.hovered && !ui.touch {
                ui.show_tooltip(hint, item);
            }
        }
    }

    fn readout(&mut self, ui: &mut Ui, scope: u64, r: Rect, lang: Language, size: f32) {
        let t = ui.theme;
        let area = r.inset_xy((r.w * 0.03).min(13.), (r.h * 0.04).min(5.));
        let (value, error) = self.state.display_in(lang);
        let expr = self.state.expression();
        let shown = if value.is_empty() {
            if expr.is_empty() { "0" } else { expr }
        } else {
            value
        };
        let id = id2(scope, 0x210);
        if self.last_display != shown || self.last_failed != error {
            if !self.last_display.is_empty() && !value.is_empty() {
                ui.anims.start(id, 0., 1., 0.155, Ease::Out, ui.now);
            }
            self.last_display.clear();
            self.last_display.push_str(shown);
            self.last_failed = error;
        }
        let p = ui.anims.get(id, ui.now).unwrap_or(1.);
        if !ui.anims.finished(id, ui.now) {
            ui.anims.mark_active();
        }
        let badge = if area.h > 50. {
            (area.h * 0.27).min(24.)
        } else {
            0.
        };
        let (_, area) = area.split_bottom((size * 1.36 + badge).min(area.h));
        let (sub, main) = area.split_top(badge);
        if badge > 0. {
            let (m, e) = sub.split_left(if self.state.memory().is_some() {
                26.
            } else {
                0.
            });
            if m.w > 0. {
                ui.p.text_in(m, &text::LABEL_13, "M", t.accent_text, 0.);
            }
            if !value.is_empty() {
                display_text(ui, e, expr, t.ink_muted, 15., false);
            }
        }
        let main = if badge <= 0. { area } else { main };
        let color = if error { t.danger } else { t.ink };
        let size = if error { 22. } else { size };
        let height = main.h.min(size * 1.36);
        let (_, place) = main.split_bottom(height);
        ui.p.push_transform(place.center(), 1., Vec2::new(0., 4. * (1. - p)));
        ui.p.push_opacity(0.5 + 0.5 * p);
        display_text(ui, place, shown, color, size, !ui.touch && !error);
        ui.p.pop_opacity();
        ui.p.pop_transform();
        if ui.hovering(area) && !ui.touch && self.state.mode() == Mode::Decimal {
            ui.show_tooltip(
                lang.text("До 24 знаков после запятой", "Up to 24 decimal places"),
                area,
            );
        }
    }

    fn memory_bar(&mut self, ui: &mut Ui, scope: u64, r: Rect, lang: Language, d: Design) {
        let stored = self.state.memory().is_some();
        let t = ui.theme;
        let w = r.w / d.memory.iter().len() as f32;
        for (i, n) in d.memory.iter().enumerate() {
            let item = Rect::new(r.x + i as f32 * w, r.y, w, r.h);
            let (label, key, hint) = match n {
                0 => (
                    "MC",
                    "mc",
                    lang.text("Очистить память · Ctrl+L", "Clear memory · Ctrl+L"),
                ),
                1 => (
                    "MR",
                    "mr",
                    lang.text("Из памяти · Ctrl+R", "Recall memory · Ctrl+R"),
                ),
                2 => (
                    "M+",
                    "m+",
                    lang.text("Добавить в память · Ctrl+P", "Add to memory · Ctrl+P"),
                ),
                3 => (
                    "M−",
                    "m-",
                    lang.text(
                        "Вычесть из памяти · Ctrl+Q",
                        "Subtract from memory · Ctrl+Q",
                    ),
                ),
                _ => (
                    "MS",
                    "ms",
                    lang.text("Сохранить в памяти", "Store in memory"),
                ),
            };
            let enabled = n > 1 || stored;
            let id = id2(scope, 20 + n as u64);
            if enabled {
                let resp = ui.interact(id, item);
                let h = ui.hover_t(id, resp.hovered);
                if resp.hovered {
                    ui.cursor = CursorKind::Hand;
                    if !ui.touch {
                        ui.show_tooltip(hint, item);
                    }
                }
                ui.p.rect(item.inset(1.), 7., Paint::Solid(t.ink.with_alpha(h * 0.07)));
                if resp.clicked {
                    self.state.activate(key, &mut ui.clipboard);
                }
            }
            ui.p.text_in(
                item,
                if ui.touch {
                    &text::LABEL_MD
                } else {
                    &text::LABEL_13
                },
                label,
                if enabled {
                    t.ink
                } else {
                    t.ink_muted.fade(0.63)
                },
                0.5,
            );
        }
    }

    fn history_view(
        &mut self,
        ui: &mut Ui,
        scope: u64,
        r: Rect,
        d: Design,
        lang: Language,
        overlay: bool,
    ) {
        let t = ui.theme;
        let len = self.state.history_len();
        let area = if overlay {
            r
        } else {
            ui.p.rect(
                Rect::new(r.x + 9., r.y + 8., 1., r.h - 16.),
                0.,
                Paint::Solid(t.stroke_subtle),
            );
            r.split_left(20.).1
        };
        let (bar, list) = area.split_top(if ui.touch { 48. } else { 38. });
        let title = lang.text("История", "History");
        let w = ((bar.w - 65.) / d.history.iter().len() as f32).min(bar.h);
        let (label, mut actions) = bar.split_right(w * d.history.iter().len() as f32);
        ui.p.text_in(label.inset_xy(4., 0.), &text::TITLE_SM, title, t.ink, 0.);
        for n in d.history.iter() {
            let (cell, rest) = actions.split_left(w);
            actions = rest;
            let (icon, enabled, hint) = match n {
                0 => (
                    Icon::IChevL,
                    self.state.has_older(),
                    lang.text("Раньше", "Previous"),
                ),
                1 => (
                    Icon::IChevR,
                    self.state.has_newer(),
                    lang.text("Позже", "Next"),
                ),
                2 => (
                    Icon::ITrash,
                    len > 0,
                    lang.text("Очистить историю", "Clear history"),
                ),
                _ => (Icon::IClose, true, lang.text("Закрыть", "Close")),
            };
            if !enabled {
                ui.icon(icon, cell.center_box(16., 16.), t.ink_faint.fade(0.6));
                continue;
            }
            let resp = ui.icon_button(id2(scope, 50 + n as u64), cell, icon, n == 2);
            if resp.hovered && !ui.touch {
                ui.show_tooltip(hint, cell);
            }
            if resp.clicked {
                match n {
                    0 => self.state.recall(true),
                    1 => self.state.recall(false),
                    2 => {
                        self.state.clear_history();
                        self.offset = 0.;
                    }
                    _ => self.history = Some(false),
                }
                if overlay && n < 2 {
                    self.history = Some(false);
                }
            }
        }
        if len == 0 {
            ui.icon(
                Icon::IClock,
                list.center_box(26., 26.).translate(Vec2::new(0., -18.)),
                t.ink_faint,
            );
            ui.p.text_in(
                list.translate(Vec2::new(0., 15.)),
                &text::BODY_MD,
                lang.text("История пока пуста", "No calculations yet"),
                t.ink_muted,
                0.5,
            );
            return;
        }
        let h = d.history_item;
        let offset = ui.scroll(id2(scope, 65), list, h * len as f32, &mut self.offset);
        ui.push_clip(list, 0.);
        for pos in 0..len {
            let top = list.y + h * pos as f32 - offset;
            if top >= list.bottom() {
                break;
            }
            if top + h < list.y {
                continue;
            }
            let Some((entry, value)) = self.state.entry(pos) else {
                break;
            };
            let row = Rect::new(list.x, top, list.w - 9., h - 2.);
            let id = id2(scope, 0x300 + pos as u64);
            let resp = ui.interact(id, row);
            let h = ui.hover_t(id, resp.hovered);
            if resp.hovered {
                ui.cursor = CursorKind::Hand;
            }
            ui.p.rect(row, 9., Paint::Solid(t.ink.with_alpha(h * 0.06)));
            let (expr, answer) = row.inset_xy(9., 6.).split_top(19.);
            let (mode, rhs) = expr.split_left(39.);
            ui.p.text_in(
                mode,
                &text::LABEL_SM,
                match entry.mode() {
                    Mode::Decimal => "DEC",
                    Mode::Radians => "RAD",
                    Mode::Degrees => "DEG",
                },
                t.accent_text,
                0.,
            );
            display_text(ui, rhs, entry.expression(), t.ink_muted, 14., false);
            display_text(ui, answer, value, t.ink, 22., true);
            if resp.clicked && !ui.panning() {
                self.state.select(pos);
                if overlay {
                    self.history = Some(false);
                }
                break;
            }
        }
        ui.pop_clip();
    }
}

// Keep the newest digits visible. Search an ASCII suffix for long
// expressions. Localized errors follow the normal UTF-8 truncation rule.
fn display_text(ui: &mut Ui, r: Rect, value: &str, color: Color, size: f32, bold: bool) {
    if r.w < 5. || r.h < 5. {
        return;
    }
    let mut style = TextStyle {
        size: size.min(r.h / 1.16),
        tracking: 0.,
        ..if bold { text::TITLE_MD } else { text::BODY_LG }
    };
    let w = ui.p.measure(&style, value);
    if w > r.w {
        style.size = (style.size * r.w / w).max(11.).min(style.size);
    }
    style.line = style.size * 1.19;
    let mut slice = value;
    if ui.p.measure(&style, value) > r.w && value.is_ascii() {
        let (mut lo, mut hi) = (0, value.len());
        while lo < hi {
            let mid = (lo + hi) / 2;
            if ui.p.measure(&style, &value[mid..]) <= r.w {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        slice = &value[lo..];
    }
    ui.p.text_in(r, &style, slice, color, 1.);
}
