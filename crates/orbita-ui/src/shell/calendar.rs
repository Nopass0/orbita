//! Read-only month grid opened by the top-bar clock.

use alloc::format;

use crate::{
    geom::Rect,
    gfx::Paint,
    system::WallClock,
    tokens::{radius, text},
    ui::id,
};

use super::{Desktop, TOPBAR_H};

const MONTHS_RU: [&str; 12] = [
    "Январь", "Февраль", "Март", "Апрель", "Май", "Июнь",
    "Июль", "Август", "Сентябрь", "Октябрь", "Ноябрь", "Декабрь",
];
const MONTHS_EN: [&str; 12] = [
    "January", "February", "March", "April", "May", "June",
    "July", "August", "September", "October", "November", "December",
];
const DAYS_RU: [&str; 7] = ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"];
const DAYS_EN: [&str; 7] = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];

#[derive(Debug, PartialEq, Eq)]
struct MonthGrid {
    first_column: u8,
    days: u8,
}

impl MonthGrid {
    fn new(clock: WallClock) -> Option<Self> {
        let leap = clock.year % 4 == 0 && (clock.year % 100 != 0 || clock.year % 400 == 0);
        let days = match clock.month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if leap => 29,
            2 => 28,
            _ => return None,
        };
        if !(1..=9999).contains(&clock.year) || !(1..=days).contains(&clock.day) ||
            clock.weekday > 6 || clock.hour > 23 || clock.minute > 59 {
            return None;
        }
        Some(Self { days, first_column: (clock.weekday + 7 - (clock.day - 1) % 7) % 7 })
    }

    fn day(&self, cell: u8) -> Option<u8> {
        let day = cell.checked_sub(self.first_column)? + 1;
        (day <= self.days).then_some(day)
    }
}

/// Draw the current observed month; no setting or network request is made.
pub(super) fn draw(d: &mut Desktop, clock: Option<WallClock>) {
    if !d.calendar_open {
        return;
    }
    let screen = d.ui.screen();
    let width = (screen.w - 24.0).clamp(1.0, 332.0);
    let panel = Rect::new((screen.w - width) * 0.5, TOPBAR_H + 10.0, width, 270.0);
    d.ui.layer(59_000, panel);
    let _background = d.ui.interact(id("calendar-surface"), panel);
    let t = d.ui.theme;
    let style = d.ui.menu_style();
    let shadow = d.ui.menu_shadow();
    d.ui.p.glass(panel, radius::XL, &style, &shadow);
    let lang = d.settings.language;
    let inner = panel.inset(14.0);
    if let Some((clock, grid)) = clock.and_then(|c| MonthGrid::new(c).map(|g| (c, g))) {
        let months = if lang.key() == "ru" { MONTHS_RU } else { MONTHS_EN };
        let header = format!("{} {}", months[usize::from(clock.month - 1)], clock.year);
        d.ui.p.text_in(Rect::new(inner.x, inner.y, inner.w, 26.0), &text::TITLE_SM, &header, t.ink, 0.5);
        let subtitle = format!("{:02}:{:02} · {}", clock.hour, clock.minute,
            lang.text("RTC, зона не задана", "RTC, zone not set"));
        d.ui.p.text_in(Rect::new(inner.x, inner.y + 29.0, inner.w, 22.0), &text::LABEL_SM, &subtitle, t.ink_muted, 0.5);

        let labels = if lang.key() == "ru" { DAYS_RU } else { DAYS_EN };
        let cell = inner.w / 7.0;
        for (i, name) in labels.iter().enumerate() {
            let header = Rect::new(inner.x + i as f32 * cell, inner.y + 58.0, cell, 22.0);
            d.ui.p.text_in(header, &text::LABEL_SM, name, t.ink_muted, 0.5);
        }
        for i in 0..42 {
            let Some(day) = grid.day(i) else { continue };
            let r = Rect::new(inner.x + f32::from(i % 7) * cell,
                inner.y + 82.0 + f32::from(i / 7) * 26.0, cell, 25.0);
            let active = day == clock.day;
            if active {
                d.ui.p.rect(r.inset(2.0), radius::SM, Paint::Solid(t.accent));
            }
            d.ui.p.text_in(r, &text::LABEL_MD, &format!("{day}"),
                if active { t.on_accent } else { t.ink }, 0.5);
        }
    } else {
        d.ui.p.text_in(inner, &text::TITLE_SM,
            lang.text("Дата RTC недоступна", "RTC date unavailable"), t.ink, 0.5);
    }
    if d.ui.left_pressed() && !panel.contains(d.ui.mouse) && d.ui.hover_layer() < 10_000 {
        d.calendar_open = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock(year: i32, month: u8, day: u8, weekday: u8) -> WallClock {
        WallClock { year, month, day, weekday, hour: 23, minute: 59 }
    }

    #[test]
    fn maps_monday_first_and_uses_six_rows_when_needed() {
        let august = MonthGrid::new(clock(2026, 8, 31, 0)).unwrap();
        assert_eq!(august.first_column, 5);
        assert_eq!(august.day(4), None);
        assert_eq!(august.day(5), Some(1));
        assert_eq!(august.day(35), Some(31));
        assert_eq!(august.day(36), None);
    }

    #[test]
    fn validates_leap_days_and_month_rollover() {
        assert_eq!(MonthGrid::new(clock(2000, 2, 29, 1)).unwrap().days, 29);
        assert!(MonthGrid::new(clock(2100, 2, 29, 0)).is_none());
        let before = MonthGrid::new(clock(2028, 2, 29, 1)).unwrap();
        let after = MonthGrid::new(clock(2028, 3, 1, 2)).unwrap();
        assert_eq!((before.days, after.first_column), (29, 2));
        assert!(MonthGrid::new(clock(2028, 13, 1, 2)).is_none());
    }
}
