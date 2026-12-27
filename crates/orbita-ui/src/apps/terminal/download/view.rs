//! Values use the transport's wire bytes. Unknown length has no invented
//! percentage; the small progress segment is static with motion disabled.
use super::*;
use crate::{anim::Ease, icons::Icon, tokens::motion, ui::id2};

fn size(bytes: usize, lang: Language) -> String {
    let (divisor, unit) = if bytes >= 1 << 20 {
        (1 << 20, lang.text("МиБ", "MiB"))
    } else if bytes >= 1 << 10 {
        (1 << 10, lang.text("КиБ", "KiB"))
    } else {
        return format!("{bytes} {}", lang.text("Б", "B"));
    };
    let tenths = bytes.saturating_mul(10) / divisor;
    format!("{}.{} {unit}", tenths / 10, tenths % 10)
}

impl Transfer {
    pub(in crate::apps::terminal) fn fraction(&self) -> Option<f32> {
        self.total
            .filter(|n| *n != 0)
            .map(|n| (self.received as f32 / n as f32).clamp(0., 1.))
    }
    fn detail(&self, now: f64, lang: Language) -> String {
        let mut label = match self.total {
            Some(total) if total > 0 => {
                format!("{} / {}", size(self.received, lang), size(total, lang))
            }
            _ if self.received == 0 => lang.text("Подключение…", "Connecting…").into(),
            _ => size(self.received, lang),
        };
        if self.path.is_none() {
            if let Some(rate) = self.rate {
                label.push_str("   ·   ");
                label.push_str(&Self::speed(rate, lang));
            }
            return label;
        }
        if let Some(elapsed) = self
            .since
            .map(|start| now - start)
            .filter(|dt| dt.is_finite() && *dt > 0.25)
            && self.received > 0
        {
            let rate = (self.received as f64 / elapsed) as usize;
            label.push_str(&format!(
                "   ·   {}/{}",
                size(rate, lang),
                lang.text("с", "s")
            ));
        }
        label
    }
}

impl Session {
    pub(in crate::apps::terminal) fn download_bar(&mut self, cx: &mut AppCx, area: Rect) -> Rect {
        let Some(job) = self.download.as_ref() else {
            return area;
        };
        if area.h < 105. || area.w < 135. {
            return area;
        }
        let design = cx.ui.views.terminal;
        let height = if cx.ui.touch {
            design.phone_download_height
        } else {
            design.download_height
        };
        let (rest, row) = area.split_bottom(height.min(area.h - 48.));
        let key = id2(cx.id("terminal-download"), job.ticket);
        let theme = cx.ui.theme;
        let lang = cx.settings.language;
        let (line, track) = row.split_bottom(4.);
        let (body, close) = line.split_right(46.);
        let (icon, labels) = body.split_left(if body.w > 170. { 42. } else { 8. });
        let (name, detail) = labels.split_top(labels.h * 0.53);
        cx.ui
            .p
            .rect(row, 0., Paint::Solid(theme.accent.fade(0.065)));
        let frac = job.fraction();
        if icon.w > 20. {
            if frac.is_none() {
                cx.ui.activity(icon.center_box(17., 17.), theme.accent_text);
            } else {
                cx.ui.icon(
                    Icon::IDownload,
                    icon.center_box(18., 18.),
                    theme.accent_text,
                );
            }
        }
        let name = if let Some(percent) = frac.filter(|_| name.w > 90.) {
            let (title, slot) = name.split_right(51.);
            let value = ((percent * 100.) as usize).min(99);
            cx.ui.p.text_in(
                slot,
                &text::LABEL_13,
                &format!("{value}%"),
                theme.accent_text,
                1.,
            );
            title
        } else {
            name
        };
        let title = job.title(lang);
        let clipped = cx.ui.p.ellipsize(&text::LABEL_13, title, name.w);
        cx.ui
            .p
            .text_in(name, &text::LABEL_13, &clipped, theme.ink, 0.);
        let stats = job.detail(cx.ui.now, lang);
        let clipped = cx.ui.p.ellipsize(&text::LABEL_SM, &stats, detail.w);
        cx.ui
            .p
            .text_in(detail, &text::LABEL_SM, &clipped, theme.ink_muted, 0.);
        cx.ui.p.rect(track, 0., Paint::Solid(theme.stroke_default));
        let (x, width) = if let Some(progress) = frac {
            (
                0.,
                cx.ui.anim(id2(key, 0), progress, motion::BASE, Ease::Out),
            )
        } else {
            let pos = if cx.ui.look.animations {
                0.5 + 0.5 * math::sin((cx.ui.now % 2.) as f32 * core::f32::consts::PI)
            } else {
                0.5
            };
            (pos * 0.73, 0.27)
        };
        cx.ui.p.rect(
            Rect::new(track.x + track.w * x, track.y, track.w * width, track.h),
            2.,
            Paint::Solid(theme.accent_line),
        );
        let shortcut = cx.focused
            && !cx.ui.keys_taken
            && cx.ui.popup.is_none()
            && !self.find.open
            && self.search.is_none()
            && self.installing.is_none()
            && self.program.is_none()
            && self.input.anchor == self.input.cursor
            && self.output_selection.and_then(|s| s.range()).is_none()
            && cx.ui.input.keys.iter().any(|k| {
                k.down
                    && k.key == Key::Char('c')
                    && k.mods.ctrl
                    && !k.mods.shift
                    && !k.mods.alt
                    && !k.mods.logo
            });
        if tabs::button(
            cx,
            id2(key, 1),
            close.inset(3.),
            Icon::IClose,
            if job.path.is_some() {
                lang.text("Отменить загрузку", "Cancel download")
            } else {
                lang.text("Отменить замер", "Cancel measurement")
            },
        ) || shortcut
        {
            self.cancel_download(cx.sys);
            cx.ui.keys_taken = true;
        }
        rest
    }
}

#[test]
fn download_units_do_not_mix_locales_or_overflow() {
    assert_eq!(size(1536, Language::English), "1.5 KiB");
    assert_eq!(size(1 << 20, Language::Russian), "1.0 МиБ");
    assert_eq!(size(56, Language::Russian), "56 Б");
    assert!(!size(usize::MAX, Language::English).is_empty());
}
