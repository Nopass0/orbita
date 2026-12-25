//! Picker for an existing Activity. It holds a stable list of window IDs,
//! package identities and source metadata, and never grants file access.
//! The chosen window still needs a separate explicit consent gesture.
use super::*;
use crate::apps::packages::Packages;
use crate::system::FileSnapshot;

impl Ui {
    /// A context menu freezes this hint. Delivery re-checks the exact window.
    pub(crate) fn has_file_recipients(&self) -> bool {
        self.file_recipients
    }
}

pub(super) struct Chooser {
    path: String,
    stamp: FileSnapshot,
    targets: Vec<Recipient>,
    selected: usize,
    opened: f64,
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
            path,
            stamp,
            targets,
            selected: 0,
            opened: self.ui.now,
            closing: None,
        });
        self.ui.anims.mark_active();
    }

    fn ask_recipient(&mut self, sheet: &Chooser, selected: usize) -> bool {
        let Some(target) = sheet.targets.get(selected) else {
            return false;
        };
        if self.sys.share_snapshot(&sheet.path) != Some(sheet.stamp) {
            return false;
        }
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
            .offer_drop(core::slice::from_ref(&sheet.path), self.sys.as_mut())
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
        let duration = if self.ui.look.animations {
            style.customize_duration as f64
        } else {
            0.
        };
        let level = if let Some((start, choice)) = sheet.closing {
            if duration <= 0. || now - start >= duration * 0.65 {
                if let Some(selected) = choice
                    && !self.ask_recipient(&sheet, selected)
                {
                    self.notify(Notice::new(
                        lang.text("Передать в приложение", "Share with app"),
                        lang.text("Файл или приложение изменились", "The file or app changed"),
                        Status::Warning,
                    ));
                }
                return;
            }
            1. - Ease::Soft.apply(((now - start) / (duration * 0.65)) as f32)
        } else if duration > 0. {
            Ease::Out.apply(((now - sheet.opened) / duration).clamp(0., 1.) as f32)
        } else {
            1.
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
        let held = (level < 1. || sheet.closing.is_some() || now - sheet.opened < 0.18)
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
        let filename = self
            .path
            .rsplit_once('/')
            .map(|(_, name)| name)
            .unwrap_or("");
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
