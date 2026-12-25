//! Обои рабочего стола: `ob-wall--a/b` и ambient-сцены `ob-stage--*`.
//!
//! Обои — статичный пакет кадра с ключом кэша: GPU и программный рендерер
//! рисуют их один раз и переиспользуют, пока не сменится тема, размер
//! экрана или выбор обоев. Поэтому даже тяжёлые размытые волны ничего не
//! стоят в установившемся режиме.

extern crate alloc;

/// Fixed-size serialization for a wallpaper preference.
pub mod preference;

/// Installation and migration of the example photograph.
#[cfg(feature = "system")]
pub mod sample;

use alloc::{sync::Arc, vec::Vec};

use crate::color::Color;
use crate::geom::{Rect, Vec2};
use crate::gfx::{Paint, Painter, bitmap::BitmapWallpaper};
use crate::math;
use crate::tokens::{Theme, noise};

/// Вариант обоев.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wallpaper {
    /// `ob-wall--a`: синий слева сверху, волны, кольца справа.
    WallA,
    /// `ob-wall--b`: зеркальная композиция с голубым справа.
    WallB,
    /// `ob-stage--aurora`: переплетение blue/cyan/indigo/teal/rose.
    Aurora,
    /// `ob-stage--mesh`: сетка пересекающихся эллипсов.
    Mesh,
    /// `ob-stage--spot`: один источник света сверху.
    Spot,
    /// `ob-stage--linear`: диагональный глубокий синий.
    Linear,
    /// Чистый `surface-base` без градиента.
    Flat,
    /// PNG «Альпийское озеро».
    Alpine,
    /// PNG «Туманный лес».
    Rainforest,
    /// Рисованные террасы в сумерках.
    RiceTerraces,
    /// Пиксельный замок над рекой.
    PixelCastle,
    /// Рисованный замок над облаками.
    CloudCastle,
    /// Абстрактная иллюстрация «Ледяной изгиб».
    GlacierArc,
    /// The evening glass wave, paired with the light desktop wallpaper.
    Tide,
    /// The daylight glass wave, paired with the dark desktop wallpaper.
    TideDay,
    /// Lumen's indigo lenses, composed for portrait and landscape crops.
    Lumen,
    /// The daylight counterpart of Lumen.
    LumenDay,
    /// Рассвет.
    Dawn,
    /// Кольца.
    Orbit,
    /// Лагуна.
    Lagoon,
}

impl Wallpaper {
    /// Все варианты (порядок в настройках).
    pub const ALL: [Wallpaper; 20] = [
        Wallpaper::WallA,
        Wallpaper::WallB,
        Wallpaper::Aurora,
        Wallpaper::Mesh,
        Wallpaper::Spot,
        Wallpaper::Linear,
        Wallpaper::Flat,
        Wallpaper::Alpine,
        Wallpaper::Rainforest,
        Wallpaper::RiceTerraces,
        Wallpaper::PixelCastle,
        Wallpaper::CloudCastle,
        Wallpaper::GlacierArc,
        Wallpaper::Tide,
        Wallpaper::TideDay,
        Wallpaper::Lumen,
        Wallpaper::LumenDay,
        Wallpaper::Dawn,
        Wallpaper::Orbit,
        Wallpaper::Lagoon,
    ];

    /// Stable ASCII preset key, independent of its title and menu position.
    ///
    /// Existing keys are reserved for their current presets. For example,
    /// `Wallpaper::PixelCastle.key()` is always `"pixel-castle"`.
    pub const fn key(self) -> &'static str {
        match self {
            Self::WallA => "wall-a",
            Self::WallB => "wall-b",
            Self::Aurora => "aurora",
            Self::Mesh => "mesh",
            Self::Spot => "spot",
            Self::Linear => "linear",
            Self::Flat => "flat",
            Self::Alpine => "alpine",
            Self::Rainforest => "rainforest",
            Self::RiceTerraces => "rice-terraces",
            Self::PixelCastle => "pixel-castle",
            Self::CloudCastle => "cloud-castle",
            Self::GlacierArc => "glacier-arc",
            Self::Dawn => "dawn",
            Self::Orbit => "orbit",
            Self::Lagoon => "lagoon",
            Self::Tide => "tide",
            Self::TideDay => "tide-day",
            Self::Lumen => "lumen",
            Self::LumenDay => "lumen-day",
        }
    }

    pub(crate) fn variant(self, mode: crate::tokens::ThemeMode) -> Self {
        let day = mode == crate::tokens::ThemeMode::Light;
        match self {
            Self::Tide | Self::TideDay => if day { Self::TideDay } else { Self::Tide },
            Self::Lumen | Self::LumenDay => if day { Self::LumenDay } else { Self::Lumen },
            other => other,
        }
    }

    /// Resolve an exact preset key without guessing or falling back.
    ///
    /// ```
    /// use orbita_ui::shell::Wallpaper;
    /// assert_eq!(Wallpaper::from_key("alpine"), Some(Wallpaper::Alpine));
    /// assert_eq!(Wallpaper::from_key("ALPINE"), None);
    /// ```
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|preset| preset.key() == key)
    }

    /// Название для списка выбора.
    pub fn title(self) -> &'static str {
        match self {
            Wallpaper::WallA => "Орбита",
            Wallpaper::WallB => "Прибой",
            Wallpaper::Aurora => "Aurora",
            Wallpaper::Mesh => "Mesh",
            Wallpaper::Spot => "Spot",
            Wallpaper::Linear => "Linear",
            Wallpaper::Flat => "Без градиента",
            Wallpaper::Alpine => "Альпийское озеро · PNG",
            Wallpaper::Rainforest => "Туманный лес · PNG",
            Wallpaper::RiceTerraces => "Рисовые террасы · PNG",
            Wallpaper::PixelCastle => "Пиксельный замок · PNG",
            Wallpaper::CloudCastle => "Замок над облаками · PNG",
            Wallpaper::GlacierArc => "Ледяной изгиб · PNG",
            Wallpaper::Tide => "Прилив · ночь",
            Wallpaper::TideDay => "Прилив · день",
            Wallpaper::Lumen => "Люмен · ночь",
            Wallpaper::LumenDay => "Люмен · день",
            Wallpaper::Dawn => "Рассвет · PNG",
            Wallpaper::Orbit => "Кольца · PNG",
            Wallpaper::Lagoon => "Лагуна · PNG",
        }
    }

    /// Индекс варианта.
    pub fn index(self) -> usize {
        Wallpaper::ALL.iter().position(|w| *w == self).unwrap_or(0)
    }

    /// Вариант по индексу.
    pub fn from_index(i: usize) -> Wallpaper {
        *Wallpaper::ALL.get(i).unwrap_or(&Wallpaper::WallA)
    }

    /// Encoded immutable JPEG or PNG, or none for a procedural wallpaper.
    pub fn source(self) -> Option<&'static [u8]> {
        match self {
            Self::Tide => Some(include_bytes!("../../../../assets/wallpapers/tide.jpg")),
            Self::TideDay => Some(include_bytes!("../../../../assets/wallpapers/tide-day.jpg")),
            Self::Lumen => Some(include_bytes!("../../../../assets/wallpapers/lumen.jpg")),
            Self::LumenDay => Some(include_bytes!("../../../../assets/wallpapers/lumen-day.jpg")),
            _ => self.png(),
        }
    }

    /// Decode a built-in bitmap in a worker without touching desktop state.
    pub fn decode(self) -> Option<BitmapWallpaper> {
        BitmapWallpaper::picture(self.source()?)
    }

    /// Returns original bundled PNG bytes, or None for all other choices.
    /// Bundled full-resolution source for background decoding.
    pub fn png(self) -> Option<&'static [u8]> {
        // A named array keeps one address across codegen units. Taking the
        // constant by value from both the kernel and the desktop can emit
        // another 1.2 MiB blob in the EFI's read-only data.
        static ALPINE: [u8; include_bytes!("../../../../assets/wallpapers/alpine.png").len()] =
            *include_bytes!("../../../../assets/wallpapers/alpine.png");
        const RAINFOREST: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/wallpapers/rainforest.png"));
        const RICE: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/wallpapers/rice-terraces.png"));
        const CASTLE: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/wallpapers/pixel-castle.png"));
        const CLOUD: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/wallpapers/cloud-castle.png"));
        const GLACIER_ARC: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/wallpapers/glacier-arc.png"));
        match self {
            Self::Alpine => Some(&ALPINE),
            Self::Rainforest => Some(RAINFOREST),
            Self::RiceTerraces => Some(RICE),
            Self::PixelCastle => Some(CASTLE),
            Self::CloudCastle => Some(CLOUD),
            Self::GlacierArc => Some(GLACIER_ARC),
            Self::Dawn => Some(include_bytes!("../../../../assets/wallpapers/dawn.png")),
            Self::Orbit => Some(include_bytes!("../../../../assets/wallpapers/orbit.png")),
            Self::Lagoon => Some(include_bytes!("../../../../assets/wallpapers/lagoon.png")),
            _ => None,
        }
    }

    /// A small independent opaque RGB asset for a Settings preview.
    ///
    /// Returns exactly the authored 96×60 PNG for built-in bitmap
    /// wallpapers, or `None` for procedural presets. It does not decode
    /// or populate the full-size wallpaper cache.
    pub fn preview_png(self) -> Option<&'static [u8]> {
        let bytes: &[u8] = match self {
            Self::Alpine => include_bytes!("../../../../assets/wallpapers/previews/alpine.png"),
            Self::Rainforest => include_bytes!("../../../../assets/wallpapers/previews/rainforest.png"),
            Self::RiceTerraces => include_bytes!("../../../../assets/wallpapers/previews/rice-terraces.png"),
            Self::PixelCastle => include_bytes!("../../../../assets/wallpapers/previews/pixel-castle.png"),
            Self::CloudCastle => include_bytes!("../../../../assets/wallpapers/previews/cloud-castle.png"),
            Self::GlacierArc => include_bytes!("../../../../assets/wallpapers/previews/glacier-arc.png"),
            Self::Tide => include_bytes!("../../../../assets/wallpapers/previews/tide.png"),
            Self::TideDay => include_bytes!("../../../../assets/wallpapers/previews/tide-day.png"),
            Self::Lumen => include_bytes!("../../../../assets/wallpapers/previews/lumen.png"),
            Self::LumenDay => include_bytes!("../../../../assets/wallpapers/previews/lumen-day.png"),
            Self::Dawn => include_bytes!("../../../../assets/wallpapers/previews/dawn.png"),
            Self::Orbit => include_bytes!("../../../../assets/wallpapers/previews/orbit.png"),
            Self::Lagoon => include_bytes!("../../../../assets/wallpapers/previews/lagoon.png"),
            _ => return None,
        };
        Some(bytes)
    }

}

/// Lazily decodes one 96×60 thumbnail per built-in bitmap. This cache is
/// separate from the selected full-screen bitmap and never reads its bytes.
#[derive(Default)]
pub struct PreviewCache {
    thumbnails: [Option<Option<Arc<BitmapWallpaper>>>; 13],
    procedural: [Option<Arc<BitmapWallpaper>>; 14],
}

impl PreviewCache {
    /// Cached painter output for the seven theme-dependent choices. Avoid
    /// recording the full desktop wave meshes under a thumbnail transform.
    pub(crate) fn procedural(&mut self, wp: Wallpaper, theme: &Theme) -> Option<(usize, Arc<BitmapWallpaper>)> {
        const SIZE: usize = 96 * 60 * 3;
        const TILES: &[u8; SIZE * 14] = include_bytes!("../../../../assets/wallpapers/previews/procedural.rgb");
        let index = wp.index();
        if index >= 7 { return None; }
        let i = index + 7 * usize::from(theme.mode == crate::tokens::ThemeMode::Light);
        let tile = &mut self.procedural[i];
        if tile.is_none() {
            *tile = Some(Arc::new(BitmapWallpaper::from_rgb24(96, 60, &TILES[i * SIZE..][..SIZE])?));
        }
        Some((Wallpaper::ALL.len() + i, tile.as_ref()?.clone()))
    }

    /// Return a shared cached thumbnail for `wallpaper`, or `None` for a
    /// procedural style or invalid preview. Failures are remembered for this
    /// cache lifetime; no image is retried on a subsequent frame.
    ///
    /// ```
    /// use orbita_ui::shell::wallpaper::{PreviewCache, Wallpaper};
    /// let mut cache = PreviewCache::default();
    /// assert_eq!(cache.get(Wallpaper::Alpine).unwrap().dimensions(), (96, 60));
    /// assert!(cache.get(Wallpaper::WallA).is_none());
    /// ```
    pub fn get(&mut self, wallpaper: Wallpaper) -> Option<&Arc<BitmapWallpaper>> {
        let slot = match wallpaper {
            Wallpaper::Alpine => 0,
            Wallpaper::Rainforest => 1,
            Wallpaper::RiceTerraces => 2,
            Wallpaper::PixelCastle => 3,
            Wallpaper::CloudCastle => 4,
            Wallpaper::GlacierArc => 5,
            Wallpaper::Tide => 6,
            Wallpaper::TideDay => 7,
            Wallpaper::Lumen => 8,
            Wallpaper::LumenDay => 9,
            Wallpaper::Dawn => 10,
            Wallpaper::Orbit => 11,
            Wallpaper::Lagoon => 12,
            _ => return None,
        };
        self.thumbnails[slot].get_or_insert_with(|| {
            let png = wallpaper.preview_png()?;
            if png.len() > 20 * 1024 {
                return None;
            }
            let decoded = BitmapWallpaper::decode_png(png).ok()?;
            (decoded.dimensions() == (96, 60)).then(|| Arc::new(decoded))
        }).as_ref()
    }
}

/// One committed background, its most recent image and rejected immutable
/// presets. A new decode evicts the spare before allocating another surface.
pub(super) struct BitmapCache {
    active: Wallpaper,
    rejected: [bool; Wallpaper::ALL.len()],
    bitmap: Option<Arc<BitmapWallpaper>>,
    spare: Option<(Wallpaper, Arc<BitmapWallpaper>)>,
}

impl Default for BitmapCache {
    fn default() -> Self {
        Self {
            active: Wallpaper::WallA,
            rejected: [false; Wallpaper::ALL.len()],
            bitmap: None,
            spare: None,
        }
    }
}

impl BitmapCache {
    /// Returns the last successfully decoded or procedural preset.
    pub(super) fn committed(&self) -> Wallpaper {
        self.active
    }

    pub(super) fn is_ready(&self, preset: Wallpaper) -> bool {
        preset == self.active || self.rejected[preset.index()] || preset.source().is_none()
            || self.spare.as_ref().is_some_and(|(wp, _)| *wp == preset)
    }

    /// Resolve a requested preset before publishing its cache key. A corrupt
    /// bundled PNG leaves both the active preset and its pixels untouched.
    pub(super) fn select(&mut self, requested: &mut Wallpaper) -> Option<Arc<BitmapWallpaper>> {
        self.select_with(requested, BitmapWallpaper::picture)
    }

    pub(super) fn install(&mut self, preset: Wallpaper, bitmap: Option<BitmapWallpaper>) {
        let mut requested = preset;
        self.select_with(&mut requested, |_| bitmap);
    }

    pub(super) fn release_spare(&mut self) {
        self.spare = None;
    }

    fn commit(&mut self, preset: Wallpaper, next: Option<Arc<BitmapWallpaper>>) {
        // Leaving a daylight pair releases both large images when switching
        // to procedural art. A→B→A between photographs stays allocation free.
        self.spare = if next.is_none() && matches!(self.active,
            Wallpaper::Tide | Wallpaper::TideDay | Wallpaper::Lumen | Wallpaper::LumenDay) {
            None
        } else {
            self.bitmap.take().map(|old| (self.active, old))
        };
        self.active = preset;
        self.bitmap = next;
    }

    /// Reuse a recently displayed image, or release it before a different
    /// decode. Never allocate on this path.
    pub(super) fn restore(&mut self, preset: Wallpaper) -> bool {
        if self.active == preset { return true; }
        if let Some((old, pixels)) = self.spare.take() && old == preset {
            self.commit(preset, Some(pixels));
            return true;
        }
        false
    }

    fn select_with(
        &mut self,
        requested: &mut Wallpaper,
        decode: impl FnOnce(&[u8]) -> Option<BitmapWallpaper>,
    ) -> Option<Arc<BitmapWallpaper>> {
        if !self.restore(*requested) {
            let index = requested.index();
            if !self.rejected[index] {
                match requested.source() {
                    None => self.commit(*requested, None),
                    Some(bytes) => match decode(bytes) {
                        Some(bitmap) => self.commit(*requested, Some(Arc::new(bitmap))),
                        None => self.rejected[index] = true,
                    },
                }
            }
        }
        *requested = self.active;
        self.bitmap.clone()
    }
}

/// Аппроксимирует кубическую кривую Безье ломаной.
fn cubic(out: &mut Vec<Vec2>, p0: Vec2, p1: Vec2, p2: Vec2, p3: Vec2, steps: usize) {
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let mt = 1.0 - t;
        let x = mt * mt * mt * p0.x + 3.0 * mt * mt * t * p1.x + 3.0 * mt * t * t * p2.x + t * t * t * p3.x;
        let y = mt * mt * mt * p0.y + 3.0 * mt * mt * t * p1.y + 3.0 * mt * t * t * p2.y + t * t * t * p3.y;
        out.push(Vec2::new(x, y));
    }
}

/// Волна из макета: `M x0 y0 C c1 c2 p S c3 p2` (две кубические кривые,
/// вторая — со зеркальной контрольной точкой).
fn wave(m: Vec2, c1: Vec2, c2: Vec2, p: Vec2, c3: Vec2, p2: Vec2) -> Vec<Vec2> {
    let mut pts = alloc::vec![m];
    cubic(&mut pts, m, c1, c2, p, 24);
    let r = Vec2::new(2.0 * p.x - c2.x, 2.0 * p.y - c2.y);
    cubic(&mut pts, p, r, c3, p2, 24);
    pts
}

/// Рисует обои на весь экран.
///
/// Принимает: рисовальщик, тему, вариант, экран (логические px) и признак
/// включённого шума. Вызывать в начале кадра — внутри `begin_cached`.
pub fn draw(p: &mut Painter, t: &Theme, wp: Wallpaper, screen: Rect, noise_on: bool) {
    p.rect(screen, 0.0, Paint::Solid(t.surface_base));
    let s = t.amb_strength;
    let blob = |p: &mut Painter, area: Rect, rx: f32, ry: f32, cx: f32, cy: f32, c: Color, k: f32, end: f32| {
        p.rect(area, 0.0, Paint::blob(cx, cy, rx, ry, c.percent(k), end));
    };
    match wp {
        Wallpaper::WallA | Wallpaper::WallB => {
            let a = wp == Wallpaper::WallA;
            if a {
                blob(p, screen, 0.60, 0.80, 0.06, 0.00, t.amb_blue, s, 0.70);
                blob(p, screen, 0.50, 0.70, 1.00, 0.18, t.amb_indigo, s, 0.70);
                blob(p, screen, 0.60, 0.70, 0.68, 1.12, t.amb_cyan, s * 0.7, 0.70);
                blob(p, screen, 0.40, 0.50, 0.00, 1.00, t.amb_teal, s * 0.6, 0.70);
                blob(p, screen, 0.30, 0.40, 0.55, 0.40, t.amb_rose, s * 0.25, 0.70);
            } else {
                blob(p, screen, 0.60, 0.80, 1.00, 0.00, t.amb_cyan, s, 0.70);
                blob(p, screen, 0.55, 0.75, 0.00, 0.30, t.amb_blue, s, 0.70);
                blob(p, screen, 0.60, 0.70, 0.30, 1.15, t.amb_indigo, s, 0.70);
                blob(p, screen, 0.40, 0.50, 1.00, 1.00, t.amb_teal, s * 0.7, 0.70);
                blob(p, screen, 0.30, 0.40, 0.45, 0.55, t.amb_amber, s * 0.25, 0.70);
            }
            draw_waves(p, t, screen, !a);
        }
        Wallpaper::Aurora => {
            blob(p, screen, 0.52, 0.62, 0.12, 0.16, t.amb_blue, s, 0.72);
            blob(p, screen, 0.46, 0.56, 0.88, 0.10, t.amb_cyan, s * 0.8, 0.70);
            blob(p, screen, 0.54, 0.64, 0.80, 0.92, t.amb_indigo, s, 0.72);
            blob(p, screen, 0.40, 0.50, 0.14, 0.92, t.amb_teal, s * 0.65, 0.72);
            blob(p, screen, 0.28, 0.36, 0.52, 0.48, t.amb_rose, s * 0.3, 0.72);
        }
        Wallpaper::Mesh => {
            blob(p, screen, 0.38, 0.46, 0.20, 0.30, t.amb_blue, s, 0.70);
            blob(p, screen, 0.34, 0.44, 0.46, 0.14, t.amb_teal, s * 0.7, 0.70);
            blob(p, screen, 0.36, 0.46, 0.74, 0.34, t.amb_cyan, s * 0.75, 0.70);
            blob(p, screen, 0.40, 0.50, 0.38, 0.78, t.amb_indigo, s, 0.70);
            blob(p, screen, 0.34, 0.44, 0.84, 0.84, t.amb_blue, s * 0.9, 0.70);
            blob(p, screen, 0.22, 0.30, 0.60, 0.60, t.amb_amber, s * 0.3, 0.70);
        }
        Wallpaper::Spot => {
            blob(p, screen, 0.60, 0.70, 0.50, -0.10, t.amb_blue, s, 0.72);
            blob(p, screen, 0.40, 0.50, 1.00, 1.00, t.amb_indigo, s * 0.55, 0.72);
        }
        Wallpaper::Linear => {
            let k = if t.mode == crate::tokens::ThemeMode::Dark { 0.9 } else { 0.5 };
            p.rect(
                screen,
                0.0,
                Paint::Linear {
                    angle: 135.0,
                    c0: t.accent_deep.fade(k),
                    c1: t.amb_blue.mix(t.accent_deep, 0.15).mix(t.amb_cyan, 0.45).fade(k),
                    c2: t.amb_teal.mix(t.amb_cyan, 0.3).fade(k),
                    mid: 0.55,
                },
            );
        }
        _ => {}
    }
    if noise_on && wp != Wallpaper::Flat && wp.source().is_none() {
        p.noise(screen, 0.0, noise::SUBTLE * 1.6);
    }
}

/// Волны и кольца из SVG-обоев макета (viewBox 1280×720, `slice`).
fn draw_waves(p: &mut Painter, t: &Theme, screen: Rect, mirror: bool) {
    // preserveAspectRatio="xMidYMid slice": масштаб по большей стороне.
    let k = math::max(screen.w / 1280.0, screen.h / 720.0);
    let ox = screen.x + (screen.w - 1280.0 * k) * 0.5;
    let oy = screen.y + (screen.h - 720.0 * k) * 0.5;
    let map = |x: f32, y: f32| -> Vec2 {
        let x = if mirror { 1280.0 - x } else { x };
        Vec2::new(ox + x * k, oy + y * k)
    };
    let v = |x: f32, y: f32| map(x, y);
    let bounds = Rect::new(ox, oy, 1280.0 * k, 720.0 * k);
    let grad = |c0: Color, c1: Color, c2: Color, a: f32| {
        let (c0, c2) = if mirror { (c2, c0) } else { (c0, c2) };
        Paint::Linear { angle: 90.0, c0: c0.fade(a), c1: c1.fade(a), c2: c2.fade(a), mid: 0.55 }
    };
    // Толстые размытые полосы (`.bl`: blur 34px).
    let band1 = wave(v(-80.0, 580.0), v(220.0, 400.0), v(430.0, 720.0), v(720.0, 540.0), v(1120.0, 300.0), v(1380.0, 420.0));
    p.polyline(&band1, false, 150.0 * k, 34.0 * k, grad(t.amb_blue, t.amb_cyan, t.amb_indigo, 0.5), bounds);
    let band2 = wave(v(-80.0, 300.0), v(260.0, 150.0), v(520.0, 330.0), v(820.0, 170.0), v(1180.0, 40.0), v(1380.0, 130.0));
    p.polyline(&band2, false, 90.0 * k, 34.0 * k, grad(t.amb_blue, t.amb_cyan, t.amb_indigo, 0.38), bounds);
    // Тонкие линии (`.bs`: blur 1px), шаг 14px.
    for i in 0..8 {
        let dy = i as f32 * 14.0;
        let line = wave(
            v(-80.0, 540.0 + dy),
            v(220.0, 360.0 + dy),
            v(430.0, 680.0 + dy),
            v(720.0, 500.0 + dy),
            v(1120.0, 260.0 + dy),
            v(1380.0, 380.0 + dy),
        );
        p.polyline(&line, false, 1.2 * k, 0.8 * k, grad(t.amb_cyan, t.amb_cyan.mix(t.amb_blue, 0.5), t.amb_blue, 0.42), bounds);
    }
    // Концентрические кольца цвета `ink` с прозрачностью 10%.
    let c = map(1010.0, 250.0);
    for r in [130.0, 210.0, 300.0, 400.0] {
        let mut pts = Vec::with_capacity(97);
        for i in 0..=96 {
            let a = i as f32 / 96.0 * core::f32::consts::TAU;
            pts.push(Vec2::new(c.x + math::cos(a) * r * k, c.y + math::sin(a) * r * k));
        }
        p.polyline(&pts, false, 1.0 * k, 0.6 * k, Paint::Solid(t.ink.with_alpha(0.1)), bounds);
    }
}

/// Returns the nonzero render-cache key for wallpaper `wp` at `w × h`
/// physical pixels, using the backdrop palette from `t` and visible
/// wallpaper noise. The UI accent does not affect the backdrop palette.
///
/// For example, accent-only changes leave the key unchanged:
/// ```
/// use orbita_ui::{shell::wallpaper::{Wallpaper, cache_key}, tokens::{AccentChoice, DARK}};
/// assert_eq!(
///     cache_key(&DARK, Wallpaper::WallA, 1920, 1080, true),
///     cache_key(&DARK.with_accent(AccentChoice::Teal), Wallpaper::WallA, 1920, 1080, true),
/// );
/// ```
pub fn cache_key(t: &Theme, wp: Wallpaper, w: u32, h: u32, noise_on: bool) -> u32 {
    let mut k = 0x9e37_79b9u32;
    let mut mix = |v: u32| {
        k ^= v.wrapping_add(0x7f4a_7c15).wrapping_add(k << 6).wrapping_add(k >> 2);
    };
    for v in [wp.index() as u32, w, h, (noise_on && wp != Wallpaper::Flat && wp.source().is_none()) as u32] {
        mix(v);
    }
    // Hash the paint inputs rather than the unrelated interactive accent.
    // Keep these in sync with draw() and draw_waves().
    let mut mix_palette = |strength: Option<u32>, colors: &[Color]| {
        if let Some(v) = strength {
            mix(v);
        }
        for color in colors {
            for component in color.to_array() {
                mix(component.to_bits());
            }
        }
    };
    let ambient = Some(t.amb_strength.to_bits());
    match wp {
        Wallpaper::WallA | Wallpaper::WallB => mix_palette(ambient, &[
            t.surface_base, t.amb_blue, t.amb_indigo, t.amb_cyan, t.amb_teal,
            if wp == Wallpaper::WallA { t.amb_rose } else { t.amb_amber }, t.ink,
        ]),
        Wallpaper::Aurora => mix_palette(ambient, &[
            t.surface_base, t.amb_blue, t.amb_cyan, t.amb_indigo, t.amb_teal, t.amb_rose,
        ]),
        Wallpaper::Mesh => mix_palette(ambient, &[
            t.surface_base, t.amb_blue, t.amb_teal, t.amb_cyan, t.amb_indigo, t.amb_amber,
        ]),
        Wallpaper::Spot => mix_palette(ambient, &[t.surface_base, t.amb_blue, t.amb_indigo]),
        Wallpaper::Linear => mix_palette(Some(t.mode as u32), &[
            t.surface_base, t.accent_deep, t.amb_blue, t.amb_cyan, t.amb_teal,
        ]),
        Wallpaper::Flat => mix_palette(None, &[t.surface_base]),
        // Opaque image files contain the entire background in either theme.
        _ => {}
    }
    k | 1
}

#[cfg(test)]
mod cache_tests {
    use super::*;
    use crate::tokens::{AccentChoice, ThemeMode};

    #[test]
    fn desktop_paints_stay_identical_for_every_accent() {
        let (w, h) = (640, 360);
        let screen = Rect::new(0.0, 0.0, w as f32, h as f32);
        let mut painter = Painter::new();
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let base = Theme::for_mode(mode);
            for wp in Wallpaper::ALL {
                for noise in [false, true] {
                    painter.begin_frame(w, h, 1.0, base.surface_base);
                    draw(&mut painter, &base, wp, screen, noise);
                    let expected = painter.end_frame().clone();
                    let key = cache_key(&base, wp, w, h, noise);
                    for choice in AccentChoice::ALL {
                        let theme = base.with_accent(choice);
                        assert_eq!(cache_key(&theme, wp, w, h, noise), key);
                        painter.begin_frame(w, h, 1.0, theme.surface_base);
                        draw(&mut painter, &theme, wp, screen, noise);
                        let got = painter.end_frame();
                        assert_eq!(got.clear, expected.clear);
                        assert_eq!(got.instances, expected.instances);
                        assert_eq!(got.segments, expected.segments);
                    }
                }
            }
        }
    }

    #[test]
    fn visible_changes_still_invalidate_the_wallpaper() {
        let theme = Theme::for_mode(ThemeMode::Dark);
        let other = Theme::for_mode(ThemeMode::Light);
        let key = cache_key(&theme, Wallpaper::WallA, 640, 360, true);
        assert_ne!(cache_key(&other, Wallpaper::WallA, 640, 360, true), key);
        assert_ne!(cache_key(&theme, Wallpaper::WallB, 640, 360, true), key);
        assert_ne!(cache_key(&theme, Wallpaper::WallA, 800, 450, true), key);
        assert_ne!(cache_key(&theme, Wallpaper::WallA, 640, 360, false), key);
        assert_eq!(cache_key(&theme, Wallpaper::Flat, 640, 360, false),
            cache_key(&theme, Wallpaper::Flat, 640, 360, true));
        let custom = Theme { accent_deep: Color::WHITE, ..theme };
        assert_ne!(cache_key(&custom, Wallpaper::Linear, 640, 360, true),
            cache_key(&theme, Wallpaper::Linear, 640, 360, true));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_unique_round_trip_and_preserve_legacy_indices() {
        let expected = [
            "wall-a", "wall-b", "aurora", "mesh", "spot", "linear", "flat", "alpine",
            "rainforest", "rice-terraces", "pixel-castle", "cloud-castle", "glacier-arc", "tide", "tide-day", "lumen", "lumen-day",
            "dawn", "orbit", "lagoon",
        ];
        assert_eq!(Wallpaper::ALL.len(), expected.len());
        for (index, (preset, key)) in Wallpaper::ALL.into_iter().zip(expected).enumerate() {
            assert_eq!(preset.key(), key);
            assert_eq!(Wallpaper::from_key(key), Some(preset));
            assert_eq!(preset.index(), index);
            assert_eq!(Wallpaper::from_index(index), preset);
            assert!(!expected[..index].contains(&key));
        }
        for unknown in ["", "7", "Alpine", "alpine ", "alpine\0", "alpine\n", "Орбита"] {
            assert_eq!(Wallpaper::from_key(unknown), None);
        }
    }

    #[test]
    fn desktop_shell_command_accepts_each_key_and_keeps_numeric_and_cycle_input() {
        use crate::shell::{Desktop, Settings};

        let mut settings = Settings::default();
        for (index, wallpaper) in Wallpaper::ALL.into_iter().enumerate() {
            let line = alloc::format!("wallpaper {}", wallpaper.key());
            assert!(Desktop::shell_command(&mut settings, &line).is_some());
            assert_eq!(settings.wallpaper, wallpaper);

            let line = alloc::format!("wallpaper {index}");
            assert!(Desktop::shell_command(&mut settings, &line).is_some());
            assert_eq!(settings.wallpaper, wallpaper);
        }
        assert!(Desktop::shell_command(&mut settings, "wallpaper").is_some());
        assert_eq!(settings.wallpaper, Wallpaper::WallA);
    }

    use crate::{FrameInput, gfx::soft::{SoftRenderer, rasterize_range}, shell::Desktop, system::DemoSystem};

    #[test]
    fn builtin_bitmap_previews_are_independent_and_bounded() {
        let mut seen: Vec<&[u8]> = Vec::new();
        for wallpaper in Wallpaper::ALL {
            match (wallpaper.preview_png(), wallpaper.source()) {
                (None, None) => {}
                (Some(preview), Some(original)) => {
                    assert!(preview.len() < 20 * 1024 && preview.len() < original.len());
                    assert_eq!(crate::gfx::bitmap::BitmapWallpaper::decode_png(preview)
                        .unwrap().dimensions(), (96, 60));
                    assert!(!seen.contains(&preview));
                    seen.push(preview);
                }
                _ => panic!("bitmap without its own preview"),
            }
        }
        assert_eq!(seen.len(), 13);
    }

    #[test]
    fn preview_cache_reuses_fixed_surfaces_without_replacing_the_full_image() {
        let mut previews = PreviewCache::default();
        let mut background = BitmapCache::default();
        let mut selected = Wallpaper::Alpine;
        let full_before = background.select(&mut selected).unwrap();
        let bitmap_choices = [Wallpaper::Alpine, Wallpaper::Rainforest, Wallpaper::RiceTerraces,
            Wallpaper::PixelCastle, Wallpaper::CloudCastle, Wallpaper::GlacierArc,
            Wallpaper::Dawn, Wallpaper::Orbit, Wallpaper::Lagoon];
        let objects = bitmap_choices.map(|kind| previews.get(kind).unwrap().clone());
        for (kind, expected) in bitmap_choices.into_iter().zip(objects.iter()) {
            assert!(Arc::ptr_eq(previews.get(kind).unwrap(), expected));
            assert_eq!(expected.dimensions(), (96, 60));
            assert!(!Arc::ptr_eq(expected, &full_before));
        }
        assert!(previews.get(Wallpaper::WallA).is_none());
        assert!(Arc::ptr_eq(&background.select(&mut selected).unwrap(), &full_before));
    }

    #[test]
    fn tide_reuses_one_alternate_and_honours_an_explicit_choice_at_login() {
        let mut d = crate::Desktop::new(crate::system::DemoSystem::boxed());
        d.settings.mode = crate::tokens::ThemeMode::Light;
        d.restore_wallpaper(Wallpaper::Tide);
        d.prepare_initial_background();
        assert_eq!(d.committed_wallpaper(), Wallpaper::Tide);
        let cache = &mut d.bitmap_wallpaper;
        let first = cache.bitmap.clone().unwrap();
        assert!(!cache.is_ready(Wallpaper::TideDay));
        let mut wp = Wallpaper::TideDay;
        let day = cache.select(&mut wp).unwrap();
        for (preset, expected) in [(Wallpaper::Tide, &first), (Wallpaper::TideDay, &day)] {
            assert!(cache.is_ready(preset));
            wp = preset;
            let actual = cache.select_with(&mut wp, |_| panic!("unnecessary decode")).unwrap();
            assert!(Arc::ptr_eq(expected, &actual));
        }
        wp = Wallpaper::Flat;
        cache.select(&mut wp);
        assert!(!cache.is_ready(Wallpaper::Tide));
        assert_eq!(Arc::strong_count(&first), 1);
        assert_eq!(Arc::strong_count(&day), 1);
    }

    #[test]
    fn both_procedural_palettes_reuse_independent_preview_cards() {
        let mut cache = PreviewCache::default();
        for wp in Wallpaper::ALL {
            if wp.source().is_some() {
                assert!(cache.procedural(wp, &crate::tokens::DARK).is_none());
                continue;
            }
            let (dark, a) = cache.procedural(wp, &crate::tokens::DARK).unwrap();
            let (light, b) = cache.procedural(wp, &crate::tokens::LIGHT).unwrap();
            assert_ne!(dark, light);
            assert_eq!(a.dimensions(), (96, 60));
            assert!(!Arc::ptr_eq(&a, &b));
            assert!(Arc::ptr_eq(&a, &cache.procedural(wp, &crate::tokens::DARK).unwrap().1));
        }
    }

    #[test]
    fn revisiting_a_bitmap_skips_decode_and_responds_to_memory_pressure() {
        let mut cache = BitmapCache::default();
        let mut current = Wallpaper::Alpine;
        let a = cache.select(&mut current).unwrap();
        current = Wallpaper::Dawn;
        let b = cache.select(&mut current).unwrap();
        for (mut choice, reference) in [(Wallpaper::Alpine, &a), (Wallpaper::Dawn, &b)] {
            let restored = cache.select_with(&mut choice, |_| panic!("unnecessary decode")).unwrap();
            assert!(Arc::ptr_eq(&restored, reference));
        }
        cache.release_spare();
        assert!(!cache.restore(Wallpaper::Alpine));
        assert_eq!(cache.committed(), Wallpaper::Dawn);
        current = Wallpaper::Flat;
        assert!(cache.select(&mut current).is_none());
        assert!(cache.restore(Wallpaper::Dawn));
    }

    #[test]
    fn invalid_builtin_png_preserves_pixels_and_selection_without_retry() {
        let mut cache = BitmapCache::default();
        let mut selected = Wallpaper::Alpine;
        let previous = cache.select(&mut selected).unwrap();

        selected = Wallpaper::Rainforest;
        let retained = cache.select_with(&mut selected, |_| {
            BitmapWallpaper::decode_png(b"invalid bundled image").ok()
        });
        assert_eq!(selected, Wallpaper::Alpine);
        assert!(Arc::ptr_eq(retained.as_ref().unwrap(), &previous));

        selected = Wallpaper::Rainforest;
        let retained = cache.select_with(&mut selected, |_| panic!("retries immutable image"));
        assert_eq!(selected, Wallpaper::Alpine);
        assert!(Arc::ptr_eq(retained.as_ref().unwrap(), &previous));

        selected = Wallpaper::Spot;
        assert!(cache.select(&mut selected).is_none());
        selected = Wallpaper::Rainforest;
        assert!(cache.select(&mut selected).is_none());
        assert_eq!(selected, Wallpaper::Spot);
        selected = Wallpaper::CloudCastle;
        assert_eq!(cache.select(&mut selected).unwrap().dimensions(), (1152, 648));
        assert_eq!(selected, Wallpaper::CloudCastle);
    }

    #[test]
    fn builtin_images_fill_the_cached_background_for_both_renderer_paths() {
        let mut d = Desktop::new(DemoSystem::boxed());
        let input = FrameInput { width: 320, height: 180, scale: 1.0, time: 3.0, ..Default::default() };
        let mut rendered = Vec::new();
        let mut on_screen = alloc::vec![0; 320 * 180];
        let mut software = SoftRenderer::new(320, 180);
        for (index, variant, dimensions) in [
            (7, Wallpaper::Alpine, (1280, 720)),
            (8, Wallpaper::Rainforest, (1280, 720)),
            (9, Wallpaper::RiceTerraces, (960, 540)),
            (10, Wallpaper::PixelCastle, (960, 540)),
            (11, Wallpaper::CloudCastle, (1152, 648)),
            (12, Wallpaper::GlacierArc, (960, 540)),
            (13, Wallpaper::Tide, (1672, 941)),
            (14, Wallpaper::TideDay, (1672, 941)),
            (15, Wallpaper::Lumen, (1920, 1080)),
            (16, Wallpaper::LumenDay, (1920, 1080)),
            (17, Wallpaper::Dawn, (1920, 1080)),
            (18, Wallpaper::Orbit, (1920, 1080)),
            (19, Wallpaper::Lagoon, (1920, 1080)),
        ] {
            assert_eq!(Wallpaper::from_index(index), variant);
            assert_eq!(variant.index(), index);
            d.settings.wallpaper = variant;
            {
                let frame = d.frame(&input);
                let photo = frame.bitmap_background.as_ref().unwrap();
                assert_eq!(photo.dimensions(), dimensions);
                assert_eq!(frame.batches[0].start, 0);
                assert_eq!(frame.batches[0].end, 0);
            }
            let frame = d.ui.p.frame();
            let atlas = &d.ui.p.fonts.atlas;
            let mut bg_bgra = alloc::vec![0; 320 * 180];
            rasterize_range(frame, atlas, 0, 0, &mut bg_bgra, 320, 180);
            assert!(bg_bgra.windows(2).filter(|p| p[0] != p[1]).count() > 1000);
            let static_only = crate::gfx::Frame {
                width: frame.width,
                height: frame.height,
                clear: frame.clear,
                bitmap_background: frame.bitmap_background.clone(),
                batches: alloc::vec![frame.batches[0]],
                ..Default::default()
            };
            software.render(&static_only, atlas, &mut on_screen, 320);
            assert_eq!(bg_bgra, on_screen, "both renderers receive the same static image");
            let key = static_only.batches[0].cache_key;
            assert_eq!(cache_key(&crate::tokens::LIGHT, variant, 320, 180, false), key);
            let mut prepared = SoftRenderer::prepare_image(320, 180, key, frame.bitmap_background.as_ref().unwrap()).unwrap();
            let mut next = static_only;
            on_screen.fill(0);
            for (index, clear) in [[0., 0., 0., 1.], [1., 1., 1., 1.]].into_iter().enumerate() {
                next.clear = clear;
                let damage = prepared.render_with_cache_observer(&next, atlas, &mut on_screen, 320,
                    |_| panic!("unexpected rebuild"));
                assert_eq!(damage.is_empty(), index == 1);
                assert!(bg_bgra == on_screen, "changing the hidden clear colour changed pixels");
            }
            // Rendering to a replaced target must still refresh every pixel.
            on_screen.fill(0);
            prepared.force_full = true;
            prepared.render_with_cache_observer(&next, atlas, &mut on_screen, 320,
                |_| panic!("unexpected rebuild"));
            assert!(bg_bgra == on_screen, "an explicitly requested replay must restore the photo");
            assert!(rendered.iter().all(|previous| previous != &bg_bgra));
            rendered.push(bg_bgra);
            let photo = frame.bitmap_background.as_ref().unwrap().clone();
            assert!(Arc::ptr_eq(&photo, d.frame(&input).bitmap_background.as_ref().unwrap()));
        }
        d.settings.wallpaper = Wallpaper::WallA;
        assert!(d.frame(&input).bitmap_background.is_none());
    }
}
