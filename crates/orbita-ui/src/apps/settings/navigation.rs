//! Adaptive two-column navigation and the phone's single-page index.
use super::*;
use crate::{anim::Ease, input::Key, tokens::motion};

impl Section {
    fn matches(self, query: &str) -> bool {
        if query.is_empty() || self.key().contains(query) {
            return true;
        }
        let words = match self {
            Self::Appearance => {
                "тема фон обои картинка светлая тёмная темная акцент цвет интерфейс эффекты темп анимации скорость переходов blur theme light dark colour wallpaper background animations motion pace animation speed"
            }
            Self::Network => "сеть интернет ethernet wi-fi wifi адрес ip internet bluetooth блютуз ble nearby передача рядом hci",
            Self::Sound => "громкость динамики музыка микшер звук volume speakers mixer audio",
            Self::Account => "пользователь профиль имя пароль вход блокировка код пин администратор права user name profile login lock password pin admin root",
            Self::Display => {
                "графика масштаб размер разрешение ночной свет кадры герц монитор fps screen scale night light resolution"
            }
            Self::Desktop => {
                "док скроется панель курсор указатель значки иконки меню приложения dock panel cursor pointer icons launcher"
            }
            Self::Language => {
                "регион часовой пояс время часы язык раскладка клавиатура keyboard layouts region time zone clock locale"
            }
            Self::Notifications => "не беспокоить баннеры оповещения alerts banners focus quiet",
            Self::Developer => "usb терминал консоль инструменты отладка разработчик developer terminal console debug tools",
            Self::Security => "установка приложения права privacy permissions vpn впн wireguard туннель маршруты tunnel",
            Self::About => "сведения о системе версия system version orbita",
        };
        words.contains(query)
    }
    fn tint(self) -> Color {
        Color::rgb_hex(match self {
            Self::Notifications => 0xf34253,
            Self::Language => 0x447ae8,
            Self::Account => 0x888fac,
            Self::About => 0x4254ec,
            _ => 0x4973c7,
        })
    }
}

impl SettingsApp {
    pub(super) fn change(&mut self, cx: &mut AppCx, next: Option<Section>) {
        self.index = next.is_none();
        if let Some(s) = next {
            self.section = s;
        }
        self.scroll = 0.;
        cx.ui.focus = None;
        if cx.ui.look.animations {
            cx.ui.anims.start(
                cx.id("section-transition"),
                0.,
                1.,
                motion::BASE,
                Ease::Out,
                cx.ui.now,
            );
        }
    }

    fn navigation(&mut self, cx: &mut AppCx, side: Rect, single: bool) {
        let ui_mode = cx.ui.settings_design;
        let t = cx.ui.theme;
        let language = cx.settings.language;
        let locale = cx.ui.locale.clone();
        let x = if single { 18. } else { 12. };
        let card = side.inset_xy(x, 0.);
        let top = if single { 64. } else { 10. };
        if single {
            cx.ui.p.text(
                Vec2::new(card.x, side.y + 14.),
                &text::TITLE_LG,
                language.text("Настройки", "Settings"),
                t.ink,
            );
        } else {
            cx.ui.p.rect(
                side,
                Radii {
                    tl: 0.,
                    tr: 0.,
                    br: 0.,
                    bl: radius::XL,
                },
                Paint::Solid(t.surface_sunken.percent(0.26)),
            );
            cx.ui.p.rect(
                Rect::new(side.right() - 1., side.y, 1., side.h),
                0.,
                Paint::Solid(t.stroke_subtle),
            );
        }
        let search_rect = Rect::new(card.x, side.y + top, card.w, if single { 46. } else { 36. });
        let id = cx.id("search");
        let old_count = self.search.text.len();
        let start = cx.ui.text_field(
            id,
            search_rect,
            &mut self.search,
            language.text("Поиск", "Search"),
            Some(Icon::ISearch),
        );
        let q = self.search.text.to_lowercase();
        if old_count != self.search.text.len() {
            self.nav_scroll = 0.;
            self.result = 0;
        }
        let mut pages = ui_mode.pages;
        let mut count = 0;
        for s in ui_mode.pages {
            let title = locale.section(s.key(), s.title(language));
            if !s.matches(&q) && !title.to_lowercase().contains(&q) {
                continue;
            }
            pages[count] = s;
            count += 1;
        }
        let list = Rect::new(
            side.x,
            search_rect.bottom() + 14.,
            side.w,
            (side.bottom() - search_rect.bottom() - 22.).max(1.),
        );
        let step = if single {
            ui_mode.step.max(58.)
        } else {
            ui_mode.step
        };
        let searching = cx.ui.focus == Some(id);
        if count == 0 {
            cx.ui.p.text_in(
                Rect::new(card.x, list.y, card.w, 44.),
                &text::LABEL_MD,
                language.text("Ничего не найдено", "No results"),
                t.ink_muted,
                0.5,
            );
            return;
        }
        self.result = self.result.min(count - 1);
        let mut selected = None;
        if searching {
            let input = &cx.ui.input;
            if input.pressed(Key::Down) || input.pressed(Key::Up) {
                self.result = (self.result
                    + if input.pressed(Key::Down) {
                        1
                    } else {
                        count - 1
                    })
                    % count;
                self.nav_scroll = self
                    .nav_scroll
                    .min(step * self.result as f32)
                    .max((self.result + 1) as f32 * step - list.h);
            }
            if start.clicked {
                selected = Some(pages[self.result]);
            }
        }
        let offset = cx.ui.scroll(
            cx.id("nav-list"),
            list,
            count as f32 * step + 8.,
            &mut self.nav_scroll,
        );
        cx.ui.push_clip(list, 0.);
        if single {
            group(
                cx.ui,
                Rect::new(card.x, list.y - offset, card.w, count as f32 * step),
            );
        }
        for (i, &s) in pages[..count].iter().enumerate() {
            let title = locale.section(s.key(), s.title(language));
            let row = Rect::new(card.x, list.y + step * i as f32 - offset, card.w, step);
            if row.intersect(&list).is_empty() {
                continue;
            }
            let key = id2(cx.id("sec"), s as u64);
            let response = cx.ui.interact(key, row);
            let on = if searching {
                self.result == i
            } else {
                !single && self.section == s
            };
            let hover = cx.ui.hover_t(
                key,
                if single {
                    response.down
                } else {
                    response.hovered
                },
            );
            let k = cx.ui.anim(
                id2(key, 1),
                if on { 1. } else { 0. },
                motion::FAST,
                Ease::Soft,
            );
            if hover + k > 0.001 {
                cx.ui.p.rect(
                    row.inset_xy(0., 2.),
                    (ui_mode.radius * 0.65).min(14.),
                    Paint::Solid(t.accent.with_alpha(0.05 * hover + 0.14 * k)),
                );
            }
            if response.hovered {
                cx.ui.cursor = CursorKind::Hand;
            }
            let side = if single { 32. } else { (step - 9.).min(24.) };
            let tile = Rect::new(
                row.x + if single { 14. } else { 10. },
                row.center().y - side * 0.5,
                side,
                side,
            );
            if ui_mode.color && cx.ui.look.icon_style != 1 {
                if !super::super::icon_pack::stock(
                    cx.ui,
                    if s == Section::About {
                        "orbita"
                    } else {
                        s.key()
                    },
                    tile,
                ) {
                    let c = s.tint();
                    cx.ui.p.rect(
                        tile,
                        side * 0.26,
                        Paint::linear(160., c.mix(Color::WHITE, 0.24), c),
                    );
                    cx.ui.icon(s.icon(), tile.inset(side * 0.16), Color::WHITE);
                }
            } else {
                cx.ui.icon(
                    s.icon(),
                    tile.inset(side * 0.08),
                    t.ink.mix(t.accent_text, k),
                );
            }
            let style = if single {
                text::TITLE_SM
            } else {
                text::LABEL_MD
            };
            let tx = tile.right() + if single { 14. } else { 11. };
            let w = row.right() - tx - if single { 40. } else { 6. };
            let label = cx.ui.p.ellipsize(&style, title, w);
            cx.ui
                .p
                .text_in(Rect::new(tx, row.y, w, row.h), &style, &label, t.ink, 0.);
            if single {
                cx.ui.icon(
                    Icon::IChevR,
                    Rect::new(row.right() - 34., row.center().y - 9., 18., 18.),
                    t.ink_faint,
                );
                if i + 1 < count {
                    cx.ui.p.rect(
                        Rect::new(tx, row.bottom() - 1., row.right() - tx, 1.),
                        0.,
                        Paint::Solid(t.stroke_subtle),
                    );
                }
            }
            if response.clicked {
                selected = Some(s);
            }
        }
        cx.ui.pop_clip();
        if selected.is_some() {
            self.change(cx, selected);
        }
    }

    pub(super) fn panel(&mut self, cx: &mut AppCx, body: Rect) -> Option<Rect> {
        let sidebar = cx.ui.settings_design.sidebar;
        let single = cx.ui.touch || body.w < sidebar + 474.;
        if !single {
            let (side, main) = body.split_left(sidebar);
            self.navigation(cx, side, false);
            return Some(main.inset_xy(26., 16.));
        }
        if self.index {
            self.navigation(cx, body, true);
            return None;
        }
        let t = cx.ui.theme;
        let back = Rect::new(body.x + 6., body.y, 148., 46.);
        let response = cx.ui.interact(cx.id("nav-back"), back);
        let color = t.accent_text.fade(if response.down { 0.58 } else { 1. });
        if response.hovered {
            cx.ui.cursor = CursorKind::Hand;
        }
        cx.ui.icon(
            Icon::IChevL,
            Rect::new(back.x + 4., back.y + 13., 20., 20.),
            color,
        );
        cx.ui.p.text_in(
            Rect::new(back.x + 25., back.y, 116., back.h),
            &text::TITLE_SM,
            cx.settings.language.text("Настройки", "Settings"),
            color,
            0.,
        );
        if response.clicked {
            self.change(cx, None);
        }
        Some(Rect::new(
            body.x + 18.,
            back.bottom(),
            (body.w - 28.).max(20.),
            (body.h - 56.).max(1.),
        ))
    }
}
