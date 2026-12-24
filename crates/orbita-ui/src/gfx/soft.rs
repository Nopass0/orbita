//! Программный растеризатор кадра — для ядра (UEFI GOP framebuffer) и
//! для эталонных тестов.
//!
//! Повторяет математику WGSL-шейдера эмулятора (`emu/orbita-emu/src/ui.wgsl`)
//! один в один: SDF скруглённых прямоугольников, градиенты в
//! предумноженной альфе, тени через erf-аппроксимацию, контуры иконок по
//! расстоянию до отрезков, стекло, шум.
//!
//! Чтобы держать частоту кадров без GPU, рендерер перерисовывает только
//! изменившиеся области (damage tracking): сравнивает инстансы кадра с
//! прошлым кадром и закрашивает объединение их габаритов. Статичный пакет
//! (обои) рисуется один раз в кэш, из него же строится размытая копия для
//! стекла.

extern crate alloc;
mod lens;
mod home;

mod layers;
mod media;
mod gradient;

use alloc::vec;
use alloc::vec::Vec;
use hashbrown::HashMap;

use super::text::{ATLAS_SIZE, Atlas};
use super::{Frame, Instance, Kind};
use crate::geom::Rect;
use crate::math;

/// Предумноженный цвет на время смешивания.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Px {
    /// Красный × альфа.
    pub r: f32,
    /// Зелёный × альфа.
    pub g: f32,
    /// Синий × альфа.
    pub b: f32,
    /// Альфа.
    pub a: f32,
}

impl Px {
    /// Преобразует прямой RGBA в цвет для альфа-композиции.
    /// Аргумент `c: [f32; 4]` — компоненты RGBA в порядке красный, зелёный,
    /// синий, альфа. Возвращает `Px`, умножив три цветовых канала на альфу.
    /// Значения не обрезаются.
    /// Пример: `Px::premul([1.0, 0.0, 0.0, 0.5]).r` равно `0.5`.
    #[inline]
    fn premul(c: [f32; 4]) -> Px {
        Px { r: c[0] * c[3], g: c[1] * c[3], b: c[2] * c[3], a: c[3] }
    }

    /// Масштабирует предумноженный цвет без перехода к прямой альфе.
    /// Аргументы: `self: Px` — цвет, `k: f32` — множитель всех четырёх
    /// каналов. Возвращает новый `Px`; исходный цвет не изменяет.
    /// Пример: `color.scale(0.5)` уменьшает цвет и покрытие вдвое.
    #[inline]
    fn scale(self, k: f32) -> Px {
        Px { r: self.r * k, g: self.g * k, b: self.b * k, a: self.a * k }
    }

    /// Линейно интерполирует два предумноженных цвета по каналам.
    /// Аргументы: `self: Px` — начало, `o: Px` — конец, `t: f32` — доля
    /// второго цвета. Возвращает `Px`; долю не ограничивает.
    /// Пример: `left.mix(right, 0.0)` возвращает `left`.
    #[inline]
    fn mix(self, o: Px, t: f32) -> Px {
        Px {
            r: math::lerp(self.r, o.r, t),
            g: math::lerp(self.g, o.g, t),
            b: math::lerp(self.b, o.b, t),
            a: math::lerp(self.a, o.a, t),
        }
    }

    /// Накладывает предумноженный источник поверх назначения (source-over).
    /// Аргументы: `self: Px` — верхний слой, `dst: Px` — подложка.
    /// Возвращает `Px`; вклад подложки умножается на `1 - self.a`.
    /// Пример: `Px::default().over(dst)` оставляет `dst` без изменений.
    #[inline]
    fn over(self, dst: Px) -> Px {
        let k = 1.0 - self.a;
        Px { r: self.r + dst.r * k, g: self.g + dst.g * k, b: self.b + dst.b * k, a: self.a + dst.a * k }
    }
}

/// Читает цвет непрозрачной поверхности из машинного слова.
/// Аргумент `v: u32` содержит RGB в младших трёх байтах; старший байт
/// игнорируется. Возвращает `Px` с нормированными каналами и альфой 1.
/// Пример: `unpack(0x00ff0000).r` равно `1.0`.
#[inline]
fn unpack(v: u32) -> Px {
    Px {
        r: ((v >> 16) & 0xff) as f32 / 255.0,
        g: ((v >> 8) & 0xff) as f32 / 255.0,
        b: (v & 0xff) as f32 / 255.0,
        a: 1.0,
    }
}

/// Записывает цвет в непрозрачный буфер растра.
/// Аргумент `p: Px` — предумноженный цвет после сведения слоёв.
/// Возвращает `u32` формата `0xFFRRGGBB`: RGB ограничиваются диапазоном
/// 0…1 и округляются до байта; `p.a` в выходное слово не переносится.
/// Пример: `pack(Px::default())` равно `0xff00_0000`.
#[inline]
fn pack(p: Px) -> u32 {
    let r = (math::clamp(p.r, 0.0, 1.0) * 255.0 + 0.5) as u32;
    let g = (math::clamp(p.g, 0.0, 1.0) * 255.0 + 0.5) as u32;
    let b = (math::clamp(p.b, 0.0, 1.0) * 255.0 + 0.5) as u32;
    0xff00_0000 | (r << 16) | (g << 8) | b
}

// ------------------------------------------------------------- SDF-функции

/// Знаковое расстояние до скруглённого прямоугольника.
///
/// Принимает: точку `(px, py)`, прямоугольник `[x, y, w, h]`, радиусы
/// `[tl, tr, br, bl]`. Возвращает: <0 внутри, >0 снаружи (px).
///
/// ```
/// use orbita_ui::gfx::soft::sd_round_rect;
/// let r = [0.0, 0.0, 100.0, 50.0];
/// assert!(sd_round_rect(50.0, 25.0, r, [8.0; 4]) < 0.0);
/// assert!((sd_round_rect(110.0, 25.0, r, [8.0; 4]) - 10.0).abs() < 1e-4);
/// ```
///
/// `px: f32` и `py: f32` — координаты; `r: [f32; 4]` задаёт начало и
/// размер, `radii: [f32; 4]` — радиусы в указанном порядке. Результат
/// `f32` равен нулю на границе. Радиус выбранного угла ограничивается
/// половиной меньшей стороны; квадратный корень нужен только на диагонали.
#[inline]
pub fn sd_round_rect(px: f32, py: f32, r: [f32; 4], radii: [f32; 4]) -> f32 {
    let hx = r[2] * 0.5;
    let hy = r[3] * 0.5;
    let cx = r[0] + hx;
    let cy = r[1] + hy;
    let dx = px - cx;
    let dy = py - cy;
    let rad = if dx > 0.0 {
        if dy < 0.0 { radii[1] } else { radii[2] }
    } else if dy < 0.0 {
        radii[0]
    } else {
        radii[3]
    };
    let rad = math::min(rad, math::min(hx, hy));
    let qx = math::abs(dx) - hx + rad;
    let qy = math::abs(dy) - hy + rad;
    // Only diagonal corners need a Euclidean distance. On the straight
    // edges and inside the shape the same SDF reduces to max(qx, qy).
    let outer = if qx > 0.0 && qy > 0.0 {
        math::sqrt(qx * qx + qy * qy)
    } else {
        math::max(qx, qy)
    };
    outer - rad
}

/// Оценивает покрытие пикселя по знаковому расстоянию.
/// Аргумент `d: f32` — расстояние до края в физических пикселях.
/// Возвращает `f32` в диапазоне 0…1: за полпикселя снаружи уже 0,
/// за полпикселя внутри — 1.
/// Пример: `coverage(0.0)` равно `0.5` на контуре.
#[inline]
fn coverage(d: f32) -> f32 {
    math::clamp(0.5 - d, 0.0, 1.0)
}

/// Приближает функцию ошибок для интегрирования тени.
/// Аргумент `x: f32` — безразмерное значение. Возвращает нечётную
/// аппроксимацию типа `f32`, вычисляя полином от модуля аргумента.
/// Пример: `erf2(0.0)` равно нулю.
fn erf2(x: f32) -> f32 {
    let s = if x < 0.0 { -1.0 } else { 1.0 };
    let a = math::abs(x);
    let mut t = 1.0 + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
    t *= t;
    s - s / (t * t)
}

/// Вычисляет плотность одномерного гауссова фильтра.
/// Аргументы `x: f32` — смещение от центра, `sigma: f32` — положительное
/// стандартное отклонение в тех же единицах. Возвращает плотность `f32`,
/// а не накопленную вероятность.
/// Пример: `gaussian(0.0, 1.0)` даёт примерно `0.399`.
fn gaussian(x: f32, sigma: f32) -> f32 {
    math::exp(-(x * x) / (2.0 * sigma * sigma)) / (2.506_628_3 * sigma)
}

/// Интегрирует гауссов фильтр по горизонтальному сечению формы.
/// Аргументы `x: f32` и `y: f32` заданы относительно центра;
/// `sigma: f32` положительна, `hx: f32` и `hy: f32` — полуразмеры,
/// `corner: f32` — неотрицательный радиус не больше этих полуразмеров.
/// Возвращает вес `f32` как разность приближённых функций ошибок.
/// Пример: `shadow_x(0.0, 0.0, 1.0, 0.0, 10.0, 10.0)` близок к 1.
fn shadow_x(x: f32, y: f32, sigma: f32, corner: f32, hx: f32, hy: f32) -> f32 {
    let delta = math::min(hy - corner - math::abs(y), 0.0);
    let curved = hx - corner + math::sqrt(math::max(0.0, corner * corner - delta * delta));
    let k = 0.707_106_77 / sigma;
    let a = 0.5 + 0.5 * erf2((x - curved) * k);
    let b = 0.5 + 0.5 * erf2((x + curved) * k);
    b - a
}

/// Плотность размытой тени скруглённого прямоугольника в точке (метод
/// Эвана Уоллеса: точный интеграл по X, 4 выборки по Y).
///
/// ```
/// use orbita_ui::gfx::soft::shadow_density;
/// let inside = shadow_density(50.0, 50.0, [0.0, 0.0, 100.0, 100.0], 8.0, 4.0);
/// let far = shadow_density(200.0, 200.0, [0.0, 0.0, 100.0, 100.0], 8.0, 4.0);
/// assert!(inside > 0.95 && far < 0.01);
/// ```
///
/// `px: f32` и `py: f32` — позиция пикселя, `shape: [f32; 4]` —
/// `[x, y, ширина, высота]`; `corner: f32` — неотрицательный радиус,
/// `sigma: f32` — положительное стандартное отклонение в пикселях.
/// Возвращает `f32`: приближённую долю покрытия, которой масштабируется
/// альфа тени. Для квадрата с нулевым радиусом применим тот же алгоритм.
pub fn shadow_density(px: f32, py: f32, shape: [f32; 4], corner: f32, sigma: f32) -> f32 {
    let hx = shape[2] * 0.5;
    let hy = shape[3] * 0.5;
    let x = px - (shape[0] + hx);
    let y = py - (shape[1] + hy);
    let corner = math::min(corner, math::min(hx, hy));
    let low = y - hy;
    let high = y + hy;
    let start = math::clamp(-3.0 * sigma, low, high);
    let end = math::clamp(3.0 * sigma, low, high);
    let step = (end - start) / 4.0;
    let mut yy = start + step * 0.5;
    let mut v = 0.0;
    for _ in 0..4 {
        v += shadow_x(x, y - yy, sigma, corner, hx, hy) * gaussian(yy, sigma) * step;
        yy += step;
    }
    v
}

/// The four Gaussian ordinates and horizontal extents shared by one pixel row.
struct ShadowRow {
    center_x: f32,
    erf_scale: f32,
    step: f32,
    extent: [f32; 4],
    weight: [f32; 4],
    uniform_extent: bool,
}

impl ShadowRow {
    /// Precompute row terms for pixel centre `py`, using the shadow's
    /// physical `shape=[x,y,w,h]`, `corner` and positive `sigma`.
    /// The horizontal erf still depends on each individual pixel.
    fn new(py: f32, shape: [f32; 4], corner: f32, sigma: f32) -> Self {
        let hx = shape[2] * 0.5;
        let hy = shape[3] * 0.5;
        let y = py - (shape[1] + hy);
        let corner = math::min(corner, math::min(hx, hy));
        let low = y - hy;
        let high = y + hy;
        let start = math::clamp(-3.0 * sigma, low, high);
        let end = math::clamp(3.0 * sigma, low, high);
        let step = (end - start) / 4.0;
        let mut row = Self {
            center_x: shape[0] + hx,
            erf_scale: 0.707_106_77 / sigma,
            step,
            extent: [0.0; 4],
            weight: [0.0; 4],
            uniform_extent: false,
        };
        let mut yy = start + step * 0.5;
        for i in 0..4 {
            let delta = math::min(hy - corner - math::abs(y - yy), 0.0);
            row.extent[i] = hx - corner + math::sqrt(math::max(0.0, corner * corner - delta * delta));
            row.weight[i] = gaussian(yy, sigma);
            yy += step;
        }
        // On the straight run all four Gauss ordinates have exactly the
        // same horizontal extent. Detect that once for the entire row.
        row.uniform_extent = row.extent[0].is_finite()
            && row.extent[1..].iter().all(|x| x.to_bits() == row.extent[0].to_bits());
        row
    }

    /// Return the same density as `shadow_density` at column centre `px`.
    /// Keep multiply and summation order so coverage bytes do not change.
    fn sample(&self, px: f32) -> f32 {
        let x = px - self.center_x;
        let mut v = 0.0;
        if self.uniform_extent {
            let extent = self.extent[0];
            let a = 0.5 + 0.5 * erf2((x - extent) * self.erf_scale);
            let b = 0.5 + 0.5 * erf2((x + extent) * self.erf_scale);
            let horizontal = b - a;
            // Do not sum weights first: the original multiplication,
            // addition order, and initial zero affect exact packed RGB.
            for weight in self.weight {
                v += horizontal * weight * self.step;
            }
            return v;
        }
        for i in 0..4 {
            let extent = self.extent[i];
            let a = 0.5 + 0.5 * erf2((x - extent) * self.erf_scale);
            let b = 0.5 + 0.5 * erf2((x + extent) * self.erf_scale);
            v += (b - a) * self.weight[i] * self.step;
        }
        v
    }
}

/// Расстояние от точки до отрезка.
///
/// `px: f32` и `py: f32` — координаты точки; `s: [f32; 4]` задаёт
/// концы `[ax, ay, bx, by]`. Результат `f32` — неотрицательное расстояние
/// до ближайшей точки отрезка, а при совпадении концов — до единственной точки.
///
/// ```
/// use orbita_ui::gfx::soft::seg_distance;
/// assert_eq!(seg_distance(2.0, 3.0, [0.0, 0.0, 4.0, 0.0]), 3.0);
/// ```
#[inline]
pub fn seg_distance(px: f32, py: f32, s: [f32; 4]) -> f32 {
    math::sqrt(seg_distance_squared(px, py, s))
}

/// Square of the closest-point distance from `(px, py)` to `s` (ax, ay, bx, by).
/// A degenerate segment acts as its first endpoint. The caller can compare
/// nonnegative distances first, then compute one square root for the winner.
/// Example: (`2, 3`) to (`0, 0`)–(`4, 0`) has squared distance `9`.
#[inline]
fn seg_distance_squared(px: f32, py: f32, s: [f32; 4]) -> f32 {
    let (ax, ay, bx, by) = (s[0], s[1], s[2], s[3]);
    let (pax, pay) = (px - ax, py - ay);
    let (bax, bay) = (bx - ax, by - ay);
    let len2 = bax * bax + bay * bay;
    let h = if len2 > 0.0 { math::clamp((pax * bax + pay * bay) / len2, 0.0, 1.0) } else { 0.0 };
    let dx = pax - bax * h;
    let dy = pay - bay * h;
    dx * dx + dy * dy
}

/// Статичный шум по координате пикселя (хеш), значение 0..1.
///
/// `x: f32` и `y: f32` преобразуются к целочисленным координатам пикселя.
/// Возвращает детерминированное значение `f32` от 0 до 1 включительно:
/// одинаковый пиксель сохраняет зерно при перерисовке.
///
/// ```
/// use orbita_ui::gfx::soft::hash_noise;
/// assert_eq!(hash_noise(2.1, 3.1), hash_noise(2.9, 3.9));
/// ```
#[inline]
pub fn hash_noise(x: f32, y: f32) -> f32 {
    let xi = x as i32 as u32;
    let yi = y as i32 as u32;
    noise_from_seeds(xi.wrapping_mul(NOISE_X_STEP), yi.wrapping_mul(NOISE_Y_STEP))
}

const NOISE_X_STEP: u32 = 374_761_393;
const NOISE_Y_STEP: u32 = 668_265_263;

/// Mix weighted integer coordinates with the common pixel-grain hash.
#[inline]
fn noise_from_seeds(column: u32, row: u32) -> f32 {
    let h = column ^ row;
    let mut h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^= h >> 16;
    (h & 0xffff) as f32 / 65535.0
}

/// Выбирает цвет заливки в заданной точке.
/// Аргументы `inst: &Instance` содержат режим, геометрию и три цвета;
/// `px: f32` и `py: f32` — физические координаты. Возвращает `Px`:
/// сплошной цвет, линейный либо радиальный градиент в предумноженной альфе.
/// Пример: для `grad0[0] == 0.0` результат равен `Px::premul(inst.color0)`.
fn paint_at(inst: &Instance, px: f32, py: f32) -> Px {
    let kind = inst.grad0[0] as u32;
    if kind == 0 {
        return Px::premul(inst.color0);
    }
    let (t, mid, end) = if kind == 1 {
        let (x0, y0, x1, y1) = (inst.grad0[1], inst.grad0[2], inst.grad1[0], inst.grad1[1]);
        let (dx, dy) = (x1 - x0, y1 - y0);
        let len2 = math::max(dx * dx + dy * dy, 1e-6);
        (((px - x0) * dx + (py - y0) * dy) / len2, inst.grad0[3], inst.grad1[2])
    } else {
        let ux = (px - inst.grad0[1]) / inst.grad1[0];
        let uy = (py - inst.grad0[2]) / inst.grad1[1];
        (math::sqrt(ux * ux + uy * uy), inst.grad0[3], inst.grad1[2])
    };
    let c0 = Px::premul(inst.color0);
    let c1 = Px::premul(inst.color1);
    let c2 = Px::premul(inst.color2);
    let t = math::max(t, 0.0);
    if t <= mid {
        c0.mix(c1, if mid > 0.0 { t / mid } else { 1.0 })
    } else {
        let span = end - mid;
        c1.mix(c2, if span > 0.0 { math::clamp((t - mid) / span, 0.0, 1.0) } else { 1.0 })
    }
}

/// Converts a squared minimum to distance. Infinity denotes no contributing
/// segment or an overflowed squared distance, preserving the old MAX sentinel.
#[inline]
fn nearest_path_distance(min_squared: f32) -> f32 {
    if min_squared == f32::INFINITY { f32::MAX } else { math::sqrt(min_squared) }
}

/// Цвет инстанса в пикселе (предумноженный), без учёта отсечения.
///
/// `backdrop` — функция выборки размытого заднего плана для стекла.
///
/// `inst: &Instance` описывает примитив, `segments: &[[f32; 4]]` —
/// отрезки пути, `atlas: &Atlas` — покрытие глифов, `px: f32` и `py: f32` —
/// координаты центра пикселя. `backdrop: &(impl Fn(f32, f32) -> Px + ?Sized)`
/// выбирает задний план для стекла. Возвращает `Px`; неизвестный тип
/// даёт прозрачный цвет. Координаты передаются без применения `inst.clip`,
/// а диапазон сегментов пути должен начинаться внутри среза или у его конца.
///
/// ```
/// use orbita_ui::gfx::{Instance, Painter, soft::{Px, shade}};
/// let painter = Painter::new();
/// let inst = Instance {
///     rect: [0.0, 0.0, 4.0, 4.0],
///     color0: [1.0, 0.0, 0.0, 1.0],
///     ..Instance::default()
/// };
/// let c = shade(&inst, &[], &painter.fonts.atlas, 1.5, 1.5, &|_, _| Px::default());
/// assert_eq!((c.r, c.a), (1.0, 1.0));
/// ```
pub fn shade(
    inst: &Instance,
    segments: &[[f32; 4]],
    atlas: &Atlas,
    px: f32,
    py: f32,
    backdrop: &(impl Fn(f32, f32) -> Px + ?Sized),
) -> Px {
    let kind = inst.params[0] as u32;
    match kind {
        k if k == Kind::Rect as u32 => {
            let d = sd_round_rect(px, py, inst.rect, inst.radii);
            let cov = coverage(d);
            if cov <= 0.0 {
                return Px::default();
            }
            if inst.extra[3] > 0.0 {
                // Световая кромка: внутри фигуры, но вне её копии, сдвинутой вниз.
                let d2 = sd_round_rect(px, py - inst.extra[3], inst.rect, inst.radii);
                return Px::premul(inst.color0).scale(cov * (1.0 - coverage(d2)));
            }
            let fill = paint_at(inst, px, py).scale(cov);
            let bw = inst.params[1];
            if bw > 0.0 && inst.border[3] > 0.0 {
                let band = math::clamp(cov - coverage(d + bw), 0.0, 1.0);
                let b = Px::premul(inst.border).scale(band);
                b.over(fill)
            } else {
                fill
            }
        }
        k if k == Kind::Shadow as u32 => {
            let el = inst.grad0;
            let mask = if el[2] > 0.0 { 1.0 - coverage(sd_round_rect(px, py, el, inst.grad1)) } else { 1.0 };
            // The covered interior never contributes to the destination.
            // Skip the four expensive Gaussian samples there, not at the edge.
            if mask == 0.0 {
                return Px::default();
            }
            let corner = math::max(math::max(inst.radii[0], inst.radii[1]), math::max(inst.radii[2], inst.radii[3]));
            let dens = shadow_density(px, py, inst.uv, corner, math::max(inst.params[3], 0.5));
            Px::premul(inst.color0).scale(dens * mask)
        }
        k if k == Kind::Glyph as u32 => {
            let u = inst.uv[0] + (px - inst.rect[0]) / inst.rect[2] * (inst.uv[2] - inst.uv[0]);
            let v = inst.uv[1] + (py - inst.rect[1]) / inst.rect[3] * (inst.uv[3] - inst.uv[1]);
            let ax = math::clamp(u * ATLAS_SIZE as f32, 0.0, (ATLAS_SIZE - 1) as f32) as u32;
            let ay = math::clamp(v * ATLAS_SIZE as f32, 0.0, (ATLAS_SIZE - 1) as f32) as u32;
            let c = atlas.sample(ax, ay) as f32 / 255.0;
            Px::premul(inst.color0).scale(c)
        }
        k if k == Kind::Path as u32 => {
            let (ox, oy, sc, mode) = (inst.uv[0], inst.uv[1], inst.uv[2], inst.uv[3]);
            let ix = (px - ox) / sc;
            let iy = (py - oy) / sc;
            let start = inst.seg[0] as usize;
            let count = inst.seg[1] as usize;
            let mut min_squared = f32::INFINITY;
            let mut inside = false;
            // Отрезки дальше досягаемости штриха не влияют на расстояние —
            // для обводки их можно пропустить (большой выигрыш на обоях).
            let reach = (inst.params[3] * 0.5 + inst.extra[2] / sc + 2.0 / sc).max(0.0);
            for s in &segments[start..(start + count).min(segments.len())] {
                if mode <= 0.5 {
                    let (x0, x1) = if s[0] < s[2] { (s[0], s[2]) } else { (s[2], s[0]) };
                    let (y0, y1) = if s[1] < s[3] { (s[1], s[3]) } else { (s[3], s[1]) };
                    if ix < x0 - reach || ix > x1 + reach || iy < y0 - reach || iy > y1 + reach {
                        continue;
                    }
                }
                min_squared = math::min(min_squared, seg_distance_squared(ix, iy, *s));
                if mode > 0.5 && ((s[1] > iy) != (s[3] > iy)) {
                    let xint = s[0] + (iy - s[1]) * (s[2] - s[0]) / (s[3] - s[1]);
                    if ix < xint {
                        inside = !inside;
                    }
                }
            }
            // The square root is monotone for nonnegative inputs, so deferring
            // it selects the same rounded nearest distance without a root per edge.
            let d = nearest_path_distance(min_squared) * sc;
            let soft = inst.extra[2];
            let a = if mode > 0.5 {
                let sd = if inside { -d } else { d };
                if soft > 0.0 { math::smoothstep(soft, -soft, sd) } else { coverage(sd) }
            } else {
                let hw = inst.params[3] * sc * 0.5;
                if soft > 0.0 { math::smoothstep(hw + soft, hw - soft, d) } else { math::clamp(hw - d + 0.5, 0.0, 1.0) }
            };
            if a <= 0.0 {
                return Px::default();
            }
            paint_at(inst, px, py).scale(a)
        }
        k if k == Kind::Backdrop as u32 && inst.params[2] > 0. => {
            lens::sample(inst, px, py, lens::tint(inst,py), backdrop)
        }
        k if k == Kind::Backdrop as u32 => {
            let cov = coverage(sd_round_rect(px, py, inst.rect, inst.radii));
            if cov <= 0.0 {
                return Px::default();
            }
            backdrop_color(backdrop(px, py), inst.extra[1], cov * inst.color0[3])
        }
        k if k == Kind::Noise as u32 => {
            let cov = coverage(sd_round_rect(px, py, inst.rect, inst.radii));
            if cov <= 0.0 {
                return Px::default();
            }
            noise_color(hash_noise(px, py), inst.params[2], cov)
        }
        _ => Px::default(),
    }
}

/// Adjusts the saturation of blurred color `b` and returns premultiplied
/// RGB with `alpha`. Both `sat` and `alpha` are floating point; for
/// example, saturation 0 produces grayscale and alpha 1 preserves opacity.
#[inline]
fn backdrop_color(b: Px, sat: f32, alpha: f32) -> Px {
    let l = b.r * 0.2126 + b.g * 0.7152 + b.b * 0.0722;
    Px {
        r: math::clamp(l + (b.r - l) * sat, 0.0, 1.0),
        g: math::clamp(l + (b.g - l) * sat, 0.0, 1.0),
        b: math::clamp(l + (b.b - l) * sat, 0.0, 1.0),
        a: 1.0,
    }.scale(alpha)
}

/// Maps the noise sample `sample: f32` to a black or white premultiplied
/// color with `amount: f32` strength and `coverage: f32` geometry coverage.
/// A sample of 0.5 produces a fully transparent source.
#[inline]
fn noise_color(sample: f32, amount: f32, coverage: f32) -> Px {
    let n = sample - 0.5;
    let a = math::abs(n) * amount * 0.9 * coverage;
    if n > 0.0 { Px { r: a, g: a, b: a, a } } else { Px { r: 0.0, g: 0.0, b: 0.0, a } }
}

/// Покрытие отсечением инстанса в пикселе.
///
/// Аргумент `inst: &Instance` содержит границы и радиус отсечения;
/// `px: f32` и `py: f32` — координаты центра пикселя. Возвращает
/// `f32` от 0 до 1: за границей отсечения 0, для нескруглённого
/// отсечения внутри границ 1, на скруглении учитывается сглаживание.
///
/// ```
/// use orbita_ui::gfx::{Instance, soft::clip_coverage};
/// let inst = Instance { clip: [0.0, 0.0, 8.0, 8.0], ..Instance::default() };
/// assert_eq!(clip_coverage(&inst, 4.0, 4.0), 1.0);
/// assert_eq!(clip_coverage(&inst, 9.0, 4.0), 0.0);
/// ```
#[inline]
pub fn clip_coverage(inst: &Instance, px: f32, py: f32) -> f32 {
    let c = inst.clip;
    if px < c[0] || py < c[1] || px > c[2] || py > c[3] {
        return 0.0;
    }
    let r = inst.extra[0];
    if r <= 0.0 {
        return 1.0;
    }
    coverage(sd_round_rect(px, py, [c[0], c[1], c[2] - c[0], c[3] - c[1]], [r; 4]))
}

/// Вычисляет видимый габарит примитива для учёта повреждений.
/// Аргумент `inst: &Instance` содержит рамку и границы отсечения.
/// Возвращает `Rect` их пересечения; скругление не сужает этот габарит.
/// Пример: непересекающиеся рамка и отсечение дают пустой `Rect`.
fn inst_bounds(inst: &Instance) -> Rect {
    let r = Rect::new(inst.rect[0], inst.rect[1], inst.rect[2], inst.rect[3]);
    let c = Rect::new(inst.clip[0], inst.clip[1], inst.clip[2] - inst.clip[0], inst.clip[3] - inst.clip[1]);
    r.intersect(&c)
}

/// Строит ключ примитива для сравнения соседних кадров.
/// Аргументы: `inst: &Instance` — поля инстанса, `segs: &[[f32; 4]]` —
/// таблица отрезков. Возвращает `u64` FNV-1a по битам полей и всем отрезкам
/// инстанса-пути. Это ключ для рендера, а не криптографический хеш.
/// Пример: изменение девятого отрезка пути меняет ключ даже при том же габарите.
fn inst_hash(inst: &Instance, segs: &[[f32; 4]]) -> u64 {
    // FNV-1a по битам всех полей (+ геометрия пути, если есть).
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let fields: [&[f32; 4]; 13] = [
        &inst.rect, &inst.radii, &inst.color0, &inst.color1, &inst.color2, &inst.border, &inst.params,
        &inst.grad0, &inst.grad1, &inst.clip, &inst.extra, &inst.uv, &inst.seg,
    ];
    for f in fields {
        for v in f {
            h ^= v.to_bits() as u64;
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    if inst.params[0] as u32 == Kind::Path as u32 {
        let s = inst.seg[0] as usize;
        let n = inst.seg[1] as usize;
        // Все сегменты важны для damage tracking: несколько иконок имеют
        // одинаковый внешний контур, но отличаются внутренними линиями.
        // Усечение до первых восьми сегментов давало коллизию и оставляло
        // на экране следы старой иконки после перерисовки.
        for seg in segs.iter().skip(s).take(n) {
            for v in seg {
                h ^= v.to_bits() as u64;
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
        }
    }
    h
}

/// Private reusable memory for one raster worker. A worker never borrows
/// another worker's stroke distances or expanded background scanlines.
#[derive(Default)]
pub struct RasterScratch {
    stroke_scratch: Vec<f32>,
    backdrop_rows: BackdropRows,
    material: layers::Patch,
    lenses: lens::Cache,
}

// Keep absolute pixel centres throughout the shader. Moving a shape into
// band-local coordinates would move its noise and affect rounding. Only
// the final address calculation translates into a private slice.
struct TargetRows<'a> {
    offset: usize,
    pixels: &'a mut [u32],
}

use core::ops::{Index,IndexMut,Range};

impl Index<usize> for TargetRows<'_> {
    type Output=u32;
    #[inline]
    fn index(&self,i:usize)->&u32 { &self.pixels[i-self.offset] }
}
impl IndexMut<usize> for TargetRows<'_> {
    #[inline]
    fn index_mut(&mut self,i:usize)->&mut u32 { &mut self.pixels[i-self.offset] }
}
impl Index<Range<usize>> for TargetRows<'_> {
    type Output=[u32];
    #[inline]
    fn index(&self,r:Range<usize>)->&[u32] { &self.pixels[r.start-self.offset..r.end-self.offset] }
}
impl IndexMut<Range<usize>> for TargetRows<'_> {
    #[inline]
    fn index_mut(&mut self,r:Range<usize>)->&mut [u32] { &mut self.pixels[r.start-self.offset..r.end-self.offset] }
}
trait Destination: IndexMut<usize,Output=u32>+IndexMut<Range<usize>,Output=[u32]> {}
impl<T:?Sized+IndexMut<usize,Output=u32>+IndexMut<Range<usize>,Output=[u32]>> Destination for T {}

/// Программный рендерер с отслеживанием повреждений.
pub struct SoftRenderer {
    width: u32,
    height: u32,
    prev: HashMap<u64, (u32, Rect)>,
    // Primitive hashes in painting order, excluding the cached background.
    // Two retained buffers avoid allocating for steady-size frame lists.
    prev_order: Vec<u64>,
    scratch_order: Vec<u64>,
    /// Буфер карты инстансов текущего кадра: переиспользуется между
    /// кадрами, чтобы не аллоцировать HashMap заново каждый раз.
    scratch: HashMap<u64, (u32, Rect)>,
    raster: RasterScratch,
    home: Option<home::Surface>,
    cache_key: u32,
    cache: Vec<u32>,
    wall_fade: super::dissolve::Dissolve,
    blur_fade: super::dissolve::Dissolve,
    blur: Vec<u32>,
    blur_w: u32,
    blur_h: u32,
    atlas_gen: u32,
    covers: Vec<usize>,
    background_generation: usize,
    last_clear: Option<[f32;4]>,
    /// Принудительно перерисовать весь экран в следующем кадре.
    pub force_full: bool,
}

/// Во сколько раз уменьшается размытая копия обоев.
const BLUR_DOWN: u32 = 4;

/// Maximum retained grid size: 16 Ki distances / 64 KiB per renderer.
const STROKE_SCRATCH_LIMIT: usize = 16 * 1024;

/// Initializes a grid of `len: usize` untouched distances, returning its
/// mutable slice. Small grids reuse `scratch: &mut Vec<f32>`; large grids
/// use caller-local `temporary: &mut Vec<f32>` and never grow the cache.
fn stroke_grid<'a>(scratch: &'a mut Vec<f32>, temporary: &'a mut Vec<f32>, len: usize) -> &'a mut [f32] {
    if len > STROKE_SCRATCH_LIMIT {
        temporary.clear();
        temporary.resize(len, f32::MAX);
        return temporary;
    }
    let old = scratch.len().min(len);
    if len > scratch.len() {
        scratch.reserve_exact(len - scratch.len());
        scratch.resize(len, f32::MAX);
    }
    scratch[..old].fill(f32::MAX);
    &mut scratch[..len]
}


impl SoftRenderer {
    /// Создаёт рендерер для экрана `width×height`.
    ///
    /// Аргументы `width: u32` и `height: u32` задают физическое разрешение.
    /// Возвращает `SoftRenderer` с пустыми кэшами и пометкой полной перерисовки;
    /// растровый буфер предоставляет вызывающий код.
    ///
    /// ```
    /// use orbita_ui::gfx::soft::SoftRenderer;
    /// assert!(SoftRenderer::new(1280, 720).force_full);
    /// ```
    pub fn new(width: u32, height: u32) -> SoftRenderer {
        SoftRenderer {
            width,
            height,
            prev: HashMap::new(),
            prev_order: Vec::new(),
            scratch_order: Vec::new(),
            scratch: HashMap::new(),
            raster: RasterScratch::default(),
            home: None,
            cache_key: 0,
            cache: Vec::new(),
            wall_fade: Default::default(),
            blur_fade: Default::default(),
            blur: Vec::new(),
            blur_w: 0,
            blur_h: 0,
            atlas_gen: 0,
            covers: Vec::new(),
            background_generation: 0,
            last_clear: None,
            force_full: true,
        }
    }

    /// Рисует кадр в буфер `target` (BGRA `0xAARRGGBB`, строка `stride` пикселей).
    ///
    /// Возвращает: список перерисованных прямоугольников — их и нужно
    /// отправить на экран (present). Пустой список — кадр не изменился.
    ///
    /// ```
    /// use orbita_ui::gfx::{Painter, Paint, soft::SoftRenderer};
    /// use orbita_ui::{Color, Rect};
    /// let mut p = Painter::new();
    /// p.begin_frame(64, 64, 1.0, Color::BLACK);
    /// p.rect(Rect::new(8.0, 8.0, 16.0, 16.0), 4.0, Paint::Solid(Color::WHITE));
    /// p.end_frame();
    /// let mut sr = SoftRenderer::new(64, 64);
    /// let mut buf = vec![0u32; 64 * 64];
    /// let dmg = sr.render(p.frame(), &p.fonts.atlas, &mut buf, 64);
    /// assert!(!dmg.is_empty());
    /// assert_eq!(buf[16 * 64 + 16], 0xffffffff);
    /// // Тот же кадр ещё раз — ничего не перерисовывается.
    /// assert!(sr.render(p.frame(), &p.fonts.atlas, &mut buf, 64).is_empty());
    /// ```
    ///
    /// `&mut self` хранит состояние предыдущего кадра, `frame: &Frame` задаёт
    /// примитивы, `atlas: &Atlas` — покрытие глифов, `target: &mut [u32]` —
    /// сохранённый растровый буфер, `stride: usize` — шаг его строки.
    /// Возвращает `Vec<Rect>` в физических пикселях. Между вызовами сохраняйте
    /// пиксели вне этих областей или задайте `force_full` для нового буфера.
    /// Изменение размеров сбрасывает кэши; смена поколения атласа делает кадр
    /// грязным, даже если список примитивов не поменялся.
    ///
    /// # Паника
    /// `target` должен вмещать `stride * frame.height` пикселей, а `stride`
    /// быть не меньше ширины кадра. Иначе запись за границей среза может вызвать панику.
    pub fn render(&mut self, frame: &Frame, atlas: &Atlas, target: &mut [u32], stride: usize) -> Vec<Rect> {
        self.render_with_cache_observer(frame, atlas, target, stride, |_| {})
    }

    /// Render as in [Self::render], calling `on_rebuild: impl FnMut(u32)`
    /// with the new nonzero batch key immediately after rebuilding the
    /// static background and blur, before damage tracking and compositing.
    /// The observer never runs on a cache hit. It must not advance frame state.
    /// Returns the same damage and has the same buffer requirements as [Self::render].
    pub fn render_with_cache_observer(
        &mut self,
        frame: &Frame,
        atlas: &Atlas,
        target: &mut [u32],
        stride: usize,
        on_rebuild: impl FnMut(u32),
    ) -> Vec<Rect> {
        let damage=self.plan(frame,atlas,on_rebuild);
        if !damage.is_empty() {
            let mut scratch=core::mem::take(&mut self.raster);
            self.compose_rows(frame,atlas,&damage,0,target,stride,&mut scratch);
            self.raster=scratch;
        }
        damage
    }

    /// Advance damage tracking once for the frame and refresh the immutable
    /// wallpaper cache if needed. Supply the returned pixel rectangles and
    /// exactly the same frame and atlas to [Self::compose_rows] for every
    /// band of the back buffer before planning the next frame.
    pub fn plan(&mut self, frame: &Frame, atlas: &Atlas, mut on_rebuild: impl FnMut(u32)) -> Vec<Rect> {
        if frame.width != self.width || frame.height != self.height {
            *self = SoftRenderer::new(frame.width, frame.height);
        }
        if atlas.generation != self.atlas_gen {
            self.atlas_gen = atlas.generation;
            self.force_full = true;
        }
        let screen = Rect::new(0.0, 0.0, self.width as f32, self.height as f32);

        // 1. Кэш статичного пакета (обои) + размытая копия для стекла.
        let mut cached_batch: Option<(usize, usize)> = None;
        for b in &frame.batches {
            if b.cache_key != 0 {
                cached_batch = Some((b.start as usize, b.end as usize));
                if b.cache_key != self.cache_key || self.cache.len() != (self.width * self.height) as usize {
                    if self.can_dissolve(frame)
                        && let Some(next) = Self::prepare_background(frame, atlas)
                    {
                        self.accept_background(next, frame);
                    } else {
                        self.wall_fade.discard();
                        self.blur_fade.discard();
                        self.build_cache(frame, atlas, b.start as usize, b.end as usize);
                    }
                    self.cache_key = b.cache_key;
                    self.force_full = true;
                    on_rebuild(b.cache_key);
                }
                break;
            }
        }

        if cached_batch.is_some() {
            let changed = self.wall_fade.advance(&mut self.cache, frame.background_fraction);
            let blur_changed = self.blur_fade.advance(&mut self.blur, frame.background_fraction);
            if changed || blur_changed {
                // Neither an integral sheet nor a static lens may reuse pixels
                // sampled against a previous phase of the dissolve.
                self.background_generation = layers::next_generation();
                self.force_full = true;
            }
        } else {
            self.wall_fade.discard();
            self.blur_fade.discard();
            if self.cache_key != 0 || self.last_clear != Some(frame.clear) {
                self.force_full = true;
            }
            // A scene with no cached batch has no wallpaper for blur sampling.
            self.cache_key = 0;
            self.blur.clear();
            self.background_generation = 0;
        }
        self.last_clear = Some(frame.clear);
        self.covers.clear();

        // 2. Повреждения: инстансы, появившиеся или исчезнувшие с прошлого кадра.
        // Переиспользуем карту инстансов прошлого кадра вместо новой аллокации.
        let mut cur = core::mem::take(&mut self.scratch);
        cur.clear();
        cur.reserve(frame.instances.len());
        let mut order = core::mem::take(&mut self.scratch_order);
        order.clear();
        order.reserve(frame.instances.len());
        let mut previews = frame.previews.iter().peekable();
        for (i, inst) in frame.instances.iter().enumerate() {
            if let Some((s, e)) = cached_batch {
                if i >= s && i < e {
                    continue;
                }
            }
            let mut h = inst_hash(inst, &frame.segments);
            if previews.peek().is_some_and(|photo| photo.position == i) {
                let photo = previews.next().unwrap();
                h = (h ^ 0x8b19_3ea4_52f6_c2a7 ^ photo.identity as u64).wrapping_mul(0x0100_0000_01b3);
            } else if layers::candidate(inst) {
                // A photo uses an opaque fallback rectangle in the display
                // list; its actual pixels may be transparent. Never use it
                // to mask objects underneath.
                self.covers.push(i);
            }
            order.push(h);
            let e = cur.entry(h).or_insert((0, inst_bounds(inst)));
            e.0 += 1;
        }
        self.prepare_home(frame, atlas, cached_batch, &order);
        let mut damage: Vec<Rect> = Vec::new();
        if self.force_full {
            damage.push(screen);
        } else {
            // Merging into a bounded list depends on insertion order. Walk
            // paint order instead of the randomized hash buckets so identical
            // input produces the same damage budget on every worker.
            for h in &order {
                let (n, r) = &cur[h];
                match self.prev.get(h) {
                    Some((pn, _)) if pn == n => {}
                    _ => add_damage(&mut damage, *r),
                }
            }
            for h in &self.prev_order {
                let (n, r) = &self.prev[h];
                match cur.get(h) {
                    Some((cn, _)) if cn == n => {}
                    _ => add_damage(&mut damage, *r),
                }
            }
            if order != self.prev_order {
                // A primitive with a changed count is already covered by
                // the loops above. Compare only the relative order of the
                // remaining occurrences so inserting an unrelated primitive
                // does not dirty every later primitive in the display list.
                let retained = |key: &&u64| {
                    self.prev
                        .get(*key)
                        .zip(cur.get(*key))
                        .is_some_and(|(old, new)| old.0 == new.0)
                };
                let prior = self.prev_order.iter().filter(retained);
                let next = order.iter().filter(retained);
                for (old, new) in prior.zip(next) {
                    if old != new {
                        add_damage(&mut damage, self.prev[old].1);
                        add_damage(&mut damage, cur[new].1);
                    }
                }
            }
        }
        self.scratch_order = core::mem::replace(&mut self.prev_order, order);
        self.scratch = core::mem::replace(&mut self.prev, cur);
        self.force_full = false;
        if damage.is_empty() {
            return damage;
        }
        let total: f32 = damage.iter().map(|r| r.w * r.h).sum();
        if total > screen.w * screen.h * 0.6 {
            damage.clear();
            damage.push(screen);
        }

        for d in &mut damage {
            *d = snap_out(d.intersect(&screen));
        }
        damage.retain(|r| !r.is_empty());
        damage
    }

    /// Composite the dirty part of an independent horizontal band. The first
    /// row in the supplied slice is absolute row `start`. Each row has `stride`
    /// pixels including any padding. Leave undamaged pixels intact. Each
    /// concurrent caller must own its slice and its [RasterScratch].
    ///
    /// # Panics
    /// Mismatched frame dimensions or a stride shorter than one row are invalid.
    pub fn compose_rows(
        &self,
        frame: &Frame,
        atlas: &Atlas,
        damage: &[Rect],
        start: usize,
        pixels: &mut [u32],
        stride: usize,
        scratch: &mut RasterScratch,
    ) {
        self.compose_prefix(frame, atlas, damage, start, pixels, stride, scratch, frame.instances.len());
    }

    fn compose_prefix(
        &self, frame: &Frame, atlas: &Atlas, damage: &[Rect],
        start: usize, pixels: &mut [u32], stride: usize,
        scratch: &mut RasterScratch, end: usize,
    ) {
        assert_eq!((frame.width, frame.height), (self.width, self.height));
        assert!(stride >= self.width as usize);
        if stride == 0 || start >= self.height as usize || damage.is_empty() {
            return;
        }
        let height = (pixels.len() / stride).min(self.height as usize - start);
        if height == 0 {
            return;
        }
        let target = &mut TargetRows {
            offset: start * stride,
            pixels,
        };
        let rows = Rect::new(0., start as f32, self.width as f32, height as f32);
        let cached_batch = frame
            .batches
            .iter()
            .find(|b| b.cache_key != 0)
            .map(|b| (b.start as usize, b.end as usize));
        let (base, generation, background, blurred) = if let Some(home) = &self.home {
            (home.end, home.generation, &home.pixels, &home.blur)
        } else {
            (0, self.background_generation, &self.cache, &self.blur)
        };
        let covers = &self.covers[self.covers.partition_point(|&k| k < base)..self.covers.partition_point(|&k| k < end)];
        let blur = (blurred.as_slice(), self.blur_w, self.blur_h);
        let bd = |x: f32, y: f32| -> Px { sample_blur(blur.0, blur.1, blur.2, x, y) };
        let clear = pack(Px::premul(frame.clear));
        let sheet = layers::Sheet::find(frame, covers, generation, cached_batch);
        for (d, stream) in damage.iter()
            .flat_map(|dirty| layers::Sheet::divide(sheet, dirty.intersect(&rows)))
            .filter(|r| !r.is_empty())
            .flat_map(|dirty| media::patches(frame, dirty))
        {
            if d.is_empty() {
                continue;
            }
            let (x0, y0) = (d.x as u32, d.y as u32);
            let (x1, y1) = ((d.right() as u32).min(self.width), (d.bottom() as u32).min(self.height));
            let mut first = base;
            let mut save = None;
            if let Some(sheet) = sheet
                && d.bottom() <= sheet.bottom
                && stream.is_none_or(|position| position < sheet.first)
                && !blur.0.is_empty()
            {
                let back = &frame.instances[sheet.first];
                let fill = &frame.instances[sheet.first + 1];
                scratch.material.reveal(sheet.span.key, d, rows, target, stride, |area, target| {
                    scratch.backdrop_rows.draw_core(back, area, target, stride, blur);
                    draw_rect_core(fill, area, target, stride);
                });
                first = sheet.span.end;
            } else if let Some(position) = stream {
                first = position;
            } else if let Some(cover) = layers::find(frame, covers, d) {
                first = cover.first;
                if let Some(span) = cover.material(frame, generation, cached_batch) {
                    if scratch.material.restore(span.key, d, target, stride) {
                        first = span.end;
                    } else if layers::worth_saving(d, self.width, height) {
                        save = Some(span);
                    }
                }
            } else {
                // Фон: кэш обоев или цвет очистки.
                for y in y0..y1 {
                    let row = (y as usize) * stride;
                    if !background.is_empty() && cached_batch.is_some() {
                        let src = (y * self.width) as usize;
                        target[row + x0 as usize..row + x1 as usize]
                            .copy_from_slice(&background[src + x0 as usize..src + x1 as usize]);
                    } else {
                        target[row + x0 as usize..row + x1 as usize].fill(clear);
                    }
                }
            }
            let first_preview = frame.previews.partition_point(|p| p.position < first);
            let mut previews = frame.previews[first_preview..].iter().peekable();
            for (i, inst) in frame.instances[..end].iter().enumerate().skip(first) {
                if let Some((s, e)) = cached_batch {
                    if i >= s && i < e {
                        continue;
                    }
                }
                if previews.peek().is_some_and(|photo| photo.position == i) {
                    let photo = previews.next().unwrap();
                    let [l, t, r, bottom] = inst.clip.map(|v| (v + 0.5) as i32);
                    let clip = [
                        l.max(x0 as i32),
                        t.max(y0 as i32) - start as i32,
                        r.min(x1 as i32),
                        bottom.min(y1 as i32) - start as i32,
                    ];
                    let mut card = photo.card;
                    card[1] = card[1].saturating_sub(start as i32);
                    photo.image.blit_faded_preview(
                        target.pixels,
                        (self.width as usize, height, stride),
                        card,
                        clip,
                        photo.radius,
                        inst.color0[3],
                        (inst.extra[0] > 0.).then_some((inst, start)),
                        [inst.uv[0], inst.uv[1]],
                    );
                    continue;
                }
                let b = inst_bounds(inst).intersect(&d);
                if b.is_empty() {
                    continue;
                }
                if inst.params[0] as u32 == Kind::Backdrop as u32 && inst.params[2] > 0. {
                    if !scratch.lenses.paint(
                        generation, inst, b, target, stride, &bd,
                    ) {
                        lens::moving(inst, b, target, stride, &bd, blur, &mut scratch.backdrop_rows);
                    }
                    continue;
                }
                // Reuse interpolation rows on large panes and mobile sheets.
                if inst.rect[2] < 300.0
                    || !scratch
                        .backdrop_rows
                        .try_draw(inst, b, target, stride, blur, &bd, &frame.segments, atlas)
                {
                    draw_instance(
                        inst,
                        &frame.segments,
                        atlas,
                        b,
                        target,
                        stride,
                        &bd,
                        &mut scratch.stroke_scratch,
                    );
                }
                if let Some(span) = save
                    && i + 1 == span.end
                {
                    scratch.material.remember(span.key, d, target, stride);
                }
            }
        }
    }

    /// Пересобирает статичный фон и уменьшенный размытый фон для стекла.
    /// Входы: `&mut self` — кэши, `frame: &Frame` — кадр, `atlas: &Atlas`
    /// — глифы, `start: usize` и `end: usize` — корректный полуинтервал
    /// инстансов. Возвращает `()`; перезаписывает фон и его размытое представление.
    /// Пример: при смене ключа обоев `render` вызывает этот метод для нового пакета.
    fn build_cache(&mut self, frame: &Frame, atlas: &Atlas, start: usize, end: usize) {
        let (w, h) = (self.width, self.height);
        let clear = pack(Px::premul(frame.clear));
        let len = (w * h) as usize;
        if self.cache.len() == len {
            self.cache.fill(clear);
        } else {
            self.cache = vec![clear; len];
        }
        if let Some(image) = &frame.bitmap_background {
            image.fill_cover(&mut self.cache, w as usize, h as usize);
        }
        let none = |_: f32, _: f32| Px::default();
        let full = Rect::new(0.0, 0.0, w as f32, h as f32);
        for inst in &frame.instances[start..end] {
            let b = inst_bounds(inst).intersect(&full);
            if !b.is_empty() {
                let b = snap_out(b);
                draw_instance(inst, &frame.segments, atlas, b, &mut self.cache, w as usize, &none, &mut self.raster.stroke_scratch);
            }
        }
        self.build_blur();
    }

    fn can_dissolve(&self, frame: &Frame) -> bool {
        frame.background_fraction.is_some() && !frame.fresh_background
            && self.cache_key != 0 && self.width == frame.width && self.height == frame.height
            && self.cache.len() == (frame.width as usize) * (frame.height as usize)
            && !self.blur.is_empty()
    }

    /// Hand off a fully rendered image and blur from a worker. Keep both
    /// old pixel buffers alive only while a transition is visible.
    pub fn accept_background(&mut self, mut next: Self, frame: &Frame) {
        if self.can_dissolve(frame) && self.width == next.width && self.height == next.height
            && self.blur.len() == next.blur.len() && self.cache.len() == next.cache.len()
        {
            self.wall_fade.begin(core::mem::take(&mut next.cache));
            self.blur_fade.begin(core::mem::take(&mut next.blur));
            self.cache_key = next.cache_key;
            self.force_full = true;
        } else {
            *self = next;
        }
    }

    /// Key of the wallpaper and matching blur currently available for composition.
    pub fn background_key(&self) -> u32 { self.cache_key }

    /// Prepare a new compositor off the presentation path. No dynamic work or
    /// framebuffer writes occur here. The first real frame repaints all pixels.
    pub fn prepare_background(frame: &Frame, atlas: &Atlas) -> Option<Self> {
        let batch = frame.batches.iter().find(|b| b.cache_key != 0)?;
        let mut next = Self::new(frame.width, frame.height);
        next.build_cache(frame,atlas,batch.start as usize,batch.end as usize);
        next.cache_key = batch.cache_key;
        next.force_full = true;
        Some(next)
    }

    /// Seed the static batch for the exact cache key and framebuffer dimensions.
    /// A later theme or size change follows the regular cache rebuild path.
    pub fn seed_static_cache(&mut self, key: u32, pixels: Vec<u32>) {
        if self.width == 0 || self.height == 0 || pixels.len() != self.width as usize * self.height as usize {
            return;
        }
        self.wall_fade.discard();
        self.blur_fade.discard();
        self.cache = pixels;
        self.cache_key = key;
        self.build_blur();
        self.force_full = true;
    }

    fn build_blur(&mut self) {
        self.background_generation=layers::next_generation();
        let (w, h) = (self.width, self.height);
        // Размытая копия: уменьшение в 4 раза + 3 прохода бокс-фильтра
        // (≈ гауссиан σ≈20px на исходном разрешении).
        let bw = (w / BLUR_DOWN).max(1);
        let bh = (h / BLUR_DOWN).max(1);
        let mut small = vec![[0f32; 3]; (bw * bh) as usize];
        for y in 0..bh {
            for x in 0..bw {
                let mut acc = [0f32; 3];
                for sy in 0..BLUR_DOWN {
                    for sx in 0..BLUR_DOWN {
                        let px = (x * BLUR_DOWN + sx).min(w - 1);
                        let py = (y * BLUR_DOWN + sy).min(h - 1);
                        let p = unpack(self.cache[(py * w + px) as usize]);
                        acc[0] += p.r;
                        acc[1] += p.g;
                        acc[2] += p.b;
                    }
                }
                let k = 1.0 / (BLUR_DOWN * BLUR_DOWN) as f32;
                small[(y * bw + x) as usize] = [acc[0] * k, acc[1] * k, acc[2] * k];
            }
        }
        let mut horizontal = vec![[0.0; 3]; small.len()];
        let mut column_sums = vec![[0.0; 3]; bw as usize];
        for _ in 0..3 {
            box_blur(&mut small, &mut horizontal, &mut column_sums, bw as usize, bh as usize, 4);
        }
        self.blur.resize(small.len(), 0);
        for (pixel, c) in self.blur.iter_mut().zip(small) {
            *pixel = pack(Px { r: c[0], g: c[1], b: c[2], a: 1.0 });
        }
        self.blur_w = bw;
        self.blur_h = bh;
    }
}

/// Растеризует диапазон инстансов `[start, end)` кадра в буфер `w×h`
/// (BGRA), предварительно залив его цветом очистки кадра.
///
/// Используется GPU-рендерером ядра, чтобы один раз подготовить текстуру
/// статичного пакета (обоев).
///
/// `frame: &Frame` задаёт фон и примитивы, `atlas: &Atlas` — глифы,
/// `start: usize` и `end: usize` — индексы с исключённой верхней границей,
/// `w: u32` и `h: u32` — ширина/высота, `target: &mut [u32]` имеет
/// как минимум `w*h` элементов. Возвращает `()`; очищает весь срез,
/// затем записывает выбранные примитивы без источника размытого фона.
/// Индексы выше длины списка обрезаются; `start <= end` обязателен.
///
/// ```
/// use orbita_ui::{Color, gfx::{Painter, soft::rasterize_range}};
/// let mut painter = Painter::new();
/// painter.begin_frame(2, 2, 1.0, Color::BLACK);
/// painter.end_frame();
/// let mut pixels = [0; 4];
/// rasterize_range(painter.frame(), &painter.fonts.atlas, 0, 0, &mut pixels, 2, 2);
/// assert_eq!(pixels, [0xff00_0000; 4]);
/// ```
pub fn rasterize_range(frame: &Frame, atlas: &Atlas, start: usize, end: usize, target: &mut [u32], w: u32, h: u32) {
    let bg = pack(Px::premul(frame.clear));
    target.fill(bg);
    if frame.batches.iter().find(|batch| batch.cache_key != 0).is_some_and(|batch| {
        batch.start as usize == start && batch.end as usize == end
    }) {
        if let Some(image) = &frame.bitmap_background {
            image.fill_cover(target, w as usize, h as usize);
        }
    }
    let mut stroke_scratch = Vec::new();
    let none = |_: f32, _: f32| Px::default();
    let full = Rect::new(0.0, 0.0, w as f32, h as f32);
    for inst in &frame.instances[start.min(frame.instances.len())..end.min(frame.instances.len())] {
        let b = inst_bounds(inst).intersect(&full);
        if !b.is_empty() {
            draw_instance(inst, &frame.segments, atlas, snap_out(b), target, w as usize, &none, &mut stroke_scratch);
        }
    }
}

/// Растеризует один инстанс без отсечения в предумноженный BGRA-спрайт.
///
/// Принимает: инстанс, отрезки путей, атлас, левый верх спрайта в пикселях
/// экрана и его размер. Пиксели пишутся построчно в `out` (`w*h` слов,
/// `0xAARRGGBB` с предумноженными каналами).
///
/// `inst: &Instance` задаёт форму, `segs: &[[f32; 4]]` — отрезки пути,
/// `atlas: &Atlas` — глифы, `x0: i32` и `y0: i32` — начало,
/// `w: u32` и `h: u32` — размеры, `out: &mut [u32]` — выходной буфер.
/// Возвращает `()`; пересчитывает каждый пиксель, не читая старые значения
/// из `out`. Для пути действует тот же контракт диапазона, что и у `shade`.
///
/// ```
/// use orbita_ui::gfx::{Instance, Painter, soft::rasterize_sprite};
/// let painter = Painter::new();
/// let inst = Instance {
///     rect: [0.0, 0.0, 1.0, 1.0],
///     color0: [1.0, 0.0, 0.0, 0.5],
///     ..Instance::default()
/// };
/// let mut sprite = [0];
/// rasterize_sprite(&inst, &[], &painter.fonts.atlas, 0, 0, 1, 1, &mut sprite);
/// assert_eq!(sprite[0], 0x8080_0000);
/// ```
pub fn rasterize_sprite(inst: &Instance, segs: &[[f32; 4]], atlas: &Atlas, x0: i32, y0: i32, w: u32, h: u32, out: &mut [u32]) {
    let none = |_: f32, _: f32| Px::default();
    for y in 0..h {
        for x in 0..w {
            let px = (x0 + x as i32) as f32 + 0.5;
            let py = (y0 + y as i32) as f32 + 0.5;
            let c = shade(inst, segs, atlas, px, py, &none);
            let q = |v: f32| (math::clamp(v, 0.0, 1.0) * 255.0 + 0.5) as u32;
            out[(y * w + x) as usize] = (q(c.a) << 24) | (q(c.r) << 16) | (q(c.g) << 8) | q(c.b);
        }
    }
}

/// Применяет разделимый бокс-фильтр со скользящими суммами.
/// `buf: &mut [[f32; 3]]` — вход и выход, `horizontal: &mut [[f32; 3]]`
/// — промежуточное изображение; оба имеют `w*h` элементов. У `column_sums:
/// &mut [[f32; 3]]` ровно `w` элементов. `w: usize` и `h: usize` положительны,
/// `r: usize` — радиус окна. Возвращает `()`, переиспользуя буферы
/// и повторяя крайние пиксели для выборок за границей.
/// Пример: при `r = 0` проходы оставляют исходные значения.
fn box_blur(
    buf: &mut [[f32; 3]],
    horizontal: &mut [[f32; 3]],
    column_sums: &mut [[f32; 3]],
    w: usize,
    h: usize,
    r: usize,
) {
    let k = 1.0 / (2 * r + 1) as f32;
    for (src, dst) in buf.chunks_exact(w).zip(horizontal.chunks_exact_mut(w)) {
        let mut sum = src[0].map(|v| v * r as f32);
        for x in 0..=r {
            let value = src[x.min(w - 1)];
            for c in 0..3 {
                sum[c] += value[c];
            }
        }
        for (x, out) in dst.iter_mut().enumerate() {
            *out = sum.map(|v| v * k);
            let enter = src[(x + r + 1).min(w - 1)];
            let leave = src[x.saturating_sub(r)];
            for c in 0..3 {
                sum[c] += enter[c] - leave[c];
            }
        }
    }
    // Keep the sliding vertical sums in a row-sized buffer. Both the source
    // and destination remain row-major instead of reading whole columns.
    for (sum, first) in column_sums.iter_mut().zip(&horizontal[..w]) {
        *sum = first.map(|v| v * r as f32);
    }
    for y in 0..=r {
        let row = y.min(h - 1) * w;
        for (sum, value) in column_sums.iter_mut().zip(&horizontal[row..row + w]) {
            for c in 0..3 {
                sum[c] += value[c];
            }
        }
    }
    for (y, row) in buf.chunks_exact_mut(w).enumerate() {
        let enter = (y + r + 1).min(h - 1) * w;
        let leave = y.saturating_sub(r) * w;
        for (x, (out, sum)) in row.iter_mut().zip(column_sums.iter_mut()).enumerate() {
            *out = sum.map(|v| v * k);
            for c in 0..3 {
                sum[c] += horizontal[enter + x][c] - horizontal[leave + x][c];
            }
        }
    }
}

/// Интерполирует четыре соседних пикселя уменьшенного размытого фона.
/// `buf: &[u32]` — фон размером `w: u32` на `h: u32`, `x: f32` и
/// `y: f32` заданы в исходном разрешении. Непустой буфер должен
/// вмещать все пиксели и иметь положительные размеры. Возвращает `Px`;
/// выборки на краю прижимаются к буферу.
/// Пример: пустой буфер возвращает непрозрачный тёмно-серый фон.
fn sample_blur(buf: &[u32], w: u32, h: u32, x: f32, y: f32) -> Px {
    if buf.is_empty() {
        return Px { r: 0.12, g: 0.12, b: 0.12, a: 1.0 };
    }
    let fx = math::clamp(x / BLUR_DOWN as f32 - 0.5, 0.0, (w - 1) as f32);
    let fy = math::clamp(y / BLUR_DOWN as f32 - 0.5, 0.0, (h - 1) as f32);
    let x0 = fx as u32;
    let y0 = fy as u32;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let tx = fx - x0 as f32;
    let ty = fy - y0 as f32;
    let a = unpack(buf[(y0 * w + x0) as usize]).mix(unpack(buf[(y0 * w + x1) as usize]), tx);
    let b = unpack(buf[(y1 * w + x0) as usize]).mix(unpack(buf[(y1 * w + x1) as usize]), tx);
    a.mix(b, ty)
}

/// Scratch for two adjacent horizontal interpolation rows. Row keys are
/// scoped to a single draw: neither background changes nor another damage
/// span can reuse stale values. Requested capacities grow by powers of two
/// and never exceed 4096 px per row (128 KiB for two rows of `Px`).
#[derive(Default)]
struct BackdropRows {
    lo: Vec<Px>,
    hi: Vec<Px>,
}

impl BackdropRows {
    /// Size a reusable row for a checked width; reserve a bounded power of two.
    /// This avoids Vec's geometric growth from an arbitrary previous width.
    fn size_row(row: &mut Vec<Px>, width: usize) {
        debug_assert!((1..=4096).contains(&width));
        if width > row.capacity() {
            row.reserve_exact(width.next_power_of_two() - row.len());
        }
        row.resize(width, Px::default());
    }

    /// Expand packed `row` at absolute pixel centres from `x0` into `out`.
    /// Keep scalar clamping, unpack and horizontal mix order unchanged.
    fn expand(row: &[u32], x0: usize, out: &mut [Px]) {
        let last = row.len() - 1;
        for (i, color) in out.iter_mut().enumerate() {
            let px = (x0 + i) as f32 + 0.5;
            let fx = math::clamp(px / BLUR_DOWN as f32 - 0.5, 0.0, last as f32);
            let x = fx as usize;
            *color = unpack(row[x]).mix(unpack(row[(x+1).min(last)]), fx - x as f32);
        }
    }

    /// Draw the proved full-coverage interior with reused horizontal samples.
    /// `inst` supplies saturation and alpha, `core` selects integer pixels
    /// in `target` (stride in pixels), and `blur` is a valid reduced bitmap.
    /// Returns nothing; the caller renders any rounded edge separately.
    fn draw_core(
        &mut self, inst: &Instance, core: Rect, target: &mut (impl Destination + ?Sized), stride: usize,
        (source, w, h): (&[u32], u32, u32),
    ) {
        let alpha = inst.color0[3];
        if alpha <= 0.0005 { return; }
        let sat = inst.extra[1];
        let x0 = core.x as usize;
        let x1 = core.right() as usize;
        self.visit(core, (source, w, h), |y, lo, hi, ty| {
            for ((a, b), dst) in lo.iter().zip(hi).zip(&mut target[y * stride + x0..y * stride + x1]) {
                let src = backdrop_color(a.mix(*b, ty), sat, alpha);
                *dst = if alpha == 1.0 { pack(src) } else { pack(src.over(unpack(*dst))) };
            }
        });
    }

    /// Expand the reduced backdrop once per source row. Keep horizontal
    /// interpolation ahead of the vertical mix even when a moving lens
    /// uses a different span on each destination scanline.
    fn visit(
        &mut self, core: Rect, (source, w, h): (&[u32], u32, u32),
        mut visit: impl FnMut(usize, &[Px], &[Px], f32),
    ) {
        let x0 = core.x as usize;
        let x1 = core.right() as usize;
        let y0 = core.y as usize;
        let y1 = core.bottom() as usize;
        let width = x1-x0;
        let w = w as usize;
        Self::size_row(&mut self.lo, width);
        Self::size_row(&mut self.hi, width);
        let (mut lo_key, mut hi_key) = (usize::MAX, usize::MAX);
        for y in y0..y1 {
            let py = y as f32 + 0.5;
            let fy = math::clamp(py / BLUR_DOWN as f32 - 0.5, 0.0, (h-1) as f32);
            let lo = fy as usize;
            let hi = (lo+1).min(h as usize - 1);
            if lo != lo_key {
                if lo == hi_key {
                    core::mem::swap(&mut self.lo, &mut self.hi);
                    core::mem::swap(&mut lo_key, &mut hi_key);
                } else {
                    Self::expand(&source[lo*w..(lo+1)*w], x0, &mut self.lo);
                    lo_key = lo;
                }
            }
            if hi != lo && hi != hi_key {
                Self::expand(&source[hi*w..(hi+1)*w], x0, &mut self.hi);
                hi_key = hi;
            }
            let upper = if hi == lo { &self.lo } else { &self.hi };
            let ty = fy - lo as f32;
            visit(y, &self.lo, upper, ty);
        }
    }

    /// Try cache-assisted drawing for a backdrop in integer `area`. The
    /// supplied `sample`, `segs` and glyph `atlas` keep the scalar edge path.
    /// Returns true if handled. False leaves the output untouched for fallback.
    fn try_draw(
        &mut self, inst: &Instance, area: Rect, target: &mut (impl Destination + ?Sized), stride: usize,
        blur: (&[u32], u32, u32), sample: &impl Fn(f32, f32) -> Px,
        segs: &[[f32; 4]], atlas: &Atlas,
    ) -> bool {
        if inst.params[0] as u32 != Kind::Backdrop as u32 || inst.params[2] > 0. || blur.0.is_empty()
            || ![inst.color0[3],inst.extra[1]].iter().all(|x| x.is_finite())
        {
            return false;
        }
        let whole = fully_covered_rect(inst, area);
        let core = if whole { Some(area) } else { rounded_coverage_core(inst, area, 0.0) };
        let Some(core) = core.filter(|c| (32.0..=4096.0).contains(&c.w) && c.h >= 16.0)
        else { return false; };
        if !whole {
            draw_sampled_edges(inst, segs, atlas, area, core, target, stride, sample);
        }
        self.draw_core(inst, core, target, stride, blur);
        true
    }
}

/// Округляет границы области наружу.
/// Аргумент `r: Rect` может иметь дробные границы в физических пикселях.
/// Возвращает `Rect` с целыми границами, не теряя исходное покрытие.
/// Пример: `Rect::new(0.5, 1.1, 1.0, 0.6)` расширяется до границ `[0, 1]…[2, 2]`.
fn snap_out(r: Rect) -> Rect {
    let x0 = math::floor(r.x);
    let y0 = math::floor(r.y);
    Rect::new(x0, y0, math::ceil(r.right()) - x0, math::ceil(r.bottom()) - y0)
}

/// Добавляет область перерисовки с запасом для сглаживания.
/// `list: &mut Vec<Rect>` содержит уже отмеченные области; `r: Rect` —
/// новая область. Возвращает `()`; пустую область игнорирует, близкие
/// сливает и ограничивает список двенадцатью записями.
/// Пример: движение курсора добавляет старый и новый габариты, которые
/// сольются, если достаточно близки.
fn add_damage(list: &mut Vec<Rect>, r: Rect) {
    if r.is_empty() {
        return;
    }
    let r = snap_out(r.inset(-1.0));
    // Сливаем с пересекающимися, чтобы не рисовать пиксели дважды.
    let mut merged = r;
    let mut i = 0;
    while i < list.len() {
        if !list[i].intersect(&merged.inset(-8.0)).is_empty() {
            merged = merged.union(&list[i]);
            list.swap_remove(i);
            i = 0;
            continue;
        }
        i += 1;
    }
    list.push(merged);
    if list.len() > 12 {
        let a = list.pop().unwrap();
        let b = list.pop().unwrap();
        list.push(a.union(&b));
    }
}

/// Накладывает один инстанс на выбранные пиксели буфера.
/// `inst: &Instance` — примитив, `segs: &[[f32; 4]]` — отрезки, `atlas:
/// &Atlas` — глифы, `area: Rect` — область внутри буфера, `target:
/// &mut [u32]` — пиксели, `stride: usize` — шаг строки,
/// `backdrop: &(impl Fn(f32, f32) -> Px + ?Sized)` — источник фона;
/// `stroke_scratch: &mut Vec<f32>` — переиспользуемая сетка малых обводок.
/// Возвращает `()`, смешивая цвета на месте. Быстрая заливка предполагает,
/// что область обрезана по инстансу и обычному прямоугольному отсечению.
/// Пример: для целочисленного непрозрачного прямоугольника строки заполняются одним цветом.
fn draw_instance(
    inst: &Instance,
    segs: &[[f32; 4]],
    atlas: &Atlas,
    area: Rect,
    target: &mut (impl Destination + ?Sized),
    stride: usize,
    backdrop: &(impl Fn(f32, f32) -> Px + ?Sized),
    stroke_scratch: &mut Vec<f32>,
) {
    let x0 = area.x as usize;
    let y0 = area.y as usize;
    let x1 = area.right() as usize;
    let y1 = area.bottom() as usize;
    let kind = inst.params[0] as u32;
    if kind == Kind::Shadow as u32 {
        draw_shadow_rows(inst, area, target, stride);
        return;
    }
    // Быстрый путь для обводки пути (волны и кольца обоев, линии): вместо
    // перебора всех отрезков в каждом пикселе каждый отрезок обновляет
    // поле расстояний только в своей окрестности. Стоимость — площадь
    // вокруг линии, а не «площадь × число отрезков».
    if kind == Kind::Path as u32 && inst.uv[3] <= 0.5 {
        draw_stroke_splat(inst, segs, area, target, stride, stroke_scratch);
        return;
    }
    if kind == Kind::Path as u32 && draw_fill_rows(inst, segs, area, target, stride, stroke_scratch) {
        return;
    }
    if kind == Kind::Backdrop as u32 && inst.params[2] > 0. {
        lens::draw(inst,area,target,stride,backdrop);
        return;
    }
    if kind == Kind::Backdrop as u32 || kind == Kind::Noise as u32 {
        if fully_covered_rect(inst, area) {
            draw_material_core(inst, area, target, stride, backdrop);
            return;
        }
        if let Some(core) = rounded_coverage_core(inst, area, 0.0) {
            draw_sampled_edges(inst, segs, atlas, area, core, target, stride, backdrop);
            draw_material_core(inst, core, target, stride, backdrop);
            return;
        }
    }
    // Быстрый путь: сплошной прямоугольник без скругления, рамки и отсечения.
    let simple_rect = kind == Kind::Rect as u32
        && inst.grad0[0] == 0.0
        && inst.params[1] == 0.0
        && inst.extra[3] == 0.0
        && inst.extra[0] == 0.0
        && inst.radii == [0.0; 4]
        && inst.rect.iter().all(|v| v.fract_zero())
        && inst.clip.iter().all(|v| v.fract_zero());
    if simple_rect {
        let c = Px::premul(inst.color0);
        if c.a <= 0.0005 {
            return;
        }
        if c.a == 1.0 {
            let v = pack(c);
            for y in y0..y1 {
                target[y * stride + x0..y * stride + x1].fill(v);
            }
        } else {
            // Integral, unrounded flat tint (including the launcher dim layer):
            // geometry coverage is exactly one at each pixel in the bounds.
            blend_solid_rows(c, area, target, stride);
        }
        return;
    }
    if kind == Kind::Rect as u32 {
        if let Some(core) = highlight_clear_core(inst, area) {
            draw_sampled_edges(inst, segs, atlas, area, core, target, stride, backdrop);
            return;
        }
        if let Some(core) = flat_rect_core(inst, area) {
            draw_sampled_edges(inst, segs, atlas, area, core, target, stride, backdrop);
            draw_rect_core(inst, core, target, stride);
            return;
        }
    }
    draw_sampled(inst, segs, atlas, area, target, stride, backdrop);
}

/// Rasterize the four disjoint edge bands of integer `area`, leaving its
/// fully covered subrectangle `core` to a specialized painter. `inst`,
/// `segs`, `atlas`, `target`, `stride` and `backdrop` are the same inputs
/// as for the original sampler; empty bands do not draw.
fn draw_sampled_edges(
    inst: &Instance, segs: &[[f32; 4]], atlas: &Atlas, area: Rect, core: Rect,
    target: &mut (impl Destination + ?Sized), stride: usize, backdrop: &(impl Fn(f32, f32) -> Px + ?Sized),
) {
    // The conservative core excludes a radius-wide band on every side.
    // Straight parts within that band have full coverage in one dimension.
    // Only shade the outer antialiasing/border pixels and four corners.
    let highlight=inst.extra[3]>0.;
    let margin=if inst.params[0] as u32==Kind::Rect as u32 && !highlight {inst.params[1]} else {0.};
    let left=math::ceil(math::max(area.x,math::max(inst.rect[0]+margin+1.,inst.clip[0]+1.))).min(core.x);
    let top=math::ceil(math::max(area.y,math::max(inst.rect[1]+inst.extra[3]+margin+1.,inst.clip[1]+1.))).min(core.y);
    let right=math::floor(math::min(area.right(),math::min(inst.rect[0]+inst.rect[2]-margin-1.,inst.clip[2]-1.))).max(core.right());
    let bottom=math::floor(math::min(area.bottom(),math::min(inst.rect[1]+inst.rect[3]-margin-1.,inst.clip[3]-1.))).max(core.bottom());
    let mut band = |x, y, right, bottom, solid| {
        let span = Rect::new(x, y, right - x, bottom - y);
        if span.is_empty() {return;}
        if !solid {
            draw_sampled(inst, segs, atlas, span, target, stride, backdrop);
        } else if !highlight {
            if inst.params[0] as u32 == Kind::Rect as u32 {
                draw_rect_core(inst,span,target,stride);
            } else {
                draw_material_core(inst,span,target,stride,backdrop);
            }
        }
    };
    for (y,end_y,inner,outer) in [
        (area.y,top,area.x,area.x),
        (top,core.y,core.x,core.right()),
        (core.bottom(),bottom,core.x,core.right()),
        (bottom,area.bottom(),area.x,area.x),
    ] {
        band(area.x,y,inner,end_y,false);
        band(inner,y,outer,end_y,true);
        band(outer,y,area.right(),end_y,false);
    }
    band(area.x, core.y, left, core.bottom(),false);
    band(left,core.y,core.x,core.bottom(),true);
    band(core.right(),core.y,right,core.bottom(),true);
    band(right, core.y, area.right(), core.bottom(),false);
}

/// Rasterize the Backdrop or Noise `inst` in a proven full-coverage
/// integer `core`, blending over `target` at row step `stride`. The
/// supplied `backdrop` still samples the original blurred wallpaper;
/// only the geometry checks are omitted for these interior pixels.
fn draw_material_core(
    inst: &Instance, core: Rect, target: &mut (impl Destination + ?Sized), stride: usize,
    backdrop: &(impl Fn(f32, f32) -> Px + ?Sized),
) {
    let x0 = core.x as usize;
    let x1 = core.right() as usize;
    let y0 = core.y as usize;
    let y1 = core.bottom() as usize;
    if inst.params[0] as u32 == Kind::Backdrop as u32 {
        let alpha = inst.color0[3];
        let sat = inst.extra[1];
        if alpha <= 0.0005 { return; }
        for y in y0..y1 {
            let py = y as f32 + 0.5;
            for (x, dst) in (x0..x1).zip(&mut target[y * stride + x0..y * stride + x1]) {
                let src = backdrop_color(backdrop(x as f32 + 0.5, py), sat, alpha);
                *dst = if alpha == 1.0 { pack(src) } else { pack(src.over(unpack(*dst))) };
            }
        }
    } else if x1 <= 1 << 23 && y1 <= 1 << 23 {
        // In this range every nonnegative pixel centre is exact in f32.
        // Reuse the row seed and advance the column seed modulo 2^32.
        let first_column = (x0 as u32).wrapping_mul(NOISE_X_STEP);
        let mut row = (y0 as u32).wrapping_mul(NOISE_Y_STEP);
        for y in y0..y1 {
            let mut column = first_column;
            for dst in &mut target[y * stride + x0..y * stride + x1] {
                let src = noise_color(noise_from_seeds(column, row), inst.params[2], 1.0);
                column = column.wrapping_add(NOISE_X_STEP);
                if src.a <= 0.0005 { continue; }
                *dst = pack(src.over(unpack(*dst)));
            }
            row = row.wrapping_add(NOISE_Y_STEP);
        }
    } else {
        for y in y0..y1 {
            let py = y as f32 + 0.5;
            for (x, dst) in (x0..x1).zip(&mut target[y * stride + x0..y * stride + x1]) {
                let src = noise_color(hash_noise(x as f32 + 0.5, py), inst.params[2], 1.0);
                if src.a <= 0.0005 { continue; }
                *dst = pack(src.over(unpack(*dst)));
            }
        }
    }
}

/// Rasterize `inst` with the original shader, clipping and blending for
/// each pixel in integer `area`. `segs`, `atlas` and `backdrop` are the
/// shader inputs; `target` is the opaque destination with the given `stride`.
fn draw_sampled(
    inst: &Instance,
    segs: &[[f32; 4]],
    atlas: &Atlas,
    area: Rect,
    target: &mut (impl Destination + ?Sized),
    stride: usize,
    backdrop: &(impl Fn(f32, f32) -> Px + ?Sized),
) {
    let x0 = area.x as usize;
    let x1 = area.right() as usize;
    let y0 = area.y as usize;
    let y1 = area.bottom() as usize;
    for y in y0..y1 {
        let py = y as f32 + 0.5;
        let row = y * stride;
        for x in x0..x1 {
            let px = x as f32 + 0.5;
            let clip = clip_coverage(inst, px, py);
            if clip <= 0.0 {
                continue;
            }
            let src = shade(inst, segs, atlas, px, py, backdrop).scale(clip);
            if src.a <= 0.0005 {
                continue;
            }
            let dst = unpack(target[row + x]);
            target[row + x] = pack(src.over(dst));
        }
    }
}

/// Find a subregion of integer `area` where the downward-shifted
/// mask of highlight `inst` has exactly unit coverage. The highlight
/// multiplies by the inverse of this mask, so these pixels are untouched.
/// No approximation is made at fractional edges or for unusual input.
fn highlight_clear_core(inst: &Instance, area: Rect) -> Option<Rect> {
    let shift = inst.extra[3];
    if !(0.0 < shift && shift <= 65_536.0)
        || !inst.color0.iter().all(|&v| (0.0..=1.0).contains(&v))
        || !inst.rect.iter().all(|&v| math::abs(v) <= 65_536.0)
    {
        return None;
    }
    let mut shifted = *inst;
    shifted.rect[1] += shift;
    // The same conservative margin as the ordinary rectangle core covers
    // half-pixel centres and the bounded difference in subtraction order.
    rounded_coverage_core(&shifted, area, 0.0)
}

/// Return an integer subregion of `area` where a rectangle `inst` has
/// exactly unit shape/clip coverage and no visible border contribution.
/// The inset of each shape is conservative: both SDF coordinates stay
/// inside the straight edges, beyond the active corner radius, border
/// width and antialiasing margin. Fall back for unbounded or unusual
/// geometry, highlights, or when the remaining core is too small.
fn flat_rect_core(inst: &Instance, area: Rect) -> Option<Rect> {
    if inst.extra[3] != 0.0 || !inst.border.iter().all(|&v| (0.0..=1.0).contains(&v)) {
        return None;
    }
    rounded_coverage_core(inst, area, inst.params[1])
}

/// Find a conservative integer region in `area` with both shape and clip
/// coverage equal to one. `inst` supplies the rounded geometry, and the
/// optional positive margin `inset_extra` excludes any border from the
/// interior. Bounded inputs keep half-pixel coordinates precise; invalid
/// geometry or a core narrower than eight pixels uses the generic path.
fn rounded_coverage_core(inst: &Instance, area: Rect, inset_extra: f32) -> Option<Rect> {
    let bounded = |v: f32| math::abs(v) <= 65_536.0;
    if !inst.rect.iter().chain(&inst.clip).copied().all(bounded)
        || !inst.radii.iter().copied().chain([inst.extra[0], inset_extra]).all(|v| bounded(v) && v >= 0.0)
    {
        return None;
    }
    let [x, y, w, h] = inst.rect;
    let [cx0, cy0, cx1, cy1] = inst.clip;
    let r = inst.radii.iter().copied().fold(0.0, math::max);
    let inset = r + inset_extra + 2.0;
    let clip_inset = inst.extra[0] + 2.0;
    let left = math::ceil(math::max(area.x, math::max(x + inset, cx0 + clip_inset)));
    let top = math::ceil(math::max(area.y, math::max(y + inset, cy0 + clip_inset)));
    let right = math::floor(math::min(area.right(), math::min(x + w - inset, cx1 - clip_inset)));
    let bottom = math::floor(math::min(area.bottom(), math::min(y + h - inset, cy1 - clip_inset)));
    (right - left >= 8.0 && bottom - top >= 8.0)
        .then(|| Rect::new(left, top, right - left, bottom - top))
}

/// Blend a solid already-premultiplied source over integer `area` in
/// `target`. On large regions the packed value of a channel depends only
/// on its original byte, so calculate all 256 mappings for each channel.
/// Small regions use scalar mixing and don't construct the lookup arrays.
fn blend_solid_rows(src: Px, area: Rect, target: &mut (impl Destination + ?Sized), stride: usize) {
    let x0 = area.x as usize;
    let y0 = area.y as usize;
    let x1 = area.right() as usize;
    let y1 = area.bottom() as usize;
    if (x1 - x0).saturating_mul(y1 - y0) >= 8192 {
        let color = solid_blend_map(src);
        for y in y0..y1 {
            for dst in &mut target[y * stride + x0..y * stride + x1] {
                let b = (*dst & 0xff) as usize;
                let g = ((*dst >> 8) & 0xff) as usize;
                let r = ((*dst >> 16) & 0xff) as usize;
                *dst = (color[r] & 0xffff_0000) | (color[g] & 0xff00) | (color[b] & 0xff);
            }
        }
    } else {
        for y in y0..y1 {
            for dst in &mut target[y * stride + x0..y * stride + x1] {
                *dst = pack(src.over(unpack(*dst)));
            }
        }
    }
}

/// For each possible background byte, precompute the three channels with
/// the existing exact unpack/mix/pack path. The high byte stays opaque.
fn solid_blend_map(src: Px) -> [u32; 256] {
    let mut map = [0; 256];
    for (i, value) in map.iter_mut().enumerate() {
        let gray = i as u32 * 0x01_01_01;
        *value = pack(src.over(unpack(gray)));
    }
    map
}

/// Blend just the paint of `inst` over its proven-opaque-coverage integer
/// `core`. Write rows to `target` with the given `stride`. Shape, clip and
/// border SDF evaluations are unnecessary here, not on the edge bands.
fn draw_rect_core(inst: &Instance, core: Rect, target: &mut (impl Destination + ?Sized), stride: usize) {
    let x0 = core.x as usize;
    let x1 = core.right() as usize;
    let y0 = core.y as usize;
    let y1 = core.bottom() as usize;
    if inst.grad0[0] as u32 == 0 {
        let src = Px::premul(inst.color0);
        if src.a <= 0.0005 {
            return;
        }
        if src.a == 1.0 {
            let color = pack(src);
            for y in y0..y1 {
                target[y * stride + x0..y * stride + x1].fill(color);
            }
        } else {
            blend_solid_rows(src, core, target, stride);
        }
    } else if !gradient::fill(inst, core, target, stride) {
        for y in y0..y1 {
            let py = y as f32 + 0.5;
            for (x, dst) in (x0..x1).zip(&mut target[y * stride + x0..y * stride + x1]) {
                let src = paint_at(inst, x as f32 + 0.5, py);
                if src.a <= 0.0005 {
                    continue;
                }
                *dst = pack(src.over(unpack(*dst)));
            }
        }
    }
}

/// Draw the clipped shadow `inst` within integer pixel `area` into
/// `target`, whose row step is `stride`. The reusable work is per row,
/// with no allocated mask or cross-frame storage; fractional coverage and
/// premultiplied blending use the same equations as the generic sampler.
fn draw_shadow_rows(inst: &Instance, area: Rect, target: &mut (impl Destination + ?Sized), stride: usize) {
    let x0 = area.x as usize;
    let y0 = area.y as usize;
    let x1 = area.right() as usize;
    let y1 = area.bottom() as usize;
    let corner = math::max(math::max(inst.radii[0], inst.radii[1]), math::max(inst.radii[2], inst.radii[3]));
    let sigma = math::max(inst.params[3], 0.5);
    let color = Px::premul(inst.color0);
    let el = inst.grad0;
    // The box is inside the source exclusion mask, not the shadow clip.
    // The existing conservative SDF margin proves every skipped sample had
    // mask=0 in the scalar path. Leave corner/edge/invalid inputs unmodified.
    let hole = shadow_exclusion_core(inst, area);
    let mask_radius=inst.grad1.iter().copied().fold(0_f32,math::max);
    let bounded = inst.grad0.iter().chain(inst.grad1.iter()).chain(inst.clip.iter())
        .chain(inst.uv.iter()).copied().all(|x|math::abs(x)<=65536.);
    // In the horizontal middle, the four erf integrals round to exactly
    // one. Also stay clear of any clip or exclusion corners. Reuse that
    // constant density across the span, preserving the exact row weights.
    let uniform = if bounded && x1 - x0 >= 120 && sigma <= 4096. && corner>=0. && inst.extra[0]>=0.
        && inst.grad1.iter().all(|r| *r>=0.) && el[3] >= 0. && inst.uv[2] > 0. && inst.uv[3] > 0.
    {
        let safe = corner+sigma*9.+2.;
        let mut left=math::max(inst.uv[0]+safe,inst.clip[0]+inst.extra[0]+2.);
        let mut right=math::min(inst.uv[0]+inst.uv[2]-safe,inst.clip[2]-inst.extra[0]-2.);
        if el[2]>0. {
            left=math::max(left,el[0]+mask_radius+2.);
            right=math::min(right,el[0]+el[2]-mask_radius-2.);
        }
        let begin=x0.max(math::ceil(left) as usize);
        let end=x1.min(math::floor(right) as usize);
        (end>begin+32).then_some((begin,end))
    } else { None };
    for y in y0..y1 {
        let py = y as f32 + 0.5;
        let row = ShadowRow::new(py, inst.uv, corner, sigma);
        if row.step==0. {continue;}
        let spans = match hole {
            Some(core) if y >= core.y as usize && y < core.bottom() as usize =>
                [(x0, core.x as usize), (core.right() as usize, x1)],
            _ if uniform.is_some() => {
                let (left,right)=uniform.unwrap();
                let px=left as f32+0.5;
                let clip=clip_coverage(inst,px,py);
                let mask=if el[2]>0. {1.-coverage(sd_round_rect(px,py,el,inst.grad1))} else {1.};
                let src=color.scale(row.sample(px)*mask).scale(clip);
                if src.a>0.0005 {
                    blend_solid_rows(src,Rect::new(left as f32,y as f32,(right-left) as f32,1.),target,stride);
                }
                [(x0,left),(right,x1)]
            }
            _ => [(x0, x1), (x1, x1)],
        };
        for (start, end) in spans {
            for (x, dst) in (start..end).zip(&mut target[y * stride + start..y * stride + end]) {
                let px = x as f32 + 0.5;
                let clip = clip_coverage(inst, px, py);
                if clip <= 0.0 {
                    continue;
                }
                let mask = if el[2] > 0.0 { 1.0 - coverage(sd_round_rect(px, py, el, inst.grad1)) } else { 1.0 };
                if mask == 0.0 {
                    continue;
                }
                let src = color.scale(row.sample(px) * mask).scale(clip);
                if src.a <= 0.0005 {
                    continue;
                }
                *dst = pack(src.over(unpack(*dst)));
            }
        }
    }
}

/// Return only an interior that the rounded exclusion mask covers fully.
/// Fractional edges, invalid radii and narrow masks use the original loop.
fn shadow_exclusion_core(inst: &Instance, area: Rect) -> Option<Rect> {
    if inst.grad0[2] <= 0.0 || inst.grad0[3] <= 0.0 {
        return None;
    }
    let mask = Instance {
        rect: inst.grad0,
        radii: inst.grad1,
        clip: inst.clip,
        extra: inst.extra,
        ..Instance::default()
    };
    rounded_coverage_core(&mask, area, 0.0)
}

/// Returns whether every pixel center in integer-edged `area` lies
/// at least half a pixel inside the square-edged shape and its clip.
/// `inst` supplies geometry and clip; fractional or rounded rectangles
/// fall back to per-pixel coverage. For example, a one-pixel integer
/// rectangle fully covers its single pixel center.
fn fully_covered_rect(inst: &Instance, area: Rect) -> bool {
    if inst.radii != [0.0; 4] || inst.extra[0] != 0.0 {
        return false;
    }
    // Keep half-pixel operations exact even for coordinates supplied by
    // callers outside Painter. Normal desktop sizes are far below this cap.
    let integral = |v: f32| math::abs(v) <= 1_048_576.0 && v.fract_zero();
    if !inst.rect.iter().chain(&inst.clip).copied().all(integral)
        || ![area.x, area.y, area.right(), area.bottom()].into_iter().all(integral)
    {
        return false;
    }
    let bounds = inst_bounds(inst);
    area.x >= bounds.x && area.y >= bounds.y
        && area.right() <= bounds.right() && area.bottom() <= bounds.bottom()
}

/// Scan convert an even-odd path. Coordinates stay in path space to keep
/// the same rounding at vertices as the pixel shader. Every crossing toggles
/// all pixels strictly to its left, including crossings beyond the damage
/// rectangle. Only samples within the AA margin need the nearest edge.
fn draw_fill_rows(
    inst: &Instance,
    segs: &[[f32; 4]],
    area: Rect,
    target: &mut (impl Destination + ?Sized),
    stride: usize,
    scratch: &mut Vec<f32>,
) -> bool {
    let [ox, oy, scale, mode] = inst.uv;
    let soft = inst.extra[2];
    let offset = (inst.seg[0] as usize).min(segs.len());
    let len = (inst.seg[1] as usize).min(segs.len() - offset);
    let edges = &segs[offset..offset + len];
    // Reserve a full pixel beyond the AA support for floating-point error.
    // Very large or malformed transforms still use the general sampler.
    if !(mode > 0.5 && (0.01..=256.).contains(&scale) && (0.0..=4096.).contains(&soft)
        && math::abs(ox) < 65536. && math::abs(oy) < 65536.
        && area.right() < 65536. && area.bottom() < 65536.
        && edges.iter().flatten().all(|&c| math::abs(c) * scale < 65536.))
    {
        return false;
    }
    let start = area.x as usize;
    let width = (area.right() as usize).saturating_sub(start);
    if width == 0 || len == 0 {
        return true;
    }
    let reach = (math::max(soft, 0.5) + 1.0) / scale;
    let mut temporary = Vec::new();
    let cells = stroke_grid(scratch, &mut temporary, width * 3 + 1);
    let (xs, rows) = cells.split_at_mut(width);
    let (distances, toggles) = rows.split_at_mut(width);
    for (j, x) in xs.iter_mut().enumerate() {
        *x = ((start + j) as f32 + 0.5 - ox) / scale;
    }
    for y in area.y as usize..area.bottom() as usize {
        let py = y as f32 + 0.5;
        let iy = (py - oy) / scale;
        distances.fill(f32::INFINITY);
        toggles.fill(0.);
        for &edge @ [x0, y0, x1, y1] in edges {
            if iy < math::min(y0, y1) - reach || iy > math::max(y0, y1) + reach {
                continue;
            }
            if (y0 > iy) != (y1 > iy) {
                let cross = x0 + (iy - y0) * (x1 - x0) / (y1 - y0);
                let j = xs.partition_point(|&x| x < cross);
                toggles[j] = 1.0 - toggles[j];
            }
            let left = math::min(x0, x1) - reach;
            let right = math::max(x0, x1) + reach;
            let lo = xs.partition_point(|&x| x < left);
            let hi = xs.partition_point(|&x| x <= right);
            for (dist, &x) in distances[lo..hi].iter_mut().zip(&xs[lo..hi]) {
                *dist = math::min(*dist, seg_distance_squared(x, iy, edge));
            }
        }
        let mut inside = false;
        let offset = y * stride + start;
        let line = &mut target[offset..offset + width];
        for j in (0..width).rev() {
            inside ^= toggles[j + 1] == 1.;
            let alpha = if distances[j] == f32::INFINITY {
                if !inside { continue; }
                1.
            } else {
                let d = nearest_path_distance(distances[j]) * scale;
                let sd = if inside { -d } else { d };
                if soft > 0. { math::smoothstep(soft, -soft, sd) } else { coverage(sd) }
            };
            if alpha <= 0. { continue; }
            let px = (start + j) as f32 + 0.5;
            let src = paint_at(inst, px, py).scale(alpha).scale(clip_coverage(inst, px, py));
            if src.a > 0.0005 {
                line[j] = pack(src.over(unpack(line[j])));
            }
        }
    }
    true
}

/// Обводка пути «разбрызгиванием» расстояний (см. `draw_instance`).
///
/// `inst: &Instance` — обводимый путь, `segs: &[[f32; 4]]` — отрезки,
/// `area: Rect` — область внутри поверхности, `target: &mut (impl Destination + ?Sized)` — буфер,
/// `stride: usize` — шаг его строки, `scratch: &mut Vec<f32>` — буфер
/// малых обводок. Возвращает `()`: сначала записывает
/// минимальные расстояния в окрестности каждого отрезка, затем смешивает
/// только затронутые пиксели с учётом отсечения.
/// Пример: открытая полилиния отмечает полосы вокруг отрезков,
/// не обходя все отрезки отдельно для каждого пикселя.
fn draw_stroke_splat(inst: &Instance, segs: &[[f32; 4]], area: Rect, target: &mut (impl Destination + ?Sized), stride: usize, scratch: &mut Vec<f32>) {
    let x0 = area.x as i32;
    let y0 = area.y as i32;
    // Quantize the two endpoints as draw_sampled does. Truncating the
    // extent independently can drop a last row or column on a full
    // draw that reappears when a dirty rectangle moves the origin.
    let w = area.right() as i32 - x0;
    let h = area.bottom() as i32 - y0;
    if w <= 0 || h <= 0 {
        return;
    }
    let (ox, oy, sc) = (inst.uv[0], inst.uv[1], inst.uv[2]);
    let hw = inst.params[3] * sc * 0.5;
    let soft = inst.extra[2];
    let reach = hw + soft + 1.0;
    let mut temporary = Vec::new();
    let dist = stroke_grid(scratch, &mut temporary, (w * h) as usize);
    let start = inst.seg[0] as usize;
    let count = inst.seg[1] as usize;
    for s in &segs[start.min(segs.len())..(start + count).min(segs.len())] {
        let d = [ox + s[0] * sc, oy + s[1] * sc, ox + s[2] * sc, oy + s[3] * sc];
        let bx0 = ((math::min(d[0], d[2]) - reach) as i32 - x0).max(0);
        let bx1 = ((math::max(d[0], d[2]) + reach) as i32 + 1 - x0).min(w);
        let by0 = ((math::min(d[1], d[3]) - reach) as i32 - y0).max(0);
        let by1 = ((math::max(d[1], d[3]) + reach) as i32 + 1 - y0).min(h);
        for y in by0..by1 {
            let py = (y0 + y) as f32 + 0.5;
            let row = (y * w) as usize;
            for x in bx0..bx1 {
                let px = (x0 + x) as f32 + 0.5;
                let dd = seg_distance(px, py, d);
                let cell = &mut dist[row + x as usize];
                if dd < *cell {
                    *cell = dd;
                }
            }
        }
    }
    for y in 0..h {
        let py = (y0 + y) as f32 + 0.5;
        for x in 0..w {
            let d = dist[(y * w + x) as usize];
            if d >= reach {
                continue;
            }
            let px = (x0 + x) as f32 + 0.5;
            let a = if soft > 0.0 { math::smoothstep(hw + soft, hw - soft, d) } else { math::clamp(hw - d + 0.5, 0.0, 1.0) };
            let a = a * clip_coverage(inst, px, py);
            if a <= 0.0005 {
                continue;
            }
            let src = paint_at(inst, px, py).scale(a);
            let i = (y0 + y) as usize * stride + (x0 + x) as usize;
            target[i] = pack(src.over(unpack(target[i])));
        }
    }
}

trait FractZero {
    /// Проверяет, совпадает ли `self: Self` с его округлением вниз.
    /// Возвращает `bool`: `true` даёт право применять целочисленный путь.
    /// Пример для `f32`: `(-2.0_f32).fract_zero()` равно `true`.
    fn fract_zero(self) -> bool;
}

impl FractZero for f32 {
    /// Сравнивает `self: f32` с `floor(self)` без преобразования в целый тип.
    /// Возвращает `bool`. Пример: `0.5_f32.fract_zero()` равно `false`.
    fn fract_zero(self) -> bool {
        math::floor(self) == self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Color;
    use crate::gfx::{GlassStyle, Paint, Painter};
    use crate::geom::Radii;

    #[test]
    fn parallel_bands_match_full_frame_including_blur_text_images_and_padding() {
        extern crate std;
        use crate::{Desktop,FrameInput,apps::AppKind};
        let mut shell=Desktop::new(crate::system::DemoSystem::boxed());
        shell.settings.look.animations=false;
        let mut whole=SoftRenderer::new(891,561);
        let mut plan=SoftRenderer::new(891,561);
        let stride=897;
        let mut pixels=vec![0xff123456;stride*561];
        let mut rows=pixels.clone();
        for step in 0..7 {
            if step==1 {shell.open(AppKind::Settings,Some("appearance"));}
            if step==2 || step==4 {shell.toggle_launcher();}
            if step==5 {shell.settings.look.noise=false;}
            let at=crate::geom::Vec2::new((190+step*42) as f32,355.);
            shell.frame(&FrameInput{width:891,height:561,scale:1.25,time:1.+step as f64,mouse:Some(at),..Default::default()});
            let p=&shell.ui.p;
            let frame=p.frame();
            let atlas=&p.fonts.atlas;
            let expected=whole.render(frame,atlas,&mut pixels,stride);
            let damage=plan.plan(frame,atlas,|_|{});
            assert_eq!(expected,damage);
            let band=[91,133,48,83,419,79,119][step];
            let shared=&plan;
            let dirty=&damage;
            std::thread::scope(|scope|{
                for (i,span) in rows.chunks_mut(stride*band).enumerate() {
                    scope.spawn(move ||shared.compose_rows(frame,atlas,dirty,i*band,span,stride,&mut RasterScratch::default()));
                }
            });
            let mismatch=pixels.iter().zip(&rows).position(|(a,b)|a!=b);
            assert_eq!(mismatch.map(|i|(i%stride,i/stride,pixels[i],rows[i])),None,"step {step}");
            assert!(rows.chunks_exact(stride).all(|r|r[891..].iter().all(|p|*p==0xff123456)));
        }
    }

    #[test]
    fn same_settings_primitives_cover_partial_regions_like_full_draw() {
        use crate::input::FrameInput;
        use crate::{apps::AppKind, shell::Desktop};
        let mut desktop = Desktop::new(crate::system::DemoSystem::boxed());
        desktop.settings.look.animations = false;
        desktop.open(AppKind::Settings, Some("appearance"));
        desktop.frame(&FrameInput {
            time: 1.5, width: 1920, height: 1080, scale: 1.0, ..Default::default()
        });
        let w = 1920usize;
        let h = 1080usize;
        let whole = Rect::new(0.0, 0.0, w as f32, h as f32);
        let frame = desktop.ui.p.frame();
        let atlas = &desktop.ui.p.fonts.atlas;
        let backdrop = |x: f32, y: f32| {
            Px::premul([(x % 13.0) / 13.0, (y % 19.0) / 19.0, 0.5, 1.0])
        };
        let seed = vec![0xff34_5678; w * h];
        let mut full = seed.clone();
        let mut cropped = seed;
        let mut stroke = Vec::new();
        let mut samples = 0usize;
        for (index, inst) in frame.instances.iter().enumerate() {
            let bounds = inst_bounds(inst).intersect(&whole);
            if bounds.is_empty() {
                continue;
            }
            // Integer edges like the renderer's damage output; these slices
            // cross dock and panel edges without changing the primitive.
            for damage in [
                Rect::new(1026.0, 1016.0, 78.0, 28.0),
                Rect::new(882.0, 980.0, 360.0, 58.0),
                Rect::new(580.0, 245.0, 308.0, 175.0),
            ] {
                let cut = bounds.intersect(&damage);
                if cut.is_empty() { continue; }
                full.fill(0xff34_5678);
                cropped.fill(0xff34_5678);
                draw_instance(inst, &frame.segments, atlas, bounds, &mut full, w, &backdrop, &mut stroke);
                draw_instance(inst, &frame.segments, atlas, cut, &mut cropped, w, &backdrop, &mut stroke);
                let x = damage.x as usize..damage.right() as usize;
                for y in damage.y as usize..damage.bottom() as usize {
                    let strip = y * w + x.start..y * w + x.end;
                    if let Some(at) = full[strip.clone()].iter().zip(&cropped[strip]).position(|(a, b)| a != b) {
                        panic!("instance {index} kind={} differs at ({}, {y}); bounds={bounds:?}, damage={damage:?}, cut={cut:?}", inst.params[0], x.start + at);
                    }
                }
                samples += 1;
            }
        }
        assert!(samples >= 20, "Settings fixture must exercise several real primitives");
    }

    #[test]
    fn prepared_cache_skips_rebuild_and_presents_full_frame() {
        let mut painter = Painter::new();
        painter.begin_frame(16, 16, 1.0, Color::BLACK);
        painter.begin_cached(17);
        painter.rect(painter.screen, 0.0, Paint::Solid(Color::WHITE));
        painter.end_cached();
        painter.end_frame();
        let mut r = SoftRenderer::prepare_background(painter.frame(), &painter.fonts.atlas).unwrap();
        assert_eq!(r.background_key(),17);
        let mut out = [0;256];
        let damage = r.render_with_cache_observer(painter.frame(), &painter.fonts.atlas, &mut out,16, |_| panic!());
        assert_eq!(damage.len(),1);
        assert_eq!(out[128+8],0xffffffff);
    }

    #[test]
    fn static_cache_observer_reports_only_rebuilds_without_changing_pixels() {
        let mut painter = Painter::new();
        let mut plain = SoftRenderer::new(16, 16);
        let mut observed = SoftRenderer::new(16, 16);
        let mut plain_pixels = [0; 256];
        let mut observed_pixels = [0; 256];
        let mut events = Vec::new();
        for key in [1, 1, 2, 2] {
            painter.begin_frame(16, 16, 1.0, Color::BLACK);
            painter.begin_cached(key);
            painter.rect(painter.screen, 0.0, Paint::Solid(Color::WHITE));
            painter.end_cached();
            painter.end_frame();
            let frame = painter.frame();
            let atlas = &painter.fonts.atlas;
            assert_eq!(
                plain.render(frame, atlas, &mut plain_pixels, 16),
                observed.render_with_cache_observer(frame, atlas, &mut observed_pixels, 16, |key| events.push(key)),
            );
            assert_eq!(plain_pixels, observed_pixels);
        }
        assert_eq!(events, [1, 2]);
    }

    #[test]
    fn large_solid_lookup_matches_the_old_path_and_keeps_stride_padding() {
        let area = Rect::new(3.0, 1.0, 128.0, 80.0);
        let stride = 137;
        for tint in [
            [0.0, 0.0, 0.0, 0.48], [0.18, 0.42, 1.0, 0.63],
            [0.64, 0.2, 0.37, 0.13], [1.0, 1.0, 1.0, 0.999],
            [1.0, 0.89, 0.0, 0.001],
        ] {
            let mut got = (0..stride*83).map(|i| (i as u32).wrapping_mul(0x6d2b_79f5))
                .collect::<Vec<_>>();
            let mut expected = got.clone();
            let src = Px::premul(tint);
            for y in 1..81 {
                for pixel in &mut expected[y*stride+3..y*stride+131] {
                    *pixel = pack(src.over(unpack(*pixel)));
                }
            }
            blend_solid_rows(src, area, &mut got, stride);
            assert_eq!(got, expected, "{tint:?}");
        }
    }

    #[test]
    fn stroke_grid_clears_old_cells_and_does_not_retain_large_storage() {
        let mut scratch = Vec::new();
        let mut large = Vec::new();
        stroke_grid(&mut scratch, &mut large, 96).fill(0.125);
        let ptr = scratch.as_ptr();
        assert_eq!(stroke_grid(&mut scratch, &mut large, 6), &[f32::MAX; 6]);
        assert_eq!(scratch.as_ptr(), ptr);
        assert_eq!(stroke_grid(&mut scratch, &mut large, 96), &[f32::MAX; 96]);
        assert_eq!(stroke_grid(&mut scratch, &mut large, STROKE_SCRATCH_LIMIT + 1).len(),
            STROKE_SCRATCH_LIMIT + 1);
        assert_eq!(scratch.len(), 96);
        assert_eq!(scratch.as_ptr(), ptr);
    }

    #[test]
    fn wallpaper_rebuild_refreshes_color_and_reuses_output_buffers() {
        let p = crate::gfx::Painter::new();
        let mut renderer = SoftRenderer::new(40, 20);
        let mut frame = Frame { width: 40, height: 20, clear: [0.25, 0.5, 0.75, 1.0], ..Default::default() };
        renderer.build_cache(&frame, &p.fonts.atlas, 0, 0);
        let (bg_ptr, blur_ptr) = (renderer.cache.as_ptr(), renderer.blur.as_ptr());
        frame.clear = [1.0, 0.0, 0.0, 1.0];
        renderer.build_cache(&frame, &p.fonts.atlas, 0, 0);
        assert_eq!(renderer.cache.as_ptr(), bg_ptr);
        assert_eq!(renderer.blur.as_ptr(), blur_ptr);
        assert!(renderer.cache.iter().chain(&renderer.blur).all(|&pixel| pixel == 0xffff_0000));
    }

    #[test]
    fn synchronous_and_worker_wallpapers_mix_once_and_invalidate_their_lenses() {
        use crate::{Color, gfx::{Painter, Paint}};
        for worker in [false,true] {
            let mut painter = Painter::new();
            let mut renderer = SoftRenderer::new(24,16);
            renderer.seed_static_cache(7, vec![0xff0000ff; 24*16]);
            let mut pixels = vec![0;24*16];
            for (step,expected) in [(Some(0),0xff0000ff),(Some(128),0xff800080),(None,0xffff0000)] {
                painter.begin_frame(24,16,1.,Color::BLACK);
                painter.background_motion(false, step);
                painter.begin_cached(8);
                painter.rect(painter.screen,0., Paint::Solid(Color::rgb_hex(0xff0000)));
                painter.end_cached();
                painter.end_frame();
                if step == Some(0) && worker {
                    let prepared = SoftRenderer::prepare_background(painter.frame(), &painter.fonts.atlas).unwrap();
                    renderer.accept_background(prepared, painter.frame());
                }
                let damage=renderer.render(painter.frame(), &painter.fonts.atlas, &mut pixels, 24);
                assert!(!damage.is_empty());
                assert_eq!(renderer.cache_key,8);
                assert!(pixels.iter().chain(&renderer.blur).all(|pixel| *pixel==expected),"{step:?}: {:x}",pixels[0]);
                assert!(renderer.render(painter.frame(), &painter.fonts.atlas, &mut pixels, 24).is_empty());
            }
            // A fresh desktop may not reuse an earlier user's background.
            painter.begin_frame(24,16,1.,Color::BLACK);
            painter.background_motion(true,Some(0));
            painter.begin_cached(9);
            painter.rect(painter.screen,0.,Paint::Solid(Color::WHITE));
            painter.end_cached();
            painter.end_frame();
            renderer.render(painter.frame(), &painter.fonts.atlas, &mut pixels,24);
            assert!(pixels.iter().chain(&renderer.blur).all(|&pixel| pixel==0xffffffff));
        }
    }

    #[test]
    fn seeded_wallpaper_is_replaced_when_the_scene_key_changes() {
        let mut painter = crate::gfx::Painter::new();
        let mut renderer = SoftRenderer::new(16, 16);
        renderer.seed_static_cache(1, vec![0xff0000ff; 256]);
        let mut output = vec![0; 256];
        for (key, expected) in [(1, 0xff0000ff), (2, 0xffff0000)] {
            painter.begin_frame(16, 16, 1.0, crate::Color::BLACK);
            painter.begin_cached(key);
            painter.rect(painter.screen, 0.0, crate::gfx::Paint::Solid(crate::Color::rgb_hex(0xff0000)));
            painter.end_cached();
            painter.end_frame();
            renderer.render(painter.frame(), &painter.fonts.atlas, &mut output, 16);
            assert!(output.iter().chain(&renderer.blur).all(|pixel| *pixel == expected));
        }
    }

    #[test]
    fn wallpaper_preview_follows_draw_order_and_updates_identical_bounds() {
        use crate::{Color, gfx::{Painter, Paint}, shell::{Wallpaper, wallpaper::PreviewCache}};
        let mut p = Painter::new();
        let mut cache = PreviewCache::default();
        let mut soft = SoftRenderer::new(80, 64);
        let mut pixels = alloc::vec![0; 80 * 64];
        let mut original = 0;
        for (round, wallpaper) in [Wallpaper::Alpine, Wallpaper::Rainforest, Wallpaper::Rainforest].into_iter().enumerate() {
            p.begin_frame(80, 64, 1.0, Color::BLACK);
            p.wallpaper_preview(Rect::new(6.0, 6.0, 64.0, 42.0), 10.0, Color::BLACK, wallpaper, &mut cache);
            p.rect(Rect::new(34.0, 8.0, 12.0, 12.0), 0.0, Paint::Solid(Color::WHITE));
            p.end_frame();
            assert_eq!(p.frame().previews.len(), 1);
            let damage = soft.render(p.frame(), &p.fonts.atlas, &mut pixels, 80);
            assert_eq!(pixels[6 * 80 + 6], 0xff00_0000, "rounded corner is clear");
            assert_eq!(pixels[12 * 80 + 40], 0xffff_ffff, "later rectangle stays above photo");
            if round == 0 { original = pixels[31 * 80 + 38]; }
            if round > 0 { assert_ne!(pixels[31 * 80 + 38], original); }
            assert_eq!(damage.is_empty(), round == 2);
        }

        p.begin_frame(80, 64, 1.0, Color::BLACK);
        p.push_opacity(0.5);
        p.wallpaper_preview(Rect::new(6.0, 6.0, 64.0, 42.0), 10.0, Color::WHITE, Wallpaper::Alpine, &mut cache);
        p.pop_opacity();
        p.end_frame();
        assert_eq!(p.frame().previews.len(),1);
        assert_eq!(p.frame().instances.len(), 1, "one fallback for vector backends");
        assert!(!soft.render(p.frame(), &p.fonts.atlas, &mut pixels, 80).is_empty());
        let faded = pixels[31 * 80 + 38];
        for shift in [0,8,16] {
            assert_eq!((faded >> shift) & 255, (((original >> shift)&255)+1)/2);
        }
        assert_eq!(faded >> 24,255);

        // Moving across a scroll edge does not change the source crop or
        // replace the visible part of the image with its fallback color.
        p.begin_frame(80,64,1.,Color::BLACK);
        p.push_clip(Rect::new(0.,0.,80.,64.),8.);
        p.push_clip(Rect::new(10.,12.,60.,24.),0.);
        p.wallpaper_preview(Rect::new(6.,6.,64.,42.),10.,Color::WHITE,Wallpaper::Alpine,&mut cache);
        p.pop_clip();
        p.pop_clip();
        p.end_frame();
        assert_eq!(p.frame().previews.len(),1);
        assert!(!soft.render(p.frame(),&p.fonts.atlas,&mut pixels,80).is_empty());
        assert_eq!(pixels[31*80+38],original);
        for (i,&pixel) in pixels.iter().enumerate() {
            if !(12..36).contains(&(i/80)) || !(10..70).contains(&(i%80)) {
                assert_eq!(pixel,0xff00_0000);
            }
        }
    }

    #[test]
    fn hidpi_photo_crossing_two_rounded_window_corners_survives_damage_clips() {
        use crate::shell::{Wallpaper, wallpaper::PreviewCache};
        let mut p=Painter::new();
        p.begin_frame(800,600,2., Color::BLACK);
        p.push_clip(Rect::new(12.,80.,286.,60.),20.);
        p.wallpaper_preview(Rect::new(0.,55.,320.,130.),12.,Color::WHITE,Wallpaper::TideDay,&mut PreviewCache::default());
        p.pop_clip();
        p.end_frame();
        let f=p.frame();
        assert_eq!(f.previews.len(),1);
        let mut s=SoftRenderer::new(800,600);
        let mut full=vec![0u32;800*600];
        let damage=s.render(f,&p.fonts.atlas,&mut full,800);
        for (x,y) in [(24,160),(595,160),(24,279),(595,279),(24,280)] {
            assert_eq!(full[x+y*800],0xff000000);
        }
        let center=full[250+212*800];
        assert_ne!(center,0xff000000);
        assert_ne!(center,0xffffffff);
        let mut tiled=vec![0;800*600];
        for (i,rows) in tiled.chunks_mut(800*43).enumerate() {
            s.compose_rows(f,&p.fonts.atlas,&damage,i*43,rows,800,&mut RasterScratch::default());
        }
        assert!(tiled==full);
    }

    #[test]
    fn fill_scanlines_match_reference_with_crossings_holes_and_partial_damage() {
        let p = Painter::new();
        let bg = |_, _| Px::default();
        let segs = [
            [44., 11., 22., 0.],
            [-4., 0., 28., 20.], [28., 20., 28., 0.], [28., 0., -4., 20.], [-4., 20., -4., 0.],
            [2.5, 1., 18., 1.], [18., 1., 18., 9.25], [18., 9.25, 2.5, 1.], [24., 6., 24., 6.],
        ];
        let mut scratch = Vec::new();
        for (ox, oy, sc) in [(-1.5, 0.5, 1.), (12.56, 4.2, 0.39), (-11.9, -14.37, 2.8), (2., 1., 1.25)] {
            for soft in [0., 0.15, 0.5, 1.8, 5.67] {
                for count in [1., 4., 8.] {
                    let inst = Instance {
                        params: [Kind::Path as u32 as f32, 0., 0., 0.],
                        grad0: [1., -1., 2., 0.6],
                        grad1: [24., 33., 1., 0.],
                        color0: [0.7, 0.8, 0.05, 1.],
                        color1: [0.8, 0.3, 0.8, 0.1],
                        color2: [0.08, 0.3, 0.8, 0.7],
                        seg: [1., count, 0., 0.],
                        clip: [1.25, 2.1, 39.7, 30.],
                        extra: [6.9, 0., soft, 0.],
                        uv: [ox, oy, sc, 1.],
                        ..Instance::default()
                    };
                    for area in [Rect::new(0., 0., 42., 32.), Rect::new(9., 5., 10., 11.)] {
                        let mut got = vec![0xff53170d; 48 * 32];
                        let mut want = got.clone();
                        assert!(draw_fill_rows(&inst, &segs, area, &mut got, 48, &mut scratch));
                        draw_sampled(&inst, &segs, &p.fonts.atlas, area, &mut want, 48, &bg);
                        assert_eq!(got, want);
                    }
                }
            }
        }
    }

    #[test]
    fn path_hash_includes_segments_after_the_eighth() {
        let mut inst = Instance::default();
        inst.params[0] = Kind::Path as u32 as f32;
        inst.seg = [0.0, 9.0, 0.0, 0.0];
        let mut a = [[0.0; 4]; 9];
        a[8] = [1.0, 2.0, 3.0, 4.0];
        let mut b = a;
        b[8] = [1.0, 2.0, 3.0, 5.0];
        assert_ne!(inst_hash(&inst, &a), inst_hash(&inst, &b));
    }

    #[test]
    fn rect_core_matches_generic_for_clipped_bordered_flat_and_gradient_layers() {
        let p = Painter::new();
        let atlas = &p.fonts.atlas;
        let stride = 97;
        let area = Rect::new(3.0, 2.0, 87.0, 64.0);
        let original: Vec<u32> = (0..stride * 71)
            .map(|i| 0x1200_0000 | ((i as u32).wrapping_mul(0x2371b51a) & 0xffffff))
            .collect();
        for rect in [[0.25, 1.75, 94.5, 69.75], [-20.0, -7.25, 111.75, 71.25]] {
            for radii in [[0.0; 4], [3.25, 6.5, 1.5, 5.75], [8.0; 4]] {
                for (clip_r, border_w) in [(0.0, 0.0), (0.0, 3.25), (5.75, 0.0), (5.75, 2.5)] {
                    for gradient in [0.0, 1.0, 2.0] {
                        for alpha in [0.0005, 0.2, 1.0] {
                            let inst = Instance {
                                rect, radii,
                                clip: [7.25, 5.75, 88.75, 60.25],
                                extra: [clip_r, 0.0, 0.0, 0.0],
                                params: [Kind::Rect as u32 as f32, border_w, 0.0, 0.0],
                                grad0: [gradient, 4.25, 11.75, 0.4],
                                grad1: [89.75, 61.25, 0.95, 0.0],
                                color0: [0.19, 0.43, 0.71, alpha],
                                color1: [0.0, 0.1, 0.8, alpha * 0.65],
                                color2: [0.7, 0.45, 0.2, alpha],
                                border: [0.77, 0.33, 0.95, 0.37],
                                ..Default::default()
                            };
                            let core = flat_rect_core(&inst, area).expect("candidate uses core");
                            assert!(core.w * core.h >= 600.0);
                            let mut want = original.clone();
                            let mut have = original.clone();
                            let bg = |_, _| Px::default();
                            draw_sampled(&inst, &[], atlas, area, &mut want, stride, &bg);
                            draw_instance(&inst, &[], atlas, area, &mut have, stride, &bg, &mut Vec::new());
                            assert_eq!(want, have, "{rect:?} {radii:?} {clip_r} {border_w} {gradient} {alpha}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn glass_and_noise_core_preserve_fractional_rounded_edges_and_pixels() {
        let p = Painter::new();
        let atlas = &p.fonts.atlas;
        let stride = 97;
        let area = Rect::new(3.0, 2.0, 87.0, 64.0);
        let prior: Vec<u32> = (0..stride * 71)
            .map(|i| 0xff00_0000 | ((i as u32).wrapping_mul(0x2371b51a) & 0xffffff))
            .collect();
        let blur: Vec<u32> = (0u32..24*18)
            .map(|i| 0xff00_0000 | (i.wrapping_mul(0x6d7535db) & 0xffffff)).collect();
        let bg = |x,y| sample_blur(&blur, 24, 18, x, y);
        for kind in [Kind::Backdrop, Kind::Noise] {
            for shape in [[0.25, 1.75, 94.5, 69.75], [-20.0, -7.25, 111.75, 71.25]] {
                for radii in [[0.0; 4], [3.25, 6.5, 1.5, 5.75], [8.0; 4]] {
                    for clip_r in [0.0, 5.75] {
                        for alpha in [0.0, 0.21, 0.92, 1.0] {
                            for sat in [0.0, 1.0, 1.6] {
                                let inst = Instance {
                                    rect: shape, radii,
                                    clip: [7.25, 5.75, 88.75, 60.25],
                                    extra: [clip_r, sat, 0.0, 0.0],
                                    params: [kind as u32 as f32, 0.0, alpha, 0.0],
                                    color0: [0.0, 0.0, 0.0, alpha],
                                    ..Default::default()
                                };
                                let core = rounded_coverage_core(&inst, area, 0.0).expect("exercises core");
                                assert!(core.w * core.h >= 600.0);
                                let mut want = prior.clone();
                                let mut have = prior.clone();
                                draw_sampled(&inst, &[], atlas, area, &mut want, stride, &bg);
                                draw_instance(&inst, &[], atlas, area, &mut have, stride, &bg, &mut Vec::new());
                                assert_eq!(want, have, "{kind:?} {shape:?} {radii:?} {clip_r} {alpha} {sat}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn highlight_clear_core_matches_generic_packed_pixels() {
        let width = 287;
        let height = 211;
        let area = Rect::new(3.0, 6.0, 277.0, 197.0);
        let atlas = &Painter::new().fonts.atlas;
        let bg = |_, _| Px::default();
        let seed: Vec<_> = (0..width * height).map(|i|
            (i as u32).wrapping_mul(0xc736_a99b) & 0x00ff_ffff
        ).collect();
        for rect in [[9.25, 12.5, 256.4, 175.75], [-7.75, -30.125, 210.5, 225.0]] {
            for radii in [[0.0; 4], [19.2, 30.5, 7.0, 16.0], [115.0; 4]] {
                for shift in [0.25, 1.5, 4.0, 111.0, 700.0] {
                    for clip_radius in [0.0, 9.75] {
                        let mut inst = Instance {
                            params: [Kind::Rect as u32 as f32, 0.0, 0.0, 0.0],
                            rect, radii,
                            clip: [5.12, 8.6, 272.0, 194.0],
                            color0: [0.83, 0.61, 0.2, 0.54],
                            ..Default::default()
                        };
                        inst.extra[0] = clip_radius;
                        inst.extra[3] = shift;
                        if shift <= 4.0 && radii[0] < 30.0 {
                            assert!(highlight_clear_core(&inst, area).is_some());
                        }
                        let mut want = seed.clone();
                        let mut got = seed.clone();
                        draw_sampled(&inst, &[], atlas, area, &mut want, width, &bg);
                        draw_instance(&inst, &[], atlas, area, &mut got, width, &bg, &mut Vec::new());
                        assert_eq!(want, got, "{rect:?} {radii:?} {shift} {clip_radius}");
                    }
                }
            }
        }
        let mut inst = Instance::default();
        inst.rect = [5.0, 5.0, 200.0, 150.0];
        inst.clip = [0.0, 0.0, 200.0, 150.0];
        for shift in [0.0, -1.0, f32::INFINITY, f32::NAN] {
            inst.extra[3] = shift;
            assert!(highlight_clear_core(&inst, area).is_none());
        }
        inst.extra[3] = 1.0;
        inst.color0[0] = f32::NAN;
        assert!(highlight_clear_core(&inst, area).is_none());
    }

    #[test]
    fn rect_core_rejects_small_malformed_or_highlight_shapes() {
        let area = Rect::new(0.0, 0.0, 60.0, 50.0);
        let mut inst = Instance {
            rect: [0.25, 0.0, 60.0, 50.0],
            clip: [0.0, 0.0, 60.0, 50.0],
            ..Default::default()
        };
        assert!(flat_rect_core(&inst, area).is_some());
        inst.extra[3] = 1.0;
        assert!(flat_rect_core(&inst, area).is_none());
        inst.extra[3] = 0.0;
        inst.radii[0] = f32::NAN;
        assert!(flat_rect_core(&inst, area).is_none());
        inst.radii[0] = 40.0;
        assert!(flat_rect_core(&inst, area).is_none());
        inst.radii[0] = 0.0;
        inst.rect[0] = 1e12;
        assert!(flat_rect_core(&inst, area).is_none());
    }

    #[test]
    fn wide_flat_shadow_bands_match_per_pixel_shader_even_with_clips() {
        let mut painter=Painter::new();
        for (origin,offset,sigma,rad) in [(20.25,1.6,9.,21.),(60.,-10.,2.,66.),(-114.7,5.4,0.8,4.)] {
            painter.begin_frame(642,118,1.,Color::BLACK);
            painter.push_clip(Rect::new(11.8,4.3,595.25,103.9),10.);
            painter.shadow(Rect::new(origin,27.3,590.,62.1),rad,crate::gfx::Shadow::new(-3.2,offset,sigma*2.,-2.1,Color::hex(0x214694c7)));
            painter.pop_clip();
            painter.end_frame();
            let instance=&painter.frame().instances[0];
            for area in [Rect::new(0.,0.,642.,118.),Rect::new(167.,10.,293.,90.)] {
                let mut sample=(0..644*118).map(|i|0xff000000 | ((i*113)&0x00ffffff)).collect::<Vec<u32>>();
                let mut fast=sample.clone();
                draw_sampled(instance,&[],&painter.fonts.atlas,area,&mut sample,644,&|_,_|Px::default());
                draw_shadow_rows(instance,area,&mut fast,644);
                assert_eq!(fast.iter().zip(sample).position(|(a,b)|*a!=b),None);
            }
        }
    }

    #[test]
    fn clipped_shadow_matches_previous_sample_math() {
        let mut p = Painter::new();
        let area = Rect::new(0.0, 0.0, 92.0, 72.0);
        p.begin_frame(92, 72, 1.0, Color::BLACK);
        p.shadow(
            Rect::new(16.5, 13.25, 50.0, 31.0),
            Radii::all(8.0),
            crate::gfx::Shadow { dx: 1.0, dy: 3.0, blur: 8.0, spread: 2.0, color: Color::BLACK },
        );
        p.end_frame();
        let atlas = &p.fonts.atlas;
        let frame = p.frame();
        let original = frame.instances.iter().find(|i| i.params[0] == Kind::Shadow as u32 as f32).unwrap();
        for unmasked in [false, true] {
            let mut inst = *original;
            if unmasked {
                inst.grad0 = [0.0; 4];
            }
            let corner = inst.radii.iter().copied().fold(0.0, math::max);
            let mut visible = 0;
            let mut hidden = 0;
            for y in 0..area.h as u32 {
                for x in 0..area.w as u32 {
                    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                    let density = shadow_density(px, py, inst.uv, corner, math::max(inst.params[3], 0.5));
                    let mask = if inst.grad0[2] > 0.0 { 1.0 - coverage(sd_round_rect(px, py, inst.grad0, inst.grad1)) } else { 1.0 };
                    let previous = Px::premul(inst.color0).scale(density * mask);
                    let now = shade(&inst, &frame.segments, atlas, px, py, &|_, _| Px::default());
                    assert_eq!(pack(now), pack(previous), "{unmasked} ({x}, {y})");
                    if mask == 0.0 { hidden += 1; }
                    if previous.a > 0.002 { visible += 1; }
                }
            }
            assert!(visible > 0);
            assert_eq!(hidden == 0, unmasked);
        }
    }

    #[test]
    fn equal_shadow_extents_reuse_only_bit_identical_horizontal_terms() {
        let shape = [140.25, 70.75, 800.0, 720.0];
        let corner = 28.0;
        let sigma = 10.0;
        let mut paths = [0; 2];
        for y in 41..821 {
            let py = y as f32 + 0.5;
            let row = ShadowRow::new(py, shape, corner, sigma);
            paths[usize::from(row.uniform_extent)] += 1;
            for px in [110.5, 139.5, 140.5, 165.5, 900.5, 940.5, 970.5] {
                let want = shadow_density(px, py, shape, corner, sigma);
                assert_eq!(row.sample(px).to_bits(), want.to_bits(), "({px}, {py})");
            }
        }
        assert!(paths[0] > 0 && paths[1] > 0, "{paths:?}");
    }

    #[test]
    fn shadow_exclusion_core_only_skips_zero_mask_pixels() {
        let screen = Rect::new(0.0, 0.0, 192.0, 128.0);
        let mut inst = Instance {
            grad0: [5.25, 4.75, 135.5, 90.25],
            grad1: [0.0, 10.5, 7.0, 16.75],
            clip: [16.5, 3.25, 189.0, 117.75],
            extra: [8.5, 0.0, 0.0, 0.0],
            ..Instance::default()
        };
        let area = shadow_exclusion_core(&inst, screen).expect("nonempty rounded interior");
        assert!(area.w * area.h >= 4096.0);
        for y in area.y as usize..area.bottom() as usize {
            for x in area.x as usize..area.right() as usize {
                let cov = coverage(sd_round_rect(x as f32 + 0.5, y as f32 + 0.5,
                    inst.grad0, inst.grad1));
                assert_eq!(cov.to_bits(), 1.0f32.to_bits());
            }
        }
        inst.grad1[3] = f32::NAN;
        assert!(shadow_exclusion_core(&inst, screen).is_none());
        inst.grad1[3] = -1.0;
        assert!(shadow_exclusion_core(&inst, screen).is_none());
        inst.grad0[2] = 0.0;
        assert!(shadow_exclusion_core(&inst, screen).is_none());
    }

    #[test]
    fn shadow_rows_match_generic_clipped_blending_and_density_bits() {
        for shape in [
            [2.75, 1.5, 13.0, 11.0],
            [-3.25, 7.75, 31.0, 22.0],
            [14.5, -4.0, 7.5, 3.0],
        ] {
            for corner in [0.0, 2.25, 12.0] {
                for sigma in [0.5, 1.25, 8.0, 20.0] {
                    let mut inst = Instance::default();
                    inst.params = [Kind::Shadow as u32 as f32, 0.0, 0.0, sigma];
                    inst.uv = shape;
                    inst.radii = [corner; 4];
                    inst.color0 = [0.11, 0.37, 0.08, 0.6];
                    inst.clip = [3.25, 2.75, 29.0, 17.5];
                    for mask in [[0.0; 4], [7.5, 3.75, 19.0, 13.0]] {
                        inst.grad0 = mask;
                        inst.grad1 = [2.5, 4.0, 3.0, 1.0];
                        let stride = 37;
                        let x0 = 2;
                        let x1 = 32;
                        let y0 = 1;
                        let y1 = 23;
                        let rect = Rect::new(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32);
                        let atlas = &Painter::new().fonts.atlas;
                        let mut want: Vec<u32> = (0..stride * 25).map(|i| 0xff00_0000 | ((i as u32).wrapping_mul(0x2371b51a) & 0xffffff)).collect();
                        let mut have = want.clone();
                        for y in y0..y1 {
                            let py = y as f32 + 0.5;
                            let row = ShadowRow::new(py, shape, corner, sigma);
                            for x in x0..x1 {
                                let px = x as f32 + 0.5;
                                assert_eq!(row.sample(px).to_bits(), shadow_density(px, py, shape, corner, sigma).to_bits());
                                let src = shade(&inst, &[], atlas, px, py, &|_, _| Px::default()).scale(clip_coverage(&inst, px, py));
                                if src.a > 0.0005 {
                                    want[y * stride + x] = pack(src.over(unpack(want[y * stride + x])));
                                }
                            }
                        }
                        draw_shadow_rows(&inst, rect, &mut have, stride);
                        assert_eq!(have, want);
                    }
                }
            }
        }
    }

    #[test]
    fn rounded_corner_is_antialiased() {
        let mut p = Painter::new();
        p.begin_frame(32, 32, 1.0, Color::BLACK);
        p.rect(Rect::new(0.0, 0.0, 32.0, 32.0), Radii::all(12.0), Paint::Solid(Color::WHITE));
        p.end_frame();
        let mut sr = SoftRenderer::new(32, 32);
        let mut buf = vec![0u32; 32 * 32];
        sr.render(p.frame(), &p.fonts.atlas, &mut buf, 32);
        assert_eq!(buf[0] & 0xffffff, 0x000000, "угол снаружи скругления");
        assert_eq!(buf[16 * 32 + 16], 0xffffffff, "центр залит");
    }

    #[test]
    fn sdf_matches_reference_on_straight_edges_and_corners() {
        let rect = [0.0, 0.0, 16.0, 12.0];
        let radii = [1.0, 3.0, 4.0, 5.0];
        for yi in -8..32 {
            for xi in -8..40 {
                let x = xi as f32 * 0.5;
                let y = yi as f32 * 0.5;
                let dx = x - 8.0;
                let dy = y - 6.0;
                let rad = radii[match (dx > 0.0, dy < 0.0) {
                    (true, true) => 1,
                    (true, false) => 2,
                    (false, true) => 0,
                    (false, false) => 3,
                }];
                let qx = math::abs(dx) - 8.0 + rad;
                let qy = math::abs(dy) - 6.0 + rad;
                let a = math::max(qx, 0.0);
                let b = math::max(qy, 0.0);
                let old = math::sqrt(a * a + b * b) + math::min(math::max(qx, qy), 0.0) - rad;
                assert!((sd_round_rect(x, y, rect, radii) - old).abs() <= 1e-6);
            }
        }
    }

    #[test]
    fn sliding_blur_matches_clamped_reference() {
        for (w, h, r) in [(1, 1, 4), (1, 7, 2), (11, 3, 0), (11, 3, 4), (17, 9, 2)] {
            let input: Vec<[f32; 3]> = (0..w * h)
                .map(|i| {
                    let v = (i * 13 % 19) as f32 / 18.0;
                    [v, 1.0 - v, v * 0.5]
                })
                .collect();
            let mut output = input.clone();
            let mut horizontal = vec![[0.0; 3]; w * h];
            let mut sums = vec![[0.0; 3]; w];
            box_blur(&mut output, &mut horizontal, &mut sums, w, h, r);
            for (i, out) in output.iter().enumerate() {
                let (x, y) = (i % w, i / w);
                let mut expected = [0.0; 3];
                for yy in 0..=2*r {
                    let sy = (y + yy).saturating_sub(r).min(h - 1);
                    for xx in 0..=2*r {
                        let sx = (x + xx).saturating_sub(r).min(w - 1);
                        let px = input[sy * w + sx];
                        for c in 0..3 { expected[c] += px[c]; }
                    }
                }
                let n = ((2*r+1)*(2*r+1)) as f32;
                for c in 0..3 { assert!((out[c] - expected[c]/n).abs() < 2e-6); }
            }
        }
    }

    #[test]
    fn flat_tint_fast_path_matches_reference_and_fractional_edges() {
        let painter = Painter::new();
        let background = 0xff62_7792;
        let none = |_: f32, _: f32| Px::default();
        for width in [4.0, 3.75] {
            let mut inst = Instance::default();
            inst.params[0] = Kind::Rect as u32 as f32;
            inst.rect = [0.0, 0.0, width, 2.0];
            inst.clip = [0.0, 0.0, 4.0, 2.0];
            inst.color0 = [0.1, 0.15, 0.21, 0.56];
            let mut output = vec![background; 8];
            draw_instance(&inst, &[], &painter.fonts.atlas, Rect::new(0.0, 0.0, 4.0, 2.0),
                          &mut output, 4, &none, &mut Vec::new());
            for (i, pixel) in output.into_iter().enumerate() {
                let (x, y) = ((i % 4) as f32 + 0.5, (i / 4) as f32 + 0.5);
                let expected = shade(&inst, &[], &painter.fonts.atlas, x, y, &none);
                assert_eq!(pixel, pack(expected.over(unpack(background))));
            }
        }
    }

    /// Compare accelerated pixels with scalar material and edge replay
    /// over multiple damage spans and wallpaper changes in the same cache.
    #[test]
    fn accelerated_backdrop_core_preserves_edges_and_exact_pixels() {
        let painter = Painter::new();
        let stride = 93;
        let initial: Vec<u32> = (0..stride * 74).map(|i| 0xff00_0000 | ((i as u32).wrapping_mul(29873) & 0xffffff)).collect();
        let mut scratch = BackdropRows::default();
        for (w,h) in [(1u32,1u32),(1,13),(21,1),(22,18)] {
            for seed in [19u32,4411] {
                let blur: Vec<_> = (0..w*h).map(|i| i.wrapping_mul(99831).wrapping_add(seed) & 0xffffff).collect();
                for (rect,radii,clip,r) in [
                    ([0.0,0.0,93.0,74.0], [0.0;4], [0.0,0.0,93.0,74.0], 0.0),
                    ([2.25,1.75,88.0,69.0], [1.25,5.25,3.75,9.0], [1.25,1.5,90.25,70.5], 2.5),
                ] {
                    for alpha in [0.0,0.0004,0.4,1.0] {
                        let mut inst=Instance::default();
                        inst.params[0]=Kind::Backdrop as u32 as f32;
                        inst.rect=rect;
                        inst.radii=radii;
                        inst.clip=clip;
                        inst.extra[0]=r;
                        inst.extra[1]=1.32;
                        inst.color0[3]=alpha;
                        for area in [Rect::new(3.0,2.0,83.0,64.0),Rect::new(13.0,11.0,63.0,45.0)] {
                            let mut expected=initial.clone();
                            let mut actual=initial.clone();
                            let sample=|x,y| sample_blur(&blur,w,h,x,y);
                            draw_instance(&inst,&[],&painter.fonts.atlas,area,&mut expected,stride,&sample,&mut Vec::new());
                            assert!(scratch.try_draw(&inst,area,&mut actual,stride,(&blur,w,h),&sample,&[],&painter.fonts.atlas));
                            assert_eq!(actual,expected,"{w},{h},{seed},{r},{alpha},{area:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn backdrop_scratch_does_not_grow_past_its_limit() {
        let mut row = Vec::new();
        for width in [32, 33, 1000, 3000, 3200, 80, 4096, 64] {
            BackdropRows::size_row(&mut row, width);
            assert_eq!(row.len(), width);
            assert!(row.capacity() <= 4096);
        }
    }

    #[test]
    fn noise_row_seeds_match_original_centres_at_wraps_and_precision_boundary() {
        for (x0, y0) in [(0, 0), (29, 273), (2047, 1079), ((1 << 23) - 31, (1 << 23) - 7)] {
            let mut row = (y0 as u32).wrapping_mul(NOISE_Y_STEP);
            for y in y0..y0 + 7 {
                let mut column = (x0 as u32).wrapping_mul(NOISE_X_STEP);
                for x in x0..x0 + 31 {
                    let xi = (x as f32 + 0.5) as i32 as u32;
                    let yi = (y as f32 + 0.5) as i32 as u32;
                    let mut h = xi.wrapping_mul(374_761_393) ^ yi.wrapping_mul(668_265_263);
                    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
                    h ^= h >> 16;
                    let expected = (h & 0xffff) as f32 / 65535.0;
                    assert_eq!(noise_from_seeds(column, row).to_bits(), expected.to_bits());
                    column = column.wrapping_add(NOISE_X_STEP);
                }
                row = row.wrapping_add(NOISE_Y_STEP);
            }
        }
    }

    #[test]
    fn integral_backdrop_and_noise_match_reference_for_every_pixel() {
        let painter = Painter::new();
        let backdrop = |x: f32, y: f32| Px {
            r: x / 17.0, g: y / 11.0, b: (x + y) / 23.0, a: 1.0,
        };
        let (stride, height) = (17, 11);
        let area = Rect::new(2.0, 2.0, 11.0, 6.0);
        for kind in [Kind::Backdrop, Kind::Noise] {
            for (extent, radius) in [(15.0, 0.0), (14.75, 0.0), (15.0, 3.0)] {
                for (alpha, sat) in [(1.0, 1.5), (0.43, 0.8), (0.0, 0.0)] {
                    let mut inst = Instance::default();
                    inst.params[0] = kind as u32 as f32;
                    inst.params[2] = 0.05;
                    inst.extra[1] = sat;
                    inst.rect = [1.0, 1.0, extent, 8.0];
                    inst.radii = [radius; 4];
                    inst.clip = [2.0, 2.0, 13.0, 8.0];
                    inst.color0[3] = alpha;
                    assert_eq!(fully_covered_rect(&inst, area), extent == 15.0 && radius == 0.0);
                    let initial: Vec<u32> = (0..stride * height)
                        .map(|i| 0xff00_0000 | ((i as u32 * 123_457) & 0xff_ff_ff)).collect();
                    let mut output = initial.clone();
                    draw_instance(&inst, &[], &painter.fonts.atlas, area, &mut output, stride, &backdrop, &mut Vec::new());
                    for (i, got) in output.into_iter().enumerate() {
                        let (xi, yi) = (i % stride, i / stride);
                        let (x, y) = (xi as f32 + 0.5, yi as f32 + 0.5);
                        let mut expect = initial[i];
                        if (2..13).contains(&xi) && (2..8).contains(&yi) {
                            let src = shade(&inst, &[], &painter.fonts.atlas, x, y, &backdrop)
                                .scale(clip_coverage(&inst, x, y));
                            if src.a > 0.0005 {
                                expect = pack(src.over(unpack(expect)));
                            }
                        }
                        assert_eq!(got, expect, "pixel ({xi},{yi})");
                    }
                }
            }
        }
    }

    #[test]
    fn reordering_translucent_duplicates_with_disjoint_insert_requires_overlap_damage() {
        let mut painter = Painter::new();
        let mut incremental = SoftRenderer::new(64, 64);
        let mut visible = [0; 64 * 64];
        let red = Paint::Solid(Color::rgb_hex(0xef4020));
        let blue = Paint::Solid(Color::rgba(0.1, 0.4, 0.9, 0.5));
        let left = Rect::new(8.0, 8.0, 16.0, 16.0);
        let right = Rect::new(16.0, 12.0, 16.0, 16.0);
        let sample = 17 * 64 + 19;
        for reversed in [false, true] {
            painter.begin_frame(64, 64, 1.0, Color::BLACK);
            if !reversed { painter.rect(left, 0.0, red); }
            painter.rect(right, 0.0, blue);
            painter.rect(right, 0.0, blue);
            if reversed {
                painter.rect(left, 0.0, red);
                painter.rect(Rect::new(47.0, 46.0, 3.0, 3.0), 0.0, Paint::Solid(Color::WHITE));
            }
            painter.end_frame();
            let damage = incremental.render(painter.frame(), &painter.fonts.atlas, &mut visible, 64);
            let mut reference = [0; 64 * 64];
            SoftRenderer::new(64, 64).render(painter.frame(), &painter.fonts.atlas, &mut reference, 64);
            assert_eq!(visible[sample], reference[sample], "overlap, reversed={reversed}, damage={damage:?}");
            assert_eq!(visible, reference);
        }
        assert!(incremental.render(painter.frame(), &painter.fonts.atlas, &mut visible, 64).is_empty());
    }

    #[test]
    fn insert_remove_and_reorder_stays_equal_to_oracle_across_frames() {
        let scene = [
            (Rect::new(2.0, 3.0, 14.0, 12.0), Color::rgba(0.1, 0.5, 0.8, 0.4)),
            (Rect::new(9.0, 5.0, 15.0, 13.0), Color::rgba(0.9, 0.1, 0.3, 0.6)),
            (Rect::new(7.0, 1.0, 12.0, 23.0), Color::rgba(0.2, 0.6, 0.7, 0.9)),
            (Rect::new(28.0, 29.0, 3.0, 2.0), Color::WHITE),
        ];
        let mut painter = Painter::new();
        let mut retained = SoftRenderer::new(32, 32);
        let mut front = [0; 32 * 32];
        let mut plan = [0, 1, 1, 2, 3];
        let mut step = 0x320u32;
        for following in 0..128 {
            step = step.wrapping_mul(1664525).wrapping_add(1013904223);
            let (i, j) = ((step as usize >> 12) % plan.len(), (step as usize >> 19) % plan.len());
            plan.swap(i, j);
            let count = (step as usize >> 6) % (plan.len() + 1);
            painter.begin_frame(32, 32, 1.0, Color::BLACK);
            for &shape in &plan[..count] {
                let (rect, color) = scene[shape];
                painter.rect(rect, 2.0, Paint::Solid(color));
            }
            painter.end_frame();
            retained.render(painter.frame(), &painter.fonts.atlas, &mut front, 32);
            let mut fresh = [0; 32 * 32];
            SoftRenderer::new(32, 32).render(painter.frame(), &painter.fonts.atlas, &mut fresh, 32);
            assert_eq!(front, fresh, "frame {following}: {:?}", &plan[..count]);
            assert!(retained.render(painter.frame(), &painter.fonts.atlas, &mut front, 32).is_empty());
        }
    }

    #[test]
    fn damage_maps_reuse_capacity_after_two_frames() {
        let mut renderer = SoftRenderer::new(64, 64);
        let mut painter = Painter::new();
        let mut pixels = [0; 64 * 64];
        let mut capacities = None;
        for frame in 0..8 {
            painter.begin_frame(64, 64, 1.0, Color::BLACK);
            for n in 0..24 {
                painter.rect(
                    Rect::new((n * 2) as f32, 4.0, 1.0, 7.0),
                    0.0,
                    Paint::Solid(Color::WHITE),
                );
            }
            painter.end_frame();
            let damage = renderer.render(painter.frame(), &painter.fonts.atlas, &mut pixels, 64);
            assert_eq!(damage.is_empty(), frame > 0);
            if frame == 1 {
                capacities = Some((renderer.prev.capacity(), renderer.scratch.capacity()));
            } else if frame > 1 {
                let (prev, scratch) = capacities.unwrap();
                let expected = if frame % 2 == 0 { (scratch, prev) } else { (prev, scratch) };
                assert_eq!((renderer.prev.capacity(), renderer.scratch.capacity()), expected);
            }
        }
    }

    #[test]
    fn damage_is_local_for_small_changes() {
        let mut sr = SoftRenderer::new(200, 200);
        let mut buf = vec![0u32; 200 * 200];
        let mut p = Painter::new();
        for x in [10.0, 20.0] {
            p.begin_frame(200, 200, 1.0, Color::BLACK);
            p.rect(Rect::new(100.0, 100.0, 50.0, 50.0), 0.0, Paint::Solid(Color::WHITE));
            p.rect(Rect::new(x, 10.0, 8.0, 8.0), 0.0, Paint::Solid(Color::WHITE));
            p.end_frame();
            let dmg = sr.render(p.frame(), &p.fonts.atlas, &mut buf, 200);
            if x > 10.0 {
                let area: f32 = dmg.iter().map(|r| r.w * r.h).sum();
                assert!(area < 1000.0, "перерисовано слишком много: {area}");
            }
        }
    }

    #[test]
    fn glass_samples_blurred_wallpaper() {
        let mut p = Painter::new();
        p.begin_frame(64, 64, 1.0, Color::BLACK);
        p.begin_cached(1);
        p.rect(Rect::new(0.0, 0.0, 64.0, 64.0), 0.0, Paint::Solid(Color::rgb_hex(0x2040ff)));
        p.end_cached();
        let style = GlassStyle {
            blur: 20.0,
            saturate: 1.0,
            fill: Color::TRANSPARENT,
            border: Color::TRANSPARENT,
            highlight: Color::TRANSPARENT,
            noise: 0.0,
        };
        p.glass(Rect::new(8.0, 8.0, 48.0, 48.0), Radii::all(8.0), &style, &[]);
        p.end_frame();
        let mut sr = SoftRenderer::new(64, 64);
        let mut buf = vec![0u32; 64 * 64];
        sr.render(p.frame(), &p.fonts.atlas, &mut buf, 64);
        let c = buf[32 * 64 + 32];
        assert!((c & 0xff) > 0xe0, "стекло должно показывать синий фон, получено {c:08x}");
    }
}


#[cfg(test)]
mod nearest_path_tests {
    use super::{math, nearest_path_distance, seg_distance, seg_distance_squared};

    #[test]
    fn min_then_sqrt_matches_root_per_edge() {
        let segments = [
            [0.0, 0.0, 1.25, 4.75], [1.25, 4.75, 5.0, 0.0],
            [5.0, 0.0, 5.0, 0.0], [5.0, 0.0, 0.0, 0.0],
        ];
        for x in -32..32 {
            for y in -32..32 {
                let (x, y) = (x as f32 * 0.125, y as f32 * 0.125);
                let old = segments.iter().fold(f32::MAX, |d, &s| math::min(d, seg_distance(x, y, s)));
                let sq = segments.iter().fold(f32::INFINITY, |d, &s| math::min(d, seg_distance_squared(x, y, s)));
                assert_eq!(old.to_bits(), nearest_path_distance(sq).to_bits());
            }
        }
        assert_eq!(nearest_path_distance(f32::INFINITY), f32::MAX);
    }
}
