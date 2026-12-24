//! GPU-рендерер кадра `orbita-ui` через virgl.
//!
//! ```mermaid
//! flowchart LR
//!     F[Frame: instances, batches] --> V[вершины 4×13 vec4 на примитив]
//!     F --> S[Path → спрайт: запечь один раз в атлас]
//!     F --> W[статичный пакет → текстура обоев]
//!     V --> U[TRANSFER_TO_HOST_3D]
//!     U --> C[SUBMIT_3D: draw по пакетам]
//!     C -->|capture| B[копия сцены → 1/2 → 1/4 → 1/8]
//!     B --> C
//!     C --> P[RESOURCE_FLUSH → окно QEMU]
//! ```
//!
//! Все пиксели интерфейса считает фрагментный шейдер на видеокарте хоста;
//! процессор гостя только раскладывает примитивы и отправляет команды.

extern crate alloc;

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use hashbrown::HashMap;

use orbita_ui::gfx::soft::{PreparedWallpaper, rasterize_range};
use orbita_ui::gfx::soft::rasterize_sprite;
use orbita_ui::gfx::text::{ATLAS_SIZE, Atlas};
use orbita_ui::gfx::{Frame, Instance, Kind};

use crate::encoder::{Encoder, SHADER_FRAGMENT, SHADER_VERTEX, bind, fmt, obj};
use crate::shaders;

/// Описание ресурса для [`GpuDevice::create_resource`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourceDesc {
    /// 0 — буфер, 2 — 2D-текстура.
    pub target: u32,
    /// Формат virgl.
    pub format: u32,
    /// Флаги `VIRGL_BIND_*`.
    pub bind: u32,
    /// Ширина (для буфера — байты).
    pub width: u32,
    /// Высота.
    pub height: u32,
}

/// Устройство, исполняющее команды (в ядре — `VirtioGpu`, в тестах — запись).
pub trait GpuDevice {
    /// Offer the baked display list to a compute compositor. On success the
    /// target contains the finished image and only needs presentation.
    fn compose(&mut self, _target: u32, _scene: compute::Scene<'_>) -> Result<compute::Outcome, String> {
        Ok(compute::Outcome::Fallback)
    }

    /// Создаёт ресурс и привязывает к 3D-контексту. Возвращает его id.
    fn create_resource(&mut self, desc: ResourceDesc) -> Result<u32, String>;
    /// Удаляет ресурс (освобождает память на хосте).
    fn destroy_resource(&mut self, res: u32) -> Result<(), String>;
    /// Подключает гостевую память как хранилище ресурса.
    fn attach_backing(&mut self, res: u32, addr: u64, len: u32) -> Result<(), String>;
    /// Ставит в очередь копирование области backing → GPU.
    fn upload(&mut self, res: u32, x: u32, y: u32, w: u32, h: u32, offset: u64, stride: u32) -> Result<(), String>;
    /// Ставит в очередь поток команд virgl.
    fn submit(&mut self, cmds: &[u32]) -> Result<(), String>;
    /// Назначает ресурс изображением экрана.
    fn set_scanout(&mut self, res: u32, w: u32, h: u32) -> Result<(), String>;
    /// Ставит в очередь показ ресурса на экране.
    fn present(&mut self, res: u32, w: u32, h: u32) -> Result<(), String>;
    /// Ждёт исполнения всего поставленного.
    fn finish(&mut self) -> Result<(), String>;
}

/// Байт на вершину: 13 × vec4 float.
pub const VERTEX_BYTES: usize = shaders::UI_ATTRS as usize * 16;
/// A vertex is transmitted as 32-bit command words.
const VERTEX_WORDS: usize = VERTEX_BYTES / 4;
/// Number of command words occupied by the four vertices of one primitive.
const QUAD_WORDS: usize = 4 * VERTEX_WORDS;
/// Geometric coordinates occupy the first vec4 of each vertex.
const POSITION_WORDS: usize = 4;
/// Максимум примитивов за кадр.
pub const MAX_INSTANCES: usize = 8192;
/// Число вершинных буферов в пуле упорядоченных порций.
pub const VB_POOL: usize = 128;
/// Примитивов в одной порции вершин (4 вершины × 208 байт ≤ 32 КиБ).
pub const CHUNK_INSTANCES: usize = (32 * 1024) / (4 * VERTEX_BYTES);
const CHUNK_WORDS: usize = CHUNK_INSTANCES * QUAD_WORDS;
mod blur;
mod media;
pub mod compute;
mod damage;
mod pointer;
/// Сторона атласа спрайтов.
pub const SPRITE_ATLAS: u32 = 2048;
/// Maximum ordinary sprite scratch storage: 16 Ki pixels / 64 KiB.
const SPRITE_SCRATCH_LIMIT: usize = 16 * 1024;

// Handles объектов virgl (произвольные, уникальные в контексте).
const H_BLEND: u32 = 1;
const H_BLEND_COPY: u32 = 2;
const H_RAST: u32 = 3;
const H_DSA: u32 = 4;
const H_VE_UI: u32 = 5;
const H_VE_BLIT: u32 = 6;
const H_RAST_CLIPPED: u32 = 7;
const H_VS_UI: u32 = 10;
const H_FS_UI: u32 = 11;
const H_VS_BLIT: u32 = 12;
const H_FS_DOWN: u32 = 13;
const H_SURF_SCENE: u32 = 20;
const H_SURF_PYR: u32 = 21; // + 0..2
const H_VIEW_ATLAS: u32 = 30;
const H_VIEW_SPRITES: u32 = 31;
const H_VIEW_WALL: u32 = 33;
const H_VIEW_CAP: u32 = 34;
const H_VIEW_PYR: u32 = 35; // + 0..2
const H_VIEW_PREVIOUS_WALL: u32 = 38;
const H_SAMP_LINEAR: u32 = 40;

struct Shelf {
    y: u32,
    h: u32,
    x: u32,
}

/// Атлас спрайтов (запечённые векторные иконки и курсоры).
struct Sprites {
    /// Temporary contiguous raster for small paths; not part of GPU backing.
    scratch: Vec<u32>,
    pixels: Vec<u32>,
    shelves: Vec<Shelf>,
    next_y: u32,
    icon_limit: u32,
    media: Vec<media::Slot>,
    exhausted: bool,
    map: HashMap<u64, [u32; 4]>,
    dirty: Option<[u32; 4]>,
    resets: u32,
}

impl Sprites {
    fn new() -> Sprites {
        Self::with_pixels(vec![0u32; (SPRITE_ATLAS * SPRITE_ATLAS) as usize])
    }

    fn with_pixels(pixels: Vec<u32>) -> Sprites {
        Sprites {
            scratch: Vec::new(),
            pixels,
            shelves: Vec::new(),
            next_y: 0,
            icon_limit: SPRITE_ATLAS,
            media: Vec::new(),
            exhausted: false,
            map: HashMap::new(),
            dirty: None,
            resets: 0,
        }
    }

    fn alloc(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        let (w, h) = (w + 1, h + 1);
        if w > SPRITE_ATLAS || h > SPRITE_ATLAS {
            return None;
        }
        for s in self.shelves.iter_mut() {
            if h <= s.h && s.x + w <= SPRITE_ATLAS && h * 4 >= s.h * 3 {
                let p = (s.x, s.y);
                s.x += w;
                return Some(p);
            }
        }
        if self.next_y + h > self.icon_limit {
            self.exhausted = true;
            return None;
        }
        let y = self.next_y;
        self.next_y += h;
        self.shelves.push(Shelf { y, h, x: w });
        Some((0, y))
    }

    fn reset(&mut self) {
        self.shelves.clear();
        self.exhausted = false;
        self.next_y = 0;
        self.map.clear();
        self.resets += 1;
    }

    fn mark(&mut self, x: u32, y: u32, w: u32, h: u32) {
        let r = [x, y, x + w, y + h];
        self.dirty = Some(match self.dirty {
            None => r,
            Some(d) => [d[0].min(r[0]), d[1].min(r[1]), d[2].max(r[2]), d[3].max(r[3])],
        });
    }
}

/// Reserves exactly `len` pixels for one complete overwrite by the rasterizer.
///
/// `reusable` is private to the sprite cache. It lazily acquires at most
/// `SPRITE_SCRATCH_LIMIT` pixels and does not shrink between frames.
/// `fallback` is a caller-owned temporary used for larger sprites. Returns
/// the prefix to rasterize without exposing stale pixels outside that prefix.
fn prepare_sprite_scratch<'a>(
    reusable: &'a mut Vec<u32>, fallback: &'a mut Vec<u32>, len: usize,
) -> &'a mut [u32] {
    if len <= SPRITE_SCRATCH_LIMIT {
        if len > reusable.len() {
            reusable.reserve_exact(len - reusable.len());
            reusable.resize(len, 0);
        }
        &mut reusable[..len]
    } else {
        fallback.resize(len, 0);
        fallback
    }
}

fn hash_f32s(h: &mut u64, vals: &[f32]) {
    for v in vals {
        *h ^= v.to_bits() as u64;
        *h = h.wrapping_mul(0x0100_0000_01b3);
    }
}

/// Ресурсы, зависящие от размера экрана.
struct Targets {
    scene: u32,
    cap: u32,
    pyr: [u32; 3],
    wall_res: u32,
    wall: Vec<u32>,
}

/// Статистика последнего кадра.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuStats {
    /// The compute compositor produced this frame.
    pub computed: bool,
    /// An identical frame required no transfer or scanout flush.
    pub unchanged: bool,
    /// True if only the previous and current pointer footprints were touched.
    pub pointer_only: bool,
    /// Нарисовано примитивов.
    pub instances: usize,
    /// Снимков стекла (пирамид блюра).
    pub captures: usize,
    /// Спрайтов запечено в этом кадре.
    pub baked: usize,
    /// Байт вершин отправлено.
    pub vertex_bytes: usize,
    /// Number of 32-bit words in the draw command buffer, including vertices.
    pub command_words: usize,
    /// Source pixels copied for all glass captures in this frame.
    pub capture_pixels: usize,
    /// Target pixels covered by all downsample passes, after scissoring.
    pub blur_pixels: usize,
    /// Время растеризации обоев, мс (если задан `clock`).
    pub wall_ms: f32,
    /// Время запекания спрайтов, мс.
    pub bake_ms: f32,
    /// Guest time spent packing vertices and encoding commands, in ms.
    pub encode_ms: f32,
    /// Guest CPU time in submit and flush; descriptor pressure can block here.
    pub queue_ms: f32,
    /// Guest CPU time in the final kick or drain, not a display timestamp.
    pub finish_ms: f32,
    /// Guest wall time for submit, flush and finish together, in milliseconds.
    pub submit_ms: f32,
}

// Reject invalid or impractical scanout modes before allocating resources.
// The pixel cap admits both orientations of 4K UHD and DCI.
fn checked_pixels(width: u32, height: u32) -> Result<usize, String> {
    match width.checked_mul(height) {
        Some(n) if n != 0 && width <= 8192 && height <= 8192 && n <= 4096 * 2160 => Ok(n as usize),
        _ => Err(String::from("unsupported scanout size")),
    }
}

#[derive(Clone, Copy)]
struct WallMix {
    from: u32,
    start: u16,
    weight: u16,
}

struct Prepared {
    wall_changed: bool,
    glyph_dirty: Option<[u32; 4]>,
    compare: bool,
    split: Option<usize>,
}

/// Рендерер интерфейса на GPU через virgl.
pub struct GpuRenderer {
    w: u32,
    h: u32,
    res_scene: u32,
    res_cap: u32,
    /// Уровни пирамиды размытия (1/2, 1/4, 1/8) — держим id для диагностики.
    #[allow(dead_code)]
    res_pyr: [u32; 3],
    res_wall: u32,
    res_atlas: u32,
    res_sprites: u32,
    /// Пул вершинных буферов по 32 КиБ: каждая порция кадра — в свой буфер.
    res_vbufs: Vec<u32>,
    res_ibuf: u32,
    res_blit: u32,
    // Mirror each GPU resource independently. A change in batch boundaries
    // must not associate the tail of one buffer with the next resource.
    vbuf: Vec<u32>,
    valid_words: [usize; VB_POOL],
    ibuf: Vec<u32>,
    blit: Vec<f32>,
    wall: Vec<u32>,
    wall_key: u32,
    previous_wall: Option<(u32, u32)>,
    wall_fade: orbita_ui::gfx::dissolve::Dissolve,
    wall_mix: Option<WallMix>,
    compute_last: bool,
    glyph_retry: bool,
    wall_view: u32,
    wall_changes: (u32, u32),
    standby_upload: bool,
    sprites: Sprites,
    atlas_gen: u32,
    enc: Encoder,
    insts: Vec<Instance>,
    /// Cached storage for one frame's ordered draw and capture ranges.
    ranges: Vec<(usize, usize, bool)>,
    underlay: Option<pointer::Underlay>,
    /// Статистика последнего кадра.
    pub stats: GpuStats,
    /// Снимать фон для стекла (выключено — стекло без размытия).
    pub blur: bool,
    /// Часы для замеров фаз кадра (секунды), необязательно.
    pub clock: Option<fn() -> f64>,
}

fn map_err(e: String) -> String {
    e
}

impl GpuRenderer {
    /// Создаёт ресурсы и объекты состояния на GPU.
    ///
    /// Принимает: устройство, размер экрана и атлас глифов (его память
    /// становится хранилищем текстуры атласа — без копий).
    pub fn new(dev: &mut dyn GpuDevice, w: u32, h: u32, atlas: &Atlas) -> Result<GpuRenderer, String> {
        let tex = |format, bind, w, h| ResourceDesc { target: 2, format, bind, width: w, height: h };
        let t = Self::create_targets(dev, w, h)?;
        let (res_scene, res_cap, res_pyr, res_wall, wall) = (t.scene, t.cap, t.pyr, t.wall_res, t.wall);
        let res_atlas = dev.create_resource(tex(fmt::R8_UNORM, bind::SAMPLER_VIEW, ATLAS_SIZE, ATLAS_SIZE))?;
        let res_sprites = dev.create_resource(tex(fmt::B8G8R8A8_UNORM, bind::SAMPLER_VIEW, SPRITE_ATLAS, SPRITE_ATLAS))?;
        let mut res_vbufs = Vec::with_capacity(VB_POOL);
        for _ in 0..VB_POOL {
            res_vbufs.push(dev.create_resource(ResourceDesc {
                target: 0,
                format: fmt::R8_UNORM,
                bind: bind::VERTEX_BUFFER,
                width: (CHUNK_INSTANCES * 4 * VERTEX_BYTES) as u32,
                height: 1,
            })?);
        }
        let ibytes = MAX_INSTANCES * 6 * 4;
        let res_ibuf = dev.create_resource(ResourceDesc { target: 0, format: fmt::R8_UNORM, bind: bind::INDEX_BUFFER, width: ibytes as u32, height: 1 })?;
        let res_blit = dev.create_resource(ResourceDesc { target: 0, format: fmt::R8_UNORM, bind: bind::VERTEX_BUFFER, width: 96, height: 1 })?;

        let vbuf = vec![0u32; VB_POOL * CHUNK_WORDS];
        let mut ibuf = vec![0u32; MAX_INSTANCES * 6];
        for i in 0..MAX_INSTANCES {
            let b = (i * 4) as u32;
            ibuf[i * 6..i * 6 + 6].copy_from_slice(&[b, b + 1, b + 2, b + 2, b + 1, b + 3]);
        }
        // Полноэкранный квад: (ndc.x, ndc.y, u, v).
        // NDC y=-1 соответствует строке 0 текстуры (v=0) — как и в UI-проходе.
        let blit = vec![
            -1.0, -1.0, 0.0, 0.0, 1.0, -1.0, 1.0, 0.0, -1.0, 1.0, 0.0, 1.0, //
            -1.0, 1.0, 0.0, 1.0, 1.0, -1.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0f32,
        ];
        let sprites = Sprites::new();
        dev.attach_backing(res_ibuf, ibuf.as_ptr() as u64, (ibuf.len() * 4) as u32)?;
        dev.attach_backing(res_blit, blit.as_ptr() as u64, 96)?;
        dev.attach_backing(res_atlas, atlas.pixels.as_ptr() as u64, atlas.pixels.len() as u32)?;
        dev.attach_backing(res_sprites, sprites.pixels.as_ptr() as u64, (sprites.pixels.len() * 4) as u32)?;
        dev.upload(res_ibuf, 0, 0, (ibuf.len() * 4) as u32, 1, 0, 0)?;
        dev.upload(res_blit, 0, 0, 96, 1, 0, 0)?;
        let mut e = Encoder::new();
        e.blend_premultiplied(H_BLEND);
        e.blend_opaque(H_BLEND_COPY);
        e.rasterizer(H_RAST);
        e.rasterizer_with_scissor(H_RAST_CLIPPED, true);
        e.dsa_off(H_DSA);
        e.vertex_elements_vec4(H_VE_UI, shaders::UI_ATTRS);
        e.vertex_elements_vec4(H_VE_BLIT, 1);
        e.shader(H_VS_UI, SHADER_VERTEX, &shaders::ui_vertex());
        e.shader(H_FS_UI, SHADER_FRAGMENT, &shaders::ui_fragment());
        e.shader(H_VS_BLIT, SHADER_VERTEX, &shaders::blit_vertex());
        e.shader(H_FS_DOWN, SHADER_FRAGMENT, &shaders::downsample_fragment());
        Self::encode_target_objects(&mut e, res_scene, res_cap, res_pyr, res_wall);
        e.sampler_view(H_VIEW_ATLAS, res_atlas, fmt::R8_UNORM);
        e.sampler_view(H_VIEW_SPRITES, res_sprites, fmt::B8G8R8A8_UNORM);
        e.sampler_state(H_SAMP_LINEAR, true);
        e.bind_object(obj::RASTERIZER, H_RAST);
        e.bind_object(obj::DSA, H_DSA);
        e.framebuffer(H_SURF_SCENE);
        e.viewport(w as f32, h as f32);
        e.clear_color([0.12, 0.12, 0.12, 1.0]);
        dev.submit(&e.buf)?;
        dev.finish().map_err(map_err)?;
        dev.set_scanout(res_scene, w, h)?;

        Ok(GpuRenderer {
            w,
            h,
            res_scene,
            res_cap,
            res_pyr,
            res_wall,
            res_atlas,
            res_sprites,
            res_vbufs,
            res_ibuf,
            res_blit,
            vbuf,
            ibuf,
            blit,
            ..Self::scene_cache(w, h, wall, sprites)
        })
    }

    // A compute-only canvas needs the same glyph and path cache, without
    // allocating a GL context, a pyramid of targets or a vertex pool.
    fn scene_cache(w: u32, h: u32, wall: Vec<u32>, sprites: Sprites) -> Self {
        Self {
            w, h, wall, sprites,
            res_scene: 0, res_cap: 0, res_pyr: [0; 3], res_wall: 0,
            res_atlas: 0, res_sprites: 0, res_ibuf: 0, res_blit: 0,
            res_vbufs: Vec::new(), vbuf: Vec::new(), ibuf: Vec::new(), blit: Vec::new(),
            valid_words: [0; VB_POOL],
            wall_key: 0,
            previous_wall: None,
            wall_fade: Default::default(),
            wall_mix: None,
            compute_last: false,
            glyph_retry: false,
            wall_view: H_VIEW_WALL,
            wall_changes: (0, 0),
            standby_upload: false,
            atlas_gen: 0,
            enc: Encoder::new(),
            insts: Vec::new(),
            ranges: Vec::new(),
            underlay: None,
            stats: GpuStats::default(),
            blur: true,
            clock: None,
        }
    }

    /// Создаёт ресурсы, зависящие от размера экрана: сцену (scanout),
    /// копию для стекла, пирамиду 1/2·1/4·1/8 и текстуру обоев.
    fn create_targets(dev: &mut dyn GpuDevice, w: u32, h: u32) -> Result<Targets, String> {
        let pixels = checked_pixels(w, h)?;
        let tex = |format, bind, w, h| ResourceDesc { target: 2, format, bind, width: w, height: h };
        let rt = bind::RENDER_TARGET | bind::SAMPLER_VIEW;
        let scene = dev.create_resource(tex(fmt::B8G8R8A8_UNORM, rt | bind::SCANOUT, w, h))?;
        let cap = dev.create_resource(tex(fmt::B8G8R8A8_UNORM, rt, w, h))?;
        let mut pyr = [0u32; 3];
        for (i, r) in pyr.iter_mut().enumerate() {
            let k = 2u32 << i;
            *r = dev.create_resource(tex(fmt::B8G8R8A8_UNORM, rt, (w / k).max(1), (h / k).max(1)))?;
        }
        let wall_res = dev.create_resource(tex(fmt::B8G8R8A8_UNORM, bind::SAMPLER_VIEW, w, h))?;
        let wall = vec![0u32; pixels];
        dev.attach_backing(wall_res, wall.as_ptr() as u64, (wall.len() * 4) as u32)?;
        Ok(Targets { scene, cap, pyr, wall_res, wall })
    }

    /// Поверхности и представления для ресурсов-целей.
    fn encode_target_objects(e: &mut Encoder, scene: u32, cap: u32, pyr: [u32; 3], wall: u32) {
        e.surface(H_SURF_SCENE, scene, fmt::B8G8R8A8_UNORM);
        for i in 0..3 {
            e.surface(H_SURF_PYR + i as u32, pyr[i], fmt::B8G8R8A8_UNORM);
            e.sampler_view(H_VIEW_PYR + i as u32, pyr[i], fmt::B8G8R8A8_UNORM);
        }
        e.sampler_view(H_VIEW_WALL, wall, fmt::B8G8R8A8_UNORM);
        e.sampler_view(H_VIEW_CAP, cap, fmt::B8G8R8A8_UNORM);
    }

    /// Меняет разрешение: пересоздаёт цели рендера и назначает новый scanout.
    ///
    /// Вызывается, когда окно QEMU (или монитор) сменило размер.
    pub fn resize(&mut self, dev: &mut dyn GpuDevice, w: u32, h: u32) -> Result<(), String> {
        self.finish_standby(dev)?;
        if (w, h) == (self.w, self.h) || w == 0 || h == 0 {
            return Ok(());
        }
        self.underlay = None;
        let t = Self::create_targets(dev, w, h)?;
        let mut e = Encoder::new();
        e.destroy_object(obj::SURFACE, H_SURF_SCENE);
        for i in 0..3 {
            e.destroy_object(obj::SURFACE, H_SURF_PYR + i);
            e.destroy_object(obj::SAMPLER_VIEW, H_VIEW_PYR + i);
        }
        e.destroy_object(obj::SAMPLER_VIEW, H_VIEW_WALL);
        if self.previous_wall.is_some() {
            e.destroy_object(obj::SAMPLER_VIEW, H_VIEW_PREVIOUS_WALL);
        }
        e.destroy_object(obj::SAMPLER_VIEW, H_VIEW_CAP);
        Self::encode_target_objects(&mut e, t.scene, t.cap, t.pyr, t.wall_res);
        dev.submit(&e.buf)?;
        dev.finish()?;
        dev.set_scanout(t.scene, w, h)?;
        for old in [self.res_scene, self.res_cap, self.res_pyr[0], self.res_pyr[1], self.res_pyr[2], self.res_wall] {
            let _ = dev.destroy_resource(old);
        }
        self.res_scene = t.scene;
        self.res_cap = t.cap;
        self.res_pyr = t.pyr;
        self.res_wall = t.wall_res;
        self.wall = t.wall;
        if let Some((resource, _)) = self.previous_wall.take() {
            let _ = dev.destroy_resource(resource);
        }
        self.wall_view = H_VIEW_WALL;
        self.wall_key = 0;
        self.valid_words.fill(0);
        self.wall_fade.discard();
        self.wall_mix = None;
        self.compute_last = false;
        self.w = w;
        self.h = h;
        Ok(())
    }

    /// Размер экрана.
    pub fn size(&self) -> (u32, u32) {
        (self.w, self.h)
    }

    /// Return wallpaper uploads and switches to an already resident texture
    /// since the previous call. Unchanged frames increment neither count.
    pub fn take_wall_changes(&mut self) -> (u32, u32) {
        core::mem::take(&mut self.wall_changes)
    }

    /// Only fill an empty second slot. Never evict a user's previous wallpaper
    /// or speculate against a frame that has not yet reached the renderer.
    pub fn can_prepare_wallpaper(&self, active: u32) -> bool {
        active != 0 && active == self.wall_key && self.wall_view == H_VIEW_WALL
            && self.previous_wall.is_none() && !self.standby_upload
            && !self.compute_last && self.wall_mix.is_none() && !self.wall_fade.active()
    }

    fn finish_standby(&mut self, dev: &mut dyn GpuDevice) -> Result<(), String> {
        if self.standby_upload {
            dev.finish()?;
            self.standby_upload = false;
        }
        Ok(())
    }

    /// Install a second procedural background during idle time without
    /// presenting another scene. Copy the active GPU texture before replacing
    /// the upload surface. The original theme remains selected throughout.
    /// A failed fence must be drained before reusing or resizing the backing.
    pub fn prepare_wallpaper(
        &mut self, dev: &mut dyn GpuDevice, active: u32, next: PreparedWallpaper,
    ) -> Result<bool, String> {
        if !self.can_prepare_wallpaper(active) || next.key() == active {
            return Ok(false);
        }
        let Some(pixels) = next.pixels(self.w, self.h) else { return Ok(false); };
        self.save_wall(dev)?;
        if self.previous_wall.is_none() {
            return Ok(false);
        }
        self.wall_view = H_VIEW_PREVIOUS_WALL;
        self.wall_key = 0;
        self.wall.copy_from_slice(pixels);
        let target = next.key();
        drop(next);
        if let Err(error) = dev.upload(self.res_wall, 0, 0, self.w, self.h, 0, self.w * 4) {
            self.invalidate_uploads();
            return Err(error);
        }
        self.standby_upload = true;
        if let Err(error) = self.finish_standby(dev) {
            self.invalidate_uploads();
            return Err(error);
        }
        self.wall_key = target;
        Ok(true)
    }

    // The primary is the only wallpaper texture backed by guest RAM.
    // Before replacing a visible primary, keep a device-local copy. Both
    // commands travel down the same ordered queue. A second replacement
    // while sampling the copy must leave that copy intact.
    fn save_wall(&mut self, dev: &mut dyn GpuDevice) -> Result<(), String> {
        if self.wall_view != H_VIEW_WALL || self.wall_key == 0 {
            return Ok(());
        }
        let mut e = Encoder::new();
        let resource = if let Some((res, key)) = &mut self.previous_wall {
            *key = 0;
            *res
        } else {
            let Ok(id) = dev.create_resource(ResourceDesc {
                target: 2, format: fmt::B8G8R8A8_UNORM, bind: bind::SAMPLER_VIEW,
                width: self.w, height: self.h,
            }) else {
                // No spare video memory. Rendering with just the upload
                // surface remains valid, including on a later resize.
                return Ok(());
            };
            e.sampler_view(H_VIEW_PREVIOUS_WALL, id, fmt::B8G8R8A8_UNORM);
            id
        };
        e.copy_region(resource, 0, 0, self.res_wall, 0, 0, self.w, self.h);
        if let Err(error) = dev.submit(&e.buf) {
            if self.previous_wall.is_none() {
                let _ = dev.destroy_resource(resource);
            }
            return Err(error);
        }
        self.previous_wall = Some((resource, self.wall_key));
        Ok(())
    }

    // Resolve a scene key before baking any vertices. VirGL can interpolate
    // its two resident textures directly. Compute and single-texture devices
    // keep pinned guest addresses and blend only during a visible dissolve.
    fn select_wall(
        &mut self, dev: Option<&mut dyn GpuDevice>, frame: &Frame, atlas: &Atlas,
    ) -> Result<bool, String> {
        if frame.fresh_background {
            // Never let an outgoing desktop appear beneath another session.
            self.wall_mix = None;
            self.wall_key = 0;
            self.wall_view = H_VIEW_WALL;
            self.sprites.map.clear();
            self.sprites.media.clear();
            self.sprites.shelves.clear();
            self.sprites.next_y = 0;
            self.wall_fade.discard();
            if let Some((_, key)) = &mut self.previous_wall { *key = 0; }
        }
        let Some(batch) = frame.batches.iter().find(|batch| batch.cache_key != 0) else {
            self.wall_mix = None;
            if self.wall_fade.active() { self.wall_key = 0; }
            self.wall_fade.discard();
            return Ok(false);
        };
        let selected = if self.wall_view == H_VIEW_WALL { self.wall_key }
            else { self.previous_wall.map_or(0, |(_, key)| key) };
        let key = batch.cache_key;
        let fraction = frame.background_fraction.unwrap_or(256).min(256);
        let mut changed = false;
        if selected != key {
            let fading = selected != 0 && !frame.fresh_background && fraction < 256;
            let old = self.wall_mix.take();
            let resident = if key == self.wall_key {
                Some(H_VIEW_WALL)
            } else if self.previous_wall.is_some_and(|(_, cached)| cached == key) {
                Some(H_VIEW_PREVIOUS_WALL)
            } else {
                None
            };
            if let Some(view) = resident {
                // A reversal begins at the exact mix visible in the last frame.
                if fading {
                    let start = old.filter(|m| m.from == view).map_or(0, |m| 256 - m.weight);
                    self.wall_mix = Some(WallMix { from: self.wall_view, start, weight: start });
                }
                self.wall_changes.1 += 1;
                self.wall_view = view;
            } else {
                if !self.compute_last && !self.wall_fade.active() && !frame.fresh_background
                    && let Some(dev) = dev
                {
                    self.save_wall(dev)?;
                }
                let saved = !self.compute_last && !self.wall_fade.active()
                    && self.previous_wall.is_some_and(|(_, previous)| previous == selected);
                let mut next = Vec::new();
                let staging = fading && !saved && self.wall_view == H_VIEW_WALL
                    && next.try_reserve_exact(self.wall.len()).is_ok();
                if staging { next.resize(self.wall.len(), 0); }
                rasterize_range(frame, atlas, batch.start as usize, batch.end as usize,
                    if staging { &mut next } else { &mut self.wall }, self.w, self.h);
                if staging {
                    self.wall_fade.begin(next);
                } else {
                    self.wall_fade.discard();
                    changed = true;
                    if fading && saved {
                        self.wall_mix = Some(WallMix { from: H_VIEW_PREVIOUS_WALL, start: 0, weight: 0 });
                    }
                }
                self.wall_key = key;
                self.wall_view = H_VIEW_WALL;
            }
        }
        if fraction == 256 {
            self.wall_mix = None;
        } else if let Some(mix) = &mut self.wall_mix {
            let delta = u32::from(256 - mix.start) * u32::from(fraction);
            mix.weight = mix.weight.max(mix.start + ((delta + 128) >> 8) as u16);
        }
        changed |= self.wall_fade.advance(&mut self.wall, frame.background_fraction);
        Ok(changed)
    }


    fn invalidate_uploads(&mut self) {
        self.glyph_retry = true;
        self.wall_fade.discard();
        self.wall_mix = None;
        self.wall_view = H_VIEW_WALL;
        self.compute_last = false;
        self.sprites.mark(0, 0, SPRITE_ATLAS, SPRITE_ATLAS);
        self.underlay = None;
        self.valid_words.fill(0);
        self.wall_key = 0;
        if let Some((_, key)) = &mut self.previous_wall {
            *key = 0;
        }
    }

    /// Состояние для отрисовки примитивов интерфейса в сцену.
    fn ui_state(&mut self) {
        let (w, h) = (self.w as f32, self.h as f32);
        let e = &mut self.enc;
        e.framebuffer(H_SURF_SCENE);
        e.viewport(w, h);
        e.bind_object(obj::BLEND, H_BLEND);
        e.bind_object(obj::VERTEX_ELEMENTS, H_VE_UI);
        e.bind_shader(H_VS_UI, SHADER_VERTEX);
        e.bind_shader(H_FS_UI, SHADER_FRAGMENT);
        e.index_buffer(self.res_ibuf);
        e.set_sampler_views(SHADER_FRAGMENT, 0, &[H_VIEW_ATLAS, H_VIEW_SPRITES, H_VIEW_PYR + 2, self.wall_view,
            self.wall_mix.map_or(self.wall_view, |m| m.from)]);
        e.bind_sampler_states(SHADER_FRAGMENT, 0, &[H_SAMP_LINEAR; 5]);
        e.constants(SHADER_VERTEX, &[2.0 / w, 2.0 / h, -1.0, -1.0]);
        e.constants(SHADER_FRAGMENT, &[1.0 / w, 1.0 / h, 8.0 / w, 8.0 / h]);
    }

    /// Снимок сцены и пирамида размытия 1/2 → 1/4 → 1/8.
    fn capture(&mut self, regions: Option<blur::Regions>) {
        let (w, h) = (self.w, self.h);
        let e = &mut self.enc;
        let [x, y, right, bottom] = regions.map_or([0, 0, w, h], |r| r[0]);
        e.copy_region(self.res_cap, x, y, self.res_scene, x, y, right - x, bottom - y);
        self.stats.capture_pixels += (right - x) as usize * (bottom - y) as usize;
        if regions.is_some() {
            e.bind_object(obj::RASTERIZER, H_RAST_CLIPPED);
        }
        e.bind_object(obj::BLEND, H_BLEND_COPY);
        e.bind_object(obj::VERTEX_ELEMENTS, H_VE_BLIT);
        e.bind_shader(H_VS_BLIT, SHADER_VERTEX);
        e.bind_shader(H_FS_DOWN, SHADER_FRAGMENT);
        e.vertex_buffer(16, 0, self.res_blit);
        e.bind_sampler_states(SHADER_FRAGMENT, 0, &[H_SAMP_LINEAR]);
        let mut src_view = H_VIEW_CAP;
        let (mut sw, mut sh) = (w, h);
        for i in 0..3u32 {
            let k = 2u32 << i;
            let (dw, dh) = ((w / k).max(1), (h / k).max(1));
            e.framebuffer(H_SURF_PYR + i);
            e.viewport(dw as f32, dh as f32);
            if let Some(bounds) = regions {
                let target @ [l, t, r, b] = bounds[i as usize + 1];
                e.scissor(target);
                self.stats.blur_pixels += (r - l) as usize * (b - t) as usize;
            } else {
                self.stats.blur_pixels += dw as usize * dh as usize;
            }
            e.set_sampler_views(SHADER_FRAGMENT, 0, &[src_view]);
            e.constants(SHADER_FRAGMENT, &[1.0 / sw as f32, 1.0 / sh as f32, 0.0, 0.0]);
            e.draw(0, 6, false);
            src_view = H_VIEW_PYR + i;
            sw = dw;
            sh = dh;
        }
        if regions.is_some() {
            e.bind_object(obj::RASTERIZER, H_RAST);
        }
        self.stats.captures += 1;
    }

    /// Ключ кэша спрайта: геометрия и цвет пути без абсолютного положения
    /// и без общей прозрачности.
    fn sprite_key(inst: &Instance, segs: &[[f32; 4]], dx: f32, dy: f32, alpha_k: f32) -> u64 {
        let mut i = *inst;
        i.rect[0] -= dx;
        i.rect[1] -= dy;
        i.uv[0] -= dx;
        i.uv[1] -= dy;
        if i.grad0[0] == 0.0 {
            // A solid fill has no gradient origin. Translating its unused
            // zeroes makes every pointer position look like a new sprite.
            i.grad0 = [0.0; 4];
            i.grad1 = [0.0; 4];
            // A path is shaded in its local UV transform. The bounding
            // box only determines the integer texture extent. Retaining
            // its fractional origin here picks up floating-point drift
            // as an icon crosses e.g. x=64, x=128, ... .
            i.rect[0] = libm::ceilf(inst.rect[0] + inst.rect[2]) - dx;
            i.rect[1] = libm::ceilf(inst.rect[1] + inst.rect[3]) - dy;
        } else {
            i.grad0[1] -= dx;
            i.grad0[2] -= dy;
            if i.grad0[0] == 1.0 {
                i.grad1[0] -= dx;
                i.grad1[1] -= dy;
            }
        }
        i.clip = [0.0; 4];
        i.extra[0] = 0.0;
        i.seg = [0.0; 4];
        for c in [&mut i.color0, &mut i.color1, &mut i.color2] {
            c[3] *= alpha_k;
        }
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for f in [&i.rect, &i.radii, &i.color0, &i.color1, &i.color2, &i.params, &i.grad0, &i.grad1, &i.extra, &i.uv] {
            hash_f32s(&mut h, f);
        }
        let s = inst.seg[0] as usize;
        let n = inst.seg[1] as usize;
        for seg in segs.iter().skip(s).take(n) {
            hash_f32s(&mut h, seg);
        }
        h
    }

    /// Превращает путь в спрайт (запекая при первом появлении).
    fn path_to_sprite(&mut self, inst: &Instance, frame: &Frame, atlas: &Atlas) -> Option<Instance> {
        // Квантуем дробную позицию до 1/4 пикселя — меньше вариантов в кэше.
        // Anchor solid layers to their common icon transform so every
        // layer gets the same subpixel phase, including on a HiDPI screen.
        let origin = if inst.grad0[0] == 0.0 { inst.uv } else { inst.rect };
        let fx = origin[0] - libm::floorf(origin[0]);
        let fy = origin[1] - libm::floorf(origin[1]);
        let sx = libm::roundf(fx * 4.0) / 4.0 - fx;
        let sy = libm::roundf(fy * 4.0) / 4.0 - fy;
        let mut p = *inst;
        for (x, y) in [(0usize, 1usize)] {
            p.rect[x] += sx;
            p.rect[y] += sy;
            p.uv[x] += sx;
            p.uv[y] += sy;
        }
        if p.grad0[0] != 0.0 {
            p.grad0[1] += sx;
            p.grad0[2] += sy;
        }
        if p.grad0[0] == 1.0 {
            p.grad1[0] += sx;
            p.grad1[1] += sy;
        }
        // Общая прозрачность выносится в множитель спрайта.
        let amax = p.color0[3].max(p.color1[3]).max(p.color2[3]);
        if amax <= 0.002 {
            return None;
        }
        let k = 1.0 / amax;
        for c in [&mut p.color0, &mut p.color1, &mut p.color2] {
            c[3] = (c[3] * k).min(1.0);
        }
        let x0 = libm::floorf(p.rect[0]) as i32 - 1;
        let y0 = libm::floorf(p.rect[1]) as i32 - 1;
        let w = (libm::ceilf(p.rect[0] + p.rect[2]) as i32 + 1 - x0).max(1) as u32;
        let h = (libm::ceilf(p.rect[1] + p.rect[3]) as i32 + 1 - y0).max(1) as u32;
        let key = Self::sprite_key(&p, &frame.segments, x0 as f32, y0 as f32, 1.0);
        let region = match self.sprites.map.get(&key) {
            Some(r) => *r,
            None => {
                let pos = self.sprites.alloc(w, h)?;
                let len = (w * h) as usize;
                let mut fallback = Vec::new();
                let tmp = prepare_sprite_scratch(&mut self.sprites.scratch, &mut fallback, len);
                rasterize_sprite(&p, &frame.segments, atlas, x0, y0, w, h, tmp);
                for row in 0..h {
                    let dst = ((pos.1 + row) * SPRITE_ATLAS + pos.0) as usize;
                    self.sprites.pixels[dst..dst + w as usize].copy_from_slice(&tmp[(row * w) as usize..((row + 1) * w) as usize]);
                }
                self.sprites.mark(pos.0, pos.1, w, h);
                self.stats.baked += 1;
                let r = [pos.0, pos.1, w, h];
                self.sprites.map.insert(key, r);
                r
            }
        };
        let inv = 1.0 / SPRITE_ATLAS as f32;
        let mut s = Instance::default();
        s.rect = [x0 as f32 - sx, y0 as f32 - sy, w as f32, h as f32];
        s.uv = [region[0] as f32 * inv, region[1] as f32 * inv, (region[0] + region[2]) as f32 * inv, (region[1] + region[3]) as f32 * inv];
        s.color0 = [1.0, 1.0, 1.0, amax];
        s.params[0] = 3.0;
        s.clip = inst.clip;
        s.extra[0] = inst.extra[0];
        s.extra[1] = 1.0;
        Some(s)
    }

    fn preview_sprite(&mut self, inst: &Instance, photo: &orbita_ui::gfx::PreviewDraw) -> Option<Instance> {
        let [x,y,width,height] = photo.card;
        if !(1..=8192).contains(&width) || !(1..=8192).contains(&height) { return None; }
        let region = if media::needs_slot(photo) {
            let (region, baked) = self.sprites.stream(photo)?;
            self.stats.baked += usize::from(baked);
            region
        } else {
            self.thumbnail(photo)?
        };
        let inv = 1.0 / SPRITE_ATLAS as f32;
        let mut s = Instance::default();
        s.rect = [x as f32 + inst.uv[0], y as f32 + inst.uv[1], width as f32, height as f32];
        s.uv = [region[0] as f32 * inv, region[1] as f32 * inv, (region[0] + region[2]) as f32 * inv, (region[1] + region[3]) as f32 * inv];
        // Parent opacity is per draw. Reuse the uploaded texture as the
        // window fades in or out, just as when it moves.
        s.color0 = [1.0, 1.0, 1.0, inst.color0[3]];
        s.params[0] = 3.0;
        s.clip = inst.clip;
        s.extra[0] = inst.extra[0];
        s.extra[1] = 1.0;
        Some(s)
    }

    fn thumbnail(&mut self, photo: &orbita_ui::gfx::PreviewDraw) -> Option<[u32; 4]> {
        let [_, _, width, height] = photo.card;
        let (w,h) = (width as u32,height as u32);
        let key = (photo.identity as u64).wrapping_mul(0x9e3779b97f4a7c15)
            ^ (u64::from(w)<<32) ^ (u64::from(h)<<16) ^ u64::from(photo.radius) ^ 0xdd27877afad48102;
        let region = match self.sprites.map.get(&key) {
            Some(r) => *r,
            None => {
                let pos = self.sprites.alloc(w, h)?;
                let len = (w * h) as usize;
                let mut fallback = Vec::new();
                let tmp = prepare_sprite_scratch(&mut self.sprites.scratch, &mut fallback, len);
                tmp.fill(0);
                let local = [0,0,w as i32,h as i32];
                if !photo.image.blit_rounded_preview(tmp,(w as usize,h as usize,w as usize),local,local,photo.radius) {
                    return None;
                }
                for row in 0..h {
                    let dst = ((pos.1 + row) * SPRITE_ATLAS + pos.0) as usize;
                    self.sprites.pixels[dst..dst + w as usize].copy_from_slice(&tmp[(row * w) as usize..((row + 1) * w) as usize]);
                }
                self.sprites.mark(pos.0, pos.1, w, h);
                self.stats.baked += 1;
                let r = [pos.0, pos.1, w, h];
                self.sprites.map.insert(key, r);
                r
            }
        };
        Some(region)
    }

    fn bake(
        &mut self, dev: Option<&mut dyn GpuDevice>, frame: &Frame, atlas: &mut Atlas,
        cursor: Option<usize>, mut compare: bool,
    ) -> Result<Prepared, String> {
        self.stats = GpuStats::default();
        let clk = self.clock;
        let t = || clk.map(|f| f()).unwrap_or(0.0);
        let t_wall = t();
        let full = [0.0, 0.0, self.w as f32, self.h as f32];

        let previous_view = self.wall_view;
        let wall_changed = self.select_wall(dev, frame, atlas)?;
        compare &= !wall_changed && previous_view == self.wall_view && !frame.fresh_background;
        self.stats.wall_ms = ((t() - t_wall) * 1000.0) as f32;

        // Defer transfers until we know which backend accepted this frame.
        let gen_changed = atlas.generation != self.atlas_gen;
        let dirty = atlas.take_dirty();
        let glyph_dirty = if self.glyph_retry || gen_changed {
            Some([0, 0, ATLAS_SIZE, ATLAS_SIZE])
        } else { dirty };
        self.atlas_gen = atlas.generation;
        self.glyph_retry = glyph_dirty.is_some();
        compare &= glyph_dirty.is_none();

        // 3. Список примитивов для GPU (пути → спрайты, обои → картинка).
        let t_bake = t();
        self.sprites.prepare_media(&frame.previews);
        let mut split = None;
        for attempt in 0..2 {
            self.sprites.exhausted = false;
            let mut insts = pointer::Overwrite::begin(core::mem::take(&mut self.insts), compare);
            let mut ranges = pointer::Overwrite::begin(core::mem::take(&mut self.ranges), compare);
            split = None;
            for b in &frame.batches {
                let start = insts.len();
                if b.cache_key != 0 {
                    let mut img = Instance::default();
                    img.rect = full;
                    img.uv = [0.0, 0.0, 1.0, 1.0];
                    img.color0 = [1.0; 4];
                    if let Some(mix) = self.wall_mix {
                        img.color0[3] = f32::from(mix.weight) / 256.;
                    }
                    img.params[0] = 6.0;
                    img.clip = [0.0, 0.0, self.w as f32, self.h as f32];
                    img.extra[1] = 1.0;
                    insts.push(img);
                } else {
                    for (i,inst) in frame.instances[b.start as usize..b.end as usize].iter().enumerate() {
                        if insts.len() >= MAX_INSTANCES {
                            break;
                        }
                        let raw = b.start as usize + i;
                        if cursor == Some(raw) {
                            split = Some(insts.len());
                            compare &= insts.prefix_matches();
                        }
                        if let Ok(index) = frame.previews.binary_search_by_key(&raw, |p| p.position) {
                            insts.push(self.preview_sprite(inst,&frame.previews[index]).unwrap_or(*inst));
                        } else if inst.params[0] as u32 == Kind::Path as u32 {
                            if let Some(s) = self.path_to_sprite(inst, frame, atlas) {
                                insts.push(s);
                            }
                        } else if !self.blur && inst.params[0] == Kind::Backdrop as u32 as f32 {
                            if inst.params[2] > 0. {
                                insts.push(unfiltered_lens(inst));
                            }
                        } else {
                            insts.push(*inst);
                        }
                    }
                }
                ranges.push((start, insts.len(), b.capture != 0));
            }
            compare &= ranges.prefix_matches() && self.sprites.dirty.is_none();
            self.ranges = ranges.finish();
            self.insts = insts.finish();
            if !self.sprites.exhausted || attempt == 1 { break; }
            compare = false;
            self.sprites.reset();
        }
        self.stats.bake_ms = ((t() - t_bake) * 1000.0) as f32;
        Ok(Prepared { wall_changed, glyph_dirty, compare, split })
    }

    fn scene<'a>(&'a self, frame: &Frame, atlas: &'a Atlas, wall_changed: bool,
        glyph_dirty: Option<[u32; 4]>) -> compute::Scene<'a> {
        compute::Scene {
            size: [self.w, self.h],
            clear: frame.clear,
            instances: &self.insts,
            batches: &self.ranges,
            blur: self.blur,
            images: compute::Images {
                wallpaper: &self.wall,
                changed: wall_changed || !self.compute_last,
                glyphs: &atlas.pixels,
                glyph_dirty: if self.compute_last { glyph_dirty } else { Some([0,0,ATLAS_SIZE,ATLAS_SIZE]) },
                sprites: &self.sprites.pixels,
                sprite_dirty: if self.compute_last { self.sprites.dirty } else { Some([0,0,SPRITE_ATLAS,SPRITE_ATLAS]) },
            },
        }
    }

    /// Рисует кадр на GPU и показывает его на экране.
    ///
    /// Принимает: устройство, кадр и атлас глифов, на который ссылается кадр.
    pub fn render(&mut self, dev: &mut dyn GpuDevice, frame: &Frame, atlas: &mut Atlas) -> Result<(), String> {
        self.render_with_pointer(dev, frame, atlas, None)
    }

    /// Render a frame with the optional final pointer index from
    /// [`orbita_ui::gfx::Painter::cursor_start`]. Passing `None` forces
    /// ordinary full rendering. Any earlier scene change, texture upload,
    /// failed submission or resize also forces the full path.
    pub fn render_with_pointer(
        &mut self,
        dev: &mut dyn GpuDevice,
        frame: &Frame,
        atlas: &mut Atlas,
        cursor_start: Option<usize>,
    ) -> Result<(), String> {
        // Consume before any fallible operation. A failed transfer must
        // never allow restoration from a possibly incomplete previous frame.
        let previous = self.underlay.take();
        self.finish_standby(dev)?;
        let cursor = pointer::start(frame, cursor_start, self.size());
        let compare = previous.is_some() && cursor.is_some() && frame.batches.len() == self.ranges.len();
        let Prepared { wall_changed, glyph_dirty, mut compare, split } =
            self.bake(Some(dev), frame, atlas, cursor, compare)?;
        let clk = self.clock;
        let t = || clk.map(|f| f()).unwrap_or(0.0);
        let composed = t();
        // A device-resident standby has no guest backing. During a texture
        // fade the pair is sampled by the fragment shader in a single draw.
        // Re-entering compute after a GL frame resynchronizes all atlases.
        if self.wall_view == H_VIEW_WALL && self.wall_mix.is_none() {
            let scene = self.scene(frame, atlas, wall_changed, glyph_dirty);
            let outcome = match dev.compose(self.res_scene, scene) {
                Ok(outcome) => outcome,
                Err(error) => {
                    self.invalidate_uploads();
                    return Err(error);
                }
            };
            if outcome != compute::Outcome::Fallback {
                self.compute_last = true;
                self.glyph_retry = false;
                self.sprites.dirty = None;
                self.stats.computed = true;
                self.stats.instances = self.insts.len();
                self.stats.captures = self.ranges.iter().filter(|r| r.2 && self.blur).count();
                if outcome == compute::Outcome::Unchanged {
                    self.stats.unchanged = true;
                    return Ok(());
                }
                let present = dev.present(self.res_scene, self.w, self.h);
                let submitted = t();
                let result = present.and_then(|()| dev.finish());
                if result.is_err() { self.invalidate_uploads(); }
                let finished = t();
                self.stats.queue_ms = ((submitted - composed) * 1000.0) as f32;
                self.stats.finish_ms = ((finished - submitted) * 1000.0) as f32;
                self.stats.submit_ms = ((finished - composed) * 1000.0) as f32;
                return result;
            }
        }

        let refresh = core::mem::take(&mut self.compute_last);
        if refresh {
            self.valid_words.fill(0);
            self.glyph_retry = true;
            self.sprites.mark(0, 0, SPRITE_ATLAS, SPRITE_ATLAS);
            compare = false;
        }
        if wall_changed || refresh {
            if let Err(error) = dev.upload(self.res_wall, 0, 0, self.w, self.h, 0, self.w * 4) {
                self.wall_key = 0;
                self.wall_fade.discard();
                self.wall_mix = None;
                return Err(error);
            }
            self.wall_changes.0 += 1;
        }
        if let Some(d) = if refresh { Some([0, 0, ATLAS_SIZE, ATLAS_SIZE]) } else { glyph_dirty } {
            dev.upload(self.res_atlas, d[0], d[1], d[2] - d[0], d[3] - d[1],
                (d[1] * ATLAS_SIZE + d[0]) as u64, ATLAS_SIZE)?;
            self.glyph_retry = false;
        }
        if let Some(d) = self.sprites.dirty {
            dev.upload(self.res_sprites, d[0], d[1], d[2] - d[0], d[3] - d[1],
                ((d[1] * SPRITE_ATLAS + d[0]) * 4) as u64, SPRITE_ATLAS * 4)?;
            self.sprites.dirty = None;
        }


        let t_encode = t();
        // 4. Очистка, пакеты со снимками стекла и показ.
        self.stats.instances = self.insts.len();
        self.enc.clear();
        self.ui_state();
        let underlay = split.and_then(|at| pointer::Underlay::for_overlay(frame, &self.insts, at, self.blur));
        let restore = previous.filter(|old| compare && underlay.as_ref().is_some_and(|new| old.compatible(new)));
        if let Some(old) = restore {
            // Restore first. The new footprint can overlap the old one.
            let [x, y, w, h] = old.rect;
            self.enc.copy_region(self.res_scene, x, y, self.res_cap, x, y, w, h);
            self.stats.pointer_only = true;
            self.stats.instances -= old.split;
        } else {
            self.enc.clear_color(frame.clear);
            let mut chunk = 0usize;
            let body_end = underlay.map_or(self.insts.len(), |pointer| pointer.split);
            for index in 0..self.ranges.len() {
                let (start, end, capture) = self.ranges[index];
                if capture && self.blur {
                    // A later batch can still sample this snapshot until the
                    // next capture. Include each such pane in the same bounds.
                    let until = self.ranges[index + 1..].iter()
                        .find(|(_, _, take)| *take)
                        .map_or(self.insts.len(), |&(next, _, _)| next);
                    self.capture(blur::regions(self.w, self.h, &self.insts[start..until]));
                    self.ui_state();
                }
                self.draw_range(start, end.min(body_end), &mut chunk);
            }
        }
        if let Some(current) = underlay {
            // All blur passes have sampled res_cap by now. Preserve only
            // the clean pixels hidden by the last overlay for next time.
            let [x, y, w, h] = current.rect;
            self.enc.copy_region(self.res_cap, x, y, self.res_scene, x, y, w, h);
            let mut chunk = VB_POOL - 1;
            self.draw_range(current.split, self.insts.len(), &mut chunk);
        }
        let t_sub = t();
        self.stats.encode_ms = ((t_sub - t_encode) * 1000.0) as f32;
        self.stats.command_words = self.enc.buf.len();
        if let Err(error) = dev.submit(&self.enc.buf)
            .and_then(|()| dev.present(self.res_scene, self.w, self.h))
        {
            self.invalidate_uploads();
            return Err(error);
        }
        let _ = (&self.ibuf, &self.blit, self.res_cap);
        let t_finish = t();
        self.stats.queue_ms = ((t_finish - t_sub) * 1000.0) as f32;
        let r = dev.finish();
        if r.is_err() {
            self.invalidate_uploads();
        } else {
            self.underlay = underlay;
        }
        let finished = t();
        self.stats.finish_ms = ((finished - t_finish) * 1000.0) as f32;
        self.stats.submit_ms = ((finished - t_sub) * 1000.0) as f32;
        r
    }

    // Each resource stays below the 32 KiB QEMU/Windows boundary.
    // INLINE_WRITE and DRAW execute in order, including when long
    // frames cycle through the resource pool more than once.
    fn draw_range(&mut self, mut at: usize, end: usize, chunk: &mut usize) {
        while at < end {
            let k = (end - at).min(CHUNK_INSTANCES);
            let slot = *chunk % self.res_vbufs.len();
            let vb = self.res_vbufs[slot];
            *chunk += 1;
            let offset = slot * CHUNK_WORDS;
            let cached = &mut self.vbuf[offset..offset + k * QUAD_WORDS];
            let dirty = update_vertices(&self.insts[at..at + k], cached, self.valid_words[slot]);
            self.valid_words[slot] = cached.len();
            if !dirty.is_empty() {
                self.stats.vertex_bytes += dirty.len() * 4;
                self.enc.inline_write_words(vb, (dirty.start * 4) as u32, &cached[dirty]);
            }
            self.enc.vertex_buffer(VERTEX_BYTES as u32, 0, vb);
            self.enc.draw(0, (k * 6) as u32, true);
            at += k;
        }
    }
}

/// Return the smallest contiguous range of changed quads for one buffer.
/// Compare the actual wire bits so signed zero and NaN payloads are exact.
fn update_vertices(instances: &[Instance], cached: &mut [u32], valid_words: usize) -> core::ops::Range<usize> {
    debug_assert_eq!(cached.len(), instances.len() * QUAD_WORDS);
    let mut first = cached.len();
    let mut end = 0;
    let mut quad = [0; QUAD_WORDS];
    for (i, (inst, old)) in instances.iter().zip(cached.chunks_exact_mut(QUAD_WORDS)).enumerate() {
        pack_quad(inst, &mut quad);
        let at = i * QUAD_WORDS;
        if at >= valid_words || old != quad {
            old.copy_from_slice(&quad);
            first = first.min(at);
            end = at + QUAD_WORDS;
        }
    }
    first.min(end)..end
}

// Hardware with disabled scene copies still needs the material under a
// transparent symbol. Use its upper pigment with the original group opacity.
fn unfiltered_lens(inst: &Instance) -> Instance {
    let mut flat = *inst;
    flat.params = [0.; 4];
    flat.grad0 = [0.; 4];
    flat.extra[1..].fill(0.);
    flat.color0 = inst.color1;
    flat.color0[3] = inst.color0[3];
    flat
}

fn pack_attributes(inst: &Instance, attributes: &mut [u32]) {
    let fields = [
        &inst.rect,
        &inst.radii,
        &inst.color0,
        &inst.color1,
        &inst.color2,
        &inst.border,
        &inst.params,
        &inst.grad0,
        &inst.grad1,
        &inst.clip,
        &inst.extra,
        &inst.uv,
    ];
    for (slot, value) in attributes.iter_mut().zip(fields.into_iter().flatten()) {
        *slot = value.to_bits();
    }
}

/// Packs one primitive into a slice of exactly [`QUAD_WORDS`] wire words.
/// The groups of four `f32` attributes are identical at all corners; only
/// the first position vec4 differs. The returned words are the same numeric
/// IEEE bit patterns as decoding the legacy little-endian bytes.
fn pack_quad(inst: &Instance, quad: &mut [u32]) {
    debug_assert_eq!(quad.len(), QUAD_WORDS);
    let (first, rest) = quad.split_at_mut(VERTEX_WORDS);
    let attributes = &mut first[POSITION_WORDS..];
    pack_attributes(inst,attributes);
    let [x, y, w, h] = inst.rect;
    // Path sprites already bake antialiasing and include a transparent
    // one-pixel border. Expanding their quad sampled unrelated atlas entries.
    let pad = if inst.params[0] == Kind::Path as u32 as f32 { 0.0 } else { 1.0 };
    let (x0, y0, x1, y1) = (x - pad, y - pad, x + w + pad, y + h + pad);
    pack_position(&mut first[..POSITION_WORDS], x0, y0);
    for (vertex, (cx, cy)) in rest.chunks_exact_mut(VERTEX_WORDS).zip([(x1, y0), (x0, y1), (x1, y1)]) {
        vertex[POSITION_WORDS..].copy_from_slice(&first[POSITION_WORDS..]);
        pack_position(&mut vertex[..POSITION_WORDS], cx, cy);
    }
}

/// Writes the four `(x, y, 0, 1)` words of the vertex prefix.
fn pack_position(dst: &mut [u32], x: f32, y: f32) {
    dst.copy_from_slice(&[x.to_bits(), y.to_bits(), 0.0_f32.to_bits(), 1.0_f32.to_bits()]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::sync::atomic::{AtomicU32, Ordering};
    use orbita_ui::{Desktop, FrameInput};

    /// Advances the deterministic recorder clock by ten milliseconds per sample.
    fn recorder_clock() -> f64 {
        static TICKS: AtomicU32 = AtomicU32::new(0);
        f64::from(TICKS.fetch_add(1, Ordering::Relaxed)) * 0.01
    }

    /// Устройство-заглушка: считает вызовы и проверяет поток команд.
    #[derive(Default)]
    struct Recorder {
        next: u32,
        submits: usize,
        uploads: usize,
        words: usize,
        presents: usize,
        fail_submit: bool,
        compose: Option<compute::Outcome>,
        changed: Option<(bool, bool, bool)>,
        blend_from: u32,
        fail_finish: bool,
        fail_create: bool,
        fail_upload: Option<u32>,
        wall_view: u32,
        copies: Vec<(u32, u32)>,
        destroyed: Vec<u32>,
        draws: usize,
    }

    impl GpuDevice for Recorder {
        fn compose(&mut self, _: u32, scene: compute::Scene<'_>) -> Result<compute::Outcome, String> {
            self.changed = Some((scene.images.changed,
                scene.images.glyph_dirty.is_some(), scene.images.sprite_dirty.is_some()));
            Ok(self.compose.unwrap_or(compute::Outcome::Fallback))
        }

        fn create_resource(&mut self, _d: ResourceDesc) -> Result<u32, String> {
            if self.fail_create { return Err(String::from("no spare texture")); }
            self.next += 1;
            Ok(self.next)
        }
        fn destroy_resource(&mut self, resource: u32) -> Result<(), String> {
            self.destroyed.push(resource);
            Ok(())
        }
        fn attach_backing(&mut self, _r: u32, addr: u64, len: u32) -> Result<(), String> {
            assert!(addr != 0 && len > 0);
            Ok(())
        }
        fn upload(&mut self, _r: u32, _x: u32, _y: u32, w: u32, h: u32, _o: u64, _s: u32) -> Result<(), String> {
            assert!(w > 0 && h > 0);
            if self.fail_upload == Some(_r) {
                self.fail_upload = None;
                return Err(String::from("failed upload"));
            }
            self.uploads += 1;
            Ok(())
        }
        fn submit(&mut self, cmds: &[u32]) -> Result<(), String> {
            if core::mem::take(&mut self.fail_submit) {
                return Err(String::from("failed submit"));
            }
            // Заголовки должны точно покрывать поток.
            let mut i = 0;
            while i < cmds.len() {
                self.draws += usize::from(cmds[i] & 255 == crate::encoder::ccmd::DRAW_VBO);
                if cmds[i] & 255 == crate::encoder::ccmd::SET_SAMPLER_VIEWS && cmds[i] >> 16 == 7 {
                    self.wall_view = cmds[i + 6];
                    self.blend_from = cmds[i + 7];
                }
                if cmds[i] & 255 == crate::encoder::ccmd::RESOURCE_COPY_REGION {
                    self.copies.push((cmds[i + 1], cmds[i + 6]));
                }
                i += 1 + (cmds[i] >> 16) as usize;
            }
            assert_eq!(i, cmds.len());
            self.submits += 1;
            self.words += cmds.len();
            Ok(())
        }
        fn set_scanout(&mut self, _r: u32, _w: u32, _h: u32) -> Result<(), String> {
            Ok(())
        }
        fn present(&mut self, _r: u32, _w: u32, _h: u32) -> Result<(), String> {
            self.presents += 1;
            Ok(())
        }
        fn finish(&mut self) -> Result<(), String> {
            if self.fail_finish { return Err(String::from("unfinished upload")); }
            Ok(())
        }
    }

    fn wallpaper(renderer: &mut GpuRenderer, dev: &mut Recorder, painter: &mut orbita_ui::gfx::Painter,
                 key: u32) -> Result<(), String> {
        use orbita_ui::{Color, Rect, gfx::Paint};
        let (w, h) = renderer.size();
        painter.begin_frame(w, h, 1., Color::BLACK);
        painter.begin_cached(key);
        painter.rect(Rect::new(0., 0., w as f32, h as f32), 0., Paint::Solid(Color::rgb_hex(key)));
        painter.end_cached();
        painter.end_frame();
        renderer.render(dev, &painter.frame().clone(), &mut painter.fonts.atlas)
    }

    fn prepared(w: u32, h: u32, key: u32) -> PreparedWallpaper {
        use orbita_ui::{Color, gfx::Paint};
        PreparedWallpaper::build(w, h, usize::MAX, |p| {
            p.begin_frame(w, h, 1., Color::BLACK);
            p.begin_cached(key);
            p.rect(p.screen, 0., Paint::Solid(Color::rgb_hex(key)));
            p.end_cached();
            p.end_frame();
        }).unwrap()
    }

    fn transition(renderer: &mut GpuRenderer, dev: &mut Recorder, p: &mut orbita_ui::gfx::Painter,
        key: u32, fraction: Option<u16>, fresh: bool)
    {
        use orbita_ui::{Color, gfx::Paint};
        let (w, h) = renderer.size();
        p.begin_frame(w, h, 1., Color::BLACK);
        p.begin_cached(key);
        p.rect(p.screen, 0., Paint::Solid(Color::rgb_hex(key)));
        p.end_cached();
        let mut f = p.end_frame().clone();
        f.fresh_background = fresh;
        f.background_fraction = fraction;
        renderer.render(dev, &f, &mut p.fonts.atlas).unwrap();
    }

    #[test]
    fn resident_dissolve_reuses_textures_and_survives_reversal_and_a_new_session() {
        let mut p = orbita_ui::gfx::Painter::new();
        let mut dev = Recorder::default();
        let mut r = GpuRenderer::new(&mut dev, 320, 180, &p.fonts.atlas).unwrap();
        transition(&mut r, &mut dev, &mut p, 1, None, false);
        transition(&mut r, &mut dev, &mut p, 2, Some(65), false);
        assert_eq!(dev.wall_view, H_VIEW_WALL);
        assert_eq!(dev.blend_from, H_VIEW_PREVIOUS_WALL);
        assert_eq!(r.insts[0].color0[3], 65. / 256.);
        let count = dev.uploads;
        transition(&mut r, &mut dev, &mut p, 2, Some(112), false);
        assert_eq!(r.insts[0].color0[3], 112. / 256.);
        transition(&mut r, &mut dev, &mut p, 1, Some(0), false);
        assert_eq!(r.insts[0].color0[3], 144. / 256.);
        assert_eq!(dev.wall_view, H_VIEW_PREVIOUS_WALL);
        assert_eq!(dev.blend_from, H_VIEW_WALL);
        transition(&mut r, &mut dev, &mut p, 1, None, false);
        assert_eq!(dev.wall_view, dev.blend_from);
        assert!(r.wall_mix.is_none());
        assert_eq!(dev.uploads, count);
        transition(&mut r, &mut dev, &mut p, 3, Some(0), true);
        assert_eq!(dev.wall_view, H_VIEW_WALL);
        assert_eq!(dev.blend_from, dev.wall_view);
        assert!(r.wall_mix.is_none() && !r.wall_fade.active());
        assert!(r.previous_wall.is_none_or(|(_, key)| key == 0));
        assert_eq!(r.insts[0].color0[3], 1.);
    }

    #[test]
    fn no_spare_texture_keeps_guest_address_during_dissolve_and_reduced_motion() {
        let mut p = orbita_ui::gfx::Painter::new();
        let mut dev = Recorder::default();
        let mut r = GpuRenderer::new(&mut dev, 64, 64, &p.fonts.atlas).unwrap();
        transition(&mut r, &mut dev, &mut p, 0x010101, None, false);
        dev.fail_create = true;
        let pinned = r.wall.as_ptr();
        transition(&mut r, &mut dev, &mut p, 0xffffff, Some(128), false);
        assert!(r.wall_mix.is_none() && r.wall_fade.active());
        assert!(r.wall.iter().all(|&v| v == 0xff808080));
        assert!(!r.can_prepare_wallpaper(0xffffff));
        let count = dev.uploads;
        transition(&mut r, &mut dev, &mut p, 0xffffff, Some(128), false);
        assert_eq!(dev.uploads, count);
        transition(&mut r, &mut dev, &mut p, 0xffffff, None, false);
        assert!(!r.wall_fade.active());
        assert!(r.wall.iter().all(|&v| v == 0xffffffff));
        assert_eq!(r.wall.as_ptr(), pinned);
    }

    #[test]
    fn computing_and_fallback_share_one_display_list_and_refresh_all_three_textures() {
        let mut p = orbita_ui::gfx::Painter::new();
        let mut dev = Recorder::default();
        let mut r = GpuRenderer::new(&mut dev, 60, 60, &p.fonts.atlas).unwrap();
        dev.compose = Some(compute::Outcome::Rendered);
        let uploads = dev.uploads;
        transition(&mut r, &mut dev, &mut p, 0x303030, None, false);
        assert!(r.stats.computed && !r.stats.unchanged);
        assert_eq!(dev.changed, Some((true, true, true)));
        assert!(!r.can_prepare_wallpaper(0x303030));
        let presents = dev.presents;
        dev.compose = Some(compute::Outcome::Unchanged);
        transition(&mut r, &mut dev, &mut p, 0x303030, None, false);
        assert!(r.stats.computed && r.stats.unchanged);
        assert_eq!(dev.changed, Some((false, false, false)));
        assert_eq!(dev.presents, presents);
        assert_eq!(dev.uploads, uploads);
        dev.compose = Some(compute::Outcome::Rendered);
        transition(&mut r, &mut dev, &mut p, 0x505050, Some(128), false);
        assert!(r.wall.iter().all(|&pixel| pixel == 0xff404040));
        assert_eq!(dev.changed, Some((true, false, false)));
        dev.compose = Some(compute::Outcome::Fallback);
        transition(&mut r, &mut dev, &mut p, 0x505050, None, false);
        assert!(!r.stats.computed && !r.stats.pointer_only);
        assert_eq!(dev.uploads, uploads + 3);
        assert!(r.wall.iter().all(|&pixel| pixel == 0xff505050));
        dev.compose = Some(compute::Outcome::Rendered);
        transition(&mut r, &mut dev, &mut p, 0x505050, None, false);
        assert_eq!(dev.changed, Some((true, true, true)));
    }


    #[test]
    fn idle_wallpaper_keeps_the_current_view_and_respects_the_previous_selection() {
        let mut p = orbita_ui::gfx::Painter::new();
        let mut dev = Recorder::default();
        let mut r = GpuRenderer::new(&mut dev, 63, 33, &p.fonts.atlas).unwrap();
        assert!(!r.can_prepare_wallpaper(0));
        wallpaper(&mut r, &mut dev, &mut p, 1).unwrap();
        assert!(r.can_prepare_wallpaper(1));
        let before = (dev.presents, dev.uploads);
        for (active, w, h, target) in [(2, 63, 33, 3), (1, 33, 63, 2), (1, 63, 33, 1)] {
            assert!(!r.prepare_wallpaper(&mut dev, active, prepared(w, h, target)).unwrap());
        }
        assert_eq!((dev.presents, dev.uploads), before);
        assert!(r.prepare_wallpaper(&mut dev, 1, prepared(63, 33, 2)).unwrap());
        assert_eq!(dev.presents, before.0);
        assert!(r.wall.iter().all(|&pixel| pixel == 0xff00_0002));
        assert!(!r.can_prepare_wallpaper(1));
        assert!(!r.can_prepare_wallpaper(2));
        for key in [1, 2, 1, 2] {
            wallpaper(&mut r, &mut dev, &mut p, key).unwrap();
            assert_eq!(dev.wall_view, if key == 1 { H_VIEW_PREVIOUS_WALL } else { H_VIEW_WALL });
        }
        assert_eq!(dev.uploads, before.1 + 1);
        assert_eq!(r.take_wall_changes(), (1, 3));
        assert!(!r.prepare_wallpaper(&mut dev, 2, prepared(63, 33, 3)).unwrap());
    }

    #[test]
    fn failed_idle_upload_does_not_replace_active_pixels_or_reuse_live_backing() {
        for failure in 0..4 {
            let mut p = orbita_ui::gfx::Painter::new();
            let mut dev = Recorder::default();
            let mut r = GpuRenderer::new(&mut dev, 63, 33, &p.fonts.atlas).unwrap();
            wallpaper(&mut r, &mut dev, &mut p, 1).unwrap();
            match failure {
                0 => dev.fail_create = true,
                1 => dev.fail_submit = true,
                2 => dev.fail_upload = Some(r.res_wall),
                _ => dev.fail_finish = true,
            }
            let result = r.prepare_wallpaper(&mut dev, 1, prepared(63, 33, 2));
            if failure == 0 { assert_eq!(result, Ok(false)); } else { assert!(result.is_err()); }
            if failure == 3 {
                let before = r.wall.clone();
                let uploads = dev.uploads;
                assert!(wallpaper(&mut r, &mut dev, &mut p, 1).is_err());
                assert!(r.resize(&mut dev, 91, 61).is_err());
                assert_eq!(dev.uploads, uploads);
                assert_eq!(r.wall, before);
            }
            dev.fail_finish = false;
            dev.fail_create = false;
            wallpaper(&mut r, &mut dev, &mut p, 1).unwrap();
            assert_eq!(dev.wall_view, H_VIEW_WALL);
            assert!(r.wall.iter().all(|&pixel| pixel == 0xff00_0001));
        }
    }

    #[test]
    fn two_wallpaper_textures_keep_the_last_selection_and_release_on_resize() {
        let mut p = orbita_ui::gfx::Painter::new();
        let mut dev = Recorder::default();
        let mut r = GpuRenderer::new(&mut dev, 63, 33, &p.fonts.atlas).unwrap();
        wallpaper(&mut r, &mut dev, &mut p, 1).unwrap();
        assert!(r.previous_wall.is_none());
        wallpaper(&mut r, &mut dev, &mut p, 2).unwrap();
        let previous = r.previous_wall.unwrap().0;
        assert_eq!(dev.copies, [(previous, r.res_wall)]);
        let uploads = dev.uploads;
        for (key, view) in [(1, H_VIEW_PREVIOUS_WALL), (2, H_VIEW_WALL),
                            (2, H_VIEW_WALL), (1, H_VIEW_PREVIOUS_WALL)] {
            wallpaper(&mut r, &mut dev, &mut p, key).unwrap();
            assert_eq!(dev.wall_view, view);
        }
        assert_eq!(r.take_wall_changes(), (2, 3));
        assert_eq!(dev.uploads, uploads);
        wallpaper(&mut r, &mut dev, &mut p, 3).unwrap();
        assert_eq!(r.previous_wall, Some((previous, 1)));
        assert_eq!(dev.copies.len(), 1);
        wallpaper(&mut r, &mut dev, &mut p, 4).unwrap();
        assert_eq!(r.previous_wall, Some((previous, 3)));
        assert_eq!(dev.copies.len(), 2);
        r.resize(&mut dev, 127, 77).unwrap();
        assert!(dev.destroyed.contains(&previous));
        assert!(r.previous_wall.is_none());
        wallpaper(&mut r, &mut dev, &mut p, 3).unwrap();
        assert_eq!(dev.wall_view, H_VIEW_WALL);
        assert_eq!(r.take_wall_changes(), (3, 0));
    }

    #[test]
    fn a_missing_spare_or_an_interrupted_copy_never_selects_a_stale_background() {
        let mut p = orbita_ui::gfx::Painter::new();
        let mut dev = Recorder::default();
        let mut r = GpuRenderer::new(&mut dev, 32, 32, &p.fonts.atlas).unwrap();
        dev.fail_create = true;
        for key in [1, 2, 1] {
            wallpaper(&mut r, &mut dev, &mut p, key).unwrap();
            assert_eq!(dev.wall_view, H_VIEW_WALL);
        }
        assert_eq!(r.take_wall_changes(), (3, 0));
        dev.fail_create = false;
        dev.fail_submit = true;
        assert!(wallpaper(&mut r, &mut dev, &mut p, 2).is_err());
        assert!(dev.destroyed.contains(&dev.next));
        assert!(r.previous_wall.is_none());
        wallpaper(&mut r, &mut dev, &mut p, 2).unwrap();
        dev.fail_submit = true;
        assert!(wallpaper(&mut r, &mut dev, &mut p, 3).is_err());
        assert_eq!(r.previous_wall.unwrap().1, 0);
        wallpaper(&mut r, &mut dev, &mut p, 1).unwrap();
        assert_eq!(dev.wall_view, H_VIEW_WALL);
        assert_eq!(r.take_wall_changes(), (2, 0));
    }

    #[test]
    fn baked_sprite_quad_does_not_expose_atlas_neighbors_and_vector_quads_keep_padding() {
        let bounds = |kind: Kind| {
            let mut inst = Instance::default();
            inst.rect = [5.25, 7.75, 8.0, 11.0];
            inst.params[0] = kind as u32 as f32;
            let mut quad = [0; QUAD_WORDS];
            pack_quad(&inst, &mut quad);
            core::array::from_fn::<_, 4, _>(|i| [
                f32::from_bits(quad[i * VERTEX_WORDS]),
                f32::from_bits(quad[i * VERTEX_WORDS + 1]),
            ])
        };
        assert_eq!(bounds(Kind::Path), [[5.25, 7.75], [13.25, 7.75], [5.25, 18.75], [13.25, 18.75]]);
        assert_eq!(bounds(Kind::Rect), [[4.25, 6.75], [14.25, 6.75], [4.25, 19.75], [14.25, 19.75]]);
    }

    #[test]
    fn sprite_scratch_is_reused_and_large_rasters_stay_temporary() {
        let mut cache = Vec::new();
        let mut temporary = Vec::new();
        prepare_sprite_scratch(&mut cache, &mut temporary, 17).fill(7);
        let ptr = cache.as_ptr();
        assert_eq!(prepare_sprite_scratch(&mut cache, &mut temporary, 4), &[7; 4]);
        assert_eq!(cache.as_ptr(), ptr);
        assert!(temporary.is_empty());
        assert_eq!(
            prepare_sprite_scratch(&mut cache, &mut temporary, SPRITE_SCRATCH_LIMIT + 1).len(),
            SPRITE_SCRATCH_LIMIT + 1,
        );
        assert_eq!(cache.len(), 17);
        assert_eq!(cache.as_ptr(), ptr);
    }

    #[test]
    fn quad_keeps_positions_and_attribute_bits_in_wire_order() {
        let inst = Instance {
            rect: [-4.0, 6.0, 8.0, 9.0],
            radii: [f32::from_bits(0x7fc0_1234), -0.0, 2.0, 3.0],
            uv: [0.1, 0.2, 0.3, 0.4],
            ..Instance::default()
        };
        let mut got = [0xa5; QUAD_WORDS];
        pack_quad(&inst, &mut got);
        let tails = [
            inst.rect, inst.radii, inst.color0, inst.color1, inst.color2, inst.border,
            inst.params, inst.grad0, inst.grad1, inst.clip, inst.extra, inst.uv,
        ];
        for (vertex, (x, y)) in got.chunks_exact(VERTEX_WORDS).zip([
            (-5.0_f32, 5.0_f32), (5.0, 5.0), (-5.0, 16.0), (5.0, 16.0),
        ]) {
            let position = [x, y, 0.0, 1.0];
            for (word, expected) in vertex.iter()
                .zip(position.into_iter().chain(tails.into_iter().flatten()))
            {
                assert_eq!(*word, expected.to_bits());
            }
        }
    }

    #[test]
    fn preview_sprite_reuses_pixels_when_moved() {
        let mut dev = Recorder::default();
        let d = Desktop::new(orbita_ui::system::DemoSystem::boxed());
        let mut r = GpuRenderer::new(&mut dev, 640, 400, &d.ui.p.fonts.atlas).unwrap();
        let data = orbita_ui::shell::Wallpaper::ALL.iter().find_map(|w| w.preview_png()).unwrap();
        let mut photo = orbita_ui::gfx::PreviewDraw {
            stream: None,
            position: 0, identity: 99, card: [0,0,64,48], radius: 5,
            image: alloc::sync::Arc::new(orbita_ui::gfx::bitmap::BitmapWallpaper::decode_png(data).unwrap()),
        };
        let mut inst = Instance::default();
        inst.color0[3] = 1.;
        let first = r.preview_sprite(&inst, &photo).unwrap();
        photo.card[0] += 42;
        inst.color0[3] = 0.375;
        let second = r.preview_sprite(&inst, &photo).unwrap();
        assert_eq!(first.color0[3], 1.);
        assert_eq!(second.color0[3], 0.375);
        assert_eq!(second.uv, first.uv);
        assert_eq!(second.rect[0],42.);
        assert_eq!(r.stats.baked,1);
        inst.uv[..2].copy_from_slice(&[0.5, -0.25]);
        let drift = r.preview_sprite(&inst, &photo).unwrap();
        assert_eq!(drift.rect, [42.5, -0.25, 64., 48.]);
        assert_eq!(drift.uv, first.uv);
        assert_eq!(r.stats.baked, 1);
    }

    #[test]
    fn unfiltered_lens_keeps_shape_and_opacity_without_sampling() {
        let mut lens = Instance::default();
        lens.rect = [8., 16., 64., 64.];
        lens.radii = [16.; 4];
        lens.params = [4., 1., 0.9, 12.];
        lens.color0[3] = 0.82;
        lens.color1 = [1., 0.1, 0.4, 0.45];
        lens.extra = [3., 1.2, 8., 0.125];
        let flat = unfiltered_lens(&lens);
        assert_eq!(flat.params, [0.; 4]);
        assert_eq!(flat.extra, [3., 0., 0., 0.]);
        assert_eq!(flat.rect, lens.rect);
        assert_eq!(flat.radii, lens.radii);
        assert_eq!(flat.color0, [1., 0.1, 0.4, 0.82]);
    }

    #[test]
    fn scanout_area_is_bounded_before_resource_creation() {
        assert_eq!(checked_pixels(4096, 2160), Ok(8_847_360));
        assert_eq!(checked_pixels(2160, 3840), Ok(8_294_400));
        for (w, h) in [(0, 0), (u32::MAX, 2), (8193, 1), (1, 8193), (4096, 4096)] {
            let mut dev = Recorder::default();
            assert!(GpuRenderer::create_targets(&mut dev, w, h).is_err());
            assert_eq!(dev.next, 0);
        }
    }

    #[test]
    fn scaling_a_movie_keeps_one_atlas_slot_and_replicates_the_edge() {
        let mut dev = Recorder::default();
        let d = Desktop::new(orbita_ui::system::DemoSystem::boxed());
        let mut r = GpuRenderer::new(&mut dev, 640, 400, &d.ui.p.fonts.atlas).unwrap();
        let data = orbita_ui::shell::Wallpaper::ALL.iter().find_map(|w| w.preview_png()).unwrap();
        let image=orbita_ui::gfx::bitmap::BitmapWallpaper::decode_png(data).unwrap();
        let (w,h)=image.dimensions();
        let mut p=orbita_ui::gfx::PreviewDraw{
            position:0,identity:123,stream:Some(7),card:[-33,27,1920,1080],radius:0,
            image:alloc::sync::Arc::new(image),
        };
        r.sprites.prepare_media(core::slice::from_ref(&p));
        let first=r.preview_sprite(&Instance::default(),&p).unwrap();
        assert_eq!(first.rect,[-33.,27.,1920.,1080.]);
        let top = SPRITE_ATLAS - h as u32 - 2;
        assert_eq!(r.sprites.dirty.take(),Some([0,top,w as u32+2,SPRITE_ATLAS]));
        let stride=SPRITE_ATLAS as usize;
        let at=|x:usize,y:usize|r.sprites.pixels[(y+top as usize)*stride+x];
        assert_ne!(at(1,1),0);
        assert_eq!(at(0,0),at(1,1));
        assert_eq!(at(w+1,h+1),at(w,h));
        p.card=[3,8,3840,2160];
        r.sprites.prepare_media(core::slice::from_ref(&p));
        let moved=r.preview_sprite(&Instance::default(),&p).unwrap();
        assert_eq!(first.uv,moved.uv);
        assert!(r.sprites.dirty.is_none());
        for i in 0..100 {
            p.identity+=1;
            r.sprites.prepare_media(core::slice::from_ref(&p));
            let frame=r.preview_sprite(&Instance::default(),&p).unwrap();
            assert_eq!(frame.uv,first.uv,"frame {i}");
        }
        assert_eq!(r.sprites.media.len(),1);
        assert_eq!(r.sprites.resets,0);
        p.identity+=1;
        let mut other=p.clone();
        other.identity-=1;
        p.position=1;
        r.sprites.prepare_media(&[other,p.clone()]);
        let independent=r.preview_sprite(&Instance::default(),&p).unwrap();
        assert_ne!(independent.uv,first.uv);
    }

    #[test]
    fn wide_browser_preserves_its_clip_and_retries_a_failed_upload() {
        use orbita_ui::{Color, Rect, gfx::{Paint, Painter, PreviewDraw, bitmap::BitmapWallpaper}};
        let mut dev = Recorder::default();
        let mut painter = Painter::new();
        let mut renderer = GpuRenderer::new(&mut dev, 3440, 1440, &painter.fonts.atlas).unwrap();
        let data = vec![127; 640 * 256 * 3];
        let image = BitmapWallpaper::from_browser_rgb24(640, 256, &data).unwrap();
        painter.begin_frame(3440, 1440, 1., Color::BLACK);
        painter.push_clip(Rect::new(54., 10., 2660., 1200.), 0.);
        painter.rect(Rect::new(-14., 32., 2880., 1152.), 0., Paint::Solid(Color::WHITE));
        painter.pop_clip();
        let mut frame = painter.end_frame().clone();
        frame.previews.push(PreviewDraw {
            stream: None,
            position: 0, image: alloc::sync::Arc::new(image), identity: 123,
            card: [-14, 32, 2880, 1152], radius: 0,
        });
        dev.fail_upload = Some(renderer.res_sprites);
        assert!(renderer.render(&mut dev, &frame, &mut painter.fonts.atlas).is_err());
        assert!(renderer.sprites.dirty.is_some());
        let uploads = dev.uploads;
        renderer.render(&mut dev, &frame, &mut painter.fonts.atlas).unwrap();
        assert_eq!(dev.uploads, uploads + 1);
        assert!(renderer.sprites.dirty.is_none());
        assert_eq!(renderer.insts[0].rect, [-14., 32., 2880., 1152.]);
        assert_eq!(renderer.insts[0].clip, frame.instances[0].clip);
        assert_eq!(renderer.insts[0].params[0], 3.);
        assert_eq!(renderer.stats.baked, 0);
        frame.previews[0].card[0] = 170;
        renderer.render(&mut dev, &frame, &mut painter.fonts.atlas).unwrap();
        assert_eq!(renderer.insts[0].rect[0], 170.);
        assert_eq!(dev.uploads, uploads + 1);
    }

    #[test]
    fn vertex_updates_track_wire_bits_growth_and_nonzero_offsets() {
        let mut inst = [Instance::default(); 4];
        let mut cached = [0; 4 * QUAD_WORDS];
        let len = cached.len();
        assert_eq!(update_vertices(&inst, &mut cached, 0), 0..len);
        assert!(update_vertices(&inst, &mut cached, len).is_empty());
        inst[2].color0[0] = -0.;
        assert_eq!(update_vertices(&inst, &mut cached, len), 2 * QUAD_WORDS..3 * QUAD_WORDS);
        assert_eq!(update_vertices(&inst, &mut cached, 3 * QUAD_WORDS), 3 * QUAD_WORDS..len);
        inst[1].clip[0] = f32::from_bits(0x7fc0_1111);
        inst[3].clip[0] = 2.;
        assert_eq!(update_vertices(&inst, &mut cached, len), QUAD_WORDS..len);
        assert!(update_vertices(&inst, &mut cached, len).is_empty());
    }

    #[test]
    fn pooled_commands_preserve_tail_draws_and_restore_vertices_after_errors() {
        use orbita_ui::{Color, Rect, gfx::{Painter, Paint}};
        let mut p = Painter::new();
        let mut dev = Recorder::default();
        let mut renderer = GpuRenderer::new(&mut dev, 64, 64, &p.fonts.atlas).unwrap();
        p.begin_frame(64, 64, 1., Color::BLACK);
        for i in 0..=VB_POOL * CHUNK_INSTANCES {
            p.rect(Rect::new((i % 57) as f32, 10., 5., 5.), 0., Paint::Solid(Color::WHITE));
        }
        p.end_frame();
        let mut frame = p.frame().clone();
        let baseline = dev.draws;
        renderer.render(&mut dev, &frame, &mut p.fonts.atlas).unwrap();
        assert_eq!(dev.draws - baseline, VB_POOL + 1);
        frame.instances.truncate(CHUNK_INSTANCES);
        frame.batches.last_mut().unwrap().end = CHUNK_INSTANCES as u32;
        renderer.render(&mut dev, &frame, &mut p.fonts.atlas).unwrap();
        renderer.render(&mut dev, &frame, &mut p.fonts.atlas).unwrap();
        assert_eq!(renderer.stats.vertex_bytes, 0);
        frame.instances[12].color0[0] = 0.5;
        renderer.render(&mut dev, &frame, &mut p.fonts.atlas).unwrap();
        assert_eq!(renderer.stats.vertex_bytes, QUAD_WORDS * 4);
        dev.fail_submit = true;
        frame.instances[12].color0[0] = 0.9;
        assert!(renderer.render(&mut dev, &frame, &mut p.fonts.atlas).is_err());
        renderer.render(&mut dev, &frame, &mut p.fonts.atlas).unwrap();
        assert_eq!(renderer.stats.vertex_bytes, CHUNK_WORDS * 4);
    }

    fn glass_with_pointer() -> Frame {
        use orbita_ui::gfx::Batch;
        let panel = |rect, kind: Kind| Instance {
            rect,
            params: [kind as u32 as f32, 0., 0., 0.],
            color0: [1., 1., 1., 1.],
            clip: [0., 0., 640., 400.],
            ..Default::default()
        };
        Frame {
            width: 640,
            height: 400,
            instances: vec![
                panel([1., 1., 320., 204.], Kind::Rect),
                panel([5., 8., 50., 46.], Kind::Backdrop),
                panel([20., 25., 24., 28.], Kind::Rect),
            ],
            batches: vec![
                Batch { end: 1, ..Default::default() },
                Batch { start: 1, end: 3, capture: 1, cache_key: 0 },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn pointer_restores_before_copying_overlapping_bounds_and_skips_glass() {
        let mut dev = Recorder::default();
        let mut p = orbita_ui::gfx::Painter::new();
        let atlas = &mut p.fonts.atlas;
        let mut r = GpuRenderer::new(&mut dev, 640, 400, atlas).unwrap();
        let mut f = glass_with_pointer();
        r.render_with_pointer(&mut dev, &f, atlas, Some(2)).unwrap();
        assert_eq!((r.stats.pointer_only, r.stats.captures), (false, 1));
        let before = dev.draws;
        let old = r.underlay.unwrap().rect;
        dev.copies.clear();
        f.instances[2].rect[0] += 6.;
        r.render_with_pointer(&mut dev, &f, atlas, Some(2)).unwrap();
        assert!(r.stats.pointer_only);
        assert_eq!((r.stats.instances, r.stats.captures, dev.draws - before), (1, 0, 1));
        assert_eq!(dev.copies, [(r.res_scene, r.res_cap), (r.res_cap, r.res_scene)]);
        let new = r.underlay.unwrap().rect;
        assert_eq!(new[0], old[0] + 6);
        let mut commands = &r.enc.buf[..];
        let mut rects = Vec::new();
        while let Some(&head) = commands.first() {
            if head & 255 == crate::encoder::ccmd::RESOURCE_COPY_REGION {
                assert_eq!(&commands[3..5], &commands[8..10]);
                rects.push([commands[3], commands[4], commands[11], commands[12]]);
            }
            commands = &commands[1 + (head >> 16) as usize..];
        }
        assert_eq!(rects, [old, new]);

        for change in 0..6 {
            match change {
                0 => f.instances[0].color0[0] = 0.5,
                1 => f.clear[2] = 0.4,
                2 => r.blur = false,
                3 => f.batches[1].capture = 0,
                4 => r.sprites.mark(0, 0, 1, 1),
                _ => atlas.generation += 1,
            }
            r.render_with_pointer(&mut dev, &f, atlas, Some(2)).unwrap();
            assert!(!r.stats.pointer_only, "missed change {change}");
            r.render_with_pointer(&mut dev, &f, atlas, Some(2)).unwrap();
            assert!(r.stats.pointer_only);
        }
        r.render(&mut dev, &f, atlas).unwrap();
        assert!(r.underlay.is_none());
    }

    #[test]
    fn lost_pointer_history_forces_full_repaint_after_errors_and_resize() {
        let mut dev = Recorder::default();
        let mut p = orbita_ui::gfx::Painter::new();
        let atlas = &mut p.fonts.atlas;
        let mut r = GpuRenderer::new(&mut dev, 640, 400, atlas).unwrap();
        let mut f = glass_with_pointer();
        for fail in 0..3 {
            r.render_with_pointer(&mut dev, &f, atlas, Some(2)).unwrap();
            assert!(!r.stats.pointer_only);
            assert!(r.underlay.is_some());
            match fail {
                0 => dev.fail_submit = true,
                1 => dev.fail_finish = true,
                _ => {
                    r.sprites.mark(0, 0, 1, 1);
                    dev.fail_upload = Some(r.res_sprites);
                }
            }
            assert!(r.render_with_pointer(&mut dev, &f, atlas, Some(2)).is_err());
            dev.fail_finish = false;
            assert!(r.underlay.is_none());
        }
        r.render_with_pointer(&mut dev, &f, atlas, Some(2)).unwrap();
        assert!(r.underlay.is_some());
        r.resize(&mut dev, 641, 400).unwrap();
        assert!(r.underlay.is_none());
        f.width = 641;
        r.render_with_pointer(&mut dev, &f, atlas, Some(2)).unwrap();
        assert!(!r.stats.pointer_only);
    }

    #[test]
    fn moving_pointer_reuses_sprites_at_equal_subpixel_phases() {
        use orbita_ui::{gfx::Painter, icons::Icon, tokens::DARK, Color, Rect};

        let mut dev = Recorder::default();
        let mut p = Painter::new();
        let mut r = GpuRenderer::new(&mut dev, 640, 400, &p.fonts.atlas).unwrap();
        for scale in [1.0, 1.5] {
            for icon in [Icon::CArrow, Icon::CHand, Icon::CMove, Icon::CText] {
                let before = r.sprites.map.len();
                for i in 0..180 {
                    let x = 56.0 + 2.0 * i as f32;
                    let y = 55.0 + 2.0 * (i % 90) as f32;
                    p.begin_frame(640, 400, scale, Color::BLACK);
                    p.icon(icon, Rect::new(x, y, 32., 32.), DARK.cursor_fill, &DARK, 1.);
                    let frame = p.end_frame().clone();
                    r.render(&mut dev, &frame, &mut p.fonts.atlas).unwrap();
                    if i > 0 {
                        assert_eq!(r.stats.baked, 0, "{icon:?} at {scale}x move {i}");
                    }
                }
                assert!(r.sprites.map.len() > before);
            }
        }
    }

    #[test]
    fn sprite_key_preserves_active_gradient_anchors_colours_and_geometry() {
        let key = |inst: &Instance| GpuRenderer::sprite_key(inst, &[], inst.rect[0], inst.rect[1], 1.);
        let mut path = Instance::default();
        path.rect = [4., 7., 8., 10.];
        path.uv = [3., 6., 1., 1.];
        let solid = key(&path);
        path.color0[0] = 1.;
        assert_ne!(solid, key(&path));
        path.grad0 = [1., 4., 7., 0.];
        path.grad1 = [3., 9., 0., 0.];
        let gradient = key(&path);
        path.rect[1] += 16.;
        path.uv[1] += 16.;
        path.grad0[2] += 16.;
        assert_ne!(gradient, key(&path));
        path.grad1[1] += 16.;
        assert_eq!(gradient, key(&path));
        path.rect[2] += 1.;
        assert_ne!(gradient, key(&path));
    }

    #[test]
    fn desktop_pointer_can_reuse_a_real_settled_frame_at_hidpi() {
        let mut dev = Recorder::default();
        let mut d = Desktop::new(orbita_ui::system::DemoSystem::boxed());
        let mut r = GpuRenderer::new(&mut dev, 960, 600, &d.ui.p.fonts.atlas).unwrap();
        let mut restored = 0;
        for i in 0..15 {
            let input = FrameInput {
                width: 960,
                height: 600,
                scale: 1.5,
                // Let launcher and panel animations settle, then freeze
                // the clock so that only the pointer can change.
                time: [1., 6., 10., 13.][i.min(3)],
                mouse: Some(orbita_ui::Vec2::new(390. + 8. * i as f32, 180.)),
                ..Default::default()
            };
            d.frame(&input);
            let frame = d.ui.p.frame().clone();
            let first = d.ui.p.cursor_start();
            assert!(pointer::start(&frame, first, r.size()).is_some());
            r.render_with_pointer(&mut dev, &frame, &mut d.ui.p.fonts.atlas, first).unwrap();
            if r.stats.pointer_only {
                assert_eq!((r.stats.baked, r.stats.captures), (0, 0));
                restored += 1;
            }
        }
        assert!(restored >= 8, "only {restored} overlays survived");
    }

    #[test]
    fn renders_desktop_frame() {
        let mut dev = Recorder::default();
        let mut d = Desktop::new(orbita_ui::system::DemoSystem::boxed());
        d.open(orbita_ui::apps::AppKind::Terminal, None);
        let input = FrameInput { width: 640, height: 400, scale: 1.0, time: 1.0, ..Default::default() };
        let mut r = GpuRenderer::new(&mut dev, 640, 400, &d.ui.p.fonts.atlas).unwrap();
        r.clock = Some(recorder_clock);
        // The intro animation ends 2.2 seconds after the first frame. Jump
        // past it so the cache assertion checks a genuinely stable frame.
        for time in [1.0, 4.0, 5.0] {
            let mut inp = input.clone();
            inp.time = time;
            d.frame(&inp);
            let frame = d.ui.p.frame().clone();
            r.render(&mut dev, &frame, &mut d.ui.p.fonts.atlas).unwrap();
        }
        assert!(r.stats.instances > 50);
        assert!(r.stats.captures >= 2, "стекло окна и панелей должно снимать фон");
        assert_eq!(r.stats.command_words, r.enc.buf.len());
        assert!(r.stats.command_words > 0);
        assert!((1..r.stats.captures * 640 * 400).contains(&r.stats.capture_pixels));
        assert!((1..r.stats.captures * (320 * 200 + 160 * 100 + 80 * 50)).contains(&r.stats.blur_pixels));
        assert_eq!(dev.presents, 3);
        assert!((r.stats.encode_ms - 10.0).abs() < 0.001);
        assert!((r.stats.queue_ms - 10.0).abs() < 0.001);
        assert!((r.stats.finish_ms - 10.0).abs() < 0.001);
        assert!((r.stats.submit_ms - 20.0).abs() < 0.001);
        // Иконки запекаются в первом кадре и потом берутся из кэша.
        assert_eq!(r.stats.baked, 0, "в установившемся кадре нет новых спрайтов");
    }
}
