//! Базовые приложения Orbita OS и общий контекст для них.
//!
//! | Приложение | Модуль | Что умеет |
//! |---|---|---|
//! | Терминал | [`terminal`] | настоящий shell ОС, история, цвета, прокрутка |
//! | Проводник | [`explorer`] | навигация, плитки/список, сведения, удаление, новая папка |
//! | Настройки | [`settings`] | тема, акцент, обои, блюр, шум, анимации, курсор, FPS |
//! | Монитор | [`monitor`] | график FPS, время кадра, GPU, память |
//! | Редактор | [`editor`] | многострочное редактирование, сохранение `Ctrl+S` |
//! | Orbita | [`about`] | сведения о системе |

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

use crate::color::Color;
use crate::geom::{Rect, Vec2};
use crate::gfx::{Paint, Shadow};
use crate::icons::Icon;
use crate::shell::{Notice, Settings, Stats};
use crate::system::SystemPort;
use crate::ui::Ui;

mod literal;
pub mod about;
pub mod browser;
pub(crate) mod icon_pack;
pub mod calculator;
pub mod editor;
pub mod explorer;
mod layout;
pub mod monitor;
pub mod native;
pub mod settings;
pub mod terminal;
pub mod video;
pub mod photos;
pub mod packages;

/// Вид приложения.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppKind {
    /// «Orbita» — сведения о системе (иконка лаунчера).
    About,
    /// Проводник.
    Files,
    /// Терминал.
    Terminal,
    /// Редактор текста.
    Editor,
    /// Монитор производительности.
    Monitor,
    /// Настройки.
    Settings,
    /// Оконный калькулятор.
    Calculator,
    /// Local text and HTML documents, and plain HTTP.
    Browser,
    /// Native MJPEG AVI player.
    Video,
    /// Manage and inspect native bundles.
    Packages,
    /// Album, full-size still images and slideshows.
    Photos,
    /// A live view supplied by a native process.
    Native,
}

impl AppKind {
    /// Все приложения для поиска и восстановления сессии.
    pub const ALL: [AppKind; 11] =
        [AppKind::About, AppKind::Files, AppKind::Terminal, AppKind::Editor, AppKind::Monitor, AppKind::Settings, AppKind::Calculator, AppKind::Browser, AppKind::Video, AppKind::Packages, AppKind::Photos];

    /// Постоянные кнопки дока в их обычном порядке.
    pub const DOCK: [AppKind; 8] =
        [AppKind::About, AppKind::Files, AppKind::Browser, AppKind::Terminal, AppKind::Editor, AppKind::Monitor, AppKind::Packages, AppKind::Settings];

    /// Название (существительное, как требует дизайн-система).
    ///
    /// ```
    /// assert_eq!(orbita_ui::apps::AppKind::Files.title(), "Проводник");
    /// ```
    pub fn title(self) -> &'static str {
        match self {
            AppKind::About => "Orbita",
            AppKind::Files => "Проводник",
            AppKind::Terminal => "Терминал",
            AppKind::Editor => "Редактор",
            AppKind::Monitor => "Монитор",
            AppKind::Settings => "Настройки",
            AppKind::Calculator => "Калькулятор",
            AppKind::Browser => "Браузер",
            AppKind::Video => "Видео",
            AppKind::Photos => "Фото",
            AppKind::Packages => "Приложения",
            AppKind::Native => "Приложение",
        }
    }

    /// Shell caption for a built-in application in the selected language.
    pub fn title_in(self, language: orbita_abi::appearance::Language) -> &'static str {
        use orbita_abi::appearance::Language;
        if language == Language::Russian { return self.title(); }
        match self {
            Self::About => "Orbita",
            Self::Files => "Files",
            Self::Terminal => "Terminal",
            Self::Editor => "Editor",
            Self::Monitor => "Monitor",
            Self::Settings => "Settings",
            Self::Calculator => "Calculator",
            Self::Browser => "Browser",
            Self::Video => "Video",
            Self::Photos => "Photos",
            Self::Packages => "Packages",
            Self::Native => "Application",
        }
    }

    /// Белый глиф на иконке.
    pub fn glyph(self) -> Icon {
        match self {
            AppKind::About => Icon::IOrbit,
            AppKind::Files => Icon::IFolder,
            AppKind::Terminal => Icon::ITerminal,
            AppKind::Editor => Icon::ICode,
            AppKind::Monitor => Icon::IDisplay,
            AppKind::Settings => Icon::ITune,
            AppKind::Calculator => Icon::IPlus,
            AppKind::Browser => Icon::IGlobe,
            AppKind::Video => Icon::IDisplay,
            AppKind::Photos => Icon::IImage,
            AppKind::Packages => Icon::IArchive,
            AppKind::Native => Icon::IOrbit,
        }
    }

    /// Строковый ключ (сессия, команды терминала).
    pub fn key(self) -> &'static str {
        match self {
            AppKind::About => "about",
            AppKind::Files => "files",
            AppKind::Terminal => "terminal",
            AppKind::Editor => "editor",
            AppKind::Monitor => "monitor",
            AppKind::Settings => "settings",
            AppKind::Calculator => "calculator",
            AppKind::Browser => "browser",
            AppKind::Video => "video",
            AppKind::Photos => "photos",
            AppKind::Packages => "packages",
            AppKind::Native => "native",
        }
    }

    /// Local file associations never execute code implicitly.
    pub fn document(path: &str) -> Self {
        if explorer::image_path(path) { return Self::Photos; }
        match path.rsplit_once('.').map(|(_,ext)| ext) {
            Some(ext) if ["orbpkg", "orbexec", "bin", "exe", "msi", "apk", "deb", "appimage"].iter()
                .any(|s| ext.eq_ignore_ascii_case(s)) => Self::Packages,
            Some(ext) if ext.eq_ignore_ascii_case("avi") => Self::Video,
            Some(ext) if ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm") => Self::Browser,
            _ => Self::Editor,
        }
    }

    /// Обратное к [`AppKind::key`] (+ русские синонимы).
    ///
    /// ```
    /// use orbita_ui::apps::AppKind;
    /// assert_eq!(AppKind::from_key("files"), Some(AppKind::Files));
    /// assert_eq!(AppKind::from_key("терминал"), Some(AppKind::Terminal));
    /// ```
    pub fn from_key(k: &str) -> Option<AppKind> {
        let k = k.trim();
        AppKind::ALL.iter().copied().find(|a| a.key() == k || a.title().to_lowercase() == k.to_lowercase())
    }

    /// Начальный размер окна.
    pub fn default_size(self) -> (f32, f32) {
        match self {
            AppKind::About => (520.0, 420.0),
            AppKind::Files => (860.0, 540.0),
            AppKind::Terminal => (760.0, 460.0),
            AppKind::Editor => (824.0, 564.0),
            AppKind::Monitor => (720.0, 520.0),
            AppKind::Settings => (900.0, 600.0),
            AppKind::Calculator => (384.0, 566.0),
            AppKind::Browser => (900., 620.),
            AppKind::Video => (800., 496.),
            AppKind::Photos => (892., 604.),
            AppKind::Packages => (640., 536.),
            AppKind::Native => (360.0, 420.0),
        }
    }
}

/// Рисует иконку приложения `ob-app`: скруглённый квадрат (30% радиуса)
/// с градиентом ambient-цветов, шумом и белым глифом.
///
/// Принимает: контекст, вид приложения, квадрат и признак «в доке»
/// (в доке радиус 14px, шум слабее, глиф 21px).
pub fn draw_app_icon(ui: &mut Ui, kind: AppKind, r: Rect, dock: bool) {
    let t = ui.theme;
    if icon_pack::paint(ui, kind, r, kind.glyph()) { return; }
    let rad = if dock { 14.0 * r.w / 44.0 } else { r.w * 0.3 };
    let paint = match kind {
        AppKind::About => Paint::Radial {
            cx: 0.3,
            cy: 0.2,
            rx: 0.8,
            ry: 0.8,
            c0: t.amb_cyan,
            c1: t.amb_blue,
            c2: t.accent_deep,
            mid: 0.55,
            end: 1.0,
        },
        AppKind::Files => Paint::linear(145.0, t.amb_cyan, t.amb_blue),
        AppKind::Terminal => Paint::linear(145.0, Color::rgb_hex(0x2a2d38), Color::rgb_hex(0x0d0e12)),
        AppKind::Editor => Paint::linear(145.0, t.amb_indigo, t.accent_deep),
        AppKind::Monitor => Paint::Linear { angle: 145.0, c0: t.amb_teal, c1: t.amb_blue, c2: t.accent_deep, mid: 0.7 },
        AppKind::Settings => Paint::linear(145.0, Color::rgb_hex(0x6b7385), Color::rgb_hex(0x2c303b)),
        AppKind::Packages => Paint::linear(145., t.amb_teal, t.accent_deep),
        AppKind::Video => Paint::linear(145., t.amb_rose, t.amb_indigo),
        AppKind::Photos => Paint::linear(145., t.amb_amber, t.amb_indigo),
        AppKind::Browser => Paint::linear(145., t.amb_teal, t.amb_indigo),
        AppKind::Native | AppKind::Calculator => Paint::linear(145.0, t.amb_amber, t.amb_rose),
    };
    let shadow = if dock {
        Shadow::new(0.0, 2.0, 8.0, 0.0, Color::hex(0x00000033))
    } else {
        Shadow::new(0.0, 4.0, 12.0, 0.0, Color::hex(0x00000040))
    };
    ui.p.shadow(r, rad, shadow);
    ui.p.rect(r, rad, paint);
    ui.p.noise(r, rad, if dock { 0.06 } else { 0.14 });
    let g = if dock { r.w * 21.0 / 44.0 } else { r.w * 0.5 };
    if kind == AppKind::About {
        // Логотип Orbita — ядро с орбитой (символ `logo`), белая версия.
        ui.icon_w(Icon::IOrbit, r.center_box(g, g), Color::WHITE, 1.9 / 1.75);
    } else {
        ui.icon_w(kind.glyph(), r.center_box(g, g), Color::WHITE, if dock { 1.9 / 1.75 } else { 2.0 / 1.75 });
    }
}

/// Explicit operations on the user's shell theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellDesign {
    /// Open editable copies of both documents.
    Edit,
    /// Apply both draft files together.
    Reload,
    /// Switch to the installed resources, keeping both drafts.
    Reset,
}

/// Запрос приложения к оболочке.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// Открыть приложение (с аргументом: путь, раздел настроек).
    Open(AppKind, Option<String>),
    /// Open a foreground terminal and execute an explicitly selected command.
    RunInTerminal {
        /// Absolute working directory of the new window.
        cwd: String,
        /// One command prepared by the requesting UI action.
        line: String,
    },
    /// Export or reload the layout of the frontmost native process window.
    ViewDesign { /// Open the exported HTML and CSS in the editor.
        edit: bool },
    /// Change the desktop and phone layout.
    ShellDesign(ShellDesign),
    /// Edit, reload or reset the settings navigation and appearance resources.
    SettingsDesign(ShellDesign),
    /// Edit the independent design resources for a registered built-in application.
    AppDesign(AppKind, ShellDesign),
    /// A successful local text editor save, never a network download.
    Saved(String),
    /// Set one application icon using an explicit local file.
    Icon(AppKind, String),
    /// Import a local PNG under its filename for application and tag menus.
    InstallIcon(String),
    /// Set the icon of a stable tag key from the stock set or the user's library.
    TagIcon(String, String),
    /// Invalidate cached tag sets in other file windows after a local update.
    RefreshTags,
    /// A browser preference changed in another window.
    BrowserProfile {
        /// Also clear per-tab navigation and reopen-closed lists.
        forgotten:bool
    },
    /// Load a bounded local picture as a wallpaper, preserving its EXIF orientation.
    Wallpaper(String),
    /// Manage keyboard mappings for this desktop session.
    Layout(String),
    /// Edit or switch a session translation catalog.
    Locale(String),
    /// Run a display command on behalf of a terminal window.
    Display(Option<u64>, String),
    /// Start a reversible logical scale preview in percent. Zero means automatic.
    DisplayScale(u8),
    /// A package was removed in another window.
    RefreshPackages,
    /// Track a cooperative package install for the initiating terminal.
    Installing(u64, String),
    /// Cancel the pending installation from its initiating terminal.
    CancelInstall(u64),
    /// Play a literal local WAV file, or stop playback on one desktop channel.
    Play(crate::shell::sound::Source, Option<String>),
    /// Start or stop the soundtrack of one video window.
    VideoAudio {
        /// Source window identity as supplied in AppCx.
        owner: u64,
        /// A positioned stream, or None to pause only this owner's playback.
        track: Option<video::AudioTrack>,
    },
    /// Закрыть текущее окно.
    CloseSelf,
    /// Показать уведомление.
    Notify(Notice),
}

/// Контекст, который оболочка передаёт приложению каждый кадр.
pub struct AppCx<'a> {
    /// UI-контекст (рисование, ввод, анимации).
    pub ui: &'a mut Ui,
    /// Порт системы.
    pub sys: &'a mut dyn SystemPort,
    /// Общие настройки (приложение «Настройки» их меняет).
    pub settings: &'a mut Settings,
    /// Статистика кадров.
    pub stats: &'a Stats,
    /// Запросы к оболочке, накопленные за кадр.
    pub requests: &'a mut Vec<Request>,
    /// Окно в фокусе (клавиатура принадлежит приложению).
    pub focused: bool,
    /// Идентификатор окна (база для id элементов).
    pub wid: u64,
}

impl AppCx<'_> {
    /// Показать уведомление.
    pub fn notify(&mut self, n: Notice) {
        self.requests.push(Request::Notify(n));
    }

    /// Идентификатор элемента внутри окна.
    pub fn id(&self, s: &str) -> u64 {
        crate::ui::id2(self.wid, crate::ui::id(s))
    }
}

/// Состояние открытого приложения.
pub enum App {
    /// Сведения о системе.
    About(about::AboutApp),
    /// Проводник.
    Files(explorer::ExplorerApp),
    /// Терминал.
    Terminal(terminal::TerminalApp),
    /// Редактор.
    Editor(editor::EditorApp),
    /// Монитор.
    Monitor(monitor::MonitorApp),
    /// Настройки.
    Settings(settings::SettingsApp),
    /// Оконный калькулятор.
    Calculator(calculator::CalculatorApp),
    /// Built-in browser window with an independent navigation history.
    Browser(browser::BrowserApp),
    /// Local motion JPEG player.
    Video(video::VideoApp),
    /// Local still image collection.
    Photos(photos::Photos),
    /// Package catalog and local installation review.
    Packages(packages::Packages),
    /// An external application window.
    Native(native::NativeView),
}

impl App {
    /// Создаёт приложение.
    ///
    /// Принимает: вид, необязательный аргумент (путь/раздел) и порт системы.
    pub fn new(kind: AppKind, arg: Option<&str>, sys: &mut dyn SystemPort) -> App {
        match kind {
            AppKind::About => App::About(about::AboutApp::new()),
            AppKind::Files => App::Files(explorer::ExplorerApp::new(arg.unwrap_or("/home/user"), sys)),
            AppKind::Terminal => App::Terminal(terminal::TerminalApp::new_at(arg, sys)),
            AppKind::Editor => App::Editor(editor::EditorApp::new(arg, sys)),
            AppKind::Monitor => App::Monitor(monitor::MonitorApp::new()),
            AppKind::Settings => App::Settings(settings::SettingsApp::new(arg)),
            AppKind::Calculator => App::Calculator(calculator::CalculatorApp::default()),
            AppKind::Packages => App::Packages(packages::Packages::new(arg, sys)),
            AppKind::Video => App::Video(video::VideoApp::new(arg, sys)),
            AppKind::Photos => App::Photos(photos::Photos::new(arg, sys)),
            AppKind::Browser => App::Browser(browser::BrowserApp::new(arg, sys)),
            AppKind::Native => App::Native(native::NativeView::default()),
        }
    }

    /// Вид приложения.
    pub fn kind(&self) -> AppKind {
        match self {
            App::About(_) => AppKind::About,
            App::Files(_) => AppKind::Files,
            App::Terminal(_) => AppKind::Terminal,
            App::Editor(_) => AppKind::Editor,
            App::Monitor(_) => AppKind::Monitor,
            App::Settings(_) => AppKind::Settings,
            App::Calculator(_) => AppKind::Calculator,
            App::Browser(_) => AppKind::Browser,
            App::Video(_) => AppKind::Video,
            App::Photos(_) => AppKind::Photos,
            App::Packages(_) => AppKind::Packages,
            App::Native(_) => AppKind::Native,
        }
    }

    /// Заголовок окна.
    pub fn title(&self) -> String {
        self.title_in(orbita_abi::appearance::Language::Russian)
    }

    /// Localize static captions while preserving the terminal path or document title.
    pub fn title_in(&self, language: orbita_abi::appearance::Language) -> String {
        match self {
            App::Terminal(t) => t.title(),
            App::Native(view) => view.title.clone(),
            App::Editor(e) => e.title_in(language),
            App::Video(v) => v.name.clone(),
            App::Photos(p) => p.title(language),
            _ => String::from(self.kind().title_in(language)),
        }
    }

    /// Аргумент для восстановления после перезагрузки (путь, раздел).
    pub fn session_arg(&self) -> Option<String> {
        match self {
            App::Files(e) => Some(e.path.clone()),
            App::Photos(p) => p.selected_path(),
            App::Editor(e) => e.path.clone(),
            App::Settings(s) => Some(String::from(s.section_key())),
            _ => None,
        }
    }

    /// A solid title bar and content surface. The optional second value
    /// limits backdrop sampling to the navigation rail.
    pub(crate) fn material(&self, ui: &Ui, width: f32) -> Option<(Color, f32, f32)> {
        match self {
            App::Files(_) => {
                let d = ui.views.files;
                Some((d.surface.color(ui.theme), d.side(width, ui.touch, false), d.opacity))
            }
            App::Calculator(_) => Some((ui.views.calculator.surface.color(ui.theme), 0., 1.)),
            App::Editor(_) => Some((ui.views.editor.surface.color(ui.theme), 0., 1.)),
            App::Browser(_) => Some((ui.views.browser.surface.color(ui.theme), 0., 1.)),
            App::Video(_) => Some((ui.views.video.surface.color(ui.theme),0.,1.)),
            App::Photos(_) => Some((ui.views.photos.surface.color(ui.theme), 0., 1.)),
            App::Terminal(_) => Some((ui.views.terminal.surface.color(ui.theme),0.,1.)),
            _ => None,
        }
    }

    /// Base surface of the application, also used by the phone shell.
    pub fn tinted_bg(&self, ui: &Ui) -> Option<Color> {
        match self {
            App::Terminal(_) => Some(ui.views.terminal.surface.color(ui.theme)),
            _ => self.material(ui, ui.screen().w).map(|s| s.0),
        }
    }

    pub(crate) fn header_tabs(&self, ui:&Ui, room:f32)->Option<f32> {
        match self {
            App::Editor(e)=>e.header_width(ui,room),
            App::Terminal(t)=>t.header_width(ui,room),
            App::Browser(b)=>b.header_width(ui,room),
            _=>None,
        }
    }

    /// Содержимое в строке заголовка (адресная строка или вкладки).
    pub fn title_bar(&mut self, cx: &mut AppCx, area: Rect) {
        match self {
            App::Files(e) => e.title_bar(cx, area),
            App::Photos(p) => p.title_bar(cx, area),
            App::Editor(e) => e.title_bar(cx, area),
            App::Terminal(t) => t.title_bar(cx, area),
            App::Browser(b) => b.title_bar(cx, area),
            _ => {}
        }
    }

    /// Ширина, которую приложение занимает в строке заголовка.
    pub fn title_bar_width(&self) -> f32 {
        match self {
            App::Files(_) => 524.0,
            _ => 0.0,
        }
    }

    /// Рисует тело окна.
    pub fn ui(&mut self, cx: &mut AppCx, body: Rect) {
        match self {
            App::About(a) => a.ui(cx, body),
            App::Files(a) => a.ui(cx, body),
            App::Terminal(a) => a.ui(cx, body),
            App::Editor(a) => a.ui(cx, body),
            App::Monitor(a) => a.ui(cx, body),
            App::Settings(a) => a.ui(cx, body),
            App::Calculator(a) => a.ui(cx, body),
            App::Browser(a) => a.ui(cx, body),
            App::Video(a) => a.ui(cx, body),
            App::Photos(p) => p.ui(cx, body),
            App::Packages(a) => a.ui(cx, body),
            App::Native(a) => a.draw(cx, body),
        }
    }

    /// Default labels for clients requesting the whole menu bar.
    pub fn menus(&self) -> [(&'static str, Vec<crate::ui::MenuItem>); 3] {
        let names = ["Файл","Правка","Вид"];
        core::array::from_fn(|n| (names[n],self.menu_items(n,orbita_abi::appearance::Language::Russian)))
    }

    pub(crate) fn edit_keys(&self) -> &'static [char] {
        match self {
            App::Editor(_) => &['c','v','x','a','z','y','f','h','g'],
            App::Calculator(_) => &['c','v','h','m'],
            App::Terminal(_) => &['c','v','x','a','l'],
            App::Browser(_) => &['l','f','j','h','d'],
            App::Files(_) => &['a','f','l'],
            _ => &[],
        }
    }

    pub(crate) fn menu_items(&self,n:usize,l:orbita_abi::appearance::Language)->Vec<crate::ui::MenuItem> {
        use crate::ui::MenuItem;
        match n {
            0 => {
                let mut file=alloc::vec![
                    MenuItem::new(l.text("Новое окно","New window"),Some(Icon::IPlus)),
                    MenuItem::new(l.text("Открыть проводник","Open Files"),Some(Icon::IFolder)),
                    MenuItem::sep(),
                    MenuItem::new(l.text("Закрыть окно","Close window"),Some(Icon::IClose)).kbd("Alt F4"),
                ];
                if matches!(self, App::Native(_)) {file[0].disabled=true;}
                file
            }
            1 => self.edit_keys().iter().map(|k|match k {
                'c'=>MenuItem::new(l.text("Копировать","Copy"),Some(Icon::ICopy)).kbd(if matches!(self,App::Terminal(_)){"Ctrl Shift C"}else{"Ctrl C"}),
                'v'=>MenuItem::new(l.text("Вставить","Paste"),Some(Icon::IFile)).kbd("Ctrl V"),
                'x'=>MenuItem::new(l.text("Вырезать","Cut"),Some(Icon::IScissors)).kbd("Ctrl X"),
                'a'=>MenuItem::new(l.text("Выделить всё","Select all"),None).kbd("Ctrl A"),
                'z'=>MenuItem::new(l.text("Отменить","Undo"),None).kbd("Ctrl Z"),
                'y'=>MenuItem::new(l.text("Повторить","Redo"),None).kbd("Ctrl Y"),
                'm'=>MenuItem::new(l.text("Сменить режим","Switch mode"),None).kbd("Ctrl M"),
                'l' if matches!(self,App::Terminal(_))=>MenuItem::new(l.text("Очистить экран","Clear screen"),None).kbd("Ctrl L"),
                'l'=>MenuItem::new(l.text("Адрес","Address"),Some(Icon::ILink)).kbd("Ctrl L"),
                'f'=>MenuItem::new(l.text("Найти","Find"),Some(Icon::ISearch)).kbd("Ctrl F"),
                'd'=>MenuItem::new(l.text("Закладка","Bookmark"),Some(Icon::IStar)).kbd("Ctrl D"),
                'j'=>MenuItem::new(l.text("Загрузки","Downloads"),Some(Icon::IDownload)).kbd("Ctrl J"),
                'h' if matches!(self,App::Editor(_))=>MenuItem::new(l.text("Заменить","Replace"),Some(Icon::IPencil)).kbd("Ctrl H"),
                'g'=>MenuItem::new(l.text("Перейти к строке","Go to line"),None).kbd("Ctrl G"),
                'h'=>MenuItem::new(l.text("История","History"),Some(Icon::IClock)).kbd("Ctrl H"),
                _=>unreachable!(),
            }).collect(),
            _ => {
                let mut view=alloc::vec![
                    MenuItem::new(l.text("Развернуть","Maximize"),Some(Icon::IMax)).kbd("F11"),
                    MenuItem::new(l.text("Свернуть","Minimize"),Some(Icon::IMinus)),
                    MenuItem::sep(),
                    MenuItem::new(l.text("Оформление…","Appearance…"),Some(Icon::IPalette)),
                ];
                if crate::shell::skin_views::EDITABLE.contains(&self.kind()) {
                    view.push(MenuItem::new(l.text("Править HTML и CSS…","Edit HTML and CSS…"),Some(Icon::ICode)));
                }
                view
            }
        }
    }
}

/// Шапка раздела: заголовок `title-lg` и подзаголовок.
pub fn section_header(ui: &mut Ui, pos: Vec2, title: &str, subtitle: Option<&str>) -> f32 {
    let t = ui.theme;
    ui.p.text(pos, &crate::tokens::text::TITLE_LG, title, t.ink);
    if let Some(s) = subtitle {
        ui.p.text(Vec2::new(pos.x, pos.y + 34.0), &crate::tokens::text::BODY_MD, s, t.ink_muted);
        58.0
    } else {
        40.0
    }
}
