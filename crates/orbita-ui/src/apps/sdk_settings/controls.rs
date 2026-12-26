//! Stateful settings widgets. Geometry, labels and placement come from OV01.
use super::super::{AppCx, native::Widget};
use crate::{
    geom::Rect,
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
    Icons,
    Volume,
    Timezone,
    PointerSize,
    RefreshNetwork,
    OpenHome,
    Redact,
    CameraRequests,
    MicrophoneRequests,
}
const _: () = assert!((Control::MicrophoneRequests as u32) < u64::BITS);


pub(super) struct State {
    pub gallery: wallpaper::PreviewCache,
    pub network: Option<String>,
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
            Blur | Volume | PointerSize | Timezone => {
                let rect = pair(cx, &field, 242.);
                let time = matches!(control, Timezone);
                let (label, slider) = rect.split_left(if time { 72. } else { 52. });
                let mut v = match control {
                    Volume => cx.settings.volume,
                    PointerSize => (cx.settings.cursor_size - 16.) / 48.,
                    Timezone => ((cx.settings.utc_offset as f32 + 720.) / 1560.).clamp(0., 1.),
                    _ => cx.settings.look.blur / 1.5,
                };
                if slider.w >= 26. && cx.ui.slider(id, slider.inset_xy(10., 0.), &mut v) {
                    let f = v.clamp(0., 1.);
                    match control {
                        Volume => cx.settings.volume = f,
                        PointerSize => cx.settings.cursor_size = 16. + (f * 48. + 0.5) as u32 as f32,
                        Timezone => cx.settings.utc_offset = (f * 104. + 0.5) as i16 * 15 - 720,
                        _ => cx.settings.look.blur = f * 1.5,
                    }
                }
                let reading = match control {
                    Volume => format!("{:.0}%", cx.settings.volume * 100.),
                    PointerSize => format!("{:.0} px", cx.settings.cursor_size),
                    Timezone => {
                        let offset = cx.settings.utc_offset;
                        let min = offset.unsigned_abs();
                        format!("{}{:02}:{:02}", if offset < 0 { "-" } else { "+" }, min / 60, min % 60)
                    }
                    _ => format!("{:.0}%", cx.settings.look.blur * 100.),
                };
                cx.ui.p.text_in(label, &text::MONO_SM, &reading, t.ink_muted, 0.);
            }
            CameraRequests | MicrophoneRequests => {
                let rect = pair(cx, &field, 44.);
                let camera = matches!(control, CameraRequests);
                let mut allow = if camera { cx.settings.camera_allowed() } else { cx.settings.microphone_allowed() };
                cx.ui.toggle(id, rect.center_box(44., 26.), &mut allow);
                if camera {
                    cx.settings.allow_camera_requests(allow);
                } else {
                    cx.settings.allow_microphone_requests(allow);
                }
            }
            Redact | Noise | Animations | Fps | Vsync | Dnd | Sounds => {
                let rect = pair(cx, &field, 44.);
                let setting = match control {
                    Redact => &mut cx.settings.redact,
                    Noise => &mut cx.settings.look.noise,
                    Animations => &mut cx.settings.look.animations,
                    Fps => &mut cx.settings.show_fps,
                    Vsync => &mut cx.settings.vsync,
                    Dnd => &mut cx.settings.dnd,
                    _ => &mut cx.settings.sounds,
                };
                cx.ui.toggle(id, rect.center_box(44., 26.), setting);
            }
            Theme | Cursor | Panel | Launcher | Language | Shortcut | Icons => {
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
                    Icons => (
                        cx.settings.icon_style as usize,
                        &[
                            lang.text("Цветные", "Color"),
                            lang.text("Акцент", "Tinted"),
                            lang.text("Моно", "Mono"),
                        ],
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
                let width = match control { Icons => 306., Shortcut => 420., _ => 216. };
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
                        Icons => if let Some(style) = crate::shell::IconStyle::from_index(selected as u32) {
                            cx.settings.icon_style = style;
                        },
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
            Wifi => rows(cx, &field, &[(field.label, lang.text("Драйвер недоступен", "No driver available").into())]),
            Wired => {
                let current;
                let network = match &self.network {
                    Some(info) => info.as_str(),
                    None => {
                        current = cx.sys.network();
                        current.as_str()
                    }
                };
                let info = orbita_sdk::sys::net::InterfaceAddress::parse(network);
                let link = match cx.sys.ethernet_up().or_else(|| info.map(|i| i.up)) {
                    Some(true) => lang.text("Подключено", "Connected"),
                    Some(false) => lang.text("Отключено", "Disconnected"),
                    None => lang.text("Нет адаптера", "No adapter"),
                };
                let name = info.map_or("—", |i| i.name);
                let address = info.map(|i| format!("{}/{}", i.address, i.prefix));
                let gateway = info.and_then(|i| i.gateway).map(|ip| format!("{ip}"));
                rows(cx, &field, &[
                    (field.label, link.into()),
                    (lang.text("Адаптер", "Adapter"), name.into()),
                    (lang.text("Адрес IPv4", "IPv4 address"), address.unwrap_or_else(|| "—".into())),
                    (lang.text("Шлюз", "Gateway"), gateway.unwrap_or_else(|| "—".into())),
                ]);
            }
            Notify | OpenHome | RefreshNetwork => {
                let label = match control {
                    OpenHome => lang.text("Открыть", "Open"),
                    RefreshNetwork => lang.text("Обновить", "Refresh"),
                    _ => lang.text("Показать", "Show"),
                };
                let rect = pair(cx, &field, 124.);
                if cx.ui.button(id, rect, label, ButtonKind::Primary, ButtonSize::Md, None).clicked {
                    if let Some(remote) = remote {
                        let action = match control {
                            OpenHome => "change\nopen_home 1",
                            RefreshNetwork => "page\nnetwork",
                            _ => "change\nnotify 1",
                        };
                        remote.post(String::from(action));
                    } else {
                        match control {
                            OpenHome => Self::open_home(cx),
                            RefreshNetwork => self.network = Some(cx.sys.network()),
                            _ => Self::notify(cx),
                        }
                    }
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
            Profile => {
                let info = cx.sys.info();
                rows(cx, &field, &[
                    (field.label, String::from("/home/user")),
                    (lang.text("Имя устройства", "Hostname"), info.hostname),
                    (lang.text("Язык", "Language"), lang.key().into()),
                ]);
            }
            About => {
                let values = super::super::about::facts(cx);
                rows(cx, &field, &values);
            }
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
            } else {
                cx.ui.p.bitmap_card(r, radius::MD, theme.accent, || self.gallery.procedural(wp, &theme));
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

    pub(super) fn open_home(cx: &mut AppCx) {
        cx.requests.push(crate::apps::Request::Open(
            crate::apps::AppKind::Files, Some(String::from("/home/user")),
        ));
    }
}
