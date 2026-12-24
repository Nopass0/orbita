//! SDK names are resolved to fixed local actions. No user-provided expression
//! or executable string can be attached to a button.
use super::{CalculatorApp, Design, design::Keys, *};
use crate::ui::id;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Digit,
    Op,
    Equal,
    Function,
    Toggle,
    Utility,
}

#[derive(Clone, Copy)]
struct Button {
    label: &'static str,
    token: &'static str,
    kind: Kind,
}

fn button(name: &'static str, second: bool, hyp: bool, lang: Language) -> Button {
    use Kind::*;
    let (label, token, kind) = match name {
        "plus" => ("+", "+", Op),
        "minus" => ("−", "-", Op),
        "divide" => ("÷", "/", Op),
        "multiply" => ("×", "*", Op),
        "equals" => ("=", "=", Equal),
        "clear" => ("C", "C", Utility),
        "erase" => ("", "⌫", Utility),
        "entry" => ("CE", "ce", Utility),
        "decimal" => (lang.text(",", "."), lang.text(",", "."), Digit),
        "sign" => ("±", "sign", Digit),
        "percent" => ("%", "%", Utility),
        "second" => (
            if second { "1st" } else { "2nd" },
            "second",
            if second { Toggle } else { Function },
        ),
        "hyperbolic" => ("hyp", "hyperbolic", if hyp { Toggle } else { Function }),
        "pi" => ("π", "pi", Function),
        "open" => ("(", "(", Function),
        "close" => (")", ")", Function),
        "factorial" => ("x!", "!", Function),
        "power" => ("xʸ", "^", Function),
        "square" if second => ("x³", "cube", Function),
        "square" => ("x²", "sqr", Function),
        "root" if second => ("³√x", "cbrt", Function),
        "root" => ("√x", "sqrt", Function),
        "inverse" if second => ("ceil", "ceil", Function),
        "inverse" => ("1/x", "inv", Function),
        "exp" if second => ("floor", "floor", Function),
        "exp" => ("exp", "exp", Function),
        "ten" if second => ("2ˣ", "two", Function),
        "ten" => ("10ˣ", "ten", Function),
        "abs" if second => ("round", "round", Function),
        "abs" => ("|x|", "abs", Function),
        "log" if second => ("log₂", "lb", Function),
        "ln" if second => ("eˣ", "exp", Function),
        "sin" | "cos" | "tan" => {
            let token = match (name, second, hyp) {
                ("sin", true, true) => "asinh",
                ("cos", true, true) => "acosh",
                (_, true, true) => "atanh",
                ("sin", false, true) => "sinh",
                ("cos", false, true) => "cosh",
                (_, false, true) => "tanh",
                ("sin", true, false) => "asin",
                ("cos", true, false) => "acos",
                (_, true, false) => "atan",
                _ => name,
            };
            (token, token, Function)
        }
        "e" | "log" | "ln" => (name, name, Function),
        "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" => (name, name, Digit),
        _ => unreachable!("unknown calculator SDK binding"),
    };
    Button { label, token, kind }
}

impl CalculatorApp {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn key(
        &mut self,
        ui: &mut Ui,
        scope: u64,
        keys: Keys,
        pos: usize,
        name: &'static str,
        lang: Language,
        d: Design,
    ) {
        let id = id2(scope, id(name));
        let pro = self.state.mode() != Mode::Decimal;
        let key = button(name, pro && self.second, pro && self.hyperbolic, lang);
        let rect = keys.cell(pos).snap();
        let resp = ui.interact(id, rect);
        if resp.hovered {
            ui.cursor = CursorKind::Hand;
            if !ui.touch {
                let tip = match name {
                    "entry" => lang.text("Сбросить ввод", "Clear entry"),
                    "erase" => lang.text("Стереть символ", "Backspace"),
                    "second" => lang.text("Дополнительные функции", "Second functions"),
                    "hyperbolic" => lang.text("Гиперболические функции", "Hyperbolic functions"),
                    "inverse" if !self.second => lang.text("Обратное число", "Reciprocal"),
                    "power" => lang.text("Возвести в степень", "Raise to a power"),
                    _ => "",
                };
                if !tip.is_empty() {
                    ui.show_tooltip(tip, rect);
                }
            }
        }
        let h = ui.hover_t(id, resp.hovered);
        let press = ui.anim(
            id2(id, 1),
            if resp.hovered && resp.down { 1. } else { 0. },
            0.10,
            Ease::Out,
        );
        let t = ui.theme;
        let base = d.surface.color(t);
        let accent = matches!(key.kind, Kind::Equal | Kind::Toggle)
            || ui.touch && d.accent && key.kind == Kind::Op;
        let (bg, color) = if accent {
            (
                t.accent.mix(t.accent_hover, h).mix(t.accent_pressed, press),
                t.on_accent,
            )
        } else {
            let digit = key.kind == Kind::Digit;
            let mut near = base.mix(Color::WHITE, if digit { 0.104 } else { 0.054 });
            // Match the same continuous light/dark ramp as the sheet itself.
            let step = ((base.r - 0.22) / 0.62).clamp(0., 1.);
            let light = if digit {
                Color::WHITE
            } else {
                base.mix(Color::WHITE, 0.42)
            };
            near = near.mix(light, step);
            if ui.touch && key.kind == Kind::Utility {
                near = near.mix(t.ink, 0.105);
            }
            if key.kind == Kind::Op {
                near = near.mix(t.accent, d.tint);
            }
            (
                near.mix(t.ink, h * 0.055).mix(t.accent, 0.20 * press),
                t.ink,
            )
        };
        let radius = keys.radius.min(rect.w.min(rect.h) * 0.5);
        ui.p.push_transform(rect.center(), 1. - 0.048 * press, Vec2::new(0., press));
        if ui.touch {
            ui.p.rect(rect, radius, Paint::Solid(bg));
        } else {
            let stroke = Color::BLACK.with_alpha(0.075 + 0.12 * press);
            ui.p.rect_ex(rect, radius.into(), Paint::Solid(bg), 1., stroke);
        }
        if name == "erase" {
            backspace(ui, rect, color);
        } else {
            let digit = match key.kind {
                Kind::Op | Kind::Equal => 1.18,
                Kind::Digit => 1.,
                _ => {
                    if ui.touch {
                        0.73
                    } else {
                        0.78
                    }
                }
            };
            let mut size = (keys.digits * digit).min(rect.h * 0.59).min(rect.w * 0.48);
            let mut style = if matches!(key.label, "π" | "√x" | "³√x" | "log₂") {
                text::MONO_SM
            } else if ui.touch {
                text::LABEL_MD
            } else {
                text::BODY_LG
            };
            // Exponents are typeset separately because the main UI font
            // intentionally ships without modifier x/y or superscript y.
            let suffix = key
                .label
                .strip_suffix('ˣ')
                .map(|base| (base, "x"))
                .or_else(|| key.label.strip_suffix('ʸ').map(|base| (base, "y")));
            let label = suffix.map_or(key.label, |p| p.0);
            style.size = size;
            let width =
                ui.p.measure(&style, label) + if suffix.is_some() { size * 0.39 } else { 0. };
            if width > rect.w - 8. {
                size *= (rect.w - 8.).max(2.) / width;
            }
            style.size = size.max(7.);
            style.line = style.size * 1.25;
            if let Some((base, power)) = suffix {
                let width = ui.p.measure(&style, base);
                let m = rect.center_box(width + size * 0.4, rect.h);
                let (a, b) = m.split_left(width);
                ui.p.text_in(a, &style, base, color, 0.5);
                let small = TextStyle {
                    size: size * 0.64,
                    line: size,
                    ..style
                };
                ui.p.text_in(
                    b.translate(Vec2::new(0., -size * 0.32)),
                    &small,
                    power,
                    color,
                    0.5,
                );
            } else {
                ui.p.text_in(rect, &style, key.label, color, 0.5);
            }
        }
        ui.p.pop_transform();
        if resp.clicked {
            match key.token {
                "second" => self.second = !self.second,
                "hyperbolic" => self.hyperbolic = !self.hyperbolic,
                token => self.state.activate(token, &mut ui.clipboard),
            }
        }
    }
}

fn backspace(ui: &mut Ui, r: Rect, c: Color) {
    let s = (r.h * 0.47)
        .min(if ui.touch { 25. } else { 20. })
        .min(r.w * 0.54);
    let p = r.center();
    let point = |x: f32, y: f32| Vec2::new(p.x + x * s, p.y + y * s);
    let mut stroke = |path: &[Vec2]| {
        ui.p.polyline(path, false, (s * 0.068).max(1.1), 0.8, Paint::Solid(c), r)
    };
    stroke(&[
        point(-0.51, 0.),
        point(-0.19, -0.34),
        point(0.41, -0.34),
        point(0.5, -0.26),
        point(0.5, 0.26),
        point(0.41, 0.34),
        point(-0.19, 0.34),
        point(-0.51, 0.),
    ]);
    stroke(&[point(-0.06, -0.15), point(0.24, 0.15)]);
    stroke(&[point(0.24, -0.15), point(-0.06, 0.15)]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::Clipboard;
    #[test]
    fn registered_keys_work_on_all_four_science_layers_and_both_locales() {
        for lang in [Language::Russian, Language::English] {
            for pro in [false, true] {
                let actions: &[&str] = if pro {
                    &sdk::CALCULATOR_SCIENCE
                } else {
                    &sdk::CALCULATOR_STANDARD
                };
                for second in [false, true] {
                    for hyp in [false, true] {
                        for &action in actions {
                            let key = button(action, pro && second, hyp, lang);
                            let mut state = State::default();
                            let mut clipboard = Clipboard::default();
                            if pro {
                                state.set_mode(Mode::Degrees);
                            }
                            if matches!(key.token, "second" | "hyperbolic" | "=") {
                                continue;
                            }
                            state.activate(key.token, &mut clipboard);
                            assert!(!state.display_in(lang).1, "{}", key.token);
                        }
                    }
                }
            }
        }
    }
}
