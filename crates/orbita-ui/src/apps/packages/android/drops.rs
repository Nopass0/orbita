//! One drag, one explicit grant, one immutable snapshot. The running DEX
//! never receives the source path or a handle into the guest filesystem.
use super::*;
use crate::system::FileSnapshot;
use orbita_apk::MAX_DROP_BYTES;

pub(super) struct Recipient {
    path: String,
    package_id: String,
    stamp: FileSnapshot,
}

impl Recipient {
    pub(super) fn capture(sys: &dyn SystemPort, path: &str, id: &str) -> Option<Self> {
        Some(Self {
            path: path.into(),
            package_id: id.into(),
            stamp: sys.share_snapshot(path)?,
        })
    }

    fn current(&self, sys: &dyn SystemPort) -> bool {
        sys.share_snapshot(&self.path) == Some(self.stamp)
    }
}

pub(super) struct Offer {
    path: String,
    mime: &'static str,
    stamp: FileSnapshot,
    opened: Option<f64>,
}

fn mime_type(path: &str) -> Option<&'static str> {
    let rel = path.strip_prefix("/home/user/")?;
    if path.len() > 512
        || rel.split('/').count() > 17
        || rel.split('/').any(|s| {
            s.is_empty()
                || s.starts_with('.')
                || s == "Android"
                || s.trim() != s
                || s.chars().any(|c| {
                    c.is_control()
                        || matches!(c, '\\' | '\u{061c}' | '\u{200b}'..='\u{200f}' |
                '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
                })
        })
    {
        return None;
    }
    let filename = rel.rsplit('/').next()?;
    let (_, ext) = filename.rsplit_once('.')?;
    Some(match ext.to_ascii_lowercase().as_str() {
        "txt" => "text/plain",
        "md" => "text/markdown",
        "csv" => "text/csv",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "pdf" => "application/pdf",
        _ => return None,
    })
}

impl Packages {
    /// A live Android listener is the only eligible recipient.
    pub fn accepts_drop(&self) -> bool {
        self.android.offer.is_none()
            && self.android.receiver.is_some()
            && matches!(&self.android.page, Page::Running { activity, .. } if activity.accepts_drop())
    }

    /// Called after release, not during hover. Only read file metadata until
    /// the user confirms this particular file for this particular Activity.
    pub fn offer_drop(
        &mut self,
        paths: &[String],
        sys: &mut dyn SystemPort,
    ) -> Result<(), String> {
        let [path] = paths else {
            return Err("Перетащите один файл".into());
        };
        if !self.accepts_drop()
            || !self
                .android
                .receiver
                .as_ref()
                .is_some_and(|r| r.current(sys))
        {
            return Err("Открытый экран не принимает файлы".into());
        }
        let mime =
            mime_type(path).ok_or("Выберите TXT, MD, CSV, PNG, JPEG или PDF в домашней папке")?;
        let stamp = sys
            .share_snapshot(path)
            .ok_or("Нужен обычный файл без ссылок")?;
        if stamp.size() > MAX_DROP_BYTES as u64 {
            return Err("Для Android допустим файл до 32 КиБ".into());
        }
        self.android.sequence = self.android.sequence.wrapping_add(1);
        self.android.offer = Some(Offer {
            path: path.clone(),
            mime,
            stamp,
            opened: None,
        });
        Ok(())
    }
}

impl Android {
    fn deliver(&mut self, offer: Offer, sys: &mut dyn SystemPort) -> Result<bool, Error> {
        let Page::Running { activity, .. } = &mut self.page else {
            return Err(Error::State);
        };
        if !activity.accepts_drop()
            || !self.receiver.as_ref().is_some_and(|r| r.current(sys))
            || sys.share_snapshot(&offer.path) != Some(offer.stamp)
        {
            return Err(Error::Changed);
        }
        let mut data = Vec::new();
        if !sys.copy_file_chunk(&offer.path, offer.stamp, &mut data, MAX_DROP_BYTES)
            || offer.stamp.size() != data.len() as u64
            || sys.share_snapshot(&offer.path) != Some(offer.stamp)
        {
            return Err(Error::Changed);
        }
        activity.drop_file(offer.mime, data)
    }

    pub(super) fn resolve_drop(&mut self, cx: &mut AppCx, allow: bool) {
        if allow
            && (!cx.focused
                || !self
                    .offer
                    .as_ref()
                    .is_some_and(|o| o.opened.is_some_and(|t| cx.ui.now >= t + 0.45)))
        {
            return;
        }
        let Some(offer) = self.offer.take() else {
            return;
        };
        self.sequence = self.sequence.wrapping_add(1);
        self.entered = None;
        self.armed_at = cx.ui.now + 0.32;
        cx.ui.active = None;
        cx.ui.focus = None;
        cx.ui.anims.mark_active();
        if !allow {
            return;
        }
        let l = cx.settings.language;
        let result = self.deliver(offer, cx.sys);
        let why = match result {
            Ok(true) => return,
            Ok(false) => l.text(
                "Экран отклонил этот тип файла",
                "This screen declined the file type",
            ),
            Err(Error::Changed) => {
                l.text("Файл или получатель изменился", "File or recipient changed")
            }
            Err(_) => l.text(
                "Получатель не смог прочитать копию",
                "The receiver could not read the copy",
            ),
        };
        cx.notify(
            Notice::new(
                l.text("Файл не передан", "File not sent"),
                why,
                Status::Warning,
            )
            .from_app(AppKind::Packages),
        );
    }

    pub(super) fn share_ui(&mut self, cx: &mut AppCx, body: Rect) {
        let (Some(offer), Some(recipient)) = (&mut self.offer, &self.receiver) else {
            self.offer = None;
            return;
        };
        let now = cx.ui.now;
        let t = cx.ui.theme;
        let design = cx.ui.views.packages;
        let l = cx.settings.language;
        if cx.focused {
            cx.ui.focus = None;
            cx.ui.hide_keyboard = true;
        }
        if !cx.focused {
            offer.opened = None;
        } else if offer.opened.is_none() {
            offer.opened = Some(now);
            cx.ui.active = None;
        }
        let age = now - offer.opened.unwrap_or(now);
        let ready = cx.focused && age >= 0.45;
        if cx.focused && !ready {
            cx.ui.anims.mark_active()
        }
        cx.ui.p.rect(body, 0., Paint::Solid(design.surface(t)));
        let progress = if cx.focused && cx.ui.look.animations {
            (age as f32 / design.duration.max(0.01)).clamp(0., 1.)
        } else {
            1.
        };
        let card = body
            .center_box(
                (body.w - 12.).clamp(1., 470.),
                (body.h - 12.).clamp(1., 288.),
            )
            .translate(Vec2::new(
                0.,
                design.distance * (1. - progress) * (1. - progress),
            ));
        cx.ui
            .p
            .rect(card, design.radius, Paint::Solid(design.sheet(t)));
        let line = |dy| Rect::new(card.x + 13., card.y + dy, (card.w - 26.).max(1.), 24.);
        let title = l.text("Передать копию?", "Share a copy?");
        view::text_line(cx.ui, line(12.), &text::TITLE_MD, title, t.ink, 0.5);
        let filename = offer.path.rsplit('/').next().unwrap_or("");
        let detail = format!(
            "{} · {} {}",
            offer.mime,
            offer.stamp.size(),
            l.text("байт", "bytes")
        );
        let width = line(0.).w;
        let visible = card.w >= 245.
            && card.h >= 231.
            && cx.ui.p.ellipsize(&text::BODY_MD, filename, width) == filename
            && cx
                .ui
                .p
                .ellipsize(&text::BODY_MD, &recipient.package_id, width)
                == recipient.package_id;
        if visible {
            view::text_line(cx.ui, line(44.), &text::BODY_MD, filename, t.ink, 0.5);
            view::text_line(cx.ui, line(68.), &text::BODY_SM, &detail, t.ink_muted, 0.5);
            view::text_line(
                cx.ui,
                line(97.),
                &text::BODY_SM,
                l.text("Получатель Android", "Android recipient"),
                t.ink_muted,
                0.5,
            );
            view::text_line(
                cx.ui,
                line(119.),
                &text::BODY_MD,
                &recipient.package_id,
                t.accent_text,
                0.5,
            );
            view::text_line(
                cx.ui,
                line(149.),
                &text::BODY_SM,
                l.text(
                    "Одна копия. Доступа к папке нет.",
                    "One copy. No folder access.",
                ),
                t.ink_muted,
                0.5,
            );
        } else {
            view::text_line(
                cx.ui,
                line(45.),
                &text::BODY_SM,
                l.text(
                    "Увеличьте окно или сократите имя",
                    "Enlarge the window or shorten the name",
                ),
                t.ink_muted,
                0.5,
            );
        }
        let controls = Rect::new(
            card.x + 12.,
            card.bottom() - 55.,
            (card.w - 24.).max(1.),
            43.,
        );
        let half = (controls.w - 8.) * 0.5;
        let cancel = cx
            .ui
            .button(
                id2(cx.id("apk-drop-cancel"), self.sequence),
                Rect {
                    w: if visible { half } else { controls.w },
                    ..controls
                },
                l.text("Отмена", "Cancel"),
                ButtonKind::Neutral,
                ButtonSize::Md,
                None,
            )
            .clicked;
        let approve = visible
            && cx
                .ui
                .button(
                    id2(
                        cx.id(if ready {
                            "apk-drop-once"
                        } else {
                            "apk-drop-disabled"
                        }),
                        self.sequence,
                    ),
                    Rect {
                        x: controls.right() - half,
                        w: half,
                        ..controls
                    },
                    l.text("Передать", "Share once"),
                    if ready {
                        ButtonKind::Primary
                    } else {
                        ButtonKind::Neutral
                    },
                    ButtonSize::Md,
                    None,
                )
                .clicked;
        if cx.focused && (cancel || cx.ui.input.pressed(Key::Escape)) {
            self.resolve_drop(cx, false);
        } else if approve && ready {
            self.resolve_drop(cx, true);
        }
    }
}
