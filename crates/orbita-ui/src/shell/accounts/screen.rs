//! Responsive visual layer for both the desktop and phone lock screens.
use super::{gate::Hit, *};
use crate::{
    Color, Rect,
    anim::Ease,
    gfx::Paint,
    icons::Icon,
    input::MouseButtons,
    shell::chrome,
    tokens::{TextStyle, text},
    ui::{ButtonKind, ButtonSize, id, id2},
};
use alloc::format;

fn eased(ui: &mut Ui, since: f64) -> f32 {
    if !ui.look.animations {
        return 1.;
    }
    let p = ((ui.now - since) as f32 / ui.accounts.design.motion).clamp(0., 1.);
    if p < 1. {
        ui.anims.mark_active();
    }
    Ease::Soft.apply(p)
}

fn centered(ui: &mut Ui, r: Rect, font: &TextStyle, s: &str, ink: Color) {
    let label = ui.p.ellipsize(font, s, r.w.max(1.));
    ui.p.text_in(r, font, &label, ink, 0.5);
}

pub(crate) fn avatar(ui: &mut Ui, r: Rect, name: &str) {
    let theme = ui.theme;
    let base = ui.accounts.design.avatar(theme).mix(theme.accent, 0.36);
    let color = if base.luma() > 0.64 {
        Color::rgb_hex(0x111D33)
    } else {
        Color::WHITE
    };
    let radius = r.w / 2.;
    ui.lens(
        r.inset(-3.),
        radius + 3.,
        theme.surface_raised.with_alpha(0.44),
    );
    ui.p.rect(
        r,
        radius,
        Paint::linear(160., base.mix(Color::WHITE, 0.16), base),
    );
    ui.p.inset_highlight(r, radius, Color::WHITE.with_alpha(0.5));
    let first = name
        .chars()
        .next()
        .map(|c| c.to_uppercase().collect::<String>());
    if let Some(first) = first {
        let style = TextStyle {
            size: r.h * 0.51,
            line: r.h * 0.66,
            tracking: 0.,
            ..text::DISPLAY_LG
        };
        ui.p.text_in(r, &style, &first, color, 0.5);
    } else {
        ui.icon_w(Icon::IUser, r.inset(r.w * 0.23), color, 1.13);
    }
}

impl Session {
    pub(super) fn render(&mut self, d: &mut Desktop) -> Hit {
        let allowed = self.can_present_media(d);
        let Some(g) = self.gate.as_mut() else {
            return Hit::None;
        };
        let primary = d.ui.primary_screen();
        let total = d.ui.screen();
        let phone = d.phone.is_some();
        let lang = d.settings.language;
        let design = d.ui.accounts.design;
        let now = d.ui.now;
        let start = g.start.unwrap_or(now);
        let first = eased(&mut d.ui, start);
        let moving = eased(&mut d.ui, g.changed.max(start));
        let entering = g.page == Page::Done;
        let cover = g.page == Page::Cover;
        let opacity = if entering { 1. - moving } else { first };
        let shade = if cover {
            design.shade
        } else {
            (design.shade + 0.16).min(0.75)
        };
        let top = Color::rgb_hex(0x091635).with_alpha((shade + 0.09) * opacity);
        let bottom = Color::rgb_hex(0x050A22).with_alpha((shade + 0.29).min(0.94) * opacity);
        d.ui.p.rect(total, 0., Paint::linear(180., top, bottom));
        let rtc = d.sys.clock().map(|clock| d.settings.local_clock(clock));
        let time = rtc.map_or_else(
            || {
                format!(
                    "{:02}:{:02}",
                    d.stats.uptime as u64 / 3600,
                    d.stats.uptime as u64 / 60 % 60
                )
            },
            |c| format!("{:02}:{:02}", c.hour, c.minute),
        );
        d.ui.layer(610, primary);
        let player = allowed && self.locked.as_mut()
            .is_some_and(|m|m.draw(d,primary,first,g.drag));
        // Only actual hardware indicators are visible on a locked device.
        // The fallback control-center button has no action on this surface.
        let row = Rect::new(
            primary.x,
            primary.y,
            primary.w,
            if phone { 50. } else { 44. },
        );
        let mut order = [usize::MAX; 4];
        for (slot, &item) in order
            .iter_mut()
            .zip(d.skin.status.iter().filter(|&&item| item < 3))
        {
            *slot = item;
        }
        let strip = crate::shell::indicators::Strip::new(
            primary.w,
            &order,
            d.stats.devices,
            d.sys.wired_link(),
        );
        strip.draw(d, row, Color::WHITE);
        if !cover {
            if phone {
                let label = Rect::new(row.x + 19., row.y, 80., row.h);
                d.ui.p
                    .text_in(label, &text::TITLE_MD, &time, Color::WHITE, 0.);
            } else if !entering && g.mode != Mode::Fault && !g.is_pin(&self.db) {
                let selector = Rect::new(row.x + 16., row.y + 8., 68., 34.);
                let hit = d.ui.interact(id("lock-layout"), selector);
                let label = d
                    .session_keyboard_layout
                    .active()
                    .map_or(d.settings.keyboard_layout.label(), |layout| layout.label());
                d.ui.lens(
                    selector,
                    17.,
                    Color::rgb_hex(0x132034).with_alpha(if hit.hovered { 0.72 } else { 0.46 }),
                );
                centered(
                    &mut d.ui,
                    selector.inset_xy(6., 0.),
                    &text::LABEL_MD,
                    label,
                    Color::WHITE,
                );
                if hit.clicked && self.job.is_none() {
                    if d.session_keyboard_layout.active().is_some() {
                        d.session_keyboard_layout.use_builtin();
                    } else {
                        d.settings.keyboard_layout = d.settings.keyboard_layout.next();
                    }
                }
            }
        }
        let ui = &mut d.ui;
        if entering {
            ui.anims.mark_active();
            let side = 64. + moving * 40.;
            let r = primary.center_box(side, side);
            ui.p.push_opacity(1. - moving * moving);
            ui.lens(r, side / 2., ui.theme.success.with_alpha(0.86));
            ui.icon_w(Icon::ICheck, r.inset(side * 0.23), Color::WHITE, 1.24);
            ui.p.pop_opacity();
            return Hit::None;
        }
        if g.mode == Mode::Fault {
            return fault(ui, primary, lang, g.problem.is_some());
        }
        if cover {
            let date = rtc.map_or_else(String::new, |c| chrome::localized_date(c, lang));
            let name = self.db.users.get(g.actor).map_or("", |u| u.name.as_str());
            return g.cover(ui, primary, lang, &time, &date, name, first, player);
        }
        let remaining = ((self.retry - now).max(0.) + 0.999) as u32;
        let busy = self.job.is_some();
        let pin = g.is_pin(&self.db);
        let wants_keyboard = phone && !pin && !(g.page == Page::Name && g.mode == Mode::Change);
        let outer = primary.inset_xy(if phone { 10. } else { 20. }, if phone { 48. } else { 16. });
        let keyboard = if wants_keyboard {
            (primary.h * 0.34)
                .clamp(174., 310.)
                .min((outer.h - 236.).max(0.))
        } else {
            0.
        };
        let area = Rect {
            h: (outer.h - keyboard).max(160.),
            ..outer
        };
        let keyboard_rect = Rect::new(
            primary.x,
            primary.bottom() - keyboard - 25.,
            primary.w,
            keyboard,
        );
        let locked = busy || remaining != 0;
        let mut held = busy.then(|| ui.hold_input());
        let hit = g.form(
            ui,
            area,
            Form {
                db: &self.db,
                lang,
                motion: moving,
                busy,
                remaining,
            },
        );
        if keyboard > 0. {
            if locked && held.is_none() {
                held = Some(ui.hold_input());
            }
            g.keyboard.keyboard(ui, keyboard_rect, d.skin.style);
        }
        if let Some(held) = held {
            ui.resume_input(held);
        }
        hit
    }
}

impl Gate {
    fn cover(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        lang: Language,
        time: &str,
        date: &str,
        name: &str,
        k: f32,
        player: bool,
    ) -> Hit {
        let style = ui.accounts.design;
        let touch = ui.touch;
        let key = id("account-cover");
        let hit = ui.interact(key, r);
        if hit.pressed {
            self.drag = Some(ui.mouse.y);
        }
        let delta = self.drag.map_or(0., |y| (y - ui.mouse.y).max(0.));
        let grab = ui.input.buttons.has(MouseButtons::LEFT);
        let lift = (delta / (r.h * 0.34)).min(1.);
        let pressed = ui.hover_t(key, hit.down);
        let shift = if ui.look.animations {
            lift * r.h * 0.17
        } else {
            0.
        };
        if !grab {
            self.drag = None;
        }
        ui.p.push_opacity((0.4 + k * 0.6) * (1. - lift * 0.78));
        ui.p.push_transform(
            r.center(),
            0.965 + k * 0.035 - 0.015 * pressed,
            Vec2::new(0., 14. * (1. - k) - shift),
        );
        let size = style.clock_size.min(r.w * 0.31).min(r.h * 0.18);
        let clock = TextStyle {
            size,
            line: size * 1.12,
            tracking: -0.057 * size,
            ..text::DISPLAY_LG
        };
        let top = if player {style.media_top} else {style.top};
        let mut y = r.y + (r.h * top).max(if touch { 56. } else { 16. });
        for slot in style.cover() {
            let h = match slot {
                0 => 36.,
                1 => 27.,
                _ => clock.line,
            };
            let row = Rect::new(r.x + 8., y, r.w - 16., h);
            match slot {
                0 => ui.icon_w(Icon::ILock, row.center_box(26., 26.), Color::WHITE, 1.25),
                1 => centered(ui, row, &text::TITLE_MD, date, Color::WHITE),
                _ => {
                    ui.p.text_in(
                        row.translate(Vec2::new(0., 2.)),
                        &clock,
                        time,
                        Color::BLACK.fade(0.17),
                        0.5,
                    );
                    ui.p.text_in(row, &clock, time, Color::WHITE, 0.5);
                }
            }
            y += h;
        }
        let bottom = r.bottom() - if touch { 58. } else { 42. };
        let hint = Rect::new(r.x + 16., bottom - 16., r.w - 32., 26.);
        let label = if touch {
            lang.text("Смахните вверх для входа", "Swipe up to sign in")
        } else {
            lang.text("Нажмите Enter для входа", "Press Enter to sign in")
        };
        if !player && bottom - y > 168. {
            let x = r.center().x;
            let size = (style.avatar_size * 0.8).min((bottom - y) * 0.34);
            avatar(
                ui,
                Rect::new(x - size / 2., bottom - 94. - size, size, size),
                name,
            );
            centered(
                ui,
                Rect::new(r.x + 18., bottom - 87., r.w - 36., 29.),
                &text::TITLE_MD,
                name,
                Color::WHITE,
            );
        }
        if bottom - y > 70. {
            ui.icon_w(
                Icon::IChevU,
                Rect::new(r.center().x - 12., bottom - 41. - 4. * pressed, 24., 24.),
                Color::WHITE,
                1.18,
            );
        }
        centered(ui, hint, &text::LABEL_MD, label, Color::WHITE);
        ui.p.pop_transform();
        ui.p.pop_opacity();
        if hit.clicked || !grab && delta > (r.h * 0.085).clamp(42., 84.) {
            Hit::Next
        } else {
            Hit::None
        }
    }

    fn titles(&self, db: &Database, l: Language, pin: bool) -> (String, String) {
        if self.page == Page::Name {
            return (
                String::from(match self.mode {
                    Mode::Setup => l.text("Настроить вход", "Set up sign-in"),
                    Mode::Change => l.text("Способ входа", "Sign-in method"),
                    _ => l.text("Новый пользователь", "New user"),
                }),
                String::from(match self.mode {
                    Mode::Setup => l.text("Владелец устройства", "Device owner"),
                    Mode::Change => l.text("Выберите новый способ входа", "Choose how to sign in"),
                    _ => l.text("Локальная учётная запись", "Local account"),
                }),
            );
        }
        if matches!(self.page, Page::First | Page::Confirm) {
            let confirm = self.page == Page::Confirm;
            return (
                String::from(match (pin, confirm) {
                    (true, true) => l.text("Повторите код", "Confirm passcode"),
                    (false, true) => l.text("Повторите пароль", "Confirm password"),
                    (true, false) => l.text("Новый код", "New passcode"),
                    (false, false) => l.text("Новый пароль", "New password"),
                }),
                String::from(if pin {
                    l.text("От 6 до 12 цифр", "6 to 12 digits")
                } else {
                    l.text("От 8 символов", "At least 8 characters")
                }),
            );
        }
        let login = db.users.get(self.actor).map_or("", |u| u.name.as_str());
        let target = |i: usize| db.users.get(i).map_or("", |u| u.name.as_str());
        let title = match self.mode {
            Mode::Unlock => String::from(login),
            Mode::Root => {
                String::from(l.text("Права root на 5 минут", "Root access for 5 minutes"))
            }
            Mode::Remove(i) => format!("{} {}", l.text("Удалить вход", "Remove login"), target(i)),
            Mode::Role(i, on) => format!(
                "{} · {}",
                target(i),
                if on {
                    l.text("Администратор", "Administrator")
                } else {
                    l.text("Пользователь", "Standard user")
                }
            ),
            Mode::Disable => String::from(l.text("Отключить вход", "Disable sign-in")),
            Mode::Change => String::from(l.text("Изменить вход", "Change sign-in")),
            Mode::Timeout(0) => String::from(l.text("Без автоблокировки", "Turn off auto-lock")),
            Mode::Timeout(minutes) => format!(
                "{} · {} {}",
                l.text("Блокировка", "Auto-lock"),
                minutes,
                l.text("мин", "min")
            ),
            _ => String::from(l.text("Добавить пользователя", "Add a user")),
        };
        let hint = if pin {
            l.text("Введите код", "Enter passcode")
        } else {
            l.text("Введите пароль", "Enter password")
        };
        let subtitle = match self.mode {
            Mode::Remove(_) => {
                String::from(l.text("Папка останется на диске", "Files will stay on disk"))
            }
            Mode::Disable => String::from(l.text(
                "Открывать рабочий стол без пароля",
                "Open desktop without a password",
            )),
            Mode::Unlock => String::from(hint),
            _ => format!("{hint} · {login}"),
        };
        (title, subtitle)
    }
}

fn fault(ui: &mut Ui, r: Rect, l: Language, repeated: bool) -> Hit {
    let t = ui.theme;
    let style = ui.accounts.design;
    let card = r.center_box(style.card_width.min(r.w - 30.), 256.);
    ui.lens(card, style.card_radius, style.surface(t).with_alpha(0.9));
    ui.icon_w(
        Icon::ILock,
        Rect::new(card.center().x - 21., card.y + 23., 42., 42.),
        t.danger,
        1.2,
    );
    centered(
        ui,
        Rect::new(card.x + 12., card.y + 76., card.w - 24., 36.),
        &text::TITLE_MD,
        l.text("Не удалось открыть вход", "Sign-in unavailable"),
        t.ink,
    );
    centered(
        ui,
        Rect::new(card.x + 12., card.y + 118., card.w - 24., 24.),
        &text::LABEL_MD,
        l.text("Проверьте системный диск", "Check the system disk"),
        t.ink_muted,
    );
    if repeated {
        centered(
            ui,
            Rect::new(card.x + 12., card.y + 145., card.w - 24., 24.),
            &text::BODY_SM,
            l.text("Повторная проверка не удалась", "Retry failed"),
            t.danger,
        );
    }
    if ui
        .button(
            id("login-retry"),
            Rect::new(card.x + 26., card.bottom() - 69., card.w - 52., 44.),
            l.text("Проверить снова", "Try again"),
            ButtonKind::Primary,
            ButtonSize::Lg,
            Some(Icon::IRefresh),
        )
        .clicked
    {
        Hit::Retry
    } else {
        Hit::None
    }
}

struct Form<'a> {
    db: &'a Database,
    lang: Language,
    motion: f32,
    busy: bool,
    remaining: u32,
}

impl Gate {
    fn form(&self, ui: &mut Ui, area: Rect, state: Form<'_>) -> Hit {
        let Form {
            db,
            lang: l,
            motion: k,
            busy,
            remaining,
        } = state;
        let t = ui.theme;
        let s = ui.accounts.design;
        let pin = self.is_pin(db);
        let method = self.page == Page::Name;
        let name = method && self.mode != Mode::Change;
        let choose = self.mode == Mode::Unlock && self.choose && db.users.len() > 1;
        let width = area.w.min(s.card_width);
        let padding = (width * 0.06).min(area.h * 0.043).clamp(8., 24.);
        let compact_pin = pin && area.h < 525.;
        let control = if compact_pin {
            35.
        } else {
            s.control.min((area.h * 0.16).clamp(36., 60.))
        };
        let method_h = if name { control + 8. } else { 0. };
        let base = padding * 2. + 59. + control + method_h + 27. + 44.;
        let free = (area.h - base).max(0.);
        let keys = if pin && free >= 124. {
            let available = if compact_pin {
                free
            } else {
                (free - 83.).max(166.)
            };
            available.min(4. * s.key_size + 3. * s.key_gap)
        } else {
            0.
        };
        let slot = (free - keys).min(s.avatar_size + 16.);
        let monogram = if slot >= 54. { slot } else { 0. };
        let height = base + keys + monogram;
        let card = area.center_box(width, height);
        let body = card.inset(padding);
        let mut hit = Hit::None;
        let (title, subtitle) = self.titles(db, l, pin);
        let login = match self.mode {
            Mode::Setup | Mode::Add if self.page != Page::Challenge => self.login.as_str(),
            _ => db.users.get(self.actor).map_or("", |u| u.name.as_str()),
        };
        let danger = matches!(self.mode, Mode::Disable | Mode::Remove(_));
        let filtered = if danger { t.danger } else { t.accent };
        ui.p.push_opacity(0.64 + k * 0.36);
        ui.p.push_transform(
            card.center(),
            0.982 + 0.018 * k,
            Vec2::new(0., 13. * (1. - k)),
        );
        for shadow in ui.glass_shadow() {
            ui.p.shadow(card, s.card_radius, shadow);
        }
        ui.lens(card, s.card_radius, s.surface(t).with_alpha(s.card_opacity));
        let mut y = body.y;
        if monogram > 0. {
            let side = monogram - 16.;
            avatar(
                ui,
                Rect::new(body.center().x - side / 2., y, side, side),
                login,
            );
            y += monogram;
        }
        let title_area = Rect::new(body.x, y, body.w, 30.);
        let tight = choose && monogram == 0.;
        let inset = if tight { 44. } else { 0. };
        let title_area = title_area.inset_xy(inset, 0.);
        let title_style = if ui.p.measure(&text::TITLE_LG, &title) <= title_area.w {
            text::TITLE_LG
        } else {
            text::TITLE_MD
        };
        centered(ui, title_area, &title_style, &title, t.ink);
        let hint = Rect::new(body.x + inset, y + 29., body.w - 2. * inset, 21.);
        centered(ui, hint, &text::LABEL_13, &subtitle, t.ink_muted);
        if choose {
            let top = if tight {
                y + 2.
            } else {
                body.y + (monogram - 57.) / 2.
            };
            for (i, icon) in [Icon::IChevL, Icon::IChevR].into_iter().enumerate() {
                let x = if i == 0 { body.x } else { body.right() - 44. };
                let key = id2(id("pick-account"), i as u64);
                let r = Rect::new(x, top, 44., 44.);
                let resp = ui.interact(key, r);
                let over = ui.hover_t(key, resp.hovered || resp.down);
                ui.p.rect(
                    r.inset(4. - over * 3.),
                    22.,
                    Paint::Solid(t.surface_raised.with_alpha(0.36 + over * 0.23)),
                );
                ui.icon_w(icon, r.inset(12.), t.ink, 1.22);
                if resp.clicked {
                    let n = db.users.len();
                    hit = Hit::Pick((self.actor + n + 2 * i - 1) % n);
                }
            }
        }
        y += 59.;
        if method {
            if name {
                let r = Rect::new(body.x, y, body.w, control);
                self.login_field(ui, r, l);
                y += method_h;
            }
            let r = Rect::new(body.x, y, body.w, control);
            ui.p.rect(
                r,
                s.field_radius,
                Paint::Solid(t.surface_sunken.with_alpha(0.58)),
            );
            let w = r.w / 2. - 4.;
            for (i, slot) in s.methods().enumerate() {
                let pin = slot == 0;
                let target = Rect::new(r.x + 4. + w * i as f32, r.y + 4., w, r.h - 8.);
                let selected = self.pin == pin;
                let key = id2(id("login-method"), slot as u64);
                let resp = ui.interact(key, target);
                let over = ui.hover_t(key, selected);
                let fill = if resp.hovered {
                    t.surface_raised
                } else {
                    t.surface_base
                };
                ui.p.rect(
                    target,
                    s.field_radius - 3.,
                    Paint::Solid(fill.mix(t.accent, over).with_alpha(if selected {
                        1.
                    } else {
                        0.24 + over * 0.5
                    })),
                );
                let label = if pin {
                    l.text("Код", "Passcode")
                } else {
                    l.text("Пароль", "Password")
                };
                centered(
                    ui,
                    target,
                    &text::TITLE_SM,
                    label,
                    if selected { t.on_accent } else { t.ink },
                );
                if resp.clicked {
                    hit = Hit::Method(pin);
                }
            }
        } else {
            self.masked_input(ui, Rect::new(body.x, y, body.w, control), pin, l);
        }
        y += control;
        let note = Rect::new(body.x, y, body.w, 27.);
        if busy {
            ui.activity(note.center_box(20., 20.), t.accent);
        } else if remaining != 0 {
            let label = format!(
                "{} {remaining} {}",
                l.text("Повтор через", "Try again in"),
                l.text("с", "s")
            );
            centered(ui, note, &text::LABEL_13, &label, t.danger);
        } else if let Some((problem, _)) = self.problem {
            centered(ui, note, &text::LABEL_13, problem.label(l), t.danger);
        }
        y += note.h;
        if keys > 0. {
            let input = keypad(
                ui,
                Rect::new(body.x, y, body.w, keys),
                filtered,
                remaining != 0 || busy,
            );
            if !matches!(input, Hit::None) {
                hit = input;
            }
            y += keys;
        }
        let actions = Rect::new(body.x, y, body.w, 44.);
        let cancel =
            if matches!(self.page, Page::First | Page::Confirm) || self.mode == Mode::Unlock {
                l.text("Назад", "Back")
            } else {
                l.text("Отмена", "Cancel")
            };
        let (back, next) = if keys > 0. {
            (actions, None)
        } else {
            let w = (actions.w * 0.38).clamp(76., 130.);
            let next = Rect::new(actions.x + w + 7., actions.y, actions.w - w - 7., actions.h);
            (Rect { w, ..actions }, Some(next))
        };
        if ui
            .button(
                id("login-back"),
                back,
                cancel,
                ButtonKind::Ghost,
                ButtonSize::Md,
                None,
            )
            .clicked
        {
            hit = Hit::Back;
        }
        if let Some(next) = next {
            let label = match (self.mode, self.page) {
                (Mode::Unlock, _) => l.text("Войти", "Sign in"),
                (Mode::Disable, _) => l.text("Отключить", "Disable"),
                (Mode::Remove(_), _) => l.text("Удалить", "Remove"),
                (_, Page::Confirm) => l.text("Сохранить", "Save"),
                _ => l.text("Далее", "Continue"),
            };
            let kind = if danger {
                ButtonKind::Danger
            } else {
                ButtonKind::Primary
            };
            if remaining == 0 && !busy {
                if ui
                    .button(
                        id("login-continue"),
                        next,
                        label,
                        kind,
                        ButtonSize::Md,
                        None,
                    )
                    .clicked
                {
                    hit = Hit::Next;
                }
            } else {
                centered(ui, next, &text::LABEL_MD, label, t.ink_faint);
            }
        }
        ui.p.pop_transform();
        ui.p.pop_opacity();
        hit
    }

    fn login_field(&self, ui: &mut Ui, r: Rect, l: Language) {
        let t = ui.theme;
        let s = ui.accounts.design;
        ui.p.rect(
            r,
            s.field_radius,
            Paint::Solid(t.surface_raised.with_alpha(0.68)),
        );
        ui.p.stroke_rect(
            r,
            s.field_radius,
            1.2,
            if self.problem.is_some() {
                t.danger
            } else {
                t.accent_line
            },
        );
        ui.icon_w(
            Icon::IUser,
            Rect::new(r.x + 14., r.center().y - 10., 20., 20.),
            t.ink_muted,
            1.1,
        );
        let name = Rect::new(r.x + 43., r.y, r.w - 62., r.h);
        if self.login.is_empty() {
            ui.p.text_in(
                name,
                &text::BODY_MD,
                l.text("Имя пользователя", "Username"),
                t.ink_muted,
                0.,
            );
        } else {
            let value = ui.p.ellipsize(&text::BODY_LG, &self.login, name.w);
            let w = ui.p.measure(&text::BODY_LG, &value);
            ui.p.text_in(name, &text::BODY_LG, &value, t.ink, 0.);
            ui.p.rect(
                Rect::new(name.x + w + 2., r.center().y - 10., 1.6, 20.),
                1.,
                Paint::Solid(t.accent),
            );
        }
    }

    fn masked_input(&self, ui: &mut Ui, r: Rect, pin: bool, l: Language) {
        let t = ui.theme;
        let s = ui.accounts.design;
        let offset = if let Some((_, since)) = self.problem {
            let fraction = eased(ui, since);
            5.0 * libm::sinf(18. * fraction) * (1. - fraction)
        } else {
            0.
        };
        let r = r.translate(Vec2::new(offset, 0.));
        let ink = if self.problem.is_some() {
            t.danger
        } else {
            t.ink
        };
        let count = self.secret.len();
        if pin {
            let n = count.max(6);
            let step = (r.w / (n + 1) as f32).min(24.);
            let size = (step * 0.5).min(11.);
            let left = r.center().x - (n - 1) as f32 * step / 2.;
            for i in 0..n {
                let dot = Rect::new(
                    left + i as f32 * step - size / 2.,
                    r.center().y - size / 2.,
                    size,
                    size,
                );
                if i < count {
                    ui.p.rect(dot, size / 2., Paint::Solid(ink));
                } else {
                    ui.p.stroke_rect(dot, size / 2., 1.45, ink.fade(0.6));
                }
            }
            return;
        }
        ui.p.rect(
            r,
            s.field_radius,
            Paint::Solid(t.surface_raised.with_alpha(0.72)),
        );
        ui.p.stroke_rect(
            r,
            s.field_radius,
            1.2,
            if self.problem.is_some() {
                t.danger
            } else {
                t.accent_line
            },
        );
        ui.icon_w(
            Icon::ILock,
            Rect::new(r.x + 15., r.center().y - 10., 20., 20.),
            t.ink_muted,
            1.1,
        );
        let field = Rect::new(r.x + 44., r.y, r.w - 59., r.h);
        if count == 0 {
            ui.p.text_in(
                field,
                &text::BODY_MD,
                l.text("Пароль", "Password"),
                t.ink_muted,
                0.,
            );
        } else {
            let n = count.min((field.w / 12.) as usize);
            for index in 0..n {
                ui.p.rect(
                    Rect::new(
                        field.x + 12. * index as f32,
                        field.center().y - 3.6,
                        7.2,
                        7.2,
                    ),
                    3.6,
                    Paint::Solid(ink),
                );
            }
            ui.p.rect(
                Rect::new(field.x + 12. * n as f32, field.center().y - 10., 1.6, 20.),
                1.,
                Paint::Solid(t.accent),
            );
        }
    }
}

/// 4×3 hit targets are contiguous. Even on a short screen where the
/// circles shrink, every point between adjacent keys presses a digit.
fn keypad(ui: &mut Ui, r: Rect, accent: Color, disabled: bool) -> Hit {
    let s = ui.accounts.design;
    let t = ui.theme;
    let gap = s.key_gap.min(r.h * 0.045).min(r.w * 0.046);
    let size = ((r.h - 3. * gap) / 4.)
        .min((r.w - 2. * gap) / 3.)
        .min(s.key_size);
    let step_y = (r.h + gap) / 4.;
    let step_x = (size + gap + 6.).min(r.w / 3.);
    let font = TextStyle {
        size: s.digit_size.min(size * 0.54),
        line: size * 0.74,
        tracking: 0.,
        ..text::BODY_LG
    };
    let mut hit = Hit::None;
    for (position, slot) in s.keys().enumerate() {
        let x = r.center().x + (position % 3) as f32 * step_x - step_x;
        let y = r.y + (position / 3) as f32 * step_y + 0.5 * (step_y - gap);
        let top = (y - step_y / 2.).max(r.y);
        let target = Rect::new(
            x - step_x / 2.,
            top,
            step_x,
            (y + step_y / 2.).min(r.bottom()) - top,
        );
        let id = id2(id("login-pad"), slot as u64);
        let resp = ui.interact(id, target);
        let hover = ui.hover_t(id, resp.hovered && !disabled);
        let press = ui.hover_t(id2(id, 32), resp.down && !disabled);
        let side = size * (1. + 0.035 * hover - 0.088 * press);
        let key = Rect::new(x - side / 2., y - side / 2., side, side);
        let fill = match slot {
            9 => s.key(t).with_alpha(0.69 + hover * 0.28),
            11 => accent,
            _ => s
                .key(t)
                .mix(t.surface_raised, 0.42)
                .with_alpha(0.78 + hover * 0.22),
        };
        let ink = if slot != 11 {
            t.ink
        } else if accent == t.accent {
            t.on_accent
        } else {
            Color::WHITE
        };
        ui.lens(
            key,
            side * s.key_radius,
            fill.mix(t.accent, press * 0.36)
                .fade(if disabled { 0.38 } else { 1. }),
        );
        match slot {
            9 => ui.icon_w(Icon::IErase, key.inset(side * 0.29), ink, 1.06),
            11 => ui.icon_w(Icon::IForward, key.inset(side * 0.27), ink, 1.25),
            _ => {
                let digit = if slot == 10 { b'0' } else { b'1' + slot as u8 };
                ui.p.text_in(
                    key,
                    &font,
                    (digit as char).encode_utf8(&mut [0; 4]),
                    ink,
                    0.5,
                );
            }
        }
        if resp.clicked && !disabled {
            hit = match slot {
                9 => Hit::Erase,
                11 => Hit::Next,
                10 => Hit::Digit('0'),
                _ => Hit::Digit((b'1' + slot as u8) as char),
            };
        }
    }
    hit
}
