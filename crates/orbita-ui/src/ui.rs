//! Immediate-mode контекст интерфейса и компоненты дизайн-системы.
//!
//! Каждый кадр оболочка заново «описывает» интерфейс вызовами вида
//! `if ui.button(id, rect, "Установить", ButtonKind::Primary).clicked { … }`.
//! Состояние между кадрами — только в явных структурах (поля ввода, флаги)
//! и в хранилище анимаций [`Anims`], поэтому код приложений читается
//! сверху вниз как разметка.
//!
//! ## Слои ввода
//!
//! Окна перекрываются, поэтому наведение получает только верхний слой под
//! курсором. Каждая поверхность объявляет слой ([`Ui::layer`]) со своим
//! прямоугольником; на следующем кадре по этим прямоугольникам выбирается
//! слой под курсором (`hover_layer`). Задержка в один кадр незаметна при
//! 160 FPS и избавляет от двухпроходной раскладки.

extern crate alloc;

mod accessory;
mod filtered_field;
mod liquid;
mod liquid_segments;
pub use liquid_segments::Segment;
mod spectrum;
mod submenu;
pub(crate) use liquid::ControlStyle;

use alloc::string::String;
use alloc::vec::Vec;

use crate::clipboard::Clipboard;
use crate::anim::{Anims, Ease};
use crate::color::Color;
use crate::geom::{Radii, Rect, Vec2};
use crate::gfx::{GlassStyle, Paint, Painter, Shadow};
use crate::icons::Icon;
use crate::input::{FrameInput, Key, MouseButtons};
use crate::math;
use crate::tokens::{self, Theme, ThemeMode, blur, motion, noise, radius, text};

/// Идентификатор элемента интерфейса (хеш строки и индексов).
pub type Id = u64;

/// Хеш FNV-1a строки — стабильный идентификатор элемента.
///
/// ```
/// use orbita_ui::ui::id;
/// assert_eq!(id("ok"), id("ok"));
/// assert_ne!(id("ok"), id("cancel"));
/// ```
pub const fn id(s: &str) -> Id {
    let b = s.as_bytes();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut i = 0;
    while i < b.len() {
        h ^= b[i] as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
        i += 1;
    }
    h
}

/// Производный идентификатор: `parent` + число (строки списков, окна).
///
/// ```
/// use orbita_ui::ui::{id, id2};
/// assert_ne!(id2(id("row"), 1), id2(id("row"), 2));
/// ```
pub const fn id2(parent: Id, n: u64) -> Id {
    let mut h = parent ^ n.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    h ^= h >> 31;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^ (h >> 29)
}

/// Вид курсора мыши (наборы `c-*` дизайн-системы).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorKind {
    /// Стрелка.
    Arrow,
    /// Рука — над кликабельным.
    Hand,
    /// I-образный — над текстом.
    Text,
    /// Перемещение (перетаскивание окна).
    Move,
    /// Drop is not allowed at the pointer.
    Forbidden,
    /// Изменение размера по горизонтали.
    ResizeH,
    /// Vertical resize.
    ResizeV,
    /// Top-left to bottom-right.
    ResizeDown,
    /// Bottom-left to top-right.
    ResizeUp,
    /// Ожидание.
    Busy,
}

/// Результат взаимодействия с элементом за кадр.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Resp {
    /// Курсор над элементом (и элемент в верхнем слое).
    pub hovered: bool,
    /// Левая кнопка нажата на элементе в этом кадре.
    pub pressed: bool,
    /// Кнопка удерживается (элемент активен).
    pub down: bool,
    /// Клик: кнопку отпустили над элементом.
    pub clicked: bool,
    /// Двойной клик.
    pub double_clicked: bool,
    /// Клик правой кнопкой.
    pub right_clicked: bool,
    /// Смещение мыши за кадр, пока элемент активен.
    pub drag: Vec2,
}

/// Вид кнопки (`ob-btn--*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    /// Основная: заливка `accent`.
    Primary,
    /// Нейтральная: `stroke-subtle`.
    Neutral,
    /// Призрачная: прозрачная, hover — `accent-soft`.
    Ghost,
    /// Опасная: красный текст на красноватой заливке.
    Danger,
}

/// Размер кнопки (`--h`: 28 / 36 / 44).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonSize {
    /// 28px, `label-sm`.
    Sm,
    /// 36px, `label-md`.
    Md,
    /// 44px, `body-lg` 500.
    Lg,
}

/// Состояние однострочного поля ввода.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextEdit {
    /// Текст.
    pub text: String,
    /// Позиция курсора (в символах).
    pub cursor: usize,
    /// Начало выделения (в символах); равно `cursor` — выделения нет.
    pub anchor: usize,
}

impl TextEdit {
    /// Поле с начальным текстом, курсор в конце.
    ///
    /// ```
    /// let e = orbita_ui::ui::TextEdit::new("abc");
    /// assert_eq!(e.cursor, 3);
    /// ```
    pub fn new(s: &str) -> TextEdit {
        let n = s.chars().count();
        TextEdit { text: String::from(s), cursor: n, anchor: n }
    }

    fn byte_at(&self, ch: usize) -> usize {
        self.text.char_indices().nth(ch).map(|(i, _)| i).unwrap_or(self.text.len())
    }

    fn len(&self) -> usize {
        self.text.chars().count()
    }

    fn selection(&self) -> (usize, usize) {
        (self.cursor.min(self.anchor), self.cursor.max(self.anchor))
    }

    fn delete_selection(&mut self) -> bool {
        let (a, b) = self.selection();
        if a == b {
            return false;
        }
        let (ba, bb) = (self.byte_at(a), self.byte_at(b));
        self.text.replace_range(ba..bb, "");
        self.cursor = a;
        self.anchor = a;
        true
    }

    /// Выделенный текст.
    pub fn selected(&self) -> &str {
        let (a, b) = self.selection();
        &self.text[self.byte_at(a)..self.byte_at(b)]
    }

    /// Применяет ввод кадра. Возвращает `true`, если текст изменился.
    ///
    /// Поддерживает: набор, Backspace/Delete, ←/→ (+Shift), Home/End,
    /// Ctrl+A/C/X/V (через внутренний буфер обмена).
    ///
    /// ```
    /// use orbita_ui::{FrameInput, clipboard::Clipboard, ui::TextEdit};
    /// let mut e = TextEdit::new("ab");
    /// let mut clip = Clipboard::default();
    /// let mut i = FrameInput::default();
    /// i.text.push('c');
    /// assert!(e.apply(&i, &mut clip));
    /// assert_eq!(e.text, "abc");
    /// ```
    pub fn apply(&mut self, input: &FrameInput, clipboard: &mut Clipboard) -> bool {
        let mut changed = false;
        for k in &input.keys {
            if !k.down {
                continue;
            }
            let shift = k.mods.shift;
            match k.key {
                Key::Backspace => {
                    if !self.delete_selection() && self.cursor > 0 {
                        let b = self.byte_at(self.cursor - 1);
                        let e = self.byte_at(self.cursor);
                        self.text.replace_range(b..e, "");
                        self.cursor -= 1;
                        self.anchor = self.cursor;
                    }
                    changed = true;
                }
                Key::Delete => {
                    if !self.delete_selection() && self.cursor < self.len() {
                        let b = self.byte_at(self.cursor);
                        let e = self.byte_at(self.cursor + 1);
                        self.text.replace_range(b..e, "");
                    }
                    changed = true;
                }
                Key::Left => {
                    self.cursor = self.cursor.saturating_sub(1);
                    if !shift {
                        self.anchor = self.cursor;
                    }
                }
                Key::Right => {
                    self.cursor = (self.cursor + 1).min(self.len());
                    if !shift {
                        self.anchor = self.cursor;
                    }
                }
                Key::Home => {
                    self.cursor = 0;
                    if !shift {
                        self.anchor = 0;
                    }
                }
                Key::End => {
                    self.cursor = self.len();
                    if !shift {
                        self.anchor = self.cursor;
                    }
                }
                Key::Char('a') if k.mods.ctrl => {
                    self.anchor = 0;
                    self.cursor = self.len();
                }
                Key::Char('c') if k.mods.ctrl => {
                    let selected = self.selected();
                    if !selected.is_empty() {
                        let _ = clipboard.set_text(selected);
                    }
                }
                Key::Char('x') if k.mods.ctrl => {
                    let selected = self.selected();
                    if !selected.is_empty() && clipboard.set_text(selected).is_ok() {
                        changed |= self.delete_selection();
                    }
                }
                Key::Char('v') if k.mods.ctrl => {
                    let text = clipboard.text();
                    if !text.is_empty() {
                        let filtered;
                        let line = if text.chars().any(char::is_control) {
                            filtered = text.chars().filter(|c| !c.is_control()).collect::<String>();
                            filtered.as_str()
                        } else {
                            text
                        };
                        if !line.is_empty() {
                            self.delete_selection();
                            self.insert(line);
                            changed = true;
                        }
                    }
                }
                _ => {}
            }
        }
        // Text is already filtered at the source by per-event modifiers.
        if !input.text.is_empty() {
            let typed: String = input.text.chars().filter(|c| !c.is_control()).collect();
            if !typed.is_empty() {
                self.delete_selection();
                self.insert(&typed);
                changed = true;
            }
        }
        changed
    }

    /// Вставляет строку в позицию курсора.
    pub fn insert(&mut self, s: &str) {
        let b = self.byte_at(self.cursor);
        self.text.insert_str(b, s);
        self.cursor += s.chars().count();
        self.anchor = self.cursor;
    }

    /// Заменяет текст целиком.
    pub fn set(&mut self, s: &str) {
        self.text = String::from(s);
        self.cursor = self.len();
        self.anchor = self.cursor;
    }
}

/// Пункт меню (`ob-menu__item`).
#[derive(Clone, Debug, PartialEq)]
pub struct MenuItem {
    /// Optional text tint supplied by a retained menu stylesheet.
    pub color: Option<Color>,
    /// Optional icon tint supplied by a retained menu stylesheet.
    pub icon_color: Option<Color>,
    /// Подпись.
    pub label: String,
    /// Иконка слева.
    pub icon: Option<Icon>,
    /// Optional name in the user's installed icon library.
    pub image: Option<String>,
    /// Горячая клавиша справа (моноширинно).
    pub kbd: Option<&'static str>,
    /// Деструктивное действие (красный).
    pub danger: bool,
    /// Недоступно (45% непрозрачности).
    pub disabled: bool,
    /// Read-only title or status text. Draw at full contrast, with no actions.
    pub informational: bool,
    /// Отмечено галочкой.
    pub checked: bool,
    /// Разделитель вместо пункта.
    pub separator: bool,
    /// Optional second level, captured together with the parent actions.
    pub children: Vec<MenuItem>,
}

impl MenuItem {
    /// Обычный пункт.
    pub fn new(label: &str, icon: Option<Icon>) -> MenuItem {
        MenuItem {
            color: None,
            icon_color: None,
            label: String::from(label),
            icon,
            image: None,
            kbd: None,
            danger: false,
            disabled: false,
            informational: false,
            checked: false,
            separator: false,
            children: Vec::new(),
        }
    }

    /// Group related choices into a single expandable command.
    pub fn submenu(mut self, children: Vec<MenuItem>) -> Self {
        self.disabled |= children.is_empty();
        self.children = children;
        self
    }

    /// Read-only label in a menu. It is skipped by keyboard navigation
    /// like a disabled button but conveys information at normal contrast.
    pub(crate) fn caption(label: &str, icon: Option<Icon>) -> Self {
        Self { informational: true, disabled: true, ..Self::new(label, icon) }
    }

    /// Prefer a named icon, retaining the vector fallback if unavailable.
    pub fn image(mut self, name: Option<&str>) -> MenuItem {
        self.image=name.map(String::from);
        self
    }

    /// Разделитель.
    pub fn sep() -> MenuItem {
        MenuItem { separator: true, ..MenuItem::new("", None) }
    }

    /// С горячей клавишей.
    pub fn kbd(mut self, k: &'static str) -> MenuItem {
        self.kbd = Some(k);
        self
    }

    /// Деструктивный.
    pub fn danger(mut self) -> MenuItem {
        self.danger = true;
        self
    }

    /// С галочкой.
    pub fn checked(mut self, on: bool) -> MenuItem {
        self.checked = on;
        self
    }
}

/// Открытое всплывающее меню (контекстное или выпадающий список).
#[derive(Clone, Debug, PartialEq)]
pub struct Popup {
    /// Владелец — элемент, открывший меню.
    pub owner: Id,
    /// Точка привязки (левый верх меню) в логических px.
    pub at: Vec2,
    /// Минимальная ширина.
    pub min_w: f32,
    /// Пункты.
    pub items: Vec<MenuItem>,
    /// Время открытия (для анимации `ob-pop`).
    pub opened: f64,
}

/// Темп переходов на рабочем столе и телефоне. Значения хранятся в профиле.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum MotionPace {
    /// Длительность из дизайна.
    #[default]
    Standard = 0,
    /// Переход занимает 70% исходного времени.
    Fast = 1,
    /// Переход занимает 140% исходного времени.
    Calm = 2,
}

impl MotionPace {
    /// Множитель длительности перехода. Задержки ввода и частота кадров не меняются.
    pub const fn factor(self) -> f32 {
        match self {
            Self::Standard => 1.0,
            Self::Fast => 0.70,
            Self::Calm => 1.40,
        }
    }
}

/// Пользовательские настройки внешнего вида, влияющие на все компоненты.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// Множитель силы размытия стекла (0 — без блюра, 1 — как в макете, до 1.5).
    pub blur: f32,
    /// Интенсивность преломления и бликов на стекле (0–100).
    pub glass: u8,
    /// Шум на стекле включён.
    pub noise: bool,
    /// Анимации включены.
    pub animations: bool,
    /// Выбранный темп сохраняется и при выключенных анимациях.
    pub motion_pace: MotionPace,
    /// Акцентный набор курсоров.
    pub accent_cursor: bool,
    /// 0 follows the theme, 1 uses the accent, 2 uses custom PNGs, 3 forces light, 4 forces dark, 5 uses clear glass.
    pub icon_style: u8,
    /// Tone for accent and clear symbols. 0 follows the theme, 1 light, 2 dark.
    pub icon_tone: u8,
    /// Artwork size in percent. The click and touch targets remain unchanged.
    pub icon_size: u8,
    /// Only the phone home grid hides names. Search results always retain them.
    pub hide_phone_labels: bool,
}

impl Look {
    /// Множитель длительности перехода с учётом выключения анимаций.
    /// Для переходов через [Anims] он уже применяется в [Ui::begin].
    pub fn motion_factor(&self) -> f32 {
        if self.animations { self.motion_pace.factor() } else { 0.0 }
    }
}

impl Default for Look {
    fn default() -> Look {
        Look {
            blur: 1.0, glass: 100, noise: true, animations: true,
            motion_pace: MotionPace::default(), accent_cursor: false,
            icon_style: 0, icon_tone: 0, icon_size: 100, hide_phone_labels: false,
        }
    }
}

/// One finger can own one scroll area at a time. The layout and its target
/// stay in the app. The compositor keeps only the active contact or fling.
struct TouchScroll {
    owner: Id,
    start: Vec2,
    last: Vec2,
    last_time: f64,
    velocity: f32,
    claimed: bool,
}

/// Full input capture for a modal layer over a still visible, live app.
/// Move the key queue and text rather than cloning them on every frame.
pub(crate) struct HeldInput {
    input: FrameInput,
    prev: MouseButtons,
    pointer: Vec2,
    hover: u32,
    illumination: Option<(Vec2, f32)>,
    sky: Option<Vec2>,
    active: Option<Id>,
    focus: Option<Id>,
    scroll: Option<TouchScroll>,
    grab: Option<(Id, f32)>,
    taken: bool,
}

/// Menus have to remain legible across both a document and the wallpaper.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct PopupSurface {
    pub radius: f32,
    pub opacity: f32,
    pub branch_opacity: f32,
}

impl Default for PopupSurface {
    fn default() -> Self {
        Self { radius: 14., opacity: 0.96, branch_opacity: 0.82 }
    }
}

/// Контекст интерфейса на кадр.
pub struct Ui {
    pub(crate) popup_surface: PopupSurface,
    pub(crate) files: crate::shell::transfer::DragState,
    pub(crate) file_recipients: bool,
    /// Рисовальщик.
    pub p: Painter,
    /// Текущая тема (с учётом акцента).
    pub theme: Theme,
    /// Настройки вида.
    pub look: Look,
    /// A desktop window has already sampled the scene below its native toolbar.
    pub(crate) window_glass: bool,
    /// Physical gesture area available to the foreground browser for painting only.
    pub(crate) gesture_inset: f32,
    /// Хранилище анимаций.
    pub anims: Anims,
    /// Время кадра (сек).
    pub now: f64,
    /// Длительность прошлого кадра (сек).
    pub dt: f32,
    /// Ввод кадра.
    pub input: FrameInput,
    /// Указатель (логические px); далеко за экраном, если мыши нет.
    pub mouse: Vec2,
    pub(crate) locale: crate::shell::locale::Locale,
    pub(crate) displays: crate::shell::monitors::Displays,
    pub(crate) views: crate::shell::skin_views::Views,
    /// One native media window can temporarily occupy the full desktop.
    pub(crate) fullscreen: Option<u64>,
    pub(crate) settings_design: crate::apps::settings::Design,
    pub(crate) accounts: crate::shell::accounts::Panel,
    pub(crate) developer: crate::shell::developer::Panel,
    pub(crate) sensors: crate::shell::sensors::Panel,
    pub(crate) app_icons: crate::apps::icon_pack::Icons,
    pub(crate) controls: ControlStyle,
    control_origin: Option<(Id, Vec2)>,
    /// Single-pointer touch behavior for a tablet-backed phone session.
    pub touch: bool,
    pub(crate) show_keyboard: bool,
    /// A completed single-line action can return the viewport to the document.
    pub(crate) hide_keyboard: bool,
    touch_scroll: Option<TouchScroll>,
    scroll_grab: Option<(Id,f32)>,
    prev_buttons: MouseButtons,
    /// Элемент под курсором в этом кадре.
    pub hot: Option<Id>,
    /// Элемент, на котором зажата кнопка мыши.
    pub active: Option<Id>,
    /// Элемент с фокусом клавиатуры.
    pub focus: Option<Id>,
    /// Курсор, запрошенный элементами этого кадра.
    pub cursor: CursorKind,
    layer: u32,
    hover_layer: u32,
    layers_prev: Vec<(u32, Rect)>,
    layers_cur: Vec<(u32, Rect)>,
    hit_clip: Vec<Rect>,
    last_click: Option<(Id, f64, Vec2)>,
    previous_click: Option<(Id, f64, Vec2)>,
    /// Внутренний буфер обмена.
    pub clipboard: Clipboard,
    /// Открытое всплывающее меню.
    pub popup: Option<Popup>,
    popup_result: Option<(Id, usize, Option<usize>)>,
    branch: Option<submenu::Branch>,
    branch_delay: Option<(usize, f64)>,
    // Menus are immutable snapshots. Measure and retain their geometry only
    // for their lifetime, even for a scrollable list of several hundred items.
    popup_extent: Option<(f32, f32, f32)>,
    popup_scroll: f32,
    popup_reveal: bool,
    popup_keyboard_row: Option<usize>,
    popup_pointer: Vec2,
    app_popup_live: Option<bool>,
    popup_consumed_until_release: u8,
    /// Клавиши уже обработаны фокусным элементом (не передавать дальше).
    pub keys_taken: bool,
    /// Текст-подсказка под курсором (рисуется поверх всего).
    pub tooltip: Option<(String, Rect)>,
    tip_tag: Option<Id>,
}

/// Номер слоя для всплывающих меню (выше всего, кроме курсора).
pub const LAYER_POPUP: u32 = 1_000_000;

pub(crate) fn backspace_icon(ui: &mut Ui, r: Rect, c: Color) {
    let s = (r.h * 0.47)
        .min(if ui.touch { 25. } else { 20. })
        .min(r.w * 0.54);
    let p = r.center();
    let point = |x: f32, y: f32| Vec2::new(p.x + x * s, p.y + y * s);
    let mut stroke = |path: &[Vec2]| {
        ui.p.polyline(path, false, (s * 0.068).max(1.1), 0.8, Paint::Solid(c), r)
    };
    stroke(&[
        point(-0.51, 0.),
        point(-0.19, -0.34),
        point(0.41, -0.34),
        point(0.5, -0.26),
        point(0.5, 0.26),
        point(0.41, 0.34),
        point(-0.19, 0.34),
        point(-0.51, 0.),
    ]);
    stroke(&[point(-0.06, -0.15), point(0.24, 0.15)]);
    stroke(&[point(0.24, -0.15), point(-0.06, 0.15)]);
}

impl Ui {
    /// Создаёт контекст с тёмной темой.
    pub fn new() -> Ui {
        Ui {
            popup_surface: PopupSurface::default(),
            p: Painter::new(),
            files: Default::default(),
            file_recipients: false,
            theme: tokens::DARK,
            look: Look::default(),
            window_glass: false,
            gesture_inset: 0.,
            anims: Anims::new(),
            now: 0.0,
            dt: 1.0 / 60.0,
            input: FrameInput::default(),
            mouse: Vec2::new(-1e6, -1e6),
            locale: Default::default(),
            accounts: Default::default(),
            developer: Default::default(),
            sensors: Default::default(),
            app_icons: Default::default(),
            controls: Default::default(),
            control_origin: None,
            displays: Default::default(),
            views: Default::default(),
            fullscreen: None,
            settings_design: Default::default(),
            touch:false, show_keyboard:false, hide_keyboard:false, touch_scroll:None, scroll_grab:None,
            prev_buttons: MouseButtons(0),
            hot: None,
            active: None,
            focus: None,
            cursor: CursorKind::Arrow,
            layer: 0,
            hover_layer: 0,
            layers_prev: Vec::new(),
            layers_cur: Vec::new(),
            hit_clip: Vec::new(),
            last_click: None,
            previous_click: None,
            clipboard: Clipboard::default(),
            popup: None,
            popup_result: None,
            branch: None,
            branch_delay: None,
            popup_extent: None, popup_scroll: 0., popup_reveal: false,
            popup_keyboard_row: None,
            popup_pointer: Vec2::ZERO,
            app_popup_live: None,
            popup_consumed_until_release: 0,
            keys_taken: false,
            tooltip: None,
            tip_tag: None,
        }
    }

    /// Начинает кадр: принимает ввод, выбирает слой под курсором.
    pub fn begin(&mut self, input: &FrameInput) {
        let prev_time = self.now;
        let interrupted = input.touches_interrupted(&self.input);
        self.input = input.clone();
        if interrupted {
            self.input.cancel_touches();
            self.interrupt_contact();
        }
        for i in 0..self.input.touches.len() {
            let point = self.input.touches[i].position;
            self.input.touches[i].position = if point.x.is_finite() && point.y.is_finite() {
                self.constrain_pointer(point, input.scale.max(0.01))
            } else { Vec2::ZERO };
        }
        self.now = input.time;
        self.dt = math::clamp((self.now - prev_time) as f32, 0.0, 0.1);
        self.anims.set_speed(self.look.motion_factor());
        self.input.mouse = input.mouse.map(|p| self.constrain_pointer(p,input.scale.max(0.01)));
        self.mouse = self.input.mouse.unwrap_or(Vec2::new(-1e6, -1e6));
        let shine = if self.look.animations && self.look.glass > 0 && self.look.blur > 0. {
            let target = if self.input.buttons.has(MouseButtons::LEFT) { 1. } else if self.touch { 0. } else { 0.55 };
            self.anim(id("glass-press"), target, if target == 1. { 0.115 } else { 0.34 }, Ease::Soft)
        } else { 0. };
        self.p.illumination = (shine > 0.001 && self.input.mouse.is_some()).then_some((self.mouse, shine));
        self.files.begin(&self.input);
        self.hot = None;
        self.cursor = CursorKind::Arrow;
        self.keys_taken = false;
        self.show_keyboard = false;
        self.hide_keyboard = false;
        self.tooltip = None;
        self.layers_prev = core::mem::take(&mut self.layers_cur);
        self.hover_layer = 0;
        for (layer, r) in &self.layers_prev {
            if r.contains(self.mouse) && *layer >= self.hover_layer {
                self.hover_layer = *layer;
            }
        }
        if self.app_popup_live.is_some() && self.popup.is_some() {
            // An outside press dismisses a native popup without activating
            // the underlying window. The owner must renew it every frame.
            self.hover_layer = LAYER_POPUP;
            self.app_popup_live = Some(false);
        }
        self.layer = 0;
        self.hit_clip.clear();
        // A previous press is eligible only for the next press on the
        // same widget. Cancel on right click, drag or a click on empty space.
        self.previous_click = None;
        if self.left_pressed() || !self.touch || self.input.wheel.y != 0. {
            self.touch_scroll = None;
        }
        if self.right_pressed() {
            self.last_click = None;
        } else if self.left_pressed() {
            self.previous_click = self.last_click.take();
        } else if (self.input.buttons.has(MouseButtons::LEFT) || self.left_released())
            && self.last_click.is_some_and(|(_, _, p)| p.sub(self.mouse).length() > 8.0)
        {
            self.last_click = None;
        }
        if !self.input.buttons.has(MouseButtons::LEFT) && !self.left_released() {
            self.active = None;
        }
        let bg = self.theme.surface_base;
        self.p.begin_frame(input.width, input.height, input.scale, bg);
    }

    /// Завершает кадр (после отрисовки курсора).
    pub fn end(&mut self) {
        if self.left_released() {
            self.scroll_grab = None;
            self.active = None;
        }
        self.prev_buttons = self.input.buttons;
    }

    /// Shield one or more background surfaces, including controls which
    /// consume raw pointer/keyboard state instead of calling interact().
    pub(crate) fn hold_input(&mut self) -> HeldInput {
        let empty = FrameInput {
            width: self.input.width,
            height: self.input.height,
            scale: self.input.scale,
            time: self.input.time,
            fps: self.input.fps,
            cpu_ms: self.input.cpu_ms,
            gpu_ms: self.input.gpu_ms,
            ..Default::default()
        };
        HeldInput {
            input: core::mem::replace(&mut self.input, empty),
            prev: core::mem::take(&mut self.prev_buttons),
            pointer: core::mem::replace(&mut self.mouse, Vec2::new(-1e6, -1e6)),
            illumination: self.p.illumination.take(),
            sky: self.p.sky.take(),
            hover: core::mem::replace(&mut self.hover_layer, u32::MAX),
            active: self.active.take(),
            focus: self.focus,
            scroll: self.touch_scroll.take(),
            grab: self.scroll_grab.take(),
            taken: core::mem::replace(&mut self.keys_taken, true),
        }
    }

    /// Restore the captured frame before dispatching input to the modal layer.
    pub(crate) fn resume_input(&mut self, held: HeldInput) {
        self.input = held.input;
        self.prev_buttons = held.prev;
        self.mouse = held.pointer;
        self.p.illumination = held.illumination;
        self.p.sky = held.sky;
        self.hover_layer = held.hover;
        self.active = held.active;
        self.focus = held.focus;
        self.touch_scroll = held.scroll;
        self.scroll_grab = held.grab;
        self.keys_taken = held.taken;
        self.tooltip = None;
    }

    /// End any pointer transaction when a system event changes the
    /// surface under a finger. A button sampled in this same frame also
    /// belongs to the old surface. Wait for a new physical press.
    pub(crate) fn interrupt_contact(&mut self) {
        // A held source cannot survive a lock, incoming call or gesture
        // cancellation and later become a fresh drop over another window.
        self.files = Default::default();
        for contact in &mut self.input.touches {
            contact.phase = crate::TouchPhase::Cancel;
        }
        self.control_origin = None;
        self.touch_scroll = None;
        self.scroll_grab = None;
        self.active = None;
        self.hot = None;
        self.prev_buttons = self.input.buttons;
        self.last_click = None;
        self.previous_click = None;
    }

    /// Test a secondary finger against the same occlusion and clipping
    /// rules as the pointer. Secondary contacts never receive focus.
    pub(crate) fn point_uncovered(&self, point: Vec2) -> bool {
        self.hit_clip.last().is_none_or(|r| r.contains(point))
            && self.layers_prev.iter().all(|(layer, bounds)| *layer <= self.layer || !bounds.contains(point))
    }

    /// Transfer an existing pointer transaction to a continuous gesture
    /// without manufacturing button releases, pan inertia or double taps.
    pub(crate) fn capture_gesture(&mut self, owner: Id) {
        self.active = Some(owner);
        self.touch_scroll = None;
        self.scroll_grab = None;
        self.last_click = None;
        self.previous_click = None;
    }

    /// Compare with the preceding platform sample, including middle clicks.
    /// A control becoming visible while held cannot infer a fresh press.
    pub(crate) fn button_pressed(&self, mask: u8) -> bool {
        self.input.buttons.has(mask) && !self.prev_buttons.has(mask)
    }

    pub(crate) fn button_released(&self, mask: u8) -> bool {
        !self.input.buttons.has(mask) && self.prev_buttons.has(mask)
    }

    /// Левая кнопка нажата в этом кадре.
    pub fn left_pressed(&self) -> bool {
        self.button_pressed(MouseButtons::LEFT)
    }

    /// Левая кнопка отпущена в этом кадре.
    pub fn left_released(&self) -> bool {
        self.button_released(MouseButtons::LEFT)
    }

    /// Правая кнопка нажата в этом кадре.
    pub fn right_pressed(&self) -> bool {
        self.button_pressed(MouseButtons::RIGHT)
    }

    /// Логический размер экрана.
    pub fn screen(&self) -> Rect {
        self.p.screen
    }

    // ------------------------------------------------------------ слои

    /// Объявляет поверхность-слой: всё до следующего вызова принадлежит ей.
    ///
    /// Принимает: номер слоя (больше — выше) и его прямоугольник.
    pub fn layer(&mut self, layer: u32, rect: Rect) {
        self.layer = layer;
        self.layers_cur.push((layer, rect));
    }

    /// Текущий слой.
    pub fn current_layer(&self) -> u32 {
        self.layer
    }

    pub(crate) fn unobscured(&self, layer: u32) -> bool {
        !self.layers_cur.iter().any(|(z, r)| *z > layer && r.contains(self.mouse))
    }

    /// Capture may have raised the source window since the press. The
    /// previous frame's layer index is then stale. Drop targets use this
    /// frame's clips and are checked for occlusion again after all windows.
    pub(crate) fn drag_hover(&self, rect: Rect) -> bool {
        self.files.active() && rect.contains(self.mouse)
            && self.hit_clip.last().is_none_or(|clip| clip.contains(self.mouse))
    }

    /// Находится ли курсор над текущим слоем (и он верхний под курсором).
    pub fn layer_hovered(&self) -> bool {
        self.layer == self.hover_layer
    }

    /// Слой под курсором (по раскладке прошлого кадра).
    pub fn hover_layer(&self) -> u32 {
        self.hover_layer
    }

    /// Отсечение для рисования и попадания мыши одновременно.
    pub fn push_clip(&mut self, r: Rect, radius: f32) {
        let cur = self.hit_clip.last().copied().unwrap_or(Rect::new(-1e6, -1e6, 2e6, 2e6));
        self.hit_clip.push(cur.intersect(&r));
        self.p.push_clip(r, radius);
    }

    /// Снимает отсечение.
    pub fn pop_clip(&mut self) {
        self.hit_clip.pop();
        self.p.pop_clip();
    }

    /// Курсор над прямоугольником с учётом слоя и отсечения.
    pub fn hovering(&self, r: Rect) -> bool {
        if !self.layer_hovered() || !r.contains(self.mouse) {
            return false;
        }
        match self.hit_clip.last() {
            Some(c) => c.contains(self.mouse),
            None => true,
        }
    }

    // ------------------------------------------------------------ взаимодействие

    /// Базовое взаимодействие с прямоугольной областью.
    ///
    /// Принимает: идентификатор и прямоугольник. Возвращает: [`Resp`].
    pub fn interact(&mut self, id: Id, r: Rect) -> Resp {
        let hovered = self.hovering(r) && (self.active.is_none() || self.active == Some(id));
        if hovered {
            self.hot = Some(id);
        }
        let mut resp = Resp { hovered, ..Default::default() };
        if hovered && self.left_pressed() {
            self.active = Some(id);
            resp.pressed = true;
            resp.double_clicked = self.previous_click.take().is_some_and(|(previous, time, point)| {
                previous == id && (0.0..=0.50).contains(&(self.now - time))
                    && point.sub(self.mouse).length() <= 8.0
            });
            if !resp.double_clicked {
                self.last_click = Some((id, self.now, self.mouse));
            }
        }
        if hovered && self.right_pressed() {
            resp.right_clicked = true;
        }
        if self.active == Some(id) {
            resp.down = self.input.buttons.has(MouseButtons::LEFT);
            if self.left_released() {
                resp.clicked = self.hovering(r);
            }
        }
        resp
    }

    /// Взаимодействие для перетаскивания: смещение мыши за кадр в `drag`.
    pub fn drag_area(&mut self, id: Id, r: Rect, prev_mouse: &mut Vec2) -> Resp {
        let mut resp = self.interact(id, r);
        if resp.pressed {
            *prev_mouse = self.mouse;
        }
        if self.active == Some(id) && self.input.buttons.has(MouseButtons::LEFT) {
            resp.drag = self.mouse.sub(*prev_mouse);
            *prev_mouse = self.mouse;
        }
        resp
    }

    /// An eight-dot activity indicator shared by media and browser tabs.
    /// Reduced motion uses a static ring and does not request redraws.
    pub(crate) fn activity(&mut self, r: Rect, ink: crate::color::Color) {
        let phase = if self.look.animations {
            self.anims.mark_active();
            (self.now * 10.) as usize
        } else {
            0
        };
        let center = r.center();
        for n in 0..8 {
            let a = (n as f32) * core::f32::consts::FRAC_PI_4;
            let x = center.x + libm::cosf(a) * r.w * 0.38;
            let y = center.y + libm::sinf(a) * r.h * 0.38;
            let size = r.w * 0.18;
            let weight = ((n + 8 - (phase % 8)) % 8) as f32;
            self.p.rect(
                Rect::new(x - size / 2., y - size / 2., size, size),
                size / 2.,
                Paint::Solid(ink.fade(0.18 + weight * 0.115)),
            );
        }
    }

    /// Плавное значение 0/1 для hover/active (140 мс при стандартном темпе).
    pub fn hover_t(&mut self, id: Id, on: bool) -> f32 {
        let now = self.now;
        self.anims.to(id2(id, 0x40), if on { 1.0 } else { 0.0 }, motion::FAST, Ease::Soft, now)
    }

    /// Плавное значение с произвольной длительностью и кривой.
    pub fn anim(&mut self, key: Id, target: f32, dur: f32, ease: Ease) -> f32 {
        let now = self.now;
        self.anims.to(key, target, dur, ease, now)
    }

    /// Результат выбора в меню, открытом элементом `owner` (один раз).
    pub fn take_popup_result(&mut self, owner: Id) -> Option<usize> {
        match self.take_popup_path(owner) {
            Some((parent, None)) => Some(parent),
            _ => None,
        }
    }

    /// Read the stable parent and optional child indices once. Unrelated
    /// widgets never consume this menu's selection.
    pub fn take_popup_path(&mut self, owner: Id) -> Option<(usize, Option<usize>)> {
        let (key, parent, child) = self.popup_result?;
        if key != owner { return None; }
        self.popup_result = None;
        Some((parent, child))
    }

    /// Открывает всплывающее меню.
    pub fn open_popup(&mut self, owner: Id, at: Vec2, min_w: f32, items: Vec<MenuItem>) {
        let now = self.now;
        self.anims.start(id2(owner, 0x77), 0.0, 1.0, motion::BASE, Ease::Out, now);
        self.popup_pointer = self.mouse;
        self.branch = None;
        self.branch_delay = None;
        self.popup_extent = None;
        self.popup_scroll = 0.;
        self.popup_reveal = false;
        self.anims.remove(id2(id2(owner, 0x78), 0x5c));
        self.popup = Some(Popup { owner, at, min_w, items, opened: now });
        self.popup_keyboard_row = None;
        self.app_popup_live = None;
    }

    pub(crate) fn keep_app_popup(&mut self) {
        self.app_popup_live = Some(true);
        self.tooltip = None;
    }

    /// Set the first focused command of an open keyboard menu. Useful when
    /// the first enabled item is destructive and Return should be harmless.
    pub(crate) fn focus_popup_item(&mut self, row: usize) {
        if self.popup.as_ref().and_then(|p| p.items.get(row)).is_some_and(|it| !it.disabled && !it.separator) {
            self.popup_keyboard_row = Some(row);
            self.popup_reveal = true;
        }
    }

    /// Opens a menu with arrow/Enter/Escape navigation. The checked enabled
    /// item is selected initially, otherwise the first enabled item.
    pub(crate) fn open_keyboard_popup(&mut self, owner: Id, at: Vec2, min_w: f32, items: Vec<MenuItem>) {
        let eligible = |it: &MenuItem| !it.disabled && !it.separator;
        let first = items.iter().position(|it| it.checked && eligible(it))
            .or_else(|| items.iter().position(eligible));
        self.open_popup(owner, at, min_w, items);
        self.popup_keyboard_row = first;
        self.popup_reveal = first.is_some();
        self.popup_pointer = self.mouse;
    }

    /// Routes the current frame's input before global shortcuts and windows.
    /// Preserves the window's focus and drops text from the menu's modal frame.
    pub(crate) fn route_popup_keyboard(&mut self) {
        if self.popup_consumed_until_release != 0 {
            let mut held = self.popup_consumed_until_release;
            self.input.keys.retain(|event| {
                let bit = Self::popup_completion_bit(event.key);
                if held & bit == 0 { return true; }
                if !event.down { held &= !bit; }
                false
            });
            self.popup_consumed_until_release = held;
        }
        if self.branch.is_some() && self.popup.is_some() {
            self.route_child_keys();
            return;
        }
        let (Some(popup), Some(mut row)) = (&self.popup, self.popup_keyboard_row) else { return };
        let mut enter_branch = false;
        let mut completion = None;
        let mut choice = None;
        for (index, ev) in self.input.keys.iter().enumerate().filter(|(_, ev)| ev.down) {
            if ev.mods.ctrl || ev.mods.alt || ev.mods.logo { continue; }
            match ev.key {
                Key::Down | Key::Up => {
                    let n = popup.items.len();
                    let next = (1..=n).map(|step| {
                        if ev.key == Key::Down { (row + step) % n } else { (row + n - step) % n }
                    }).find(|&idx| !popup.items[idx].disabled && !popup.items[idx].separator);
                    if let Some(next) = next { row = next; self.popup_reveal = true; }
                }
                Key::Home | Key::End | Key::PageUp | Key::PageDown => {
                    let eligible = |i: usize| !popup.items[i].disabled && !popup.items[i].separator;
                    let end = popup.items.len().saturating_sub(1);
                    let step = if self.touch { 8 } else { 10 };
                    let start = match ev.key {
                        Key::Home => 0,
                        Key::End => end,
                        Key::PageUp => row.saturating_sub(step),
                        _ => (row + step).min(end),
                    };
                    let forward = matches!(ev.key, Key::Home | Key::PageUp);
                    let next = if forward {
                        (start..=row).find(|&i| eligible(i))
                    } else {
                        (row..=start).rev().find(|&i| eligible(i))
                    };
                    if let Some(next) = next {
                        row = next;
                        self.popup_reveal = true;
                    }
                }
                Key::Right | Key::Enter if !popup.items[row].children.is_empty() => {
                    enter_branch = true;
                    break;
                }
                Key::Enter | Key::Escape => {
                    if ev.key == Key::Enter { choice = Some((popup.owner, row, None)); }
                    completion = Some((index, ev.key));
                    break;
                }
                _ => {}
            }
        }
        if let Some((index, key)) = completion {
            if !self.input.keys[index + 1..].iter().any(|ev| ev.key == key && !ev.down) {
                self.popup_consumed_until_release |= Self::popup_completion_bit(key);
            }
        }
        self.input.keys.clear();
        self.input.text.clear();
        self.keys_taken = true;
        if self.popup_keyboard_row != Some(row) { self.popup_pointer = self.mouse; }
        if enter_branch {
            let owner = popup.owner;
            let first = submenu::initial(&popup.items[row].children);
            self.open_branch(owner, row, first);
            self.popup_reveal = true;
        } else if completion.is_some() {
            self.popup_result = choice;
            self.popup = None;
            self.popup_keyboard_row = None;
        } else {
            self.popup_keyboard_row = Some(row);
        }
    }

    /// Keys that close an opt-in keyboard popup are consumed until release.
    fn popup_completion_bit(key: Key) -> u8 {
        match key { Key::Enter => 1, Key::Escape => 2, _ => 0 }
    }

    /// Открыто ли меню, принадлежащее `owner`.
    pub fn popup_open_for(&self, owner: Id) -> bool {
        self.popup.as_ref().map(|p| p.owner == owner).unwrap_or(false)
    }

    // ------------------------------------------------------------ стили

    /// Keep the edges of the shell in one lighting model. With blur
    /// disabled no backdrop texture is read, even on a low-power device.
    pub(crate) fn lens(&mut self, r: Rect, radius: f32, fill: Color) {
        let depth = self.app_icons.depth;
        let top = fill.mix(Color::WHITE.with_alpha(fill.a), 0.09 * depth);
        self.p.lens(r, radius, [top, fill], depth);
    }

    /// Capture the surface underneath the sheet once, keeping the icons on
    /// top in their own optical plane. A solid sheet skips both captures.
    pub(crate) fn sheet(&mut self, r: Rect, radius: f32, style: &GlassStyle, shadows: &[Shadow]) {
        let depth = self.app_icons.depth;
        let flat = depth <= 0.002 || style.blur <= 0. || style.fill.a >= 1.;
        if flat {
            self.p.glass(r, radius, style, shadows);
        } else {
            for &shadow in shadows {
                self.p.shadow(r, radius, shadow);
            }
            self.p.fresh_lenses();
            self.lens(r, radius, style.fill);
            self.p.noise(r, radius, style.noise);
        }
        self.p.fresh_lenses();
    }

    /// Стиль обычного стекла (`ob-glass`).
    pub fn glass_style(&self) -> GlassStyle {
        let t = &self.theme;
        GlassStyle {
            blur: blur::MD * self.look.blur,
            saturate: 1.24,
            fill: t.surface_base.with_alpha(0.77),
            border: t.glass_border,
            highlight: t.glass_highlight,
            noise: if self.look.noise { noise::DEFAULT } else { 0.0 },
        }
    }

    /// Desktop material used by the dock and the window frame.
    pub(crate) fn layer_style(&self) -> GlassStyle {
        let t = &self.theme;
        GlassStyle {
            blur: blur::LG * self.look.blur,
            saturate: 1.18,
            fill: t.surface_base.with_alpha(0.94),
            border: t.stroke_default,
            highlight: t.glass_highlight,
            noise: if self.look.noise { noise::DEFAULT } else { 0.0 },
        }
    }

    /// Theme-coloured floating surfaces for popups, notifications and the calendar.
    pub fn menu_style(&self) -> GlassStyle {
        let t = &self.theme;
        let opacity = self.popup_surface.opacity;
        GlassStyle {
            blur: if opacity >= 1. { 0. } else { blur::MD * self.look.blur },
            saturate: 1.,
            fill: (if t.mode == ThemeMode::Dark {t.surface_overlay.mix(t.surface_base,0.28)}
                   else {t.surface_overlay}).with_alpha(opacity),
            border: t.stroke_default,
            highlight: Color::TRANSPARENT,
            noise: 0.,
        }
    }

    /// Тень меню (`shadow-menu`).
    pub fn menu_shadow(&self) -> [Shadow; 1] {
        Self::menu_shadow_for(self.theme.mode)
    }

    pub(crate) fn menu_shadow_for(mode: ThemeMode) -> [Shadow; 1] {
        match mode {
            ThemeMode::Dark => [Shadow::new(0.0, 16.0, 48.0, 0.0, Color::hex(0x000000a6))],
            ThemeMode::Light => [Shadow::new(0.0, 16.0, 48.0, 0.0, Color::hex(0x1e3a8a33))],
        }
    }

    /// Тени стеклянной панели (`shadow-glass`).
    pub fn glass_shadow(&self) -> [Shadow; 2] {
        match self.theme.mode {
            ThemeMode::Dark => [
                Shadow::new(0.0, 8.0, 32.0, 0.0, Color::hex(0x00000066)),
                Shadow::new(0.0, 1.0, 2.0, 0.0, Color::hex(0x00000080)),
            ],
            ThemeMode::Light => [
                Shadow::new(0.0, 8.0, 32.0, 0.0, Color::hex(0x1e3a8a24)),
                Shadow::new(0.0, 1.0, 2.0, 0.0, Color::hex(0x0f172a1a)),
            ],
        }
    }

    /// Свечение акцента (`shadow-glow`).
    pub fn glow(&self) -> [Shadow; 2] {
        let t = &self.theme;
        match t.mode {
            ThemeMode::Dark => [
                Shadow::new(0.0, 0.0, 24.0, 0.0, t.accent.with_alpha(0.5)),
                Shadow::new(0.0, 0.0, 2.0, 0.0, t.accent_text.with_alpha(0.8)),
            ],
            ThemeMode::Light => [
                Shadow::new(0.0, 6.0, 20.0, 0.0, t.accent.with_alpha(0.35)),
                Shadow::new(0.0, 0.0, 2.0, 0.0, t.accent),
            ],
        }
    }

    /// Кольцо фокуса: 2px `focus-ring` с зазором `gap`.
    pub fn focus_ring(&mut self, r: Rect, rad: f32, gap: f32) {
        let ring = r.inset(-(gap + 2.0));
        let c = self.theme.focus_ring;
        self.p.stroke_rect(ring, rad + gap + 2.0, 2.0, c);
    }

    /// Иконка в квадрате `r` цветом `color` (штрих 1.75 на сетке 24).
    pub fn icon(&mut self, icon: Icon, r: Rect, color: Color) {
        let theme = self.theme;
        self.p.icon(icon, r, color, &theme, 1.0);
    }

    /// Иконка с множителем толщины штриха.
    pub fn icon_w(&mut self, icon: Icon, r: Rect, color: Color, stroke_k: f32) {
        let theme = self.theme;
        self.p.icon(icon, r, color, &theme, stroke_k);
    }

    /// Текст (левый верх строки).
    pub fn label(&mut self, pos: Vec2, style: &tokens::TextStyle, s: &str, color: Color) -> f32 {
        self.p.text(pos, style, s, color)
    }

    // ------------------------------------------------------------ компоненты

    /// Ширина кнопки с подписью (и иконкой) для раскладки.
    pub fn button_width(&self, label: &str, size: ButtonSize, icon: bool) -> f32 {
        let (style, pad) = button_metrics(size);
        let mut w = self.p.measure(&style, label) + pad * 2.0;
        if icon {
            w += 18.0 + if label.is_empty() { 0.0 } else { 8.0 };
        }
        w
    }

    /// Кнопка `ob-btn`.
    ///
    /// Принимает: id, прямоугольник, подпись, вид, размер, иконку.
    /// Возвращает: [`Resp`] (`clicked` — сработала).
    pub fn button(&mut self, id: Id, r: Rect, label: &str, kind: ButtonKind, size: ButtonSize, icon: Option<Icon>) -> Resp {
        let resp = self.interact(id, r);
        if resp.hovered {
            self.cursor = CursorKind::Hand;
        }
        let h = self.hover_t(id, resp.hovered);
        let a = self.hover_t(id2(id, 1), resp.down && resp.hovered);
        let t = self.theme;
        let rad = match size {
            ButtonSize::Sm => radius::SM,
            ButtonSize::Md => radius::MD,
            ButtonSize::Lg => radius::MD,
        };
        let (bg, fg) = match kind {
            ButtonKind::Primary => {
                let base = t.accent.mix(t.accent_hover, h);
                (base.mix(t.accent_pressed, a), t.on_accent)
            }
            ButtonKind::Neutral => {
                let base = t.stroke_subtle.mix(t.stroke_default, h);
                (base.mix(t.accent_soft, a), t.ink)
            }
            ButtonKind::Ghost => (Color::TRANSPARENT.mix(t.accent_soft, math::max(h, a)), t.ink),
            ButtonKind::Danger => (t.danger.with_alpha(0.14 + 0.10 * h), t.danger),
        };
        // `.ob-btn:active { transform: scale(.98) }`
        let k = 1.0 - 0.02 * a;
        self.p.push_transform(r.center(), k, Vec2::ZERO);
        self.p.rect(r, rad, Paint::Solid(bg));
        let (style, pad) = button_metrics(size);
        let tw = if label.is_empty() { 0.0 } else { self.p.measure(&style, label) };
        let iw = if icon.is_some() { 18.0 } else { 0.0 };
        let gap = if icon.is_some() && !label.is_empty() { 8.0 } else { 0.0 };
        let total = tw + iw + gap;
        let x = r.x + math::max(pad, (r.w - total) * 0.5);
        if let Some(ic) = icon {
            self.icon(ic, Rect::new(x, r.y + (r.h - 18.0) * 0.5, 18.0, 18.0), fg);
        }
        if !label.is_empty() {
            self.p.text(Vec2::new(x + iw + gap, r.y + (r.h - style.line) * 0.5), &style, label, fg);
        }
        self.p.pop_transform();
        resp
    }

    /// Квадратная кнопка-иконка (кнопки окна `ob-wc`, чипы панели).
    pub fn icon_button(&mut self, id: Id, r: Rect, icon: Icon, danger_hover: bool) -> Resp {
        let resp = self.interact(id, r);
        let h = self.hover_t(id, resp.hovered);
        let t = self.theme;
        let bg = if danger_hover { t.danger.with_alpha(h) } else { t.accent_soft.fade(h) };
        let fg = if danger_hover && h > 0.5 {
            Color::rgb_hex(0x14161a)
        } else {
            t.ink_muted.mix(t.ink, h)
        };
        self.p.rect(r, radius::SM, Paint::Solid(bg));
        let s = if r.h <= 26.0 { 14.0 } else { 16.0 };
        self.icon(icon, r.center_box(s, s), fg);
        resp
    }

    /// Переключатель `ob-toggle` 44×26.
    pub fn toggle(&mut self, id: Id, r: Rect, on: &mut bool) -> Resp {
        if self.controls.liquid {
            return self.liquid_switch(id, r, on);
        }
        let hit = if self.touch { r.inset_xy(-4., -9.) } else { r };
        let resp = self.interact(id, hit);
        if resp.clicked {
            *on = !*on;
        }
        if resp.hovered {
            self.cursor = CursorKind::Hand;
        }
        let t = self.theme;
        let k = self.anim(id2(id, 2), if *on { 1.0 } else { 0.0 }, motion::BASE, Ease::Out);
        let bg = t.surface_sunken.mix(t.accent, k);
        let border = t.stroke_strong.mix(t.accent_line, k);
        self.p.rect_ex(r, Radii::all(radius::PILL), Paint::Solid(bg), 1.0, border);
        let knob = Rect::new(r.x + 3.0 + (r.w - 24.0) * k, r.y + (r.h - 18.0) * 0.5, 18.0, 18.0);
        self.p.shadow(knob, 9.0, Shadow::new(0.0, 1.0, 3.0, 0.0, Color::hex(0x0000004d)));
        self.p.rect(knob, 9.0, Paint::Solid(t.ink_muted.mix(t.on_accent, k)));
        resp
    }

    /// Чекбокс `ob-check` 18×18 с подписью справа.
    pub fn checkbox(&mut self, id: Id, pos: Vec2, label: &str, on: &mut bool) -> Resp {
        let w = 18.0 + if label.is_empty() { 0.0 } else { 10.0 + self.p.measure(&text::BODY_MD, label) };
        let hit = Rect::new(pos.x, pos.y, w, 20.0);
        let resp = self.interact(id, hit);
        if resp.clicked {
            *on = !*on;
        }
        let t = self.theme;
        let k = self.anim(id2(id, 2), if *on { 1.0 } else { 0.0 }, motion::BASE, Ease::Out);
        let b = Rect::new(pos.x, pos.y + 1.0, 18.0, 18.0);
        let bg = t.surface_sunken.mix(t.accent, k);
        self.p.rect_ex(b, Radii::all(radius::XS), Paint::Solid(bg), 1.5, t.stroke_strong.mix(t.accent_line, k));
        if k > 0.01 {
            self.p.push_opacity(k);
            self.icon_w(Icon::ICheck, b.center_box(12.0, 12.0), t.on_accent, 3.0 / 1.75);
            self.p.pop_opacity();
        }
        if !label.is_empty() {
            self.p.text(Vec2::new(pos.x + 28.0, pos.y), &text::BODY_MD, label, t.ink);
        }
        resp
    }

    /// Радиокнопка `ob-radio` 18×18 с подписью.
    pub fn radio(&mut self, id: Id, pos: Vec2, label: &str, selected: bool) -> Resp {
        let w = 18.0 + if label.is_empty() { 0.0 } else { 10.0 + self.p.measure(&text::BODY_MD, label) };
        let resp = self.interact(id, Rect::new(pos.x, pos.y, w, 20.0));
        let t = self.theme;
        let k = self.anim(id2(id, 2), if selected { 1.0 } else { 0.0 }, motion::BASE, Ease::Out);
        let b = Rect::new(pos.x, pos.y + 1.0, 18.0, 18.0);
        self.p.rect_ex(b, Radii::all(9.0), Paint::Solid(t.surface_sunken), 1.5, t.stroke_strong.mix(t.accent_line, k));
        if k > 0.01 {
            let d = 8.0 * k;
            self.p.rect(b.center_box(d, d), d * 0.5, Paint::Solid(t.accent_text));
        }
        if !label.is_empty() {
            self.p.text(Vec2::new(pos.x + 28.0, pos.y), &text::BODY_MD, label, t.ink);
        }
        resp
    }

    fn slider_value(&mut self, id: Id, r: Rect, v: &mut f32) -> (Resp, bool) {
        let hit = r.inset_xy(-4.0, if self.touch { -12. } else { -6. });
        let resp = self.interact(id, hit);
        let mut changed = false;
        // In a touch-scrolled form wait until we know the gesture is a
        // tap or a horizontal drag. A pan starting over volume must be silent.
        let slide = self.input.buttons.has(MouseButtons::LEFT) && (!self.touch || self.touch_scroll.is_none());
        if self.active == Some(id) && r.w > 0. && (slide || (self.touch && resp.clicked)) {
            let nv = math::clamp((self.mouse.x - r.x) / r.w, 0.0, 1.0);
            if (nv - *v).abs_f() > 1e-4 {
                *v = nv;
                changed = true;
            }
        }
        if resp.hovered || self.active == Some(id) {
            self.cursor = CursorKind::Hand;
        }
        (resp, changed)
    }

    /// Слайдер `ob-slider`: трек 6px с градиентом и бегунок 18px.
    ///
    /// Принимает: значение `v ∈ [0, 1]`. Возвращает `true`, если изменилось.
    pub fn slider(&mut self, id: Id, r: Rect, v: &mut f32) -> bool {
        let (resp, changed) = self.slider_value(id,r,v);
        if self.controls.liquid {
            self.liquid_slider(id, r, *v, resp);
            return changed;
        }
        let t = self.theme;
        let track = Rect::new(r.x, r.y + (r.h - 6.0) * 0.5, r.w, 6.0);
        self.p.rect_ex(track, Radii::all(3.0), Paint::Solid(t.surface_sunken), 1.0, t.stroke_default);
        let fill = Rect::new(track.x, track.y, math::max(track.w * *v, 6.0), 6.0);
        self.p.rect(fill, 3.0, Paint::linear(90.0, t.amb_blue, t.accent_text));
        let h = self.hover_t(id, resp.hovered || self.active == Some(id));
        let size = 18.0 + 2.0 * h;
        let thumb = Rect::new(r.x + r.w * *v - size * 0.5, r.y + (r.h - size) * 0.5, size, size);
        self.p.shadow(thumb, size * 0.5, Shadow::new(0.0, 2.0, 6.0, 0.0, Color::hex(0x00000066)));
        self.p.rect_ex(thumb, Radii::all(size * 0.5), Paint::Solid(Color::WHITE), 2.0, t.accent);
        changed
    }

    /// Сегментированный переключатель `ob-seg`.
    ///
    /// Возвращает `true`, если выбор изменился.
    pub fn segmented(&mut self, id: Id, r: Rect, options: &[&str], selected: &mut usize) -> bool {
        if self.controls.liquid {
            return self.liquid_text_segments(id, r, options, selected);
        }
        let t = self.theme;
        self.p.rect_ex(r, Radii::all(radius::MD), Paint::Solid(t.surface_sunken), 1.0, t.stroke_default);
        let inner = r.inset(3.0);
        let n = options.len().max(1) as f32;
        let w = (inner.w - 2.0 * (n - 1.0)) / n;
        let cell = |i: usize| Rect::new(inner.x + i as f32 * (w + 2.0), inner.y, w, inner.h);
        let mut changed = false;
        // Handle selection before painting. With animations disabled this
        // release frame can be the last one until the next input.
        for i in 0..options.len() {
            if self.interact(id2(id, 100 + i as u64), cell(i)).clicked && *selected != i {
                *selected = i;
                changed = true;
            }
        }
        // Плавно скользящая подложка выбранного сегмента.
        let pos = self.anim(id2(id, 3), *selected as f32, motion::BASE, Ease::Out);
        let pill = Rect::new(inner.x + pos * (w + 2.0), inner.y, w, inner.h);
        self.p.shadow(pill,radius::MD-3.,Shadow::new(0.,1.,3.,0.,t.shadow.fade(0.14)));
        self.p.rect(pill, radius::MD - 3.0, Paint::Solid(t.accent));
        for (i, opt) in options.iter().enumerate() {
            let cell = cell(i);
            let on = math::clamp(1.0 - (pos - i as f32).abs_f(), 0.0, 1.0);
            let fg = t.ink_muted.mix(t.on_accent, on);
            let style = tokens::TextStyle { face: crate::gfx::text::Face::Sans500, size: 13.0, line: 18.0, tracking: 0.0 };
            let label = self.p.ellipsize(&style, opt, (w - 6.).max(1.));
            self.p.text_in(cell, &style, &label, fg, 0.5);
        }
        changed
    }

    /// Однострочное поле ввода `ob-field` (иконка, плейсхолдер, курсор).
    ///
    /// Возвращает: [`Resp`]; `clicked` здесь означает Enter.
    pub fn text_field(&mut self, id: Id, r: Rect, edit: &mut TextEdit, placeholder: &str, icon: Option<Icon>) -> Resp {
        self.field_content(id,r,edit,placeholder,icon,true,None,None)
    }

    /// Plain text input for an app-provided frame, preserving hit testing,
    /// cursor scrolling, selection, clipboard and phone keyboard behavior.
    pub(crate) fn inline_field(&mut self, id: Id, r: Rect, edit:&mut TextEdit, placeholder:&str) -> Resp {
        self.field_content(id,r,edit,placeholder,None,false,None,None)
    }

    /// A bounded single-line field with a caller-owned horizontal offset.
    /// Pointer hit testing uses the same scroll position as the caret.
    pub(crate) fn scrolling_field(&mut self, id: Id, r: Rect, edit: &mut TextEdit,
        placeholder: &str, icon: Option<Icon>, offset: &mut f32, limit: usize) -> Resp {
        self.field_content(id, r, edit, placeholder, icon, true, None, Some((offset, limit)))
    }

    /// Inline search with the same caret, selection and clear target as
    /// a framed field. The calling surface supplies the dynamic glass.
    pub(crate) fn inline_search(&mut self, id: Id, r: Rect, edit: &mut TextEdit, placeholder: &str) -> Resp {
        self.field_content(id, r, edit, placeholder, Some(Icon::ISearch), false, None, None)
    }

    fn field_content(&mut self, id: Id, r: Rect, edit:&mut TextEdit, placeholder:&str, icon:Option<Icon>, framed:bool,
        filter:Option<&mut filtered_field::Filter<'_>>, scrolling: Option<(&mut f32, usize)>) -> Resp {
        let search = icon == Some(Icon::ISearch);
        let clear = search && !edit.text.is_empty() && r.w >= 118.;
        let erase = Rect::new(r.right()-r.h,r.y,r.h,r.h);
        let field = if clear { Rect { w:r.w-r.h, ..r } } else { r };
        let mut resp = self.interact(id, field);
        if self.touch && resp.clicked && !self.panning() { self.show_keyboard=true; }
        // A pointer release completes selection. Only Enter submits a text field.
        resp.clicked = false;
        let clear_id = id2(id,0xc3);
        let clear_resp = if clear {self.interact(clear_id,erase)} else {Resp::default()};
        if resp.hovered {
            self.cursor = CursorKind::Text;
        }
        let was_focused = self.focus == Some(id);
        if clear_resp.clicked { edit.set(""); }
        if resp.pressed || clear_resp.pressed {
            self.focus = Some(id);
        } else if self.left_pressed() && !resp.hovered && self.focus == Some(id) {
            self.focus = None;
        }
        let focused = self.focus == Some(id);
        let t = self.theme;
        let style = text::BODY_MD;
        let mut x = r.x + if framed {12.} else {2.};
        let f = self.anim(id2(id, 5), if focused { 1.0 } else { 0.0 }, motion::FAST, Ease::Soft);
        let shape = if search { r.h * 0.5 } else { radius::SM };
        let fill = t.surface_sunken.mix(t.surface_base,0.25*f).percent(0.86);
        if framed {self.p.rect_ex(r,Radii::all(shape),Paint::Solid(fill),1.,t.stroke_subtle.mix(t.focus_ring,f*0.75));}
        if search { x += 4.; }
        if f > 0.01 && !search && framed {
            self.p.rect(Rect::new(r.x+6., r.bottom()-2., (r.w-12.).max(1.), 2.), 1., Paint::Solid(t.accent_line.fade(f)));
        }
        if let Some(ic) = icon {
            self.icon(ic, Rect::new(x, r.y + (r.h - 16.0) * 0.5, 16.0, 16.0), t.ink_muted);
            x += 24.0;
        }
        let ty = r.y + (r.h - style.line) * 0.5;
        if clear && !clear_resp.clicked {
            if clear_resp.hovered { self.cursor = CursorKind::Hand; }
            let k = self.hover_t(clear_id,clear_resp.hovered);
            let side = (r.h-12.).min(24.);
            let button = erase.center_box(side,side);
            self.p.rect(button,side*0.5,Paint::Solid(t.ink.with_alpha(0.10+k*0.09)));
            self.icon(Icon::IClose,button.center_box(side*0.62,side*0.62),t.ink_muted);
        }
        let area = Rect::new(x, r.y, (field.right()-x-8.).max(1.), r.h);
        let scroll = |carets: &[f32], cursor: usize| {
            let caret = carets.get(cursor).copied().or_else(||carets.last().copied()).unwrap_or(0.);
            (caret - area.w + 4.).max(0.)
        };
        if resp.pressed || resp.down {
            let carets = self.p.fonts.caret_positions(&style, &edit.text);
            let hit_x = self.mouse.x - x + if let Some((off, _)) = scrolling.as_ref() { **off } else if resp.pressed && !was_focused { 0. } else { scroll(&carets,edit.cursor) };
            let column = carets.windows(2).position(|pair| hit_x < (pair[0] + pair[1]) * 0.5)
                .unwrap_or(carets.len().saturating_sub(1));
            if resp.pressed && !self.input.mods.shift {
                edit.anchor = column;
            }
            edit.cursor = column;
        }
        if focused && !self.keys_taken {
            if let Some(filter) = filter {
                filter.apply(edit,&self.input,&mut self.clipboard);
            } else {
                edit.apply(&self.input, &mut self.clipboard);
            }
            if self.input.pressed(Key::Enter) {
                resp.clicked = true;
            }
            self.keys_taken = true;
        }
        let managed = scrolling.is_some();
        if let Some((offset, limit)) = scrolling {
            if edit.text.len() > limit {
                edit.text.truncate(edit.text.floor_char_boundary(limit));
                let len = edit.text.chars().count();
                edit.cursor = edit.cursor.min(len);
                edit.anchor = edit.anchor.min(len);
            }
            if focused {
                let carets = self.p.fonts.caret_positions(&style, &edit.text);
                let current = carets[edit.cursor.min(carets.len() - 1)];
                let width = (area.w - 3.).max(0.);
                let max = (carets.last().copied().unwrap_or(0.) - width).max(0.);
                *offset = (*offset).max(current - width).min(current).min(max);
                x -= *offset;
            } else {
                *offset = 0.;
            }
        }
        self.push_clip(area, 0.0);
        let carets = self.p.fonts.caret_positions(&style, &edit.text);
        if focused && !managed { x -= scroll(&carets,edit.cursor); }
        if edit.text.is_empty() {
            self.p.text(Vec2::new(x, ty), &style, placeholder, t.ink_faint);
        } else {
            let (a, b) = (edit.cursor.min(edit.anchor), edit.cursor.max(edit.anchor));
            if a != b && focused {
                let sx = x + carets[a.min(carets.len() - 1)];
                let ex = x + carets[b.min(carets.len() - 1)];
                self.p.rect(Rect::new(sx, ty, ex - sx, style.line), radius::XS, Paint::Solid(t.selection_bg));
            }
            self.p.text(Vec2::new(x, ty), &style, &edit.text, t.ink);
        }
        if focused {
            let cx = x + carets[edit.cursor.min(carets.len() - 1)];
            let blink = ((self.now * 1.0 / 1.1).fract_f() < 0.56) || !self.look.animations;
            if self.look.animations { self.anims.mark_active(); }
            if blink {
                self.p.rect(Rect::new(cx, ty + 1.0, 1.5, style.line - 2.0), 0.0, Paint::Solid(t.accent_text));
            }
        }
        self.pop_clip();
        resp
    }

    /// Тег `ob-tag` (капсула 22px). Возвращает его ширину.
    pub fn tag(&mut self, pos: Vec2, label: &str) -> f32 {
        let t = self.theme;
        let w = self.p.measure(&text::LABEL_SM, label) + 20.0;
        let r = Rect::new(pos.x, pos.y, w, 22.0);
        self.p.rect_ex(r, Radii::all(11.0), Paint::Solid(t.accent_soft), 1.0, t.stroke_default);
        self.p.text_in(r, &text::LABEL_SM, label, t.ink, 0.5);
        w
    }

    /// Триггер выпадающего списка `ob-select`; по клику открывает меню.
    ///
    /// Возвращает: `Some(i)` — в этом кадре выбран вариант `i`.
    pub fn select(&mut self, id: Id, r: Rect, options: &[&str], selected: usize) -> Option<usize> {
        let label = options.get(selected).copied().unwrap_or("");
        self.select_generated(id, r, label, false, |_| {
            options.iter().enumerate().map(|(i, o)| MenuItem::new(o, None).checked(i == selected)).collect()
        })
    }

    /// Materialize an expensive menu only when it is explicitly opened.
    pub(crate) fn select_generated(
        &mut self, id: Id, r: Rect, label: &str, open_requested: bool,
        build: impl FnOnce(&Ui) -> Vec<MenuItem>,
    ) -> Option<usize> {
        let resp = self.interact(id, r);
        let open = self.popup_open_for(id);
        let h = self.hover_t(id, resp.hovered || open);
        let t = self.theme;
        self.p.rect(r, radius::MD, Paint::Solid(t.stroke_subtle.mix(t.stroke_default, h)));
        self.p.text_in(Rect::new(r.x + 12.0, r.y, r.w - 40.0, r.h), &text::BODY_MD, label, t.ink, 0.0);
        self.icon(Icon::IChevD, Rect::new(r.right() - 28.0, r.y + (r.h - 16.0) * 0.5, 16.0, 16.0), t.ink_muted);
        if resp.clicked || open_requested {
            let items = build(self);
            if !items.is_empty() {
                self.open_keyboard_popup(id, Vec2::new(r.x, r.bottom() + 6.0), r.w, items);
            }
        }
        self.take_popup_result(id)
    }

    /// Пункт боковой навигации `ob-nav` (34px).
    pub fn nav_item(&mut self, id: Id, r: Rect, icon: Option<Icon>, label: &str, on: bool) -> Resp {
        let resp = self.interact(id, r);
        let h = self.hover_t(id, resp.hovered);
        let s = self.anim(id2(id, 9), if on { 1.0 } else { 0.0 }, motion::FAST, Ease::Soft);
        let t = self.theme;
        let bg = t.stroke_subtle.fade(h * (1.0 - s)).mix(t.accent_soft, s);
        self.p.rect(r, radius::SM, Paint::Solid(bg));
        if s > 0.001 {
            self.p.rect(Rect::new(r.x,r.center().y-9.*s,3.5,18.*s),2.,Paint::Solid(t.accent_line.fade(s)));
        }
        let fg = t.ink;
        let ic = t.ink_muted.mix(t.accent_text, s);
        let mut x = r.x + 12.0;
        if let Some(i) = icon {
            self.icon(i, Rect::new(x, r.y + (r.h - 18.0) * 0.5, 18.0, 18.0), ic);
            x += 30.0;
        }
        let width = (r.right()-x-8.).max(1.);
        let label = self.p.ellipsize(&text::LABEL_MD,label,width);
        self.p.text_in(Rect::new(x, r.y, width, r.h), &text::LABEL_MD, &label, fg, 0.0);
        resp
    }

    /// Пункт меню-поповера; возвращает true при клике.
    fn menu_row(&mut self, id: Id, r: Rect, item: &MenuItem, kbd_w: f32, focus: Option<bool>, gutter: bool) -> bool {
        let resp = self.interact(id, r);
        let t = self.theme;
        let h = if item.disabled { 0.0 } else { self.hover_t(id, focus.unwrap_or(resp.hovered)) };
        let bg = if item.danger { t.danger.with_alpha(0.16 * h) } else { t.accent_soft.fade(h) };
        self.p.rect(r, radius::SM, Paint::Solid(bg));
        if item.disabled && !item.informational {
            self.p.push_opacity(0.45);
        }
        let fg = if item.danger { t.danger } else { item.color.unwrap_or(t.ink) };
        let ic = if item.danger { t.danger } else { item.icon_color.unwrap_or(t.ink_muted.mix(t.accent_text, h)) };
        let mut x = r.x + 12.0;
        let trailing_check = item.checked && (item.image.is_some() || item.icon.is_some());
        if item.checked && !trailing_check {
            self.icon(Icon::ICheck, Rect::new(x, r.y + (r.h - 16.0) * 0.5, 16.0, 16.0), t.accent_text);
        } else if item.image.as_deref().is_some_and(|name|
            crate::apps::icon_pack::library::draw(self,name,Rect::new(x, r.center().y-10.,20.,20.))) {
            // The common icon gutter also keeps custom bitmaps aligned.
        } else if let Some(i) = item.icon {
            self.icon(i, Rect::new(x, r.y + (r.h - 18.0) * 0.5, 18.0, 18.0), ic);
        }
        if gutter || item.checked || item.icon.is_some() || item.image.is_some() {
            x += 30.0;
        }
        let suffix = if !item.children.is_empty() { Some(Icon::IChevR) }
            else if trailing_check { Some(Icon::ICheck) } else { None };
        let room = if suffix.is_some() { 26. } else { kbd_w };
        let width = (r.right() - x - room - 12.).max(0.);
        self.p.text_in(Rect::new(x, r.y, width, r.h), &text::BODY_MD, &item.label, fg, 0.0);
        if let Some(mark) = suffix {
            self.icon(mark, Rect::new(r.right()-26., r.center().y-8.,16.,16.),
                if item.checked { t.accent_text } else { ic });
        } else if let Some(k) = item.kbd {
            let st = tokens::TextStyle { face: crate::gfx::text::Face::Mono400, size: 12.0, line: 16.0, tracking: 0.0 };
            self.p.text_in(Rect::new(r.right() - kbd_w - 12.0, r.y, kbd_w, r.h), &st, k, t.ink_muted, 1.0);
        }
        if item.disabled && !item.informational {
            self.p.pop_opacity();
        }
        resp.clicked && !item.disabled
    }

    /// Рисует открытое меню (вызывается оболочкой поверх всего).
    pub fn draw_popup(&mut self) {
        if self.app_popup_live == Some(false) { self.popup = None; }
        // Move the vector out only for this draw. Cloning it would allocate
        // one String per row on every frame, including invisible rows.
        let Some(popup) = self.popup.take() else { return };
        let screen = self.monitor_at(popup.at);
        let t = self.theme;
        let row_h = if self.touch { 46. } else { 36. };
        // menu_row aligns every label to the same icon column. Include it
        // for the widest label even when the checkmark is on a shorter row.
        let app_menu = self.app_popup_live.is_some();
        let gutter = !app_menu && popup.items.iter().any(|it| it.checked || it.icon.is_some() || it.image.is_some());
        let (label_w, kbd_w, content_h) = *self.popup_extent.get_or_insert_with(|| {
            let st_kbd = tokens::TextStyle {
                face: crate::gfx::text::Face::Mono400, size: 12.0, line: 16.0, tracking: 0.0,
            };
            let (mut label, mut kbd, mut height) = (0_f32, 0_f32, 0_f32);
            for item in &popup.items {
                if item.separator {
                    height += 9.;
                    continue;
                }
                height += row_h;
                label = label.max(self.p.measure(&text::BODY_MD, &item.label));
                if !item.children.is_empty() || (item.checked && (item.image.is_some() || item.icon.is_some())) {
                    kbd = kbd.max(26.);
                } else if let Some(key) = item.kbd {
                    kbd = kbd.max(self.p.measure(&st_kbd, key));
                }
            }
            (label + if gutter { 30. } else { 0. }, kbd, height)
        });
        let mut h = content_h + 12.;
        h = h.min(408.).min((screen.h - 16.).max(12.));
        let w = if app_menu { popup.min_w } else { math::max(popup.min_w, math::max(220.0, label_w + kbd_w + 60.0)) }.min((screen.w-16.).max(0.));
        let mut x = popup.at.x;
        let mut y = popup.at.y;
        if x + w > screen.right() - 8.0 {
            x = screen.right() - 8.0 - w;
        }
        if y + h > screen.bottom() - 8.0 {
            y = math::max(screen.y+8.0, popup.at.y - h - 6.0);
        }
        let y = y.clamp(screen.y + 8., (screen.bottom() - h - 8.).max(screen.y + 8.));
        let r = Rect::new(x.max(screen.x + 8.), y, w, h);
        let branching = popup.items.iter().any(|it| !it.children.is_empty());
        if branching && self.branch.as_ref().is_some_and(|b| b.compact) {
            if self.draw_branch(&popup, screen, r, row_h, self.popup_scroll) {
                self.popup = Some(popup);
            }
            return;
        }
        self.layer(LAYER_POPUP, r);
        let k = self.anims.get(id2(popup.owner, 0x77), self.now).unwrap_or(1.0);
        if !self.anims.finished(id2(popup.owner, 0x77), self.now) {
            self.anims.mark_active();
        }
        // `ob-pop`: из translateY(6px) scale(.97) и прозрачности.
        self.p.push_opacity(k);
        self.p.push_transform(Vec2::new(r.center().x, r.y), 0.97 + 0.03 * k, Vec2::new(0.0, 6.0 * (1.0 - k)));
        self.paint_menu_panel(r, branching);
        let viewport = r.inset(6.);
        let mut target = self.popup_scroll;
        if core::mem::take(&mut self.popup_reveal) {
            if let Some(index) = self.popup_keyboard_row {
                let top: f32 = popup.items[..index].iter().map(|it| if it.separator { 9. } else { row_h }).sum();
                target = target.min(top).max(top + row_h - viewport.h);
            }
        }
        let offset = self.scroll(id2(popup.owner, 0x78), viewport, content_h, &mut target);
        self.popup_scroll = target;
        self.push_clip(viewport, 0.);
        // A menu anchored near an edge can open underneath a stationary
        // pointer. Never highlight a different action from the Enter target.
        let moved = core::mem::replace(&mut self.popup_pointer, self.mouse) != self.mouse;
        let mut yy = r.y + 6.0 - offset;
        // A keyboard menu can be opened before its first layer has been
        // recorded. Use this frame's bounds when reconciling hover.
        if self.popup_keyboard_row.is_some() && (self.left_pressed() || (moved && !self.touch))
            && viewport.contains(self.mouse) && self.unobscured(LAYER_POPUP) {
            let mut top = yy;
            for (i, item) in popup.items.iter().enumerate() {
                let height = if item.separator { 9. } else { row_h };
                if top > self.mouse.y { break; }
                if self.mouse.y < top + height {
                    if !item.separator && !item.disabled { self.popup_keyboard_row = Some(i); }
                    break;
                }
                top += height;
            }
        }
        let mut chosen = None;
        let mut hover = None;
        for (i, it) in popup.items.iter().enumerate() {
            if yy > viewport.bottom() { break; }
            if yy + row_h < viewport.y {
                yy += if it.separator { 9. } else { row_h };
                continue;
            }
            if it.separator {
                self.p.rect(Rect::new(r.x + 12.0, yy + 4.0, r.w - 24.0, 1.0), 0.0, Paint::Solid(t.stroke_subtle));
                yy += 9.0;
                continue;
            }
            let row = Rect::new(r.x + 6.0, yy + 1.0, (r.w - if content_h > viewport.h { 22. } else { 12. }).max(0.), (row_h - 2.).max(0.));
            self.push_clip(row, 0.);
            if branching && !it.disabled && self.hovering(row) { hover = Some(i); }
            let selected = self.branch.as_ref().map(|b| b.parent).or(self.popup_keyboard_row);
            if self.menu_row(id2(popup.owner, 0x1000 + i as u64), row, it, kbd_w, selected.map(|row| row == i), gutter) {
                chosen = Some(i);
            }
            self.pop_clip();
            yy += row_h;
        }
        self.pop_clip();
        self.p.pop_transform();
        self.p.pop_opacity();
        if branching {
            self.choose_branch(&popup, hover, &mut chosen, moved);
            if chosen.is_none() && self.branch.is_some() {
                if self.draw_branch(&popup, screen, r, row_h, offset) {
                    self.popup = Some(popup);
                }
                return;
            }
        }
        if let Some(i) = chosen {
            self.popup_result = Some((popup.owner, i, None));
            self.anims.mark_active();
            self.popup = None;
        } else if self.now != popup.opened
            && (self.left_pressed() || self.right_pressed()) && !r.contains(self.mouse) {
            // Opening at the screen edge can relocate the menu above the
            // cursor. The press that opened it is not an outside dismissal.
            self.popup = None;
        } else if self.input.pressed(Key::Escape) {
            self.popup = None;
            self.keys_taken = true;
        } else {
            self.popup = Some(popup);
        }
    }

    fn touch_offset(&mut self, key: Id, viewport: Rect, max: f32, target: &mut f32) -> bool {
        if self.left_pressed() && max > 0. && self.hovering(viewport) {
            self.touch_scroll=Some(TouchScroll {
                owner:key, start:self.mouse,last:self.mouse,last_time:self.now,
                claimed:false,velocity:0.,
            });
        }
        let Some(state)=self.touch_scroll.as_ref().filter(|s|s.owner==key) else {return false};
        let released=self.left_released();
        let touching=self.input.buttons.has(MouseButtons::LEFT);
        if max <= 0. || (!touching && !released && (!state.claimed || self.now-state.last_time > 0.25)) {
            self.touch_scroll=None;
            return false;
        }
        let mut s=self.touch_scroll.take().unwrap();
        let dt=((self.now-s.last_time) as f32).clamp(0.001,0.10);
        s.last_time=self.now;
        if touching || released {
            let dist=self.mouse.sub(s.start);
            if !s.claimed && dist.length() > 9. {
                // Horizontal sliders, text selections and card actions win
                // horizontal drags. A vertical pan cancels the pending click.
                if dist.y.abs() <= dist.x.abs()*1.15 { return false; }
                s.claimed=true;
                self.active=Some(id2(key,0xb1));
                self.last_click=None;
            }
            if !s.claimed {
                if touching { self.touch_scroll=Some(s); }
                return false;
            }
            let delta=s.last.y-self.mouse.y;
            *target=(*target+delta).clamp(0.,max);
            if delta.abs()>=0.5 || !released {
                let velocity=(delta/dt).clamp(-3100.,3100.);
                s.velocity=0.38*s.velocity+0.62*velocity;
            }
            s.last=self.mouse;
        } else {
            let decay=libm::expf(-8.5*dt);
            *target=(*target+s.velocity*(1.-decay)/8.5).clamp(0.,max);
            s.velocity*=decay;
        }
        let glide=self.look.animations && *target > 0. && *target < max && s.velocity.abs()>12.;
        if !touching && glide { self.anims.mark_active(); }
        if touching || glide { self.touch_scroll=Some(s); }
        true
    }

    /// An old offset cannot be interpolated into unrelated search results.
    pub(crate) fn reset_scroll(&mut self, id: Id) {
        self.anims.remove(id2(id, 0x5c));
    }

    /// Вертикальная прокрутка: обрабатывает колесо над `viewport` и
    /// возвращает плавное смещение содержимого (px).
    ///
    /// Принимает: id, видимую область, полную высоту содержимого,
    /// целевое смещение (хранится у вызывающего).
    pub fn scroll(&mut self, id: Id, viewport: Rect, content_h: f32, target: &mut f32) -> f32 {
        let max = math::max(0.0, content_h - viewport.h);
        if self.hovering(viewport) && self.input.wheel.y != 0.0 {
            *target += self.input.wheel.y;
        }
        *target = math::clamp(*target, 0.0, max);
        let track = id2(id,0x5c);
        let mut direct = self.touch && self.touch_offset(id,viewport,max,target);
        if max <= 0.5 || viewport.h < 12. { return self.anim(track,*target,0.,Ease::Out); }
        let bar_h = (viewport.h*viewport.h/content_h).max(24.).min(viewport.h);
        let travel = viewport.h-bar_h;
        let grab = id2(id,0x5e);
        let hit = Rect::new(viewport.right()-10.,viewport.y,10.,viewport.h);
        let mut over = false;
        if !self.touch && travel > 0. {
            let resp = self.interact(grab,hit);
            over = resp.hovered || resp.down;
            if over { self.cursor=CursorKind::Hand; }
            if resp.pressed {
                let visible = self.anims.get(track,self.now).unwrap_or(*target).clamp(0.,max);
                let pos = self.mouse.y-viewport.y-travel*(visible/max);
                // Clicking the track centres the thumb, while grabbing the thumb
                // preserves the exact point under the pointer.
                self.scroll_grab = Some((grab,if (0.0..bar_h).contains(&pos){pos}else{bar_h/2.}));
            }
            if let Some((_,at)) = self.scroll_grab.filter(|(owner,_)|*owner==grab && self.active==Some(grab)) {
                *target = ((self.mouse.y-viewport.y-at)/travel).clamp(0.,1.)*max;
                direct=true;
            }
        }
        let v = self.anim(track,*target,if direct { 0. } else { motion::BASE },Ease::Out).min(max);
        let y = viewport.y+travel*(v/max);
        let a = self.hover_t(id2(id, 0x5d), self.hovering(viewport) || over);
        let grab_t=self.hover_t(grab,over);
        let w=4.+3.*grab_t;
        self.p.rect(
            Rect::new(viewport.right()-2.-w,y+2.,w,bar_h-4.),w*0.5,
            Paint::Solid(self.theme.ink_muted.with_alpha(0.25+0.25*a+0.32*grab_t)),
        );
        v
    }

    /// Whether a contact or its momentum currently controls a viewport.
    pub fn panning(&self) -> bool {
        self.touch_scroll.as_ref().is_some_and(|s|s.claimed)
    }

    /// Подсказка рядом с элементом (`ob-dock__tip`).
    pub fn show_tooltip(&mut self, text: &str, anchor: Rect) {
        if self.touch || self.popup.is_some() || self.active.is_some(){return;}
        self.tooltip = Some((String::from(text), anchor));
    }

    /// Рисует подсказку (вызывается оболочкой поверх всего).
    pub fn draw_tooltip(&mut self) {
        let Some((txt,anchor))=self.tooltip.as_ref().filter(|_|self.popup.is_none() && self.active.is_none()) else {
            self.tip_tag = None;
            return;
        };
        let tag=id2(id(txt),self.hot.unwrap_or(0));
        let fade = id("tooltip-fade");
        if self.tip_tag != Some(tag) {
            self.tip_tag = Some(tag);
            // Дождаться наведения 240 мс независимо от длительности самого перехода.
            self.anims.start(fade, 0., 1., motion::FAST, Ease::Linear, self.now + 0.24);
        }
        let factor = self.anims.get(fade, self.now).unwrap_or(1.);
        if factor<1. {self.anims.mark_active();}
        if factor<=0.{return}
        let t = self.theme;
        let screen=self.monitor_at(anchor.center());
        let limit=(screen.w-36.).max(1.);
        let txt=self.p.ellipsize(&text::LABEL_SM,txt,limit);
        let w = self.p.measure(&text::LABEL_SM, &txt) + 20.;
        let x=(anchor.center().x-w*0.5).clamp(screen.x+8.,(screen.right()-w-8.).max(screen.x+8.));
        let above=anchor.y>=screen.y+44.;
        let y=if above{anchor.y-36.+3.*(1.-factor)}else{anchor.bottom()+10.-3.*(1.-factor)};
        let r=Rect::new(x,y.clamp(screen.y+6.,(screen.bottom()-30.).max(screen.y+6.)),w,24.);
        let style = self.menu_style();
        let sh = self.menu_shadow();
        self.p.push_opacity(factor);
        self.p.glass(r, radius::MD, &style, &sh);
        self.p.text_in(r, &text::LABEL_SM, &txt, t.ink, 0.5);
        self.p.pop_opacity();
    }
}

impl Default for Ui {
    fn default() -> Self {
        Ui::new()
    }
}

fn button_metrics(size: ButtonSize) -> (tokens::TextStyle, f32) {
    match size {
        ButtonSize::Sm => (text::LABEL_SM, 12.0),
        ButtonSize::Md => (text::LABEL_MD, 16.0),
        ButtonSize::Lg => (tokens::TextStyle { face: crate::gfx::text::Face::Sans500, size: 16.0, line: 24.0, tracking: 0.0 }, 24.0),
    }
}

/// Высота кнопки для размера.
pub fn button_height(size: ButtonSize) -> f32 {
    match size {
        ButtonSize::Sm => 28.0,
        ButtonSize::Md => 36.0,
        ButtonSize::Lg => 44.0,
    }
}

/// Мелкие числовые помощники для `no_std`.
pub trait FloatExt {
    /// Модуль.
    fn abs_f(self) -> f32;
    /// Дробная часть.
    fn fract_f(self) -> f32;
}

impl FloatExt for f32 {
    fn abs_f(self) -> f32 {
        math::abs(self)
    }
    fn fract_f(self) -> f32 {
        self - math::floor(self)
    }
}

impl FloatExt for f64 {
    fn abs_f(self) -> f32 {
        math::abs(self as f32)
    }
    fn fract_f(self) -> f32 {
        (self - libm::floor(self)) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{KeyEvent, Modifiers};

    fn frame_input(mouse: Vec2, buttons: u8, time: f64) -> FrameInput {
        FrameInput { width: 400, height: 300, scale: 1.0, time, mouse: Some(mouse), buttons: MouseButtons(buttons), ..Default::default() }
    }

    #[test]
    fn motion_off_updates_classic_selection_on_the_release_frame() {
        let mut ui = Ui::new();
        ui.look.animations = false;
        ui.controls.liquid = false;
        let mut selected = 0;
        for (i, buttons) in [0, MouseButtons::LEFT, 0].into_iter().enumerate() {
            ui.begin(&frame_input(Vec2::new(255., 32.), buttons, i as f64 * 0.1));
            assert_eq!(ui.segmented(11, Rect::new(5., 8., 300., 46.),
                &["Calm", "Standard", "Fast"], &mut selected), i == 2);
            assert_eq!(selected, if i == 2 { 2 } else { 0 });
            assert_eq!(ui.anims.get(id2(11, 3), ui.now), Some(selected as f32));
            ui.end();
        }
    }

    #[test]
    fn motion_pace_scales_both_kinds_of_track_once_on_desktop_and_phone() {
        for touch in [false, true] {
            for (pace, seconds) in [
                (MotionPace::Standard, 1.0), (MotionPace::Fast, 0.70), (MotionPace::Calm, 1.40),
            ] {
                let mut ui = Ui::new();
                ui.touch = touch;
                ui.look.motion_pace = pace;
                ui.begin(&frame_input(Vec2::ZERO, 0, 0.));
                assert_eq!(ui.anims.speed, seconds);
                ui.anim(1, 0., 1., Ease::Linear);
                ui.anim(1, 1., 1., Ease::Linear);
                ui.anims.start(2, 0., 1., 1., Ease::Linear, 0.);
                ui.end();
                ui.begin(&frame_input(Vec2::ZERO, 0, f64::from(seconds) / 2.));
                assert_eq!(ui.anim(1, 1., 1., Ease::Linear), 0.5);
                assert_eq!(ui.anims.get(2, ui.now), Some(0.5));
                ui.end();
                ui.look.animations = false;
                ui.begin(&frame_input(Vec2::ZERO, 0, f64::from(seconds) * 0.6));
                assert_eq!(ui.anims.speed, 0.);
                ui.end();
                ui.look.animations = true;
                ui.begin(&frame_input(Vec2::ZERO, 0, f64::from(seconds) * 0.7));
                assert_eq!(ui.anims.speed, seconds);
                assert_eq!(ui.anim(1, 1., 1., Ease::Linear), 1.);
                assert_eq!(ui.anims.get(2, ui.now), Some(1.));
                assert!(ui.anims.finished(2, ui.now));
                ui.end();
            }
        }
    }

    #[test]
    fn tooltip_pace_changes_only_the_fade_and_never_replays_a_finished_tip() {
        for pace in [MotionPace::Standard, MotionPace::Fast, MotionPace::Calm] {
            let mut ui = Ui::new();
            ui.look.motion_pace = pace;
            let mut step = |time, animations| {
                ui.look.animations = animations;
                ui.begin(&frame_input(Vec2::ZERO, 0, time));
                let before = ui.p.instance_count();
                ui.show_tooltip("Tip", Rect::new(20., 20., 40., 20.));
                ui.draw_tooltip();
                ui.end();
                (ui.p.instance_count() > before, ui.anims.take_active())
            };
            assert_eq!(step(0., true), (false, true));
            assert_eq!(step(0.23, true), (false, true));
            assert_eq!(step(0.25, true), (true, true));
            assert_eq!(step(0.35, true), (true, pace != MotionPace::Fast));
            assert_eq!(step(0.36, false), (true, false));
            assert_eq!(step(0.37, true), (true, false));
        }
    }

    #[test]
    fn track_drag_preserves_grab_point_and_owns_release_outside_list() {
        let mut ui=Ui::new();
        let mut offset=200.;
        let mut sample=|x,y,down,time|{
            ui.begin(&frame_input(Vec2::new(x,y), if down {MouseButtons::LEFT}else{0},time));
            let area=Rect::new(0.,0.,400.,300.);
            ui.layer(1,area);
            let v=ui.scroll(id("list"),area,900.,&mut offset);
            let activated=ui.interact(id("row"),area).clicked;
            ui.end();
            assert!(!activated);
            v
        };
        assert_eq!(sample(396.,80.,false,1.),200.);
        assert!((sample(396.,80.,true,1.1)-200.).abs()<0.01);
        assert!((sample(226.,120.,true,1.2)-320.).abs()<0.01);
        assert_eq!(sample(411.,359.,false,1.3),600.);
        assert_eq!(sample(396.,8.,true,1.4),0.);
        assert_eq!(sample(396.,8.,false,1.5),0.);
    }

    #[test]
    fn slider_waits_for_pan_decision_and_accepts_taps_and_horizontal_drags() {
        let mut ui = Ui::new();
        ui.touch = true;
        let mut offset=200.;
        let mut volume=0.4;
        let mut sample=|x,y,down,time|{
            ui.begin(&frame_input(Vec2::new(x,y), if down {MouseButtons::LEFT}else{0},time));
            ui.layer(1,ui.screen());
            ui.scroll(id("list"),ui.screen(),900.,&mut offset);
            ui.slider(id("vol"),Rect::new(20.,75.,200.,20.),&mut volume);
            ui.end();
            volume
        };
        sample(180.,80.,false,1.);
        assert_eq!(sample(180.,80.,true,1.1),0.4);
        assert_eq!(sample(181.,38.,true,1.2),0.4);
        assert_eq!(sample(181.,12.,false,1.3),0.4);
        assert_eq!(sample(120.,83.,true,1.4),0.4);
        assert_eq!(sample(120.,83.,false,1.5),0.5);
        sample(120.,83.,true,1.6);
        assert_eq!(sample(180.,80.,true,1.7),0.8);
        assert_eq!(sample(185.,80.,false,1.8),0.825);
    }

    #[test]
    fn tapping_clear_cancels_only_after_release_and_keeps_search_focus() {
        let mut ui=Ui::new();
        let mut field=TextEdit::new("Длинная строка поиска");
        for (x,down,cleared) in [(213.,false,false),(213.,true,false),(110.,false,false),
            (213.,true,false),(213.,false,true)] {
            ui.begin(&frame_input(Vec2::new(x,48.), if down {MouseButtons::LEFT}else{0},ui.now+0.1));
            ui.layer(1,ui.screen());
            let r=Rect::new(30.,30.,200.,36.);
            let resp=ui.text_field(id("term"),r,&mut field,"",Some(Icon::ISearch));
            assert!(!resp.clicked);
            assert_eq!(field.text.is_empty(),cleared);
            ui.end();
        }
        assert_eq!(ui.focus,Some(id("term")));
        assert_eq!((field.cursor,field.anchor),(0,0));
    }

    #[test]
    fn search_accepts_typing_after_pointer_release_and_submits_only_on_enter() {
        for touch in [false, true] {
            let mut ui = Ui::new();
            ui.touch = touch;
            let mut value = TextEdit::default();
            for (index, buttons) in [0, MouseButtons::LEFT, 0, 0, 0].into_iter().enumerate() {
                let mut input = frame_input(Vec2::new(96., 40.), buttons, 1. + index as f64 * 0.1);
                if index == 3 {
                    input.text.push_str("tokyo");
                } else if index == 4 {
                    input.keys.push(KeyEvent { key: Key::Enter, down: true, mods: Modifiers::default() });
                }
                ui.begin(&input);
                ui.layer(1, ui.screen());
                let submitted = ui.text_field(id("city"), Rect::new(20., 20., 210., 40.),
                    &mut value, "", Some(Icon::ISearch)).clicked;
                assert_eq!(submitted, index == 4);
                ui.end();
            }
            assert_eq!(value.text, "tokyo");
        }
    }

    #[test]
    fn first_click_uses_the_visible_text_before_focus_scrolls_it() {
        let mut ui = Ui::new();
        let mut value = TextEdit::new("A long line of text in a narrow field");
        for (button,time) in [(0, 1.), (MouseButtons::LEFT, 1.1)] {
            ui.begin(&frame_input(Vec2::new(33., 32.), button, time));
            ui.layer(1,ui.screen());
            ui.text_field(id("example"), Rect::new(20., 15., 94., 36.), &mut value, "", None);
            ui.end();
        }
        assert_eq!(ui.focus,Some(id("example")));
        assert_eq!(value.cursor,0);
        assert_eq!(value.anchor,0);
    }

    #[test]
    fn phone_pans_before_inertia_and_never_clicks_through_the_list() {
        let mut ui=Ui::new();
        ui.touch=true;
        let mut target=0.;
        let mut sample=|x,y,down,time|{
            ui.begin(&frame_input(Vec2::new(x,y), if down {MouseButtons::LEFT}else{0},time));
            let area=Rect::new(0.,0.,400.,300.);
            ui.layer(1,area);
            let offset=ui.scroll(id("list"),area,1000.,&mut target);
            let clicked=ui.interact(id("item"),area).clicked;
            ui.end();
            (offset,clicked,ui.panning())
        };
        sample(100.,180.,false,1.);
        sample(100.,180.,true,1.1);
        assert_eq!(sample(100.,175.,true,1.12),(0.,false,false));
        assert_eq!(sample(100.,120.,true,1.14),(60.,false,true));
        assert_eq!(sample(100.,80.,false,1.16),(100.,false,true));
        let (after,click,glide)=sample(100.,80.,false,1.18);
        assert!(after>100. && after<=700. && !click && glide);
        assert_eq!(sample(100.,80.,true,1.2),(after,false,false));
        assert_eq!(sample(100.,80.,false,1.23),(after,true,false));
        sample(100.,80.,true,1.3);
        assert_eq!(sample(180.,82.,true,1.35),(after,false,false));
        assert_eq!(sample(190.,92.,true,1.4),(after,false,false));
    }

    #[test]
    fn popup_submenu_keeps_the_owner_and_returns_a_single_leaf() {
        let mut ui = Ui::new();
        let owner = id("tags");
        let mouse = Vec2::new(380., 270.);
        ui.begin(&frame_input(mouse, 0, 1.));
        ui.open_keyboard_popup(owner, Vec2::new(18., 15.), 225., alloc::vec![
            MenuItem::new("Tags", None).submenu(alloc::vec![
                MenuItem::new("First", None), MenuItem::sep(), MenuItem::new("Last", None),
            ]),
        ]);
        ui.draw_popup();
        ui.end();
        for (i, key) in [Key::Right, Key::Left, Key::Right, Key::Down, Key::Enter].into_iter().enumerate() {
            let mut input = frame_input(mouse, 0, 2. + i as f64);
            input.keys.push(KeyEvent { key, down: true, mods: Modifiers::default() });
            ui.begin(&input);
            ui.route_popup_keyboard();
            ui.draw_popup();
            ui.end();
        }
        assert_eq!(ui.take_popup_path(id("other")), None);
        assert_eq!(ui.take_popup_path(owner), Some((0, Some(2))));
        assert_eq!(ui.take_popup_path(owner), None);
        assert!(!ui.popup_open_for(owner));
    }

    #[test]
    fn popup_uses_one_selection_for_pointer_and_keyboard() {
        let mut ui=Ui::new();
        let mouse=Vec2::new(46.,106.);
        let owner=id("media");
        ui.begin(&frame_input(mouse,0,1.));
        ui.open_keyboard_popup(owner, Vec2::new(14.,10.),228.,
            (0..4).map(|_|MenuItem::new("Action",None)).collect());
        ui.draw_popup();
        ui.end();
        for (i,(y,key,row)) in [(106.,None,0),(107.,None,2),(107.,Some(Key::Up),1),(107.,None,1)]
            .into_iter().enumerate() {
            let mut f=frame_input(Vec2::new(mouse.x,y),0,2.+i as f64);
            if let Some(key)=key { f.keys.push(KeyEvent{key,down:true,mods:Modifiers::default()}); }
            ui.begin(&f);
            ui.route_popup_keyboard();
            ui.draw_popup();
            ui.end();
            assert_eq!(ui.popup_keyboard_row,Some(row));
        }
    }

    #[test]
    fn popup_gutter_keeps_long_labels_stable_and_scrolls_on_narrow_screens() {
        let mut ui = Ui::new();
        ui.look.animations = false;
        let owner = id("speed-menu");
        let label = "Сохранять высоту звука";
        let rows = |checked| {
            let mut items: Vec<_> = (0..8).map(|i| MenuItem::new("1.25×", None).checked(i == 4)).collect();
            items.push(MenuItem::sep());
            items.push(MenuItem::new(label, None).checked(checked));
            items
        };
        let mouse = Vec2::new(30., 30.);
        let mut previous = None;
        for (i, enabled) in [true, false, true].into_iter().enumerate() {
            ui.begin(&frame_input(mouse, 0, 1. + i as f64));
            ui.open_keyboard_popup(owner, Vec2::new(390., 278.), 218., rows(enabled));
            ui.draw_popup();
            let (layer, area) = *ui.layers_cur.last().unwrap();
            assert_eq!(layer, LAYER_POPUP);
            assert!(area.w >= ui.p.measure(&text::BODY_MD, label) + 90.);
            if let Some(before) = previous {
                assert_eq!(area, before);
            }
            previous = Some(area);
            ui.end();
        }
        ui.touch = true;
        for (i, key) in [Key::End, Key::Home].into_iter().enumerate() {
            let mut input = frame_input(mouse, 0, 5. + i as f64);
            input.width = 194;
            input.height = 215;
            input.keys.push(KeyEvent { key, down: true, mods: Modifiers::default() });
            ui.begin(&input);
            if i == 0 {
                ui.open_keyboard_popup(owner, Vec2::new(193., 214.), 218., rows(false));
            }
            ui.route_popup_keyboard();
            ui.draw_popup();
            let (_, area) = *ui.layers_cur.last().unwrap();
            assert!(area.x >= 8. && area.y >= 8. && area.right() <= 186. && area.bottom() <= 207.);
            if key == Key::End {
                assert_eq!(ui.popup_keyboard_row, Some(9));
                assert_eq!(ui.popup_scroll, 9. * 46. + 9. - area.inset(6.).h);
            } else {
                assert_eq!(ui.popup_keyboard_row, Some(0));
                assert_eq!(ui.popup_scroll, 0.);
            }
            ui.end();
        }
    }

    #[test]
    fn long_popups_show_the_checked_row_then_scroll_and_wrap_with_keyboard() {
        let mut ui = Ui::new();
        ui.look.animations = false;
        let mouse = Vec2::new(60., 60.);
        ui.begin(&frame_input(mouse, 0, 1.));
        let items = (0..32).map(|i| MenuItem::new("Region", None).checked(i == 31)).collect();
        ui.open_keyboard_popup(id("region"), Vec2::new(10., 20.), 210., items);
        ui.draw_popup();
        let last = ui.popup_scroll;
        assert!(last > 800.);
        ui.end();
        let mut input = frame_input(mouse, 0, 2.);
        input.wheel.y = -48.;
        ui.begin(&input);
        ui.draw_popup();
        assert_eq!(ui.popup_scroll, last-48.);
        ui.end();
        let mut input = frame_input(mouse, 0, 3.);
        input.keys.push(KeyEvent { key: Key::Down, down: true, mods: Modifiers::default() });
        ui.begin(&input);
        ui.route_popup_keyboard();
        ui.draw_popup();
        assert_eq!(ui.popup_keyboard_row, Some(0));
        assert_eq!(ui.popup_scroll, 0.);
    }

    #[test]
    fn large_picker_reuses_its_items_and_supports_paging_around_disabled_rows() {
        let mut ui = Ui::new();
        ui.look.animations = false;
        let mouse = Vec2::new(100., 110.);
        let owner = id("large-picker");
        let rect = Rect::new(12., 8., 160., 36.);
        ui.begin(&frame_input(mouse, 0, 1.));
        ui.select_generated(owner, rect, "", true, |_| {
            let mut items: Vec<_> = (0..420).map(|_| MenuItem::new("Region", None)).collect();
            items[419].disabled = true;
            items[408] = MenuItem::sep();
            items
        });
        let allocation = ui.popup.as_ref().unwrap().items.as_ptr();
        ui.draw_popup();
        assert!(ui.popup_extent.is_some());
        ui.end();
        for (i, (key, expected)) in [(Key::End,418),(Key::PageUp,409),(Key::Home,0),(Key::PageDown,10)].into_iter().enumerate() {
            let mut input = frame_input(mouse,0,i as f64+2.);
            input.keys.push(KeyEvent {key,down:true,mods:Modifiers::default()});
            ui.begin(&input);
            ui.route_popup_keyboard();
            ui.select_generated(owner, rect, "", false, |_| panic!("rebuilt closed picker"));
            ui.draw_popup();
            assert_eq!(ui.popup_keyboard_row,Some(expected));
            assert_eq!(ui.popup.as_ref().unwrap().items.as_ptr(), allocation);
            ui.end();
        }
    }

    #[test]
    fn double_click_is_scoped_to_widget_and_cancelled_on_drag() {
        let mut ui = Ui::new();
        let mut frame = |at, key, x, buttons| {
            ui.begin(&frame_input(Vec2::new(x, 10.), buttons, at));
            ui.layer(1, ui.screen());
            let double = ui.interact(id(key), ui.screen()).double_clicked;
            ui.end();
            double
        };
        frame(0., "a", 20., 0);
        assert!(!frame(1., "a", 20., 1));
        frame(1.02, "a", 20., 0);
        assert!(!frame(1.10, "b", 20., 1));
        frame(1.12, "b", 35., 1);
        frame(1.15, "b", 20., 0);
        assert!(!frame(1.20, "b", 20., 1));
        frame(1.22, "b", 20., 0);
        assert!(frame(1.35, "b", 22., 1));
        frame(1.4, "b", 22., 0);
        assert!(!frame(1.5, "b", 22., 1));
    }

    #[test]
    fn tooltips_delay_and_yield_to_popups_even_if_opened_after_the_button(){
        let mut ui=Ui::new();
        ui.look.animations=true;
        let mut frame=FrameInput{width:360,height:480,time:0.1,scale:1.,..Default::default()};
        let tip=Rect::new(0.,0.,29.,26.);
        ui.begin(&frame);
        ui.show_tooltip("First",tip);
        let base=ui.p.instance_count();
        ui.draw_tooltip();
        assert_eq!(ui.p.instance_count(),base);
        ui.end();
        frame.time=0.75;ui.begin(&frame);
        ui.show_tooltip("First",tip);
        ui.draw_tooltip();
        assert!(ui.p.instance_count()>base);
        ui.end();
        frame.time=0.9;ui.begin(&frame);
        ui.show_tooltip("First",tip);
        ui.open_popup(10,tip.center(),120.,alloc::vec![MenuItem::new("First",None)]);
        ui.draw_tooltip();
        assert_eq!(ui.p.instance_count(),base);
        assert!(ui.tip_tag.is_none());
    }

    #[test]
    fn button_click_cycle() {
        let mut ui = Ui::new();
        let r = Rect::new(10.0, 10.0, 100.0, 36.0);
        let id = id("btn");
        let mut clicked = false;
        for (i, b) in [0u8, 1, 1, 0].iter().enumerate() {
            ui.begin(&frame_input(Vec2::new(20.0, 20.0), *b, i as f64 * 0.01));
            ui.layer(1, ui.screen());
            clicked |= ui.button(id, r, "Установить", ButtonKind::Primary, ButtonSize::Md, None).clicked;
            ui.end();
        }
        assert!(clicked);
    }

    #[test]
    fn upper_layer_steals_hover() {
        let mut ui = Ui::new();
        let r = Rect::new(0.0, 0.0, 100.0, 100.0);
        for t in 0..2 {
            ui.begin(&frame_input(Vec2::new(50.0, 50.0), 0, t as f64));
            ui.layer(1, r);
            let low = ui.interact(id("low"), r);
            ui.layer(2, r);
            let high = ui.interact(id("high"), r);
            if t == 1 {
                assert!(!low.hovered);
                assert!(high.hovered);
            }
            ui.end();
        }
    }

    #[test]
    fn text_edit_selection_and_clipboard() {
        let mut e = TextEdit::new("hello");
        let mut clip = Clipboard::default();
        let mut i = FrameInput::default();
        let ctrl = Modifiers { ctrl: true, ..Default::default() };
        i.keys.push(KeyEvent { key: Key::Char('a'), down: true, mods: ctrl });
        i.keys.push(KeyEvent { key: Key::Char('x'), down: true, mods: ctrl });
        e.apply(&i, &mut clip);
        assert_eq!(e.text, "");
        assert_eq!(clip.text(), "hello");
    }

    #[test]
    fn rejected_cut_and_empty_paste_keep_the_selection() {
        let mut e = TextEdit::new(&"x".repeat(crate::clipboard::MAX_TEXT_BYTES + 1));
        let mut clip = Clipboard::default();
        let mut i = FrameInput::default();
        let ctrl = Modifiers { ctrl: true, ..Default::default() };
        for key in [Key::Char('a'), Key::Char('x'), Key::Char('v')] {
            i.keys.push(KeyEvent { key, down: true, mods: ctrl });
        }
        assert!(!e.apply(&i, &mut clip));
        assert_eq!(e.selected().len(), crate::clipboard::MAX_TEXT_BYTES + 1);
        assert_eq!(clip.text(), "");
    }

    #[test]
    fn paste_into_single_line_removes_control_characters() {
        let mut e = TextEdit::new("");
        let mut clip = Clipboard::default();
        clip.set_text("я\r\nб\0").unwrap();
        let mut i = FrameInput::default();
        let ctrl = Modifiers { ctrl: true, ..Default::default() };
        i.keys.push(KeyEvent { key: Key::Char('v'), down: true, mods: ctrl });
        assert!(e.apply(&i, &mut clip));
        assert_eq!(e.text, "яб");
    }

    #[test]
    fn popup_retains_contrast_across_a_dark_desktop_and_a_white_page() {
        use crate::gfx::soft::SoftRenderer;
        for theme in [tokens::DARK, tokens::LIGHT] {
            for blur in [0., 1.] {
                let mut ui = Ui::new();
                ui.theme = theme;
                ui.look.blur = blur;
                ui.open_popup(id("file"), Vec2::new(16., 16.), 288.,
                    alloc::vec![MenuItem::new("A", Some(Icon::IFolder))]);
                ui.begin(&FrameInput { width: 320, height: 100, time: 1., scale: 1., ..Default::default() });
                ui.p.rect(ui.screen(), 0., Paint::Solid(Color::BLACK));
                ui.p.rect(Rect::new(160., 0., 160., 100.), 0., Paint::Solid(Color::WHITE));
                ui.draw_popup();
                ui.p.end_frame();
                let mut pixels = alloc::vec![0; 320 * 100];
                SoftRenderer::new(320, 100).render(ui.p.frame(), &ui.p.fonts.atlas, &mut pixels, 320);
                let left = pixels[40 * 320 + 108] & 255;
                let right = pixels[40 * 320 + 240] & 255;
                assert!(left.abs_diff(right) <= 15, "blur={blur}, left={left}, right={right}");
                if theme.mode == ThemeMode::Dark {
                    assert!(right < 70 && left < 70);
                } else {
                    assert!(left > 225 && right > 225);
                }
            }
        }
    }

    #[test]
    fn toggle_flips() {
        let mut ui = Ui::new();
        let mut on = false;
        let r = Rect::new(0.0, 0.0, 44.0, 26.0);
        for (i, b) in [0u8, 1, 0].iter().enumerate() {
            ui.begin(&frame_input(Vec2::new(10.0, 10.0), *b, i as f64));
            ui.layer(1, ui.screen());
            ui.toggle(id("t"), r, &mut on);
            ui.end();
        }
        assert!(on);
    }
}

#[cfg(test)]
mod keyboard_popup_tests {
    use super::*;
    use crate::input::{KeyEvent, Modifiers};

    fn menu() -> Vec<MenuItem> {
        let mut disabled = MenuItem::new("Unavailable", None);
        disabled.disabled = true;
        alloc::vec![
            MenuItem::new("English", None),
            MenuItem::new("Russian", None).checked(true),
            MenuItem::sep(),
            disabled,
            MenuItem::new("Language settings", None),
        ]
    }

    fn frame_with(keys: &[Key]) -> FrameInput {
        FrameInput {
            width: 1024, height: 768, scale: 1.0, time: 1.0,
            keys: keys.iter().map(|&key| KeyEvent { key, down: true, mods: Modifiers::default() }).collect(),
            text: String::from("ignored"),
            ..Default::default()
        }
    }

    #[test]
    fn checked_row_is_initial_and_navigation_skips_non_actions() {
        let mut ui = Ui::new();
        let owner = id("layout");
        ui.focus = Some(id("editor"));
        ui.open_keyboard_popup(owner, Vec2::ZERO, 220.0, menu());
        assert_eq!(ui.popup_keyboard_row, Some(1));
        ui.begin(&frame_with(&[Key::Down, Key::Enter]));
        ui.route_popup_keyboard();
        assert_eq!(ui.take_popup_result(owner), Some(4));
        assert_eq!(ui.take_popup_result(owner), None);
        assert!(ui.popup.is_none() && ui.input.keys.is_empty() && ui.input.text.is_empty());
        assert_eq!(ui.focus, Some(id("editor")));
    }

    #[test]
    fn escape_cancels_and_regular_popups_keep_their_input_rules() {
        let mut ui = Ui::new();
        let owner = id("layout");
        ui.open_keyboard_popup(owner, Vec2::ZERO, 220.0, menu());
        ui.begin(&frame_with(&[Key::Up, Key::Up]));
        ui.route_popup_keyboard();
        assert_eq!(ui.popup_keyboard_row, Some(4));
        ui.begin(&frame_with(&[Key::Escape]));
        ui.route_popup_keyboard();
        assert!(ui.popup.is_none());
        assert_eq!(ui.take_popup_result(owner), None);
        ui.open_popup(owner, Vec2::ZERO, 220.0, menu());
        ui.begin(&frame_with(&[Key::Up]));
        ui.route_popup_keyboard();
        assert_eq!(ui.input.keys.len(), 1);
        assert_eq!(ui.input.text, "ignored");
    }

    #[test]
    fn menu_pointer_and_keyboard_share_the_same_selection() {
        let mut ui = Ui::new();
        let owner = id("menu");
        ui.open_keyboard_popup(owner, Vec2::ZERO, 220., menu());
        for (y, keys, row) in [
            (20., &[][..], 0),          // pointer moves to the first row
            (20., &[Key::Up][..], 4),   // stationary pointer keeps keyboard focus
            (100., &[][..], 4),         // disabled rows cannot take focus
            (50., &[][..], 1),
        ] {
            let mut frame = frame_with(keys);
            frame.mouse = Some(Vec2::new(50., y));
            ui.begin(&frame);
            ui.route_popup_keyboard();
            ui.draw_popup();
            assert_eq!(ui.popup_keyboard_row, Some(row));
        }
        ui.begin(&frame_with(&[Key::Enter]));
        ui.route_popup_keyboard();
        assert_eq!(ui.take_popup_result(owner), Some(1));
    }

    #[test]
    fn closing_key_does_not_repeat_into_the_editor() {
        let mut ui = Ui::new();
        let owner = id("layout");
        ui.open_keyboard_popup(owner, Vec2::ZERO, 220.0, menu());
        ui.begin(&frame_with(&[Key::Enter]));
        ui.route_popup_keyboard();
        assert_eq!(ui.take_popup_result(owner), Some(1));
        let mut next = frame_with(&[Key::Enter, Key::Char('x'), Key::Enter, Key::Enter]);
        next.keys[2].down = false; // consume release, not the next physical press.
        ui.begin(&next);
        ui.route_popup_keyboard();
        assert_eq!(ui.input.keys.iter().map(|event| event.key).collect::<Vec<_>>(), [Key::Char('x'), Key::Enter]);

        ui.open_keyboard_popup(owner, Vec2::ZERO, 220.0, menu());
        let mut completed = frame_with(&[Key::Escape, Key::Escape]);
        completed.keys[1].down = false;
        ui.begin(&completed);
        ui.route_popup_keyboard();
        ui.begin(&frame_with(&[Key::Escape]));
        ui.route_popup_keyboard();
        assert_eq!(ui.input.keys.len(), 1); // release in the same frame also clears capture.
    }
}
