//! Текст: шрифты Onest, JetBrains Mono и Orbita Han, атлас глифов, измерение и перенос.
//!
//! Шрифты из `assets/fonts` (OFL) встроены в бинарник
//! через `include_bytes!`, поэтому одинаково работают и в ядре (без ФС), и
//! в эмуляторе. Растеризация — `ab_glyph` (no_std), покрытие кладётся в
//! общий атлас R8 2048×2048, который рендерер загружает на GPU только по
//! «грязной» области.
//!
//! Позиционирование субпиксельное по X (4 фазы) — текст не «дрожит» при
//! плавных анимациях перемещения окна.

extern crate alloc;

use ab_glyph::{Font, FontRef, GlyphId, PxScale, VariableFont, point};
use alloc::vec::Vec;
use hashbrown::HashMap;

use crate::math;
use crate::tokens::TextStyle;

/// Вариативный шрифт интерфейса Onest.
pub static ONEST_TTF: &[u8] = include_bytes!("../../../../assets/fonts/Onest-Variable.ttf");
/// Вариативный моноширинный шрифт JetBrains Mono.
pub static JETBRAINS_MONO_TTF: &[u8] = include_bytes!("../../../../assets/fonts/JetBrainsMono-Variable.ttf");
pub(crate) static HAN_OTF: &[u8] = include_bytes!("../../../../assets/fonts/OrbitaHan-Regular.otf");

/// Начертание: семейство + насыщенность (ось `wght` вариативного шрифта).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Face {
    /// Onest 400 — основной текст.
    Sans400 = 0,
    /// Onest 500 — кнопки, меню, подписи.
    Sans500 = 1,
    /// Onest 600 — заголовки.
    Sans600 = 2,
    /// Onest 700 — акценты, заставка.
    Sans700 = 3,
    /// JetBrains Mono 400 — терминал, код, пути.
    Mono400 = 4,
    /// JetBrains Mono 700 — полужирный в терминале.
    Mono700 = 5,
}

impl Face {
    const ALL: [Face; 6] = [Face::Sans400, Face::Sans500, Face::Sans600, Face::Sans700, Face::Mono400, Face::Mono700];

    fn weight(self) -> f32 {
        match self {
            Face::Sans400 | Face::Mono400 => 400.0,
            Face::Sans500 => 500.0,
            Face::Sans600 => 600.0,
            Face::Sans700 | Face::Mono700 => 700.0,
        }
    }

    fn is_mono(self) -> bool {
        matches!(self, Face::Mono400 | Face::Mono700)
    }
}

/// Сторона атласа глифов в пикселях.
pub const ATLAS_SIZE: u32 = 2048;

/// Положение глифа в атласе и его смещение от точки пера.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphEntry {
    /// Левый верхний угол в атласе (px).
    pub ax: u16,
    /// Верх в атласе.
    pub ay: u16,
    /// Ширина растра.
    pub w: u16,
    /// Высота растра.
    pub h: u16,
    /// Смещение растра от точки пера по X (px, может быть отрицательным).
    pub ox: f32,
    /// Смещение растра от базовой линии по Y (px).
    pub oy: f32,
}

/// Глиф, готовый к отрисовке: квад на экране + uv в атласе.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphQuad {
    /// Квад на экране `[x, y, w, h]` (физические px).
    pub rect: [f32; 4],
    /// uv в атласе `[u0, v0, u1, v1]` (0..1).
    pub uv: [f32; 4],
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct GlyphKey {
    face: u8,
    size_q: u16,
    glyph: u16,
    sub: u8,
}

struct Shelf {
    y: u32,
    h: u32,
    x: u32,
}

/// Атлас покрытия глифов (R8) с полочной упаковкой.
pub struct Atlas {
    /// Пиксели атласа, строка за строкой, `ATLAS_SIZE²` байт.
    pub pixels: Vec<u8>,
    shelves: Vec<Shelf>,
    next_y: u32,
    dirty: Option<[u32; 4]>,
    /// Поколение: увеличивается при полной очистке (рендерер перезаливает всё).
    pub generation: u32,
}

impl Atlas {
    fn try_new() -> Option<Atlas> {
        let mut pixels = Vec::new();
        let len = (ATLAS_SIZE * ATLAS_SIZE) as usize;
        pixels.try_reserve_exact(len).ok()?;
        pixels.resize(len, 0);
        Some(Atlas {
            pixels,
            shelves: Vec::new(),
            next_y: 0,
            dirty: None,
            generation: 1,
        })
    }

    fn clear(&mut self) {
        self.pixels.iter_mut().for_each(|p| *p = 0);
        self.shelves.clear();
        self.next_y = 0;
        self.generation = self.generation.wrapping_add(1);
        self.dirty = Some([0, 0, ATLAS_SIZE, ATLAS_SIZE]);
    }

    /// Выделяет место под растр `w×h` (+1px поля от «протекания» билинейки).
    fn alloc(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        let (w, h) = (w + 1, h + 1);
        for shelf in self.shelves.iter_mut() {
            if h <= shelf.h && shelf.x + w <= ATLAS_SIZE && h * 4 >= shelf.h * 3 {
                let pos = (shelf.x, shelf.y);
                shelf.x += w;
                return Some(pos);
            }
        }
        if self.next_y + h > ATLAS_SIZE {
            return None;
        }
        let shelf = Shelf { y: self.next_y, h, x: w };
        self.next_y += h;
        let pos = (0, shelf.y);
        self.shelves.push(shelf);
        Some(pos)
    }

    fn mark_dirty(&mut self, x: u32, y: u32, w: u32, h: u32) {
        let r = [x, y, x + w, y + h];
        self.dirty = Some(match self.dirty {
            None => r,
            Some(d) => [d[0].min(r[0]), d[1].min(r[1]), d[2].max(r[2]), d[3].max(r[3])],
        });
    }

    /// Забирает «грязную» область `[x0, y0, x1, y1]` для загрузки на GPU.
    ///
    /// Возвращает `None`, если атлас не менялся с прошлого вызова.
    pub fn take_dirty(&mut self) -> Option<[u32; 4]> {
        self.dirty.take()
    }

    /// Keep an independently owned raster copy current using only changed rows.
    pub fn sync_raster(&mut self, copy: &mut Option<Self>) {
        let dirty = self.take_dirty();
        let target = copy.get_or_insert_with(|| Self {
            pixels: self.pixels.clone(), shelves: Vec::new(), next_y: 0,
            dirty: None, generation: self.generation,
        });
        // Preserve the high-water mark for compact off-screen snapshots.
        target.next_y = self.next_y;
        if target.generation != self.generation {
            target.pixels.copy_from_slice(&self.pixels);
            target.generation = self.generation;
        } else if let Some([x, y, right, bottom]) = dirty {
            for row in y..bottom {
                let range = (row * ATLAS_SIZE + x) as usize..(row * ATLAS_SIZE + right) as usize;
                target.pixels[range.clone()].copy_from_slice(&self.pixels[range]);
            }
        }
    }

    /// Byte count of the exact glyph rows required by a preview.
    pub(super) fn snapshot_len(&self, frame: &super::Frame) -> usize {
        // Layout packs glyphs in contiguous shelves with a guard pixel.
        // A hand-built frame may reference arbitrary UVs, in which case
        // retain the complete atlas instead. One extra row covers rounding.
        let mut rows = (self.next_y + 1).min(ATLAS_SIZE);
        for g in &frame.instances {
            if g.params[0] as u32 != super::Kind::Glyph as u32 { continue; }
            let h = g.rect[3];
            let (v0, v1) = (g.uv[1] * ATLAS_SIZE as f32, g.uv[3] * ATLAS_SIZE as f32);
            if !(h >= 1. && h <= ATLAS_SIZE as f32 && v0 >= 0. && v1 - v0 == h
                && v1 <= self.next_y as f32 && g.rect[1].abs() <= 65_536.) {
                rows = ATLAS_SIZE;
                break;
            }
        }
        (rows * ATLAS_SIZE) as usize
    }

    /// Private, read-only copy for speculative off-screen work. The normal
    /// renderer keeps both its dirty range and its existing glyph storage.
    pub(super) fn try_snapshot(&self, frame: &super::Frame) -> Option<Self> {
        let len = self.snapshot_len(frame);
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(len).ok()?;
        pixels.extend_from_slice(self.pixels.get(..len)?);
        Some(Self {
            pixels, shelves: Vec::new(), next_y: self.next_y, dirty: None, generation: self.generation,
        })
    }

    /// Покрытие пикселя (для программного растеризатора).
    #[inline]
    pub fn sample(&self, x: u32, y: u32) -> u8 {
        self.pixels[(y * ATLAS_SIZE + x) as usize]
    }
}

/// Метрики начертания в пикселях для конкретного кегля.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineMetrics {
    /// Подъём над базовой линией.
    pub ascent: f32,
    /// Спуск под базовую линию (положительное число).
    pub descent: f32,
}

#[derive(Clone, Copy)]
struct GlyphInfo {
    // None is the Han fallback. It cannot be selected as an application face.
    face: Option<Face>,
    id: GlyphId,
    // In the requested face's units, including fallback outlines.
    advance: f32,
}

/// Система шрифтов: начертания, кэш глифов, атлас.
pub struct Fonts {
    faces: Vec<FontRef<'static>>,
    han: spin::Once<Option<FontRef<'static>>>,
    upem: [f32; 6],
    cache: HashMap<GlyphKey, Option<GlyphEntry>>,
    chars: HashMap<(u8, char), GlyphInfo>,
    /// Общий атлас покрытия.
    pub atlas: Atlas,
}

impl Fonts {
    /// Загружает встроенные шрифты и создаёт пустой атлас.
    ///
    /// ```
    /// let fonts = orbita_ui::gfx::text::Fonts::new();
    /// assert!(fonts.measure(&orbita_ui::tokens::text::BODY_MD, "Проводник", 1.0) > 40.0);
    /// ```
    pub fn new() -> Fonts {
        Self::try_new().expect("font atlas")
    }

    pub(super) fn try_new() -> Option<Fonts> {
        let atlas = Atlas::try_new()?;
        let mut faces = Vec::new();
        let mut upem = [1000.0; 6];
        for (i, face) in Face::ALL.iter().enumerate() {
            let data = if face.is_mono() { JETBRAINS_MONO_TTF } else { ONEST_TTF };
            let mut f = FontRef::try_from_slice(data).expect("встроенный шрифт повреждён");
            f.set_variation(b"wght", face.weight());
            upem[i] = f.units_per_em().unwrap_or(1000.0);
            faces.push(f);
        }
        Some(Fonts { faces, upem, han: spin::Once::new(), cache: HashMap::new(), chars: HashMap::new(), atlas })
    }

    fn font(&self, face: Face) -> &FontRef<'static> {
        &self.faces[face as usize]
    }

    /// Масштаб ab_glyph, соответствующий CSS-кеглю `size` (px на em).
    fn px_scale(&self, face: Face, size: f32) -> PxScale {
        let f = self.font(face);
        PxScale::from(size * f.height_unscaled() / self.upem[face as usize])
    }

    fn han(&self) -> Option<&FontRef<'static>> {
        self.han.call_once(|| FontRef::try_from_slice(HAN_OTF).ok()).as_ref()
    }

    fn resolve(&self, face: Face, ch: char) -> GlyphInfo {
        let f = self.font(face);
        let mut id = f.glyph_id(ch);
        if id.0 == 0 && ch != ' ' {
            // Onest lacks the micro sign and Greek letters. Borrow an
            // already-loaded outline at the closest weight, leaving
            // monospace advances and primary-font kerning untouched.
            if !face.is_mono() {
                let alt = match face {
                    Face::Sans600 | Face::Sans700 => Face::Mono700,
                    _ => Face::Mono400,
                };
                let font = self.font(alt);
                let alt_id = font.glyph_id(ch);
                if alt_id.0 != 0 {
                    let ratio = self.upem[face as usize] / self.upem[alt as usize];
                    return GlyphInfo { face: Some(alt), id: alt_id, advance: font.h_advance_unscaled(alt_id) * ratio };
                }
            }
            // Parse the CJK font only upon a missing character within
            // its repertoire, never during startup or ordinary UI text.
            if matches!(ch as u32, 0x3000..=0x303f | 0x4e00..=0x9fff | 0xff01..=0xff5f)
                && let Some(font) = self.han()
            {
                let alt = font.glyph_id(ch);
                if alt.0 != 0 {
                    let ratio = self.upem[face as usize] / font.units_per_em().unwrap_or(1000.);
                    return GlyphInfo { face: None, id: alt, advance: font.h_advance_unscaled(alt) * ratio };
                }
            }
            id = f.glyph_id('?');
        }
        GlyphInfo { face: Some(face), id, advance: f.h_advance_unscaled(id) }
    }

    fn glyph_info(&mut self, face: Face, ch: char) -> GlyphInfo {
        if let Some(v) = self.chars.get(&(face as u8, ch)) {
            return *v;
        }
        let info = self.resolve(face, ch);
        self.chars.insert((face as u8, ch), info);
        info
    }

    /// Метрики строки для стиля и масштаба.
    ///
    /// ```
    /// let fonts = orbita_ui::gfx::text::Fonts::new();
    /// let m = fonts.metrics(orbita_ui::gfx::text::Face::Sans400, 14.0);
    /// assert!(m.ascent > 10.0 && m.descent > 2.0);
    /// ```
    pub fn metrics(&self, face: Face, size: f32) -> LineMetrics {
        let f = self.font(face);
        let k = size / self.upem[face as usize];
        LineMetrics { ascent: f.ascent_unscaled() * k, descent: -f.descent_unscaled() * k }
    }

    /// Смещение базовой линии от верха строки высотой `style.line`
    /// (half-leading, как в CSS).
    ///
    /// Принимает: стиль текста и масштаб экрана.
    /// Возвращает: расстояние от верха строки до базовой линии (логические px).
    pub fn baseline(&self, style: &TextStyle) -> f32 {
        let m = self.metrics(style.face, style.size);
        (style.line - (m.ascent + m.descent)) * 0.5 + m.ascent
    }

    /// Ширина строки текста в логических пикселях.
    ///
    /// Принимает: `style` — стиль, `text` — строка (без переносов),
    /// `scale` — масштаб экрана (влияет только на хинтинг, не на результат).
    /// Возвращает: ширину, px.
    ///
    /// ```
    /// use orbita_ui::{gfx::text::Fonts, tokens::text};
    /// let mut fonts = Fonts::new();
    /// let a = fonts.measure(&text::BODY_MD, "abc", 1.0);
    /// let b = fonts.measure(&text::BODY_MD, "abcabc", 1.0);
    /// assert!((b - 2.0 * a).abs() < 1.0);
    /// ```
    pub fn measure(&self, style: &TextStyle, text: &str, _scale: f32) -> f32 {
        let f = self.font(style.face);
        let k = style.size / self.upem[style.face as usize];
        let mut w = 0.0;
        let mut prev: Option<GlyphId> = None;
        let mut count = 0usize;
        for ch in text.chars() {
            let g = self.chars.get(&(style.face as u8, ch)).copied()
                .unwrap_or_else(|| self.resolve(style.face, ch));
            w += g.advance * k;
            if let Some(p) = prev && g.face == Some(style.face) {
                w += f.kern_unscaled(p, g.id) * k;
            }
            prev = (g.face == Some(style.face)).then_some(g.id);
            count += 1;
        }
        if count > 1 {
            w += style.tracking * (count - 1) as f32;
        }
        w
    }

    /// Смещения начала каждого символа (и конец строки) — для курсора ввода.
    ///
    /// Возвращает вектор длиной `chars + 1`: `x` до каждого символа и в конце.
    ///
    /// ```
    /// use orbita_ui::{gfx::text::Fonts, tokens::text};
    /// let mut fonts = Fonts::new();
    /// let xs = fonts.caret_positions(&text::BODY_MD, "ab");
    /// assert_eq!(xs.len(), 3);
    /// assert_eq!(xs[0], 0.0);
    /// assert!(xs[2] > xs[1]);
    /// ```
    pub fn caret_positions(&mut self, style: &TextStyle, text: &str) -> Vec<f32> {
        let mut out = Vec::with_capacity(text.len() + 1);
        self.append_caret_positions(style, text, &mut out);
        out
    }

    /// Append one run of character positions starting at zero. Each run
    /// resets kerning so independently styled text can share a buffer.
    pub(crate) fn append_caret_positions(
        &mut self,
        style: &TextStyle,
        text: &str,
        out: &mut Vec<f32>,
    ) {
        let k = style.size / self.upem[style.face as usize];
        let mut x = 0.0;
        let mut prev: Option<GlyphId> = None;
        out.push(0.0);
        for ch in text.chars() {
            let GlyphInfo { face, id, advance } = self.glyph_info(style.face, ch);
            if let Some(p) = prev && face == Some(style.face) {
                x += self.font(style.face).kern_unscaled(p, id) * k;
            }
            x += advance * k + style.tracking;
            out.push(x);
            prev = (face == Some(style.face)).then_some(id);
        }
    }

    /// Разбивает текст на строки не шире `max_w` по словам.
    ///
    /// Принимает: стиль, текст (может содержать `\n`), максимальную ширину.
    /// Возвращает: диапазоны байтов строк в исходном тексте.
    ///
    /// ```
    /// use orbita_ui::{gfx::text::Fonts, tokens::text};
    /// let mut fonts = Fonts::new();
    /// let t = "один два три четыре пять шесть";
    /// let lines = fonts.wrap(&text::BODY_MD, t, 80.0);
    /// assert!(lines.len() > 1);
    /// ```
    pub fn wrap(&mut self, style: &TextStyle, text: &str, max_w: f32) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for (para_start, para) in split_inclusive_lines(text) {
            if para.is_empty() {
                out.push((para_start, para_start));
                continue;
            }
            let mut line_start = 0usize;
            let mut last_break: Option<usize> = None;
            let mut idx = 0usize;
            while idx < para.len() {
                let ch = para[idx..].chars().next().unwrap();
                let next = idx + ch.len_utf8();
                if ch == ' ' {
                    last_break = Some(idx);
                }
                let w = self.measure(style, &para[line_start..next], 1.0);
                // Byte length is not a character count. Always admit the
                // first scalar, even when a single glyph exceeds max_w.
                if w > max_w && idx > line_start {
                    let cut = match last_break {
                        Some(b) if b > line_start => b,
                        _ => idx,
                    };
                    out.push((para_start + line_start, para_start + cut));
                    line_start = if para[cut..].starts_with(' ') { cut + 1 } else { cut };
                    last_break = None;
                    idx = line_start;
                    continue;
                }
                idx = next;
            }
            out.push((para_start + line_start, para_start + para.len()));
        }
        out
    }

    /// Раскладывает строку в квадраты глифов (растеризуя новые в атлас).
    ///
    /// Принимает: `style`, `text`, позицию пера `(x, y_baseline)` в физических
    /// px, масштаб `scale` и колбэк, получающий каждый [`GlyphQuad`].
    /// Возвращает: продвижение пера (физические px).
    pub fn layout(
        &mut self,
        style: &TextStyle,
        text: &str,
        x: f32,
        baseline: f32,
        scale: f32,
        mut emit: impl FnMut(GlyphQuad),
    ) -> f32 {
        let size = style.size * scale;
        let size_q = math::round(size * 4.0) as u16;
        let k = size / self.upem[style.face as usize];
        let tracking = style.tracking * scale;
        let base_y = math::round(baseline);
        let mut pen = x;
        let mut prev: Option<GlyphId> = None;
        for ch in text.chars() {
            let GlyphInfo { face, id, advance } = self.glyph_info(style.face, ch);
            if let Some(p) = prev && face == Some(style.face) {
                pen += self.font(style.face).kern_unscaled(p, id) * k;
            }
            prev = (face == Some(style.face)).then_some(id);
            if ch != ' ' && ch != '\t' {
                let fx = math::floor(pen);
                let sub = math::round((pen - fx) * 4.0) as u8 % 4;
                let fx = if math::round((pen - fx) * 4.0) as u8 == 4 { fx + 1.0 } else { fx };
                let key = GlyphKey { face: face.map_or(u8::MAX, |f| f as u8), size_q, glyph: id.0, sub };
                let entry = match self.cache.get(&key) {
                    Some(e) => *e,
                    None => {
                        // Rasterize the size encoded by the key. Otherwise a
                        // transient scale during window opening determines
                        // the cached coverage for all later frames.
                        let e = self.rasterize(face, id, f32::from(size_q) * 0.25, sub);
                        self.cache.insert(key, e);
                        e
                    }
                };
                if let Some(e) = entry {
                    let inv = 1.0 / ATLAS_SIZE as f32;
                    emit(GlyphQuad {
                        rect: [fx + e.ox, base_y + e.oy, e.w as f32, e.h as f32],
                        uv: [
                            e.ax as f32 * inv,
                            e.ay as f32 * inv,
                            (e.ax + e.w) as f32 * inv,
                            (e.ay + e.h) as f32 * inv,
                        ],
                    });
                }
            }
            pen += advance * k + tracking;
        }
        pen - x
    }

    fn rasterize(&mut self, face: Option<Face>, id: GlyphId, size: f32, sub: u8) -> Option<GlyphEntry> {
        let (font, scale) = if let Some(face) = face {
            (self.font(face), self.px_scale(face, size))
        } else {
            let f = self.han()?;
            (f, PxScale::from(size * f.height_unscaled() / f.units_per_em().unwrap_or(1000.)))
        };
        let glyph = id.with_scale_and_position(scale, point(sub as f32 * 0.25, 0.0));
        let outlined = font.outline_glyph(glyph)?;
        let b = outlined.px_bounds();
        let w = (b.max.x - b.min.x) as u32;
        let h = (b.max.y - b.min.y) as u32;
        if w == 0 || h == 0 {
            return None;
        }
        let (ax, ay) = match self.atlas.alloc(w, h) {
            Some(p) => p,
            None => {
                // Атлас переполнен: сбрасываем кэш и начинаем заново.
                self.atlas.clear();
                self.cache.clear();
                self.atlas.alloc(w, h)?
            }
        };
        let pixels = &mut self.atlas.pixels;
        outlined.draw(|gx, gy, c| {
            let px = ax + gx;
            let py = ay + gy;
            if px < ATLAS_SIZE && py < ATLAS_SIZE {
                let v = (math::clamp(c, 0.0, 1.0) * 255.0 + 0.5) as u8;
                pixels[(py * ATLAS_SIZE + px) as usize] = v;
            }
        });
        self.atlas.mark_dirty(ax, ay, w, h);
        Some(GlyphEntry {
            ax: ax as u16,
            ay: ay as u16,
            w: w as u16,
            h: h as u16,
            ox: b.min.x,
            oy: b.min.y,
        })
    }
}

impl Default for Fonts {
    fn default() -> Self {
        Fonts::new()
    }
}

/// Делит текст на абзацы по `\n`: (смещение начала, текст без `\n`).
fn split_inclusive_lines(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, ch) in text.char_indices() {
        if ch == '\n' {
            out.push((start, &text[start..i]));
            start = i + 1;
        }
    }
    out.push((start, &text[start..]));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokens::text;

    #[test]
    fn raster_snapshot_is_independent_and_catches_up() {
        let mut atlas = Fonts::new().atlas;
        let mut copy = None;
        atlas.sync_raster(&mut copy);
        let old = atlas.sample(1, 1);
        atlas.pixels[ATLAS_SIZE as usize + 1] = !old;
        atlas.mark_dirty(1, 1, 1, 1);
        assert_eq!(copy.as_ref().unwrap().sample(1,1), old);
        atlas.sync_raster(&mut copy);
        assert_eq!(copy.unwrap().sample(1,1), !old);
        assert!(atlas.take_dirty().is_none());
    }

    #[test]
    fn animation_cannot_change_the_cached_glyph_at_rest() {
        let mut cold = Fonts::new();
        let mut warm = Fonts::new();
        let mut style = text::BODY_MD;
        style.size = 16.;
        // 15.9 and 16 occupy the same quarter-pixel cache slot.
        warm.layout(&style, "Я", 2.25, 20., 15.9 / 16., |_| {});
        let mut before = None;
        let mut after = None;
        cold.layout(&style, "Я", 2.25, 20., 1., |g| before = Some(g.rect));
        warm.layout(&style, "Я", 2.25, 20., 1., |g| after = Some(g.rect));
        assert!(before.is_some());
        assert_eq!(before, after);
        assert!(cold.atlas.pixels == warm.atlas.pixels);
    }

    #[test]
    fn sensor_units_use_the_same_fallback_for_measure_caret_and_rasterization() {
        let mut fonts = Fonts::new();
        for (requested, fallback) in [
            (Face::Sans400, Face::Mono400),
            (Face::Sans500, Face::Mono400),
            (Face::Sans600, Face::Mono700),
            (Face::Sans700, Face::Mono700),
        ] {
            let style = text::BODY_MD.with_face(requested);
            let sample = "18 µT 22 °C Ω";
            let width = fonts.measure(&style, sample, 1.0);
            let carets = fonts.caret_positions(&style, sample);
            let mut emitted = 0;
            let advance = fonts.layout(&style, sample, 0., 20., 1., |_| emitted += 1);
            assert_eq!(emitted, sample.chars().filter(|&c| c != ' ').count());
            assert!((advance - width - style.tracking).abs() < 0.01);
            assert!((advance - *carets.last().unwrap()).abs() < 0.01);
            assert_eq!(fonts.measure(&style, sample, 1.0), width);
            let micro = fonts.glyph_info(requested, 'µ');
            assert_eq!(micro.face, Some(fallback));
            assert_eq!(micro.id, fonts.font(fallback).glyph_id('µ'));
            assert!(fonts.cache.keys().any(|k| k.face == fallback as u8 && k.glyph == micro.id.0));
            assert_eq!(fonts.glyph_info(requested, 'T').face, Some(requested));
            assert_eq!(fonts.glyph_info(requested, '\u{10ffff}').id, fonts.font(requested).glyph_id('?'));
        }
    }

    #[test]
    fn han_coverage_loads_only_for_matching_characters_and_keeps_the_baseline() {
        let mut fonts = Fonts::new();
        let style = text::BODY_LG;
        assert!(fonts.measure(&style, "Привет µT 3:45", 1.) > 0.);
        assert!(fonts.han.get().is_none());
        let sample = "星轨计数器：当前计数，重新打开应用后仍可继续。";
        let width = fonts.measure(&style, sample, 1.);
        assert!(fonts.han.get().is_some());
        for ch in sample.chars() {
            assert_eq!(fonts.glyph_info(style.face, ch).face, None, "{ch}");
        }
        let mut emitted = 0;
        let advance = fonts.layout(&style, sample, 0., 20., 1., |_| emitted += 1);
        assert_eq!(emitted, sample.chars().count());
        assert!((advance - width).abs() < 0.01);
        assert!((advance - *fonts.caret_positions(&style, sample).last().unwrap()).abs() < 0.01);
    }

    #[test]
    fn cyrillic_glyphs_rasterize() {
        let mut fonts = Fonts::new();
        let mut n = 0;
        fonts.layout(&text::BODY_MD, "Привет", 0.0, 20.0, 1.0, |_| n += 1);
        assert_eq!(n, 6);
        assert!(fonts.atlas.take_dirty().is_some());
        assert!(fonts.atlas.take_dirty().is_none());
    }

    #[test]
    fn mono_is_monospaced() {
        let fonts = Fonts::new();
        let a = fonts.measure(&text::MONO_MD, "iiii", 1.0);
        let b = fonts.measure(&text::MONO_MD, "WWWW", 1.0);
        assert!((a - b).abs() < 0.01);
    }

    #[test]
    fn weights_differ() {
        let fonts = Fonts::new();
        let regular = fonts.measure(&text::BODY_MD, "Настройки", 1.0);
        let bold = fonts.measure(&text::BODY_MD.with_face(Face::Sans700), "Настройки", 1.0);
        assert!(bold > regular, "вариативная ось wght должна работать");
    }

    #[test]
    fn wrap_makes_progress_for_wide_unicode_on_narrow_surfaces() {
        let mut fonts = Fonts::new();
        let s = "Я日🪐üA";
        let lines = fonts.wrap(&text::BODY_MD, s, 0.);
        assert_eq!(lines.len(), s.chars().count());
        for ((a, b), ch) in lines.into_iter().zip(s.chars()) {
            assert_eq!(&s[a..b], ch.encode_utf8(&mut [0; 4]));
        }
        let lines = fonts.wrap(&text::BODY_MD, "Я А\n🪐日", 0.5);
        assert_eq!(lines, [(0, 2), (3, 5), (6, 10), (10, 13)]);
    }

    #[test]
    fn wrap_respects_newlines() {
        let mut fonts = Fonts::new();
        let lines = fonts.wrap(&text::BODY_MD, "a\nb\n\nc", 1000.0);
        assert_eq!(lines.len(), 4);
    }
}
