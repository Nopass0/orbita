use super::*;

pub(in crate::apps::phone) fn initials(ui: &mut Ui, tile: Rect, name: &str, ink: Color) {
    let mut letters = String::new();
    for token in name.split_whitespace().take(2) {
        if let Some(c) = token.chars().next() {
            letters.push(c.to_uppercase().next().unwrap_or(c));
        }
    }
    let style = TextStyle {
        size: tile.h
            * if letters.chars().count() == 1 {
                0.48
            } else {
                0.385
            },
        line: tile.h * 0.68,
        ..text::TITLE_LG
    };
    fit(
        ui,
        tile.inset_xy(tile.w * 0.12, 0.),
        style,
        &letters,
        ink,
        0.5,
    );
}

pub(super) fn avatar(ui: &mut Ui, tile: Rect, person: &Person) {
    let t = ui.theme;
    let ink = if person.blocked {
        t.danger
    } else {
        t.accent_text
    };
    let fill = ui
        .views
        .phone
        .key
        .color(t)
        .mix(ink, if person.blocked { 0.12 } else { 0.155 });
    ui.p.rect(tile, tile.w * 0.5, Paint::Solid(fill));
    if person.named() {
        initials(ui, tile, &person.name, t.ink);
    } else {
        let side = tile.w * 0.49;
        ui.icon(
            if person.blocked {
                Icon::IShield
            } else {
                Icon::IUser
            },
            tile.center_box(side, side),
            ink,
        );
    }
}

pub(super) fn button(
    cx: &mut AppCx,
    key: &str,
    r: Rect,
    label: &str,
    color: Color,
    enabled: bool,
) -> bool {
    let d = cx.ui.views.phone;
    let t = cx.ui.theme;
    let (hit, k) = press(cx.ui, cx.id(key), r, enabled);
    let tile = r.inset_xy(3., 3.).scale_about(r.center(), 1. - 0.025 * k);
    let ink = if enabled { color } else { t.ink_faint };
    cx.ui.p.rect(
        tile,
        d.contact_radius.min(tile.h * 0.5),
        Paint::Solid(
            d.key
                .color(t)
                .mix(ink, if enabled { 0.055 + k * 0.12 } else { 0. }),
        ),
    );
    fit(
        cx.ui,
        tile.inset_xy(7., 0.),
        text::TITLE_SM,
        label,
        ink,
        0.5,
    );
    hit.clicked
}

pub(super) fn header(cx: &mut AppCx, r: Rect, title: &str) -> bool {
    let l = cx.settings.language;
    let t = cx.ui.theme;
    let (left, rest) = r.split_left(r.h.min(48.));
    let center = rest.split_right(left.w).0;
    fit(cx.ui, center, text::TITLE_MD, title, t.ink, 0.5);
    icon(
        cx.ui,
        cx.id("contact-back"),
        left,
        Icon::IChevL,
        l.text("Назад", "Back"),
        true,
        None,
    )
}

pub(super) fn hint(cx: &mut AppCx, r: Rect, message: Option<(&'static str, f64)>, fallback: &str) {
    let t = cx.ui.theme;
    let s = message
        .filter(|(_, until)| *until > cx.ui.now)
        .map(|(s, _)| s);
    fit(
        cx.ui,
        r,
        text::BODY_MD,
        s.unwrap_or(fallback),
        if s.is_some() {
            t.accent_text
        } else {
            t.ink_muted
        },
        0.5,
    );
}
