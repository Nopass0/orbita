//! This sheet is drawn by Orbita, never by the APK. The package ID must
//! fit in full before an affirmative action becomes available.
use super::*;

pub(in crate::apps::packages::android) fn present(
    cx: &mut AppCx,
    area: Rect,
    key: u64,
    image: &Thumbnail,
) {
    let (w, h) = image.1.dimensions();
    let scale = (area.w / w as f32).min(area.h / h as f32);
    let rect = area.center_box(w as f32 * scale, h as f32 * scale);
    cx.ui.p.media_frame(key, rect, image.0, &image.1);
}

impl Dialog {
    pub(super) fn render(
        &self,
        cx: &mut AppCx,
        body: Rect,
        package: &str,
        cert: &[u8; 32],
        sequence: u64,
    ) -> Option<bool> {
        let s = cx.ui.views.packages;
        let lang = cx.settings.language;
        let t = cx.ui.theme;
        let age = cx.ui.now - self.entered;
        let x = if cx.ui.look.animations {
            (age as f32 / s.duration.max(0.01)).clamp(0., 1.)
        } else {
            1.
        };
        let progress = x * (2. - x);
        let ready = age >= 0.45 && progress >= 1.;
        if !ready {
            cx.ui.anims.mark_active();
        }
        let capture = matches!(self.step, Step::Live | Step::Review);
        let gap = s.gap;
        let w = (body.w - 2. * gap).clamp(1., 500.);
        let h = (body.h - 2. * gap).clamp(1., if capture { 686. } else { 342. });
        let card = Rect::new(
            body.center().x - w * 0.5,
            body.bottom() - gap - h + s.distance * (1. - progress),
            w,
            h,
        );
        let inner = card.inset(s.inset);
        let (rest, buttons) = inner.split_bottom(s.button);
        let lines = cx.ui.p.fonts.wrap(&text::MONO_SM, package, inner.w.max(1.));
        let heading = match self.step {
            Step::Permission => lang.text("Доступ к камере", "Camera permission"),
            Step::Open => lang.text("Открыть камеру?", "Open camera?"),
            Step::Live => lang.text("Камера", "Camera"),
            Step::Review => lang.text("Передать снимок?", "Share this photo?"),
        };
        let detail = match self.step {
            Step::Permission => lang.text(
                "Разрешить камеру на один снимок? Перед отправкой вы сможете проверить фото.",
                "Allow the camera for one photo? Review it before sharing.",
            ),
            Step::Open => lang.text(
                "Откроется системная камера. Приложение увидит только подтверждённый снимок.",
                "The system camera will open. Only the confirmed picture is shared.",
            ),
            Step::Live => lang.text(
                "Приложение не видит видоискатель.",
                "The app cannot see this preview.",
            ),
            Step::Review => lang.text(
                "Только миниатюра, без файла и геоданных.",
                "Thumbnail only, without file or location.",
            ),
        };
        let words = cx.ui.p.fonts.wrap(&text::BODY_MD, detail, inner.w.max(1.));
        let needed = s.control
            + 4. * gap
            + lines.len() as f32 * text::MONO_SM.line
            + text::LABEL_13.line
            + words.len() as f32 * text::BODY_MD.line;
        let room = inner.w >= 240. && rest.h >= needed + if capture { 92. } else { 0. };
        let ui = &mut cx.ui;
        ui.push_clip(body, 0.);
        ui.p.rect(body, 0., Paint::Solid(s.surface(t)));
        ui.p.push_opacity(0.50 + 0.50 * progress);
        ui.p.rect(card, s.radius, Paint::Solid(s.sheet(t)));
        let row = |y, h| Rect::new(inner.x, y, inner.w, h);
        let (head, _) = rest.split_top(s.control);
        if room {
            let (badge, label) = head.split_left(s.control);
            ui.p.rect(badge, s.control * 0.5, Paint::Solid(t.accent.fade(0.15)));
            ui.icon(Icon::ICamera, badge.inset(s.control * 0.24), t.accent_text);
            view::text_line(
                ui,
                label.split_left(gap).1,
                &text::TITLE_MD,
                heading,
                t.ink,
                0.,
            );
            let mut y = head.bottom() + gap;
            for (l, r) in lines {
                ui.p.text_in(
                    row(y, text::MONO_SM.line),
                    &text::MONO_SM,
                    &package[l..r],
                    t.accent_text,
                    0.,
                );
                y += text::MONO_SM.line;
            }
            let signer = format!(
                "APK v2 · SHA-256  {:02x}{:02x}{:02x}{:02x}{:02x}{:02x}…",
                cert[0], cert[1], cert[2], cert[3], cert[4], cert[5]
            );
            view::text_line(
                ui,
                row(y, text::LABEL_13.line),
                &text::LABEL_13,
                &signer,
                t.ink_muted,
                0.,
            );
            y += text::LABEL_13.line + gap;
            for (l, r) in words {
                ui.p.text_in(
                    row(y, text::BODY_MD.line),
                    &text::BODY_MD,
                    &detail[l..r],
                    t.ink,
                    0.,
                );
                y += text::BODY_MD.line;
            }
            if capture {
                let area = row(y + gap, rest.bottom() - y - 2. * gap);
                ui.p.rect(area, s.radius, Paint::Solid(Color::BLACK));
                if let Some(image) = &self.preview {
                    ui.push_clip(area, s.radius);
                    present(cx, area, self.owner, image);
                    cx.ui.pop_clip();
                } else {
                    view::text_line(
                        ui,
                        area,
                        &text::BODY_MD,
                        lang.text("Подключение…", "Connecting…"),
                        Color::WHITE,
                        0.5,
                    );
                }
            }
        } else {
            view::text_line(
                ui,
                head,
                &text::BODY_SM,
                lang.text("Увеличьте окно", "Enlarge the window"),
                t.ink,
                0.,
            );
        }
        let confirm = match self.step {
            Step::Permission => lang.text("Разрешить", "Allow once"),
            Step::Open => lang.text("Открыть", "Open"),
            Step::Live => lang.text("Снять", "Capture"),
            Step::Review => lang.text("Передать", "Share"),
        };
        let enable = ready && (!capture || self.preview.is_some());
        let mut selected = None;
        let width = if room {
            (buttons.w - gap) * 0.5
        } else {
            buttons.w
        };
        let mut x = buttons.x;
        let geometry = u64::from(body.w.to_bits()) << 32 | u64::from(body.h.to_bits());
        let sequence = id2(id2(sequence, geometry), lang as u64);
        for choice in s.review.iter() {
            let (key, label, kind) = match choice {
                0 => (
                    "camera-cancel",
                    lang.text("Отмена", "Cancel"),
                    ButtonKind::Neutral,
                ),
                2 if room && enable => ("camera-allow", confirm, ButtonKind::Primary),
                2 if room => ("camera-wait", confirm, ButtonKind::Neutral),
                _ => continue,
            };
            if cx
                .ui
                .button(
                    id2(cx.id(key), sequence),
                    Rect {
                        x,
                        w: width,
                        ..buttons
                    },
                    label,
                    kind,
                    ButtonSize::Md,
                    None,
                )
                .clicked
                && (choice == 0 || enable)
            {
                selected = Some(choice == 2);
            }
            x += width + gap;
        }
        cx.ui.p.pop_opacity();
        cx.ui.pop_clip();
        if cx.ui.input.pressed(Key::Escape) {
            Some(false)
        } else {
            selected
        }
    }
}
