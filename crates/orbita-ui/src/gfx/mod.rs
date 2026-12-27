//! Графический слой: кадр как список GPU-инстансов.
//!
//! Весь интерфейс за кадр превращается в плоский массив [`Instance`] —
//! «примитивов» фиксированного размера (скруглённый прямоугольник с
//! градиентом, тень, глиф, векторная иконка, стекло, шум). Один и тот же
//! массив рисуют:
//!
//! * GPU-рендерер эмулятора (`emu/orbita-emu`, wgpu + WGSL) — одним
//!   instanced draw-call на пакет, сотни кадров в секунду;
//! * программный растеризатор ядра ([`soft`]) — в UEFI framebuffer.
//!
//! ```text
//! Shell/Apps ──► Painter ──► Frame { instances, batches, segments }
//!                                  │
//!                 ┌────────────────┴───────────────┐
//!                 ▼                                ▼
//!        wgpu (RTX/любой GPU)            soft::SoftRenderer (ядро)
//! ```
//!
//! Формат [`Instance`] — `#[repr(C)]`, это и есть граница между горячо
//! перезагружаемой DLL оболочки и хостом эмулятора.

pub mod bands;
pub mod bitmap;
mod change;
pub use change::WindowChange;
pub mod dissolve;
pub mod painter;
pub mod soft;
pub mod text;
pub mod timing;

mod thumbnail;

pub use painter::{GlassStyle, Paint, Painter, Shadow};

/// Вид примитива (поле `params[0]` инстанса).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Kind {
    /// Скруглённый прямоугольник: заливка (сплошная/градиент) + рамка.
    Rect = 0,
    /// Размытая тень скруглённого прямоугольника (box-shadow).
    Shadow = 1,
    /// Глиф из атласа шрифтов (покрытие R8 × цвет).
    Glyph = 2,
    /// Векторный контур: обводка/заливка ломаной из `segments`.
    Path = 3,
    /// Стекло: размытый задний план (backdrop-filter) в форме прямоугольника.
    Backdrop = 4,
    /// Зерно шума поверх поверхности (mix-blend-mode: overlay).
    Noise = 5,
}

/// Один примитив кадра. 13 × vec4 = 208 байт, выровнено под GPU.
///
/// Координаты — физические пиксели окна/экрана. Цвета — sRGB, прямая альфа.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
#[repr(C)]
pub struct Instance {
    /// Габарит квада `[x, y, w, h]` (для тени — расширенный на 3σ).
    pub rect: [f32; 4],
    /// Радиусы углов `[tl, tr, br, bl]`.
    pub radii: [f32; 4],
    /// Цвет 0 (сплошная заливка или первая точка градиента).
    pub color0: [f32; 4],
    /// Цвет 1 (средняя точка градиента).
    pub color1: [f32; 4],
    /// Цвет 2 (конечная точка градиента).
    pub color2: [f32; 4],
    /// Цвет рамки.
    pub border: [f32; 4],
    /// `[kind, ширина рамки, сила шума, aux]`; aux: σ тени / ширина
    /// обводки пути / сила размытия стекла (px).
    /// For refractive backdrops, y is the inverse highlight width, z the
    /// lens strength and colors 1 and 2 the top and bottom tints.
    pub params: [f32; 4],
    /// Градиент: `[тип (0 нет,1 линейный,2 радиальный), x0, y0, позиция средней точки]`.
    pub grad0: [f32; 4],
    /// Градиент: линейный `[x1, y1, конец, _]`; радиальный `[rx, ry, конец, _]`.
    pub grad1: [f32; 4],
    /// Прямоугольник отсечения `[x0, y0, x1, y1]`.
    pub clip: [f32; 4],
    /// `[радиус отсечения, насыщенность стекла, мягкость края пути, 0]`.
    /// For a lens, z and w are its displacement in physical pixels
    /// and the inverse width of the curved edge.
    pub extra: [f32; 4],
    /// Глиф: uv в атласе `[u0, v0, u1, v1]`; тень: исходная фигура
    /// `[x, y, w, h]`; путь: преобразование `[ox, oy, масштаб, режим]`.
    /// У однотонной подложки PreviewDraw первые два значения задают
    /// сдвиг прозрачного символа в физических пикселях внутри маски.
    pub uv: [f32; 4],
    /// Путь: `[первый сегмент, число сегментов, 0, 0]`.
    pub seg: [f32; 4],
}

/// Пакет инстансов. Перед пакетом с `capture = true` рендерер снимает
/// копию уже нарисованного кадра и строит из неё размытую пирамиду —
/// её сэмплируют инстансы [`Kind::Backdrop`] (настоящий backdrop-filter).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
#[repr(C)]
pub struct Batch {
    /// Первый инстанс пакета.
    pub start: u32,
    /// Конец диапазона (не включая).
    pub end: u32,
    /// 1 — снять задний план перед отрисовкой пакета.
    pub capture: u32,
    /// Ключ кэша: ненулевой ключ означает «содержимое статично, пока ключ
    /// не изменился» (обои). Рендереры кэшируют такой пакет в текстуру.
    pub cache_key: u32,
}

/// Ordered dynamic preview and its WebGPU-compatible fallback instance.
#[derive(Clone, Debug)]
pub struct PreviewDraw {
    /// Fallback instance index.
    pub position: usize,
    /// Immutable image.
    pub image: alloc::sync::Arc<bitmap::BitmapWallpaper>,
    /// Source content key.
    pub identity: usize,
    /// Stable window key for a changing, aspect-preserving media surface.
    /// Allows GPU renderers to reuse one texture slot across movie frames.
    pub stream: Option<u64>,
    /// Device x, y, width and height.
    pub card: [i32; 4],
    /// Device corner radius.
    pub radius: u16,
}

/// Готовый кадр.
#[derive(Debug, Default)]
pub struct Frame {
    /// Command range of the frontmost complete window, before overlays.
    pub foreground: Option<core::ops::Range<usize>>,
    /// Размер цели в физических пикселях.
    pub width: u32,
    /// Высота цели в физических пикселях.
    pub height: u32,
    /// Цвет очистки (surface-base темы).
    pub clear: [f32; 4],
    /// Bitmap for the first static wallpaper batch; shared without pixel copies.
    pub bitmap_background: Option<alloc::sync::Arc<bitmap::BitmapWallpaper>>,
    /// Fraction of a wallpaper fade (0..256). None presents the new image directly.
    pub background_fraction: Option<u16>,
    /// Do not reuse a previous desktop's image while a new user is signing in.
    pub fresh_background: bool,
    /// Exclusive end of the phone home screen when covered by a pull-down.
    /// Only the launcher may mark this boundary. Never include an application,
    /// a notification, an account or a lock surface.
    pub home_end: Option<usize>,
    /// Optional exact source changes of the last native window update.
    pub window_change: Option<WindowChange>,
    /// Ordered bitmap replacements for dynamic instances.
    pub previews: alloc::vec::Vec<PreviewDraw>,
    /// Все примитивы кадра в порядке отрисовки.
    pub instances: alloc::vec::Vec<Instance>,
    /// Разбиение инстансов на пакеты.
    pub batches: alloc::vec::Vec<Batch>,
    /// Отрезки векторных путей `[x0, y0, x1, y1]` в единицах иконки.
    pub segments: alloc::vec::Vec<[f32; 4]>,
}

impl Clone for Frame {
    fn clone(&self) -> Self {
        let mut copy = Self::default();
        copy.clone_from(self);
        copy
    }

    // The AP snapshot is refreshed on the input thread. Retain its vectors
    // across frames, including after a shorter display list or a closed menu.
    fn clone_from(&mut self, source: &Self) {
        let Self { width, height, clear, bitmap_background, previews, instances, batches, segments, foreground,
            background_fraction, fresh_background, home_end, window_change } = source;
        self.foreground.clone_from(foreground);
        self.background_fraction = *background_fraction;
        self.fresh_background = *fresh_background;
        self.home_end = *home_end;
        self.window_change = *window_change;
        self.width = *width;
        self.height = *height;
        self.clear = *clear;
        self.bitmap_background.clone_from(bitmap_background);
        self.previews.clone_from(previews);
        self.instances.clone_from(instances);
        self.batches.clone_from(batches);
        self.segments.clone_from(segments);
    }
}

impl Frame {
    /// Пустой кадр заданного размера.
    pub fn new(width: u32, height: u32) -> Frame {
        Frame { width, height, ..Default::default() }
    }

    /// Очищает кадр, сохраняя выделенную память (без аллокаций на кадр).
    pub fn reset(&mut self, width: u32, height: u32, clear: [f32; 4]) {
        self.width = width;
        self.height = height;
        self.clear = clear;
        self.bitmap_background = None;
        self.background_fraction = None;
        self.fresh_background = false;
        self.home_end = None;
        self.window_change = None;
        self.foreground = None;
        self.instances.clear();
        self.previews.clear();
        self.batches.clear();
        self.segments.clear();
    }
}

#[cfg(test)]
mod frame_tests {
    use super::*;

    #[test]
    fn raster_snapshot_preserves_and_resets_transition_and_cache_boundaries() {
        let mut frame = Frame::new(128, 96);
        frame.instances.resize(8, Instance::default());
        frame.home_end = Some(2);
        frame.foreground = Some(2..6);
        frame.fresh_background = true;
        frame.background_fraction = Some(57);
        let mut snapshot = frame.clone();
        assert_eq!(snapshot.home_end, Some(2));
        assert_eq!(snapshot.foreground, Some(2..6));
        assert_eq!(snapshot.background_fraction, Some(57));
        assert!(snapshot.fresh_background);
        frame.reset(64, 64, [0.; 4]);
        snapshot.clone_from(&frame);
        assert!(snapshot.foreground.is_none());
        assert!(snapshot.home_end.is_none());
        assert!(snapshot.background_fraction.is_none());
        assert!(!snapshot.fresh_background);
    }

    #[test]
    fn raster_snapshot_reuses_existing_command_buffers() {
        let mut frame = Frame::new(120, 96);
        frame.instances.resize(100, Instance::default());
        frame.batches.push(Batch::default());
        frame.segments.push([0.0; 4]);
        let mut snapshot = frame.clone();
        let ptrs = (snapshot.instances.as_ptr(), snapshot.batches.as_ptr(), snapshot.segments.as_ptr());
        frame.instances.pop();
        frame.segments[0][0] = 8.0;
        snapshot.clone_from(&frame);
        assert_eq!(snapshot.instances.len(), 99);
        assert_eq!(snapshot.segments[0][0], 8.0);
        assert_eq!(ptrs, (snapshot.instances.as_ptr(), snapshot.batches.as_ptr(), snapshot.segments.as_ptr()));
    }
}

extern crate alloc;
