//! Built-in calculator window using the same engine as the native SDK package.

mod history;
mod state;

use alloc::string::String;
use core::fmt::Write;
use orbita_abi::appearance::Language;
use orbita_calc::Mode;

use self::state::State;
use super::AppCx;
use crate::anim::Ease;
use crate::color::Color;
use crate::geom::{Rect, Vec2};
use crate::gfx::{Paint, Shadow};
use crate::math;
use crate::tokens::{self, radius, text};
use crate::ui::{CursorKind, Ui, id2};

const DESCRIPTION: &str = "24 знака";

const ANIM_CARD: u64 = 0x201;
const ANIM_RESULT: u64 = 0x202;
const ANIM_ERR: u64 = 0x210;
const ANIM_OK: u64 = 0x211;

#[derive(Clone, Copy)]
enum Action {
    Activate(&'static str),
    Older,
    Newer,
    Shift,
}

#[derive(Clone, Copy)]
enum KeyStyle {
    Digit,
    Operator,
    Utility,
    Function,
    Danger,
    Primary,
}

#[derive(Clone, Copy)]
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
    Key { label: "÷", action: Action::Activate("/"), style: KeyStyle::Operator },
    Key { label: "4", action: Action::Activate("4"), style: KeyStyle::Digit },
    Key { label: "5", action: Action::Activate("5"), style: KeyStyle::Digit },
    Key { label: "6", action: Action::Activate("6"), style: KeyStyle::Digit },
    Key { label: "×", action: Action::Activate("*"), style: KeyStyle::Operator },
    Key { label: "1", action: Action::Activate("1"), style: KeyStyle::Digit },
    Key { label: "2", action: Action::Activate("2"), style: KeyStyle::Digit },
    Key { label: "3", action: Action::Activate("3"), style: KeyStyle::Digit },
    Key { label: "−", action: Action::Activate("-"), style: KeyStyle::Operator },
    Key { label: "0", action: Action::Activate("0"), style: KeyStyle::Digit },
    Key { label: ",", action: Action::Activate(","), style: KeyStyle::Operator },
    Key { label: ".", action: Action::Activate("."), style: KeyStyle::Operator },
    Key { label: "+", action: Action::Activate("+"), style: KeyStyle::Operator },
    Key { label: "Назад", action: Action::Older, style: KeyStyle::Utility },
    Key { label: "Вперёд", action: Action::Newer, style: KeyStyle::Utility },
    Key { label: "Копия", action: Action::Activate("Копия"), style: KeyStyle::Utility },
    Key { label: "=", action: Action::Activate("="), style: KeyStyle::Primary },
];

/// Two function columns at the leading edge of the scientific keypad.
fn functions(shift: bool) -> [Key; 12] {
    let key = |label, token| Key { label, action: Action::Activate(token), style: KeyStyle::Function };
    let shift_key = Key {
        label: if shift { "1st" } else { "2nd" },
        action: Action::Shift,
        style: if shift { KeyStyle::Primary } else { KeyStyle::Operator },
    };
    [
        shift_key, key("x^y", "^"),
        if shift { key("asin", "asin(") } else { key("sin", "sin(") },
        if shift { key("acos", "acos(") } else { key("cos", "cos(") },
        if shift { key("atan", "atan(") } else { key("tan", "tan(") },
        key("π", "pi"),
        if shift { key("exp", "exp(") } else { key("ln", "ln(") },
        if shift { key("abs", "abs(") } else { key("log", "log(") },
        if shift { key("cbrt", "cbrt(") } else { key("sqrt", "sqrt(") },
        key("x!", "!"),
        if shift { key("1/x", "^(-1)") } else { key("x²", "^2") },
        key("e", "e"),
    ]
}

/// Desktop calculator with exact decimal and scientific modes.
#[derive(Default)]
pub struct CalculatorApp {
    state: State,
    shift: bool,
    history_len: usize,
    history_badge: String,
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

        let lang = cx.settings.language;
        let full = content.w >= 300.0 && content.h >= 230.0;
        let bar_height = if full { 30.0 } else { 24.0 };
        let (bar, rest) = content.split_top(bar_height + 6.0);
        let bar = Rect::new(bar.x, bar.y, bar.w, bar_height);
        let mode = mode_bar(ui, scope, bar, self.state.mode(), lang);
        self.state.set_mode(mode);
        let scientific = mode != Mode::Decimal;
        let header = (rest.h * 0.25).clamp(if full { 64.0 } else { 32.0 }, 88.0);
        let (display, keypad) = rest.split_top(header + 6.0);
        let display = Rect::new(display.x, display.y, display.w, header);
        let expression = self.state.expression();
        let (value, failed) = self.state.display_in(lang);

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
            self.last_display.push_str(value);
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

        let inner = display.inset_xy(pad_x, 5.0);
        if value.is_empty() {
            // While typing the large readout is the input, including its newest
            // digits. A separate line only appears after a submission.
            if full {
                let count = self.state.history_len();
                if count != self.history_len || self.history_badge.is_empty() {
                    self.history_len = count;
                    self.history_badge.clear();
                    let _ = write!(self.history_badge, "{count}/{}", self.state.history_capacity());
                }
                let (hint, badge) = inner.split_top(16.0).0.split_right(62.0);
                ui.p.text_in(hint, &text::LABEL_SM, lang.text("История", "History"), t.ink_muted, 0.0);
                ui.p.text_in(badge, &text::LABEL_SM, &self.history_badge, t.ink_muted, 1.0);
            }
            let entry = if full { inner.split_top(16.0).1 } else { inner };
            draw_expression(ui, expression, entry, t.ink, true);
        } else {
            let (expression_rect, result_rect) = if inner.h >= 38.0 {
                inner.split_top(18.0)
            } else {
                inner.split_top(0.0)
            };
            draw_expression(ui, expression, expression_rect, t.ink_muted, false);
            draw_result(ui, value, failed, result_rect, result_color, result_t);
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
        let function_keys = functions(self.shift);
        let columns = if scientific { 6 } else { 4 };
        let button_w = (keypad.w + gap) / columns as f32 - gap;
        let button_h = (keypad.h + gap) / 6.0 - gap;
        if button_w <= 1.0 || button_h <= 1.0 {
            return;
        }
        let reveal = ui.anim(id2(scope, 0x220), if scientific { 1.0 } else { 0.0 }, 0.15, Ease::Out);
        for (i, &base) in KEYS.iter().chain(function_keys.iter()).enumerate() {
            let scientific_key = i >= KEYS.len();
            if scientific_key && !scientific { break; }
            let (row, col) = if scientific_key {
                let slot = i - KEYS.len();
                (slot / 2, slot % 2)
            } else {
                (i / 4, i % 4 + columns - 4)
            };
            let r = Rect::new(
                keypad.x + col as f32 * (button_w + gap),
                keypad.y + row as f32 * (button_h + gap),
                button_w,
                button_h,
            );
            let mut key = base;
            key.label = match key.action {
                Action::Older => lang.text("Назад", "Back"),
                Action::Newer => lang.text(if button_w < 52.0 { "Далее" } else { "Вперёд" }, "Next"),
                Action::Activate("Копия") => lang.text("Копия", "Copy"),
                Action::Activate("⌫") => lang.text("Стер.", "Del"),
                _ => base.label,
            };
            let enabled = match key.action {
                Action::Older => self.state.has_older(),
                Action::Newer => self.state.has_newer(),
                Action::Activate("Копия") => !self.state.expression().is_empty(),
                Action::Activate(_) | Action::Shift => true,
            };
            if scientific_key { ui.p.push_opacity(0.4 + 0.6 * reveal); }
            let clicked = draw_key(ui, id2(scope, 100 + i as u64), r, &key, enabled);
            if scientific_key { ui.p.pop_opacity(); }
            if clicked {
                match key.action {
                    Action::Shift => self.shift = !self.shift,
                    Action::Older => self.state.recall(true),
                    Action::Newer => self.state.recall(false),
                    Action::Activate(action) => self.state.activate(action, &mut ui.clipboard),
                }
            }
        }
    }
}

/// A compact single selector keeps both angle modes accessible in small windows.
fn mode_bar(ui: &mut Ui, scope: u64, bar: Rect, mode: Mode, lang: Language) -> Mode {
    if bar.w < 300.0 {
        let modes = [Mode::Decimal, Mode::Degrees, Mode::Radians];
        let mut choice = modes.iter().position(|&m| m == mode).unwrap_or_default();
        ui.segmented(id2(scope, 40), bar, &["DEC", "DEG", "RAD"], &mut choice);
        return modes[choice];
    }
    let mut scientific = usize::from(mode != Mode::Decimal);
    let (tabs, options) = bar.split_left((bar.w - 98.0).min(252.0));
    let labels = [lang.text("Обычный", "Standard"), lang.text("Инженерный", "Scientific")];
    ui.segmented(id2(scope, 41), tabs, &labels, &mut scientific);
    if scientific == 0 {
        ui.p.text_in(options.inset_xy(6.0, 0.0), &text::LABEL_SM, lang.text(DESCRIPTION, "24 places"), ui.theme.ink_muted, 1.0);
        Mode::Decimal
    } else {
        let mut rad = usize::from(mode == Mode::Radians);
        ui.segmented(id2(scope, 42), options.split_right(92.0).1, &["DEG", "RAD"], &mut rad);
        if rad == 0 { Mode::Degrees } else { Mode::Radians }
    }
}

/// Draws right-aligned ASCII input, always keeping its newest characters.
fn draw_expression(ui: &mut Ui, expression: &str, rect: Rect, color: Color, primary: bool) {
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return;
    }
    let expression = if expression.is_empty() { "0" } else { expression };
    let mut style = text::MONO_SM;
    if primary {
        style.size = (rect.w / (0.61 * expression.len() as f32)).clamp(12.0, 25.0).min(rect.h * 0.82);
        style.line = rect.h;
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
        KeyStyle::Function => {
            let base = t.surface_sunken.mix(t.accent, 0.06 + 0.08 * hover + 0.12 * press);
            (base, base, t.accent_text, t.stroke_subtle, Color::TRANSPARENT)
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
    if enabled && matches!(key.style, KeyStyle::Primary) && rect.w >= 14.0 && rect.h >= 14.0 {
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
    let style = if rect.h < 19.0 {
        tokens::TextStyle { size: (rect.h - 3.0).clamp(8.0, 11.0), line: rect.h, ..text::LABEL_SM }
    } else if key.label.chars().count() == 1 && rect.h >= 26.0 {
        text::TITLE_SM
    } else if rect.h < 30.0 || rect.w < 58.0 || key.label.chars().count() > 2 {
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
                assert!(!state.display_in(Language::Russian).1 || action == "=", "unexpected error for {action}");
            }
        }
    }

    #[test]
    fn both_scientific_key_pages_produce_accepted_edits() {
        let mut state = State::default();
        let mut clipboard = Clipboard::default();
        state.set_mode(Mode::Degrees);
        for key in functions(false).into_iter().chain(functions(true)) {
            if let Action::Activate(token) = key.action {
                state.activate("C", &mut clipboard);
                state.activate(token, &mut clipboard);
                assert_eq!(state.expression(), token);
                assert!(!state.display_in(Language::English).1);
            }
        }
    }

    #[test]
    fn description_mentions_precision() {
        assert!(DESCRIPTION.contains("24"));
    }
}
