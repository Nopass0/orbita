//! The menu lives inside the untrusted APK area. Only labels and resource
//! IDs from that Activity enter the rows. Orbita owns dismissal and Back.
use super::*;

pub(super) fn split(area: Rect, width: f32, height: f32, gap: f32) -> (Rect, Rect) {
    let gap = gap.min(area.h * 0.1);
    let height = height.min((area.h - gap) * 0.5);
    let bar = Rect::new(area.center().x - width * 0.5, area.y, width, height);
    let (_, content) = area.split_top(height + gap);
    (content, bar)
}

pub(super) fn toggle(cx: &mut AppCx, bar: Rect, sequence: u64, open: bool) -> bool {
    let l = cx.settings.language;
    let label = if open {
        l.text("Закрыть меню", "Close menu")
    } else {
        l.text("Меню приложения", "App menu")
    };
    let key = id2(cx.id("android-options"), sequence);
    let clicked = button(cx, key, bar, bar, label, true);
    if bar.w > 92. {
        let at = bar.split_right(42.).1.center_box(18., 18.);
        let icon = if open { Icon::IChevU } else { Icon::IChevD };
        cx.ui.icon(icon, at, cx.ui.theme.accent_text);
    }
    clicked
}

fn button(cx: &mut AppCx, key: u64, row: Rect, visible: Rect, label: &str, header: bool) -> bool {
    let s = cx.ui.views.packages;
    let t = cx.ui.theme;
    let hit = cx.ui.interact(key, visible);
    let pressed = cx.ui.hover_t(id2(key, 1), hit.down);
    let hover = cx.ui.hover_t(id2(key, 2), hit.hovered);
    let radius = s.key_radius.min(row.h * 0.45);
    let fill = if header { 0.11 } else { 0.04 };
    cx.ui.p.rect(
        row.inset(1.4 * pressed),
        radius,
        Paint::Solid(t.accent.fade(fill + 0.10 * pressed + 0.06 * hover)),
    );
    let margin = if header && row.w > 92. { 42. } else { s.inset };
    let text = cx
        .ui
        .p
        .ellipsize(&text::BODY_LG, label, (row.w - 2. * margin).max(1.));
    cx.ui.p.text_in(
        row,
        &text::BODY_LG,
        &text,
        if header { t.accent_text } else { t.ink },
        0.5,
    );
    hit.clicked
}

pub(super) fn draw(
    cx: &mut AppCx,
    area: Rect,
    width: f32,
    sequence: u64,
    app: &Activity,
    scroll: &mut f32,
) -> Option<Event> {
    let s = cx.ui.views.packages;
    let height = s.list_row_height;
    let step = height + s.compact_gap;
    let height_all = app.options().count() as f32 * step - s.compact_gap + 2. * s.compact_inset;
    let mut card = area.center_box(width, height_all.min(area.h));
    card.y = area.y;
    let id = id2(cx.id("android-option-list"), sequence);
    let offset = cx.ui.scroll(id, card, height_all, scroll);
    let paper = s.sheet(cx.ui.theme);
    cx.ui.p.rect(card, s.radius, Paint::Solid(paper));
    cx.ui.push_clip(card, s.radius);
    let mut event = None;
    for (i, (item, title)) in app.options().enumerate() {
        let row = Rect::new(
            card.x + s.compact_inset,
            card.y + s.compact_inset + i as f32 * step - offset,
            (width - 2. * s.compact_inset).max(1.),
            height,
        );
        let visible = row.intersect(&card);
        if visible.is_empty() {
            continue;
        }
        if button(cx, id2(id, u64::from(item)), row, visible, title, false) {
            event = Some(Event::SelectOption(item));
        }
    }
    cx.ui.pop_clip();
    event
}

#[test]
fn android_menu_keeps_controls_clipped_and_uses_the_package_metrics() {
    let area = Rect::new(14., 30., 380., 460.);
    let (page, bar) = split(area, 352., 56., 8.);
    assert_eq!((bar.x, bar.y, bar.w, bar.h), (28., 30., 352., 56.));
    assert_eq!((page.y, page.h), (94., 396.));
    assert!(bar.intersect(&page).is_empty());
    for height in [1., 24., 60., 220.] {
        let (content, button) = split(Rect { h: height, ..area }, 352., 60., 10.);
        assert!(content.h > 0. && button.h > 0.);
        assert!(button.bottom() <= content.y);
        assert!((content.bottom() - (area.y + height)).abs() < 0.001);
    }
}
