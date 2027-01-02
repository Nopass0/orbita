//! Explicit user-to-APK text delivery. A sender can request the native
//! picker, but only the user can select a target, send or export a reply.
use super::*;
use crate::{apps::SharedText, system::FileSnapshot, ui::TextEdit};
use orbita_apk::TextReply;

pub(super) struct Panel {
    package: Package,
    field: TextEdit,
    rejected: bool,
    reply: Option<TextReply>,
    copied: bool,
    from_picker: Option<FileSnapshot>,
    incoming: Option<Incoming>,
    wrap_width: f32,
    lines: Vec<(usize, usize)>,
}

// Keep the exact sender and both package names visible for app-supplied
// text. A single-line editor could hide a suffix outside its viewport.
struct Incoming {
    sender: Box<crate::apps::TextSender>,
    from_lines: Vec<(usize, usize)>,
    to_lines: Vec<(usize, usize)>,
    reviewed: bool,
}

impl Panel {
    pub(super) fn set_environment(
        &mut self,
        viewport: Option<orbita_apk::Viewport>,
        battery: Option<orbita_apk::Battery>,
        network: Option<orbita_apk::Network>,
    ) {
        self.package.set_drawing_fonts(
            crate::gfx::text::ONEST_TTF,
            crate::gfx::text::JETBRAINS_MONO_TTF,
            crate::gfx::text::HAN_OTF,
        );
        self.package.set_viewport(viewport);
        self.package.set_battery(battery);
        self.package.set_network(network);
    }

    pub(super) fn new(package: Package) -> Self {
        Self {
            package,
            field: TextEdit::new(""),
            rejected: false,
            reply: None,
            copied: false,
            from_picker: None,
            incoming: None,
            wrap_width: 0.,
            lines: Vec::new(),
        }
    }

    pub(super) fn selection(package: Package, text: SharedText, stamp: FileSnapshot) -> Self {
        let mut panel = Self::new(package);
        panel.field.set(text.as_str());
        panel.incoming = text.sender.map(|sender| Incoming {
            sender,
            from_lines: Vec::new(),
            to_lines: Vec::new(),
            reviewed: false,
        });
        panel.from_picker = Some(stamp);
        panel
    }

    fn ready(&self) -> bool {
        if let Some(reply) = &self.reply {
            reply.text.as_ref().is_some_and(|text| !text.is_empty())
        } else {
            !self.rejected
                && !self.field.text.trim().is_empty()
                && self.incoming.as_ref().is_none_or(|r| r.reviewed)
        }
    }

    fn submit(&mut self, cx: &mut AppCx) -> Result<bool, Error> {
        if !cx.focused || !self.ready() {
            return Ok(false);
        }
        cx.sys.android_apply(Operation::Check, &self.package)?;
        if let Some(reply) = &self.reply {
            let output = reply.text.as_deref().ok_or(Error::State)?;
            cx.ui
                .clipboard
                .set_text(output)
                .map_err(|_| Error::Storage)?;
            self.copied = true;
            self.reply = None;
        } else {
            self.reply = Some(self.package.send_text(&self.field.text)?);
            self.incoming = None;
            self.copied = false;
        }
        self.lines.clear();
        self.wrap_width = 0.;
        self.field.set("");
        self.rejected = false;
        Ok(true)
    }

    pub(super) fn draw(
        &mut self,
        cx: &mut AppCx,
        area: Rect,
        scroll: &mut f32,
        sequence: u64,
        armed: bool,
    ) -> Option<Event> {
        use view::text_line;
        let s = cx.ui.views.packages;
        let t = cx.ui.theme;
        let l = cx.settings.language;
        let controls = Rect::new(area.x, area.bottom() - s.control, area.w, s.control);
        let content = Rect::new(
            area.x,
            area.y,
            area.w,
            (controls.y - area.y - s.gap).max(1.),
        );
        let inset = s.inset.min(16.);
        let w = (content.w - inset * 2. - 12.).max(1.);
        if !cx.focused {
            if let Some(incoming) = &mut self.incoming {
                incoming.reviewed = false;
            }
            text_line(
                cx.ui,
                content,
                &text::LABEL_MD,
                l.text("Текст скрыт", "Text hidden"),
                t.ink_muted,
                0.5,
            );
            return None;
        }
        let reply = self.reply.as_ref();
        let output = reply.and_then(|r| r.text.as_deref()).unwrap_or("");
        if reply.is_some() && self.wrap_width != w {
            self.lines = cx.ui.p.fonts.wrap(&text::MONO_MD, output, w);
            self.wrap_width = w;
        }
        let detail = if let Some(incoming) = &mut self.incoming {
            if self.wrap_width != w {
                self.lines = cx.ui.p.fonts.wrap(&text::MONO_MD, &self.field.text, w);
                incoming.from_lines =
                    cx.ui
                        .p
                        .fonts
                        .wrap(&text::MONO_SM, &incoming.sender.package, w);
                incoming.to_lines = cx
                    .ui
                    .p
                    .fonts
                    .wrap(&text::MONO_SM, &self.package.info().id, w);
                self.wrap_width = w;
                *scroll = 0.;
            }
            text::MONO_MD.line * self.lines.len() as f32
                + text::MONO_SM.line * (incoming.from_lines.len() + incoming.to_lines.len()) as f32
        } else if reply.is_some() {
            text::MONO_MD.line * self.lines.len() as f32 + s.fact
        } else {
            s.edit_height + s.fact
        };
        let h = inset * 2. + 4. * s.fact + detail + s.gap;
        let sequence = if self.incoming.is_some() {
            let size = u64::from(w.to_bits()) << 32 | u64::from(content.h.to_bits());
            id2(sequence, size)
        } else {
            sequence
        };
        let offset = cx.ui.scroll(
            id2(cx.id("android-text-sheet"), sequence),
            content,
            h,
            scroll,
        );
        cx.ui.push_clip(content, 0.);
        let frame = Rect::new(content.x, content.y - offset, content.w - 12., h);
        cx.ui.p.rect(frame, s.radius, Paint::Solid(s.sheet(t)));
        let mut row = Rect::new(frame.x + inset, frame.y + inset, w, s.fact);
        let info = self.package.info();
        text_line(cx.ui, row, &text::TITLE_MD, &info.label, t.ink, 0.);
        row.y += s.fact;
        if let Some(incoming) = &mut self.incoming {
            row.h = text::MONO_SM.line;
            for &(start, end) in &incoming.to_lines {
                cx.ui
                    .p
                    .text_in(row, &text::MONO_SM, &info.id[start..end], t.ink_muted, 0.);
                row.y += row.h;
            }
            row.y += s.gap;
            row.h = s.fact;
            text_line(
                cx.ui,
                row,
                &text::LABEL_MD,
                l.text("Отправитель", "From"),
                t.accent_text,
                0.,
            );
            row.y += row.h;
            row.h = text::MONO_SM.line;
            for &(start, end) in &incoming.from_lines {
                cx.ui.p.text_in(
                    row,
                    &text::MONO_SM,
                    &incoming.sender.package[start..end],
                    t.ink_muted,
                    0.,
                );
                row.y += row.h;
            }
            row.h = s.fact;
            text_line(
                cx.ui,
                row,
                &text::LABEL_MD,
                l.text("Текст для отправки", "Text to send"),
                t.accent_text,
                0.,
            );
            row.y += row.h;
            row.h = text::MONO_MD.line;
            for &(start, end) in &self.lines {
                cx.ui
                    .p
                    .text_in(row, &text::MONO_MD, &self.field.text[start..end], t.ink, 0.);
                row.y += row.h;
            }
            row.h = s.fact;
            text_line(
                cx.ui,
                row,
                &text::BODY_SM,
                l.text(
                    "Проверьте текст и получателя",
                    "Check the text and recipient",
                ),
                t.ink_muted,
                0.,
            );
            incoming.reviewed =
                w >= 160. && content.h >= s.fact * 2. && offset.min(*scroll) + content.h + 0.5 >= h;
        } else {
            text_line(cx.ui, row, &text::MONO_SM, &info.id, t.ink_muted, 0.);
            row.y += s.fact + s.gap;
        }
        if let Some(result) = reply {
            text_line(
                cx.ui,
                row,
                &text::LABEL_MD,
                l.text("Ответ приложения", "Application reply"),
                t.accent_text,
                0.,
            );
            row.y += row.h;
            if let Some(message) = &result.message {
                text_line(cx.ui, row, &text::BODY_SM, &message.text, t.ink_muted, 0.);
            }
            row.y += row.h;
            row.h = text::MONO_MD.line;
            for &(start, end) in &self.lines {
                cx.ui
                    .p
                    .text_in(row, &text::MONO_MD, &output[start..end], t.ink, 0.);
                row.y += row.h;
            }
            row.h = s.fact;
            text_line(
                cx.ui,
                row,
                &text::LABEL_MD,
                if output.is_empty() {
                    l.text("Нет текста для копирования", "Nothing to copy")
                } else {
                    l.text(
                        "Для вставки в Orbita нажмите «Скопировать»",
                        "Tap Copy to paste in Orbita",
                    )
                },
                t.accent_text,
                0.,
            );
        } else if self.incoming.is_none() {
            text_line(
                cx.ui,
                row,
                &text::LABEL_MD,
                l.text("Текст для приложения", "Text for this application"),
                t.accent_text,
                0.,
            );
            row.y += row.h;
            row.h = s.edit_height;
            // Keep steady frames allocation-free. Compare strings only
            // when an edit could dismiss a previous status message.
            let before = ((self.rejected || self.copied)
                && (!cx.ui.input.text.is_empty() || !cx.ui.input.keys.is_empty()))
            .then(|| self.field.text.clone());
            let (sent, rejected) = cx.ui.filtered_field(
                id2(cx.id("android-send-text"), sequence),
                row,
                &mut self.field,
                l.text("Введите текст", "Enter text"),
                None,
                512,
                &Package::accepts_share_edit,
            );
            if before.is_some_and(|prior| prior != self.field.text) {
                self.rejected = false;
                self.copied = false;
            }
            self.rejected |= rejected;
            if sent.clicked {
                cx.ui.focus = None;
                cx.ui.hide_keyboard = true;
            }
            row.y += row.h;
            row.h = s.fact;
            let (hint, ink) = if self.rejected {
                (
                    l.text("Проверьте длину и символы", "Check length and characters"),
                    t.danger,
                )
            } else if self.copied {
                (
                    l.text("Скопировано в буфер системы", "Copied to system clipboard"),
                    t.accent_text,
                )
            } else {
                (
                    l.text("Только эта строка", "Only this line will be shared"),
                    t.ink_muted,
                )
            };
            text_line(cx.ui, row, &text::BODY_SM, hint, ink, 0.);
            row.y += row.h;
            text_line(
                cx.ui,
                row,
                &text::BODY_SM,
                l.text(
                    "Не отправляйте пароли и коды",
                    "Keep passwords and codes private",
                ),
                t.ink_muted,
                0.,
            );
        }
        cx.ui.pop_clip();
        let mut x = controls.x;
        let mut event = None;
        // A press begun during the transition cannot approve the new action,
        // even if the user releases the pointer after its deadline.
        let ready = armed && self.ready();
        if !armed {
            cx.ui.anims.mark_active();
        }
        let back = (controls.w * 0.35).min(156.);
        for action in s.text_actions.iter() {
            let cancel = action == 0;
            let width = if cancel {
                back
            } else {
                controls.w - back - s.gap
            };
            let rect = Rect {
                x,
                w: width,
                ..controls
            };
            let (label, style) = if cancel {
                (l.text("Закрыть", "Close"), ButtonKind::Neutral)
            } else if self.reply.is_some() {
                (l.text("Скопировать", "Copy"), ButtonKind::Primary)
            } else {
                (l.text("Отправить", "Send"), ButtonKind::Primary)
            };
            if cancel || ready {
                let id = id2(
                    cx.id(if cancel {
                        "android-text-close"
                    } else {
                        "android-text-submit"
                    }),
                    sequence,
                );
                if cx
                    .ui
                    .button(id, rect, label, style, ButtonSize::Md, None)
                    .clicked
                {
                    event = Some(if cancel {
                        Event::Back
                    } else {
                        Event::ShareText
                    });
                }
            } else {
                cx.ui.p.rect(
                    rect,
                    s.radius.min(rect.h * 0.5),
                    Paint::Solid(t.stroke_subtle),
                );
                text_line(cx.ui, rect, &text::LABEL_MD, label, t.ink_muted, 0.5);
            }
            x += width + s.gap;
        }
        event
    }
}

impl Android {
    pub(super) fn request_text_share(
        &mut self,
        cx: &mut AppCx,
        line: orbita_apk::ShareText,
    ) -> Result<(), Error> {
        if !cx.focused
            || self.offer.is_some()
            || self.link.is_some()
            || self.visibility.is_some()
            || self.picker.is_some()
            || self.web.is_some()
            || self.web_prompt.is_some()
        {
            return Err(Error::State);
        }
        let sender = self
            .receiver
            .as_ref()
            .and_then(|receiver| receiver.text_sender(cx.sys))
            .ok_or(Error::Changed)?;
        let mut text = SharedText::new(line.as_str().into()).ok_or(Error::State)?;
        text.sender = Some(Box::new(sender));
        self.archive = None;
        self.armed_at = cx.ui.now + 0.55;
        self.sequence = self.sequence.wrapping_add(1);
        cx.ui.active = None;
        cx.ui.focus = None;
        cx.ui.hide_keyboard = true;
        cx.requests.push(Request::ShareText(text));
        Ok(())
    }

    pub(super) fn send_selection(&mut self, cx: &mut AppCx) -> Result<(), Error> {
        let Page::TextShare(panel) = &mut self.page else {
            return Ok(());
        };
        if !cx.focused || !panel.ready() {
            return Ok(());
        }
        let path = installed_path(&panel.package.info().id).ok_or(Error::Storage)?;
        if let Some(stamp) = panel.from_picker
            && cx.sys.share_snapshot(&path) != Some(stamp)
        {
            return Err(Error::Changed);
        }
        if let Some(incoming) = &panel.incoming
            && !incoming.sender.current(cx.sys)
        {
            return Err(Error::Changed);
        }
        if panel.package.share_only() {
            if !panel.submit(cx)? {
                return Ok(());
            }
            self.entered = None;
            self.scroll = 0.;
            self.sequence = self.sequence.wrapping_add(1);
        } else {
            // No launch argument or unsolicited intent is allowed to start
            // an interactive receiver. The shell must have supplied a selection.
            if panel.from_picker.is_none() || !panel.package.accepts_text() {
                return Err(Error::Changed);
            }
            cx.sys.android_apply(Operation::Check, &panel.package)?;
            let Page::TextShare(panel) = core::mem::take(&mut self.page) else {
                return Err(Error::State);
            };
            let package = panel.package;
            let signer = package.signature();
            let label = package.info().label.clone();
            let receiver = drops::Recipient::capture(cx.sys, &path, &package.info().id, None)
                .ok_or(Error::Changed)?;
            let activity = package.launch_text(&panel.field.text)?;
            self.set(Page::Running {
                label,
                activity,
                editors: runner::Editors::default(),
            });
            self.receiver = Some(receiver);
            self.camera.bind(signer);
        }
        self.armed_at = cx.ui.now + 0.55;
        cx.ui.focus = None;
        cx.ui.hide_keyboard = true;
        Ok(())
    }
}

impl Packages {
    /// Create a dedicated pending review. There is no URI or launch
    /// argument capable of delivering text or confirming it from a script.
    pub(crate) fn receive_text(
        path: &str,
        stamp: FileSnapshot,
        text: SharedText,
        sys: &mut dyn SystemPort,
    ) -> Option<Self> {
        if !text.current(sys) || sys.share_snapshot(path) != Some(stamp) {
            return None;
        }
        let mut app = Self::new(Some(path), sys);
        let Page::Loading(job) = &mut app.android.page else {
            return None;
        };
        if job.path != path || job.remove {
            return None;
        }
        job.sent_text = Some((text, stamp));
        Some(app)
    }

    pub(crate) fn revoke_text(&mut self) {
        let pending = match &self.android.page {
            Page::Loading(job) => job.sent_text.is_some(),
            Page::TextShare(panel) => panel.from_picker.is_some(),
            _ => false,
        };
        if pending {
            self.android.set(Page::Hidden);
        }
    }
}
