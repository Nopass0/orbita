//! Local time and calendar drawn from one RTC sample. No ticking tasks
//! while another app is focused. Never invent a date for an absent RTC.
use super::*;
use crate::system::WallClock;
use core::f32::consts::TAU;

fn valid(c: WallClock) -> bool {
    (1..=12).contains(&c.month)
        && (1..=chrome::month_days(c.year, c.month)).contains(&c.day)
        && c.weekday < 7
        && c.hour < 24
        && c.minute < 60
}

fn minute_angle(c: WallClock) -> (f32, f32, f32) {
    let seconds = f32::from(c.second.min(59)) / 60.;
    let minutes = (f32::from(c.minute) + seconds) / 60.;
    let hours = (f32::from(c.hour % 12) + minutes) / 12.;
    (hours * TAU, minutes * TAU, seconds * TAU)
}

fn size(style: tokens::TextStyle, n: f32) -> tokens::TextStyle {
    tokens::TextStyle {
        size: n,
        line: n * 1.15,
        tracking: -0.02 * n,
        ..style
    }
}

/// On a high-contrast photo, keep small calendar figures separated from
/// the image. Use the tile's final rectangle, not its animated clip or the
/// touch point. No allocation, extra blur, or GPU readback per frame.
fn legible_plate_opacity(alpha: f32, tint: f32, samples: (u8, u8), strength: f32) -> f32 {
    let (mean, span) = samples;
    let distance = (tint - f32::from(mean) / 255.).abs();
    let busy = (f32::from(span) / 255. - 0.18).max(0.);
    let boost = ((distance - 0.40).max(0.) * 0.94 + busy * 0.42).min(0.65);
    alpha + (1. - alpha) * strength * boost
}

fn dial(ui: &mut Ui, r: Rect, c: WallClock) {
    let t = ui.theme;
    let radius = r.w.min(r.h) * 0.465;
    let center = r.center();
    let point = |a: f32, k: f32| {
        Vec2::new(
            center.x + libm::sinf(a) * radius * k,
            center.y - libm::cosf(a) * radius * k,
        )
    };
    let label = size(text::TITLE_SM, (radius * 0.21).clamp(10., 21.));
    let tick = t.ink.fade(0.50);
    for i in 0..60 {
        let angle = TAU * i as f32 / 60.;
        let major = i % 5 == 0;
        let k = if major { 0.87 } else { 0.93 };
        let ink = if major { t.ink } else { tick };
        let width = if major { 1.9 } else { 1. };
        ui.p.polyline(
            &[point(angle, k), point(angle, 0.97)],
            false,
            width,
            0.,
            Paint::Solid(ink),
            r,
        );
        if major {
            const NUMERALS: [&str; 12] = ["12", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11"];
            let v = point(angle, 0.71);
            ui.p.text_in(
                Rect::new(
                    v.x - radius * 0.2,
                    v.y - label.line / 2.,
                    radius * 0.4,
                    label.line,
                ),
                &label,
                NUMERALS[i / 5],
                t.ink,
                0.5,
            );
        }
    }
    let (hour, minute, second) = minute_angle(c);
    let highlight = Color::rgb_hex(0xff762a);
    for (angle, end, tail, width, color) in [
        (hour, 0.48, 0.06, 0.066, t.ink),
        (minute, 0.81, 0.06, 0.044, t.ink),
        (second, 0.90, 0.20, 0.021, highlight),
    ] {
        ui.p.polyline(
            &[point(angle, -tail), point(angle, end)],
            false,
            (radius * width).max(1.3),
            0.,
            Paint::Solid(color),
            r,
        );
    }
    ui.p.rect(r.center_box(8., 8.), 4., Paint::Solid(highlight));
    ui.p.rect(r.center_box(3., 3.), 1.5, Paint::Solid(t.surface_base));
}

fn first_day(c: WallClock) -> usize {
    (i32::from(c.weekday) + 1 - i32::from(c.day)).rem_euclid(7) as usize
}

fn month(ui: &mut Ui, r: Rect, lang: Language, c: WallClock) {
    let t = ui.theme;
    let english = lang == Language::English;
    let names = if english {
        [
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ]
    } else {
        [
            "Январь",
            "Февраль",
            "Март",
            "Апрель",
            "Май",
            "Июнь",
            "Июль",
            "Август",
            "Сентябрь",
            "Октябрь",
            "Ноябрь",
            "Декабрь",
        ]
    };
    let days = if english {
        ["M", "T", "W", "T", "F", "S", "S"]
    } else {
        ["П", "В", "С", "Ч", "П", "С", "В"]
    };
    let first = first_day(c);
    let length = usize::from(chrome::month_days(c.year, c.month));
    let rows = (first + length).div_ceil(7);
    let inside = r.inset(r.w.min(r.h) * 0.075);
    let (heading, calendar) = inside.split_top(inside.h * 0.18);
    let cw = calendar.w / 7.;
    let ch = calendar.h / (rows as f32 + 1.);
    let cell = |i: usize| {
        Rect::new(
            calendar.x + (i % 7) as f32 * cw,
            calendar.y + (i / 7) as f32 * ch,
            cw,
            ch,
        )
    };
    let red = if t.mode == ThemeMode::Light {
        Color::rgb_hex(0xd62337)
    } else {
        Color::rgb_hex(0xff6967)
    };
    let title = size(text::TITLE_MD, (heading.h * 0.67).clamp(12., 20.));
    let label = size(text::TITLE_SM, (cw.min(ch) * 0.68).clamp(9., 15.));
    let small = size(text::LABEL_MD, (label.size * 0.8).max(8.));
    ui.p.text_in(
        heading.inset_xy(cw * 0.20, 0.),
        &title,
        names[c.month as usize - 1],
        red,
        0.,
    );
    for (i, day) in days.iter().enumerate() {
        ui.p.text_in(cell(i), &small, day, t.ink_muted, 0.5);
    }
    for n in 1..=length {
        let i = first + n - 1;
        let day = cell(7 + i);
        let current = n == c.day as usize;
        if current {
            let side = cw.min(ch);
            ui.p.rect(
                day.center_box(side, side),
                side / 2.,
                Paint::Solid(Color::rgb_hex(0xe83240)),
            );
        }
        let ink = if current {
            Color::WHITE
        } else if i % 7 >= 5 {
            t.ink_muted
        } else {
            t.ink
        };
        let mut buffer = [b'0' + (n / 10) as u8, b'0' + (n % 10) as u8];
        let digits = if n < 10 { &mut buffer[1..] } else { &mut buffer[..] };
        ui.p.text_in(day, &label, core::str::from_utf8(digits).unwrap(), ink, 0.5);
    }
}

fn digital(ui: &mut Ui, r: Rect, time: &str, day: &str) {
    let size = (r.h * 0.47).min(r.w * 0.22).clamp(22., 112.);
    let clock = tokens::TextStyle {
        size,
        line: size * 1.1,
        tracking: -size * 0.045,
        ..text::TITLE_LG
    };
    let y = r.y + r.h * if day.is_empty() { 0.5 } else { 0.42 };
    chrome::wallpaper_label(ui, Rect::new(0., y - size * 0.55, r.w, size * 1.1), &clock, time);
    if !day.is_empty() && r.h > 102. {
        chrome::wallpaper_label(ui, Rect::new(0., y + size * 0.58, r.w, 29.), &text::TITLE_MD, day);
    }
}

impl Desktop {
    pub(super) fn phone_widgets(&mut self, phone: &mut Phone, r: Rect, time: &str, rtc: Option<WallClock>) {
        if r.h < 52. {
            return;
        }
        let style = self.skin.style;
        let language = self.settings.language;
        let slots = self.skin.widgets.len();
        let gap = (r.w * 0.056).clamp(14., 32.);
        let side = ((r.w - gap * (slots as f32 + 1.)) / slots as f32).min(r.h - 14.);
        let Some(c) = rtc.filter(|c| valid(*c) && side >= 132. && self.skin.widgets != [2]) else {
            let day = rtc
                .filter(|c| valid(*c))
                .map(|c| chrome::localized_date(c, language))
                .unwrap_or_default();
            digital(&mut self.ui, r, time, &day);
            return;
        };
        let surface = self.ui.theme.surface_raised;
        let row = r.center_box(side * slots as f32 + gap * (slots - 1) as f32, side);
        for i in 0..slots {
            let action = self.skin.widgets[i];
            let tile = Rect::new(row.x + (side + gap) * i as f32, row.y, side, side);
            let mut opacity = style.widget_opacity;
            if style.wallpaper_contrast > 0. && opacity < 1.
                && let Some(image) = &self.ui.p.frame().bitmap_background
            {
                opacity = legible_plate_opacity(
                    opacity, surface.luma(), image.label_luma(self.ui.screen(), tile),
                    style.wallpaper_contrast,
                );
            }
            let fill = surface.with_alpha(opacity);
            let key = id2(id("home-widget"), action as u64);
            let hit = self.ui.interact(key, tile);
            let progress = self.ui.hover_t(key, hit.down);
            self.ui
                .p
                .push_transform(tile.center(), 1. - progress * 0.045, Vec2::new(0., 0.));
            self.ui.lens(tile, style.widget_radius.min(side * 0.235), fill);
            match action {
                0 => dial(&mut self.ui, tile, c),
                1 => month(&mut self.ui, tile, language, c),
                _ => {}
            }
            self.ui.p.pop_transform();
            if hit.clicked && !phone.editing {
                if action == 0 {
                    let wid = self.open(AppKind::Settings, Some("language"));
                    phone.motion.launched(wid, tile.center());
                } else {
                    phone.panel.select(pull::Page::Notices, self.ui.now, self.ui.look.animations);
                    self.show_center(false);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn photographic_contrast_respects_custom_flat_plates_and_never_overflows() {
        assert_eq!(legible_plate_opacity(0.48, 1., (5, 212), 0.), 0.48);
        assert_eq!(legible_plate_opacity(0.48, 1., (200, 24), 1.), 0.48);
        assert_eq!(legible_plate_opacity(1., 1., (0, 255), 1.), 1.);
        let leaves = legible_plate_opacity(0.48, 1., (65, 176), 0.82);
        assert!((0.66..0.77).contains(&leaves));
        let snow = legible_plate_opacity(0.48, 0., (190, 176), 0.82);
        assert!((leaves - snow).abs() < 0.001);
    }

    #[test]
    fn calendar_uses_local_monday_and_real_month_length() {
        let leap = WallClock {
            year: 2024,
            month: 2,
            day: 29,
            weekday: 3,
            hour: 6,
            minute: 30,
            second: 0,
        };
        assert!(valid(leap));
        assert_eq!(first_day(leap), 3);
        assert!(!valid(WallClock { year: 2025, ..leap }));
        assert!(!valid(WallClock { month: 0, ..leap }));
        assert!(!valid(WallClock { weekday: 7, ..leap }));
        let (hour, minute, second) = minute_angle(leap);
        assert_eq!(minute, TAU / 2.);
        assert_eq!(second, 0.);
        assert!((hour - TAU * (6.5 / 12.)).abs() < 0.001);
    }
}
