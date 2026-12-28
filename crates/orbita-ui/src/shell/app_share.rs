//! Picker for an existing Activity. It holds a stable list of window IDs,
//! package identities and source metadata, and never grants file access.
//! The chosen window still needs a separate explicit consent gesture.
use super::*;
use crate::apps::{SharedText, packages::Packages};
use crate::system::FileSnapshot;

impl Ui {
    /// A context menu freezes this hint. Delivery re-checks the exact window.
    pub(crate) fn has_file_recipients(&self) -> bool {
        self.file_recipients
    }
}

enum Payload {
    File {
        path: String,
        stamp: FileSnapshot,
    },
    Text {
        line: SharedText,
        pending: Vec<(String, FileSnapshot)>,
    },
}

pub(super) struct Chooser {
    payload: Payload,
    targets: Vec<Recipient>,
    selected: usize,
    motion: sheet_motion::SheetMotion,
    closing: Option<(f64, Option<usize>)>,
}

struct Recipient {
    id: u64,
    label: String,
    package: String,
    app_stamp: FileSnapshot,
    logo: Option<crate::apps::icon_pack::Tile>,
    sequence: u64,
}

impl Desktop {
    pub(super) fn poll_app_share(&mut self) {
        if self.sharing.visible() || self.call_in_foreground() {
            self.app_share = None;
            self.ui.file_recipients = false;
            return;
        }
        self.ui.file_recipients = self
            .windows
            .iter()
            .any(|w| !w.closing && matches!(&w.app, App::Packages(app) if app.accepts_drop()));
    }

    pub(super) fn show_app_share(&mut self, path: String) {
        if self.app_share.is_some()
            || self.sharing.visible()
            || self.call_in_foreground()
            || !Packages::can_offer_path(&path)
        {
            return;
        }
        let l = self.settings.language;
        let title = l.text("Передать в приложение", "Share with app");
        let Some(stamp) = self.sys.share_snapshot(&path) else {
            self.notify(Notice::new(
                title,
                l.text("Файл недоступен", "File unavailable"),
                Status::Warning,
            ));
            return;
        };
        if stamp.size() > orbita_apk::MAX_DROP_BYTES as u64 {
            self.notify(Notice::new(
                title,
                l.text("Размер файла больше 4 МиБ", "File exceeds 4 MiB"),
                Status::Warning,
            ));
            return;
        }
        let targets: Vec<_> = self
            .windows
            .iter()
            .rev()
            .filter_map(|w| {
                if w.closing {
                    return None;
                }
                let App::Packages(app) = &w.app else {
                    return None;
                };
                let (label, package, app_stamp, sequence) =
                    app.share_recipient(self.sys.as_ref())?;
                Some(Recipient {
                    id: w.id,
                    logo: app.share_logo(),
                    label: label.into(),
                    package: package.into(),
                    app_stamp,
                    sequence,
                })
            })
            .collect();
        if targets.is_empty() {
            self.notify(Notice::new(
                title,
                l.text(
                    "Нет открытых приложений для приёма",
                    "No open app can receive a file",
                ),
                Status::Warning,
            ));
            return;
        }
        self.ui.active = None;
        self.ui.popup = None;
        self.ui.focus = None;
        self.cancel_phone_gesture();
        self.app_share = Some(Chooser {
            payload: Payload::File { path, stamp },
            targets,
            selected: 0,
            motion: sheet_motion::SheetMotion::new(self.ui.now),
            closing: None,
        });
        self.ui.anims.mark_active();
    }

    pub(super) fn show_text_share(&mut self, line: SharedText) {
        if self.app_share.is_some() || self.sharing.visible() || self.call_in_foreground() {
            return;
        }
        let mut names = self.sys.android_catalog().unwrap_or_default();
        names.sort_unstable();
        names.dedup();
        let pending = names
            .into_iter()
            .take(orbita_apk::MAX_INSTALLED)
            .rev()
            .filter_map(|id| {
                let path = orbita_apk::installed_path(&id)?;
                Some((id, self.sys.share_snapshot(&path)?))
            })
            .collect();
        self.ui.active = None;
        self.ui.popup = None;
        self.ui.focus = None;
        self.ui.hide_keyboard = true;
        self.cancel_phone_gesture();
        self.app_share = Some(Chooser {
            payload: Payload::Text { line, pending },
            targets: Vec::new(),
            selected: 0,
            motion: sheet_motion::SheetMotion::new(self.ui.now),
            closing: None,
        });
        self.ui.anims.mark_active();
    }

    fn ask_recipient(&mut self, sheet: &Chooser, selected: usize) -> bool {
        let Some(target) = sheet.targets.get(selected) else {
            return false;
        };
        let path = match &sheet.payload {
            Payload::File { path, stamp } if self.sys.share_snapshot(path) == Some(*stamp) => path,
            Payload::File { .. } => return false,
            Payload::Text { line, pending } => {
                let Some(path) = orbita_apk::installed_path(&target.package) else {
                    return false;
                };
                if !pending.is_empty() {
                    return false;
                }
                let Some(app) = Packages::receive_text(
                    &path,
                    target.app_stamp,
                    line.clone(),
                    self.sys.as_mut(),
                ) else {
                    return false;
                };
                return self.attach(AppKind::Packages, App::Packages(app), None) != 0;
            }
        };
        let Some(w) = self
            .windows
            .iter_mut()
            .find(|w| w.id == target.id && !w.closing)
        else {
            return false;
        };
        let App::Packages(app) = &mut w.app else {
            return false;
        };
        let Some((_, package, stamp, sequence)) = app.share_recipient(self.sys.as_ref()) else {
            return false;
        };
        if package != target.package || stamp != target.app_stamp || sequence != target.sequence {
            return false;
        }
        if app
            .offer_drop(core::slice::from_ref(path), self.sys.as_mut())
            .is_err()
        {
            return false;
        }
        self.ui.active = None;
        self.ui.focus = None;
        self.set_minimized(target.id, false);
        self.ui.anims.mark_active();
        true
    }

    pub(super) fn draw_app_share(&mut self) {
        let Some(mut sheet) = self.app_share.take() else {
            return;
        };
        let style = self.skin.style;
        let now = self.ui.now;
        let lang = self.settings.language;
        let phone = self.phone.is_some();
        if sheet.closing.is_none() {
            let language = self.ui.locale.active_tag().unwrap_or(lang.key());
            if sheet.discover(self.sys.as_mut(), language) {
                // A formerly empty area can gain a row only after fresh input.
                self.ui.active = None;
                self.ui.anims.mark_active();
            }
        }
        let Some(level) = sheet.motion.level(
            &mut self.ui,
            style.customize_duration,
            sheet.closing.map(|(start, _)| start),
            0.65,
        ) else {
            if let Some((_, Some(selected))) = sheet.closing
                && !self.ask_recipient(&sheet, selected)
            {
                self.notify(Notice::new(
                    lang.text("Передать в приложение", "Share with app"),
                    lang.text("Файл или приложение изменились", "The file or app changed"),
                    Status::Warning,
                ));
            }
            return;
        };
        let ui = &mut self.ui;
        let screen = ui.primary_screen();
        ui.layer(66_000, screen);
        // Use the live shell/v1 Control Center surface, tile size, opacity
        // and timing. The order of eligible apps is fixed for this prompt.
        let width = (screen.w - 20.).min(style.center_width + 12.);
        let pitch = style.center_edit_height.max(52.) + 6.;
        let rows = ((screen.h - 180.).max(pitch) / pitch) as usize;
        let rows = rows.min(5).min(sheet.targets.len()).max(1);
        let height =
            (116. + pitch * rows as f32 + if sheet.targets.len() > rows { 48. } else { 0. })
                .min(screen.h - 16.);
        let y = if phone {
            (screen.bottom() - height - 20.).max(screen.y + 8.)
        } else {
            screen.center().y - height / 2.
        };
        let rect = Rect::new(screen.center().x - width / 2., y, width, height);
        ui.p.push_opacity(level);
        ui.p.rect(screen, 0., Paint::Solid(Color::BLACK.fade(0.34)));
        ui.p.push_transform(
            rect.center(),
            0.96 + 0.04 * level,
            Vec2::new(0., (1. - level) * if phone { 112. } else { 26. }),
        );
        let mut glass = ui.menu_style();
        glass.fill = ui.theme.surface_base.with_alpha(style.center_edit_opacity);
        let shadows = ui.menu_shadow();
        ui.p.glass(rect, style.center_edit_radius + 6., &glass, &shadows);
        let held = (level < 1. || sheet.closing.is_some() || now - sheet.motion.opened < 0.18)
            .then(|| ui.hold_input());
        sheet.paint(ui, rect, lang, rows, style);
        ui.p.pop_transform();
        ui.p.pop_opacity();
        if held.is_some() || sheet.closing.is_some() {
            ui.anims.mark_active();
        }
        if let Some(input) = held {
            ui.resume_input(input);
        }
        self.app_share = Some(sheet);
    }
}
impl Chooser {
    // Inspect a single bounded manifest and its optional icon per frame.
    // Code, resources for other screens and signatures wait for selection.
    fn discover(&mut self, sys: &mut dyn SystemPort, language: &str) -> bool {
        let Payload::Text { pending, .. } = &mut self.payload else {
            return false;
        };
        let Some((package, stamp)) = pending.pop() else {
            return false;
        };
        if let Some(path) = orbita_apk::installed_path(&package)
            && sys.share_snapshot(&path) == Some(stamp)
            && let Ok(entry) = sys.android_shortcut(&package, language)
            && entry.accepts_text
            && sys.share_snapshot(&path) == Some(stamp)
        {
            self.targets.push(Recipient {
                id: id(&package),
                label: entry.label,
                package,
                app_stamp: stamp,
                logo: entry
                    .png
                    .as_deref()
                    .and_then(crate::apps::icon_pack::decode),
                sequence: 0,
            });
        }
        true
    }

    fn paint(&mut self, ui: &mut Ui, rect: Rect, lang: Language, rows: usize, style: skin::Style) {
        let t = ui.theme;
        let n = self.targets.len();
        let row = |y: f32, h: f32| Rect::new(rect.x + 12., rect.y + y, rect.w - 24., h);
        let back = ui.icon_button(
            id("app-share-close"),
            Rect::new(rect.right() - 51., rect.y + 5., 44., 44.),
            Icon::IClose,
            false,
        );
        if back.clicked || ui.input.pressed(Key::Escape) {
            self.closing = Some((ui.now, None));
            return;
        }
        let title = row(11., 30.).inset_xy(42., 0.);
        line(
            ui,
            title,
            &text::TITLE_MD,
            lang.text("Передать в приложение", "Share with app"),
            t.ink,
            0.5,
        );
        let filename = match &self.payload {
            Payload::File { path, .. } => path.rsplit_once('/').map(|(_, name)| name).unwrap_or(""),
            Payload::Text { .. } => lang.text("Выделенный текст", "Selected text"),
        };
        line(
            ui,
            row(45., 24.),
            &text::BODY_SM,
            filename,
            t.accent_text,
            0.5,
        );
        line(
            ui,
            row(70., 22.),
            &text::LABEL_SM,
            lang.text(
                "Доступ только после подтверждения",
                "Access requires separate confirmation",
            ),
            t.ink_muted,
            0.5,
        );
        let searching =
            matches!(&self.payload, Payload::Text { pending, .. } if !pending.is_empty());
        if searching || n == 0 {
            let label = if searching {
                lang.text("Поиск приложений…", "Finding apps…")
            } else {
                lang.text(
                    "Нет приложений для приёма текста",
                    "No apps can receive text",
                )
            };
            line(ui, row(100., 42.), &text::BODY_SM, label, t.ink_muted, 0.5);
            return;
        }
        if ui.input.pressed(Key::Down) {
            self.selected = (self.selected + 1) % n;
        }
        if ui.input.pressed(Key::Up) {
            self.selected = (self.selected + n - 1) % n;
        }
        if ui.input.pressed(Key::Enter) {
            self.closing = Some((ui.now, Some(self.selected)));
        }
        let first = self.selected / rows * rows;
        for (i, item) in self.targets.iter().enumerate().skip(first).take(rows) {
            let height = style.center_edit_height.max(52.);
            let r = row(99. + (i - first) as f32 * (height + 6.), height);
            let key = id2(id("app-share-recipient"), item.id);
            let hit = ui.interact(key, r);
            let lift = ui.hover_t(key, hit.hovered || hit.down);
            let press = ui.hover_t(id2(key, 1), hit.down);
            let r = r.inset(2. * press);
            let selected = i == self.selected;
            let c = t.surface_raised.mix(t.accent, 0.08 * lift + 0.04 * press);
            ui.p.rect_ex(
                r,
                (style.center_edit_radius * 0.625).into(),
                Paint::Solid(c.with_alpha(style.center_tile_opacity)),
                1.,
                if selected {
                    t.accent.percent(0.72)
                } else {
                    t.stroke_strong
                },
            );
            let artwork = Rect::new(r.x + 10., r.y + (r.h - 40.) / 2., 40., 40.);
            let corners = style.icon_radius;
            android_menu::artwork(ui, &item.label, item.logo.as_ref(), artwork, corners);
            let label = Rect::new(artwork.right() + 12., r.center().y - 23., r.w - 100., 24.);
            line(ui, label, &text::BODY_SM, &item.label, t.ink, 0.);
            line(
                ui,
                label.translate(Vec2::new(0., 21.)),
                &text::LABEL_SM,
                &item.package,
                t.ink_muted,
                0.,
            );
            ui.icon(
                Icon::IForward,
                Rect::new(r.right() - 29., r.center().y - 9., 18., 18.),
                t.accent_text,
            );
            if hit.clicked {
                self.closing = Some((ui.now, Some(i)));
            }
        }
        if n > rows {
            let controls = row(rect.h - 54., 44.);
            let page = self.selected / rows;
            let pages = n.div_ceil(rows);
            let prev = ui.icon_button(
                id("app-share-previous"),
                controls.split_left(44.).0,
                Icon::IBack,
                false,
            );
            let next = ui.icon_button(
                id("app-share-next"),
                controls.split_right(44.).1,
                Icon::IForward,
                false,
            );
            if prev.clicked || ui.input.pressed(Key::Left) || ui.input.wheel.y > 0. {
                self.selected = ((page + pages - 1) % pages) * rows;
            } else if next.clicked || ui.input.pressed(Key::Right) || ui.input.wheel.y < 0. {
                self.selected = ((page + 1) % pages) * rows;
            }
            line(
                ui,
                controls.inset_xy(48., 0.),
                &text::LABEL_SM,
                &format!("{} / {}", page + 1, pages),
                t.ink_muted,
                0.5,
            );
        }
    }
}

fn line(ui: &mut Ui, r: Rect, font: &tokens::TextStyle, value: &str, ink: Color, align: f32) {
    let text = ui.p.ellipsize(font, value, r.w.max(1.));
    ui.p.text_in(r, font, &text, ink, align);
}

#[test]
fn picker_holds_input_for_180_ms_even_when_its_entrance_finishes_earlier() {
    use crate::{KeyEvent, system::NullSystem, ui::MotionPace};

    for (pace, enabled) in [
        (MotionPace::Fast, true),
        (MotionPace::Calm, true),
        (MotionPace::Calm, false),
    ] {
        let mut d = Desktop::new(Box::new(NullSystem));
        d.skin.style.customize_duration = 0.1;
        d.ui.look.motion_pace = pace;
        d.ui.look.animations = enabled;
        d.show_text_share(SharedText::new("text".into()).unwrap());
        for (time, closing) in [(0.16, false), (0.20, true)] {
            let mut input = FrameInput {
                width: 800,
                height: 600,
                scale: 1.,
                time,
                ..Default::default()
            };
            input.keys.push(KeyEvent {
                key: Key::Escape,
                down: true,
                mods: Default::default(),
            });
            d.ui.begin(&input);
            d.draw_app_share();
            d.ui.end();
            assert_eq!(d.app_share.as_ref().unwrap().closing.is_some(), closing);
        }
    }
}

#[cfg(all(test, feature = "system"))]
mod text_tests {
    use super::*;
    use crate::{FrameInput, input::MouseButtons, system::DemoSystem};
    use orbita_apk::{Operation, Package};

    const ECHO: &[u8] = include_bytes!("../../../orbita-apk/tests/echo/Echo.apk");
    const COUNTER: &[u8] = include_bytes!("../../../orbita-apk/tests/counter/Counter.apk");

    fn picker() -> Desktop {
        picker_for(ECHO, "dev.orbita.echo")
    }

    fn picker_for(data: &[u8], expected: &str) -> Desktop {
        let mut d = Desktop::new(DemoSystem::boxed());
        d.enable_phone();
        d.settings.look.animations = false;
        for apk in [data, COUNTER] {
            let package = Package::inspect(apk.to_vec()).unwrap();
            d.sys.android_apply(Operation::Install, &package).unwrap();
        }
        d.ui.clipboard.set_text("private").unwrap();
        d.open(AppKind::Editor, None);
        settle(&mut d);
        d.show_text_share(SharedText::new("выбор".into()).unwrap());
        settle(&mut d);
        let sheet = d.app_share.as_ref().unwrap();
        assert_eq!(sheet.targets.len(), 1);
        assert_eq!(sheet.targets[0].package, expected);
        d
    }

    fn step(d: &mut Desktop, mouse: Option<Vec2>, down: bool) {
        d.frame(&FrameInput {
            width: 480,
            height: 1040,
            scale: 1.,
            time: d.ui.now + 0.2,
            mouse,
            buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
            ..Default::default()
        });
    }
    fn settle(d: &mut Desktop) {
        for _ in 0..6 {
            step(d, None, false);
        }
    }
    fn tap(d: &mut Desktop, x: f32, y: f32) {
        for down in [false, true, false] {
            step(d, Some(Vec2::new(x, y)), down);
        }
        settle(d);
    }

    #[test]
    fn share_text_picker_lists_the_interactive_launcher_without_auto_export() {
        let relay = include_bytes!("../../../orbita-apk/tests/relay/Relay.apk");
        let mut d = picker_for(relay, "dev.orbita.relay");
        let editor = d.focused;
        tap(&mut d, 240., 968.);
        assert!(d.app_share.is_none());
        assert_ne!(d.focused, editor);
        tap(&mut d, 340., 944.);
        assert_eq!(d.ui.clipboard.text(), "private");
    }

    #[test]
    fn share_text_picker_installed_receiver_requires_send_then_copy() {
        let mut d = picker();
        let editor = d.focused;
        tap(&mut d, 240., 968.);
        assert!(d.app_share.is_none());
        assert_ne!(d.focused, editor);
        assert_eq!(d.ui.clipboard.text(), "private");
        tap(&mut d, 340., 944.);
        assert_eq!(d.ui.clipboard.text(), "private");
        tap(&mut d, 340., 944.);
        assert_eq!(d.ui.clipboard.text(), "Echo: выбор");
    }

    #[test]
    fn share_text_revoked_target_cannot_receive_the_selected_text() {
        let mut d = picker();
        let editor = d.focused;
        d.sys
            .write_file(
                &orbita_apk::installed_path("dev.orbita.echo").unwrap(),
                b"changed",
            )
            .unwrap();
        tap(&mut d, 240., 968.);
        assert!(d.app_share.is_none());
        assert_eq!(d.focused, editor);
        assert_eq!(d.ui.clipboard.text(), "private");
    }
}
