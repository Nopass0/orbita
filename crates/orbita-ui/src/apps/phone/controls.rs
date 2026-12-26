use super::*;

pub(super) fn fit(ui: &mut Ui, r: Rect, mut style: TextStyle, label: &str, ink: Color, align: f32) {
    let w = ui.p.measure(&style, label);
    if w > r.w && w > 0. {
        let ratio = (r.w - 1.).max(0.) / w;
        style.size = (style.size * ratio).max(11.);
        style.tracking *= ratio;
        style.line = style.size * 1.1;
    }
    ui.p.text_in(r, &style, label, ink, align);
}

pub(super) fn over(ink: Color) -> Color {
    if ink.luma() > 0.74 {
        Color::BLACK
    } else {
        Color::WHITE
    }
}

pub(super) fn press(ui: &mut Ui, key: u64, r: Rect, enabled: bool) -> (crate::ui::Resp, f32) {
    let hit = if enabled {
        ui.interact(key, r)
    } else {
        Default::default()
    };
    let target = if hit.down {
        1.
    } else if !ui.touch && hit.hovered {
        0.38
    } else {
        0.
    };
    let k = ui.anim(
        id2(key, 42),
        target,
        if hit.down { 0.055 } else { 0.14 },
        Ease::Out,
    );
    (hit, k)
}

pub(super) fn icon(
    ui: &mut Ui,
    key: u64,
    r: Rect,
    which: Icon,
    desc: &str,
    enabled: bool,
    fill: Option<Color>,
) -> bool {
    let d = ui.views.phone;
    let t = ui.theme;
    let (hit, k) = press(ui, key, r, enabled);
    let size = r.h.min(r.w);
    let disk = r
        .center_box(size, size)
        .scale_about(r.center(), 1. - k * 0.068);
    let ink = if let Some(base) = fill {
        let active = if enabled { base } else { d.key.color(t) };
        ui.p.rect(disk, size * 0.5, Paint::Solid(active.mix(t.ink, 0.1 * k)));
        if enabled { over(active) } else { t.ink_faint }
    } else {
        ui.p.rect(disk, size * 0.5, Paint::Solid(t.accent_soft.fade(k)));
        if enabled {
            t.accent_text
        } else {
            t.ink_faint.fade(0.47)
        }
    };
    let s = if fill.is_some() {
        (d.icon * 1.6).min(disk.h * 0.52)
    } else {
        d.icon.min(disk.h * 0.62)
    };
    ui.icon_w(which, disk.center_box(s, s), ink, 1.2);
    if hit.hovered && !ui.touch {
        ui.show_tooltip(desc, r);
    }
    hit.clicked
}

pub(super) fn service(cx: &mut AppCx, r: Rect, radio: Option<Radio>) {
    let t = cx.ui.theme;
    let l = cx.settings.language;
    let d = cx.ui.views.phone;
    let status = carrier(radio, l);
    let n = d.header.iter().len();
    for (index, item) in d.header.iter().enumerate() {
        let edge = if index == 0 && n == 2 { 0. } else { 1. };
        let key = id2(cx.id("phone-header"), item as u64);
        match item {
            0 => {
                let h = r.h.min(41.);
                let w = (cx.ui.p.measure(&text::TITLE_SM, &status) + 68.)
                    .min(r.w - 54.)
                    .max(1.);
                let chip = Rect::new(r.x + (r.w - w) * edge, r.center().y - h / 2., w, h);
                let (hit, k) = press(
                    cx.ui,
                    key,
                    Rect {
                        y: r.y,
                        h: r.h,
                        ..chip
                    },
                    true,
                );
                let fg = if radio.is_some_and(|r| r.online()) {
                    t.ink
                } else {
                    t.ink_muted
                };
                cx.ui.p.rect(
                    chip,
                    h / 2.,
                    Paint::Solid(d.key.color(t).mix(t.ink, k * 0.08)),
                );
                let (lead, right) = chip.inset_xy(9., 0.).split_left(25.);
                let (title, arrow) = right.split_right(18.);
                let glyph = if radio.is_some_and(|r| r.online()) {
                    Icon::ISignal
                } else if radio.is_some_and(|r| r.airplane) {
                    Icon::IPlane
                } else {
                    Icon::ISimMissing
                };
                cx.ui.icon(
                    glyph,
                    lead.center_box(17., 17.),
                    if radio.is_some_and(|r| r.online()) {
                        t.success
                    } else {
                        fg
                    },
                );
                fit(cx.ui, title, text::TITLE_SM, &status, fg, 0.5);
                cx.ui
                    .icon(Icon::IChevR, arrow.center_box(13., 13.), t.ink_muted);
                if hit.clicked {
                    cx.requests
                        .push(Request::Open(AppKind::Settings, Some("network".into())));
                }
            }
            _ => {
                let hit = Rect::new(r.x + edge * (r.w - 46.), r.y, 46., r.h);
                if icon(
                    cx.ui,
                    key,
                    hit,
                    Icon::IPalette,
                    l.text("Править HTML и CSS", "Edit HTML and CSS"),
                    true,
                    None,
                ) {
                    PhoneApp::style(cx);
                }
            }
        }
    }
}

impl PhoneApp {
    pub(super) fn tabs(&mut self, cx: &mut AppCx, r: Rect) {
        let t = cx.ui.theme;
        let d = cx.ui.views.phone;
        let l = cx.settings.language;
        let outer = r.center_box(d.tabs_width.min(r.w), r.h);
        let area = outer.inset(4.);
        let slot =
            |i: usize| Rect::new(area.x + i as f32 * area.w / 3., area.y, area.w / 3., area.h);
        let tabs = d.tab_order();
        let selection = if self.people.active {
            2
        } else {
            usize::from(!self.history)
        };
        let target = tabs.into_iter().position(|i| i == selection).unwrap_or(0);
        if cx.ui.look.glass > 0 && d.round >= outer.h * 0.5 && outer.h >= 42. {
            let entries = tabs.map(|item| {
                let (label, glyph) = match item {
                    0 => (l.text("Недавние", "Recents"), Icon::IHistory),
                    2 => (l.text("Контакты", "Contacts"), Icon::IUser),
                    _ => (l.text("Клавиши", "Keypad"), Icon::IKeypad),
                };
                crate::ui::Segment::new(label, Some(glyph)).with_icon_size(d.icon.min(22.))
            });
            if let Some(index) = cx.ui.liquid_segments_over(
                cx.id("phone-pages"),
                outer,
                &entries,
                target,
                d.key.color(t).mix(d.tab.color(t), 0.15).with_alpha(0.82),
            ) {
                let item = tabs[index];
                if item == 2 {
                    self.people.show(cx, None);
                } else {
                    self.people.leave(cx);
                }
                self.history = item == 0;
            }
            return;
        }
        cx.ui.p.rect(outer, d.round, Paint::Solid(d.key.color(t)));
        let k = cx
            .ui
            .anim(cx.id("phone-selection"), target as f32, 0.225, Ease::Soft);
        let selected = slot(0).lerp(&slot(2), k * 0.5);
        cx.ui.p.rect(
            selected,
            (d.round - 4.).max(0.),
            Paint::Solid(d.tab.color(t)),
        );
        cx.ui
            .p
            .stroke_rect(selected, (d.round - 4.).max(0.), 0.8, t.stroke_subtle);
        for (index, item) in tabs.into_iter().enumerate() {
            let key = id2(cx.id("dialer-tabs"), item as u64);
            let (glyph, label) = if item == 0 {
                (Icon::IHistory, l.text("Недавние", "Recents"))
            } else if item == 2 {
                (Icon::IUser, l.text("Контакты", "Contacts"))
            } else {
                (Icon::IKeypad, l.text("Клавиши", "Keypad"))
            };
            let tile = slot(index);
            let hit = cx.ui.interact(key, tile);
            let ink = if index == target || hit.hovered {
                t.accent_text
            } else {
                t.ink_muted
            };
            let w = cx.ui.p.measure(&text::TITLE_SM, label);
            let pad = tile.center_box((w + 27.).min((tile.w - 8.).max(0.)), tile.h);
            let (left, rest) = pad.split_left(if pad.w > 90. { 26. } else { 0. });
            if left.w > 0. {
                cx.ui.icon_w(
                    glyph,
                    left.center_box(18., 18.).translate(Vec2::new(-3., 0.)),
                    ink,
                    1.15,
                );
            }
            fit(cx.ui, rest, text::TITLE_SM, label, ink, 0.5);
            if hit.clicked {
                if item == 2 && !self.people.active {
                    self.people.show(cx, None);
                } else if item != 2 {
                    self.people.leave(cx);
                }
                self.history = item == 0;
            }
        }
    }
}
