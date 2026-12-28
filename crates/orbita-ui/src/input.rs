//! Ввод кадра: состояние мыши, клавиши и набранный текст.
//!
//! Платформа (ядро с PS/2 или эмулятор с winit) собирает события за кадр
//! в [`FrameInput`] и передаёт оболочке. Оболочка сама вычисляет нажатия,
//! отпускания, двойные клики и перетаскивания, сравнивая с прошлым кадром.

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

use crate::geom::Vec2;

mod touch;
pub use touch::{MAX_TOUCHES, Touch, TouchPhase};

pub mod keyboard_pointer;
pub mod layout_shortcut;
pub mod session_layout;
pub mod set1;
/// In-memory choice model for multiple verified layout descriptors.
pub mod session_layouts;

/// Кнопки мыши (битовая маска).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MouseButtons(pub u8);

impl MouseButtons {
    /// Левая кнопка.
    pub const LEFT: u8 = 1;
    /// Правая кнопка.
    pub const RIGHT: u8 = 2;
    /// Средняя кнопка.
    pub const MIDDLE: u8 = 4;

    /// Нажата ли кнопка `bit`.
    ///
    /// ```
    /// use orbita_ui::MouseButtons;
    /// assert!(MouseButtons(MouseButtons::LEFT).has(MouseButtons::LEFT));
    /// assert!(!MouseButtons(0).has(MouseButtons::RIGHT));
    /// ```
    pub fn has(self, bit: u8) -> bool {
        self.0 & bit != 0
    }
}

/// Модификаторы клавиатуры.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    /// Shift.
    pub shift: bool,
    /// Ctrl.
    pub ctrl: bool,
    /// Alt.
    pub alt: bool,
    /// Win / Super.
    pub logo: bool,
}

/// Клавиша (не символ — символы приходят в [`FrameInput::text`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum Key {
    Enter,
    Backspace,
    Delete,
    Tab,
    Escape,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Space,
    /// Функциональная клавиша F1…F12.
    F(u8),
    /// Физическая клавиша для сочетаний (`Ctrl+C` → `Char('c')`), всегда в нижнем регистре.
    Char(char),
    /// Клавиша Win/Super.
    Super,
}

impl Key {
    /// Return an unshifted physical US key for shortcuts, independently of
    /// text insertion, the active keyboard layout or modifier release order.
    pub fn shortcut_char(c: char) -> Option<Self> {
        c.is_ascii_graphic().then(|| Self::Char(c.to_ascii_lowercase()))
    }
}

#[test]
fn punctuation_shortcuts_do_not_depend_on_the_active_layout() {
    for c in [',', '=', '-', '/', '0', 'w'] {
        assert_eq!(Key::shortcut_char(c), Some(Key::Char(c)));
    }
    assert_eq!(Key::shortcut_char('T'), Some(Key::Char('t')));
    for c in [' ', '\n', '\u{1b}', 'б'] {
        assert!(Key::shortcut_char(c).is_none());
    }
}

/// Событие клавиатуры.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    /// Клавиша.
    pub key: Key,
    /// true — нажатие (и автоповтор), false — отпускание.
    pub down: bool,
    /// Модификаторы в момент события.
    pub mods: Modifiers,
}

/// Всё, что платформа сообщает оболочке за один кадр.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrameInput {
    /// Ширина экрана/окна в физических пикселях.
    pub width: u32,
    /// Высота в физических пикселях.
    pub height: u32,
    /// Масштаб (физических px на логический), 1.0 — без HiDPI.
    pub scale: f32,
    /// Монотонное время кадра в секундах.
    pub time: f64,
    /// Положение указателя в логических px (`None` — курсор вне окна).
    pub mouse: Option<Vec2>,
    /// Active and ending contacts in logical pixels. See [Touch] for
    /// the primary pointer and [TouchPhase] for lifetime semantics.
    pub touches: Vec<Touch>,
    /// Зажатые кнопки мыши.
    pub buttons: MouseButtons,
    /// Давление активного наконечника в диапазоне 0–65535.
    /// Для мыши, наведения и отпускания равно None.
    pub pen_pressure: Option<u16>,
    /// Прокрутка колесом за кадр (логические px, вниз — положительно).
    pub wheel: Vec2,
    /// События клавиш за кадр.
    pub keys: Vec<KeyEvent>,
    /// Набранный текст за кадр (уже с учётом раскладки и Shift).
    pub text: String,
    /// Текущие модификаторы.
    pub mods: Modifiers,
    /// Частота успешных обновлений кадра на стороне гостя, не частота дисплея.
    pub fps: f32,
    /// Время на CPU-подготовку прошлого кадра, мс.
    pub cpu_ms: f32,
    /// Время рендера в госте, мс: растр/копирование или отправка/ожидание.
    pub gpu_ms: f32,
}

impl FrameInput {
    /// Была ли в кадре нажата клавиша `key`.
    ///
    /// ```
    /// use orbita_ui::{FrameInput, Key, KeyEvent, Modifiers};
    /// let mut i = FrameInput::default();
    /// i.keys.push(KeyEvent { key: Key::Enter, down: true, mods: Modifiers::default() });
    /// assert!(i.pressed(Key::Enter));
    /// assert!(!i.pressed(Key::Escape));
    /// ```
    pub fn pressed(&self, key: Key) -> bool {
        self.keys.iter().any(|k| k.down && k.key == key)
    }

    /// Match modifiers at key-down even when a whole chord is pressed
    /// and released between successive frames.
    pub(crate) fn pressed_with(&self, key: Key, test: impl Fn(Modifiers) -> bool) -> bool {
        self.keys.iter().any(|k| k.down && k.key == key && test(k.mods))
    }

    /// Ctrl+Shift on this key. AltGr must not trigger inspector actions.
    pub(crate) fn ctrl_shift(&self, ch: char) -> bool {
        self.pressed_with(Key::Char(ch), |m| m.ctrl && m.shift && !m.alt)
    }

    /// Было ли нажато сочетание с Ctrl.
    pub fn ctrl(&self, ch: char) -> bool {
        self.pressed_with(Key::Char(ch), |m| m.ctrl)
    }
}

#[cfg(test)]
#[test]
fn shortcuts_never_combine_modifiers_from_separate_events() {
    let chord = Modifiers { ctrl: true, shift: true, ..Default::default() };
    let mut input = FrameInput { mods: chord, ..Default::default() };
    let mut event = KeyEvent { key: Key::Char('j'), down: true, mods: Modifiers::default() };
    for (down, ctrl, shift, alt) in [
        (true, false, false, false),
        (true, true, false, false),
        (true, false, true, false),
        (true, true, true, true),
        (false, true, true, false),
    ] {
        event.down = down;
        event.mods = Modifiers { ctrl, shift, alt, ..Default::default() };
        input.keys.push(event);
        assert!(!input.ctrl_shift('j'));
    }
    input.mods = Modifiers::default();
    input.keys.push(KeyEvent { key: Key::Char('j'), down: true, mods: chord });
    assert!(input.ctrl_shift('j'));
    assert!(!input.ctrl_shift('i'));
}
