//! Токены дизайн-системы Orbita OS (перенос `tokens.css` / `tokens.json`).
//!
//! Две темы — тёмная (`surface-base` #1f1f1f) и светлая (чистый белый).
//! Все компоненты берут цвета, отступы, радиусы, блюр, шум, типографику и
//! длительности анимаций только отсюда — как требует README дизайн-системы.

use crate::color::Color;
use crate::gfx::text::Face;

/// Режим темы.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    /// Тёмная тема (`data-theme="dark"`).
    Dark,
    /// Светлая тема (`data-theme="light"`).
    Light,
}

/// Полный набор цветовых токенов одной темы.
///
/// Имена полей совпадают с CSS-переменными (`--surface-base` → `surface_base`).
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(missing_docs)]
pub struct Theme {
    pub mode: ThemeMode,
    pub surface_base: Color,
    pub surface_raised: Color,
    pub surface_sunken: Color,
    pub surface_overlay: Color,
    pub glass_fill: Color,
    pub glass_fill_strong: Color,
    pub glass_fill_accent: Color,
    pub glass_border: Color,
    pub glass_highlight: Color,
    pub stroke_subtle: Color,
    pub stroke_default: Color,
    pub stroke_strong: Color,
    pub ink: Color,
    pub ink_muted: Color,
    pub ink_faint: Color,
    pub on_accent: Color,
    pub accent: Color,
    pub accent_hover: Color,
    pub accent_pressed: Color,
    pub accent_deep: Color,
    pub accent_text: Color,
    pub accent_soft: Color,
    pub accent_line: Color,
    pub focus_ring: Color,
    pub selection_bg: Color,
    pub success: Color,
    pub warning: Color,
    pub danger: Color,
    pub amb_blue: Color,
    pub amb_cyan: Color,
    pub amb_teal: Color,
    pub amb_indigo: Color,
    pub amb_rose: Color,
    pub amb_amber: Color,
    pub term_bg: Color,
    pub term_fg: Color,
    pub term_dim: Color,
    pub term_red: Color,
    pub term_green: Color,
    pub term_yellow: Color,
    pub term_blue: Color,
    pub term_magenta: Color,
    pub term_cyan: Color,
    pub term_selection: Color,
    pub term_cursor: Color,
    pub cursor_fill: Color,
    pub cursor_outline: Color,
    pub cursor_accent_fill: Color,
    /// Цвет теней (`#000` в тёмной, синеватый `#1e3a8a` в светлой).
    pub shadow: Color,
    /// Сила ambient-градиентов (`--amb-strength`: 72% / 46%).
    pub amb_strength: f32,
}

const fn c(v: u32) -> Color {
    Color::hex(v)
}

const fn rgb(v: u32) -> Color {
    Color::rgb_hex(v)
}

/// Тёмная тема (значения из `tokens.css`, блок `[data-theme="dark"]`).
pub const DARK: Theme = Theme {
    mode: ThemeMode::Dark,
    surface_base: rgb(0x171b24),
    surface_raised: rgb(0x252b36),
    surface_sunken: rgb(0x0f131b),
    surface_overlay: rgb(0x2c333f),
    glass_fill: c(0xffffff0f),
    glass_fill_strong: c(0xffffff1f),
    glass_fill_accent: c(0x2362e538),
    glass_border: c(0xffffff2e),
    glass_highlight: c(0xffffff40),
    stroke_subtle: c(0xffffff14),
    stroke_default: c(0xffffff29),
    stroke_strong: c(0xffffff66),
    ink: rgb(0xf2f3f5),
    ink_muted: rgb(0xb6becc),
    ink_faint: rgb(0x949fae),
    on_accent: rgb(0xffffff),
    accent: rgb(0x2362e5),
    accent_hover: rgb(0x2754d1),
    accent_pressed: rgb(0x1f45b8),
    accent_deep: rgb(0x0b1f6e),
    accent_text: rgb(0x8db8ff),
    accent_soft: c(0x2362e540),
    accent_line: rgb(0x5b86ff),
    focus_ring: rgb(0x8fb0ff),
    selection_bg: c(0x2362e56b),
    success: rgb(0x4cc38a),
    warning: rgb(0xf0a43a),
    danger: rgb(0xff7a6e),
    amb_blue: rgb(0x1f5bff),
    amb_cyan: rgb(0x19b9e8),
    amb_teal: rgb(0x12b5a6),
    amb_indigo: rgb(0x3a35c9),
    amb_rose: rgb(0xe0508a),
    amb_amber: rgb(0xf2a65a),
    term_bg: rgb(0x0d121c),
    term_fg: rgb(0xe6e8eb),
    term_dim: rgb(0x8d929a),
    term_red: rgb(0xff7b72),
    term_green: rgb(0x5fd38d),
    term_yellow: rgb(0xf2c75c),
    term_blue: rgb(0x7aa2ff),
    term_magenta: rgb(0xd98cf5),
    term_cyan: rgb(0x4fd1e0),
    term_selection: c(0x2362e566),
    term_cursor: rgb(0x8db8ff),
    cursor_fill: rgb(0xffffff),
    cursor_outline: rgb(0x0b0b0c),
    cursor_accent_fill: rgb(0x2362e5),
    shadow: rgb(0x000000),
    amb_strength: 0.72,
};

/// Светлая тема (значения из `tokens.css`, блок `[data-theme="light"]`).
pub const LIGHT: Theme = Theme {
    mode: ThemeMode::Light,
    surface_base: rgb(0xffffff),
    surface_raised: rgb(0xf5f7fb),
    surface_sunken: rgb(0xe9edf5),
    surface_overlay: rgb(0xffffff),
    glass_fill: c(0xffffff99),
    glass_fill_strong: c(0xffffffcc),
    glass_fill_accent: c(0x075fca1f),
    glass_border: c(0xffffffe6),
    glass_highlight: rgb(0xffffff),
    stroke_subtle: c(0x0f172a14),
    stroke_default: c(0x0f172a29),
    stroke_strong: c(0x0f172a80),
    ink: rgb(0x151d2e),
    ink_muted: rgb(0x495468),
    ink_faint: rgb(0x656b75),
    on_accent: rgb(0xffffff),
    accent: rgb(0x075fca),
    accent_hover: rgb(0x0354b7),
    accent_pressed: rgb(0x054394),
    accent_deep: rgb(0x0a1f66),
    accent_text: rgb(0x075fca),
    accent_soft: c(0x075fca1a),
    accent_line: rgb(0x075fca),
    focus_ring: rgb(0x075fca),
    selection_bg: c(0x075fca33),
    success: rgb(0x0b7a4f),
    warning: rgb(0x8a5300),
    danger: rgb(0xb3261e),
    amb_blue: rgb(0x2f6bff),
    amb_cyan: rgb(0x4cc9f0),
    amb_teal: rgb(0x2dd4bf),
    amb_indigo: rgb(0x5b5ff0),
    amb_rose: rgb(0xf472b6),
    amb_amber: rgb(0xfbbf77),
    term_bg: rgb(0xf7f8fa),
    term_fg: rgb(0x151d2e),
    term_dim: rgb(0x636873),
    term_red: rgb(0xc02a2a),
    term_green: rgb(0x137a4a),
    term_yellow: rgb(0x8a5f00),
    term_blue: rgb(0x075fca),
    term_magenta: rgb(0x8a2fb0),
    term_cyan: rgb(0x0b7285),
    term_selection: c(0x075fca2e),
    term_cursor: rgb(0x075fca),
    cursor_fill: rgb(0x151d2e),
    cursor_outline: rgb(0xffffff),
    cursor_accent_fill: rgb(0x075fca),
    shadow: rgb(0x1e3a8a),
    amb_strength: 0.46,
};

/// Варианты акцентного цвета из настроек «Оформление» (свотчи на макете).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccentChoice {
    /// Глубокий синий — по умолчанию.
    Blue,
    /// Голубой.
    Cyan,
    /// Бирюзовый.
    Teal,
    /// Индиго.
    Indigo,
    /// Розовый.
    Rose,
    /// Тёплый янтарный.
    Amber,
    /// Пурпурный.
    Violet,
    /// Custom hue in degrees and saturation in percent. The foreground and
    /// interactive variants are derived separately for each appearance.
    Spectrum {
        /// Angle on the sRGB wheel. Both zero and 360 preserve the end of the slider.
        hue: u16,
        /// Percentage from white to a fully saturated color.
        saturation: u8,
    },
}

fn spectrum(hue: u16, saturation: u8) -> Color {
    let x = (hue % 360) as f32 / 60.;
    let part = x - x as u8 as f32;
    let (r,g,b) = match x as u8 {
        0 => (1.,part,0.),
        1 => (1.-part,1.,0.),
        2 => (0.,1.,part),
        3 => (0.,1.-part,1.),
        4 => (part,0.,1.),
        _ => (1.,0.,1.-part),
    };
    Color::WHITE.mix(Color::rgba(r,g,b,1.), f32::from(saturation.min(100)) / 100.)
}

/// Relative luminance in linear light. Only used when deriving a new
/// palette or transitioning between palettes, never per pixel.
fn luminance(c: Color) -> f32 {
    let linear = |v: f32| if v <= 0.04045 { v / 12.92 } else { libm::powf((v+0.055)/1.055, 2.4) };
    0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
}

/// The phone status strip can sit directly above a changing album tint.
/// Keep the preferred ink if it remains readable on this exact frame.
pub(crate) fn on_media(background: Color) -> Color {
    let level = luminance(background);
    let ink = if level > 0.179 { Color::rgb_hex(0x101827) } else { Color::WHITE };
    legible(ink, level, 4.5)
}

/// Preserve a guest label's hue where it is readable on the current theme.
pub(crate) fn on_surface(ink: Color, background: Color) -> Color {
    legible(ink, luminance(background), 4.5)
}

/// Short captions and fine strokes lose contrast when rasterized.
/// Allow a little headroom for quantization on 8-bit surfaces.
pub(crate) fn on_small_control(ink: Color, background: Color) -> Color {
    legible(ink, luminance(background), 6.1)
}

/// Bound a software dimmer by the final contrast on this surface.
/// Physical backlight changes preserve contrast, black overlays do not.
/// Leave enough range for navigation and a way to turn dimming off.
pub(crate) fn dim_limit(ink: Color, paper: Color, cap: f32, interactive: bool) -> f32 {
    let target = if interactive { 4.6 } else { 3.1 };
    let readable = |alpha| {
        let a = luminance(ink.mix(Color::BLACK, alpha));
        let b = luminance(paper.mix(Color::BLACK, alpha));
        a.max(b) + 0.05 >= target * (a.min(b) + 0.05)
    };
    if cap <= 0. || readable(cap) {
        return cap;
    }
    // Keep the lowest limit reached over all visible labels. The
    // caller scales that common maximum by the window's brightness.
    let (mut lo, mut hi) = (0., cap);
    for _ in 0..7 {
        let mid = (lo + hi) * 0.5;
        if readable(mid) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo
}

impl AccentChoice {
    /// Color controls retain the hue even while the saturation is zero.
    pub fn coordinates(self, theme: &Theme) -> (u16, u8) {
        if let Self::Spectrum { hue, saturation } = self {
            return (hue.min(360), saturation.min(100));
        }
        Self::components(self.swatch(theme))
    }

    pub(crate) fn from_wallpaper(color: Color) -> Self {
        let (hue, saturation) = Self::components(color);
        Self::Spectrum { hue, saturation }
    }

    fn components(color: Color) -> (u16, u8) {
        let Color { r,g,b,.. } = color;
        let m = r.max(g).max(b);
        let d = m - r.min(g).min(b);
        if d <= 0.0001 { return (0,0); }
        let h = if r==m { (g-b) / d } else if g==m { 2.+(b-r)/d } else { 4.+(r-g)/d };
        (((if h < 0. { h + 6. } else { h }) * 60. + 0.5) as u16, (100. * d/m + 0.5) as u8)
    }

    /// Все варианты в порядке свотчей.
    pub const ALL: [AccentChoice; 7] = [
        AccentChoice::Blue,
        AccentChoice::Cyan,
        AccentChoice::Teal,
        AccentChoice::Indigo,
        AccentChoice::Rose,
        AccentChoice::Amber,
        AccentChoice::Violet,
    ];

    /// Индекс варианта (для сохранения сессии).
    pub fn index(self) -> usize {
        AccentChoice::ALL.iter().position(|a| *a == self).unwrap_or(0)
    }

    /// Вариант по индексу (неизвестный — синий).
    pub fn from_index(i: usize) -> AccentChoice {
        *AccentChoice::ALL.get(i).unwrap_or(&AccentChoice::Blue)
    }

    /// Базовый цвет свотча для темы.
    pub fn swatch(self, theme: &Theme) -> Color {
        match self {
            AccentChoice::Blue => theme.accent,
            AccentChoice::Cyan => theme.amb_cyan,
            AccentChoice::Teal => theme.amb_teal,
            AccentChoice::Indigo => theme.amb_indigo,
            AccentChoice::Rose => theme.amb_rose,
            AccentChoice::Amber => theme.amb_amber,
            AccentChoice::Violet => rgb(0x8b5cf6),
            AccentChoice::Spectrum { hue, saturation } => spectrum(hue, saturation),
        }
    }
}

/// Crossing dark and light palettes by linear interpolation alone erases
/// the labels briefly. Find the smallest move toward an endpoint that
/// keeps the desired contrast on the current fill. For a mid-grey fill
/// take whichever extreme gives better contrast.
fn legible(ink: Color, background: f32, minimum: f32) -> Color {
    let ratio = |level: f32| {
        (level.max(background) + 0.05) / (level.min(background) + 0.05)
    };
    if ratio(luminance(ink)) >= minimum {
        return ink;
    }
    let edge = if ratio(0.) > ratio(1.) { Color::BLACK } else { Color::WHITE };
    if ratio(edge.r) <= minimum {
        return edge;
    }
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..6 {
        let t = (lo + hi) * 0.5;
        if ratio(luminance(ink.mix(edge, t))) >= minimum {
            hi = t;
        } else {
            lo = t;
        }
    }
    ink.mix(edge, hi)
}

impl Theme {
    /// Interpolate the complete palette, preserving exact endpoints.
    pub(crate) fn blend(self, next: Self, k: f32) -> Self {
        if k <= 0. { return self; }
        if k >= 1. { return next; }
        let mut palette = Self {
            mode: if k < 0.5 { self.mode } else { next.mode },
            amb_strength: crate::math::lerp(self.amb_strength, next.amb_strength, k),
            surface_base: self.surface_base.mix(next.surface_base, k),
            surface_raised: self.surface_raised.mix(next.surface_raised, k),
            surface_sunken: self.surface_sunken.mix(next.surface_sunken, k),
            surface_overlay: self.surface_overlay.mix(next.surface_overlay, k),
            glass_fill: self.glass_fill.mix(next.glass_fill, k),
            glass_fill_strong: self.glass_fill_strong.mix(next.glass_fill_strong, k),
            glass_fill_accent: self.glass_fill_accent.mix(next.glass_fill_accent, k),
            glass_border: self.glass_border.mix(next.glass_border, k),
            glass_highlight: self.glass_highlight.mix(next.glass_highlight, k),
            stroke_subtle: self.stroke_subtle.mix(next.stroke_subtle, k),
            stroke_default: self.stroke_default.mix(next.stroke_default, k),
            stroke_strong: self.stroke_strong.mix(next.stroke_strong, k),
            ink: self.ink.mix(next.ink, k),
            ink_muted: self.ink_muted.mix(next.ink_muted, k),
            ink_faint: self.ink_faint.mix(next.ink_faint, k),
            on_accent: self.on_accent.mix(next.on_accent, k),
            accent: self.accent.mix(next.accent, k),
            accent_hover: self.accent_hover.mix(next.accent_hover, k),
            accent_pressed: self.accent_pressed.mix(next.accent_pressed, k),
            accent_deep: self.accent_deep.mix(next.accent_deep, k),
            accent_text: self.accent_text.mix(next.accent_text, k),
            accent_soft: self.accent_soft.mix(next.accent_soft, k),
            accent_line: self.accent_line.mix(next.accent_line, k),
            focus_ring: self.focus_ring.mix(next.focus_ring, k),
            selection_bg: self.selection_bg.mix(next.selection_bg, k),
            success: self.success.mix(next.success, k),
            warning: self.warning.mix(next.warning, k),
            danger: self.danger.mix(next.danger, k),
            amb_blue: self.amb_blue.mix(next.amb_blue, k),
            amb_cyan: self.amb_cyan.mix(next.amb_cyan, k),
            amb_teal: self.amb_teal.mix(next.amb_teal, k),
            amb_indigo: self.amb_indigo.mix(next.amb_indigo, k),
            amb_rose: self.amb_rose.mix(next.amb_rose, k),
            amb_amber: self.amb_amber.mix(next.amb_amber, k),
            term_bg: self.term_bg.mix(next.term_bg, k),
            term_fg: self.term_fg.mix(next.term_fg, k),
            term_dim: self.term_dim.mix(next.term_dim, k),
            term_red: self.term_red.mix(next.term_red, k),
            term_green: self.term_green.mix(next.term_green, k),
            term_yellow: self.term_yellow.mix(next.term_yellow, k),
            term_blue: self.term_blue.mix(next.term_blue, k),
            term_magenta: self.term_magenta.mix(next.term_magenta, k),
            term_cyan: self.term_cyan.mix(next.term_cyan, k),
            term_selection: self.term_selection.mix(next.term_selection, k),
            term_cursor: self.term_cursor.mix(next.term_cursor, k),
            cursor_fill: self.cursor_fill.mix(next.cursor_fill, k),
            cursor_outline: self.cursor_outline.mix(next.cursor_outline, k),
            cursor_accent_fill: self.cursor_accent_fill.mix(next.cursor_accent_fill, k),
            shadow: self.shadow.mix(next.shadow, k),
        };
        if self.surface_base != next.surface_base {
            let bg = luminance(palette.surface_base);
            let terminal = luminance(palette.term_bg);
            palette.ink = legible(palette.ink, bg, 7.);
            palette.ink_muted = legible(palette.ink_muted, bg, 4.5);
            palette.ink_faint = legible(palette.ink_faint, bg, 3.);
            palette.accent_text = legible(palette.accent_text, bg, 4.5);
            palette.term_fg = legible(palette.term_fg, terminal, 7.);
            palette.term_dim = legible(palette.term_dim, terminal, 4.5);
        }
        if self.on_accent != next.on_accent || self.accent != next.accent {
            palette.on_accent = legible(palette.on_accent, luminance(palette.accent), 4.5);
        }
        palette
    }

    /// Resolve the SDK overlay token for a flat control. Unlike a popup it
    /// has no shadow to separate a white fill from a white window surface.
    pub(crate) fn control_overlay(&self) -> Color {
        if self.surface_overlay == self.surface_base { self.surface_raised } else { self.surface_overlay }
    }

    /// Тема по режиму.
    ///
    /// ```
    /// use orbita_ui::tokens::{Theme, ThemeMode};
    /// assert_eq!(Theme::for_mode(ThemeMode::Dark).surface_base, orbita_ui::Color::rgb_hex(0x171b24));
    /// ```
    pub fn for_mode(mode: ThemeMode) -> Theme {
        match mode {
            ThemeMode::Dark => DARK,
            ThemeMode::Light => LIGHT,
        }
    }

    /// Пересчитывает семейство акцентных токенов под выбранный свотч.
    ///
    /// Синий оставляет значения дизайн-системы без изменений; остальные
    /// варианты выводят hover/pressed/text/soft/line/focus по тем же
    /// пропорциям, что и в исходной палитре.
    ///
    /// ```
    /// use orbita_ui::tokens::{AccentChoice, DARK};
    /// let t = DARK.with_accent(AccentChoice::Teal);
    /// assert_eq!(t.accent, DARK.amb_teal);
    /// assert_eq!(DARK.with_accent(AccentChoice::Blue), DARK);
    /// ```
    pub fn with_accent(self, choice: AccentChoice) -> Theme {
        if choice == AccentChoice::Blue {
            return self;
        }
        let raw = choice.swatch(&self);
        // Retain a saturated hue for the icons while lifting deep blue or
        // reducing very bright control fills enough to read the label.
        let custom = matches!(choice,AccentChoice::Spectrum { .. });
        let mut base = raw;
        if custom {
            let mut l = luminance(base);
            let (goal, border) = match self.mode {
                ThemeMode::Light => (Color::BLACK, 0.175),
                ThemeMode::Dark => (Color::WHITE, 0.235),
            };
            for _ in 0..12 {
                if (self.mode == ThemeMode::Dark && l >= border)
                    || (self.mode == ThemeMode::Light && l <= border) { break; }
                base = base.mix(goal,0.09);
                l = luminance(base);
            }
        }
        let mut t = self;
        t.accent = base;
        t.accent_hover = base.mix(Color::BLACK, 0.11);
        t.accent_pressed = base.mix(Color::BLACK, 0.25);
        t.cursor_accent_fill = base;
        match self.mode {
            ThemeMode::Dark => {
                if custom || matches!(choice, AccentChoice::Teal | AccentChoice::Cyan | AccentChoice::Amber | AccentChoice::Rose) {
                    t.on_accent = rgb(0x101323);
                    t.accent_hover = base.mix(Color::WHITE, 0.10);
                    t.accent_pressed = base.mix(Color::WHITE, 0.20);
                }
                t.accent_text = base.mix(Color::WHITE, 0.45);
                t.accent_line = base.mix(Color::WHITE, 0.25);
                t.focus_ring = base.mix(Color::WHITE, 0.5);
                t.accent_soft = base.with_alpha(0.25);
                t.selection_bg = base.with_alpha(0.42);
                t.glass_fill_accent = base.with_alpha(0.22);
                t.term_cursor = t.accent_text;
                t.term_selection = base.with_alpha(0.4);
            }
            ThemeMode::Light => {
                // Bright swatches need a darker fill under white button labels.
                let deep = match choice {
                    AccentChoice::Cyan => rgb(0x006c91),
                    AccentChoice::Teal => rgb(0x007569),
                    AccentChoice::Rose => rgb(0xb12161),
                    AccentChoice::Amber => rgb(0x924500),
                    AccentChoice::Violet => rgb(0x7136cb),
                    AccentChoice::Spectrum { .. } => base,
                    _ => base.mix(Color::BLACK, 0.2),
                };
                t.accent_hover = deep.mix(Color::BLACK, 0.10);
                t.accent_pressed = deep.mix(Color::BLACK, 0.22);
                t.accent = deep;
                t.accent_text = deep;
                t.accent_line = deep;
                t.focus_ring = deep;
                t.accent_soft = deep.with_alpha(0.1);
                t.selection_bg = deep.with_alpha(0.2);
                t.glass_fill_accent = deep.with_alpha(0.12);
                t.term_cursor = deep;
                t.term_selection = deep.with_alpha(0.18);
                t.cursor_accent_fill = deep;
            }
        }
        t
    }
}

/// Шкала отступов (шаг 4px): `space-1` … `space-16`.
pub mod space {
    /// 4px — зазор между иконкой и подписью.
    pub const S1: f32 = 4.0;
    /// 8px — внутренний зазор контролов.
    pub const S2: f32 = 8.0;
    /// 12px — горизонтальный padding кнопок и пунктов меню.
    pub const S3: f32 = 12.0;
    /// 16px — padding карточек и строк настроек.
    pub const S4: f32 = 16.0;
    /// 20px — padding окон и панелей.
    pub const S5: f32 = 20.0;
    /// 24px — зазор между блоками внутри окна.
    pub const S6: f32 = 24.0;
    /// 32px — отступ между секциями.
    pub const S8: f32 = 32.0;
    /// 40px — крупные отступы вокруг блоков внимания.
    pub const S10: f32 = 40.0;
    /// 48px — поля рабочего стола, высота дока.
    pub const S12: f32 = 48.0;
    /// 64px — максимальные отступы страниц.
    pub const S16: f32 = 64.0;
}

/// Радиусы скругления (`radius-xs` … `radius-pill`).
pub mod radius {
    /// 4px — метки, чекбоксы.
    pub const XS: f32 = 4.0;
    /// 8px — поля ввода, малые кнопки, пункты меню.
    pub const SM: f32 = 8.0;
    /// 12px — кнопки, плитки, дропдаун.
    pub const MD: f32 = 12.0;
    /// 16px — стеклянные панели, меню, карточки.
    pub const LG: f32 = 16.0;
    /// 24px — окна, блоки внимания.
    pub const XL: f32 = 24.0;
    /// 32px — док.
    pub const XXL: f32 = 32.0;
    /// Капсула (переключатели, теги).
    pub const PILL: f32 = 9999.0;
}

/// Блюр стекла (`blur-sm` … `blur-xl`), px стандартного отклонения.
pub mod blur {
    /// Тонкое стекло, тултипы.
    pub const SM: f32 = 8.0;
    /// Обычное стекло, кнопки, меню.
    pub const MD: f32 = 20.0;
    /// Окна и док.
    pub const LG: f32 = 40.0;
    /// Блоки внимания.
    pub const XL: f32 = 64.0;
}

/// Интенсивность шума (`noise-subtle` … `noise-strong`).
pub mod noise {
    /// Большие стеклянные поверхности, обои.
    pub const SUBTLE: f32 = 0.05;
    /// Панели и меню.
    pub const DEFAULT: f32 = 0.026;
    /// Блоки внимания.
    pub const STRONG: f32 = 0.18;
}

/// Длительности и кривые анимаций (`--ob-d-*`, `--ob-ease*`).
pub mod motion {
    /// 140ms — hover и переключатели.
    pub const FAST: f32 = 0.140;
    /// 240ms — меню, тени, перемещения.
    pub const BASE: f32 = 0.240;
    /// 520ms — док, крупные появления.
    pub const SLOW: f32 = 0.520;
    /// 420ms — появление окна (`ob-win`).
    pub const WINDOW: f32 = 0.420;
    /// 460ms — появление тоста (`ob-toast-in`).
    pub const TOAST: f32 = 0.460;
    /// `--ob-ease`: cubic-bezier(.22,.8,.24,1) — выразительное замедление.
    pub const EASE: [f32; 4] = [0.22, 0.8, 0.24, 1.0];
    /// `--ob-ease-soft`: cubic-bezier(.4,0,.2,1) — мягкий переход цвета.
    pub const EASE_SOFT: [f32; 4] = [0.4, 0.0, 0.2, 1.0];
}

/// Стиль текста: начертание, кегль, интерлиньяж, трекинг.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    /// Шрифт и насыщенность.
    pub face: Face,
    /// Кегль, px.
    pub size: f32,
    /// Высота строки, px.
    pub line: f32,
    /// Межбуквенный интервал, px.
    pub tracking: f32,
}

impl TextStyle {
    /// Тот же стиль другим начертанием.
    pub const fn with_face(self, face: Face) -> TextStyle {
        TextStyle { face, ..self }
    }
}

/// Типографическая шкала (`text-display-xl` … `text-mono-sm`).
pub mod text {
    use super::TextStyle;
    use crate::gfx::text::Face;

    /// 700 56/60, трекинг −1.4 — заставка.
    pub const DISPLAY_XL: TextStyle = TextStyle { face: Face::Sans700, size: 56.0, line: 60.0, tracking: -1.4 };
    /// 650 40/44 — заголовок экрана приветствия.
    pub const DISPLAY_LG: TextStyle = TextStyle { face: Face::Sans600, size: 40.0, line: 44.0, tracking: -0.8 };
    /// 600 24/30 — заголовок раздела.
    pub const TITLE_LG: TextStyle = TextStyle { face: Face::Sans600, size: 24.0, line: 30.0, tracking: -0.3 };
    /// 600 18/24 — заголовок карточки.
    pub const TITLE_MD: TextStyle = TextStyle { face: Face::Sans600, size: 18.0, line: 24.0, tracking: 0.0 };
    /// 600 15/20 — заголовок окна, группы настроек.
    pub const TITLE_SM: TextStyle = TextStyle { face: Face::Sans600, size: 15.0, line: 20.0, tracking: 0.0 };
    /// 400 16/24 — основной текст крупных экранов.
    pub const BODY_LG: TextStyle = TextStyle { face: Face::Sans400, size: 16.0, line: 24.0, tracking: 0.0 };
    /// 400 14/20 — основной текст интерфейса.
    pub const BODY_MD: TextStyle = TextStyle { face: Face::Sans400, size: 14.0, line: 20.0, tracking: 0.0 };
    /// 400 13/18 — вторичный текст.
    pub const BODY_SM: TextStyle = TextStyle { face: Face::Sans400, size: 13.0, line: 18.0, tracking: 0.0 };
    /// 500 14/20 — кнопки, меню, вкладки.
    pub const LABEL_MD: TextStyle = TextStyle { face: Face::Sans500, size: 14.0, line: 20.0, tracking: 0.0 };
    /// 500 13/18 — подписи панели, сегменты.
    pub const LABEL_13: TextStyle = TextStyle { face: Face::Sans500, size: 13.0, line: 18.0, tracking: 0.0 };
    /// 500 12/16 — малые кнопки, теги.
    pub const LABEL_SM: TextStyle = TextStyle { face: Face::Sans500, size: 12.0, line: 16.0, tracking: 0.1 };
    /// 600 11/14, капс — заголовки групп.
    pub const OVERLINE: TextStyle = TextStyle { face: Face::Sans600, size: 11.0, line: 14.0, tracking: 0.8 };
    /// 400 14/22 — терминал, код.
    pub const MONO_MD: TextStyle = TextStyle { face: Face::Mono400, size: 14.0, line: 22.0, tracking: 0.0 };
    /// 400 12/18 — пути, хеши, статусбар.
    pub const MONO_SM: TextStyle = TextStyle { face: Face::Mono400, size: 12.0, line: 18.0, tracking: 0.0 };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_strip_contrast_survives_light_and_dark_tints() {
        for base in [0xffffff, 0x91eff9, 0xff99ee, 0xe1ff99, 0xeea512] {
            for step in 0..=100 {
                let fill = Color::BLACK.mix(Color::rgb_hex(base), step as f32 * 0.01);
                let a = luminance(fill);
                let b = luminance(on_media(fill));
                assert!((a.max(b) + 0.05) / (a.min(b) + 0.05) >= 4.5);
            }
        }
    }

    #[test]
    fn themes_have_distinct_bases() {
        assert_ne!(DARK.surface_base, LIGHT.surface_base);
        assert_eq!(LIGHT.surface_base, Color::WHITE);
    }

    #[test]
    fn accent_choice_roundtrip() {
        for a in AccentChoice::ALL {
            assert_eq!(AccentChoice::from_index(a.index()), a);
        }
    }

    #[test]
    fn spectrum_preserves_hue_and_has_readable_buttons() {
        for hue in (0..=360).step_by(3) {
            for saturation in [0, 9, 32, 61, 83, 100] {
                let choice = AccentChoice::Spectrum { hue, saturation };
                for theme in [LIGHT,DARK] {
                    assert_eq!(choice.coordinates(&theme), (hue, saturation));
                    let t = theme.with_accent(choice);
                    let label = luminance(t.on_accent);
                    for fill in [t.accent, t.accent_hover, t.accent_pressed] {
                        let bg = luminance(fill);
                        assert!((label.max(bg)+0.05)/(label.min(bg)+0.05) >= 4.5, "{hue} {saturation}");
                    }
                }
            }
        }
    }

    #[test]
    fn theme_morph_keeps_foregrounds_readable_including_reversals() {
        let pink = DARK.with_accent(AccentChoice::Spectrum { hue: 317, saturation: 89 });
        let half = LIGHT.blend(pink, 0.51);
        for (from, to) in [(DARK, LIGHT), (LIGHT, DARK), (LIGHT, pink), (half, LIGHT), (half, DARK)] {
            assert_eq!(from.blend(to, 0.), from);
            assert_eq!(from.blend(to, 1.), to);
            for i in 1..=240 {
                let t = from.blend(to, i as f32 / 241.);
                for (text, surface) in [
                    (t.ink, t.surface_base),
                    (t.ink_muted, t.surface_base),
                    (t.accent_text, t.surface_base),
                    (t.term_fg, t.term_bg),
                    (t.term_dim, t.term_bg),
                    (t.on_accent, t.accent),
                ] {
                    let a = luminance(text);
                    let b = luminance(surface);
                    assert!((a.max(b)+0.05)/(a.min(b)+0.05) >= 4.5, "{i}: {text:?} on {surface:?}");
                }
            }
        }
    }

    #[test]
    fn small_control_labels_stay_legible_on_light_and_dark_tints() {
        let ratio = |a: Color, b: Color| {
            let (a, b) = (luminance(a), luminance(b));
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        };
        for t in [DARK, LIGHT, DARK.with_accent(AccentChoice::Rose)] {
            for base in [Color::rgb_hex(0x16243d), Color::WHITE, t.surface_base] {
                for opacity in [0.115, 0.19, 0.28] {
                    let tint = base.mix(t.accent, opacity);
                    let label = on_small_control(t.accent_text, tint);
                    let best = ratio(tint, Color::WHITE).max(ratio(tint, Color::BLACK));
                    assert!(ratio(label, tint) >= best.min(6.1));
                }
            }
        }
        // The navy counter key needs a lighter blue with the same hue.
        let paper = Color::rgb_hex(0x142b4d);
        let ink = Color::rgb_hex(0x5c96dc);
        let label = on_small_control(ink, paper);
        assert!(label.b > label.g && label.g > label.r && label.r > ink.r);
        assert_eq!(on_small_control(Color::WHITE, paper), Color::WHITE);
        assert!(ratio(label, paper) >= 6.1);
    }

    #[test]
    fn dimmer_preserves_control_and_caption_contrast_at_both_polarities() {
        for (ink, paper, interactive) in [
            (0x86bbff, 0x11222f, true),
            (0x888888, 0x101814, false),
            (0xffffff, 0x000000, true),
            (0x000000, 0xffffff, false),
            (0x11222f, 0x86bbff, true),
        ] {
            let (ink, paper) = (Color::rgb_hex(ink), Color::rgb_hex(paper));
            let limit = dim_limit(ink, paper, 0.78, interactive);
            assert!(limit > 0.1 && limit < 0.78);
            assert_eq!(dim_limit(ink, paper, limit, interactive), limit);
            for brightness in [0., 0.01, 0.25, 0.5, 1.] {
                let alpha = limit * (1. - brightness);
                let a = luminance(ink.mix(Color::BLACK, alpha));
                let b = luminance(paper.mix(Color::BLACK, alpha));
                let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                assert!(ratio >= if interactive { 4.5 } else { 3. });
            }
        }
        assert_eq!(dim_limit(Color::WHITE, Color::WHITE, 0.78, true), 0.);
    }

    #[test]
    fn custom_accent_changes_family() {
        let t = LIGHT.with_accent(AccentChoice::Rose);
        assert_ne!(t.accent, LIGHT.accent);
        assert_eq!(t.accent_line, t.accent);
    }
}
