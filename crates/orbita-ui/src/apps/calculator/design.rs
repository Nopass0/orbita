//! The calculator can change layout while a result or draft is on screen.
use super::super::layout::{Document, Order, Style, Surface};
use crate::geom::Rect;
use alloc::string::String;
use orbita_abi::shell_actions as sdk;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Design {
    pub(super) tools: Order<4>,
    pub(super) memory: Order<5>,
    pub(super) standard: Order<24>,
    pub(super) science: Order<40>,
    pub(super) history: Order<4>,
    pub(in crate::apps) surface: Surface,
    pad: f32,
    touch_pad: f32,
    heading: f32,
    readout: f32,
    touch_readout: f32,
    memory_enabled: bool,
    memory_height: f32,
    radius: f32,
    gap: f32,
    touch_radius: f32,
    touch_gap: f32,
    digits: f32,
    touch_digits: f32,
    pub(super) tint: f32,
    pub(super) accent: bool,
    history_width: f32,
    pub(super) history_item: f32,
    inline: bool,
}

impl Design {
    pub(crate) fn parse(html: &str, css: &str) -> Result<Self, String> {
        let mut doc = Document::read(html)?;
        let mut s = Style::read(css)?;
        let standard = sdk::CALCULATOR_STANDARD;
        let science = sdk::CALCULATOR_SCIENCE;
        let result = Self {
            tools: doc.nav(
                "calculator-tools",
                sdk::CALCULATOR_TOOLS,
                &["mode", "angle", "history"],
            )?,
            memory: doc.nav(
                "calculator-memory",
                sdk::CALCULATOR_MEMORY,
                &["clear", "recall", "store"],
            )?,
            standard: doc.nav("calculator-standard", standard, &standard)?,
            science: doc.nav("calculator-science", science, &science)?,
            history: doc.nav("calculator-history", sdk::CALCULATOR_HISTORY, &["close"])?,
            surface: s.surface()?,
            pad: s.px("--padding", 4, 22)?,
            touch_pad: s.px("--phone-padding", 4, 24)?,
            heading: s.px("--heading", 30, 52)?,
            readout: s.px("--readout-size", 24, 64)?,
            touch_readout: s.px("--phone-readout-size", 34, 86)?,
            memory_enabled: s.choice("--memory", &["show", "hide"])? == 0,
            memory_height: s.px("--memory-height", 26, 48)?,
            radius: s.px("--key-radius", 0, 60)?,
            gap: s.px("--key-gap", 2, 14)?,
            touch_radius: s.px("--phone-key-radius", 0, 60)?,
            touch_gap: s.px("--phone-key-gap", 2, 16)?,
            digits: s.px("--digit-size", 15, 30)?,
            touch_digits: s.px("--phone-digit-size", 17, 38)?,
            tint: s.percent("--operator-fill", 0, 40)?,
            accent: s.choice("--phone-operators", &["accent", "neutral"])? == 0,
            history_width: s.px("--history-width", 220, 400)?,
            history_item: s.px("--history-item", 58, 92)?,
            inline: s.choice("--history-pane", &["auto", "manual"])? == 0,
        };
        doc.end()?;
        s.end()?;
        Ok(result)
    }

    pub(super) fn layout(
        self,
        body: Rect,
        phone: bool,
        science: bool,
        open: Option<bool>,
    ) -> Layout {
        let pad = if phone { self.touch_pad } else { self.pad };
        let frame = body.inset(pad.min(body.h * 0.035).min(body.w * 0.055));
        let wide = !phone && frame.w >= self.history_width + 352.;
        let show = open.unwrap_or(self.inline && wide);
        let (main, history) = if wide && show {
            let (left, right) = frame.split_right(self.history_width);
            (left, Some(right))
        } else {
            (frame, None)
        };
        let heading = if phone {
            self.heading.max(44.)
        } else {
            self.heading
        };
        let (top, rest) = main.split_top(heading.min(main.h * 0.19));
        let height = if self.memory_enabled && main.h >= if phone && science { 570. } else { 322. }
        {
            if phone {
                self.memory_height.max(44.)
            } else {
                self.memory_height
            }
        } else {
            0.
        };
        let cols = if science { 5 } else { 4 };
        let rows = if science { 8 } else { 6 };
        let desired = if phone {
            self.touch_readout
        } else {
            self.readout
        };
        let available = (rest.h - height).max(1.);
        let display = (available * if phone { 0.28 } else { 0.23 })
            .max(desired * 1.65)
            .min((available - rows as f32 * if phone { 50. } else { 38. }).max(available * 0.18));
        let (display, keys) = rest.split_top(display);
        let (memory, keys) = keys.split_top(height);
        let gap = if phone { self.touch_gap } else { self.gap };
        let gap = gap
            .min(keys.w / cols as f32 * 0.17)
            .min(keys.h / rows as f32 * 0.18);
        let gap = if phone {
            gap.min(((keys.h - rows as f32 * 44.) / (rows - 1) as f32).max(2.))
        } else {
            gap
        };
        let key_w = (keys.w + gap) / cols as f32 - gap;
        let key_h = (keys.h + gap) / rows as f32 - gap;
        // Taller screens reserve extra space above the readout. This keeps
        // frequent actions within a thumb's reach in portrait orientation.
        let key_h = key_h.min(key_w * if phone { 1.04 } else { 1.35 });
        let excess = (keys.h - (key_h + gap) * rows as f32 + gap).max(0.);
        let keys_y = keys.y + excess;
        Layout {
            top,
            display: Rect::new(display.x, display.y, display.w, display.h + excess),
            memory: Rect::new(memory.x, memory.y + excess, memory.w, memory.h),
            history: history.or(if show { Some(rest) } else { None }),
            overlay: show && !wide,
            readout: desired,
            keypad: Keys {
                cols,
                x: keys.x,
                y: keys_y,
                w: key_w,
                h: key_h,
                gap,
                radius: (if phone {
                    self.touch_radius
                } else {
                    self.radius
                })
                .min(key_w.min(key_h) * 0.5),
                digits: if phone {
                    self.touch_digits
                } else {
                    self.digits
                },
            },
        }
    }
}

pub(super) struct Layout {
    pub top: Rect,
    pub display: Rect,
    pub memory: Rect,
    pub history: Option<Rect>,
    pub overlay: bool,
    pub readout: f32,
    pub keypad: Keys,
}

#[derive(Clone, Copy)]
pub(super) struct Keys {
    cols: usize,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    gap: f32,
    pub radius: f32,
    pub digits: f32,
}

impl Keys {
    pub fn cell(self, n: usize) -> Rect {
        let x = self.x + (n % self.cols) as f32 * (self.w + self.gap);
        let y = self.y + (n / self.cols) as f32 * (self.h + self.gap);
        Rect::new(x, y, self.w, self.h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const HTML: &str = include_str!("../../../../../assets/apps/calculator/v1/layout.html");
    const CSS: &str = include_str!("../../../../../assets/apps/calculator/v1/style.css");

    #[test]
    fn live_profiles_validate_complete_keypads_and_preserve_identity() {
        let d = Design::parse(HTML, CSS).unwrap();
        assert_eq!(d.standard.iter().len(), 24);
        assert_eq!(d.science.iter().len(), 40);
        for bad in ["erase", "run", "native", "-1", "store"] {
            assert!(Design::parse(&HTML.replacen("equals", bad, 1), CSS).is_err());
        }
        let moved = HTML
            .replacen("action=\"1\"", "action=\"tmp\"", 1)
            .replacen("\"2\"", "\"1\"", 1)
            .replace("\"tmp\"", "\"2\"");
        let custom = Design::parse(&moved, &CSS.replace("7px", "8px")).unwrap();
        assert_eq!(custom.standard.iter().nth(16), Some(17));
        assert!(Design::parse(HTML, &CSS.replace("44px", "444px")).is_err());
    }

    #[test]
    fn phone_dimensions_and_manual_history_do_not_overlap() {
        let d = Design::parse(HTML, CSS).unwrap();
        for (w, h) in [
            (320., 550.),
            (360., 680.),
            (412., 800.),
            (600., 923.),
            (1280., 558.),
        ] {
            for pro in [true, false] {
                let b = Rect::new(27., 54., w, h);
                let l = d.layout(b, w < 700., pro, None);
                assert_eq!(l.history.is_some(), w >= 700.);
                assert_eq!(d.layout(b, w < 700., pro, Some(true)).overlay, w < 700.);
                assert!(l.display.bottom() <= l.memory.y + 0.01);
                let end = l.keypad.cell(if pro { 39 } else { 23 });
                assert!(end.right() < b.right() && end.bottom() < b.bottom());
                assert!(l.keypad.cell(0).y >= l.memory.bottom() - 0.01);
                if w <= 600. {
                    assert!(end.w >= 44. && end.h >= 43., "{end:?}");
                }
            }
        }
    }
}
