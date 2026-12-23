//! Оболочка рабочего стола Orbita OS.
//!
//! [`Desktop`] — корневой объект: хранит окна, настройки, уведомления,
//! состояние лаунчера и центра управления, и каждый кадр собирает экран:
//!
//! ```text
//! обои (кэш) → иконки рабочего стола → окна (по z) → верхняя панель
//!   → док → лаунчер → центр управления → тосты → меню → подсказка → курсор
//! ```
//!
//! ```
//! use orbita_ui::{Desktop, FrameInput, apps::AppKind};
//! let mut d = Desktop::new(orbita_ui::system::DemoSystem::boxed());
//! d.open(AppKind::Terminal, None);
//! let f = d.frame(&FrameInput { width: 1280, height: 800, scale: 1.0, time: 1.0, ..Default::default() });
//! assert!(f.batches.len() >= 2); // обои + стекло окна
//! ```

extern crate alloc;

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use orbita_abi::appearance::{Appearance, Language, Theme};

use crate::anim::Ease;
use crate::apps::{App, AppCx, AppKind, Request};
use crate::color::Color;
use crate::geom::{Rect, Vec2};
use crate::gfx::{Frame, Paint, Shadow};
use crate::icons::Icon;
use crate::input::{FrameInput, Key};
use crate::math;
use crate::system::SystemPort;
use crate::tokens::{self, AccentChoice, ThemeMode, motion, text};
use crate::ui::{CursorKind, Look, Ui, id, id2};

pub mod chrome;
#[cfg(feature = "system")]
pub mod resources;
mod design;
mod icon_style;
pub use icon_style::IconStyle;
mod panel;
mod dock;
pub(crate) mod transfer;
mod window_controls;
mod view_open;
pub use view_open::ViewOpen;
pub mod logo;
pub mod wallpaper;
mod preferences;

pub use wallpaper::Wallpaper;

// Painting and the optional off-screen alternate theme use the same shadow.
pub(crate) fn window_shadow(mode: ThemeMode, focus: f32) -> Shadow {
    let base = match mode {
        ThemeMode::Dark => Shadow::new(0.0, 24.0, 70.0, -14.0, Color::hex(0x00000073)),
        ThemeMode::Light => Shadow::new(0.0, 24.0, 70.0, -14.0, Color::hex(0x1e3a8a40)),
    };
    Shadow { color: base.color.fade(0.55 + 0.45 * focus), ..base }
}

/// Common network label using the ASCII hyphen present in the UI font.
#[cfg(test)]
pub(crate) const WIFI_LABEL: &str = "Wi-Fi";

/// Maximum history entries; popups have their own smaller active queue.
const MAX_NOTICE_HISTORY: usize = 30;
/// Maximum popup cards, matching the desktop's four visible slots.
const MAX_ACTIVE_TOASTS: usize = 4;

/// Высота панели по умолчанию. Текущий дизайн учитывает [`Desktop::work_area`].
pub const TOPBAR_H: f32 = 40.0;
/// Высота заголовка окна по умолчанию.
pub const WINDOW_BAR_H: f32 = 46.0;

/// Настройки внешнего вида и поведения (сохраняются в сессии).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// Тема.
    pub mode: ThemeMode,
    /// Предпочтительный язык пользовательского интерфейса.
    pub language: Language,
    /// Active keyboard layout, independent of interface language.
    pub keyboard_layout: crate::input::layout_shortcut::KeyboardLayout,
    /// Physical hotkey preset for switching layouts.
    pub layout_shortcut: crate::input::layout_shortcut::LayoutShortcut,
    /// Акцентный цвет.
    pub accent: AccentChoice,
    /// Обои.
    pub wallpaper: Wallpaper,
    /// Блюр/шум/анимации/курсор.
    pub look: Look,
    /// Показывать FPS в верхней панели.
    pub show_fps: bool,
    /// Вертикальная синхронизация (просьба к платформе).
    pub vsync: bool,
    /// «Не беспокоить» — тосты не показываются.
    pub dnd: bool,
    /// Playback level from 0 (silent) to 1 (full scale).
    pub volume: f32,
    /// Single taskbar layout instead of floating dock.
    pub bottom: bool,
    /// Compact application list.
    pub list_launcher: bool,
    /// Cursor size in logical pixels.
    pub cursor_size: f32,
    /// Icon treatment for the launcher, dock and bottom taskbar.
    pub icon_style: IconStyle,
    /// Play system feedback sounds.
    pub sounds: bool,
    /// Displayed UTC offset of the local RTC in minutes.
    pub utc_offset: i16,
    /// Hide notification titles and text in transient popups, preserving history.
    pub redact: bool,
    /// Compatibility field from old UI01 profiles, ignored by the network driver.
    pub wifi: bool,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            mode: ThemeMode::Dark,
            language: Language::Russian,
            keyboard_layout: crate::input::layout_shortcut::KeyboardLayout::default(),
            layout_shortcut: crate::input::layout_shortcut::LayoutShortcut::default(),
            accent: AccentChoice::Blue,
            wallpaper: Wallpaper::WallA,
            look: Look::default(),
            show_fps: false,
            vsync: false,
            dnd: false,
            volume: 0.62,
            bottom: false, list_launcher: false, cursor_size: 28., icon_style: IconStyle::Color, sounds: true, utc_offset: 0,
            redact: false,
            wifi: false,
        }
    }
}

impl Settings {
    fn next_theme(&self) -> ThemeMode {
        if self.mode == ThemeMode::Dark { ThemeMode::Light } else { ThemeMode::Dark }
    }

    /// Return a coherent copy of theme and language without other settings.
    pub fn appearance(&self) -> Appearance {
        let theme = if self.mode == ThemeMode::Light { Theme::Light } else { Theme::Dark };
        Appearance { theme, language: self.language }
    }

    /// Apply only theme and language, keeping wallpaper, focus and other settings.
    pub fn set_appearance(&mut self, value: Appearance) {
        self.mode = if value.theme == Theme::Light { ThemeMode::Light } else { ThemeMode::Dark };
        self.language = value.language;
    }
}

/// Статус уведомления (цвет значка; всегда дублируется словом).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Информация (акцент).
    Info,
    /// Успех.
    Success,
    /// Внимание.
    Warning,
    /// Ошибка.
    Danger,
}

/// Уведомление: тост и запись в центре управления.
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    /// Заголовок.
    pub title: String,
    /// Текст.
    pub text: String,
    /// Статус.
    pub status: Status,
    /// Иконка значка.
    pub icon: Icon,
    /// Время появления (заполняет оболочка).
    pub time: f64,
    /// Уникальный номер (заполняет оболочка).
    pub id: u64,
    capture: Option<crate::clipboard::CaptureKey>,
}

impl Notice {
    /// Конструктор.
    ///
    /// ```
    /// use orbita_ui::shell::{Notice, Status};
    /// let n = Notice::new("Копирование завершено", "128 файлов в «Проекты»", Status::Success);
    /// assert_eq!(n.status, Status::Success);
    /// ```
    pub fn new(title: &str, text: &str, status: Status) -> Notice {
        let icon = match status {
            Status::Info => Icon::IDownload,
            Status::Success => Icon::ICheck,
            Status::Warning => Icon::IBell,
            Status::Danger => Icon::IClose,
        };
        Notice { title: String::from(title), text: String::from(text), status, icon, time: 0.0, id: 0, capture: None }
    }

    /// Associate this notice with one exact screenshot clipboard entry.
    /// A notice retains no pixel bytes and grants no app clipboard access.
    pub fn with_capture(mut self, key: crate::clipboard::CaptureKey) -> Self {
        self.capture = Some(key);
        self
    }
}

/// Статистика обновлений в госте (для монитора и счётчика).
#[derive(Clone, Debug)]
pub struct Stats {
    /// Текущая частота обновлений в госте (сообщает платформа).
    pub fps: f32,
    /// CPU-время кадра, мс.
    pub cpu_ms: f32,
    /// Время рендера в госте, мс, не аппаратное время GPU.
    pub gpu_ms: f32,
    /// История частоты обновлений в госте (кольцевой буфер).
    pub history: [f32; 240],
    /// Позиция записи в истории.
    pub head: usize,
    /// Инстансов в прошлом кадре.
    pub instances: usize,
    /// Пакетов (снимков стекла) в прошлом кадре.
    pub batches: usize,
    /// Время работы, сек.
    pub uptime: f64,
}

impl Default for Stats {
    fn default() -> Stats {
        Stats { fps: 0.0, cpu_ms: 0.0, gpu_ms: 0.0, history: [0.0; 240], head: 0, instances: 0, batches: 0, uptime: 0.0 }
    }
}

/// Открытое окно.
pub struct Window {
    /// Уникальный номер.
    pub id: u64,
    /// Приложение.
    pub app: App,
    /// Name of the package owning this SDK window, independent of its caption.
    pub package: Option<String>,
    /// Owner of a process-backed window. Remains stable across design swaps.
    pub owner: Option<u32>,
    #[cfg(feature = "system")]
    design_watch: Option<orbita_shell::design::Design>,
    /// Прямоугольник в обычном состоянии.
    pub rect: Rect,
    /// Развёрнуто на весь экран.
    pub maximized: bool,
    /// Свёрнуто в док.
    pub minimized: bool,
    /// Окно закрывается (идёт анимация, затем удаление).
    pub closing: bool,
    dock_source: Option<dock::Source>,
    drag_prev: Vec2,
    resize_prev: Vec2,
    fit_media: bool,
}

impl Window {
    // The SDK layout and the first actual frame determine the aspect
    // ratio. Keep the title position, stay within the original cascade
    // slot and yield permanently to manual resizing.
    fn fit_media_once(&mut self, title_height: f32) {
        if !self.fit_media { return; }
        let App::Native(view) = &self.app else { return; };
        if !view.has_presented_media() { return; }
        self.fit_media = false;
        let Some((width, height)) = view.intrinsic_media_size() else { return; };
        let body = self.rect.h - title_height;
        if self.maximized || width == 0 || height == 0 || body <= 0. { return; }
        let ratio = width as f32 / height as f32;
        self.rect.h = self.rect.h.min((title_height + math::round(self.rect.w / ratio)).max(240.));
        self.rect.w = self.rect.w.min(math::round(body * ratio).max(360.));
    }

    /// The process declares this policy separately from replaceable HTML/CSS.
    pub fn resizable(&self) -> bool {
        match &self.app {
            // Until the first VIEW_SHOW the loading placeholder has no
            // policy yet, so do not allow a resize during process startup.
            App::Native(v) => !v.fixed_size && !(v.title.is_empty() && self.package.as_deref() == Some("calculator")),
            App::Calculator(_) => false,
            _ => true,
        }
    }

    /// Group installed apps with their launcher icon even after a caption change.
    pub fn kind(&self) -> AppKind {
        match self.package.as_deref() {
            Some("about") => AppKind::About,
            Some("files") => AppKind::Files,
            Some("settings") => AppKind::Settings,
            Some("monitor") => AppKind::Monitor,
            Some("calculator") => AppKind::Calculator,
            Some("images") => AppKind::Images,
            Some("video") => AppKind::Video,
            _ => self.app.kind(),
        }
    }
}

/// Состояние лаунчера.
pub struct LauncherState {
    /// Открыт ли.
    pub open: bool,
    /// Поле поиска.
    pub search: crate::ui::TextEdit,
}

/// Иконка на рабочем столе.
pub struct DesktopIcon {
    /// Подпись.
    pub name: String,
    /// Путь, который открывается двойным кликом.
    pub path: String,
    /// Файловая иконка (`fi-*`).
    pub icon: Icon,
    /// Каталог ли.
    pub is_dir: bool,
    /// Выделена ли.
    pub selected: bool,
}

/// Рабочий стол — корень оболочки.
pub struct Desktop {
    /// UI-контекст.
    pub ui: Ui,
    /// Порт системы.
    pub sys: Box<dyn SystemPort>,
    /// Настройки.
    pub settings: Settings,
    defer_wallpaper: bool,
    bitmap_wallpaper: wallpaper::BitmapCache,
    panel_clock: chrome::PanelClock,
    /// Verified custom choices for this boot only; separate from saved settings.
    pub session_keyboard_layout: crate::input::session_layouts::SessionLayouts,
    /// Whether the trusted host supplies explicit selection persistence.
    pub installed_layout_persistence: bool,
    wanted_installed_preference: Option<orbita_abi::keyboard_layout::preference::InstalledPreference>,
    /// Окна; последний — верхний.
    pub windows: Vec<Window>,
    next_id: u64,
    design: design::ShellDesign,
    launcher_scroll: f32,
    dock: dock::Dock,
    /// Окно в фокусе.
    pub focused: Option<u64>,
    /// Лаунчер.
    pub launcher: LauncherState,
    /// Центр управления открыт.
    pub center_open: bool,
    calendar: bool,
    last_cursor: CursorKind,
    photos: Vec<(String,crate::apps::explorer::Thumb)>,
    file_menu: Option<crate::apps::explorer::actions::Target>,
    file_tags: crate::apps::explorer::tags::Tags,
    /// Все уведомления (центр управления).
    pub notices: Vec<Notice>,
    /// Активные тосты (номера уведомлений).
    pub toasts: Vec<u64>,
    next_notice: u64,
    screenshot_notice_save: bool,
    pending_screenshot_save: Option<u64>,
    screenshot_notice_open: bool,
    pending_screenshot_open: Option<u64>,
    /// Иконки рабочего стола.
    pub icons: Vec<DesktopIcon>,
    icon_positions: alloc::collections::BTreeMap<String, usize>,
    pending_placement: Option<(orbita_sdk::view::workspace::transfer::Move, Vec2)>,
    marquee: Option<Vec2>,
    /// Статистика.
    pub stats: Stats,
    start_time: Option<f64>,
    requests: Vec<Request>,
    /// Открытое меню верхней панели (индекс «Файл/Правка/Вид»).
    pub topbar_menu: Option<usize>,
    panel_choice: Option<panel::Pending>,
    theme_key_held: bool,
    welcomed: bool,
    raise: Option<u64>,
    /// Время старта анимации загрузки (`None` — загрузчик завершён).
    pub intro_start: Option<f64>,
}

impl Desktop {
    /// Returns the committed background preset, not a pending settings request.
    pub fn committed_wallpaper(&self) -> Wallpaper {
        self.bitmap_wallpaper.committed()
    }

    /// Try the previous decoded surface before queueing a full PNG decode.
    /// Reclaim the spare under memory pressure.
    pub fn restore_wallpaper(&mut self, low_memory: bool) -> bool {
        let found = self.bitmap_wallpaper.restore(self.settings.wallpaper);
        if low_memory { self.bitmap_wallpaper.release_spare(); }
        found
    }

    /// Consume the exact selection captured by an explicit Save menu action.
    /// Ordinary selection changes and the keyboard shortcut do not queue it.
    pub fn take_installed_preference(&mut self)
        -> Option<orbita_abi::keyboard_layout::preference::InstalledPreference>
    {
        self.wanted_installed_preference.take()
    }

    /// Keep drawing the committed image while a worker loads the selection.
    pub fn defer_wallpaper(&mut self) {
        self.defer_wallpaper = true;
    }

    /// Publish a completed worker decode only if it is still the requested preset.
    pub fn install_wallpaper(&mut self, preset: Wallpaper, bitmap: Option<crate::gfx::bitmap::BitmapWallpaper>) {
        if self.settings.wallpaper == preset {
            self.bitmap_wallpaper.install(preset, bitmap);
            self.settings.wallpaper = self.bitmap_wallpaper.committed();
        }
    }

    /// Создаёт рабочий стол поверх порта системы.
    pub fn new(mut sys: Box<dyn SystemPort>) -> Desktop {
        let mut icons = Vec::new();
        let mut photos = Vec::new();
        let mut entries = sys.list_dir(transfer::HOME).unwrap_or_default();
        let priority = ["Проекты", "Документы", "readme.md", "hello.sh", "Загрузки"];
        entries.sort_by_key(|e| priority.iter().position(|&s| e.name == s)
            .unwrap_or(if crate::apps::explorer::image_path(&e.name) { 5 } else { 6 }));
        for e in entries.into_iter().filter(|e| !e.name.starts_with('.')) {
            let path = crate::system::join_path(transfer::HOME, &e.name);
            if !e.is_dir && photos.len() < 8 && e.size <= 2*1024*1024
                && crate::apps::explorer::image_path(&e.name)
                && let Some(thumb) = crate::apps::explorer::thumbnail(sys.as_mut(), &path) {
                photos.push((path.clone(), thumb));
            }
            icons.push(DesktopIcon {
                icon: crate::apps::explorer::file_icon(&e.name, e.is_dir), path,
                name: e.name, is_dir: e.is_dir, selected: false,
            });
        }
        let design = design::ShellDesign::bundled();
        let dock = dock::Dock::new(&design.pins, sys.as_mut());
        Desktop {
            ui: Ui::new(),
            sys,
            settings: Settings::default(),
            defer_wallpaper: false,
            bitmap_wallpaper: wallpaper::BitmapCache::default(),
            panel_clock: chrome::PanelClock::default(),
            session_keyboard_layout: crate::input::session_layouts::SessionLayouts::default(),
            installed_layout_persistence: false,
            wanted_installed_preference: None,
            windows: Vec::new(),
            next_id: 1,
            dock,
            launcher_scroll: 0.,
            design,
            focused: None,
            launcher: LauncherState { open: false, search: crate::ui::TextEdit::default() },
            center_open: false,
            calendar: false, last_cursor: CursorKind::Arrow,
            photos, file_menu: None, file_tags: Default::default(),
            notices: Vec::new(),
            toasts: Vec::new(),
            next_notice: 1,
            screenshot_notice_save: false,
            pending_screenshot_save: None,
            screenshot_notice_open: false,
            pending_screenshot_open: None,
            icons,
            icon_positions: Default::default(),
            pending_placement: None,
            marquee: None,
            stats: Stats::default(),
            start_time: None,
            requests: Vec::new(),
            topbar_menu: None,
            panel_choice: None,
            theme_key_held: false,
            welcomed: false,
            raise: None,
            intro_start: None,
        }
    }

    /// Create the shell window once its background process has published a view.
    pub fn open_native(&mut self, package: &str) -> u64 {
        let kind = match package {
            "images" => AppKind::Images,
            "video" => AppKind::Video,
            _ => AppKind::Native,
        };
        let id = self.attach(kind, App::Native(Default::default()), None);
        self.windows.last_mut().unwrap().package = Some(package.into());
        id
    }

    /// Attach a registered workspace to a process started from the terminal.
    /// The launcher may already have allocated this window for the same PID.
    pub fn mount_workspace(&mut self, owner: u32, name: &str, arg: Option<&str>) -> Option<u64> {
        if let Some(window) = self.windows.iter().find(|w| w.owner == Some(owner)) {
            return Some(window.id);
        }
        let app = App::remote(name, arg, self.sys.as_mut())?;
        let id = self.attach(app.kind(), app, Some(owner));
        self.windows.last_mut()?.package = Some(name.into());
        Some(id)
    }

    // Launcher shortcuts default to the complete process-backed applications.
    fn launch(&mut self, kind: AppKind, arg: Option<&str>) {
        if kind != AppKind::Native { self.open(kind, arg); }
    }

    /// Открывает приложение в новом окне (с анимацией `ob-win`).
    ///
    /// Принимает: вид приложения и аргумент (путь/раздел).
    /// Возвращает: номер окна.
    pub fn open(&mut self, kind: AppKind, arg: Option<&str>) -> u64 {
        // A restored v1 session can still name a standalone system utility.
        let (kind, arg) = match kind {
            AppKind::About => (AppKind::Settings, Some("about")),
            AppKind::Monitor => (AppKind::Settings, Some("display")),
            _ => (kind, arg),
        };
        let name = match kind {
            AppKind::Files => "explorer",
            AppKind::Settings => "preferences",
            _ => kind.key(),
        };
        if kind != AppKind::Native && let Some(result) = self.sys.start_window(name, arg, self.next_id) {
            let pid = match result {
                Ok(pid) => pid,
                Err(error) => {
                    self.notify(Notice::new(kind.title(), &error, Status::Warning));
                    return 0;
                }
            };
            if matches!(kind, AppKind::Files | AppKind::Editor | AppKind::Terminal | AppKind::Settings | AppKind::Browser) {
                if let Some(id) = self.mount_workspace(pid, name, arg) { return id; }
                // Never reuse a reserved ID while its failed process is exiting.
                self.next_id += 1;
                return 0;
            }
            let id = self.open_native(name);
            self.windows.last_mut().unwrap().owner = Some(pid);
            return id;
        }
        // The standalone emulator and host tests have no ELF process loader.
        let app = App::new(kind, arg, self.sys.as_mut());
        self.attach(kind, app, None)
    }

    fn attach(&mut self, kind: AppKind, app: App, owner: Option<u32>) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let (w, h) = kind.default_size();
        let screen = if self.ui.screen().w > 0.0 { self.ui.screen() } else { Rect::new(0.0, 0.0, 1280.0, 800.0) };
        let w = math::min(w, screen.w - 40.0);
        let h = math::min(h, screen.h - self.panel_height() - 110.0);
        let top = if self.settings.bottom { 0. } else { self.panel_height() };
        let initial_x = math::max(20.0, (screen.w - w) * 0.5 - 60.0);
        let initial_y = math::max(top + 16.0, (screen.h - h) * 0.5 - 40.0);
        let available = ((screen.w - initial_x - w - 16.) / 32.)
            .min((screen.h - initial_y - h - 16.) / 28.).max(0.) as usize;
        let n = (self.windows.len() % (available + 1)) as f32;
        let x = initial_x + n * 32.;
        let y = initial_y + n * 28.;
        self.windows.push(Window {
            id,
            fit_media: matches!(&app, App::Native(_)),
            app,
            package: None,
            owner,
            #[cfg(feature = "system")]
            design_watch: resources::panel(kind),
            rect: Rect::new(x, y, w, h),
            maximized: false,
            minimized: false,
            closing: false,
            dock_source: None,
            drag_prev: Vec2::ZERO,
            resize_prev: Vec2::ZERO,
        });
        let now = self.ui.now;
        self.ui.anims.start(win_key(id, 1), 0.0, 1.0, self.design.window_open, Ease::Out, now);
        self.focus(id);
        id
    }

    /// Открывает окно с заданным прямоугольником (восстановление сессии).
    pub fn open_at(&mut self, kind: AppKind, arg: Option<&str>, rect: Rect, maximized: bool) -> u64 {
        let id = self.open(kind, arg);
        let mut maximized = maximized;
        if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
            w.fit_media = false;
            if w.resizable() {
                w.rect = rect;
            } else {
                w.rect.x = rect.x;
                w.rect.y = rect.y;
                maximized = false;
            }
            w.maximized = maximized;
        }
        let now = self.ui.now;
        self.ui.anims.start(win_key(id, 2), if maximized { 1.0 } else { 0.0 }, if maximized { 1.0 } else { 0.0 }, 0.0, Ease::Out, now);
        id
    }

    /// Переводит фокус на окно и поднимает его наверх.
    pub fn focus(&mut self, id: u64) {
        if let Some(i) = self.windows.iter().position(|w| w.id == id) {
            let w = self.windows.remove(i);
            self.windows.push(w);
            // Explicit focus/open supersedes a queued raise from the caller.
            self.raise = None;
            self.focused = Some(id);
        }
    }

    /// Закрывает окно (с анимацией).
    pub fn close(&mut self, id: u64) {
        let now = self.ui.now;
        if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
            if !w.closing {
                w.closing = true;
                let cur = self.ui.anims.get(win_key(id, 1), now).unwrap_or(1.0);
                self.ui.anims.start(win_key(id, 1), cur, 0.0, self.design.window_transition, Ease::Soft, now);
            }
        }
        if self.focused == Some(id) {
            self.focused = self.windows.iter().rev().find(|w| !w.closing && !w.minimized && w.id != id).map(|w| w.id);
        }
    }

    /// Сворачивает/разворачивает окно из дока.
    pub fn set_minimized(&mut self, id: u64, min: bool) {
        let now = self.ui.now;
        if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
            w.minimized = min;
            let _ = self.ui.anims.to(win_key(id, 3), if min { 1.0 } else { 0.0 }, self.design.window_open, Ease::Out, now);
        }
        if min {
            if self.focused == Some(id) {
                self.focused = self.windows.iter().rev().find(|w| !w.minimized && !w.closing && w.id != id).map(|w| w.id);
            }
        } else {
            self.focus(id);
        }
    }

    /// Разворачивает/восстанавливает окно.
    pub fn toggle_maximize(&mut self, id: u64) {
        if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
            if w.resizable() { w.maximized = !w.maximized; }
        }
    }

    /// Resolve an extant screenshot notice to its original clipboard PNG.
    /// Old notifications never resolve to a subsequent clipboard entry.
    pub fn screenshot_png_for_notice(&self, notice_id: u64) -> Option<&[u8]> {
        self.ui.clipboard.png_for(self.capture_key_for_notice(notice_id)?)
    }

    /// Resolve the bounded thumbnail associated with this exact live notice.
    ///
    /// A missing notice, another capture, or capture without a thumbnail
    /// returns `None`. The caller may display it without retaining or decoding
    /// clipboard PNG bytes. No file, clipboard update, or UI event is triggered.
    pub fn screenshot_preview_for_notice(&self, notice_id: u64) -> Option<&crate::screenshot::CapturePreview> {
        self.ui.clipboard.preview_for(self.capture_key_for_notice(notice_id)?)
    }

    /// Only a retained notification may resolve an image key.
    fn capture_key_for_notice(&self, notice_id: u64) -> Option<crate::clipboard::CaptureKey> {
        self.notices.iter().find(|notice| notice.id == notice_id)?.capture
    }

    /// Set the trusted host policy for saving from screenshot notifications.
    ///
    /// Disabled by default. Disabling also discards any unhandled click.
    /// This does not grant access to any file or clipboard API to apps.
    pub fn enable_screenshot_notice_save(&mut self, enabled: bool) {
        self.screenshot_notice_save = enabled;
        if !enabled {
            self.pending_screenshot_save = None;
        }
    }

    /// Consume the ID from one explicit notification save click, if any.
    /// The host must still resolve the ID against the current capture before saving.
    pub fn take_screenshot_notice_save(&mut self) -> Option<u64> {
        self.pending_screenshot_save.take()
    }

    /// Enable the Open button only when a trusted host provides a viewer.
    ///
    /// Disabling it cancels an outstanding action without deleting the capture.
    /// The default is disabled, so hosts without a viewer do not offer a button.
    pub fn enable_screenshot_notice_open(&mut self, enabled: bool) {
        self.screenshot_notice_open = enabled;
        if !enabled {
            self.pending_screenshot_open = None;
        }
    }

    /// Take one explicit Open request if its original preview still exists.
    ///
    /// A cleared history, replaced clipboard image or disabled viewer discards
    /// the request. No file is created and the clipboard is not modified.
    pub fn take_screenshot_notice_open(&mut self) -> Option<u64> {
        let id = self.pending_screenshot_open.take()?;
        if self.screenshot_notice_open && self.screenshot_preview_for_notice(id).is_some() {
            Some(id)
        } else {
            None
        }
    }

    /// Adds a notice to the bounded history and optionally shows a popup.
    ///
    /// `n` is stamped with this frame's time and a local ID. The latest 30
    /// notices remain in history, including during Do Not Disturb. At most
    /// four newer popups keep their entrance animations alive; replaced
    /// popups are not replayed and their history entries are unaffected.
    pub fn notify(&mut self, mut n: Notice) {
        n.time = self.ui.now;
        n.id = self.next_notice;
        self.next_notice += 1;
        if !self.settings.dnd {
            if self.toasts.len() == MAX_ACTIVE_TOASTS {
                let replaced = self.toasts.remove(0);
                self.ui.anims.remove(id2(id("toast"), replaced));
            }
            self.toasts.push(n.id);
            let now = self.ui.now;
            self.ui.anims.start(id2(id("toast"), n.id), 0.0, 1.0, motion::TOAST, Ease::Out, now);
        }
        self.notices.insert(0, n);
        self.notices.truncate(MAX_NOTICE_HISTORY);
    }

    /// Remove a popup and its animation without deleting its history entry.
    fn dismiss_toast(&mut self, notice_id: u64) {
        self.toasts.retain(|&current| current != notice_id);
        self.ui.anims.remove(id2(id("toast"), notice_id));
    }

    /// Clear active popups and their animations, leaving history unchanged.
    fn clear_toasts(&mut self) {
        for notice_id in self.toasts.drain(..) {
            self.ui.anims.remove(id2(id("toast"), notice_id));
        }
    }

    /// Применяет тему/акцент из настроек к UI.
    fn apply_settings(&mut self) {
        let base = tokens::Theme::for_mode(self.settings.mode);
        self.ui.theme = base.with_accent(self.settings.accent);
        self.ui.look = self.settings.look;
        self.ui.popup_surface = self.design.popup_surface;
    }

    /// Окно, которому принадлежит клавиатура.
    fn focused_index(&self) -> Option<usize> {
        let f = self.focused?;
        self.windows.iter().position(|w| w.id == f && !w.minimized && !w.closing)
    }

    /// Нужно ли перерисовывать (идут анимации) — платформа может спать,
    /// если `false` и ввода нет.
    pub fn animating(&mut self) -> bool {
        self.ui.anims.take_active()
    }

    /// Строит кадр.
    ///
    /// Принимает: ввод за кадр. Возвращает: готовый [`Frame`] для рендерера.
    pub fn frame(&mut self, input: &FrameInput) -> &Frame {
        self.build_frame(input, true)
    }

    /// Build one desktop frame without the final cursor drawing pass.
    ///
    /// `input` keeps its pointer coordinates and normal routing semantics.
    /// The result borrows this desktop like [Self::frame]. Capture callers
    /// must consume any modal click and key events before supplying input.
    /// The next call to [Self::frame] draws the cursor normally.
    pub fn frame_without_cursor(&mut self, input: &FrameInput) -> &Frame {
        self.build_frame(input, false)
    }

    // Resolve the system chord before Ui::begin selects the clear colour.
    // A repeated make code must not keep alternating themes. Release belongs
    // to us even if the user lets go of the modifiers before the letter.
    fn theme_shortcut(&mut self, input: &FrameInput) -> Option<FrameInput> {
        let chord = crate::input::Modifiers { ctrl: true, alt: true, ..Default::default() };
        let key = Key::Char('m');
        if !input.keys.iter().any(|k| k.key == key && (self.theme_key_held || (k.down && k.mods == chord))) {
            return None;
        }
        let mut filtered = input.clone();
        filtered.keys.retain(|k| {
            if k.key != key { return true; }
            if self.theme_key_held {
                if !k.down { self.theme_key_held = false; }
                return false;
            }
            if k.down && k.mods == chord {
                self.theme_key_held = true;
                self.settings.mode = self.settings.next_theme();
                return false;
            }
            true
        });
        Some(filtered)
    }

    fn build_frame(&mut self, input: &FrameInput, draw_cursor: bool) -> &Frame {
        let filtered = self.theme_shortcut(input);
        let input = filtered.as_ref().unwrap_or(input);
        self.apply_settings();
        if self.start_time.is_none() {
            self.start_time = Some(input.time);
        }
        self.stats.uptime = input.time - self.start_time.unwrap_or(0.0);
        if input.fps > 0.0 {
            self.stats.fps = input.fps;
            self.stats.history[self.stats.head] = input.fps;
            self.stats.head = (self.stats.head + 1) % self.stats.history.len();
        }
        self.stats.cpu_ms = input.cpu_ms;
        self.stats.gpu_ms = input.gpu_ms;
        if let Some(r) = self.raise.take() {
            self.focus(r);
        }
        self.ui.begin(input);
        self.ui.route_popup_keyboard();
        let screen = self.ui.screen();

        if !self.welcomed {
            self.welcomed = true;
            let info = self.sys.info();
            self.notify(Notice::new(
                "Добро пожаловать",
                &format!("{} · {}", info.os, if info.gpu.is_empty() { "графика готова" } else { info.gpu.as_str() }),
                Status::Info,
            ));
        }

        self.global_shortcuts();
        panel::dispatch(self);

        // 1. Обои — статичный кэшируемый пакет.
        let theme = self.ui.theme;
        let mut current = self.committed_wallpaper();
        let bitmap = if core::mem::take(&mut self.defer_wallpaper) {
            self.bitmap_wallpaper.select(&mut current)
        } else {
            self.bitmap_wallpaper.select(&mut self.settings.wallpaper)
        };
        let current = self.committed_wallpaper();
        let key = wallpaper::cache_key(&theme, current, input.width, input.height, self.settings.look.noise);
        self.ui.p.begin_cached(key);
        if let Some(image) = bitmap {
            self.ui.p.bitmap_background(image);
        } else {
            wallpaper::draw(&mut self.ui.p, &theme, current, screen, self.settings.look.noise);
        }
        self.ui.p.end_cached();

        // 2. Рабочий стол (иконки, рамка выделения, контекстное меню).
        self.ui.layer(1, screen);
        chrome::desktop_icons(self);

        // 3. Окна.
        self.draw_windows();

        // 4. Верхняя панель и док.
        if self.design.panel {
            chrome::topbar(self);
            chrome::calendar(self);
        }
        if self.design.dock && (!self.settings.bottom || !self.design.panel) {
            chrome::dock(self);
        }

        // 5. Оверлеи.
        chrome::launcher(self);
        chrome::control_center(self);
        chrome::toasts(self);
        self.ui.draw_popup();
        self.ui.draw_tooltip();
        chrome::intro(self);
        self.finish_file_drag();

        // 6. Запросы приложений.
        let reqs = core::mem::take(&mut self.requests);
        for r in reqs {
            match r {
                Request::Open(kind, arg) => {
                    self.open(kind, arg.as_deref());
                }
                Request::OpenImage(path) => {
                    self.open(AppKind::Images, Some(&path));
                }
                Request::RunInTerminal { cwd, line } => {
                    let id = self.open(AppKind::Terminal, Some(&cwd));
                    if let Some(Window { app: App::Terminal(term), .. }) =
                        self.windows.iter_mut().find(|w| w.id == id)
                    {
                        term.run(&line, self.sys.as_mut(), &mut self.settings, &mut self.requests);
                    }
                }
                Request::CloseSelf => {
                    if let Some(f) = self.focused {
                        self.close(f);
                    }
                }
                Request::Notify(n) => self.notify(n),
                Request::Moved(plan, status) => self.finish_move(plan, status),
            }
        }

        // 7. Удаляем закрытые окна после анимации.
        let now = self.ui.now;
        let anims = &self.ui.anims;
        let mut gone = Vec::new();
        self.windows.retain(|w| {
            let keep = !(w.closing && anims.finished(win_key(w.id, 1), now));
            if !keep {
                gone.push(w.id);
            }
            keep
        });
        for g in gone {
            for k in 1..6 {
                self.ui.anims.remove(win_key(g, k));
            }
        }

        // 8. Курсор — последним, поверх всего.
        if draw_cursor {
            let first = self.ui.p.instance_count();
            chrome::cursor(self);
            self.ui.p.cursor_from(first);
        }
        self.ui.end();
        let f = self.ui.p.end_frame();
        self.stats.instances = f.instances.len();
        self.stats.batches = f.batches.iter().filter(|b| b.capture != 0).count();
        self.ui.p.frame()
    }

    fn global_shortcuts(&mut self) {
        let input = self.ui.input.clone();
        for k in &input.keys {
            if !k.down {
                continue;
            }
            match k.key {
                Key::Super => self.toggle_launcher(),
                // Ctrl+Shift+Space is a separate chord even when the layout
                // shortcut is disabled; it must not open the app launcher.
                Key::Space if k.mods.ctrl && !k.mods.shift => self.toggle_launcher(),
                Key::Escape => {
                    if self.launcher.open {
                        self.launcher.open = false;
                    } else if self.calendar {
                        self.calendar = false;
                    } else if self.center_open {
                        self.center_open = false;
                    }
                }
                Key::Char('t') if k.mods.ctrl && k.mods.alt => {
                    let cwd = self.focused
                        .and_then(|id| self.windows.iter().find(|w| w.id == id && !w.closing && !w.minimized))
                        .and_then(|w| match &w.app {
                            App::Files(files) => Some(files.path.clone()),
                            App::Editor(editor) => editor.path.as_deref().map(crate::system::parent_path),
                            _ => None,
                        });
                    self.open(AppKind::Terminal, cwd.as_deref());
                }
                Key::Char('w') if k.mods.ctrl => {
                    if let Some(f) = self.focused {
                        self.close(f);
                    }
                }
                Key::Char('n') if k.mods.ctrl && k.mods.shift => {
                    self.launch(AppKind::Files, None);
                }
                Key::F(11) => {
                    if let Some(f) = self.focused {
                        self.toggle_maximize(f);
                    }
                }
                Key::Tab if k.mods.alt || k.mods.ctrl => {
                    // Перебор окон: нижнее видимое окно поднимается наверх.
                    if let Some(w) = self.windows.iter().find(|w| !w.closing).map(|w| w.id) {
                        self.set_minimized(w, false);
                    }
                }
                _ => {}
            }
        }
    }

    /// Открывает/закрывает лаунчер.
    pub fn toggle_launcher(&mut self) {
        self.launcher.open = !self.launcher.open;
        self.center_open = false;
        if self.launcher.open {
            self.launcher_scroll = 0.;
            self.launcher.search = crate::ui::TextEdit::default();
            self.ui.focus = Some(id("launcher-search"));
        }
    }

    fn panel_height(&self) -> f32 {
        if self.design.panel { self.design.panel_height } else { 0. }
    }

    /// Рабочая область без видимой верхней или нижней панели.
    pub fn work_area(&self) -> Rect {
        let s = self.ui.screen();
        let panel = self.panel_height().min(s.h);
        Rect::new(0.0, if self.settings.bottom { 0. } else { panel }, s.w, s.h - panel)
    }

    fn draw_windows(&mut self) {
        let n = self.windows.len();
        let work = self.work_area();
        let mut i = 0;
        while i < n.min(self.windows.len()) {
            let wid = self.windows[i].id;
            let focused = self.focused == Some(wid) && !self.launcher.open;
            let layer = 100 + i as u32;
            self.draw_window(i, layer, focused, work);
            i += 1;
        }
    }

    fn draw_window(&mut self, idx: usize, layer: u32, focused: bool, work: Rect) {
        let wid = self.windows[idx].id;
        self.windows[idx].fit_media_once(self.design.title_height);
        self.windows[idx].dock_source = None;
        let now = self.ui.now;
        let base = win_key(wid, 10);
        let drag_id = id2(base, 4);
        // Apply captured motion before recording any geometry. The mouse
        // release may carry a final delta in the same input batch.
        if self.ui.active == Some(drag_id) {
            if let Some(mouse) = self.ui.input.mouse {
                let w = &mut self.windows[idx];
                let delta = mouse.sub(w.drag_prev);
                w.drag_prev = mouse;
                if delta != Vec2::ZERO {
                    if w.maximized {
                        w.maximized = false;
                        w.rect.x = mouse.x - w.rect.w * 0.5;
                        w.rect.y = (mouse.y - 20.).max(work.y);
                        self.ui.anims.remove(win_key(wid, 2));
                    } else {
                        w.rect.x += delta.x;
                        w.rect.y = (w.rect.y + delta.y).max(work.y);
                    }
                }
                if !self.ui.left_released() { self.ui.cursor = CursorKind::Move; }
            }
        }
        let open_t = self.ui.anims.get(win_key(wid, 1), now).unwrap_or(1.0);
        if !self.ui.anims.finished(win_key(wid, 1), now) {
            self.ui.anims.mark_active();
        }
        let minimized = self.windows[idx].minimized;
        let min_t = self.ui.anim(win_key(wid, 3), if minimized { 1.0 } else { 0.0 }, self.design.window_open, Ease::Out);
        if min_t > 0.999 && minimized {
            return;
        }
        let resizable = self.windows[idx].resizable();
        if !resizable && self.windows[idx].maximized {
            self.windows[idx].maximized = false;
            self.ui.anims.remove(win_key(wid, 2));
        }
        let maximized = self.windows[idx].maximized;
        let max_t = self.ui.anim(win_key(wid, 2), if maximized { 1.0 } else { 0.0 }, self.design.window_transition, Ease::Out);
        let normal = self.windows[idx].rect;
        let mut r = normal.lerp(&work, max_t);
        // Absolute tablets quantize the pointer to their own range (e.g.
        // 0..32767). Keep the fractional drag accumulator on Window, but
        // paint and hit-test the settled surface on physical pixel boundaries.
        // Otherwise tiny conversion errors prevent all translation reuse.
        if max_t == 0. && min_t == 0. && open_t == 1. {
            let scale = self.ui.p.scale;
            r.x = math::round(r.x * scale) / scale;
            r.y = math::round(r.y * scale) / scale;
            // Resize deltas come from the same absolute device. Quantize
            // extents independently so translating never changes layout.
            r.w = math::round(r.w * scale) / scale;
            r.h = math::round(r.h * scale) / scale;
        }
        let rad = self.design.window_radius * (1.0 - max_t);
        let t = self.ui.theme;

        // Слой ввода: окно целиком + полоса для изменения размера.
        self.ui.layer(layer, if resizable { r.inset(-6.0) } else { r });

        // Анимации появления/закрытия/сворачивания: прозрачность и масштаб.
        let dock_target = Vec2::new(self.ui.screen().w * 0.5, self.ui.screen().h - 30.0);
        let alpha = open_t * (1.0 - min_t);
        let k = (0.965 + 0.035 * open_t) * (1.0 - 0.75 * min_t);
        let offset = Vec2::new(0.0, 14.0 * (1.0 - open_t)).add(dock_target.sub(r.center()).scale(min_t * 0.9));
        self.ui.p.push_opacity(alpha);
        self.ui.p.push_transform(r.center(), k, offset);
        let dock_box = self.ui.p.map_rect(r);
        let dock_start = self.ui.p.instance_count();

        // Корпус окна: мягкая тень, стекло, контур, кромка.
        let fa = self.ui.anim(win_key(wid, 4), if focused { 1.0 } else { 0.0 }, motion::BASE, Ease::Soft);
        let mut style = self.ui.layer_style();
        style.border = t.stroke_subtle;
        style.noise *= self.design.window_grain;
        style.fill = t.glass_fill.mix(t.glass_fill_strong, fa);
        style.saturate = 1.0 + 0.8 * fa;
        if let Some(bg) = self.windows[idx].app.tinted_bg(&self.ui) {
            style.fill = bg;
            // A settled opaque window covers the entire backdrop. During
            // transitions the glass behind it is still visible.
            if bg.a == 1. && alpha == 1. {
                style.blur = 0.;
            }
        }
        let shadow = window_shadow(t.mode, fa);
        if max_t < 0.999 {
            self.ui.p.glass(r, rad, &style, &[shadow]);
        } else {
            style.border = Color::TRANSPARENT;
            style.fill = self.windows[idx].app.tinted_bg(&self.ui).unwrap_or(t.surface_base);
            if style.fill.a == 1. { style.blur = 0.; }
            self.ui.p.glass(r, 0.0, &style, &[]);
        }

        // Строка заголовка.
        let extra_w = self.windows[idx].app.title_bar_width();
        let (integrated, height) = self.design.header(maximized, self.settings.bottom, extra_w > 0.);
        let (bar, body) = r.split_top(height);
        let title = self.windows[idx].app.title_in(self.settings.language);
        let kind = self.windows[idx].kind();
        let mut tx = bar.x + 16.0;
        if !integrated {
            self.ui.icon(kind.glyph(), Rect::new(tx, bar.y + (bar.h - 16.0) * 0.5, 16.0, 16.0), t.ink_muted);
        }
        tx += 26.0;
        let title_color = t.ink_muted.mix(t.ink, fa);
        let tw = self.ui.p.measure(&text::TITLE_SM, &title);
        if !integrated {
            self.ui.p.text_in(Rect::new(tx, bar.y, math::min(tw + 4.0, bar.w * 0.4), bar.h), &text::TITLE_SM, &title, title_color, 0.0);
        }

        // Кнопки окна.
        let ctrl_w = if resizable { 112.0 } else { 74.0 };
        let cx = bar.right() - 8.0 - ctrl_w;
        let cy = bar.y + (bar.h - 30.0) * 0.5;
        // В развёрнутом виде кнопки окна живут в верхней панели (макет
        // FullscreenX) — в самом окне их не дублируем.
        if !integrated && (max_t < 0.5 || !self.design.panel) {
            if window_controls::button(&mut self.ui, self.design.controls, id2(base, 1), Rect::new(cx, cy, 36.0, 30.0), Icon::IMinus).clicked {
                self.set_minimized(wid, true);
            }
            let max_icon = if maximized { Icon::IRestore } else { Icon::IMax };
            if resizable && window_controls::button(&mut self.ui, self.design.controls, id2(base, 2), Rect::new(cx + 38.0, cy, 36.0, 30.0), max_icon).clicked {
                self.toggle_maximize(wid);
            }
            if window_controls::button(&mut self.ui, self.design.controls, id2(base, 3), Rect::new(bar.right() - 44.0, cy, 36.0, 30.0), Icon::IClose).clicked {
                self.close(wid);
            }
        }

        // Содержимое строки заголовка от приложения (адресная строка).
        let extra = if integrated && extra_w > 0. {
            Some(bar.inset_xy(10., 5.))
        } else if extra_w > 0.0 {
            let x0 = tx + tw + 20.0;
            let available = cx - 12.0 - x0;
            let w = if kind == AppKind::Browser { available } else { math::min(extra_w, available) };
            Some(Rect::new(x0, bar.y + 6.0, math::max(0.0, w), bar.h - 12.0))
        } else {
            None
        };

        // Перетаскивание за заголовок (двойной клик — развернуть).
        let drag_right = extra.filter(|r| r.w > 0.0).map_or(cx - 4.0, |r| r.x);
        let drag_area = Rect::new(bar.x, bar.y, (drag_right - bar.x).max(0.0), bar.h);
        let resp = self.ui.interact(drag_id, drag_area);
        if resp.pressed {
            self.windows[idx].drag_prev = self.ui.mouse;
            self.focus_pending(wid);
            if resp.double_clicked {
                self.toggle_maximize(wid);
            }
        }
        // Изменение размера за правый нижний угол и края.
        if resizable && !maximized {
            let grip = Rect::new(r.right() - 14.0, r.bottom() - 14.0, 20.0, 20.0);
            let left = Rect::new(r.x - 4., r.y + 20., 10., r.h - 40.);
            let top = Rect::new(r.x + 20., r.y - 4., r.w - 40., 9.);
            let edge_r = Rect::new(r.right() - 4.0, r.y + 20.0, 10.0, r.h - 40.0);
            let edge_b = Rect::new(r.x + 20.0, r.bottom() - 4.0, r.w - 40.0, 10.0);
            for (n, area) in [(5u64, grip), (6, edge_r), (7, edge_b), (8, left), (9, top),
                (10, Rect::new(r.x - 4., r.y - 4., 16., 16.)),
                (11, Rect::new(r.right() - 12., r.y - 4., 16., 16.)),
                (12, Rect::new(r.x - 4., r.bottom() - 12., 16., 16.))] {
                let mut p = self.windows[idx].resize_prev;
                let rr = self.ui.drag_area(id2(base, n), area, &mut p);
                self.windows[idx].resize_prev = p;
                if rr.hovered || rr.down {
                    self.ui.cursor = match n {
                        7 | 9 => CursorKind::ResizeV, 5 | 10 => CursorKind::ResizeDown,
                        11 | 12 => CursorKind::ResizeUp, _ => CursorKind::ResizeH,
                    };
                }
                if rr.pressed {
                    self.windows[idx].fit_media = false;
                    self.focus_pending(wid);
                }
                if rr.down {
                    let w = &mut self.windows[idx];
                    let old = w.rect;
                    if !matches!(n, 7 | 9) {
                        let from_left = matches!(n, 8 | 10 | 12);
                        w.rect.w = (old.w + if from_left { -rr.drag.x } else { rr.drag.x }).max(360.);
                        if from_left { w.rect.x = old.right() - w.rect.w; }
                    }
                    if !matches!(n, 6 | 8) {
                        let from_top = matches!(n, 9..=11);
                        w.rect.h = (old.h + if from_top { -rr.drag.y } else { rr.drag.y }).max(240.);
                        if from_top { w.rect.y = old.bottom() - w.rect.h; }
                    }
                }
            }
        }

        // Клик в любом месте окна — фокус.
        if self.ui.layer_hovered() && (self.ui.left_pressed() || self.ui.right_pressed()) && r.contains(self.ui.mouse) {
            self.focus_pending(wid);
        }

        // Тело окна — приложение.
        self.ui.push_clip(r, rad);
        let mut requests = core::mem::take(&mut self.requests);
        {
            let Desktop { ui, sys, settings, stats, windows, .. } = self;
            let mut cx = AppCx {
                ui,
                sys: sys.as_mut(),
                settings,
                stats,
                requests: &mut requests,
                focused: focused && self_focus_ok(windows, idx),
                wid: win_key(wid, 0),
            };
            if let Some(e) = extra {
                windows[idx].app.title_bar(&mut cx, e);
            }
            windows[idx].app.ui(&mut cx, body);
        }
        self.requests = requests;
        if !self.windows[idx].minimized && !self.windows[idx].closing {
            self.windows[idx].dock_source(dock_box, dock_start..self.ui.p.instance_count());
            self.ui.p.window_surface(dock_start);
        }
        self.ui.pop_clip();
        self.ui.p.pop_transform();
        self.ui.p.pop_opacity();
    }

    fn focus_pending(&mut self, id: u64) {
        // Фокус меняем сразу, а порядок окон — в начале следующего кадра
        // (чтобы не переставлять массив во время его обхода).
        self.focused = Some(id);
        self.raise = Some(id);
    }

    /// Сохраняет сессию (настройки + окна) в текст — для hot reload.
    pub fn save_session(&self) -> String {
        crate::session::save(self)
    }

    /// Восстанавливает сессию из текста [`Desktop::save_session`].
    pub fn restore_session(&mut self, s: &str) {
        crate::session::restore(self, s)
    }

    /// Просьба к платформе: включить вертикальную синхронизацию.
    pub fn wants_vsync(&self) -> bool {
        self.settings.vsync
    }

    /// Обработка строки «оболочечных» команд терминала (`ui …`).
    ///
    /// Возвращает строки ответа или `None`, если команда не про оболочку.
    pub fn shell_command(settings: &mut Settings, line: &str) -> Option<Vec<String>> {
        let mut parts = line.split_whitespace();
        let cmd = parts.next()?;
        let arg = parts.next().unwrap_or("");
        let out = match cmd {
            "panel" => { settings.bottom = arg == "bottom"; format!("panel {arg}") }
            "launcher" => { settings.list_launcher = arg == "list"; format!("launcher {arg}") }
            "icons" => {
                if let Some(style) = IconStyle::parse(arg).filter(|_| parts.next().is_none()) { settings.icon_style = style; }
                else if !arg.is_empty() { return Some(alloc::vec![String::from("icons [color|tinted|mono]")]); }
                format!("icons {}", settings.icon_style.key())
            }
            "volume" => {
                if let Some(percent @ 0..=100) = arg.parse::<u8>().ok().filter(|_| parts.next().is_none()) { settings.volume = f32::from(percent) / 100.; }
                else if !arg.is_empty() { return Some(alloc::vec![String::from("volume [0..100]")]); }
                format!("volume {:.0}%", settings.volume * 100.)
            }
            "previews" => {
                match (arg, parts.next()) {
                    ("hide", None) => settings.redact = true,
                    ("show", None) => settings.redact = false,
                    ("", None) => {}
                    _ => return Some(alloc::vec![String::from("previews [show|hide]")]),
                }
                format!("previews {}", if settings.redact { "hide" } else { "show" })
            }
            "sound" => { settings.sounds = arg != "off"; format!("sound {arg}") }
            "timezone" => {
                if let Ok(n @ -720..=840) = arg.parse() { settings.utc_offset = n; }
                format!("UTC offset {} min", settings.utc_offset)
            }
            "cursor" => {
                match arg {
                    "white" | "accent" => settings.look.accent_cursor = arg == "accent",
                    _ => if let Ok(v @ 16..=64) = arg.parse::<u8>() { settings.cursor_size = f32::from(v); },
                }
                format!("cursor {}px", settings.cursor_size)
            }
            "theme" => {
                settings.mode = match arg {
                    "light" | "светлая" => ThemeMode::Light,
                    "dark" | "тёмная" | "темная" => ThemeMode::Dark,
                    _ => settings.next_theme(),
                };
                format!("тема: {}", if settings.mode == ThemeMode::Dark { "тёмная" } else { "светлая" })
            }
            "lang" => {
                if !arg.is_empty() {
                    if let Some(language) = Language::from_key(arg).filter(|_| parts.next().is_none()) {
                        settings.language = language;
                    } else {
                        return Some(alloc::vec![String::from("lang [ru|en]")]);
                    }
                }
                format!("language: {}", settings.language.key())
            }
            "wallpaper" => {
                settings.wallpaper = Wallpaper::from_key(arg).unwrap_or_else(|| {
                    Wallpaper::from_index(arg.parse::<usize>().ok().unwrap_or(
                        (settings.wallpaper.index() + 1) % Wallpaper::ALL.len()))
                });
                format!("обои: {}", settings.wallpaper.title())
            }
            "accent" => {
                let i = arg.parse::<usize>().ok().unwrap_or((settings.accent.index() + 1) % AccentChoice::ALL.len());
                settings.accent = AccentChoice::from_index(i);
                format!("акцент: {i}")
            }
            "fps" => {
                settings.show_fps = !settings.show_fps;
                format!("счётчик FPS: {}", if settings.show_fps { "показан" } else { "скрыт" })
            }
            "vsync" => {
                settings.vsync = arg != "off";
                format!("vsync: {}", if settings.vsync { "включён" } else { "выключен (без ограничения FPS)" })
            }
            "blur" => {
                let v = arg.parse::<f32>().ok().unwrap_or(1.0);
                settings.look.blur = math::clamp(v, 0.0, 1.5);
                format!("блюр: {}%", (settings.look.blur * 100.0) as u32)
            }
            "anim" => {
                settings.look.animations = arg != "off";
                format!("анимации: {}", if settings.look.animations { "включены" } else { "выключены" })
            }
            _ => return None,
        };
        Some(alloc::vec![out])
    }
}

fn self_focus_ok(windows: &[Window], idx: usize) -> bool {
    !windows[idx].minimized && !windows[idx].closing
}

/// Ключ анимации окна: `n` — номер свойства (1 — появление, 2 — разворот,
/// 3 — сворачивание, 4 — фокус, 10+ — элементы).
pub fn win_key(wid: u64, n: u64) -> u64 {
    id2(id2(id("window"), wid), n)
}

/// Цвет статуса.
pub fn status_color(t: &tokens::Theme, s: Status) -> Color {
    match s {
        Status::Info => t.accent_text,
        Status::Success => t.success,
        Status::Warning => t.warning,
        Status::Danger => t.danger,
    }
}

/// Значок статуса `ob-toast__badge`: квадрат 40/32px с тонированной заливкой.
pub fn status_badge(ui: &mut Ui, r: Rect, s: Status, icon: Icon) {
    let c = status_color(&ui.theme, s);
    ui.p.rect(r, if r.w > 34.0 { 12.0 } else { 10.0 }, Paint::Solid(c.with_alpha(0.18)));
    let sz = if r.w > 34.0 { 18.0 } else { 16.0 };
    ui.icon(icon, r.center_box(sz, sz), c);
}

#[cfg(all(test, feature = "system"))]
mod focus_tests {
    #[test]
    fn theme_chord_uses_the_new_palette_on_press_keeps_drag_and_filters_repeat() {
        use super::*;
        use crate::input::{KeyEvent, Modifiers, MouseButtons};
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        d.settings.look.animations = false;
        d.welcomed = true;
        d.open(AppKind::Files, None);
        let area = d.windows[0].rect;
        let chord = Modifiers { ctrl: true, alt: true, ..Default::default() };
        let press = KeyEvent { key: Key::Char('m'), down: true, mods: chord };
        let release = KeyEvent { down: false, mods: Modifiers::default(), ..press };
        let mut input = FrameInput {
            width: 1280, height: 800, scale: 1., time: 1.,
            mouse: Some(Vec2::new(area.x + 96., area.y + 22.)), ..Default::default()
        };
        let initial = d.frame(&input).clear;
        input.buttons = MouseButtons(MouseButtons::LEFT);
        input.time += 0.1;
        d.frame(&input);
        assert!(d.dragging_window());
        input.mouse = Some(Vec2::new(area.x + 110., area.y + 32.));
        input.keys = alloc::vec![press, press];
        input.time += 0.1;
        assert!(d.frame(&input).clear != initial);
        assert_eq!(d.settings.mode, ThemeMode::Light);
        assert_eq!(d.ui.theme.mode, d.settings.mode);
        assert_eq!(d.windows[0].rect.x, area.x + 14.);
        assert_eq!(d.windows[0].rect.y, area.y + 10.);
        assert!(d.dragging_window() && d.ui.input.keys.is_empty());
        input.keys = alloc::vec![press, release];
        input.time += 0.1;
        d.frame(&input);
        assert_eq!(d.settings.mode, ThemeMode::Light);
        input.keys = alloc::vec![press, release];
        input.time += 0.1;
        assert_eq!(d.frame(&input).clear, initial);
        assert_eq!(d.settings.mode, ThemeMode::Dark);
        for mods in [Modifiers::default(), Modifiers { alt: false, ..chord },
                     Modifiers { shift: true, ..chord }, Modifiers { logo: true, ..chord }] {
            input.keys = alloc::vec![KeyEvent { mods, ..press }, release];
            assert!(d.theme_shortcut(&input).is_none());
        }
    }

    #[test]
    fn workspace_registration_is_idempotent_and_process_scoped() {
        let mut desktop = super::Desktop::new(crate::system::DemoSystem::boxed());
        assert!(desktop.mount_workspace(100, "unknown", None).is_none());
        for (pid, name) in [(7, "terminal"), (8, "editor"), (9, "explorer"), (10, "preferences")] {
            let id = desktop.mount_workspace(pid, name, None).unwrap();
            assert_eq!(desktop.mount_workspace(pid, name, None), Some(id));
            let window = desktop.windows.last_mut().unwrap();
            assert_eq!(window.owner, Some(pid));
            assert_eq!(window.package.as_deref(), Some(name));
            assert!(window.app.endpoint_mut().is_some());
        }
        assert_eq!(desktop.windows.len(), 4);
    }

    #[test]
    fn media_windows_keep_their_specific_launcher_identity() {
        let mut desktop = super::Desktop::new(crate::system::DemoSystem::boxed());
        for (name, expected) in [("video", super::AppKind::Video), ("images", super::AppKind::Images)] {
            desktop.open_native(name);
            assert_eq!(desktop.windows.last().unwrap().kind(), expected);
        }
    }

    use super::*;

    #[test]
    fn fractional_grip_resize_keeps_the_surface_pixel_aligned_on_the_next_drag() {
        use crate::input::MouseButtons;
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        d.settings.look.animations = false;
        d.settings.dnd = true;
        d.open_native("settings");
        d.windows.last_mut().unwrap().rect = Rect::new(360., 68., 360., 420.);
        for (i, (x, y, down)) in [
            (716., 484., false), (716., 484., true),
            (729.25, 493.75, true), (729.25, 493.75, false),
            (456., 90., true), (460.375, 91.75, true), (464.625, 93.25, false),
        ].into_iter().enumerate() {
            let frame = d.frame(&FrameInput {
                width: 1920, height: 1080, scale: 1., time: 10. + i as f64 * 0.02,
                mouse: Some(Vec2::new(x, y)),
                buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
                ..FrameInput::default()
            });
            if i >= 3 {
                let first = frame.foreground.as_ref().unwrap().start;
                let rect = frame.instances[first].grad0;
                assert_eq!(&rect[2..], &[373., 430.]);
                assert_eq!(rect[0], math::round(rect[0]));
                assert_eq!(rect[1], math::round(rect[1]));
            }
        }
        assert_eq!(d.windows.last().unwrap().rect, Rect::new(368.625, 71.25, 373.25, 429.75));
    }

    #[test]
    fn absolute_tablet_retains_subpixel_motion_and_paints_on_physical_pixels() {
        use crate::input::MouseButtons;
        for scale in [1., 1.5] {
            let mut d = Desktop::new(crate::system::DemoSystem::boxed());
            d.settings.look.animations = false;
            d.settings.dnd = true;
            d.open_native("settings");
            d.windows.last_mut().unwrap().rect = Rect::new(360., 68., 360., 420.);
            for i in 0..20 {
                let x = 456. + (i as f32 - 1.).max(0.) * 0.25;
                let tablet = |v: f32, size: f32| math::round(v * scale * 32767. / size) / 32767. * size / scale;
                let input = FrameInput {
                    width: 1920, height: 1080, scale, time: 10. + i as f64 * 0.02,
                    mouse: Some(Vec2::new(tablet(x, 1920.), tablet(90., 1080.))),
                    buttons: MouseButtons(if i > 0 { MouseButtons::LEFT } else { 0 }),
                    ..FrameInput::default()
                };
                let frame = d.frame(&input);
                let first = frame.foreground.as_ref().unwrap().start;
                let origin = frame.instances[first].grad0;
                let position = d.windows.last().unwrap().rect.x;
                assert!((position - (x - 96.)).abs() < 0.07);
                assert_eq!(origin[0], math::round(position * scale));
            }
        }
    }

    #[test]
    fn captured_title_tracks_the_pointer_in_the_same_frame_including_release() {
        use crate::input::MouseButtons;
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        d.settings.look.animations = false;
        d.settings.dnd = true;
        let id = d.open_native("settings");
        d.windows.last_mut().unwrap().rect = Rect::new(155., 110., 460., 388.);
        for (i, (held, dx, dy)) in [
            (false, 0., 0.), (true, 0., 0.), (true, 4., 3.), (true, 16., 5.), (false, 30., 5.),
        ].into_iter().enumerate() {
            let input = FrameInput {
                width: 1200, height: 810, scale: 1., time: 10. + i as f64 * 0.02,
                mouse: Some(Vec2::new(220. + dx, 127. + dy)),
                buttons: MouseButtons(if held { MouseButtons::LEFT } else { 0 }),
                ..FrameInput::default()
            };
            let frame = d.frame(&input);
            let first = frame.foreground.as_ref().unwrap().start;
            let origin = frame.instances[first].grad0;
            assert_eq!(&origin[..2], &[155. + dx, 110. + dy], "frame {i}");
            assert_eq!(d.ui.active, held.then_some(id2(win_key(id, 10), 4)));
        }
    }

    #[test]
    fn capture_frame_omits_only_the_final_cursor_and_does_not_latch() {
        fn render_capture(capture: bool) -> Frame {
            let mut desktop = Desktop::new(crate::system::DemoSystem::boxed());
            let input = FrameInput {
                width: 1280, height: 800, scale: 1.0, time: 1.0,
                mouse: Some(Vec2::new(760.0, 450.0)), ..Default::default()
            };
            if !capture {
                return desktop.frame(&input).clone();
            }
            let clean = desktop.frame_without_cursor(&input).clone();
            assert_eq!(desktop.ui.input.mouse, input.mouse);
            let ordinary = desktop.frame(&input).clone();
            assert!(ordinary.instances.len() > clean.instances.len());
            clean
        }

        let ordinary = render_capture(false);
        let clean = render_capture(true);
        assert!(!clean.instances.is_empty());
        assert_eq!((clean.width, clean.height, clean.clear), (ordinary.width, ordinary.height, ordinary.clear));
        assert!(ordinary.instances.starts_with(&clean.instances));
        assert!(ordinary.instances.len() > clean.instances.len());
    }

    #[test]
    fn screenshot_preview_is_bound_to_the_original_notice_and_commits_atomically() {
        use crate::clipboard::PngClipboardError;
        use crate::screenshot::{CaptureError, SoftwareFrame};
        let mut desktop = Desktop::new(crate::system::DemoSystem::boxed());
        let capture = |rgb| SoftwareFrame::new(&[rgb], 1, 1, 1).unwrap()
            .capture((0.0, 0.0), (1.0, 1.0), 1.0).unwrap();
        let notify = |desktop: &mut Desktop| {
            let key = desktop.ui.clipboard.capture_key().unwrap();
            desktop.notify(Notice::new("Screenshot", "PNG", Status::Success).with_capture(key));
            desktop.notices[0].id
        };
        desktop.ui.clipboard.set_capture_png_with_preview(&capture(0x00aabbcc), (1, 1)).unwrap();
        let first = notify(&mut desktop);
        let png = desktop.screenshot_png_for_notice(first).unwrap().to_vec();
        assert_eq!(desktop.screenshot_preview_for_notice(first).unwrap().pixels(), &[0x00aabbcc]);

        desktop.ui.clipboard.set_text("keep").unwrap();
        assert_eq!(desktop.ui.clipboard.set_capture_png_with_preview(&capture(0x00123456), (0, 1)),
            Err(PngClipboardError::Preview(CaptureError::Empty)));
        assert_eq!(desktop.screenshot_png_for_notice(first), Some(png.as_slice()));
        assert_eq!(desktop.screenshot_preview_for_notice(first).unwrap().pixels(), &[0x00aabbcc]);

        desktop.ui.clipboard.set_capture_png_with_preview(&capture(0x00123456), (2, 2)).unwrap();
        let second = notify(&mut desktop);
        assert!(desktop.screenshot_preview_for_notice(first).is_none());
        assert_eq!(desktop.screenshot_preview_for_notice(second).unwrap().pixels(), &[0x00123456]);
        desktop.notices.retain(|notice| notice.id != second);
        assert!(desktop.screenshot_preview_for_notice(second).is_none());

        desktop.ui.clipboard.set_capture_png(&capture(0x00010203)).unwrap();
        let ordinary = notify(&mut desktop);
        assert!(desktop.screenshot_preview_for_notice(ordinary).is_none());
        assert!(desktop.screenshot_png_for_notice(ordinary).is_some());
        desktop.ui.clipboard.clear_png();
        assert!(desktop.screenshot_png_for_notice(ordinary).is_none());
        assert!(desktop.screenshot_preview_for_notice(ordinary).is_none());
        assert_eq!(desktop.ui.clipboard.text(), "keep");
    }

    #[test]
    fn screenshot_open_is_private_opt_in_one_shot_and_rechecked() {
        use crate::screenshot::SoftwareFrame;
        let mut desktop = Desktop::new(crate::system::DemoSystem::boxed());
        let crop = SoftwareFrame::new(&[0xff352914], 1, 1, 1).unwrap()
            .capture((0.0, 0.0), (1.0, 1.0), 1.0).unwrap();
        desktop.ui.clipboard.set_capture_png_with_preview(&crop, (1, 1)).unwrap();
        let key = desktop.ui.clipboard.capture_key().unwrap();
        desktop.notify(Notice::new("Capture", "PNG", Status::Success).with_capture(key));
        let id = desktop.notices[0].id;
        desktop.pending_screenshot_open = Some(id);
        assert_eq!(desktop.take_screenshot_notice_open(), None);
        desktop.enable_screenshot_notice_open(true);
        desktop.pending_screenshot_open = Some(id);
        assert_eq!(desktop.take_screenshot_notice_open(), Some(id));
        assert_eq!(desktop.take_screenshot_notice_open(), None);
        assert!(desktop.take_screenshot_notice_save().is_none());
        desktop.pending_screenshot_open = Some(id);
        desktop.enable_screenshot_notice_open(false);
        desktop.enable_screenshot_notice_open(true);
        assert_eq!(desktop.take_screenshot_notice_open(), None);
        desktop.pending_screenshot_open = Some(id);
        desktop.ui.clipboard.clear_png();
        assert_eq!(desktop.take_screenshot_notice_open(), None);
    }

    #[test]
    fn screenshot_notice_does_not_resolve_to_another_capture() {
        use crate::screenshot::SoftwareFrame;
        let mut desktop = Desktop::new(crate::system::DemoSystem::boxed());
        let crop = SoftwareFrame::new(&[0x123456], 1, 1, 1).unwrap()
            .capture((0.0, 0.0), (1.0, 1.0), 1.0).unwrap();
        desktop.ui.clipboard.set_capture_png(&crop).unwrap();
        let first = desktop.ui.clipboard.capture_key().unwrap();
        desktop.notify(Notice::new("Screenshot", "PNG", Status::Success).with_capture(first));
        let notice_id = desktop.notices[0].id;
        assert_eq!(desktop.screenshot_png_for_notice(notice_id), desktop.ui.clipboard.png());
        desktop.ui.clipboard.set_capture_png(&crop).unwrap();
        let second = desktop.ui.clipboard.capture_key().unwrap();
        assert_eq!(desktop.screenshot_png_for_notice(notice_id), None);
        desktop.notify(Notice::new("Screenshot", "PNG", Status::Success).with_capture(second));
        let latest = desktop.notices[0].id;
        assert!(desktop.screenshot_png_for_notice(latest).is_some());
        desktop.notices.remove(0);
        assert_eq!(desktop.screenshot_png_for_notice(latest), None);
        assert!(desktop.ui.clipboard.png().is_some());
    }

    #[test]
    fn burst_of_notices_keeps_only_four_recent_toasts_and_their_animations() {
        let mut desktop = Desktop::new(crate::system::DemoSystem::boxed());
        let mut issued = Vec::new();
        for n in 0..64 {
            desktop.notify(Notice::new("Notice", &format!("{n}"), Status::Success));
            issued.push(desktop.notices[0].id);
        }
        assert_eq!(desktop.notices.len(), 30);
        assert_eq!(desktop.toasts, issued[60..]);
        assert!(issued[..60].iter().all(|&id_num| {
            desktop.ui.anims.get(id2(id("toast"), id_num), desktop.ui.now).is_none()
        }));
        assert!(desktop.toasts.iter().all(|&id_num| {
            desktop.ui.anims.get(id2(id("toast"), id_num), desktop.ui.now).is_some()
        }));
    }

    #[test]
    fn turning_on_dnd_stops_existing_toasts_without_clearing_history() {
        let mut desktop = Desktop::new(crate::system::DemoSystem::boxed());
        desktop.notify(Notice::new("Ordinary notice", "Keep history", Status::Success));
        let notice = desktop.notices[0].id;
        desktop.settings.dnd = true;
        chrome::toasts(&mut desktop);
        assert!(desktop.toasts.is_empty());
        assert_eq!(desktop.notices[0].id, notice);
        assert!(desktop.ui.anims.get(id2(id("toast"), notice), desktop.ui.now).is_none());
        desktop.settings.dnd = false;
        chrome::toasts(&mut desktop);
        assert!(desktop.toasts.is_empty());
    }

    #[test]
    fn screenshot_notice_is_kept_in_history_without_a_toast_during_dnd() {
        let mut desktop = Desktop::new(crate::system::DemoSystem::boxed());
        let notice = || Notice::new("Screenshot", "PNG copied to clipboard", Status::Success);
        let initial_toasts = desktop.toasts.len();
        desktop.ui.now = 30.0;
        desktop.settings.dnd = true;
        desktop.notify(notice());

        let silent = desktop.notices.first().unwrap();
        let silent_id = silent.id;
        assert_eq!(silent.time, 30.0);
        assert_eq!(silent.title, "Screenshot");
        assert_eq!(desktop.toasts.len(), initial_toasts);

        desktop.ui.now = 31.0;
        desktop.settings.dnd = false;
        desktop.notify(notice());
        let visible = desktop.notices.first().unwrap();
        assert_ne!(visible.id, silent_id);
        assert_eq!(visible.time, 31.0);
        assert_eq!(desktop.toasts.len(), initial_toasts + 1);
        assert_eq!(desktop.toasts.last(), Some(&visible.id));
        assert_eq!(desktop.notices.get(1).unwrap().id, silent_id);
    }

    #[test]
    fn explicit_open_supersedes_the_callers_pending_raise() {
        let mut desktop = Desktop::new(crate::system::DemoSystem::boxed());
        let explorer = desktop.open(AppKind::Files, None);
        desktop.focus_pending(explorer);
        let editor = desktop.open(AppKind::Editor, Some("/home/user/readme.md"));
        desktop.frame(&FrameInput { width: 1280, height: 800, scale: 1.0, time: 1.0, ..Default::default() });
        assert_eq!(desktop.focused, Some(editor));
        assert_eq!(desktop.windows.last().map(|w| w.id), Some(editor));
    }
}
