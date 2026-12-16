//! Built-in calculator window using the same engine as the native SDK package.

mod history;
mod state;

use alloc::string::String;

use self::state::State;
use super::AppCx;
use crate::anim::Ease;
use crate::color::Color;
use crate::geom::{Rect, Vec2};
use crate::gfx::{Paint, Shadow};
use crate::math;
use crate::tokens::{self, radius, text};
use crate::ui::{ButtonKind, ButtonSize, CursorKind, Ui, id2};

const DESCRIPTION: &str = "Точный десятичный калькулятор · 24 знака после запятой";

const ANIM_CARD: u64 = 0x201;
const ANIM_RESULT: u64 = 0x202;
const ANIM_ERR: u64 = 0x210;
const ANIM_OK: u64 = 0x211;

#[derive(Clone, Copy)]
enum Action {
    Activate(&'static str),
    Older,
    Newer,
}

#[derive(Clone, Copy)]
enum KeyStyle {
    Digit,
    Operator,
    Utility,
    Danger,
    Primary,
}

struct Key {
    label: &'static str,
    action: Action,
    style: KeyStyle,
}

/// 4 × 6 keypad: utility/history row actions are localized in Russian.
const KEYS: [Key; 24] = [
    Key { label: "C", action: Action::Activate("C"), style: KeyStyle::Danger },
    Key { label: "Стер.", action: Action::Activate("⌫"), style: KeyStyle::Utility },
    Key { label: "(", action: Action::Activate("("), style: KeyStyle::Operator },
    Key { label: ")", action: Action::Activate(")"), style: KeyStyle::Operator },
    Key { label: "7", action: Action::Activate("7"), style: KeyStyle::Digit },
    Key { label: "8", action: Action::Activate("8"), style: KeyStyle::Digit },
    Key { label: "9", action: Action::Activate("9"), style: KeyStyle::Digit },
    Key { label: "/", action: Action::Activate("/"), style: KeyStyle::Operator },
    Key { label: "4", action: Action::Activate("4"), style: KeyStyle::Digit },
    Key { label: "5", action: Action::Activate("5"), style: KeyStyle::Digit },
    Key { label: "6", action: Action::Activate("6"), style: KeyStyle::Digit },
    Key { label: "*", action: Action::Activate("*"), style: KeyStyle::Operator },
    Key { label: "1", action: Action::Activate("1"), style: KeyStyle::Digit },
    Key { label: "2", action: Action::Activate("2"), style: KeyStyle::Digit },
    Key { label: "3", action: Action::Activate("3"), style: KeyStyle::Digit },
    Key { label: "-", action: Action::Activate("-"), style: KeyStyle::Operator },
    Key { label: "0", action: Action::Activate("0"), style: KeyStyle::Digit },
    Key { label: ",", action: Action::Activate(","), style: KeyStyle::Operator },
    Key { label: ".", action: Action::Activate("."), style: KeyStyle::Operator },
    Key { label: "+", action: Action::Activate("+"), style: KeyStyle::Operator },
    Key { label: "Назад", action: Action::Older, style: KeyStyle::Utility },
    Key { label: "Вперёд", action: Action::Newer, style: KeyStyle::Utility },
    Key { label: "Копия", action: Action::Activate("Копия"), style: KeyStyle::Utility },
    Key { label: "=", action: Action::Activate("="), style: KeyStyle::Primary },
];

/// Standard-mode desktop calculator. Arithmetic stays in `orbita_calc`.
#[derive(Default)]
pub struct CalculatorApp {
    state: State,
    last_display: String,
    last_failed: bool,
    last_scope: u64,
    seen: bool,
}

impl CalculatorApp {
    /// Renders an adaptive keypad in the supplied window body.
    ///
    /// `cx: &mut AppCx` provides focus, input, painter, and the desktop clipboard;
    /// `body: Rect` is the window's logical content area. Returns `()` after
    /// updating this frame and the bounded expression, if edited. Keyboard
    /// commands are accepted only while focused and no popup owns input.
    /// Example: Enter in the focused window submits the current expression.
    pub fn ui(&mut self, cx: &mut AppCx, body: Rect) {
        let scope = cx.id("calculator");
        let ui = &mut cx.ui;
        if cx.focused && !ui.keys_taken && ui.popup.is_none() {
            self.state.keyboard(&ui.input, &mut ui.clipboard);
            ui.keys_taken = true;
        }

        let t = ui.theme;
        let outer = if body.w >= 340.0 { 12.0 } else { 8.0 };
        let content = body.inset(outer);
        if content.w < 128.0 || content.h < 130.0 {
            return;
        }

        let wide = content.w >= 300.0;
        let full = wide && content.h >= 200.0;
        let header = if full {
            (content.h * 0.34).clamp(108.0, 124.0)
        } else {
            (content.h * 0.26).clamp(44.0, 84.0)
        };
        let (display, keypad) = content.split_top(header + 8.0);
        let display = Rect::new(display.x, display.y, display.w, header);
        if display.w <= 0.0 || keypad.w <= 0.0 || keypad.h <= 0.0 {
            return;
        }

        let expression = String::from(self.state.expression());
        let (value, failed) = {
            let (displayed, is_error) = self.state.display();
            (String::from(displayed), is_error)
        };
        let history_len = self.state.history_len();
        let history_capacity = self.state.history_capacity();
        let has_older = self.state.has_older();
        let has_newer = self.state.has_newer();
        let can_copy = !expression.is_empty();

        // (a) Appear animation for the display card and pulse for a new result.
        let scope_changed = !self.seen || self.last_scope != scope;
        if scope_changed {
            ui.anims.start(id2(scope, ANIM_CARD), 0.0, 1.0, 0.190, Ease::Out, ui.now);
            self.seen = true;
            self.last_scope = scope;
        }
        if scope_changed || self.last_display != value || self.last_failed != failed {
            ui.anims.start(id2(scope, ANIM_RESULT), 0.0, 1.0, 0.200, Ease::Out, ui.now);
            self.last_display.clear();
            self.last_display.push_str(&value);
            self.last_failed = failed;
        }
        let card_key = id2(scope, ANIM_CARD);
        let result_key = id2(scope, ANIM_RESULT);
        let card_t = ui.anims.get(card_key, ui.now).unwrap_or(1.0);
        let result_t = ui.anims.get(result_key, ui.now).unwrap_or(1.0);
        if !ui.anims.finished(card_key, ui.now) || !ui.anims.finished(result_key, ui.now) {
            ui.anims.mark_active();
        }
        // (b) Smooth color/border transitions between input, success, error.
        let err_k = ui.anim(id2(scope, ANIM_ERR), if failed { 1.0 } else { 0.0 }, 0.180, Ease::Soft);
        let ok_target = if !failed && !value.is_empty() { 1.0 } else { 0.0 };
        let ok_k = ui.anim(id2(scope, ANIM_OK), ok_target, 0.180, Ease::Soft);

        ui.p.push_opacity(0.35 + 0.65 * card_t);
        ui.p.push_transform(display.center(), 0.985 + 0.015 * card_t, Vec2::new(0.0, 2.0 * (1.0 - card_t)));
        ui.p.shadow(
            display,
            radius::LG,
            Shadow::new(0.0, 6.0, 18.0, -4.0, t.shadow.with_alpha(0.22 + 0.06 * err_k)),
        );
        let border = t.stroke_subtle.mix(t.accent_line, 0.35 * ok_k).mix(t.danger, 0.85 * err_k);
        let top_fill = t.glass_fill_strong.mix(t.surface_raised, 0.45).mix(t.danger, 0.05 * err_k);
        let bottom_fill = t.glass_fill.mix(t.surface_sunken, 0.35);
        ui.p.rect_ex(display, radius::LG.into(), Paint::linear(180.0, top_fill, bottom_fill), 1.0, border);
        ui.p.inset_highlight(display, radius::LG, t.glass_highlight.fade(0.25));

        let pad_x = if full { 10.0 } else { 8.0 };
        let result_color = t.ink.mix(t.success, 0.30 * ok_k).mix(t.danger, err_k);

        if full {
            let caption = Rect::new(display.x + pad_x, display.y + 6.0, display.w - 2.0 * pad_x, 16.0);
            ui.p.text_in(caption, &text::LABEL_SM, DESCRIPTION, t.ink_faint, 0.0);

            let expression_rect = Rect::new(display.x + pad_x, display.y + 24.0, display.w - 2.0 * pad_x, 18.0);
            draw_expression(ui, &expression, expression_rect, t.ink_muted);

            let result_rect = Rect::new(
                display.x + pad_x,
                display.y + 44.0,
                display.w - 2.0 * pad_x,
                (header - 44.0 - 34.0).max(12.0),
            );
            draw_result(ui, &value, failed, result_rect, result_color, result_t);

            let row_y = display.y + header - 32.0;
            let button_h = 22.0;
            let button_y = row_y + (28.0 - button_h) * 0.5;
            let inner_x = display.x + pad_x;
            let mut right = display.right() - pad_x;

            let copy_w = ui.p.measure(&text::LABEL_SM, "Копия") + 24.0;
            let copy_rect = Rect::new(right - copy_w, button_y, copy_w, button_h);
            right -= copy_w + 4.0;
            if can_copy {
                if ui.button(id2(scope, 24), copy_rect, "Копия", ButtonKind::Neutral, ButtonSize::Sm, None).clicked {
                    self.state.activate("Копия", &mut ui.clipboard);
                }
            } else {
                draw_disabled_button(ui, copy_rect, "Копия");
            }

            let newer_w = ui.p.measure(&text::LABEL_SM, "Вперёд") + 24.0;
            let newer_rect = Rect::new(right - newer_w, button_y, newer_w, button_h);
            right -= newer_w + 4.0;
            if has_newer {
                if ui.button(id2(scope, 23), newer_rect, "Вперёд", ButtonKind::Neutral, ButtonSize::Sm, None).clicked {
                    self.state.recall(false);
                }
            } else {
                draw_disabled_button(ui, newer_rect, "Вперёд");
            }

            let older_w = ui.p.measure(&text::LABEL_SM, "Назад") + 24.0;
            let older_rect = Rect::new(right - older_w, button_y, older_w, button_h);
            right -= older_w + 6.0;
            if has_older {
                if ui.button(id2(scope, 22), older_rect, "Назад", ButtonKind::Neutral, ButtonSize::Sm, None).clicked {
                    self.state.recall(true);
                }
            } else {
                draw_disabled_button(ui, older_rect, "Назад");
            }

            let status_rect = Rect::new(inner_x, button_y, (right - inner_x).max(0.0), button_h);
            if status_rect.w >= 24.0 {
                draw_status(ui, status_rect, history_len, history_capacity, failed, &value, ok_k, err_k);
            }
        } else {
            let expression_rect = Rect::new(display.x + pad_x, display.y + 6.0, display.w - 2.0 * pad_x, 18.0);
            draw_expression(ui, &expression, expression_rect, t.ink_muted);
            let result_rect = Rect::new(
                display.x + pad_x,
                display.y + 24.0,
                display.w - 2.0 * pad_x,
                (header - 30.0).max(10.0),
            );
            draw_result(ui, &value, failed, result_rect, result_color, result_t);
        }
        ui.p.pop_transform();
        ui.p.pop_opacity();

        let gap = if keypad.w < 240.0 || keypad.h < 190.0 {
            3.0
        } else if keypad.w < 320.0 {
            4.0
        } else {
            5.0
        };
        let button_w = (keypad.w - 3.0 * gap) / 4.0;
        let button_h = (keypad.h - 5.0 * gap) / 6.0;
        if button_w <= 1.0 || button_h <= 1.0 {
            return;
        }
        for (i, key) in KEYS.iter().enumerate() {
            let r = Rect::new(
                keypad.x + (i % 4) as f32 * (button_w + gap),
                keypad.y + (i / 4) as f32 * (button_h + gap),
                button_w,
                button_h,
            );
            let enabled = match key.action {
                Action::Older => self.state.has_older(),
                Action::Newer => self.state.has_newer(),
                Action::Activate("Копия") => !self.state.expression().is_empty(),
                Action::Activate(_) => true,
            };
            if draw_key(ui, id2(scope, 100 + i as u64), r, key, enabled) {
                match key.action {
                    Action::Older => self.state.recall(true),
                    Action::Newer => self.state.recall(false),
                    Action::Activate(action) => self.state.activate(action, &mut ui.clipboard),
                }
            }
        }
    }
}

/// Draws the expression right-aligned in monospace, keeping the newest tail.
fn draw_expression(ui: &mut Ui, expression: &str, rect: Rect, color: Color) {
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return;
    }
    let style = text::MONO_SM;
    if expression.is_empty() {
        ui.p.text_in(rect, &style, "0", color, 1.0);
        return;
    }
    let char_width = ui.p.measure(&style, "0").max(1.0);
    let max_chars = math::floor(rect.w / char_width) as usize;
    let start = expression.len().saturating_sub(max_chars);
    let mut tail = &expression[start..];
    while !tail.is_empty() && ui.p.measure(&style, tail) > rect.w {
        tail = &tail[1..];
    }
    if tail.is_empty() {
        tail = "0";
    }
    ui.p.text_in(rect, &style, tail, color, 1.0);
}

/// Draws the result or error with width/height auto-shrink and update pulse.
fn draw_result(ui: &mut Ui, value: &str, failed: bool, rect: Rect, color: Color, anim_t: f32) {
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return;
    }
    let mut style = if failed {
        text::BODY_MD
    } else {
        tokens::TextStyle { size: 26.0, line: 30.0, ..text::TITLE_LG }
    };
    const DIGIT_WIDTH_FACTOR: f32 = 0.62;
    const ERROR_WIDTH_FACTOR: f32 = 0.56;
    const MIN_RESULT_SIZE: f32 = 8.0;
    let count = value.chars().count().max(1) as f32;
    let factor = if failed { ERROR_WIDTH_FACTOR } else { DIGIT_WIDTH_FACTOR };
    let width_fit = (rect.w / (count * factor)).max(MIN_RESULT_SIZE);
    let height_fit = (rect.h / 1.22).max(MIN_RESULT_SIZE);
    style.size = style.size.min(width_fit).min(height_fit);
    style.line = (style.size * 1.22).max(10.0).min(rect.h.max(style.size));

    let max_chars = (rect.w / (MIN_RESULT_SIZE * factor)).max(1.0) as usize;
    let abbreviated;
    let shown = if value.chars().count() > max_chars {
        let mut shortened: String = value.chars().take(max_chars.saturating_sub(1)).collect();
        shortened.push('…');
        abbreviated = shortened;
        abbreviated.as_str()
    } else {
        value
    };
    let a = math::clamp(anim_t, 0.0, 1.0);
    ui.p.push_opacity(0.35 + 0.65 * a);
    let origin = Vec2::new(rect.right(), rect.center().y);
    ui.p.push_transform(origin, 0.96 + 0.04 * a, Vec2::new(0.0, 2.5 * (1.0 - a)));
    ui.p.text_in(rect, &style, shown, color, 1.0);
    ui.p.pop_transform();
    ui.p.pop_opacity();
}

/// Draws the animated status/history capsule in the wide display card.
fn draw_status(ui: &mut Ui, rect: Rect, history_len: usize, history_capacity: usize, failed: bool, value: &str, ok_k: f32, err_k: f32) {
    let t = ui.theme;
    let state_label = if failed {
        "ошибка"
    } else if value.is_empty() {
        "ввод"
    } else {
        "готово"
    };
    let caption = alloc::format!("История {}/{} · {}", history_len, history_capacity, state_label);
    let base = t.surface_sunken.mix(t.surface_raised, 0.35);
    let fill = base.mix(t.success, 0.12 * ok_k).mix(t.danger, 0.16 * err_k);
    let border = t
        .stroke_subtle
        .mix(t.success.with_alpha(0.35), 0.35 * ok_k)
        .mix(t.danger.with_alpha(0.50), 0.60 * err_k);
    ui.p.rect_ex(rect, radius::PILL.into(), Paint::Solid(fill), 1.0, border);
    let dot_color = t.ink_faint.mix(t.success, ok_k).mix(t.danger, err_k);
    let dot = Rect::new(rect.x + 8.0, rect.center().y - 3.0, 6.0, 6.0);
    ui.p.rect(dot, 3.0, Paint::Solid(dot_color));
    let text_rect = Rect::new(rect.x + 19.0, rect.y, (rect.w - 27.0).max(0.0), rect.h);
    if text_rect.w > 8.0 {
        let fg = t.ink_muted.mix(t.success, 0.9 * ok_k).mix(t.danger, err_k);
        ui.p.text_in(text_rect, &text::LABEL_SM, &caption, fg, 0.0);
    }
}

/// Renders a muted, non-interactive service button.
fn draw_disabled_button(ui: &mut Ui, rect: Rect, label: &str) {
    let t = ui.theme;
    ui.p.push_opacity(0.45);
    ui.p.rect_ex(
        rect,
        radius::SM.into(),
        Paint::Solid(t.surface_sunken.mix(t.stroke_subtle, 0.35)),
        1.0,
        t.stroke_subtle,
    );
    ui.p.text_in(rect, &text::LABEL_SM, label, t.ink_faint, 0.5);
    ui.p.pop_opacity();
}

/// Draws one keypad key with gradient, shadow, smooth hover and press.
fn draw_key(ui: &mut Ui, id: u64, rect: Rect, key: &Key, enabled: bool) -> bool {
    let t = ui.theme;
    let (hover, press, clicked);
    if enabled {
        let resp = ui.interact(id, rect);
        if resp.hovered {
            ui.cursor = CursorKind::Hand;
        }
        hover = ui.hover_t(id, resp.hovered);
        press = ui.hover_t(id2(id, 1), resp.down && resp.hovered);
        clicked = resp.clicked;
    } else {
        hover = 0.0;
        press = 0.0;
        clicked = false;
    }

    let (top, bottom, foreground, border, shadow_color) = match key.style {
        KeyStyle::Digit => {
            let top = t.surface_overlay.mix(t.ink, 0.05 * hover).mix(t.accent, 0.10 * press);
            let bottom = t.surface_raised.mix(t.ink, 0.05 * hover).mix(t.accent, 0.10 * press);
            let border = t
                .stroke_subtle
                .mix(t.stroke_default, 0.25 + 0.55 * hover)
                .mix(t.accent_line, 0.55 * press);
            (top, bottom, t.ink, border, t.shadow.with_alpha(0.26 + 0.06 * hover))
        }
        KeyStyle::Utility => {
            let top = t.surface_raised.mix(t.ink, 0.02 + 0.045 * hover).mix(t.accent, 0.09 * press);
            let bottom = t.surface_sunken.mix(t.ink, 0.02 + 0.06 * hover).mix(t.accent, 0.09 * press);
            let fg = if enabled {
                t.ink_muted.mix(t.ink, 0.55 + 0.45 * hover)
            } else {
                t.ink_faint
            };
            let border = t
                .stroke_subtle
                .mix(t.stroke_default, 0.20 + 0.45 * hover)
                .mix(t.accent_line, 0.45 * press);
            (top, bottom, fg, border, t.shadow.with_alpha(0.20 + 0.05 * hover))
        }
        KeyStyle::Operator => {
            let top = t.surface_raised.mix(t.accent, 0.15 + 0.11 * hover + 0.10 * press);
            let bottom = t
                .surface_raised
                .mix(t.accent_deep, 0.10 + 0.08 * hover)
                .mix(t.accent, 0.12 * hover + 0.14 * press);
            let fg = t.accent_text.mix(t.on_accent, 0.25 * press);
            let border = t.accent.with_alpha(0.28 + 0.30 * hover + 0.20 * press);
            (top, bottom, fg, border, t.accent.with_alpha(0.10 + 0.12 * hover))
        }
        KeyStyle::Danger => {
            let top = t.surface_raised.mix(t.danger, 0.12 + 0.09 * hover + 0.08 * press);
            let bottom = t.surface_sunken.mix(t.danger, 0.10 + 0.07 * hover + 0.10 * press);
            let border = t.danger.with_alpha(0.30 + 0.30 * hover + 0.15 * press);
            (top, bottom, t.danger, border, t.shadow.with_alpha(0.20 + 0.05 * hover))
        }
        KeyStyle::Primary => {
            let top = t
                .accent
                .mix(t.on_accent, 0.08 * (1.0 - press))
                .mix(t.accent_pressed, 0.30 * press + 0.15 * hover);
            let bottom = t.accent_hover.mix(t.accent_pressed, 0.30 + 0.35 * hover + 0.35 * press);
            let border = t.accent_line.with_alpha(0.55 + 0.25 * hover);
            (top, bottom, t.on_accent, border, t.accent.with_alpha(0.30 + 0.12 * hover))
        }
    };

    let corner = if rect.h < 22.0 {
        radius::XS
    } else if rect.h < 34.0 {
        radius::SM
    } else {
        radius::MD
    };
    if !enabled {
        ui.p.push_opacity(0.45);
    }
    if enabled && rect.w >= 14.0 && rect.h >= 14.0 {
        let dy = 2.0 - 1.5 * press;
        let blur = 5.0 + 2.0 * hover - 2.0 * press;
        ui.p.shadow(
            rect,
            corner,
            Shadow::new(0.0, dy, blur, 0.0, shadow_color.with_alpha(shadow_color.a * (1.0 - 0.45 * press))),
        );
    }
    ui.p.push_transform(rect.center(), 1.0 - 0.02 * press, Vec2::new(0.0, 0.8 * press));
    ui.p.rect_ex(rect, corner.into(), Paint::linear(180.0, top, bottom), 1.0, border);
    ui.p.inset_highlight(rect, corner, t.glass_highlight.fade(0.35 * (1.0 - press)));
    let style = if rect.h < 30.0 || rect.w < 58.0 || key.label.chars().count() > 2 {
        text::LABEL_SM
    } else {
        text::LABEL_MD
    };
    ui.p.text_in(rect, &style, key.label, foreground, 0.5);
    ui.p.pop_transform();
    if !enabled {
        ui.p.pop_opacity();
    }
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::Clipboard;

    #[test]
    fn keypad_has_twenty_four_unique_actions() {
        assert_eq!(KEYS.len(), 24);
        assert_eq!(KEYS.iter().filter(|k| matches!(k.action, Action::Activate("="))).count(), 1);
        assert_eq!(KEYS.iter().filter(|k| matches!(k.action, Action::Older)).count(), 1);
        assert_eq!(KEYS.iter().filter(|k| matches!(k.action, Action::Newer)).count(), 1);
        assert_eq!(KEYS.iter().filter(|k| matches!(k.action, Action::Activate("Копия"))).count(), 1);
    }

    #[test]
    fn all_keypad_editor_actions_are_accepted_by_state() {
        let mut state = State::default();
        let mut clipboard = Clipboard::default();
        for key in KEYS.iter() {
            if let Action::Activate(action) = key.action {
                state.activate("C", &mut clipboard);
                state.activate(action, &mut clipboard);
                assert!(!state.display().1 || action == "=", "unexpected error for {action}");
            }
        }
    }

    #[test]
    fn description_mentions_precision() {
        assert!(DESCRIPTION.contains("24"));
    }
}
