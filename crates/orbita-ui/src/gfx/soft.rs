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
    let mut h = xi.wrapping_mul(374_761_393) ^ yi.wrapping_mul(668_265_263);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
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
            let corner = math::max(math::max(inst.radii[0], inst.radii[1]), math::max(inst.radii[2], inst.radii[3]));
            let dens = shadow_density(px, py, inst.uv, corner, math::max(inst.params[3], 0.5));
            let el = [inst.grad0[0], inst.grad0[1], inst.grad0[2], inst.grad0[3]];
            let mask = if el[2] > 0.0 { 1.0 - coverage(sd_round_rect(px, py, el, inst.grad1)) } else { 1.0 };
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
            let mut dmin = f32::MAX;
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
                dmin = math::min(dmin, seg_distance(ix, iy, *s));
                if mode > 0.5 && ((s[1] > iy) != (s[3] > iy)) {
                    let xint = s[0] + (iy - s[1]) * (s[2] - s[0]) / (s[3] - s[1]);
                    if ix < xint {
                        inside = !inside;
                    }
                }
            }
            let d = dmin * sc;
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

/// Программный рендерер с отслеживанием повреждений.
pub struct SoftRenderer {
    width: u32,
    height: u32,
    prev: HashMap<u64, (u32, Rect)>,
    prev_order: Vec<u64>,
    cur_order: Vec<u64>,
    clear: u32,
    cache_key: u32,
    cache: Vec<u32>,
    blur: Vec<u32>,
    blur_w: u32,
    blur_h: u32,
    half_res_wallpaper: bool,
    atlas_gen: u32,
    /// Принудительно перерисовать весь экран в следующем кадре.
    pub force_full: bool,
}

/// Во сколько раз уменьшается размытая копия обоев.
const BLUR_DOWN: u32 = 4;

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
            cur_order: Vec::new(),
            clear: 0,
            cache_key: 0,
            cache: Vec::new(),
            blur: Vec::new(),
            blur_w: 0,
            blur_h: 0,
            half_res_wallpaper: false,
            atlas_gen: 0,
            force_full: true,
        }
    }

    /// Рендерер GOP с уменьшенным разрешением только для статичных обоев.
    ///
    /// Сглаживание и разрешение текста, окон и курсора остаются прежними.
    pub fn with_half_res_wallpaper(width: u32, height: u32) -> Self {
        let mut renderer = Self::new(width, height);
        renderer.half_res_wallpaper = true;
        renderer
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
    /// грязным, даже если список примитивов не поменялся. Учитываются также
    /// порядок наложения слоёв и смена цвета очистки или кэшированного фона.
    ///
    /// # Паника
    /// `target` должен вмещать `stride * frame.height` пикселей, а `stride`
    /// быть не меньше ширины кадра. Иначе запись за границей среза может вызвать панику.
    pub fn render(&mut self, frame: &Frame, atlas: &Atlas, target: &mut [u32], stride: usize) -> Vec<Rect> {
        self.render_with_poll(frame, atlas, target, stride, || {})
    }

    /// Рисует как [Self::render] и периодически передаёт управление платформе
    /// между небольшими полосами, чтобы опросить устройства ввода.
    pub fn render_with_poll(
        &mut self,
        frame: &Frame,
        atlas: &Atlas,
        target: &mut [u32],
        stride: usize,
        mut poll: impl FnMut(),
    ) -> Vec<Rect> {
        if frame.width != self.width || frame.height != self.height {
            let half_res_wallpaper = self.half_res_wallpaper;
            *self = SoftRenderer::new(frame.width, frame.height);
            self.half_res_wallpaper = half_res_wallpaper;
        }
        let atlas_changed = atlas.generation != self.atlas_gen;
        if atlas_changed {
            self.atlas_gen = atlas.generation;
            self.force_full = true;
        }
        let screen = Rect::new(0.0, 0.0, self.width as f32, self.height as f32);
        let clear = pack(Px::premul(frame.clear));
        let clear_changed = clear != self.clear;
        self.clear = clear;
        self.force_full |= clear_changed;

        // 1. Кэш статичного пакета (обои) + размытая копия для стекла.
        let mut cached_batch: Option<(usize, usize)> = None;
        for b in &frame.batches {
            if b.cache_key != 0 {
                cached_batch = Some((b.start as usize, b.end as usize));
                if b.cache_key != self.cache_key || clear_changed || atlas_changed {
                    self.build_cache(frame, atlas, b.start as usize, b.end as usize);
                    self.cache_key = b.cache_key;
                    self.force_full = true;
                }
                break;
            }
        }
        if cached_batch.is_none() && self.cache_key != 0 {
            self.cache_key = 0;
            self.blur.clear();
            self.force_full = true;
        }

        // 2. Повреждения: изменение состава и порядка инстансов.
        let mut cur: HashMap<u64, (u32, Rect)> = HashMap::with_capacity(frame.instances.len());
        self.cur_order.clear();
        for (i, inst) in frame.instances.iter().enumerate() {
            if let Some((s, e)) = cached_batch {
                if i >= s && i < e {
                    continue;
                }
            }
            let h = inst_hash(inst, &frame.segments);
            self.cur_order.push(h);
            let e = cur.entry(h).or_insert((0, inst_bounds(inst)));
            e.0 += 1;
        }
        let mut damage: Vec<Rect> = Vec::new();
        if self.force_full {
            damage.push(screen);
        } else {
            for (h, (n, r)) in cur.iter() {
                match self.prev.get(h) {
                    Some((pn, _)) if pn == n => {}
                    _ => add_damage(&mut damage, *r),
                }
            }
            for (h, (n, r)) in self.prev.iter() {
                match cur.get(h) {
                    Some((cn, _)) if cn == n => {}
                    _ => add_damage(&mut damage, *r),
                }
            }
            if self.prev_order != self.cur_order {
                // Смена порядка влияет на смешивание даже при тех же
                // инстансах. Сравниваем относительный порядок только тех,
                // чьё количество не изменилось и чьи области ещё не отмечены.
                let stable = |h: &&u64| {
                    self.prev.get(*h).zip(cur.get(*h)).is_some_and(|(prev, next)| prev.0 == next.0)
                };
                let previous = self.prev_order.iter().filter(stable);
                let current = self.cur_order.iter().filter(stable);
                for (prev, next) in previous.zip(current) {
                    if prev != next {
                        add_damage(&mut damage, self.prev[prev].1);
                        add_damage(&mut damage, cur[next].1);
                    }
                }
            }
        }
        self.prev = cur;
        core::mem::swap(&mut self.prev_order, &mut self.cur_order);
        self.force_full = false;
        if damage.is_empty() {
            return damage;
        }
        let total: f32 = damage.iter().map(|r| r.w * r.h).sum();
        if total > screen.w * screen.h * 0.6 {
            damage.clear();
            damage.push(screen);
        }

        // 3. Перерисовка каждой области.
        let blur = (&self.blur, self.blur_w, self.blur_h);
        let bd = |x: f32, y: f32| -> Px { sample_blur(blur.0, blur.1, blur.2, x, y) };
        for d in damage.iter_mut() {
            *d = snap_out(d.intersect(&screen));
            let (x0, y0) = (d.x as u32, d.y as u32);
            let (x1, y1) = ((d.right() as u32).min(self.width), (d.bottom() as u32).min(self.height));
            // Фон: кэш обоев или цвет очистки.
            for y in y0..y1 {
                let row = (y as usize) * stride;
                if !self.cache.is_empty() && cached_batch.is_some() {
                    let src = (y * self.width) as usize;
                    target[row + x0 as usize..row + x1 as usize]
                        .copy_from_slice(&self.cache[src + x0 as usize..src + x1 as usize]);
                } else {
                    target[row + x0 as usize..row + x1 as usize].fill(clear);
                }
            }
            for (i, inst) in frame.instances.iter().enumerate() {
                if let Some((s, e)) = cached_batch {
                    if i >= s && i < e {
                        continue;
                    }
                }
                let b = inst_bounds(inst).intersect(d);
                if b.is_empty() {
                    continue;
                }
                poll();
                if inst.params[0] as u32 == Kind::Path as u32 || b.h < 32.0 {
                    draw_instance(inst, &frame.segments, atlas, b, target, stride, &bd);
                    continue;
                }
                let bottom = b.bottom() as usize;
                for y in (b.y as usize..bottom).step_by(32) {
                    let strip = Rect::new(b.x, y as f32, b.w, (bottom - y).min(32) as f32);
                    draw_instance(inst, &frame.segments, atlas, strip, target, stride, &bd);
                    poll();
                }
            }
        }
        damage
    }

    /// Пересобирает статичный фон и уменьшенный размытый фон для стекла.
    /// Входы: `&mut self` — кэши, `frame: &Frame` — кадр, `atlas: &Atlas`
    /// — глифы, `start: usize` и `end: usize` — корректный полуинтервал
    /// инстансов. Возвращает `()`; перезаписывает фон и его размытое представление.
    /// Пример: при смене ключа обоев `render` вызывает этот метод для нового пакета.
    fn build_cache(&mut self, frame: &Frame, atlas: &Atlas, start: usize, end: usize) {
        let (w, h) = (self.width, self.height);
        let instances = &frame.instances[start..end];
        let half_res = self.half_res_wallpaper && w > 0 && h > 0 && instances.iter().all(|inst| {
            let kind = inst.params[0] as u32;
            kind == Kind::Rect as u32 || kind == Kind::Path as u32 || kind == Kind::Noise as u32
        });
        let (rw, rh) = if half_res { (w.div_ceil(2), h.div_ceil(2)) } else { (w, h) };
        let bg = pack(Px::premul(frame.clear));
        let mut raster = vec![bg; (rw * rh) as usize];
        let none = |_: f32, _: f32| Px::default();
        let full = Rect::new(0.0, 0.0, rw as f32, rh as f32);
        for source in instances {
            let scaled;
            let inst = if half_res {
                scaled = half_scale_wallpaper_instance(*source, w, h);
                &scaled
            } else {
                source
            };
            let b = inst_bounds(inst).intersect(&full);
            if !b.is_empty() {
                draw_instance(inst, &frame.segments, atlas, snap_out(b), &mut raster, rw as usize, &none);
            }
        }
        self.cache = if half_res {
            upscale_wallpaper(&raster, rw as usize, w as usize, h as usize)
        } else {
            raster
        };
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
        self.blur = small.iter().map(|c| pack(Px { r: c[0], g: c[1], b: c[2], a: 1.0 })).collect();
        self.blur_w = bw;
        self.blur_h = bh;
    }
}

// Обои состоят из фигур, линий и шума. Координаты отрезков остаются
// локальными: масштабируется только преобразование пути в пиксели.
fn half_scale_wallpaper_instance(mut inst: Instance, width: u32, height: u32) -> Instance {
    inst.rect = inst.rect.map(|v| v * 0.5);
    inst.radii = inst.radii.map(|v| v * 0.5);
    inst.clip = inst.clip.map(|v| v * 0.5);
    // Нечётный край попадает в последний полупиксель уменьшенной
    // поверхности. Дорисовываем заливку до края, иначе появится шов.
    for (axis, size) in [width, height].into_iter().enumerate() {
        let edge = size as f32 * 0.5;
        let limit = size.div_ceil(2) as f32;
        if inst.clip[axis + 2] == edge {
            inst.clip[axis + 2] = limit;
        }
        if inst.params[0] as u32 != Kind::Path as u32 && inst.rect[axis] + inst.rect[axis + 2] == edge {
            inst.rect[axis + 2] = limit - inst.rect[axis];
        }
    }
    inst.extra[0] *= 0.5;
    inst.extra[2] *= 0.5;
    inst.extra[3] *= 0.5;
    inst.params[1] *= 0.5;
    if inst.params[0] as u32 == Kind::Path as u32 {
        for v in &mut inst.uv[..3] {
            *v *= 0.5;
        }
    }
    if inst.grad0[0] != 0.0 {
        inst.grad0[1] *= 0.5;
        inst.grad0[2] *= 0.5;
        inst.grad1[0] *= 0.5;
        inst.grad1[1] *= 0.5;
    }
    inst
}

// Интерполяция между соседями по каждой оси, без переноса между байтами BGRA.
// Последний пиксель каждой строки/столбца повторяется на границе.
fn upscale_wallpaper(src: &[u32], pitch: usize, w: usize, h: usize) -> Vec<u32> {
    fn average(a: u32, b: u32) -> u32 {
        (a & b) + (((a ^ b) & 0xfefe_fefe) >> 1)
    }

    let mut out = vec![0; w * h];
    let rows = src.len() / pitch;
    for (y, pair) in out.chunks_mut(w * 2).enumerate() {
        let upper = &src[y * pitch..][..pitch];
        let lower = &src[y.saturating_add(1).min(rows - 1) * pitch..][..pitch];
        let (even, odd) = pair.split_at_mut(w);
        for (x, pixels) in even.chunks_mut(2).enumerate() {
            let next = (x + 1).min(pitch - 1);
            pixels[0] = upper[x];
            if let Some(p) = pixels.get_mut(1) {
                *p = average(upper[x], upper[next]);
            }
        }
        for (x, pixels) in odd.chunks_mut(2).enumerate() {
            let next = (x + 1).min(pitch - 1);
            pixels[0] = average(upper[x], lower[x]);
            if let Some(p) = pixels.get_mut(1) {
                *p = average(even[x * 2 + 1], average(lower[x], lower[next]));
            }
        }
    }
    out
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
    target.iter_mut().for_each(|p| *p = bg);
    let none = |_: f32, _: f32| Px::default();
    let full = Rect::new(0.0, 0.0, w as f32, h as f32);
    for inst in &frame.instances[start.min(frame.instances.len())..end.min(frame.instances.len())] {
        let b = inst_bounds(inst).intersect(&full);
        if !b.is_empty() {
            draw_instance(inst, &frame.segments, atlas, snap_out(b), target, w as usize, &none);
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
/// `backdrop: &(impl Fn(f32, f32) -> Px + ?Sized)` — источник фона.
/// Возвращает `()`, смешивая цвета на месте. Быстрая заливка предполагает,
/// что область обрезана по инстансу и обычному прямоугольному отсечению.
/// Пример: для целочисленного непрозрачного прямоугольника строки заполняются одним цветом.
fn draw_instance(
    inst: &Instance,
    segs: &[[f32; 4]],
    atlas: &Atlas,
    area: Rect,
    target: &mut [u32],
    stride: usize,
    backdrop: &(impl Fn(f32, f32) -> Px + ?Sized),
) {
    let x0 = area.x as usize;
    let y0 = area.y as usize;
    let x1 = area.right() as usize;
    let y1 = area.bottom() as usize;
    let kind = inst.params[0] as u32;
    // Быстрый путь для обводки пути (волны и кольца обоев, линии): вместо
    // перебора всех отрезков в каждом пикселе каждый отрезок обновляет
    // поле расстояний только в своей окрестности. Стоимость — площадь
    // вокруг линии, а не «площадь × число отрезков».
    if kind == Kind::Path as u32 && inst.uv[3] <= 0.5 {
        draw_stroke_splat(inst, segs, area, target, stride);
        return;
    }
    if (kind == Kind::Backdrop as u32 || kind == Kind::Noise as u32)
        && fully_covered_rect(inst, area)
    {
        if kind == Kind::Backdrop as u32 {
            let alpha = inst.color0[3];
            let sat = inst.extra[1];
            if alpha <= 0.0005 {
                return;
            }
            for y in y0..y1 {
                let py = y as f32 + 0.5;
                for (x, dst) in (x0..x1).zip(&mut target[y * stride + x0..y * stride + x1]) {
                    let src = backdrop_color(backdrop(x as f32 + 0.5, py), sat, alpha);
                    *dst = if alpha == 1.0 { pack(src) } else { pack(src.over(unpack(*dst))) };
                }
            }
        } else {
            for y in y0..y1 {
                let py = y as f32 + 0.5;
                for (x, dst) in (x0..x1).zip(&mut target[y * stride + x0..y * stride + x1]) {
                    let src = noise_color(hash_noise(x as f32 + 0.5, py), inst.params[2], 1.0);
                    if src.a <= 0.0005 {
                        continue;
                    }
                    *dst = pack(src.over(unpack(*dst)));
                }
            }
        }
        return;
    }
    if kind == Kind::Rect as u32
        && inst.grad0[0] == 2.0
        && inst.grad0[3] == inst.grad1[2]
        && inst.grad0[3] > 0.0
        && inst.grad1[0] > 0.0
        && inst.grad1[1] > 0.0
        && inst.color1[3] == 0.0
        && inst.color2[3] == 0.0
        && inst.params[1] == 0.0
        && inst.extra[3] == 0.0
        && fully_covered_rect(inst, area)
    {
        draw_ambient(inst, x0..x1, y0..y1, target, stride);
        return;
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
            for y in y0..y1 {
                for pixel in &mut target[y * stride + x0..y * stride + x1] {
                    *pixel = pack(c.over(unpack(*pixel)));
                }
            }
        }
        return;
    }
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

// Края ambient-пятна прозрачны. Для каждой строки достаточно обработать
// пересечение с эллипсом, а полностью пустые строки можно пропустить.
fn draw_ambient(
    inst: &Instance,
    xs: core::ops::Range<usize>,
    ys: core::ops::Range<usize>,
    target: &mut [u32],
    stride: usize,
) {
    let (cx, cy, end) = (inst.grad0[1], inst.grad0[2], inst.grad0[3]);
    let (rx, ry) = (inst.grad1[0], inst.grad1[1]);
    let center = Px::premul(inst.color0);
    let clear = Px::default();
    let end_sq = end * end;
    for y in ys {
        let dy = (y as f32 + 0.5 - cy) / ry;
        let dy_sq = dy * dy;
        if dy_sq >= end_sq {
            continue;
        }
        let half_span = rx * math::sqrt(end_sq - dy_sq);
        // Запас на округление сохраняет те же граничные выборки, что shade.
        let left = ((cx - half_span - 1.0) as usize).clamp(xs.start, xs.end);
        let right = ((cx + half_span + 1.0) as usize).clamp(left, xs.end);
        for (x, dest) in (left..right).zip(&mut target[y * stride + left..y * stride + right]) {
            let dx = (x as f32 + 0.5 - cx) / rx;
            let d = math::sqrt(dx * dx + dy_sq);
            if d >= end {
                continue;
            }
            let src = center.mix(clear, d / end);
            if src.a > 0.0005 {
                *dest = pack(src.over(unpack(*dest)));
            }
        }
    }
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

/// Обводка пути «разбрызгиванием» расстояний (см. `draw_instance`).
///
/// `inst: &Instance` — обводимый путь, `segs: &[[f32; 4]]` — отрезки,
/// `area: Rect` — область внутри поверхности, `target: &mut [u32]` — буфер,
/// `stride: usize` — шаг его строки. Возвращает `()`: сначала записывает
/// минимальные расстояния в окрестности каждого отрезка, затем смешивает
/// только затронутые пиксели с учётом отсечения.
/// Пример: открытая полилиния отмечает полосы вокруг отрезков,
/// не обходя все отрезки отдельно для каждого пикселя.
fn draw_stroke_splat(inst: &Instance, segs: &[[f32; 4]], area: Rect, target: &mut [u32], stride: usize) {
    let x0 = area.x as i32;
    let y0 = area.y as i32;
    let w = area.w as i32;
    let h = area.h as i32;
    if w <= 0 || h <= 0 {
        return;
    }
    let (ox, oy, sc) = (inst.uv[0], inst.uv[1], inst.uv[2]);
    let hw = inst.params[3] * sc * 0.5;
    let soft = inst.extra[2];
    let reach = hw + soft + 1.0;
    let reach_sq = reach * reach;
    let mut dist_sq = vec![f32::MAX; (w * h) as usize];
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
                let dd = seg_distance_squared(px, py, d);
                let cell = &mut dist_sq[row + x as usize];
                if dd < *cell {
                    *cell = dd;
                }
            }
        }
    }
    for y in 0..h {
        let py = (y0 + y) as f32 + 0.5;
        for x in 0..w {
            let d_sq = dist_sq[(y * w + x) as usize];
            if d_sq >= reach_sq {
                continue;
            }
            let d = math::sqrt(d_sq);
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
    fn ambient_spans_match_reference_shading() {
        const WIDTH: usize = 51;
        const HEIGHT: usize = 37;
        let screen = Rect::new(0.0, 0.0, WIDTH as f32, HEIGHT as f32);
        let slice = Rect::new(5.0, 7.0, 41.0, 23.0);
        let prior = 0xff44_6347;
        let tint = Color::hex(0x78a5ffb0);
        for (cx, cy, rx, ry, end) in [
            (0.5, 0.5, 0.55, 0.75, 0.72),
            (0.5, 1.10, 0.47, 0.61, 0.70),
            (-0.12, 0.03, 0.55, 0.31, 0.62),
        ] {
            let mut painter = Painter::new();
            painter.begin_frame(WIDTH as u32, HEIGHT as u32, 1.0, Color::BLACK);
            painter.rect(screen, 0.0, Paint::blob(cx, cy, rx, ry, tint, end));
            painter.end_frame();
            let inst = &painter.frame().instances[0];
            let atlas = &painter.fonts.atlas;
            let backdrop = |_, _| Px::default();
            let mut pixels = [prior; WIDTH * HEIGHT];
            draw_instance(inst, &[], atlas, slice, &mut pixels, WIDTH, &backdrop);
            for (index, pixel) in pixels.iter().enumerate() {
                let x = (index % WIDTH) as f32 + 0.5;
                let y = (index / WIDTH) as f32 + 0.5;
                let src = shade(inst, &[], atlas, x, y, &backdrop);
                let expected = if slice.contains(crate::Vec2::new(x, y)) && src.a > 0.0005 {
                    pack(src.over(unpack(prior)))
                } else {
                    prior
                };
                assert_eq!(*pixel, expected, "pixel {x} {y}");
            }
        }
    }

    #[test]
    fn half_resolution_wallpaper_keeps_odd_edges_and_native_foreground() {
        let mut painter = Painter::new();
        painter.begin_frame(7, 5, 1.0, Color::BLACK);
        painter.begin_cached(1);
        let blue = Color::rgb_hex(0x234567);
        painter.rect(Rect::new(0.0, 0.0, 7.0, 5.0), 0.0, Paint::Solid(blue));
        painter.end_cached();
        painter.rect(Rect::new(3.0, 3.0, 1.0, 1.0), 0.0, Paint::Solid(Color::WHITE));
        painter.end_frame();
        let mut renderer = SoftRenderer::with_half_res_wallpaper(7, 5);
        let mut pixels = [0; 35];
        renderer.render(painter.frame(), &painter.fonts.atlas, &mut pixels, 7);
        for (index, pixel) in pixels.iter().enumerate() {
            let expected = if index == 24 { 0xffff_ffff } else { blue.to_bgra_u32() };
            assert_eq!(*pixel, expected, "pixel {index}");
        }
        assert!(renderer.render(painter.frame(), &painter.fonts.atlas, &mut pixels, 7).is_empty());
    }

    #[test]
    fn upscale_interpolates_channels_without_carry() {
        let points = [0xff_ff_01_00, 0xff_00_00_ff, 0xff_00_ff_ff, 0xff_00_00_00];
        let pixels = upscale_wallpaper(&points, 2, 3, 3);
        assert_eq!(pixels[0], points[0]);
        assert_eq!(pixels[1], 0xff_7f_00_7f);
        assert_eq!(pixels[3], 0xff_7f_80_7f);
        assert_eq!(pixels[8], points[3]);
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
                          &mut output, 4, &none);
            for (i, pixel) in output.into_iter().enumerate() {
                let (x, y) = ((i % 4) as f32 + 0.5, (i / 4) as f32 + 0.5);
                let expected = shade(&inst, &[], &painter.fonts.atlas, x, y, &none);
                assert_eq!(pixel, pack(expected.over(unpack(background))));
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
                    draw_instance(&inst, &[], &painter.fonts.atlas, area, &mut output, stride, &backdrop);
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
    fn damage_tracks_reordered_layers_with_unchanged_geometry() {
        const SIZE: usize = 64;
        let mut renderer = SoftRenderer::new(SIZE as u32, SIZE as u32);
        let mut painter = Painter::new();
        let mut pixels = [0; SIZE * SIZE];
        let layers = [
            (Rect::new(4.0, 4.0, 16.0, 16.0), Color::hex(0xff000099)),
            (Rect::new(8.0, 8.0, 16.0, 16.0), Color::hex(0x0000ff99)),
        ];
        let mut previous = 0;
        for order in [[0, 1], [1, 0], [1, 0]] {
            painter.begin_frame(SIZE as u32, SIZE as u32, 1.0, Color::BLACK);
            for index in order {
                let (rect, color) = layers[index];
                painter.rect(rect, 0.0, Paint::Solid(color));
            }
            painter.end_frame();
            let damage = renderer.render(painter.frame(), &painter.fonts.atlas, &mut pixels, SIZE);
            let overlap = pixels[10 * SIZE + 10];
            assert_eq!(damage.is_empty(), overlap == previous);
            previous = overlap;
            let mut full = SoftRenderer::new(SIZE as u32, SIZE as u32);
            let mut expected = [0; SIZE * SIZE];
            full.render(painter.frame(), &painter.fonts.atlas, &mut expected, SIZE);
            assert_eq!(pixels, expected);
        }
    }

    #[test]
    fn damage_tracks_background_changes_with_and_without_cache() {
        const SIZE: usize = 32;
        let mut renderer = SoftRenderer::new(SIZE as u32, SIZE as u32);
        let mut painter = Painter::new();
        let mut pixels = [0; SIZE * SIZE];
        for (clear, cached) in [
            (Color::BLACK, true),
            (Color::WHITE, true),
            (Color::WHITE, false),
            (Color::BLACK, false),
            (Color::BLACK, true),
        ] {
            painter.begin_frame(SIZE as u32, SIZE as u32, 1.0, clear);
            if cached {
                painter.begin_cached(1);
                painter.rect(Rect::new(4.0, 4.0, 20.0, 20.0), 0.0, Paint::Solid(Color::hex(0xff000080)));
                painter.end_cached();
            }
            painter.backdrop(Rect::new(8.0, 8.0, 16.0, 16.0), 0.0, 12.0, 1.0);
            painter.end_frame();
            assert!(!renderer.render(painter.frame(), &painter.fonts.atlas, &mut pixels, SIZE).is_empty());
            let mut full = SoftRenderer::new(SIZE as u32, SIZE as u32);
            let mut expected = [0; SIZE * SIZE];
            full.render(painter.frame(), &painter.fonts.atlas, &mut expected, SIZE);
            assert_eq!(pixels, expected);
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
