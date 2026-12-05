//! Built-in calculator window using the same engine as the native SDK package.

mod history;
mod state;

use self::state::State;
use super::AppCx;
use crate::geom::Rect;
use crate::gfx::Paint;
use crate::tokens::{radius, text};
use crate::ui::{ButtonKind, ButtonSize, id2};

const KEYS: [&str; 20] = [
    "C", "(", ")", "⌫", "7", "8", "9", "/", "4", "5", "6", "*",
    "1", "2", "3", "-", "0", "Копия", "=", "+",
];

/// Standard-mode desktop calculator. Arithmetic stays in `orbita_calc`.
#[derive(Default)]
pub struct CalculatorApp {
    state: State,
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
        self.ui_with_design(cx, body, true);
    }

    /// Renders the keypad; `clear_button: bool` controls the fixed Clear slot.
    /// Keyboard clearing still uses the normal calculator input path.
    /// For example, a layout without a Clear action passes `false`.
    pub(crate) fn ui_with_design(&mut self, cx: &mut AppCx, body: Rect, clear_button: bool) {
        let scope = cx.id("calculator");
        let ui = &mut cx.ui;
        if cx.focused && !ui.keys_taken && ui.popup.is_none() {
            self.state.keyboard(&ui.input, &mut ui.clipboard);
            ui.keys_taken = true;
        }

        let t = ui.theme;
        let content = body.inset(12.0);
        if content.w < 128.0 || content.h < 130.0 {
            return;
        }
        let show_history = content.w >= 240.0;
        let header_min = if show_history { 60.0 } else { 44.0 };
        let header = (content.h * 0.24).clamp(header_min, 88.0);
        let (display, keypad) = content.split_top(header + 8.0);
        let display = Rect::new(display.x, display.y, display.w, header);
        ui.p.rect(display, radius::MD, Paint::Solid(t.glass_fill_strong));
        let decimal_width = 30.0;
        let separator = Rect::new(display.x + 4.0, display.y + 3.0, 24.0, 20.0);
        if ui.button(id2(scope, 22), separator, ",", ButtonKind::Neutral, ButtonSize::Sm, None).clicked {
            self.state.activate(",", &mut ui.clipboard);
        }
        let history_width = if show_history {
            let allowed = [self.state.has_older(), self.state.has_newer()];
            for (i, (label, enabled)) in ["Пред.", "След."].into_iter().zip(allowed).enumerate() {
                let r = Rect::new(display.right() - 121.0 + i as f32 * 58.0,
                    display.y + 4.0, 54.0, 27.0);
                if enabled {
                    if ui.button(id2(scope, 20 + i as u64), r, label,
                        ButtonKind::Neutral, ButtonSize::Sm, None).clicked {
                        self.state.recall(i == 0);
                    }
                } else {
                    ui.p.text_in(r.inset(5.0), &text::LABEL_SM, label, t.ink_muted, 1.0);
                }
            }
            120.0
        } else { 0.0 };
        let expression = self.state.expression();
        // Keep the most recently typed characters visible; input is ASCII.
        let expression_width = display.w - 16.0 - history_width - decimal_width;
        let limit = (expression_width / 9.0).max(1.0) as usize;
        let tail = &expression[expression.len().saturating_sub(limit)..];
        ui.p.text_in(Rect::new(display.x + 8.0 + decimal_width, display.y + 4.0, expression_width, 18.0),
            &text::MONO_SM, if tail.is_empty() { "0" } else { tail }, t.ink_muted, 1.0);
        let (value, failed) = self.state.display();
        let result_width = display.w - 16.0;
        let mut style = if failed { text::LABEL_SM } else { text::TITLE_LG };
        const DIGIT_WIDTH_FACTOR: f32 = 0.68;
        const MIN_RESULT_SIZE: f32 = 8.0;
        if !failed && !value.is_empty() {
            style.size = style.size.min(
                (result_width / (value.len() as f32 * DIGIT_WIDTH_FACTOR)).max(MIN_RESULT_SIZE),
            );
            style.line = style.line.min(24.0);
        }
        // Values are ASCII. Narrow windows mark any shortened display with
        // an ellipsis; state and clipboard retain the complete decimal result.
        let min_width = MIN_RESULT_SIZE * DIGIT_WIDTH_FACTOR;
        let max_digits = (result_width / min_width).max(1.0) as usize;
        let abbreviated;
        let text_value = if !failed && value.len() > max_digits {
            abbreviated = alloc::format!("{}…", &value[..max_digits.saturating_sub(1)]);
            abbreviated.as_str()
        } else { value };
        ui.p.text_in(Rect::new(display.x + 8.0, display.bottom() - 28.0, result_width, 24.0),
            &style, text_value,
            if failed { t.danger } else { t.ink }, 1.0);

        let gap = 5.0;
        let w = (keypad.w - 3.0 * gap) / 4.0;
        let h = (keypad.h - 4.0 * gap) / 5.0;
        for (i, &key) in KEYS.iter().enumerate() {
            if key == "C" && !clear_button {
                continue;
            }
            let r = Rect::new(keypad.x + (i % 4) as f32 * (w + gap),
                keypad.y + (i / 4) as f32 * (h + gap), w, h);
            let kind = if key == "=" { ButtonKind::Primary } else { ButtonKind::Neutral };
            let size = if h < 38.0 || w < 64.0 { ButtonSize::Sm } else { ButtonSize::Md };
            let label = if key == "⌫" { "Стер." } else { key };
            if ui.button(id2(scope, i as u64), r, label, kind, size, None).clicked {
                self.state.activate(key, &mut ui.clipboard);
            }
        }
    }
}
