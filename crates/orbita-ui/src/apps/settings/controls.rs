//! Stateful settings widgets. Geometry, labels and placement come from OV01.
use super::super::{AppCx, native::Widget};
use crate::{
    geom::{Rect, Vec2},
    gfx::Paint,
    input::layout_shortcut::LayoutShortcut,
    shell::{Notice, Status, Wallpaper, wallpaper},
    tokens::{AccentChoice, ThemeMode, radius, text},
    ui::{ButtonKind, ButtonSize, CursorKind, id2},
};
use alloc::{format, string::String};

#[derive(Clone, Copy)]
pub(in crate::apps) enum Control {
    Gallery,
    Theme,
    Accent,
    Wallpaper,
    Blur,
    Noise,
    Animations,
    Cursor,
    Panel,
    Launcher,
    Sounds,
    FrameStats,
    Fps,
    Vsync,
    Hardware,
    Wifi,
    Wired,
    Dnd,
    Notify,
    Security,
    Profile,
    About,
    Language,
    Shortcut,
}

pub(super) struct State {
    pub gallery: wallpaper::PreviewCache,
    pub network: Option<String>,
    pub auto_login: bool,
    pub sync: bool,
    pub remote: bool,
}

fn pair(cx: &mut AppCx, field: &Widget, width: f32) -> Rect {
    let bounds = field.rect;
    let (label, control) = if bounds.w < width + 146. && (width > 70. || bounds.w < 110.) {
        let (label, rest) = bounds.split_top(22.);
        (label, rest.center_box(width.min(rest.w), 32.))
    } else {
        let (label, rest) = bounds.split_right(width);
        (label, rest.center_box(rest.w, 34.))
    };
    let title = cx
        .ui
        .p
        .ellipsize(&field.style, field.label, (label.w - 6.).max(0.));
    cx.ui.p.text_in(label, &field.style, &title, field.ink, 0.);
    control
}

fn rows(cx: &mut AppCx, field: &Widget, values: &[(&str, String)]) {
    let row_h = field.rect.h / values.len().max(1) as f32;
    for (i, (key, value)) in values.iter().enumerate() {
        let row = Rect::new(field.rect.x, field.rect.y + i as f32 * row_h, field.rect.w, row_h);
        let (left, right) = row.split_left((row.w * 0.37).min(180.));
        let title = cx.ui.p.ellipsize(&field.style, key, (left.w - 8.).max(0.));
        let v = cx.ui.p.ellipsize(&text::MONO_SM, value, right.w);
        cx.ui.p.text_in(left, &field.style, &title, field.ink, 0.);
        cx.ui
            .p
            .text_in(right, &text::MONO_SM, &v, cx.ui.theme.ink_muted, 1.);
        if v != *value && cx.ui.hovering(row) {
            cx.ui.show_tooltip(value, row);
        }
    }
}

impl State {
    pub(super) fn draw(&mut self, cx: &mut AppCx, field: Widget<'_>, control: Control,
                       remote: Option<&mut crate::apps::workspace::Endpoint>) {
        use Control::*;
        let lang = cx.settings.language;
        let id = cx.id(field.id);
        let t = cx.ui.theme;
        match control {
            Gallery => self.wallpapers(cx, field.rect),
            Accent => {
                let group = pair(cx, &field, 190.);
                let w = group.w / AccentChoice::ALL.len() as f32;
                let base = crate::tokens::Theme::for_mode(cx.settings.mode);
                for (i, accent) in AccentChoice::ALL.into_iter().enumerate() {
                    let cell = Rect::new(group.x + i as f32 * w, group.y, w, group.h);
                    let size = (w - 8.).clamp(4., 24.);
                    let swatch = cell.center_box(size, size);
                    cx.ui
                        .p
                        .rect(swatch, size / 2., Paint::Solid(accent.swatch(&base)));
                    if cx.settings.accent == accent {
                        cx.ui
                            .p
                            .stroke_rect(swatch.inset(-3.), size / 2. + 3., 2., t.accent_line);
                    }
                    let resp = cx.ui.interact(id2(id, i as u64), cell);
                    if resp.clicked {
                        cx.settings.accent = accent;
                    }
                    if resp.hovered {
                        cx.ui.cursor = CursorKind::Hand;
                    }
                }
            }
            Wallpaper => {
                let rect = pair(cx, &field, 226.);
                let names = crate::shell::Wallpaper::ALL.map(crate::shell::Wallpaper::title);
                let wp = cx.settings.wallpaper;
                if field.rect.w >= 512. && wp.preview_png().is_some() {
                    let preview = Rect::new(rect.x - 86., rect.center().y - 22., 72., 44.);
                    cx.ui
                        .p
                        .wallpaper_preview(preview, 6., t.accent, wp, &mut self.gallery);
                }
                if let Some(i) = cx.ui.select(id, rect, &names, wp.index()) {
                    cx.settings.wallpaper = crate::shell::Wallpaper::from_index(i);
                }
            }
            Blur => {
                let rect = pair(cx, &field, 242.);
                let (label, slider) = rect.split_left(52.);
                let mut v = cx.settings.look.blur / 1.5;
                if cx.ui.slider(id, slider.inset_xy(10., 0.), &mut v) {
                    cx.settings.look.blur = v * 1.5;
                }
                cx.ui.p.text_in(
                    label,
                    &text::MONO_SM,
                    &format!("{:.0}%", cx.settings.look.blur * 100.),
                    t.ink_muted,
                    0.,
                );
            }
            Wifi | Noise | Animations | Fps | Vsync | Dnd | Sounds => {
                let rect = pair(cx, &field, 44.);
                let setting = match control {
                    Wifi => &mut cx.settings.wifi,
                    Noise => &mut cx.settings.look.noise,
                    Animations => &mut cx.settings.look.animations,
                    Fps => &mut cx.settings.show_fps,
                    Vsync => &mut cx.settings.vsync,
                    Dnd => &mut cx.settings.dnd,
                    _ => &mut cx.settings.sounds,
                };
                cx.ui.toggle(id, rect.center_box(44., 26.), setting);
            }
            Theme | Cursor | Panel | Launcher | Language | Shortcut => {
                let shortcuts = [
                    LayoutShortcut::LeftAltShift,
                    LayoutShortcut::CtrlShiftSpace,
                    LayoutShortcut::Disabled,
                ];
                let (mut selected, labels): (usize, &[&str]) = match control {
                    Theme => (
                        usize::from(cx.settings.mode == ThemeMode::Light),
                        &[lang.text("Тёмная", "Dark"), lang.text("Светлая", "Light")],
                    ),
                    Cursor => (
                        usize::from(cx.settings.look.accent_cursor),
                        &[lang.text("Основной", "Default"), lang.text("Цветной", "Accent")],
                    ),
                    Panel => (
                        usize::from(cx.settings.bottom),
                        &[lang.text("Док", "Dock"), lang.text("Панель", "Taskbar")],
                    ),
                    Launcher => (
                        usize::from(cx.settings.list_launcher),
                        &[lang.text("Сетка", "Grid"), lang.text("Список", "List")],
                    ),
                    Language => (
                        usize::from(cx.settings.language == orbita_abi::appearance::Language::English),
                        &["Русский", "English"],
                    ),
                    _ => (
                        shortcuts
                            .iter()
                            .position(|&v| v == cx.settings.layout_shortcut)
                            .unwrap_or(0),
                        &["Alt+Shift", "Ctrl+Shift+Space", lang.text("Выкл.", "Off")],
                    ),
                };
                let width = if labels.len() == 3 { 420. } else { 216. };
                let rect = pair(cx, &field, width);
                let changed = if rect.w * 1.05 < width {
                    if let Some(index) = cx.ui.select(id, rect, labels, selected) {
                        selected = index;
                        true
                    } else {
                        false
                    }
                } else {
                    cx.ui.segmented(id, rect, labels, &mut selected)
                };
                if changed {
                    match control {
                        Theme => {
                            cx.settings.mode = if selected == 0 {
                                ThemeMode::Dark
                            } else {
                                ThemeMode::Light
                            }
                        }
                        Cursor => cx.settings.look.accent_cursor = selected == 1,
                        Panel => cx.settings.bottom = selected == 1,
                        Launcher => cx.settings.list_launcher = selected == 1,
                        Language => {
                            cx.settings.language = if selected == 0 {
                                orbita_abi::appearance::Language::Russian
                            } else {
                                orbita_abi::appearance::Language::English
                            }
                        }
                        _ => cx.settings.layout_shortcut = shortcuts[selected],
                    }
                }
            }
            FrameStats => rows(
                cx,
                &field,
                &[
                    (
                        field.label,
                        format!("{:.0} {}", cx.stats.fps, lang.text("обн/с", "updates/s")),
                    ),
                    (
                        lang.text("Кадр", "Frame"),
                        format!(
                            "CPU {:.2} ms · {} {:.2} ms · {} {}",
                            cx.stats.cpu_ms,
                            lang.text("рендер", "render"),
                            cx.stats.gpu_ms,
                            cx.stats.instances,
                            lang.text("примитивов", "primitives")
                        ),
                    ),
                ],
            ),
            Hardware => {
                let screen = cx.ui.screen();
                let scale = cx.ui.p.scale;
                let info = cx.sys.info();
                rows(
                    cx,
                    &field,
                    &[
                        (
                            lang.text("Разрешение", "Resolution"),
                            format!(
                                "{}×{} (×{:.2})",
                                (screen.w * scale) as u32,
                                (screen.h * scale) as u32,
                                scale
                            ),
                        ),
                        (lang.text("Видеоадаптер", "Adapter"), info.gpu),
                        (lang.text("Рендерер", "Renderer"), info.renderer),
                        (lang.text("Платформа", "Platform"), info.machine),
                    ],
                );
            }
            Wired => {
                let network = self.network.clone().unwrap_or_else(|| cx.sys.network());
                rows(
                    cx,
                    &field,
                    &[
                        (field.label, network),
                        (
                            "Wi-Fi",
                            if cx.settings.wifi {
                                "orbita-net".into()
                            } else {
                                lang.text("Выключено", "Off").into()
                            },
                        ),
                        (
                            lang.text("Брандмауэр", "Firewall"),
                            lang.text("Нет данных о фильтрах", "Filter status unavailable")
                                .into(),
                        ),
                    ],
                );
            }
            Notify => {
                let rect = pair(cx, &field, 124.);
                if cx
                    .ui
                    .button(
                        id,
                        rect,
                        lang.text("Показать", "Show"),
                        ButtonKind::Primary,
                        ButtonSize::Md,
                        None,
                    )
                    .clicked
                {
                    if let Some(remote) = remote {
                        remote.post(String::from("change\nnotify 1"));
                    } else { Self::notify(cx); }
                }
            }
            Security => rows(
                cx,
                &field,
                &[
                    (field.label, lang.text("Сведения", "Overview").into()),
                    (
                        lang.text("Изоляция", "Isolation"),
                        lang.text("Нативные пакеты в ring 3", "Native packages in ring 3")
                            .into(),
                    ),
                    (
                        lang.text("Обновления", "Updates"),
                        lang.text("Не проверялись", "Not checked").into(),
                    ),
                    (
                        lang.text("Подпись пакетов", "Signatures"),
                        lang.text("Не реализовано", "Unavailable").into(),
                    ),
                ],
            ),
            Profile => self.account(cx, &field),
            About => super::super::about::about_page(cx, field.rect.inset_xy(0., 8.)),
        }
    }

    pub(super) fn notify(cx: &mut AppCx) {
        let lang = cx.settings.language;
        for (status, title) in [
            (Status::Info, lang.text("Информация", "Information")),
            (Status::Success, lang.text("Готово", "Success")),
            (Status::Warning, lang.text("Предупреждение", "Warning")),
            (Status::Danger, lang.text("Ошибка", "Error")),
        ] {
            cx.notify(Notice::new(
                title, lang.text("Проверка уведомлений", "Notification test"), status,
            ));
        }
    }

    fn wallpapers(&mut self, cx: &mut AppCx, area: Rect) {
        let columns = if area.w < 320. { 3 } else { 4 };
        let rows = Wallpaper::ALL.len().div_ceil(columns);
        let cell_w = area.w / columns as f32;
        let cell_h = area.h / rows as f32;
        let w = (cell_w - 12.).min((cell_h - 12.) * 1.6);
        if w < 4. {
            return;
        }
        let theme = cx.ui.theme;
        let screen = cx.ui.screen();
        for (i, wp) in Wallpaper::ALL.into_iter().enumerate() {
            let cell = Rect::new(
                area.x + (i % columns) as f32 * cell_w,
                area.y + (i / columns) as f32 * cell_h,
                cell_w,
                cell_h,
            );
            let r = cell.center_box(w, w / 1.6);
            let response = cx.ui.interact(id2(cx.id("wp"), i as u64), r);
            if wp.preview_png().is_some() {
                cx.ui
                    .p
                    .wallpaper_preview(r, radius::MD, theme.accent, wp, &mut self.gallery);
            } else if screen.w > 0. {
                cx.ui.push_clip(r, radius::MD);
                cx.ui
                    .p
                    .push_transform(Vec2::ZERO, w / screen.w, Vec2::new(r.x, r.y));
                let full = Rect::new(0., 0., screen.w, screen.w / 1.6);
                wallpaper::draw(&mut cx.ui.p, &theme, wp, full, false);
                cx.ui.p.pop_transform();
                cx.ui.pop_clip();
            }
            if cx.settings.wallpaper == wp {
                cx.ui
                    .p
                    .stroke_rect(r.inset(-3.), radius::MD + 3., 2., theme.accent_line);
            } else if response.hovered {
                cx.ui
                    .p
                    .stroke_rect(r.inset(-3.), radius::MD + 3., 2., theme.stroke_default);
            }
            if response.clicked {
                cx.settings.wallpaper = wp;
            }
            if response.hovered {
                cx.ui.cursor = CursorKind::Hand;
                cx.ui.show_tooltip(wp.title(), r);
            }
        }
    }

    fn account(&mut self, cx: &mut AppCx, field: &Widget) {
        let lang = cx.settings.language;
        let r = field.rect;
        let t = cx.ui.theme;
        let pos = |offset| Vec2::new(r.x, r.y + offset);
        cx.ui.p.text(pos(12.), &text::TITLE_MD, field.label, field.ink);
        cx.ui
            .p
            .text(pos(42.), &text::MONO_SM, "orbita@node · /home/user", t.ink_muted);
        let role = lang.text("Администратор", "Administrator");
        let width = cx.ui.tag(pos(66.), role);
        cx.ui.tag(
            Vec2::new(r.x + width + 8., r.y + 66.),
            lang.text("Разработчик", "Developer"),
        );
        // These controls were originally a static showcase. Keep their state
        // local, without promising account services the OS cannot provide.
        cx.ui.p.text(
            pos(100.),
            &text::BODY_SM,
            lang.text("Предпросмотр профиля", "Profile preview"),
            t.ink_muted,
        );
        cx.ui.checkbox(
            cx.id("profile.login"),
            pos(124.),
            lang.text("Входить автоматически", "Automatic login"),
            &mut self.auto_login,
        );
        cx.ui.checkbox(
            cx.id("profile.sync"),
            pos(152.),
            lang.text("Синхронизировать настройки", "Sync settings"),
            &mut self.sync,
        );
        if cx
            .ui
            .radio(
                cx.id("profile.local"),
                pos(180.),
                lang.text("Локальный профиль", "Local profile"),
                !self.remote,
            )
            .clicked
        {
            self.remote = false;
        }
        if cx
            .ui
            .radio(
                cx.id("profile.network"),
                pos(208.),
                lang.text("Сетевой профиль", "Network profile"),
                self.remote,
            )
            .clicked
        {
            self.remote = true;
        }
    }
}
