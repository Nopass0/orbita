//! Trusted browser UI. Website layout, scrolling, scripts, and pointer
//! targets are absent while consent is requested. The entire authority must
//! be visible before the affirmative action even gets a clickable ID.
use super::*;

use crate::{
    gfx::Paint,
    icons::Icon,
    input::Key,
    tokens::text,
    ui::{ButtonKind, ButtonSize},
};

pub(super) fn ask(
    cx: &mut AppCx,
    body: Rect,
    authority: &str,
    owner: u64,
    start: f64,
) -> Option<bool> {
    let lang = cx.settings.language;
    let ui = &mut *cx.ui;
    let t = ui.theme;
    let d = ui.views.browser;
    let gap = d.inset.clamp(10., 20.);
    let width = (body.w - 2. * gap).clamp(1., d.camera_width);
    let inner = (width - 4. * gap).max(1.);
    let title = lang.text("Доступ к камере", "Camera access");
    let info=lang.text(
        "Сайт сможет видеть изображение и делать снимки, пока открыта эта вкладка. При смене окна или вкладки камера выключится.",
        "This site can see the camera and take photos while this tab is active. Switching tabs or windows turns it off.",
    );
    let lines = ui.p.fonts.wrap(&text::BODY_MD, info, inner);
    let address = format!("https://{authority}");
    let host = ui.p.fonts.wrap(&text::MONO_SM, &address, inner);
    let row = d.camera_row;
    let height = 9. * gap
        + row * 2.
        + text::TITLE_MD.line
        + host.len() as f32 * text::MONO_SM.line
        + lines.len() as f32 * text::BODY_MD.line;
    let age = (ui.now - start).max(0.) as f32;
    let p = if ui.look.animations && d.camera_motion > 0. {
        let x = (age / d.camera_motion).min(1.);
        1. - (1. - x) * (1. - x) * (1. - x)
    } else {
        1.
    };
    let ready = age >= 0.45 && p >= 1.;
    if !ready {
        ui.anims.mark_active();
    }
    ui.push_clip(body, 0.);
    ui.p.rect(body, 0., Paint::Solid(d.surface.color(t)));
    let room = body.h >= height + 2. * gap
        && inner >= 225.
        && ui.p.measure(&text::TITLE_MD, title) <= inner
        && !host.is_empty()
        && host
            .iter()
            .all(|&(l, r)| ui.p.measure(&text::MONO_SM, &address[l..r]) <= inner + 0.5);
    let card_h = if room {
        height
    } else {
        body.h.min(row + 6. * gap + text::BODY_MD.line)
    };
    let top = if ui.touch {
        body.bottom() - card_h - gap
    } else {
        body.center().y - card_h * 0.5
    };
    let card = Rect::new(
        body.center().x - width * 0.5,
        top + 22. * (1. - p),
        width,
        card_h,
    );
    ui.p.push_opacity(p);
    ui.p.rect(card, d.camera_radius, Paint::Solid(t.surface_raised));
    let x = card.x + 2. * gap;
    let line = |y, h| Rect::new(x, y, inner, h);
    let buttons = line(card.bottom() - row - 2. * gap, row);
    if room {
        let icon = line(card.y + 2. * gap, row).center_box(row, row);
        ui.p.rect(icon, row * 0.5, Paint::Solid(t.accent.fade(0.14)));
        ui.icon(Icon::ICamera, icon.inset(row * 0.23), t.accent_text);
        let mut y = icon.bottom() + gap;
        ui.p.text_in(
            line(y, text::TITLE_MD.line),
            &text::TITLE_MD,
            title,
            t.ink,
            0.5,
        );
        y += text::TITLE_MD.line + gap;
        for (a, b) in host {
            ui.p.text_in(
                line(y, text::MONO_SM.line),
                &text::MONO_SM,
                &address[a..b],
                t.accent_text,
                0.5,
            );
            y += text::MONO_SM.line;
        }
        y += gap;
        for (a, b) in lines {
            ui.p.text_in(
                line(y, text::BODY_MD.line),
                &text::BODY_MD,
                &info[a..b],
                t.ink_muted,
                0.5,
            );
            y += text::BODY_MD.line;
        }
    } else if card_h >= row + 5. * gap + text::BODY_MD.line {
        let notice = lang.text("Увеличьте окно", "Enlarge this window");
        let label = ui.p.ellipsize(&text::BODY_MD, notice, inner);
        ui.p.text_in(
            line(card.y + 2. * gap, text::BODY_MD.line),
            &text::BODY_MD,
            &label,
            t.ink,
            0.5,
        );
    }
    let (deny, accept) = if room {
        let (l, r) = buttons.split_left((buttons.w - gap) * 0.5);
        (l, Some(r.split_left(gap).1))
    } else {
        (buttons, None)
    };
    let deny = ui
        .button(
            id2(owner, 1),
            deny,
            lang.text("Запретить", "Deny"),
            ButtonKind::Neutral,
            ButtonSize::Md,
            None,
        )
        .clicked;
    let mut accepted = false;
    if let Some(rect) = accept {
        let geometry = (u64::from(body.w.to_bits()) << 32) | u64::from(body.h.to_bits());
        let button = id2(id2(owner, geometry), if ready { 3 } else { 2 });
        let kind = if ready {
            ButtonKind::Primary
        } else {
            ButtonKind::Neutral
        };
        accepted = ui
            .button(
                button,
                rect,
                lang.text("Разрешить", "Allow"),
                kind,
                ButtonSize::Md,
                None,
            )
            .clicked
            && ready;
    }
    ui.p.pop_opacity();
    ui.pop_clip();
    if deny || ui.input.pressed(Key::Escape) {
        Some(false)
    } else if accepted {
        Some(true)
    } else {
        None
    }
}

pub(super) fn status(
    cx: &mut AppCx,
    body: Rect,
    authority: &str,
    owner: u64,
    live: bool,
) -> Option<Rect> {
    let lang = cx.settings.language;
    let ui = &mut *cx.ui;
    let t = ui.theme;
    let d = ui.views.browser;
    if body.w < 180. || body.h < d.camera_row + 80. {
        return None;
    }
    let (bar, page) = body.split_top(d.camera_row);
    ui.p.rect(bar, 0., Paint::Solid(t.surface_raised));
    let (badge, text) = bar.split_left(d.camera_row);
    ui.icon(Icon::ICamera, badge.center_box(21., 21.), t.accent_text);
    let (title, action) = text.split_right(104.);
    let name = if live {
        authority
    } else {
        lang.text("Подключение…", "Connecting…")
    };
    let short =
        ui.p.ellipsize(&text::LABEL_13, name, (title.w - 4.).max(1.));
    ui.p.text_in(title, &text::LABEL_13, &short, t.ink, 0.);
    let stop = ui
        .button(
            id2(owner, 4),
            action.inset_xy(7., 5.),
            lang.text("Остановить", "Stop"),
            ButtonKind::Danger,
            ButtonSize::Sm,
            None,
        )
        .clicked;
    (!stop).then_some(page)
}
