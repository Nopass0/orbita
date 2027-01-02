//! One drag, one explicit grant, one immutable snapshot. The running DEX
//! never receives the source path or a handle into the guest filesystem.
use super::*;
use crate::{
    apps::camera::Work as PhotoJob,
    gfx::bitmap::photos::{Output, Task},
    system::FileSnapshot,
};
use orbita_apk::{APK_MIME, MAX_DROP_BYTES};

#[derive(Clone)]
pub(super) struct Recipient {
    path: String,
    package_id: String,
    logo: Option<icon_pack::Tile>,
    stamp: FileSnapshot,
}

impl Recipient {
    pub(super) fn capture(
        sys: &dyn SystemPort,
        path: &str,
        id: &str,
        logo: Option<icon_pack::Tile>,
    ) -> Option<Self> {
        Some(Self {
            path: path.into(),
            package_id: id.into(),
            logo,
            stamp: sys.share_snapshot(path)?,
        })
    }

    pub(super) fn current_id(&self, sys: &dyn SystemPort) -> Option<&str> {
        self.current(sys).then_some(self.package_id.as_str())
    }

    pub(super) fn text_sender(&self, sys: &dyn SystemPort) -> Option<crate::apps::TextSender> {
        Some(crate::apps::TextSender {
            package: self.current_id(sys)?.into(),
            stamp: self.stamp,
        })
    }

    fn current(&self, sys: &dyn SystemPort) -> bool {
        sys.share_snapshot(&self.path) == Some(self.stamp)
    }
}

const COPY_STEP: usize = 64 * 1024;

pub(super) struct Offer {
    attachment: bool,
    path: String,
    mime: &'static str,
    stamp: FileSnapshot,
    opened: Option<f64>,
    copying: Option<Vec<u8>>,
    decoding: Option<(Arc<Vec<u8>>, PhotoJob)>,
    reviewing: Option<(Box<Job>, f64)>,
}

impl Offer {
    pub(super) fn attachment(path: String, mime: &'static str, stamp: FileSnapshot) -> Self {
        Self {
            path,
            mime,
            stamp,
            attachment: true,
            opened: None,
            copying: None,
            decoding: None,
            reviewing: None,
        }
    }
}

pub(super) fn extension(path: &str) -> Option<&str> {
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
    Some(filename.rsplit_once('.')?.1)
}

pub(super) fn mime_type(path: &str) -> Option<&'static str> {
    let ext = extension(path)?;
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
    /// Revoke an outstanding consent dialog before hiding the user session.
    pub(crate) fn revoke_drop(&mut self) {
        // Focus can move away and back without an intervening installer
        // frame. Do not keep a confirmed but unfinished DEX operation.
        #[cfg(feature = "stream-launch")]
        if self.android.stream.linking() || self.android.stream.scanning() {
            self.android.set(Page::Failed(Error::Changed));
        }
        self.android.revoke_console_input();
        self.android.approved_download = None;
        self.android.approved_visit = None;
        self.android.revoke_archive();
        self.android.revoke_camera();
        self.android.revoke_notices();
        self.android.revoke_sensors();
        self.android.picker = None;
        self.android.visibility = None;
        self.android.attachment = None;
        if let Page::Running { activity, .. } = &mut self.android.page {
            activity.reset_keys();
            activity.revoke_media();
        }
        let offer = self.android.offer.take();
        let link = self.android.link.take();
        if offer.is_some() || link.is_some() {
            self.android.sequence = self.android.sequence.wrapping_add(1);
            self.android.entered = None;
        }
    }

    /// A preview may reject a path by shape alone. No icon, thumbnail,
    /// MIME sniffing or file contents are requested from the filesystem.
    pub(crate) fn can_offer_path(path: &str) -> bool {
        mime_type(path).is_some()
    }

    /// A separate type of recipient. No Android intent, receiver or
    /// file descriptor is created for a window document.
    pub(crate) fn accepts_window_document(&self, sequence: u64) -> bool {
        self.android.sequence == sequence
            && self.android.offer.is_none()
            && self.android.link.is_none()
            && matches!(&self.android.page, Page::Console(panel) if panel.accepts_document())
    }

    pub(crate) fn offer_window_document(
        &mut self,
        sequence: u64,
        path: &str,
        sys: &dyn SystemPort,
        now: f64,
    ) -> bool {
        if !self.accepts_window_document(sequence) {
            return false;
        }
        let Page::Console(panel) = &self.android.page else {
            return false;
        };
        let Some(next) = panel.with_document(path, sys) else {
            return false;
        };
        // A fresh sequence prevents the pointer release, a pending click
        // or a prior approval from launching this new file selection.
        self.android.set(Page::Console(next));
        self.android.armed_at = now + 0.42;
        true
    }

    /// A live Android listener is the only eligible recipient.
    pub fn accepts_drop(&self) -> bool {
        self.android.offer.is_none()
            && self.android.link.is_none()
            && self.android.receiver.is_some()
            && matches!(&self.android.page, Page::Running { activity, .. } if activity.accepts_drop())
    }

    /// Keep the icon reviewed by the user. Reuse its existing bitmap.
    pub(crate) fn share_logo(&self) -> Option<icon_pack::Tile> {
        self.android.receiver.as_ref()?.logo.clone()
    }

    /// Borrow the reviewed icon only from the exact sender. Closing or
    /// replacing the window releases the pixels even if a card remains.
    pub(crate) fn android_notice_logo(
        &self,
        package: &str,
        stamp: FileSnapshot,
    ) -> Option<&icon_pack::Tile> {
        let sender = self.android.receiver.as_ref()?;
        if sender.package_id == package && sender.stamp == stamp {
            sender.logo.as_ref()
        } else {
            None
        }
    }

    /// Borrow identity for the system chooser only. The window ID is also
    /// required when matching a selection to a still running Activity.
    pub(crate) fn share_recipient(
        &self,
        sys: &dyn SystemPort,
    ) -> Option<(&str, &str, FileSnapshot, u64)> {
        let Page::Running { label, .. } = &self.android.page else {
            return None;
        };
        let receiver = self.android.receiver.as_ref()?;
        (self.accepts_drop() && receiver.current(sys)).then_some((
            label,
            &receiver.package_id,
            receiver.stamp,
            self.android.sequence,
        ))
    }

    /// Called after release, not during hover. Only read file metadata until
    /// the user confirms this particular file for this particular Activity.
    pub fn offer_drop(&mut self, paths: &[String], sys: &mut dyn SystemPort) -> Result<(), String> {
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
            return Err("Для Android допустим файл до 4 МиБ".into());
        }
        self.android.sequence = self.android.sequence.wrapping_add(1);
        self.android.offer = Some(Offer {
            attachment: false,
            path: path.clone(),
            mime,
            stamp,
            opened: None,
            copying: None,
            decoding: None,
            reviewing: None,
        });
        Ok(())
    }
}

impl Android {
    fn deliver_step(
        &mut self,
        offer: &mut Offer,
        sys: &mut dyn SystemPort,
        now: f64,
    ) -> Result<Option<bool>, Error> {
        let Page::Running { activity, .. } = &mut self.page else {
            return Err(Error::State);
        };
        let accepts = if offer.attachment {
            activity
                .media_request()
                .is_some_and(|req| req.accepts(offer.mime))
        } else {
            activity.accepts_drop()
        };
        if !accepts
            || !self.receiver.as_ref().is_some_and(|r| r.current(sys))
            || sys.share_snapshot(&offer.path) != Some(offer.stamp)
        {
            return Err(Error::Changed);
        }
        let data = offer.copying.get_or_insert_with(Vec::new);
        let mut image = None;
        if offer.decoding.is_none() && offer.reviewing.is_none() {
            let done = offer
                .stamp
                .read_step_bounded(sys, &offer.path, data, COPY_STEP)
                .map_err(|_| Error::Changed)?;
            if !done {
                return Ok(None);
            }
            if offer.mime == APK_MIME {
                if !offer.attachment
                    || !content::download(&offer.path)
                    || data.len() as u64 != offer.stamp.size()
                    || data.len() > MAX_DROP_BYTES
                {
                    return Err(Error::Changed);
                }
                let job = Job {
                    path: offer.path.clone(),
                    work: Work::Ready(Arc::new(core::mem::take(data))),
                    sent_text: None,
                    target: None,
                    remove: false,
                    candidate: None,
                };
                offer.reviewing = Some((Box::new(job), now));
            }
            if offer.attachment && offer.mime.starts_with("image/") && activity.wants_media_bitmap()
            {
                // Only share the confirmed bytes. The photo worker cannot
                // open a pathname or fetch a later version of the file.
                let bytes = Arc::new(core::mem::take(data));
                let work = PhotoJob::new(Task::AndroidImage(Arc::clone(&bytes)));
                offer.decoding = Some((bytes, work));
            }
        }
        if let Some((job, since)) = offer.reviewing.as_mut() {
            if now < *since || now - *since > 45. {
                return Err(Error::Budget);
            }
            let Poll::Ready(result) = job.poll(sys) else {
                return Ok(None);
            };
            let package = result?;
            let owner = self
                .receiver
                .as_ref()
                .filter(|r| r.current(sys))
                .ok_or(Error::Changed)?;
            if sys.share_snapshot(&offer.path) != Some(offer.stamp) {
                return Err(Error::Changed);
            }
            activity.archive_result(&package)?;
            if activity.needs_save() {
                sys.android_save(activity)?;
            }
            self.archive = activity.retains_archive().then(|| {
                archive::Selection::new(
                    offer.path.clone(),
                    offer.stamp,
                    owner.clone(),
                    package,
                    job.target,
                )
            });
            self.attachment = None;
            return Ok(Some(true));
        }
        if let Some((_, job)) = offer.decoding.as_mut() {
            let Poll::Ready(output) = job.pump(sys, now) else {
                return Ok(None);
            };
            let (bytes, work) = offer.decoding.take().ok_or(Error::State)?;
            drop(work);
            *data = Arc::try_unwrap(bytes).map_err(|_| Error::State)?;
            if let Some(Output::Card(picture)) = output {
                image = Some(picture);
            }
        }
        if sys.share_snapshot(&offer.path) != Some(offer.stamp)
            || !self.receiver.as_ref().is_some_and(|r| r.current(sys))
        {
            return Err(Error::Changed);
        }
        // Move the only allocation into the event. DEX cannot observe a
        // partial prefix and the URI expires at the end of the callback.
        if offer.attachment {
            let picture = image
                .as_ref()
                .and_then(|(_, surface)| surface.android_media_bitmap());
            let name = offer.path.rsplit('/').next().ok_or(Error::Changed)?;
            activity.media_document(name, offer.mime, core::mem::take(data), picture)?;
            self.attachment = activity.media_view().and(image);
            if activity.needs_save() {
                sys.android_save(activity)?;
            }
            Ok(Some(true))
        } else {
            activity
                .drop_file(offer.mime, core::mem::take(data))
                .map(Some)
        }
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
        let Some(mut offer) = self.offer.take() else {
            return;
        };
        if offer.copying.is_none() || !allow {
            self.sequence = self.sequence.wrapping_add(1);
            self.entered = None;
            cx.ui.active = None;
            cx.ui.focus = None;
        }
        self.armed_at = cx.ui.now + 0.32;
        cx.ui.anims.mark_active();
        if !allow {
            if offer.attachment {
                self.cancel_selection(cx);
            }
            return;
        }
        let l = cx.settings.language;
        let result = self.deliver_step(&mut offer, cx.sys, cx.ui.now);
        let why = match result {
            Ok(None) => {
                self.offer = Some(offer);
                return;
            }
            Ok(Some(true)) => return,
            Ok(Some(false)) => l.text(
                "Экран отклонил этот тип файла",
                "This screen declined the file type",
            ),
            Err(Error::Changed) => {
                l.text("Файл или получатель изменился", "File or recipient changed")
            }
            Err(error) if offer.mime == APK_MIME => error.describe(l == Language::Russian),
            Err(_) => l.text(
                "Получатель не смог прочитать копию",
                "The receiver could not read the copy",
            ),
        };
        if offer.attachment {
            self.cancel_selection(cx);
        }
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
        let copying = offer.copying.is_some();
        if !cx.focused && copying {
            self.offer = None;
            self.sequence = self.sequence.wrapping_add(1);
            return;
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
        let title = if offer.reviewing.is_some() {
            l.text("Проверка подписи APK", "Verifying APK signature")
        } else if offer.decoding.is_some() {
            l.text("Открываем фото", "Opening photo")
        } else if copying {
            l.text("Подготовка копии", "Preparing copy")
        } else if offer.mime == APK_MIME {
            l.text("Передать копию APK?", "Share an APK copy?")
        } else {
            l.text("Передать копию?", "Share a copy?")
        };
        view::text_line(cx.ui, line(12.), &text::TITLE_MD, title, t.ink, 0.5);
        let filename = offer.path.rsplit('/').next().unwrap_or("");
        let detail = format!(
            "{} · {} {}",
            if offer.mime == APK_MIME {
                "APK"
            } else {
                offer.mime
            },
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
            if let Some(data) = &offer.copying {
                let fraction = if offer.decoding.is_some() || offer.reviewing.is_some() {
                    1.
                } else {
                    data.len() as f32 / offer.stamp.size().max(1) as f32
                };
                let line = line(149.);
                let (progress, percent) = line.split_right(51.);
                let track = progress.inset_xy(4., 9.);
                cx.ui.p.rect(track, 3., Paint::Solid(t.stroke_default));
                cx.ui.p.rect(
                    Rect {
                        w: track.w * fraction,
                        ..track
                    },
                    3.,
                    Paint::Solid(t.accent),
                );
                view::text_line(
                    cx.ui,
                    percent,
                    &text::BODY_SM,
                    &format!("{}%", (fraction * 100.) as u32),
                    t.accent_text,
                    1.,
                );
            } else {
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
            }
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
        let cancel_key = id2(cx.id("apk-drop-cancel"), self.sequence);
        let cancel = cx
            .ui
            .button(
                cancel_key,
                Rect {
                    w: if visible && !copying {
                        half
                    } else {
                        controls.w
                    },
                    ..controls
                },
                l.text("Отмена", "Cancel"),
                ButtonKind::Neutral,
                ButtonSize::Md,
                None,
            )
            .clicked;
        let approve = visible
            && !copying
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
        if cx.focused && (cancel || cx.ui.input.pressed(Key::Escape) || (copying && !visible)) {
            self.resolve_drop(cx, false);
        } else if ready && cx.ui.active != Some(cancel_key) && (approve || copying) {
            self.resolve_drop(cx, true);
        }
    }
}
