//! Long presses and foreground messages stay entirely in this Activity.
//! The guest may supply text and inert foreground colors only inside its
//! own message row. The trusted caption and behavior stay in Orbita.
use super::*;
use crate::ui::Resp;
use orbita_apk::Toast;

#[derive(Default)]
pub(in crate::apps::packages::android) struct Feedback {
    held: Option<(u64, Vec2, f64)>,
    message: Option<(Toast, Option<f64>)>,
}

impl Feedback {
    pub(in crate::apps::packages::android) fn completed(toast: Toast) -> Self {
        Self {
            held: None,
            message: Some((toast, None)),
        }
    }

    pub(super) fn alert(&mut self, text: String, now: f64) {
        self.message = Some((
            Toast {
                text,
                long: true,
                colors: Vec::new(),
            },
            Some(now),
        ));
    }

    pub fn begin(&mut self, cx: &mut AppCx, app: &mut Activity) {
        if !cx.focused
            || cx.ui.panning()
            || cx.ui.input.wheel.y != 0.
            || self.held.is_some_and(|(key, origin, at)| {
                cx.ui.active != Some(key)
                    || origin.sub(cx.ui.mouse).length() > 8.
                    || cx.ui.left_released()
                    || cx.ui.now < at
            })
        {
            self.held = None;
        }
        if let Some(toast) = app.take_toast() {
            self.message = Some((toast, Some(cx.ui.now)));
        }
    }

    /// Return true exactly once per press. The listener's boolean result
    /// determines whether release may additionally generate a normal click.
    pub fn long_press(&mut self, cx: &mut AppCx, key: u64, hit: Resp, row: Rect) -> bool {
        if !cx.focused || cx.ui.panning() {
            return false;
        }
        if hit.pressed {
            self.held = Some((key, cx.ui.mouse, cx.ui.now));
        }
        let Some((_, _, at)) = self.held.filter(|(k, _, _)| *k == key) else {
            return false;
        };
        if !hit.hovered || !hit.down {
            self.held = None;
            return false;
        }
        let delay = cx.ui.views.packages.hold_seconds;
        let elapsed = cx.ui.now - at;
        if elapsed >= delay {
            self.held = None;
            return true;
        }
        cx.ui.anims.mark_active();
        if cx.ui.look.animations {
            let fraction = (elapsed / delay) as f32;
            let width = row.w.min(74.);
            let bar = Rect::new(row.center().x - width * 0.5, row.bottom() - 4., width, 3.);
            cx.ui
                .p
                .rect(bar, 1.5, Paint::Solid(cx.ui.theme.accent.fade(0.14)));
            let fill = bar.center_box(width * fraction, bar.h);
            cx.ui.p.rect(fill, 1.5, Paint::Solid(cx.ui.theme.accent));
        }
        false
    }

    fn timing(&mut self, now: f64, focused: bool) -> Option<(f64, f64)> {
        // Launch and signature checks can be slow. Count the final message
        // from its first foreground frame, never from the old Open tap.
        let (toast, started) = self.message.as_mut()?;
        let duration = if toast.long { 3.5 } else { 2.0 };
        let elapsed = now - *started.get_or_insert(now);
        if !focused || !(0.0..duration).contains(&elapsed) {
            self.message = None;
            return None;
        }
        Some((elapsed, duration))
    }

    pub fn layout(&mut self, cx: &mut AppCx, area: Rect) -> Option<(Rect, f32)> {
        let (elapsed, duration) = self.timing(cx.ui.now, cx.focused)?;
        cx.ui.anims.mark_active();
        let settings = cx.ui.views.packages;
        let x = if cx.ui.look.animations {
            (elapsed.min(duration - elapsed) as f32 / settings.duration).clamp(0., 1.)
        } else {
            1.
        };
        let t = 1. - (1. - x) * (1. - x) * (1. - x);
        let width = (area.w - 26.).clamp(1., 344.);
        let h = settings.toast_height;
        let y = area.bottom() - h - 8. + (1. - t) * settings.distance;
        Some((Rect::new(area.center().x - width * 0.5, y, width, h), t))
    }

    pub fn draw(&self, cx: &mut AppCx, bounds: Rect, opacity: f32) {
        let Some((message, _)) = &self.message else {
            return;
        };
        let t = cx.ui.theme;
        let radius = cx.ui.views.packages.radius.min(bounds.h * 0.43);
        let caption = cx
            .settings
            .language
            .text("Только в приложении", "Inside this app only");
        let w = (bounds.w - 24.).max(1.);
        let title = cx.ui.p.ellipsize(&text::LABEL_13, caption, w);
        let label = cx.ui.p.ellipsize(&text::BODY_MD, &message.text, w);
        cx.ui.p.push_opacity(opacity);
        cx.ui.p.rect(bounds, radius, Paint::Solid(t.stroke_strong));
        cx.ui.p.rect(
            bounds.inset(1.),
            radius - 1.,
            Paint::Solid(t.surface_raised),
        );
        let row = bounds.h * 0.4;
        let mut y = bounds.center().y - row;
        for line in cx.ui.views.packages.message.iter() {
            let rect = Rect::new(bounds.x, y, bounds.w, row);
            if line == 0 {
                cx.ui
                    .p
                    .text_in(rect, &text::LABEL_13, &title, t.accent_text, 0.5);
            } else if message.colors.is_empty() {
                cx.ui.p.text_in(rect, &text::BODY_MD, &label, t.ink, 0.5);
            } else {
                let style = &text::BODY_MD;
                let painter = &mut cx.ui.p;
                let mut x = rect.center().x - painter.measure(style, &label) * 0.5;
                let top = rect.center().y - style.line * 0.5;
                painter.push_clip(rect, 0.);
                runs(message, &label, t.ink, |part, ink| {
                    x += painter.text(Vec2::new(x, top), style, part, ink);
                });
                painter.pop_clip();
            }
            y += row;
        }
        cx.ui.p.pop_opacity();
    }

    #[cfg(all(test, feature = "system"))]
    pub(in crate::apps::packages::android) fn message(&self) -> Option<&str> {
        self.message.as_ref().map(|(t, _)| t.text.as_str())
    }
}

// Paint at most two boundaries per annotation. The ellipsis belongs to
// the shell and never inherits color from hidden characters.
fn runs<'a>(message: &Toast, label: &'a str, default: Color, mut draw: impl FnMut(&'a str, Color)) {
    let visible = if label == message.text {
        label
    } else {
        label
            .strip_suffix('…')
            .filter(|s| message.text.starts_with(s))
            .unwrap_or("")
    };
    let mut first = 0;
    let mut current = default;
    for (at, _) in label.char_indices() {
        let color = message
            .colors
            .iter()
            .rev()
            .find(|span| at < visible.len() && (span.start..span.end).contains(&at))
            .map_or(default, |span| Color::hex(span.argb.rotate_left(8)));
        if color != current {
            if at > first {
                draw(&label[first..at], current);
            }
            first = at;
            current = color;
        }
    }
    if first < label.len() {
        draw(&label[first..], current);
    }
}

#[test]
fn completed_launcher_message_expires_and_never_returns_after_focus_loss() {
    let new = |long| {
        Feedback::completed(Toast {
            text: "Ready".into(),
            long,
            colors: Vec::new(),
        })
    };
    for (long, duration) in [(false, 2.), (true, 3.5)] {
        let mut feedback = new(long);
        assert_eq!(feedback.timing(33., true), Some((0., duration)));
        assert_eq!(feedback.timing(34., true), Some((1., duration)));
        assert!(feedback.timing(33. + duration, true).is_none());
        assert!(feedback.timing(40., true).is_none());
        let mut feedback = new(long);
        assert!(feedback.timing(1., true).is_some());
        assert!(feedback.timing(1.2, false).is_none());
        assert!(feedback.timing(1.3, true).is_none());
        let mut feedback = new(long);
        assert!(feedback.timing(1., false).is_none());
        assert!(feedback.timing(1.2, true).is_none());
    }
}

#[test]
fn apk_toast_colors_preserve_utf8_overlap_alpha_and_ellipsis() {
    use orbita_apk::Foreground;
    let message = Toast {
        text: "A🌍 Дом".into(),
        long: false,
        colors: alloc::vec![
            Foreground {
                start: 1,
                end: 12,
                argb: 0xff4080c0
            },
            Foreground {
                start: 6,
                end: 8,
                argb: 0x80ff0000
            },
        ],
    };
    let mut output = Vec::new();
    runs(&message, "A🌍 Д…", Color::WHITE, |text, color| {
        output.push((text, color))
    });
    assert_eq!(
        output,
        [
            ("A", Color::WHITE),
            ("🌍 ", Color::hex(0x4080c0ff)),
            ("Д", Color::hex(0xff000080)),
            ("…", Color::WHITE)
        ]
    );
}
