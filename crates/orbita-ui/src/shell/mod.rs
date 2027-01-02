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

pub mod accounts;
mod android_menu;
mod android_notices;
mod android_visit;
pub mod chrome;
mod calls;
mod center_layout;
pub(crate) mod developer;
pub(crate) mod sensors;
mod desktop_files;
#[cfg(feature = "test-kit")]
mod hardware_shortcut;
mod floating;
pub(crate) mod monitors;
mod modules;
mod nearby;
mod app_share;
pub mod timezone;
mod dock;
mod client_window;
mod quiet_wait;
mod sheet_motion;
pub(crate) mod skin;
pub(crate) mod skin_views;
pub use skin_views::APP_RESOURCES;

/// Read-only sources of the bundled shell design, installed in the system volume.
pub const SHELL_RESOURCES: [(&str, &str); 6] = [
    ("/system/ui/shell/v1/layout.html", skin::HTML),
    ("/system/ui/shell/v1/style.css", skin::CSS),
    ("/system/ui/settings/v1/layout.html", skin::SETTINGS.html),
    ("/system/ui/settings/v1/style.css", skin::SETTINGS.css),
    ("/system/ui/accounts/v1/layout.html", crate::apps::accounts::HTML),
    ("/system/ui/accounts/v1/style.css", crate::apps::accounts::CSS),
];
mod install;
mod actions;
pub(crate) mod locale;
mod phone;
pub(crate) mod indicators;
mod zoom;
pub mod profile;
mod background;
pub mod sound;
pub mod native_notices;
#[cfg(feature = "system")]
pub mod resources;
mod design;
mod icon_style;
pub use icon_style::IconStyle;
mod panel;
pub(crate) mod transfer;
mod window_controls;
mod window_material;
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
    /// Quiet app channels (Files, Terminal, Editor, Browser and Video).
    /// Their events remain visible in notification history.
    pub quiet_apps: u8,
    /// Blocked notification origins. Unlike quiet mode this also skips history.
    pub blocked_notices: u8,
    /// Device request controls. Consents are never part of the preference record.
    pub media_policy: crate::media_access::MediaPolicy,
    /// Confirmed logical display scaling in percent. Zero follows the host.
    pub ui_percent: u8,
    /// Desktop application channels and output mute.
    pub mixer: sound::Mixer,
    /// PCM master volume, shared with Control Center.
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
    /// Fixed UTC offset in minutes, also used when a location has no data.
    pub utc_offset: i16,
    /// Automatic adjustment by IANA location, or a fixed offset when absent.
    pub region: Option<timezone::Region>,
    /// Local daily filter interval. None keeps manual control.
    pub night_hours: Option<timezone::NightHours>,
    /// Animation rate in frames per second. Input is delivered immediately.
    pub animation_hz: u8,
    /// Night light warmth in percent, zero disables the filter.
    pub warmth: u8,
    /// Software output level, 0..=100. The minimum remains readable.
    pub brightness: u8,
    /// Logical dock tile size in pixels.
    pub dock_size: u8,
    /// Magnify neighboring dock items on hover.
    pub magnify: bool,
    /// Automatically hide a floating dock behind maximized windows.
    pub auto_hide: bool,
    /// Use the user-selected image instead of the preset.
    pub custom_wallpaper: bool,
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
            wallpaper: Wallpaper::Tide,
            look: Look::default(),
            show_fps: false,
            vsync: false,
            dnd: false, quiet_apps: 0, blocked_notices: 0, ui_percent: 0,
            media_policy: crate::media_access::MediaPolicy::default(),
            volume: 0.62,
            mixer: sound::Mixer::default(),
            bottom: false, list_launcher: false, cursor_size: 28., sounds: true, utc_offset: 0, region: None, night_hours: None,
            animation_hz: 60, warmth: 0, brightness: 100, dock_size: 54, magnify: true, auto_hide: true, custom_wallpaper: false,
            icon_style: IconStyle::Color, redact: false, wifi: false,
        }
    }
}

pub(crate) const APK_NOTICES: u8 = 1 << 3;

impl Settings {
    pub(crate) fn android_notifications_allowed(&self) -> bool {
        self.blocked_notices & APK_NOTICES == 0
    }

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
    file: Option<String>,
    progress: Option<u8>,
    transfer: Option<(u64, u64)>,
    indeterminate: bool,
    sender: Option<AppKind>,
    origin: Option<native_notices::Ticket>,
    android: Option<Box<android_notices::Sender>>,
    refresh: bool,
    // Keep the pace from the start of this banner, independent of its lifetime.
    toast_factor: f32,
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
        Notice { title: String::from(title), text: String::from(text), status, icon, time: 0.0, id: 0, capture: None, file: None, progress: None, transfer: None, indeterminate: false, sender: None, origin: None, android: None, refresh: false, toast_factor: 1. }
    }

    /// Refresh the same visible confirmation if the action is repeated.
    /// Only successful file saves and live style changes opt in.
    pub(crate) fn refreshable(mut self) -> Self {
        self.refresh = true;
        self
    }

    /// Attribute a background notice to the same mixer as its foreground app.
    pub(crate) fn from_app(mut self, kind: AppKind) -> Self {
        self.sender = Some(kind);
        self
    }

    /// Offer a trusted file path for opening in the editor or revealing in Files.
    /// This never interprets a path as a command.
    pub fn with_file(mut self, path: &str) -> Self {
        if path.starts_with('/') && !path.contains(char::is_control) && path.len() <= 1024 {
            self.file = Some(path.into());
        }
        self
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
    /// Last validated power, SIM, registration and call telemetry.
    pub devices: orbita_mobile::Devices,
    /// Up to 32 recent attempts on the primary line, cleared on logout.
    pub recent_calls: Vec<crate::apps::phone::Record>,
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
        Stats { recent_calls: Vec::new(), devices: Default::default(), fps: 0.0, cpu_ms: 0.0, gpu_ms: 0.0, history: [0.0; 240], head: 0, instances: 0, batches: 0, uptime: 0.0 }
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
    /// Optional artwork from this window's registered process.
    pub icon: Option<crate::view_updates::WindowIcon>,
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
    client: client_window::Client,
    drag_prev: Vec2,
    resize_prev: Vec2,
    fit_media: bool,
}

impl Window {
    // The SDK layout and the first actual frame determine the aspect
    // ratio. Keep the title position, stay within the original cascade
    // slot and yield permanently to manual resizing.
    fn fit_media_once(&mut self, title_height: f32, scale: f32, work: Rect) {
        if !self.fit_media { return; }
        let App::Native(view) = &self.app else { return; };
        if !view.has_presented_media() { return; }
        self.fit_media = false;
        let Some((width, height)) = view.intrinsic_media_size() else { return; };
        let body = self.rect.h - title_height;
        if self.maximized || width == 0 || height == 0 || body <= 0. { return; }
        let ratio = width as f32 / height as f32;
        // The first buffer can predate the client's size hints. Fitting
        // below those limits would permanently resample every later
        // frame, including a client that accepts the very next configure.
        let [min_w, min_h, max_w, max_h] = self.size_range(scale, title_height, work);
        let height = title_height + math::round(self.rect.w / ratio);
        let width = math::round(body * ratio);
        self.rect.h = self.rect.h.min(height.clamp(min_h, max_h));
        self.rect.w = self.rect.w.min(width.clamp(min_w, max_w));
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
    selected: usize,
    navigated: bool,
    scroll: f32,
    query: String,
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
    accounts: accounts::Session,
    /// UI-контекст.
    pub ui: Ui,
    /// Порт системы.
    pub sys: Box<dyn SystemPort>,
    /// Настройки.
    pub settings: Settings,
    /// Stereo PCM producer for an attached audio driver.
    pub audio: sound::Audio,
    wallpaper_mode: ThemeMode,
    wallpaper_restored: bool,
    defer_wallpaper: bool,
    wallpaper_transition: Option<(u32, f64, f32)>,
    bitmap_wallpaper: wallpaper::BitmapCache,
    custom: Option<background::Background>,
    background: Option<background::Job>,
    palette: profile::Palette,
    panel_clock: chrome::PanelClock,
    /// Verified custom choices for this boot only; separate from saved settings.
    pub session_keyboard_layout: crate::input::session_layouts::SessionLayouts,
    /// Whether the trusted host supplies explicit selection persistence.
    pub installed_layout_persistence: bool,
    wanted_installed_preference: Option<orbita_abi::keyboard_layout::preference::InstalledPreference>,
    /// Окна; последний — верхний.
    pub windows: Vec<Window>,
    next_id: u64,
    skin: skin::Skin,
    design: design::ShellDesign,
    launcher_scroll: f32,
    dock: dock::Dock,
    /// Окно в фокусе.
    pub focused: Option<u64>,
    /// Лаунчер.
    pub launcher: LauncherState,
    android_menu: android_menu::Catalog,
    phone: Option<phone::Phone>,
    call_filter: calls::CallFilter,
    scale_trial: Option<zoom::Trial>,
    /// Центр управления открыт.
    pub center_open: bool,
    center_layout: center_layout::CenterLayout,
    sharing: nearby::Sharing,
    app_share: Option<app_share::Chooser>,
    modules: modules::Modules,
    calendar: bool,
    last_cursor: CursorKind,
    desktop_files: desktop_files::Directory,
    file_menu: Option<crate::apps::explorer::actions::Target>,
    file_tags: crate::apps::explorer::tags::Tags,
    /// Все уведомления (центр управления).
    pub notices: Vec<Notice>,
    /// Активные тосты (номера уведомлений).
    pub toasts: Vec<u64>,
    install: Option<install::Job>,
    notice_scroll: f32,
    notice_drag: Option<(u64, Vec2)>,
    last_warmth: u8,
    night_override: Option<(timezone::NightHours, bool)>,
    next_notice: u64,
    android_notices_disabled: bool,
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
    // The menu is painted after the app. Deliver one local command on the
    // next frame only while the very same window still owns the keyboard.
    menu_key: Option<(u64,char)>,
    panel_choice: Option<panel::Pending>,
    theme_key_held: bool,
    welcomed: bool,
    raise: Option<u64>,
    /// Время старта анимации загрузки (`None` — загрузчик завершён).
    pub intro_start: Option<f64>,
}

impl Desktop {
    /// Decode the chosen wallpaper once before handing later selections to a worker.
    pub fn prepare_initial_background(&mut self) {
        self.follow_wallpaper_mode();
        if !self.settings.custom_wallpaper {
            self.bitmap_wallpaper.select(&mut self.settings.wallpaper);
        }
    }

    fn follow_wallpaper_mode(&mut self) {
        if self.wallpaper_mode != self.settings.mode {
            self.wallpaper_mode = self.settings.mode;
            if !self.settings.custom_wallpaper {
                self.settings.wallpaper = self.settings.wallpaper.variant(self.settings.mode);
            }
        }
    }

    /// Restore the saved choice after the theme. A light desktop with an
    /// explicitly selected evening wallpaper stays that way across reboot.
    pub fn restore_wallpaper(&mut self, preset: Wallpaper) {
        self.wallpaper_restored = true;
        self.settings.wallpaper = preset;
        self.wallpaper_mode = self.settings.mode;
    }

    /// Whether the requested preset needs a worker to decode an image.
    pub fn wallpaper_needs_decode(&self) -> bool {
        !self.bitmap_wallpaper.is_ready(self.settings.wallpaper)
    }

    /// Returns the committed background preset, not a pending settings request.
    pub fn committed_wallpaper(&self) -> Wallpaper {
        self.bitmap_wallpaper.committed()
    }

    /// Try the previous decoded surface before queueing a full PNG decode.
    /// Reclaim the spare under memory pressure.
    pub fn restore_cached_wallpaper(&mut self, low_memory: bool) -> bool {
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
        let accounts = accounts::Session::load(sys.as_mut());
        Self::new_with_accounts(sys, accounts)
    }

    fn new_with_accounts(mut sys: Box<dyn SystemPort>, accounts: accounts::Session) -> Desktop {
        let mut ui = Ui::new();
        accounts.init_panel(&mut ui, sys.as_mut());
        ui.app_icons.restore(sys.as_mut());
        ui.developer=developer::Panel::load(sys.as_mut());
        ui.sensors=sensors::Panel::load(sys.as_mut());
        ui.views.restore(sys.as_mut());
        ui.locale.restore(sys.as_mut());
        ui.settings_design = skin::SETTINGS.load(sys.as_mut()).unwrap_or(ui.settings_design);
        let mut skin = skin::Skin::load(sys.as_mut());
        let center_layout = center_layout::CenterLayout::load(&mut skin, sys.as_mut());
        let dock = dock::Dock::from_skin(&skin.dock);
        let mut desktop_files=desktop_files::Directory::default();
        let mut icons=Vec::new();
        desktop_files.refresh(sys.as_mut(),&mut icons,skin.style.desktop_files);
        let design = design::ShellDesign::bundled();
        Desktop {
            accounts,
            ui,
            sys,
            settings: Settings::default(),
            audio: sound::Audio::default(),
            wallpaper_mode: ThemeMode::Dark,
            wallpaper_restored: false,
            defer_wallpaper: false,
            wallpaper_transition: None,
            bitmap_wallpaper: wallpaper::BitmapCache::default(),
            custom: None, background: None, palette: profile::Palette::default(),
            panel_clock: chrome::PanelClock::default(),
            session_keyboard_layout: crate::input::session_layouts::SessionLayouts::default(),
            installed_layout_persistence: false,
            wanted_installed_preference: None,
            windows: Vec::new(),
            next_id: 1,
            skin, dock,
            launcher_scroll: 0.,
            design,
            focused: None,
            phone: None, scale_trial: None,
            call_filter: calls::CallFilter::default(),
            android_menu: android_menu::Catalog::default(),
            launcher: LauncherState { open: false, search: crate::ui::TextEdit::default(), selected: 0, navigated: false, scroll: 0., query: String::new() },
            center_open: false,
            center_layout,
            sharing: Default::default(),
            app_share: None,
            modules: modules::Modules::default(),
            calendar: false, last_cursor: CursorKind::Arrow,
            desktop_files, file_menu: None, file_tags: Default::default(),
            notices: Vec::new(),
            toasts: Vec::new(),
            install: None, notice_scroll: 0., notice_drag: None, last_warmth:45, night_override: None,
            next_notice: 1,
            android_notices_disabled: false,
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
            topbar_menu: None, menu_key: None,
            panel_choice: None,
            theme_key_held: false,
            welcomed: false,
            raise: None,
            intro_start: None,
        }
    }

    /// Create the shell window once its background process has published a view.
    pub fn open_native(&mut self, package: &str) -> u64 {
        self.open_native_view(package, false)
    }

    /// Pick the slot when the process first supplies its validated view.
    /// The first image can then shrink it to fit its aspect ratio once.
    pub fn open_native_view(&mut self, package: &str, interactive_frame: bool) -> u64 {
        let kind = match package {
            "images" => AppKind::Images,
            "video" => AppKind::Video,
            _ => AppKind::Native,
        };
        let app = App::Native(Default::default());
        // Match the first Wayland configure and the Office text grid at
        // 100%. The client-decorated window also hosts a startup scene.
        // attach_sized still clamps both dimensions on smaller displays.
        let size = match (package, interactive_frame) {
            ("telegram", true) => (720., 600.),
            ("wayland", true) => (960., 600. + self.design.title_height),
            ("office", true) => (1026., 692.),
            (_, true) => (740., 600.),
            _ => kind.default_size(),
        };
        let id = self.attach_sized(kind, app, None, size);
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

    /// Open an installed, registered surface with a literal path. Reserve the
    /// window before its process publishes a view so close works during startup.
    fn open_surface(&mut self, package: &'static str, path: Option<&str>) -> u64 {
        let result = self.sys.start_window(package, path, self.next_id);
        self.attach_surface(package, result)
    }

    fn attach_surface(&mut self, package: &'static str, result: Option<Result<u32, String>>) -> u64 {
        match result {
            Some(Ok(pid)) => {
                let id = self.open_native_view(package, true);
                self.windows.last_mut().unwrap().owner = Some(pid);
                id
            }
            result => {
                let message = result.and_then(Result::err).unwrap_or_else(|| {
                    self.settings.language.text("Запуск пакетов недоступен", "Package launch unavailable").into()
                });
                self.notify(Notice::new(package, &message, Status::Warning));
                0
            }
        }
    }

    // A user-installed package can reuse the same name. Only a PID supplied
    // by the registration may select a running process and unminimize it.
    fn open_registered(&mut self, name: &'static str, status: crate::system::DesktopProgram) -> u64 {
        use crate::system::DesktopProgram;
        match status {
            DesktopProgram::Missing => 0,
            DesktopProgram::Ready => self.open_surface(name, None),
            DesktopProgram::Running(pid) => {
                let Some(id) = self.windows.iter()
                    .find(|w| !w.closing && w.owner == Some(pid))
                    .map(|w| w.id) else { return 0 };
                self.set_minimized(id, false);
                self.focus(id);
                id
            }
        }
    }

    /// Открывает приложение. Файлы редактора используют новое или существующее окно.
    ///
    /// Принимает: вид приложения и аргумент (путь/раздел).
    /// Возвращает: номер окна.
    pub fn open(&mut self, kind: AppKind, arg: Option<&str>) -> u64 {
        if kind == AppKind::Native && let Some(arg) = arg {
            if arg == "office" { return self.open_surface("office", None); }
            if arg == "paint" { return self.open_surface("paint", None); }
            if arg == "telegram" {
                return self.open_registered("telegram", self.sys.desktop_program("telegram"));
            }
            if arg.starts_with('/') && arg.len() <= 1024 && !arg.chars().any(char::is_control)
                && let Some(package) = AppKind::editing_package(arg) {
                return self.open_surface(package, Some(arg));
            }
            return 0;
        }
        if self.ui.touch && kind == AppKind::Terminal && !self.ui.developer.enabled {
            return self.open(AppKind::Settings, Some("developer"));
        }
        #[cfg(feature = "test-kit")]
        if kind == AppKind::Hardware
            && let Some(window) = self.windows.iter_mut().find(|w| !w.closing && w.kind() == kind)
        {
            if let App::Hardware(hw) = &mut window.app { hw.reveal(arg); }
            let id = window.id;
            self.set_minimized(id, false);
            self.focus(id);
            return id;
        }
        if kind == AppKind::Phone {
            for w in self.windows.iter_mut().rev().filter(|w| !w.closing) {
                if let App::Phone(app) = &mut w.app {
                    app.prepare(arg);
                    let id = w.id;
                    self.set_minimized(id, false);
                    return id;
                }
            }
        }
        if let (AppKind::Packages, Some(path)) = (kind, arg) {
            // Reuse one pending program review, including repeated script requests.
            for w in self.windows.iter_mut().rev().filter(|w| !w.closing) {
                if let App::Packages(app) = &mut w.app
                    && app.review_program(path, self.sys.as_mut())
                {
                    let id = w.id;
                    self.set_minimized(id, false);
                    return id;
                }
            }
        }
        if kind == AppKind::Photos && let Some(id) = self.open_catalogue(arg) {
            return id;
        }
        if let (AppKind::Video, Some(path)) = (kind, arg)
            && let Some(id) = self.library_player(path)
        {
            // An explicitly opened player belongs to the user even if
            // they subsequently minimize it. Do not recycle its window.
            if let Some(Window { app: App::Video(v), .. }) = self.windows.iter_mut().find(|w| w.id == id) {
                v.reveal_player();
            }
            self.set_minimized(id, false);
            return id;
        }
        if let (AppKind::Editor, Some(path)) = (kind, arg) {
            for w in self.windows.iter_mut().rev().filter(|w| !w.closing) {
                if let App::Editor(editor) = &mut w.app {
                    if editor.open_tab(Some(path), self.sys.as_mut()) {
                        let id = w.id;
                        self.set_minimized(id, false);
                        return id;
                    }
                    break;
                }
            }
        }
        self.open_window(kind, arg)
    }

    fn open_window(&mut self, kind: AppKind, arg: Option<&str>) -> u64 {
        // A web address or a retired engine preference cannot launch
        // another package. Only an explicit workspace can bind an endpoint.
        let app = if kind == AppKind::Browser {
            App::Browser(crate::apps::browser::BrowserApp::launch(arg,self.sys.as_mut(),&self.settings,self.phone.is_some()))
        } else {App::new(kind,arg,self.sys.as_mut())};
        self.attach(kind, app, None)
    }

    fn attach(&mut self, kind: AppKind, app: App, owner: Option<u32>) -> u64 {
        let size = if matches!(&app, App::Browser(browser) if browser.is_workspace()) {
            (1160., 760.)
        } else { kind.default_size() };
        self.attach_sized(kind, app, owner, size)
    }

    fn attach_sized(&mut self, kind: AppKind, app: App, owner: Option<u32>, (w, h): (f32, f32)) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let screen = if self.ui.screen().w > 0.0 { self.ui.primary_screen() } else { Rect::new(0.0, 0.0, 1280.0, 800.0) };
        let w = math::min(w, screen.w - 40.0);
        let top = if self.settings.bottom { 0. } else { self.panel_height() };
        // Reserve the dock only at launch. A user drag, a restored window
        // and a maximized window keep their requested geometry.
        let end = screen.h - dock::placement_inset(self);
        let h = h.min(screen.h - self.panel_height() - 110.).min(end - top - 16.).max(1.);
        let initial_x = math::max(20.0, (screen.w - w) * 0.5 - 60.0);
        let initial_y = math::max(top + 16.0, (screen.h - h) * 0.5 - 40.0);
        let available = ((screen.w - initial_x - w - 16.) / 32.)
            .min((screen.h - initial_y - h - 16.) / 28.).max(0.) as usize;
        let n = (self.windows.len() % (available + 1)) as f32;
        let x = screen.x + initial_x + n * 32.;
        let y = screen.y + (initial_y + n * 28.).min(end - h).max(top);
        self.windows.push(Window {
            id,
            fit_media: matches!(&app, App::Native(_)),
            app,
            package: None,
            icon: None,
            owner,
            #[cfg(feature = "system")]
            design_watch: resources::panel(kind),
            rect: Rect::new(x, y, w, h),
            maximized: false,
            minimized: false,
            closing: false,
            dock_source: None,
            client: client_window::Client::default(),
            drag_prev: Vec2::ZERO,
            resize_prev: Vec2::ZERO,
        });
        let now = self.ui.now;
        // A native process arrives here only after publishing an actual
        // view. Paint it in this frame, using one progress value for opacity,
        // position and scale. A fully visible first frame needs no timer.
        let initial = self.design.window_initial;
        let duration = if initial == 1. { 0. } else { self.design.window_open };
        self.ui.anims.start(win_key(id, 1), initial, 1.0, duration, Ease::Out, now);
        self.focus(id);
        if owner.is_none() && kind == AppKind::Terminal {
            self.sys.terminal_window(id, true);
        }
        if let Some(Window { app: App::Settings(panel), .. }) = self.windows.last() {
            self.sys.settings_opened(id, panel.section_key());
        }
        id
    }

    /// Открывает окно с заданным прямоугольником (восстановление сессии).
    pub fn open_at(&mut self, kind: AppKind, arg: Option<&str>, rect: Rect, maximized: bool) -> u64 {
        let id = self.open_window(kind, arg);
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

    /// A control id belongs to its window. An immediate click can focus a
    /// field in the new window before its deferred raise on the next frame.
    fn set_active_window(&mut self, target: Option<u64>) {
        if self.focused != target {
            if let Some(window) = self.windows.iter_mut().find(|w| Some(w.id) == self.focused) {
                window.client.paint_target = None;
                if let App::Packages(app) = &mut window.app {
                    // Pause the verified Activity even if Home skips its last frame.
                    app.leave_android(self.sys.as_ref(), false);
                }
            }
            self.ui.focus = None;
            self.focused = target;
        }
    }

    /// Переводит фокус на окно и поднимает его наверх.
    pub fn focus(&mut self, id: u64) {
        if let Some(i) = self.windows.iter().position(|w| w.id == id) {
            let w = self.windows.remove(i);
            self.windows.push(w);
            // Explicit focus/open supersedes a queued raise from the caller.
            self.raise = None;
            self.set_active_window(Some(id));
        }
    }

    /// Закрывает окно (с анимацией).
    pub fn close(&mut self, id: u64) {
        let now = self.ui.now;
        if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
            if !w.closing {
                if let App::Editor(editor) = &mut w.app {
                    if !editor.request_window_close() {
                        w.minimized = false;
                        self.focus_pending(id);
                        return;
                    }
                }
                if let App::Browser(browser) = &mut w.app {
                    browser.freeze_media();
                    browser.cancel(self.sys.as_mut());
                }
                if let App::Packages(packages) = &mut w.app {
                    packages.cancel_web(self.sys.as_mut());
                    packages.leave_android(self.sys.as_ref(), true);
                }
                if let App::Video(video) = &mut w.app {
                    video.cancel_open();
                    video.suspend(true);
                }
                if let Some(photos) = w.app.photos_mut() {
                    photos.cancel_read(true);
                }
                if let App::Terminal(terminal) = &mut w.app {
                    terminal.cancel_programs();
                    terminal.cancel_downloads(self.sys.as_mut());
                }
                self.audio.video(win_key(id, 0), None);
                w.closing = true;
                let cur = self.ui.anims.get(win_key(id, 1), now).unwrap_or(1.0);
                self.ui.anims.start(win_key(id, 1), cur, 0.0, self.design.window_close, Ease::Soft, now);
            }
        }
        if self.focused == Some(id) {
            self.set_active_window(self.windows.iter().rev().find(|w| !w.closing && !w.minimized && w.id != id).map(|w| w.id));
        }
    }

    /// Сворачивает/разворачивает окно из дока.
    pub fn set_minimized(&mut self, id: u64, min: bool) {
        let now = self.ui.now;
        if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
            w.minimized = min;
            let audible = !w.closing && (matches!(&w.app, App::Video(video) if video.standalone())
                || matches!(&w.app, App::Browser(b) if b.picture_pinned(win_key(id,0))));
            if let App::Video(video) = &mut w.app {
                video.suspend((min && !audible) || w.closing);
            }
            if min && !audible {
                if let App::Browser(browser) = &mut w.app { browser.freeze_media(); }
                self.audio.video(win_key(id, 0), None);
            }
            let _ = self.ui.anims.to(win_key(id, 3), if min { 1.0 } else { 0.0 }, motion::WINDOW, Ease::Out, now);
        }
        if min {
            if self.focused == Some(id) {
                self.set_active_window(self.windows.iter().rev().find(|w| !w.minimized && !w.closing && w.id != id).map(|w| w.id));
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
        let source = n.sender.map(sound::Source::app).unwrap_or(sound::Source::System);
        let quiet = n.android.as_ref().is_some_and(|a| a.silent)
            || source != sound::Source::System && self.settings.quiet_apps & (1 << (source as u8 - 1)) != 0;
        // Leave independent events and failed operations untouched. Reuse
        // only an active, semantically identical confirmation in this burst.
        // Do not play a new alert, restart the slide or reset list scrolling.
        if n.refresh
            && n.status == Status::Success
            && !quiet
            && !self.settings.dnd
            && n.capture.is_none()
            && n.progress.is_none()
            && n.transfer.is_none()
            && let Some(old) = self.notices.iter_mut().take(MAX_ACTIVE_TOASTS).find(|old| {
                old.refresh
                    && old.status == n.status
                    && old.sender == n.sender
                    && old.file == n.file
                    && old.title == n.title
                    && old.text == n.text
                    && old.capture.is_none()
                    && old.progress.is_none()
                    && old.transfer.is_none()
                    && self.toasts.contains(&old.id)
                    && (0.0..=1.5).contains(&(self.ui.now - old.time))
            })
        {
            old.time = self.ui.now;
            return;
        }
        if !quiet {
            self.audio.notice(&self.settings, &n);
        }
        self.notice_scroll = 0.;
        n.time = self.ui.now;
        n.toast_factor = self.settings.look.motion_factor();
        n.id = self.next_notice;
        self.next_notice += 1;
        if !self.settings.dnd && !quiet {
            if self.toasts.len() == MAX_ACTIVE_TOASTS {
                let replaced = self.toasts.remove(0);
                self.ui.anims.remove(id2(id("toast"), replaced));
            }
            self.toasts.push(n.id);
            let now = self.ui.now;
            self.ui
                .anims
                .start(id2(id("toast"), n.id), 0.0, 1.0, motion::TOAST, Ease::Out, now);
        }
        self.notices.insert(0, n);
        if self.notices.len() > MAX_NOTICE_HISTORY {
            // A live job may have no remaining window. Preserve its Cancel action.
            let index = self
                .notices
                .iter()
                .rposition(|entry| entry.progress.is_none())
                .unwrap_or(MAX_NOTICE_HISTORY);
            let removed = self.notices.remove(index);
            self.dismiss_toast(removed.id);
        }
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
    fn apply_settings(&mut self, now: f64) {
        let target = self.palette.target(self.settings.mode, self.settings.accent);
        self.ui.theme = self.palette.sample(target, now, self.settings.look.motion_factor());
        if self.ui.theme != target { self.ui.anims.mark_active(); }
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
        let protected = self.sign_in_active();
        self.finish_sign_in(input.time);
        let filtered = if protected {
            // Events were sampled while the sign-in screen owned input. Its
            // final timer tick may already be rendering a different session.
            // Keep only frame metadata in that case, without cloning secrets.
            self.theme_key_held = false;
            (!self.sign_in_active()).then(|| FrameInput {
                width: input.width,
                height: input.height,
                scale: input.scale,
                time: input.time,
                fps: input.fps,
                cpu_ms: input.cpu_ms,
                gpu_ms: input.gpu_ms,
                ..Default::default()
            })
        } else {
            self.theme_shortcut(input)
        };
        let input = filtered.as_ref().unwrap_or(input);
        self.apply_settings(input.time);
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
        if self.phone.is_some() {
            self.remember_phone_surface(input);
        }
        self.begin_scaled(input);
        self.ui.controls = self.skin.style.controls;
        self.ui.p.reflection = self.skin.style.reflection;
        self.ui.p.glass_focus = self.skin.style.glass_focus;
        self.ui.app_icons.press = self.skin.style.icon_press;
        self.ui.app_icons.custom_glass = self.skin.style.custom_icon_glass;
        self.ui.app_icons.parallax = self.skin.style.icon_parallax;
        self.ui.app_icons.depth = self.skin.style.lens
            * (self.ui.look.glass as f32 / 100.)
            * self.ui.look.blur.min(1.);
        crate::apps::icon_pack::prepare(&mut self.ui, self.settings.mode, self.skin.style.icon_radius);
        self.update_displays();
        let live = self.sys.devices((self.stats.uptime * 1000.) as u64);
        let live = self.screen_call(live);
        self.sense(live);
        if self.account_gate() {
            self.clear_phone_surfaces();
            self.follow_rotation(true);
            self.poll_developer(true);
            self.stats.devices = live;
            self.paint_wallpaper(input);
            self.draw_sign_in();
            return self.finish_surface(draw_cursor);
        }
        self.poll_ui_actions();
        self.poll_modules();
        self.poll_developer(false);
        self.observe_devices(live);
        self.poll_sharing();
        self.poll_app_share();
        self.follow_rotation(false);
        // Offers are system prompts. An underlying input field, curtain
        // or shortcut must not receive the gesture used to answer.
        let share_input = ((self.sharing.visible() || self.app_share.is_some()) && !self.call_in_foreground())
            .then(|| self.ui.hold_input());
        self.ui.route_popup_keyboard();
        self.poll_browsers();
        self.poll_background();
        self.poll_photo_exports();
        let screen = self.ui.screen();

        if !self.welcomed {
            self.welcomed = true;
            let info = self.sys.info();
            let lang = self.settings.language;
            self.notify(Notice::new(
                lang.text("Добро пожаловать", "Welcome"),
                &format!("{} · {}", info.os, lang.text("Меню приложений — Super", "Press Super for apps")),
                Status::Info,
            ));
        }

        // A live call can interrupt even the layout editor. Resume the
        // draft when the user leaves Phone or when the call ends.
        let center_editor = (self.center_layout.editor.is_some() && !self.call_in_foreground())
            .then(|| self.ui.hold_input());
        let shield = share_input.is_some() || self.route_panel() || center_editor.is_some();
        let picture = self.prepare_picture(shield);
        if !shield {
            self.global_shortcuts();
            self.deliver_menu_key();
            panel::dispatch(self);
        }

        self.paint_wallpaper(input);

        let video=self.focused_index().filter(|&i|{
            let w=&self.windows[i];
            !self.launcher.open && self.phone.is_none() && self.ui.fullscreen==Some(win_key(w.id,0))
                && (matches!(w.app, App::Video(_) | App::Photos(_))
                    || matches!(&w.app, App::Browser(app) if app.fullscreen_video()))
        });
        if self.phone.is_some() {
            self.ui.fullscreen=None;
            let held = shield.then(|| self.ui.hold_input());
            self.draw_phone();
            if let Some(input) = held {
                self.ui.resume_input(input);
            }
        } else if video.is_none() || self.ui.displays.active.extended().count()>1 {
        if video.is_none() { self.ui.fullscreen=None; }
        // 2. Рабочий стол (иконки, рамка выделения, контекстное меню).
        self.ui.layer(1, screen);
        self.desktop_files.tick(self.sys.as_mut(),&mut self.ui,&mut self.icons,self.skin.style.desktop_files);
        chrome::desktop_icons(self);

        // 3. Окна.
        let panel_window = self.draw_windows(video);

        // 4. Верхняя панель и док.
        self.dock.load(self.sys.as_mut());
        dock::perform_menu(self);
        if self.design.panel {
            chrome::topbar(self, panel_window);
            chrome::calendar(self);
        }
        if self.design.dock && (!self.settings.bottom || !self.design.panel) {
            chrome::dock(self);
        }

        // 5. Оверлеи.
        chrome::launcher(self);
        }
        if let Some(idx)=video{
            let w=&mut self.windows[idx];
            let screen=self.ui.monitor_at(w.rect.center());
            self.ui.layer(51_000,screen);
            self.ui.push_clip(screen,0.);
            let first = self.requests.len();
            w.app.ui(&mut AppCx{ui:&mut self.ui,settings:&mut self.settings,stats:&self.stats,
                sys:self.sys.as_mut(),requests:&mut self.requests,focused:true,wid:win_key(w.id,0)},screen);
            scope_window_requests(&mut self.requests[first..], w);
            self.ui.pop_clip();
        }
        if let Some(frame) = picture { self.draw_picture(frame); }
        self.sync_android_notice_policy();
        if self.phone.is_some() {
            self.draw_phone_panel();
            self.phone_handle();
        } else {
            chrome::control_center(self);
        }
        if !(shield && !self.center_open && self.phone.as_ref().is_some_and(|p|p.panel.visible())) {
            chrome::toasts(self);
        }
        if let Some(held) = center_editor {
            self.ui.resume_input(held);
            self.draw_center_editor();
        }
        self.scale_banner();
        self.display_banner();
        self.ui.draw_popup();
        self.ui.draw_tooltip();
        if self.phone.is_none() { chrome::intro(self); }
        if let Some(input) = share_input {
            self.ui.resume_input(input);
            if self.app_share.is_some() { self.draw_app_share(); }
            else { self.draw_sharing(); }
        }
        self.follow_wallpaper_mode();
        if self.phone.is_none() { self.finish_file_drag(); }

        // 6. Запросы приложений.
        let reqs = core::mem::take(&mut self.requests);
        for r in reqs {
            match r {
                Request::AndroidVisit(window, generation) => self.android_visit(window, generation),
                Request::AndroidNotices(window, token) => self.android_notices(window, token),
                Request::AndroidReturn(window) => self.android_return(window),
                Request::AndroidDownload(window, generation) => {
                    if !self.sign_in_active() && !self.center_open
                        && let Some(i) = self.focused_index()
                        && win_key(self.windows[i].id, 0) == window
                        && let App::Packages(app) = &mut self.windows[i].app
                        && let Some(grant) = app.take_android_download(self.sys.as_ref(), generation)
                        && let Some(browser) = crate::apps::browser::BrowserApp::android_download(
                            grant, self.sys.as_mut(), &self.settings, self.phone.is_some())
                    {
                        self.attach(AppKind::Browser, App::Browser(browser), None);
                    }
                }
                Request::PlayRecording(viewer, path) => self.play_recording(viewer, &path),
                Request::Open(AppKind::Video, Some(path)) => {
                    let order = self.focused
                        .map(|w| self.library_queue(w, &path))
                        .unwrap_or_default();
                    let target = self.present_library_file(&path)
                        .unwrap_or_else(|| self.open(AppKind::Video, Some(&path)));
                    self.attach_queue(target, &path, order);
                }
                Request::Open(AppKind::Photos, arg) => self.player_library(arg.as_deref()),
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
                        term.sync_principal(&self.ui);
                        term.submit(&line, self.sys.as_mut(), &mut self.settings, &mut self.requests, Some(&self.ui.app_icons));
                    }
                }
                Request::CloseSelf => {
                    if let Some(f) = self.focused {
                        self.close(f);
                    }
                }
                Request::CloseWindow(id) => self.close(id),
                Request::ShellDesign(action) => self.shell_design(action),
                Request::AppDesign(kind, action) => self.app_design(kind, action),
                Request::SettingsDesign(action) => self.settings_design(action),
                Request::Saved(path) => self.reload_saved(&path),
                Request::ViewDesign { edit } => self.design_action(edit),
                Request::InstallIcon(path) => {
                    let l=self.settings.language;
                    match self.ui.app_icons.import(self.sys.as_mut(), &path) {
                        Ok(name)=>self.notify(Notice::new(l.text("Добавлено в коллекцию","Added to library"),&name,Status::Success)),
                        Err(e)=>self.notify(Notice::new(l.text("Значки","Icons"),&e,Status::Danger)),
                    }
                }
                Request::TagIcon(key,icon) => {
                    match crate::apps::explorer::tags::Tags::assign(self.sys.as_mut(), &self.ui, &key,&icon) {
                        Ok(_)=>self.refresh_tags(),
                        Err(e)=>self.notify(Notice::new("Значки",&e,Status::Danger)),
                    }
                }
                Request::RefreshTags => self.refresh_tags(),
                Request::BrowserProfile{forgotten} => {
                    for w in &mut self.windows {
                        if let App::Browser(b)=&mut w.app {b.sync_profile(self.sys.as_mut(),forgotten);}
                    }
                }
                Request::Icon(app, path) => self.assign_icon(app.into(), &path),
                Request::FileIcon(kind, path) => self.assign_icon(crate::apps::icon_pack::Target::File(kind), &path),
                Request::Locale(args) => self.apply_locale_command(&args),
                Request::Layout(args) => self.apply_layout_command(&args),
                Request::Wallpaper(path) => {
                    if let Err(error) = self.choose_background(&path) {
                        self.background_error(&error);
                    }
                }
                Request::Center(Some(controls)) => self.show_center(controls),
                Request::Center(None) => self.center_open = false,
                Request::CenterLayout(owner, args) => self.center_command(owner, &args),
                Request::Module(owner,line) => self.module_command(owner,&line),
                Request::Developer(owner,line) => self.developer_command(owner,&line),
                Request::Devices(owner,line) => self.device_command(owner,&line),
                Request::Nearby(path) => self.show_sharing(path),
                Request::ShareWithApp(path) => self.show_app_share(path),
                Request::ShareText(text) => self.show_text_share(text),
                Request::Mobile(action) => {
                    if !self.mobile_action(action) {
                        let l = self.settings.language;
                        self.notify(Notice::new(
                            l.text("Устройство занято", "Device busy"),
                            l.text("Проверьте состояние сотовой связи", "Check the cellular connection"),
                            Status::Warning,
                        ));
                    }
                },
                Request::ClearRecents => self.clear_recents(),
                Request::Display(owner,args) => self.display_command(owner,&args),
                Request::DisplayScale(n) => self.preview_scale(n),
                Request::RefreshPackages => self.refresh_packages(),
                Request::Installing(owner, name) => self.track_install(owner, name),
                Request::Play(source, path) => self.play(source, path),
                Request::VideoAudio { owner, track } => {
                    let web = track.as_ref().is_some_and(|t| t.from_browser());
                    if self.settings.mixer.pcm && self.windows.iter().any(|w| {
                        let visible=!w.minimized &&
                            ((self.phone.is_none() && self.ui.fullscreen.is_none()) || self.focused == Some(w.id));
                        !w.closing && win_key(w.id, 0) == owner && match (&w.app, web) {
                                (App::Browser(browser), true) => visible || track.as_ref().is_some_and(|source|
                                    browser.picture_sound(owner, source)),
                                (App::Video(video), false) => visible && !video.standalone(),
                                _ => false,
                            }
                    }) {
                        self.audio.video(owner, track);
                    } else if let Some(track) = track {
                        track.disconnect();
                    }
                }
                Request::CancelInstall(owner) => {
                    if let Some(job) = self.install.as_mut().filter(|job| job.owner == owner) {
                        job.cancel = true;
                    }
                }
                Request::Notify(n) => self.notify(n),
                Request::Moved(plan, status) => self.finish_move(plan, status),
            }
        }

        self.sync_video_visibility();

        // 7. Удаляем закрытые окна после анимации.
        let now = self.ui.now;
        let anims = &self.ui.anims;
        let mut gone = Vec::new();
        self.windows.retain(|w| {
            let saving = w.app.photos().is_some_and(|p| p.saving());
            let keep = saving || !(w.closing && anims.finished(win_key(w.id, 1), now));
            if !keep {
                if w.owner.is_none() && matches!(w.app, App::Terminal(_)) {
                    self.sys.terminal_window(w.id, false);
                }
                gone.push(w.id);
            }
            keep
        });
        for g in gone {
            for k in 1..6 {
                self.ui.anims.remove(win_key(g, k));
            }
        }

        self.root_badge();
        self.finish_surface(draw_cursor)
    }

    fn paint_wallpaper(&mut self, input: &FrameInput) {
        let screen = self.ui.screen();
        // 1. Обои — статичный кэшируемый пакет.
        // Rebuild a procedural background at most once per theme change.
        let theme = tokens::Theme::for_mode(self.settings.mode);
        let mut current = self.committed_wallpaper();
        let bitmap = if core::mem::take(&mut self.defer_wallpaper) {
            self.bitmap_wallpaper.select(&mut current)
        } else {
            self.bitmap_wallpaper.select(&mut self.settings.wallpaper)
        };
        let current = self.committed_wallpaper();
        let key = wallpaper::cache_key(&theme, current, input.width, input.height, self.settings.look.noise);
        let (key, bitmap) = match self.custom.as_ref().filter(|_| self.settings.custom_wallpaper) {
            Some(custom) => (custom.key ^ input.width.rotate_left(9) ^ input.height.rotate_left(19), Some(custom.image.clone())),
            None => (key, bitmap),
        };
        let fresh = self.wallpaper_transition.is_none();
        let (last, since, duration) = self.wallpaper_transition.get_or_insert((key, f64::NEG_INFINITY, 0.));
        if *last != key {
            *last = key;
            *since = input.time;
            *duration = self.skin.style.wall_duration * self.settings.look.motion_factor();
        }
        let phase = if self.settings.look.animations && *duration > 0. {
            ((input.time - *since) as f32 / *duration).clamp(0., 1.)
        } else {
            *since = f64::NEG_INFINITY;
            1.
        };
        let amount = if phase < 1. {
            self.ui.anims.mark_active();
            Some((phase * phase * (3. - 2. * phase) * 256. + 0.5) as u16)
        } else {
            *since = f64::NEG_INFINITY;
            None
        };
        self.ui.p.background_motion(fresh, amount);
        self.ui.p.begin_cached(key);
        if let Some(image) = bitmap {
            self.ui.p.bitmap_background(image);
        } else {
            wallpaper::draw(&mut self.ui.p, &theme, current, screen, self.settings.look.noise);
        }
        self.ui.p.end_cached();
    }

    fn finish_surface(&mut self, draw_cursor: bool) -> &Frame {
        let screen = self.ui.screen();
        let target = f32::from(self.effective_warmth()) / 100.;
        let warmth = self.ui.anim(id("night-light"), target, motion::SLOW, Ease::Soft);
        if warmth > 0.001 {
            self.ui.p.rect(screen, 0., Paint::Solid(Color::rgb_hex(0xff8a30).with_alpha(warmth * 0.28)));
        }

        let cap = self.phone_brightness_cap();
        let dim = (100 - self.ui.sensors.effective(self.settings.brightness).min(cap)) as f32 * 0.0078;
        let dim = self.ui.anim(id("screen-dim"), dim, motion::FAST, Ease::Out);
        if dim > 0.0005 {
            self.ui.p.rect(screen, 0., Paint::Solid(Color::BLACK.with_alpha(dim)));
        }

        // 8. Курсор — последним, поверх всего.
        let blanked = self.sensor_overlay(screen);
        if draw_cursor && !blanked {
            let first = self.ui.p.instance_count();
            if self.phone.is_some() { self.phone_pointer(); } else { chrome::cursor(self); }
            self.ui.p.cursor_from(first);
        }
        self.ui.end();
        let f = self.ui.p.end_frame();
        self.stats.instances = f.instances.len();
        self.stats.batches = f.batches.iter().filter(|b| b.capture != 0).count();
        self.ui.p.frame()
    }

    fn assign_icon(&mut self, target: crate::apps::icon_pack::Target, path: &str) {
        let l = self.settings.language;
        match self.ui.app_icons.install(self.sys.as_mut(), target, path) {
            Ok(()) => {
                let message = if path == "default" {
                    l.text("Значок сброшен", "Icon restored")
                } else {
                    if matches!(target, crate::apps::icon_pack::Target::App(_)) {
                        self.settings.look.icon_style = 2;
                    }
                    l.text("Значок установлен", "Icon installed")
                };
                self.notify(Notice::new(message, target.title(l), Status::Success));
            }
            Err(error) => self.notify(Notice::new(l.text("Значки", "Icons"), &error, Status::Danger)),
        }
    }

    fn apply_layout_command(&mut self, args: &str) {
        use crate::input::layout_shortcut::KeyboardLayout;
        let title = self.settings.language.text("Раскладка", "Keyboard layout");
        match self.session_keyboard_layout.command(args, self.sys.as_mut()) {
            Ok(Some(path)) => {
                self.open(AppKind::Editor, Some(&path));
            }
            Ok(None) => {
                let mut parts = args.split_whitespace();
                match (parts.next(), parts.next()) {
                    (Some("use"), Some("en")) => self.settings.keyboard_layout = KeyboardLayout::English,
                    (Some("use"), Some("ru")) => self.settings.keyboard_layout = KeyboardLayout::Russian,
                    _ => {}
                }
                let current = self.session_keyboard_layout.active()
                    .map_or(self.settings.keyboard_layout.label(), |layout| layout.label());
                self.notify(Notice::new(title, current, Status::Success));
            }
            Err(error) => self.notify(Notice::new(title, &error, Status::Danger)),
        }
    }

    fn refresh_tags(&mut self) {
        for window in &mut self.windows {
            if let App::Files(files)=&mut window.app {files.refresh_tags(self.sys.as_mut());}
        }
    }

    fn deliver_menu_key(&mut self) {
        let Some((wid, ch)) = self.menu_key.take() else {return};
        let Some(i) = self.focused_index() else {return};
        let win = &self.windows[i];
        if win.id != wid || win.minimized || win.closing || self.ui.popup.is_some()
            || self.ui.keys_taken || self.launcher.open || self.center_open
            || !win.app.edit_keys().contains(&ch) {return;}
        if !self.ui.input.text.is_empty() || self.ui.input.keys.iter().any(|k|k.down) {
            self.menu_key = Some((wid,ch));
            self.ui.anims.mark_active();
            return;
        }
        let mods=crate::input::Modifiers {
            ctrl:true,
            shift:ch=='c' && matches!(win.app,App::Terminal(_)),
            ..Default::default()
        };
        self.ui.input.mods=mods;
        self.ui.input.keys.push(crate::input::KeyEvent {key:Key::Char(ch),mods,down:true});
    }

    fn global_shortcuts(&mut self) {
        if !self.ui.input.keys.iter().any(|key|key.down) {return;}
        // A focus change must not replay the same shortcut on the newly
        // focused app (e.g. Ctrl+W used to close two windows at once).
        let mut keys = core::mem::take(&mut self.ui.input.keys);
        let mut focus_changed = false;
        keys.retain(|k| {
            if !k.down {
                return true;
            }
            let before = self.focused;
            let tabbed_app = self.windows.iter().any(|w| {
                Some(w.id) == self.focused && (matches!(w.app, App::Editor(_) | App::Terminal(_))
                    || matches!(&w.app, App::Browser(b) if b.multiple_tabs()))
            });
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
                    } else if self.ui.fullscreen.take().is_some(){
                        self.ui.anims.mark_active();
                    } else {
                        return true;
                    }
                }
                Key::Char('t') if k.mods.ctrl && k.mods.alt => {
                    let cwd = self.focused
                        .and_then(|id| self.windows.iter().find(|w| w.id == id && !w.closing && !w.minimized))
                        .and_then(|w| match &w.app {
                            App::Files(files) => Some(files.path.clone()),
                            App::Terminal(t) => Some(t.directory().into()),
                            App::Editor(editor) => editor.path.as_deref().map(crate::system::parent_path),
                            _ => None,
                        });
                    self.open(AppKind::Terminal, cwd.as_deref());
                }
                Key::F(4) if k.mods.alt && !k.mods.ctrl && !k.mods.logo => {
                    if let Some(f) = self.focused {
                        self.close(f);
                    }
                }
                Key::Char('w') if k.mods.ctrl && !tabbed_app => {
                    if let Some(f) = self.focused {
                        self.close(f);
                    }
                }
                Key::Char('n') if k.mods.ctrl && k.mods.shift
                    && !self.windows.iter().any(|w| self.focused==Some(w.id) && matches!(w.app,App::Terminal(_))) => {
                    self.open(AppKind::Files, None);
                }
                Key::F(11) if k.mods.ctrl && !k.mods.logo && !k.mods.alt
                    && self.windows.iter().any(|w| self.focused == Some(w.id)
                        && matches!(&w.app, App::Browser(b) if b.stepping_calls())) => return true,
                Key::F(11) => {
                    if let Some(i)=self.focused_index(){
                        let w=&self.windows[i];
                        if self.phone.is_none() && (matches!(w.app, App::Video(_) | App::Photos(_))
                            || matches!(&w.app, App::Browser(app) if app.fullscreen_video()
                                && self.ui.fullscreen == Some(win_key(w.id,0)))) {
                            let owner=win_key(w.id,0);
                            self.ui.fullscreen=(self.ui.fullscreen!=Some(owner)).then_some(owner);
                            self.ui.anims.mark_active();
                        }else{
                            self.toggle_maximize(w.id);
                        }
                    }
                }
                Key::Tab if k.mods.alt || (k.mods.ctrl && !tabbed_app) => {
                    // Перебор окон: нижнее видимое окно поднимается наверх.
                    if let Some(w) = self.windows.iter().find(|w| !w.closing).map(|w| w.id) {
                        self.set_minimized(w, false);
                    }
                }
                _ => return true,
            }
            focus_changed |= self.focused != before;
            false
        });
        if focus_changed {
            // Text has no timestamps tying it to individual key presses.
            // Never replay a mixed batch (including paste) on the final
            // window, even if a second shortcut switched back to it.
            keys.clear();
            self.ui.input.text.clear();
        }
        self.ui.input.keys = keys;
    }

    /// Открывает/закрывает лаунчер.
    pub fn toggle_launcher(&mut self) {
        self.launcher.open = !self.launcher.open;
        self.center_open = false;
        if self.launcher.open {
            self.launcher_scroll = 0.;
            self.launcher.search = crate::ui::TextEdit::default();
            self.launcher.selected = 0;
            self.launcher.navigated = false;
            self.launcher.scroll = 0.;
            self.launcher.query.clear();
            self.ui.focus = Some(id("launcher-search"));
        }
    }

    fn panel_height(&self) -> f32 {
        if self.design.panel { self.design.panel_height } else { 0. }
    }

    /// Рабочая область без видимой верхней или нижней панели.
    pub fn work_area(&self) -> Rect {
        let s = self.ui.primary_screen();
        let panel = self.panel_height().min(s.h);
        Rect::new(s.x, s.y + if self.settings.bottom { 0. } else { panel }, s.w, s.h - panel)
    }

    /// The title layout decides who draws the controls. Pass the result to
    /// the bar rather than looking at maximized again after input handling.
    /// A title click can change that state during the very same frame.
    fn draw_windows(&mut self, fullscreen: Option<usize>) -> Option<u64> {
        let mut panel_window = None;
        let n = self.windows.len();
        let mut i = 0;
        while i < n.min(self.windows.len()) {
            if fullscreen == Some(i) { i += 1; continue; }
            let screen = self.ui.monitor_at(self.windows[i].rect.center());
            let wid = self.windows[i].id;
            let focused = self.focused == Some(wid) && !self.launcher.open;
            let layer = 100 + i as u32;
            self.draw_window(i, layer, focused, screen, &mut panel_window);
            i += 1;
        }
        panel_window
    }

    fn draw_window(&mut self, idx: usize, layer: u32, focused: bool, screen: Rect, panel_window: &mut Option<u64>) {
        let primary = screen == self.ui.primary_screen();
        let work = if primary { self.work_area() } else { screen };
        let wid = self.windows[idx].id;
        let own_frame = self.windows[idx].own_frame();
        let frame_bar = if own_frame { 0. } else { self.design.title_height };
        self.windows[idx].fit_media_once(frame_bar, self.ui.p.scale, work);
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
        if open_t <= 0.001 && self.windows[idx].closing { return; }
        if !self.ui.anims.finished(win_key(wid, 1), now) {
            self.ui.anims.mark_active();
        }
        let minimized = self.windows[idx].minimized;
        let min_t = self.ui.anim(win_key(wid, 3), if minimized { 1.0 } else { 0.0 }, self.design.window_minimize, Ease::Out);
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
        let skin = self.skin.style;
        let app=&self.windows[idx].app;
        let toolbar=app.title_bar_width()>0. || app.header_tabs(&self.ui,r.w).is_some()
            || matches!(app,App::Files(_) | App::Photos(_));
        // Only the primary display has a system bar. Opening the launcher
        // releases keyboard focus but must not move or duplicate the buttons.
        let (attached, bar_height) = if own_frame { (false, 0.) }
            else { self.design.header(maximized && primary, self.settings.bottom, toolbar) };
        if attached && self.focused == Some(wid) {
            *panel_window = Some(wid);
        }
        let radius=if self.design.workspace {self.design.window_radius}else{skin.window_radius};
        let rad = radius * (1.0 - max_t);
        let t = self.ui.theme;

        // Слой ввода: окно целиком + полоса для изменения размера.
        self.ui.layer(layer, if resizable { r.inset(-6.0) } else { r });

        // Анимации появления/закрытия/сворачивания: прозрачность и масштаб.
        let primary = self.ui.primary_screen();
        let dock_target = Vec2::new(primary.center().x, primary.bottom() - 30.0);
        let alpha = open_t * (1.0 - min_t);
        let k = (0.965 + 0.035 * open_t) * (1.0 - 0.75 * min_t);
        let offset = Vec2::new(0.0, 14.0 * (1.0 - open_t)).add(dock_target.sub(r.center()).scale(min_t * 0.9));
        self.ui.p.push_opacity(alpha);
        self.ui.p.push_transform(r.center(), k, offset);
        let dock_box = self.ui.p.map_rect(r);
        let dock_start = self.ui.p.instance_count();

        // Строка заголовка.
        let (bar, body) = r.split_top(bar_height);
        let kind = self.windows[idx].app.kind();
        let base = win_key(wid, 10);
        let gap = if skin.dots { 25. } else { 38. };
        let ctrl_w = if attached {8.} else {gap * self.skin.window.len() as f32 + 10.};
        let start = if skin.left { bar.x + ctrl_w } else { bar.x };
        let cx = if skin.left { bar.right() - 8. } else { bar.right() - ctrl_w };
        let mut tx = start + 16.;
        let focus = self.ui.anim(win_key(wid, 4), if focused { 1. } else { 0. }, motion::BASE, Ease::Soft);
        window_material::Frame {
            bounds: r,
            title: bar_height,
            tab_room: cx - tx,
            radius: rad,
            focus,
            maximized: max_t >= 0.999,
            grain: (self.design.workspace && self.ui.look.noise).then_some(self.design.window_grain),
        }.paint(&mut self.ui, &self.windows[idx].app, skin);
        if !own_frame && !attached && cx - tx > 90. && !(matches!(kind,AppKind::Terminal|AppKind::Browser) && self.windows[idx].app.header_tabs(&self.ui,cx-tx).is_some()) {
            let slot = Rect::new(tx, bar.center().y - 10., 20., 20.);
            if let Some(art) = &self.windows[idx].icon {
                crate::apps::icon_pack::custom(&mut self.ui,slot,art.0.clone());
            } else if !crate::apps::icon_pack::paint(&mut self.ui,kind,slot,kind.glyph()) {
                self.ui.icon(kind.glyph(),slot,t.ink_muted);
            }
            tx += 29.;
        }
        let tabs = self.windows[idx].app.header_tabs(&self.ui,cx-tx);
        let tw = if own_frame || attached || tabs.is_some() { 0. } else {
            let title = self.ui.locale.window(&self.windows[idx].app, self.settings.language);
            let title_color = t.ink_muted.mix(t.ink, focus);
            let limit = (cx - tx - 10.).max(0.).min(bar.w * 0.4);
            let title = self.ui.p.ellipsize(&text::TITLE_SM, &title, limit);
            let tw = self.ui.p.measure(&text::TITLE_SM, &title);
            self.ui.p.text_in(Rect::new(tx, bar.y, tw + 4., bar.h), &text::TITLE_SM, &title, title_color, 0.0);
            tw
        };

        // Maximized workspace controls live on the panel.
        if !attached && !own_frame {
            let x = if skin.left { bar.x + 10. } else { cx };
            if let Some(action) = window_controls::group(&mut self.ui, self.design.controls, base, &self.skin.window,
                Rect::new(x, bar.center().y - 15., gap, 30.), skin.dots, maximized) {
                match action {
                    0 => self.set_minimized(wid, true),
                    1 => self.toggle_maximize(wid),
                    _ => self.close(wid),
                }
            }
        }

        // Содержимое строки заголовка от приложения (адресная строка).
        let extra_w = match kind {
            AppKind::Files => self.ui.views.files.bar,
            AppKind::Photos if self.windows[idx].app.photos().is_some_and(|p| !p.in_library()) => self.ui.views.photos.bar,
            _ => self.windows[idx].app.title_bar_width(),
        };
        let extra = if bar_height==0. {None} else if let Some(width) = tabs {
            Some(Rect::new(tx,bar.y+7.,width,bar.h-7.))
        } else if extra_w > 0.0 {
            let x0 = tx + tw + 20.0;
            let w = if kind == AppKind::Files && self.ui.views.files.compact(body.w, self.ui.touch) {
                // Leave the drag area intact. Files draws its compact row below the title.
                0.
            } else { math::min(extra_w, cx - 12.0 - x0) };
            Some(Rect::new(x0, bar.y + 6.0, math::max(0.0, w), bar.h - 12.0))
        } else {
            None
        };

        // Перетаскивание за заголовок (двойной клик — развернуть).
        let drag_right = extra.filter(|r| r.w > 0.0).map_or(cx - 4.0, |r| r.x);
        // The gap beyond a short tab strip remains a drag/double-click target.
        let drag_area = if let Some(r)=extra.filter(|r| r.w>0. && self.ui.mouse.x>=r.right()){
            Rect::new(r.right(),bar.y,(cx-r.right()-4.).max(0.),bar.h)
        } else {Rect::new(start, bar.y, (drag_right - start).max(0.0), bar.h)};
        let drag_area = if own_frame { self.windows[idx].drag_strip(body, self.ui.p.scale) } else { drag_area };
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
                    let [min_w, min_h, max_w, max_h] = w.size_range(self.ui.p.scale, bar_height, work);
                    if !matches!(n, 7 | 9) {
                        let from_left = matches!(n, 8 | 10 | 12);
                        w.rect.w = (old.w + if from_left { -rr.drag.x } else { rr.drag.x }).clamp(min_w, max_w);
                        if from_left { w.rect.x = old.right() - w.rect.w; }
                    }
                    if !matches!(n, 6 | 8) {
                        let from_top = matches!(n, 9..=11);
                        w.rect.h = (old.h + if from_top { -rr.drag.y } else { rr.drag.y }).clamp(min_h, max_h);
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
        let first = requests.len();
        {
            let Desktop { ui, sys, settings, stats, windows, .. } = self;
            // Background controls can be visible during a focus change, a
            // minimize animation, or a modal layer. Never feed them text.
            let active = focused && self_focus_ok(windows, idx);
            let settled = if maximized { max_t >= 0.999 } else { max_t <= 0.001 };
            windows[idx].configure_client(ui, body, active, settled);
            let keys_taken = ui.keys_taken;
            ui.keys_taken |= !active;
            let mut cx = AppCx {
                ui,
                sys: sys.as_mut(),
                settings,
                stats,
                requests: &mut requests,
                focused: active,
                wid: win_key(wid, 0),
            };
            if let Some(e) = extra {
                windows[idx].app.title_bar(&mut cx, e);
            }
            windows[idx].app.ui(&mut cx, body);
            ui.window_glass = false;
            if !active {
                ui.keys_taken = keys_taken;
            }
        }
        scope_window_requests(&mut requests[first..], &self.windows[idx]);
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
        self.set_active_window(Some(id));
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
            "previews" => {
                match (arg, parts.next()) {
                    ("hide", None) => settings.redact = true,
                    ("show", None) => settings.redact = false,
                    ("", None) => {}
                    _ => return Some(alloc::vec![String::from("previews [show|hide]")]),
                }
                format!("previews {}", if settings.redact { "hide" } else { "show" })
            }
            "panel" if matches!(arg, "bottom" | "dock") => { settings.bottom = arg == "bottom"; format!("panel {arg}") }
            "volume" => {
                if let Some(percent @ 0..=100) = arg.parse::<u8>().ok().filter(|_| parts.next().is_none()) {
                    settings.volume = f32::from(percent) / 100.;
                } else if !arg.is_empty() {
                    return Some(alloc::vec![String::from("volume [0..100]")]);
                }
                format!("volume {:.0}%", settings.volume * 100.)
            }
            "icons" if matches!(arg, "mono" | "color" | "tinted") => {
                if let (Some(style), None) = (IconStyle::parse(arg), parts.next()) {
                    settings.icon_style = style;
                }
                format!("icons {}",settings.icon_style.key())
            }
            "icons" => {
                let Some(value) = crate::apps::icon_pack::command(&mut settings.look, arg, parts) else {
                    return Some(alloc::vec![
                        "icons auto|light|dark|custom · icons clear|accent [auto|light|dark] · icons size 75..115 · icons labels on|off".into()
                    ]);
                };
                value
            }
            "dock" => {
                match arg {
                    "auto" | "always" => settings.auto_hide = arg == "auto",
                    "zoom" | "fixed" => settings.magnify = arg == "zoom",
                    _ => if let Ok(n @ 32..=64) = arg.parse() { settings.dock_size = n; },
                }
                format!("dock {}px · auto={} zoom={}", settings.dock_size, settings.auto_hide, settings.magnify)
            }
            "glass" => {
                if !arg.is_empty() {
                    let Some(n) = arg.parse::<u8>().ok().filter(|&n| n <= 100 && parts.next().is_none()) else {
                        return Some(alloc::vec!["glass [0..100]".into()]);
                    };
                    settings.look.glass = n;
                }
                format!("glass {}%", settings.look.glass)
            }
            "brightness" => {
                if !arg.is_empty() {
                    let Some(n) = arg.parse::<u8>().ok().filter(|&n| n <= 100 && parts.next().is_none()) else {
                        return Some(alloc::vec!["brightness [0..100]".into()]);
                    };
                    settings.brightness = n;
                }
                format!("brightness {}%", settings.brightness)
            }
            "night" => timezone::night_command(settings, arg, parts),
            "rate" => {
                if let Ok(v @ (30 | 60 | 90 | 120)) = arg.parse() { settings.animation_hz = v; }
                format!("{} Hz", settings.animation_hz)
            }
            "dnd" => {
                if matches!(arg, "on" | "off") { settings.dnd = arg == "on"; }
                format!("dnd {}", settings.dnd)
            }
            "alerts" => {
                let Some(i) = ["files", "terminal", "editor", "browser", "video"].iter().position(|key| *key == arg) else {
                    return Some(alloc::vec!["alerts files|terminal|editor|browser|video [on|off]".into()]);
                };
                let bit = 1 << i;
                match (parts.next(), parts.next()) {
                    (Some("on"), None) => settings.quiet_apps &= !bit,
                    (Some("off"), None) => settings.quiet_apps |= bit,
                    (None, None) => {}
                    _ => return Some(alloc::vec!["alerts <app> [on|off]".into()]),
                }
                format!("alerts {arg} {}", if settings.quiet_apps & bit == 0 {"on"} else {"off"})
            }
            "launcher" if matches!(arg, "list" | "grid") => { settings.list_launcher = arg == "list"; format!("launcher {arg}") }
            "mixer" => {
                let value = parts.next().unwrap_or("");
                if parts.next().is_some() { return Some(alloc::vec!["mixer <app> <value>".into()]); }
                sound::command(settings, arg, value)
            }
            "sound" => { settings.sounds = arg != "off"; format!("sound {arg}") }
            "timezone" => timezone::zone_command(settings, arg, parts.next().is_some()),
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
            "wallpaper" if arg.starts_with('/') => return None,
            "wallpaper" => {
                settings.custom_wallpaper = false;
                settings.wallpaper = Wallpaper::from_key(arg).unwrap_or_else(|| {
                    Wallpaper::from_index(arg.parse::<usize>().ok().unwrap_or(
                        (settings.wallpaper.index() + 1) % Wallpaper::ALL.len()))
                });
                format!("обои: {}", settings.wallpaper.title())
            }
            "accent" => {
                let usage = "accent 0..6 | accent hue 0..360 0..100";
                if arg == "hue" {
                    let (Some(hue @ 0..=360), Some(saturation @ 0..=100), None) = (
                        parts.next().and_then(|s| s.parse::<u16>().ok()),
                        parts.next().and_then(|s| s.parse::<u8>().ok()),
                        parts.next(),
                    ) else { return Some(alloc::vec![usage.into()]); };
                    settings.accent = AccentChoice::Spectrum { hue, saturation };
                    format!("accent {hue}° {saturation}%")
                } else {
                    let index = if arg.is_empty() {
                        (settings.accent.index() + 1) % AccentChoice::ALL.len()
                    } else {
                        let Some(i) = arg.parse().ok().filter(|i: &usize| *i < AccentChoice::ALL.len() && parts.next().is_none())
                        else { return Some(alloc::vec![usage.into()]); };
                        i
                    };
                    settings.accent = AccentChoice::from_index(index);
                    format!("accent {index}")
                }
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
                if v.is_finite() { settings.look.blur = math::clamp(v, 0.0, 1.5); }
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

// A delayed save reply can be handled in a background window. Preserve the
// requesting window even if another request changes focus before dispatch.
fn scope_window_requests(requests: &mut [Request], window: &Window) {
    for request in requests {
        match request {
            Request::CloseSelf => *request = Request::CloseWindow(window.id),
            Request::Notify(notice) => notice.sender = Some(window.app.kind()),
            _ => {}
        }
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
    fn desktop_layout_requests_open_editor_switch_and_keep_the_last_valid_mapping() {
        use crate::input::layout_shortcut::KeyboardLayout;
        let mut desktop = Desktop::new(crate::system::DemoSystem::boxed());
        for (index, command) in ["new custom", "load custom", "load missing", "use ru", "use custom", "use en"]
            .into_iter().enumerate()
        {
            desktop.requests.push(Request::Layout(command.into()));
            desktop.frame(&FrameInput { width: 1280, height: 800, scale: 1., time: index as f64 + 1., ..Default::default() });
            assert_eq!(desktop.windows.len(), 1);
            assert_eq!(desktop.windows[0].app.session_arg().as_deref(), Some("/home/user/Layouts/custom.orblayout"));
            let active = desktop.session_keyboard_layout.active().map(|layout| layout.id());
            match index {
                0 => assert_eq!(active, None),
                1 | 2 | 4 => assert_eq!(active, Some("custom")),
                _ => {
                    assert_eq!(active, None);
                    assert_eq!(desktop.settings.keyboard_layout, if index == 3 { KeyboardLayout::Russian } else { KeyboardLayout::English });
                }
            }
        }
    }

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
    fn real_desktop_double_press_opens_folder_and_document_once() {
        let sys = crate::system::ShellPort::demo("x86_64", "GOP");
        #[cfg(feature = "test-kit")]
        let mut sys = sys;
        #[cfg(feature = "test-kit")]
        let (folder, document) = {
            super::resources::samples::install(&mut sys.fs).unwrap();
            ("/home/user/Lab", "/home/user/Рабочий стол/Старт.md")
        };
        #[cfg(not(feature = "test-kit"))]
        let (folder, document) = ("/home/user/Проекты", "/home/user/readme.md");
        let mut desktop = Desktop::new(alloc::boxed::Box::new(sys));
        desktop.settings.look.animations = false;
        let mut frame = FrameInput {
            width: 1280, height: 800, scale: 1., time: 1., ..Default::default()
        };
        desktop.frame(&frame);
        let (rows, _) = desktop.grid();
        for (start, path) in [(2., folder), (4., document)] {
            let slot = desktop.icon_positions[path];
            frame.mouse = Some(desktop.icon_rect(slot, rows).center());
            for (i, state) in [0, 1, 0, 1, 0].into_iter().enumerate() {
                frame.time = start + i as f64 * 0.09;
                frame.buttons = crate::input::MouseButtons(state);
                desktop.frame(&frame);
            }
        }
        assert_eq!(desktop.windows.len(), 2);
        assert_eq!(desktop.windows[0].app.kind(), AppKind::Files);
        assert_eq!(desktop.windows[1].app.session_arg().as_deref(), Some(document));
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
    fn repeated_save_renews_one_confirmation_without_hiding_errors_or_other_files() {
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        let make = |path: &str, status| Notice::new("Save", "Done", status)
            .with_file(path).from_app(AppKind::Editor).refreshable();
        d.notify(make("/a",Status::Success));
        let first=d.notices[0].id;
        d.ui.now=f64::from(motion::TOAST)+0.1;
        d.notify(make("/b",Status::Success));
        d.notify(make("/a",Status::Success));
        assert_eq!(d.toasts.len(),2);
        assert_eq!(d.notices[1].time,d.ui.now);
        assert_eq!(d.notices[1].id,first);
        assert!(d.ui.anims.finished(id2(id("toast"),first),d.ui.now));
        for _ in 0..2 {d.notify(make("/a",Status::Danger));}
        assert_eq!(d.notices.len(),4);
        d.ui.now+=1.51;
        d.notify(make("/a",Status::Success));
        assert_eq!(d.notices.len(),5);
        assert!(!d.toasts.contains(&first));
        let latest=d.notices[0].id;
        d.dismiss_toast(latest);
        d.notify(make("/a",Status::Success));
        assert_ne!(d.notices[0].id,latest);
    }

    #[test]
    fn first_native_window_frame_honors_opacity_and_reverses_without_a_jump() {
        let mut desktop = Desktop::new(crate::system::DemoSystem::boxed());
        desktop.ui.anims.set_speed(1.);
        let id = desktop.open_native_view("wayland", true);
        let key = win_key(id, 1);
        let now = desktop.ui.now;
        assert_eq!(desktop.ui.anims.get(key, now), Some(desktop.design.window_initial));
        desktop.ui.now += 0.025;
        let mid = desktop.ui.anims.get(key, desktop.ui.now).unwrap();
        assert!(mid > desktop.design.window_initial && mid < 1.);
        desktop.close(id);
        assert_eq!(desktop.ui.anims.get(key, desktop.ui.now), Some(mid));
        assert_eq!(desktop.ui.anims.get(key, desktop.ui.now + 0.136), Some(0.));
        desktop.design.window_initial = 1.;
        let id = desktop.open_native_view("office", true);
        assert!(desktop.ui.anims.finished(win_key(id, 1), desktop.ui.now));
        desktop.design.window_initial = 0.2;
        desktop.ui.anims.set_speed(0.);
        let id = desktop.open_native_view("wayland", true);
        assert_eq!(desktop.ui.anims.get(win_key(id, 1), desktop.ui.now), Some(1.));
    }

    #[test]
    fn motion_restored_before_first_window_opens() {
        use crate::ui::MotionPace;
        for (pace, enabled) in [(MotionPace::Fast, true), (MotionPace::Calm, true), (MotionPace::Calm, false)] {
            let mut original = Desktop::new(crate::system::DemoSystem::boxed());
            original.settings.look.motion_pace = pace;
            original.settings.look.animations = enabled;
            original.open(AppKind::Editor, None);
            let mut restored = Desktop::new(crate::system::DemoSystem::boxed());
            restored.ui.anims.set_speed(if enabled { 0. } else { 1. });
            restored.restore_session(&original.save_session());
            let key = win_key(restored.windows[0].id, 1);
            let duration = f64::from(original.settings.look.motion_factor() * restored.design.window_open);
            let now = restored.ui.now;
            if enabled {
                assert!(!restored.ui.anims.finished(key, now + 0.95 * duration));
            }
            assert!(restored.ui.anims.finished(key, now + 1.05 * duration));
        }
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
    fn quiet_application_notices_keep_actions_without_muting_the_system() {
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        Desktop::shell_command(&mut d.settings, "alerts browser off");
        assert_eq!(d.settings.quiet_apps,1 << (sound::Source::Browser as u8 - 1));
        d.notify(Notice::new("saved","doc",Status::Success).with_file("/home/user/doc").from_app(AppKind::Browser));
        assert!(d.toasts.is_empty());
        assert_eq!(d.notices[0].file.as_deref(),Some("/home/user/doc"));
        d.notify(Notice::new("system","message",Status::Info));
        assert_eq!(d.toasts.len(),1);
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
    fn typing_after_a_terminal_shortcut_leaves_background_city_search_alone() {
        use crate::input::{KeyEvent, Modifiers};
        let mut desktop = Desktop::new(crate::system::DemoSystem::boxed());
        desktop.settings.look.animations = false;
        let settings = desktop.open(AppKind::Settings, Some("language"));
        let mut frame = FrameInput { width: 1280, height: 800, scale: 1., time: 1., ..Default::default() };
        desktop.frame(&frame);
        let field = id2(win_key(settings, 0), id("city-name"));
        desktop.ui.focus = Some(field);
        let mods = Modifiers { ctrl: true, alt: true, ..Default::default() };
        frame.keys.push(KeyEvent { key: Key::Char('t'), down: true, mods });
        frame.time += 1.;
        desktop.frame(&frame);
        let term = desktop.focused.unwrap();
        assert_ne!(term, settings);
        assert_eq!(desktop.ui.focus, None);
        // Even a stale field id in an obscured window must be unable to
        // consume text intended for the terminal.
        desktop.ui.focus = Some(field);
        frame.keys.clear();
        frame.text = "night 21".into();
        frame.time += 1.;
        desktop.frame(&frame);
        frame.text.clear();
        frame.keys.push(KeyEvent { key: Key::Enter, down: true, mods: Modifiers::default() });
        frame.time += 1.;
        desktop.frame(&frame);
        assert_eq!(desktop.settings.warmth, 21);
        assert!(desktop.ui.popup.is_none());
        frame.keys[0] = KeyEvent { key: Key::F(4), down: true, mods: Modifiers { alt: true, ..Default::default() } };
        frame.time += 1.;
        desktop.frame(&frame);
        assert_eq!(desktop.focused, Some(settings));
        assert_eq!(desktop.ui.focus, None);
        desktop.focus_pending(settings);
        desktop.ui.focus = Some(field);
        frame.time += 1.;
        frame.keys.clear();
        desktop.frame(&frame);
        assert_eq!(desktop.ui.focus, Some(field));
        desktop.set_minimized(settings, true);
        assert_eq!(desktop.ui.focus, None);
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
