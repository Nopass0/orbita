//! A nearby transfer is deliberately separate from the desktop clipboard.
//! Transport input is untrusted. Only a local, fresh press accepts a file.
use super::*;
use crate::system::{FileSnapshot, nearby as files};
use crate::ui::{ButtonKind, ButtonSize, Segment};
use orbita_mobile::nearby::{MAX_BYTES, Mode, State, Status as Peer};

#[derive(Default)]
pub(super) struct Sharing {
    last: Option<Peer>,
    sheet: Option<Sheet>,
}

struct Sheet {
    file: Option<(String, FileSnapshot)>,
    preparing: Option<files::Outgoing>,
    error: Option<&'static str>,
    start: f64,
    closing: Option<f64>,
}

impl Sheet {
    fn new(now: f64) -> Self {
        Self {
            file: None,
            preparing: None,
            error: None,
            start: now,
            closing: None,
        }
    }

    fn close(&mut self, now: f64) {
        self.closing.get_or_insert(now);
    }
}

impl Sharing {
    pub(super) fn visible(&self) -> bool {
        self.sheet.is_some()
    }
}

impl Desktop {
    pub(super) fn revoke_sharing(&mut self) {
        if let Some(link) = self.sys.nearby() {
            link.disable();
        }
        self.sharing = Sharing::default();
    }

    fn airplane(&self) -> bool {
        self.stats.devices.radio.is_some_and(|r| r.airplane)
    }

    pub(super) fn show_sharing(&mut self, path: Option<String>) {
        let l = self.settings.language;
        let Some(link) = self.sys.nearby() else {
            return;
        };
        let mut peer = link.status();
        if !peer.online {
            return;
        }
        if path.is_some() && finished(&peer.state) {
            link.acknowledge();
            peer = link.status();
        }
        let mut sheet = Sheet::new(self.ui.now);
        if let Some(path) = path.filter(|_| peer.state == State::Idle) {
            let stamp = files::source(&path).and_then(|_| self.sys.share_snapshot(&path));
            match stamp {
                Some(stamp) if stamp.size() > MAX_BYTES as u64 => {
                    sheet.error = Some(l.text("Размер файла больше 4 МиБ", "File exceeds 4 MiB"))
                }
                Some(stamp) => sheet.file = Some((path, stamp)),
                None => sheet.error = Some(l.text("Файл недоступен", "File unavailable")),
            }
        }
        self.ui.popup = None;
        self.ui.active = None;
        self.cancel_phone_gesture();
        self.sharing.last = Some(peer);
        self.sharing.sheet = Some(sheet);
        self.ui.anims.mark_active();
    }

    // Inspect a scalar revision on idle frames. The driver pumps the link
    // without repainting, and never borrows the active user's volume.
    pub(super) fn poll_sharing(&mut self) {
        let airplane = self.airplane();
        if let Some(sheet) = &mut self.sharing.sheet {
            if let (Some(job), Some((path, _))) = (&mut sheet.preparing, &sheet.file) {
                if airplane
                    && self
                        .sharing
                        .last
                        .as_ref()
                        .is_some_and(|s| s.mode == Some(Mode::Bluetooth))
                {
                    sheet.preparing = None;
                } else {
                    match job.poll(self.sys.as_mut(), path) {
                        Ok(true) => sheet.preparing = None,
                        Ok(false) => self.ui.anims.mark_active(),
                        Err(_) => {
                            sheet.preparing = None;
                            sheet.file = None;
                            sheet.error = Some(self.settings.language.text(
                                "Файл или соединение изменились",
                                "File or connection changed",
                            ));
                        }
                    }
                }
            }
        }
        let Some(link) = self.sys.nearby() else {
            if self.sharing.last.is_some() {
                self.sharing = Sharing::default();
            }
            return;
        };
        let before = self.sharing.last.as_ref();
        if airplane && before.is_some_and(|s| s.mode == Some(Mode::Bluetooth)) {
            link.disable();
        }
        if before.is_some_and(|p| p.revision == link.revision()) {
            return;
        }
        let mut peer = link.status();
        if airplane && peer.mode == Some(Mode::Bluetooth) {
            link.disable();
            peer = link.status();
        }
        let l = self.settings.language;
        if matches!(peer.state, State::Incoming { .. }) {
            // A replacement offer must never inherit an armed accept button,
            // even if the new name, size and station are identical.
            self.show_sharing(None);
            return;
        }
        let mut close = false;
        let mut notice = None;
        if matches!(peer.state, State::Received { .. }) {
            match files::save_received(self.sys.as_mut()) {
                Ok(path) => {
                    let name = path.rsplit('/').next().unwrap_or(&path);
                    notice = Some(
                        Notice::new(
                            l.text("Сохранено в Загрузки", "Saved to Downloads"),
                            name,
                            Status::Success,
                        )
                        .with_file(&path),
                    );
                    for w in &mut self.windows {
                        if let App::Files(view) = &mut w.app {
                            if view.path == files::DOWNLOADS {
                                view.reload(self.sys.as_mut());
                            }
                        }
                    }
                }
                Err(_) => {
                    notice = Some(Notice::new(
                        l.text("Передача рядом", "Share nearby"),
                        l.text("Не удалось сохранить копию", "Could not save a copy"),
                        Status::Danger,
                    ))
                }
            }
            close = true;
        } else if finished(&peer.state) {
            let ok = peer.state == State::Sent;
            let title = l.text("Передача рядом", "Share nearby");
            let reason = match peer.state {
                State::Sent => l.text("Получатель сохранил файл", "File saved by recipient"),
                State::Declined => {
                    l.text("Получатель отклонил файл", "Recipient declined the file")
                }
                State::Cancelled => l.text("Передача отменена", "Transfer cancelled"),
                State::Disconnected => l.text("Связь прервана", "Connection lost"),
                _ => l.text("Не удалось передать файл", "Transfer failed"),
            };
            notice = Some(Notice::new(
                title,
                reason,
                if ok { Status::Success } else { Status::Warning },
            ));
            close = true;
        } else if !peer.online || (peer.mode.is_none() && before.is_some_and(|p| busy(&p.state))) {
            close = true;
        }
        if let Some(notice) = notice {
            self.notify(notice);
        }
        if close {
            if let Some(link) = self.sys.nearby() {
                link.acknowledge();
                peer = link.status();
            }
            if let Some(sheet) = self.sharing.sheet.as_mut() {
                sheet.close(self.ui.now);
            }
        }
        self.sharing.last = Some(peer);
        self.ui.anims.mark_active();
    }
}

fn finished(s: &State) -> bool {
    matches!(
        s,
        State::Sent | State::Declined | State::Cancelled | State::Disconnected | State::Failed
    )
}
fn busy(s: &State) -> bool {
    !finished(s) && !matches!(s, State::Idle)
}

#[derive(Clone, Copy, PartialEq)]
enum Choice {
    None,
    Close,
    Mode(Option<Mode>),
    Pick,
    Send,
    Reject,
    Accept,
    Cancel,
}

fn label(ui: &mut Ui, r: Rect, font: &tokens::TextStyle, value: &str, ink: Color) {
    let line = ui.p.ellipsize(font, value, r.w.max(1.));
    ui.p.text_in(r, font, &line, ink, 0.5);
}

fn size(bytes: usize, l: Language) -> String {
    if bytes >= 1024 * 1024 {
        format!(
            "{:.1} {}",
            bytes as f32 / (1024. * 1024.),
            l.text("МиБ", "MiB")
        )
    } else if bytes >= 1024 {
        format!("{:.1} {}", bytes as f32 / 1024., l.text("КиБ", "KiB"))
    } else {
        format!("{bytes} {}", l.text("Б", "B"))
    }
}

// Even the shortest supported landscape surface needs two distinct
// confirmation targets. Keep the action row fixed while the text changes.
impl Sheet {
    fn paint(&self, ui: &mut Ui, r: Rect, p: &Peer, l: Language) -> Choice {
        let t = ui.theme;
        let x = r.x + 18.;
        let w = r.w - 36.;
        let line = |dy, h| Rect::new(x, r.y + dy, w, h);
        let controls = line(r.h - 62., 44.);
        let busy = busy(&p.state) || self.preparing.is_some();
        let incoming = matches!(p.state, State::Incoming { .. });
        let close = ui
            .icon_button(
                id("share-dismiss"),
                Rect::new(r.right() - 51., r.y + 7., 44., 44.),
                Icon::IClose,
                false,
            )
            .clicked
            || ui.input.pressed(Key::Escape);
        if close {
            return if incoming {
                Choice::Reject
            } else {
                Choice::Close
            };
        }
        let title = if incoming {
            l.text("Принять файл?", "Accept file?")
        } else {
            l.text("Передача рядом", "Share nearby")
        };
        label(
            ui,
            line(13., 30.).center_box(w - 54., 30.),
            &text::TITLE_MD,
            title,
            t.ink,
        );

        let track = line(57., 44.);
        let mode = match p.mode {
            None => 0,
            Some(Mode::Bluetooth) => 1,
            Some(Mode::Usb) => 2,
        };
        let options = [
            Segment::new(l.text("Выкл.", "Off"), None),
            Segment::new("Bluetooth", None),
            Segment::new("USB", None),
        ];
        let hold = busy.then(|| ui.hold_input());
        let next = ui.liquid_segments(id("nearby-mode"), track, &options, mode);
        if let Some(input) = hold {
            ui.resume_input(input)
        } else if let Some(index) = next {
            return Choice::Mode(match index {
                1 => Some(Mode::Bluetooth),
                2 => Some(Mode::Usb),
                _ => None,
            });
        }

        let device = p.peer.as_deref().unwrap_or_else(|| {
            if !p.online {
                l.text("Нет подключения", "Disconnected")
            } else if p.mode.is_none() {
                l.text("Обмен выключен", "Sharing is off")
            } else if p.mode == Some(Mode::Usb) && !p.cable {
                l.text("Подключите USB", "Connect USB")
            } else if !p.connected {
                l.text("Второй телефон не в сети", "Other phone is offline")
            } else {
                l.text("Поиск устройств…", "Searching…")
            }
        });
        let mid = controls.y - track.bottom();
        let art = (mid - 82.).clamp(0., 58.);
        let gap = ((mid - art - 68.) / 3.).max(1.);
        let y = track.bottom() + gap;
        let tone = if p.peer.is_some() {
            t.accent
        } else {
            t.ink_muted
        };
        if art >= 24. {
            let a = Rect::new(x, y, w, art).center_box(art, art);
            ui.p.rect(a, art / 2., Paint::Solid(tone.fade(0.13)));
            ui.icon(
                if incoming {
                    Icon::IDownload
                } else if p.mode == Some(Mode::Usb) {
                    Icon::ILink
                } else {
                    Icon::IShare
                },
                a.center_box(art * 0.54, art * 0.54),
                tone,
            );
        }
        let row = |offset, h| Rect::new(x, y + art + gap + offset, w, h);
        label(ui, row(0., 22.), &text::TITLE_SM, device, t.ink);
        let detail = match &p.state {
            State::Incoming { name, size: bytes } | State::Offered { name, size: bytes } => {
                format!("{} · {}", size(*bytes, l), name)
            }
            State::Sending { .. } => String::from(l.text("Отправка…", "Sending…")),
            State::Receiving { .. } | State::Received { .. } => {
                String::from(l.text("Получение…", "Receiving…"))
            }
            _ if self.preparing.is_some() => String::from(l.text("Чтение файла…", "Reading file…")),
            _ if self.file.is_some() => {
                let (path, stamp) = self.file.as_ref().unwrap();
                format!(
                    "{} · {}",
                    size(stamp.size() as usize, l),
                    path.rsplit('/').next().unwrap_or(path)
                )
            }
            _ if p.mode.is_none() => String::from(l.text(
                "Выберите канал на обоих телефонах",
                "Choose a link on both phones",
            )),
            _ if p.mode == Some(Mode::Usb) && !p.cable => {
                String::from(l.text("Подключите кабель в меню ВМ", "Attach the cable in the VM"))
            }
            _ if p.peer.is_none() => String::from(l.text(
                "Выберите тот же канал на втором",
                "Select the same link on the other phone",
            )),
            _ => String::from(l.text(
                "Удерживайте файл в Проводнике",
                "Hold a file in Files to share it",
            )),
        };
        label(ui, row(22., 20.), &text::LABEL_13, &detail, t.ink);
        let progress = match p.state {
            State::Sending { done, size } | State::Receiving { done, size } => Some((done, size)),
            _ => self.preparing.as_ref().map(files::Outgoing::progress),
        };
        if let Some((done, total)) = progress {
            let value = (done as f32 / total.max(1) as f32).clamp(0., 1.);
            let (bar, number) = row(44., 20.).split_right(50.);
            let bar = bar.center_box(bar.w, 6.);
            ui.p.rect(bar, 3., Paint::Solid(t.stroke_subtle));
            if value > 0. {
                ui.p.rect(
                    Rect {
                        w: bar.w * value,
                        ..bar
                    },
                    3.,
                    Paint::Solid(t.accent),
                );
            }
            label(
                ui,
                number,
                &text::LABEL_SM,
                &format!("{}%", (value * 100.) as u32),
                t.ink_muted,
            );
        } else {
            let note = if incoming {
                l.text("В папку «Загрузки»", "Save to Downloads")
            } else if matches!(p.state, State::Offered { .. }) {
                l.text("Ожидаем подтверждения", "Waiting for approval")
            } else {
                l.text("Виртуальная связь · до 4 МиБ", "Virtual link · up to 4 MiB")
            };
            label(
                ui,
                row(44., 20.),
                &text::BODY_SM,
                self.error.unwrap_or(note),
                if self.error.is_some() {
                    t.danger
                } else {
                    t.ink_muted
                },
            );
        }

        // Each new offer has its own action identity. A release from a
        // button that just moved is never a confirmation for the new one.
        let mut button = |key, r: Rect, caption: &str, kind| {
            ui.button(key, r, caption, kind, ButtonSize::Md, None)
                .clicked
        };
        if incoming {
            let width = (controls.w - 10.) / 2.;
            let left = Rect {
                w: width,
                ..controls
            };
            let right = Rect {
                x: controls.right() - width,
                w: width,
                ..controls
            };
            if button(
                id2(id("share-refuse"), p.revision),
                left,
                l.text("Отклонить", "Decline"),
                ButtonKind::Neutral,
            ) {
                return Choice::Reject;
            }
            if button(
                id2(id("share-receive"), p.revision),
                right,
                l.text("Принять", "Accept"),
                ButtonKind::Primary,
            ) {
                return Choice::Accept;
            }
        } else if busy {
            if button(
                id("share-cancel"),
                controls,
                l.text("Отменить", "Cancel"),
                ButtonKind::Danger,
            ) {
                return Choice::Cancel;
            }
        } else if self.file.is_some() && p.peer.is_some() {
            if button(
                id2(id("share-send"), p.revision),
                controls,
                l.text("Отправить", "Send"),
                ButtonKind::Primary,
            ) {
                return Choice::Send;
            }
        } else if p.peer.is_some() {
            if button(
                id("share-pick"),
                controls,
                l.text("Открыть Проводник", "Open Files"),
                ButtonKind::Primary,
            ) {
                return Choice::Pick;
            }
        } else if button(
            id("share-close"),
            controls,
            l.text("Готово", "Done"),
            ButtonKind::Neutral,
        ) {
            return Choice::Close;
        }
        Choice::None
    }
}

impl Desktop {
    pub(super) fn draw_sharing(&mut self) {
        let Some(mut sheet) = self.sharing.sheet.take() else {
            return;
        };
        let Some(peer) = self.sharing.last.as_ref() else {
            return;
        };
        let l = self.settings.language;
        let style = self.skin.style;
        let phone = self.phone.is_some();
        let blocked = self.airplane();
        let ui = &mut self.ui;
        let now = ui.now;
        let duration = if ui.look.animations {
            style.customize_duration as f64
        } else {
            0.
        };
        let level = if let Some(start) = sheet.closing {
            if duration <= 0. || now - start >= duration * 0.66 {
                return;
            }
            1. - Ease::Soft.apply(((now - start) / (duration * 0.66)).clamp(0., 1.) as f32)
        } else if duration > 0. {
            Ease::Out.apply(((now - sheet.start) / duration).clamp(0., 1.) as f32)
        } else {
            1.
        };
        let screen = ui.primary_screen();
        ui.layer(66_000, screen);
        if level < 1. {
            ui.anims.mark_active();
        }
        let width = (screen.w - 20.).min(style.center_width.max(350.) + 12.);
        let h = (screen.h - 16.).min(350.);
        let y = if phone {
            (screen.bottom() - h - 20.).max(screen.y + 8.)
        } else {
            screen.center().y - h / 2.
        };
        let r = Rect::new(screen.center().x - width / 2., y, width, h);
        ui.p.push_opacity(level);
        ui.p.rect(screen, 0., Paint::Solid(Color::BLACK.fade(0.34)));
        ui.p.push_transform(
            r.center(),
            0.96 + 0.04 * level,
            Vec2::new(0., (1. - level) * if phone { 112. } else { 26. }),
        );
        let mut glass = ui.menu_style();
        glass.fill = ui.theme.surface_base.with_alpha(style.center_edit_opacity);
        let shadows = ui.menu_shadow();
        ui.p.glass(r, style.center_edit_radius + 6., &glass, &shadows);
        let hold = (level < 0.93 || sheet.closing.is_some()).then(|| ui.hold_input());
        let choice = sheet.paint(ui, r, peer, l);
        ui.p.pop_transform();
        ui.p.pop_opacity();
        if let Some(h) = hold {
            ui.resume_input(h);
        } else if let Some(link) = self.sys.nearby() {
            // Keep the checked revision across render and dispatch, including
            // hotplug between two pointer events.
            if link.revision() == peer.revision {
                match choice {
                    Choice::None => {}
                    Choice::Mode(Some(Mode::Bluetooth)) if blocked => {
                        sheet.error =
                            Some(l.text("Выключите режим полёта", "Turn off airplane mode"));
                    }
                    Choice::Mode(mode) => {
                        let mut device = String::from("Orbita");
                        if let Some(station) = link.station() {
                            device.push(' ');
                            device.push(station);
                        }
                        sheet.error = link.configure(mode, &device).err();
                    }
                    Choice::Close => sheet.close(now),
                    Choice::Pick => {
                        self.requests
                            .push(Request::Open(AppKind::Files, Some("/home/user".into())));
                        sheet.close(now);
                    }
                    Choice::Send => {
                        if let Some((_, stamp)) = sheet.file.as_ref() {
                            sheet.preparing = Some(files::Outgoing::new(*stamp, peer.revision));
                            sheet.error = None;
                        }
                    }
                    Choice::Cancel => {
                        sheet.preparing = None;
                        link.cancel();
                        sheet.close(now);
                    }
                    Choice::Reject => {
                        link.reject();
                        sheet.close(now);
                    }
                    Choice::Accept => {
                        if link.accept().is_err() {
                            sheet.error = Some(l.text("Файл недоступен", "File unavailable"));
                        }
                    }
                }
                if choice != Choice::None {
                    ui.anims.mark_active();
                }
            }
        }
        self.sharing.sheet = Some(sheet);
    }
}
