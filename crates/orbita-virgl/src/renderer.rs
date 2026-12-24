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

mod media;
pub mod compute;
mod damage;

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use hashbrown::HashMap;

use orbita_ui::gfx::soft::rasterize_range;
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
/// Вершинных буферов в пуле (≈ 4900 примитивов за кадр).
pub const VB_POOL: usize = 128;
/// Примитивов в одной порции вершин (4 вершины × 208 байт ≤ 32 КиБ).
pub const CHUNK_INSTANCES: usize = (32 * 1024) / (4 * VERTEX_BYTES);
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
    map: HashMap<u64, [u32; 4]>,
    dirty: Option<[u32; 4]>,
    resets: u32,
    streams: Vec<media::Slot>,
    stream_count: usize,
    exhausted: bool,
}

impl Sprites {
    fn new() -> Sprites {
        Sprites {
            scratch: Vec::new(),
            pixels: vec![0u32; (SPRITE_ATLAS * SPRITE_ATLAS) as usize],
            shelves: Vec::new(),
            next_y: 0,
            map: HashMap::new(),
            dirty: None,
            resets: 0,
            streams: Vec::new(),
            stream_count: 0,
            exhausted: false,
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
        if self.next_y + h > SPRITE_ATLAS {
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
        self.streams.clear();
        self.exhausted=false;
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
    /// Нарисовано примитивов.
    pub instances: usize,
    /// Снимков стекла (пирамид блюра).
    pub captures: usize,
    /// Спрайтов запечено в этом кадре.
    pub baked: usize,
    /// Байт вершин отправлено.
    pub vertex_bytes: usize,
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
    vbuf: Vec<u32>,
    ibuf: Vec<u32>,
    blit: Vec<f32>,
    wall: Vec<u32>,
    wall_key: u32,
    wall_fade: orbita_ui::gfx::dissolve::Dissolve,
    compute_last: bool,
    sprites: Sprites,
    atlas_gen: u32,
    enc: Encoder,
    insts: Vec<Instance>,
    /// Cached storage for one frame's ordered draw and capture ranges.
    ranges: Vec<(usize, usize, bool)>,
    /// Статистика последнего кадра.
    pub stats: GpuStats,
    /// Снимать фон для стекла (выключено — стекло без размытия).
    pub blur: bool,
    /// Часы для замеров фаз кадра (секунды), необязательно.
    pub clock: Option<fn() -> f64>,
}

// Reject invalid or impractical scanout modes before allocating resources.
// The pixel cap admits both orientations of 4K UHD and DCI.
fn checked_pixels(width: u32, height: u32) -> Result<usize, String> {
    match width.checked_mul(height) {
        Some(n) if n != 0 && width <= 8192 && height <= 8192 && n <= 4096 * 2160 => Ok(n as usize),
        _ => Err(String::from("unsupported scanout size")),
    }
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
        let vbytes = MAX_INSTANCES * 4 * VERTEX_BYTES;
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

        let vbuf = vec![0u32; vbytes / 4];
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
        // These two buffers may be read asynchronously before the first
        // finish. On an initialization timeout keep both allocations pinned.
        let ibuf = core::mem::ManuallyDrop::new(ibuf);
        let blit = core::mem::ManuallyDrop::new(blit);
        dev.upload(res_ibuf, 0, 0, (ibuf.len() * 4) as u32, 1, 0, 0)?;
        dev.upload(res_blit, 0, 0, 96, 1, 0, 0)?;
        let mut e = Encoder::new();
        e.blend_premultiplied(H_BLEND);
        e.blend_opaque(H_BLEND_COPY);
        e.rasterizer(H_RAST);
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
        dev.finish()?;
        let ibuf = core::mem::ManuallyDrop::into_inner(ibuf);
        let blit = core::mem::ManuallyDrop::into_inner(blit);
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
            wall,
            wall_key: 0,
            wall_fade: Default::default(),
            compute_last: false,
            sprites,
            atlas_gen: 0,
            enc: Encoder::new(),
            insts: Vec::new(),
            ranges: Vec::new(),
            stats: GpuStats::default(),
            blur: true,
            clock: None,
        })
    }

    /// Создаёт ресурсы, зависящие от размера экрана: сцену (scanout),
    /// копию для стекла, пирамиду 1/2·1/4·1/8 и текстуру обоев.
    fn create_targets(dev: &mut dyn GpuDevice, w: u32, h: u32) -> Result<Targets, String> {
        let tex = |format, bind, w, h| ResourceDesc { target: 2, format, bind, width: w, height: h };
        let area = checked_pixels(w, h)?;
        let rt = bind::RENDER_TARGET | bind::SAMPLER_VIEW;
        let scene = dev.create_resource(tex(fmt::B8G8R8A8_UNORM, rt | bind::SCANOUT, w, h))?;
        let cap = dev.create_resource(tex(fmt::B8G8R8A8_UNORM, rt, w, h))?;
        let mut pyr = [0u32; 3];
        for (i, r) in pyr.iter_mut().enumerate() {
            let k = 2u32 << i;
            *r = dev.create_resource(tex(fmt::B8G8R8A8_UNORM, rt, (w / k).max(1), (h / k).max(1)))?;
        }
        let wall_res = dev.create_resource(tex(fmt::B8G8R8A8_UNORM, bind::SAMPLER_VIEW, w, h))?;
        let wall = vec![0u32; area];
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
        if (w, h) == (self.w, self.h) || w == 0 || h == 0 {
            return Ok(());
        }
        let t = Self::create_targets(dev, w, h)?;
        let mut e = Encoder::new();
        e.destroy_object(obj::SURFACE, H_SURF_SCENE);
        for i in 0..3 {
            e.destroy_object(obj::SURFACE, H_SURF_PYR + i);
            e.destroy_object(obj::SAMPLER_VIEW, H_VIEW_PYR + i);
        }
        e.destroy_object(obj::SAMPLER_VIEW, H_VIEW_WALL);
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
        self.wall_key = 0;
        self.wall_fade.discard();
        self.w = w;
        self.h = h;
        Ok(())
    }

    /// Размер экрана.
    pub fn size(&self) -> (u32, u32) {
        (self.w, self.h)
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
        e.set_sampler_views(SHADER_FRAGMENT, 0, &[H_VIEW_ATLAS, H_VIEW_SPRITES, H_VIEW_PYR + 2, H_VIEW_WALL]);
        e.bind_sampler_states(SHADER_FRAGMENT, 0, &[H_SAMP_LINEAR; 4]);
        e.constants(SHADER_VERTEX, &[2.0 / w, 2.0 / h, -1.0, -1.0]);
        e.constants(SHADER_FRAGMENT, &[1.0 / w, 1.0 / h, 8.0 / w, 8.0 / h]);
    }

    /// Снимок сцены и пирамида размытия 1/2 → 1/4 → 1/8.
    fn capture(&mut self) {
        let (w, h) = (self.w, self.h);
        let e = &mut self.enc;
        e.copy_region(self.res_cap, 0, 0, self.res_scene, 0, 0, w, h);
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
            e.set_sampler_views(SHADER_FRAGMENT, 0, &[src_view]);
            e.constants(SHADER_FRAGMENT, &[1.0 / sw as f32, 1.0 / sh as f32, 0.0, 0.0]);
            e.draw(0, 6, false);
            src_view = H_VIEW_PYR + i;
            sw = dw;
            sh = dh;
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
        i.grad0[1] -= dx;
        i.grad0[2] -= dy;
        if i.grad0[0] == 1.0 {
            i.grad1[0] -= dx;
            i.grad1[1] -= dy;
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
        let fx = inst.rect[0] - libm::floorf(inst.rect[0]);
        let fy = inst.rect[1] - libm::floorf(inst.rect[1]);
        let sx = libm::roundf(fx * 4.0) / 4.0 - fx;
        let sy = libm::roundf(fy * 4.0) / 4.0 - fy;
        let mut p = *inst;
        for (x, y) in [(0usize, 1usize)] {
            p.rect[x] += sx;
            p.rect[y] += sy;
            p.uv[x] += sx;
            p.uv[y] += sy;
        }
        p.grad0[1] += sx;
        p.grad0[2] += sy;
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
                let pos = self.sprites.alloc(w,h)?;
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
        if media::needs_slot(photo) { return self.media_sprite(inst, photo); }
        let [x,y,width,height] = photo.card;
        if !(1..=1024).contains(&width) || !(1..=640).contains(&height) { return None; }
        let (w,h) = (width as u32,height as u32);
        let key = (photo.identity as u64).wrapping_mul(0x9e3779b97f4a7c15)
            ^ (u64::from(w)<<32) ^ (u64::from(h)<<16) ^ u64::from(photo.radius) ^ 0xdd27877afad48102;
        let region = match self.sprites.map.get(&key) {
            Some(r) => *r,
            None => {
                let pos = self.sprites.alloc(w,h)?;
                let len = (w * h) as usize;
                let mut fallback = Vec::new();
                let tmp = prepare_sprite_scratch(&mut self.sprites.scratch, &mut fallback, len);
                tmp.fill(0);
                let local = [0,0,w as i32,h as i32];
                if !photo.image.blit_sprite(tmp,(w as usize,h as usize,w as usize),local,local,photo.radius) {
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
        let inv = 1.0 / SPRITE_ATLAS as f32;
        let mut s = Instance::default();
        s.rect = [x as f32 + inst.uv[0], y as f32 + inst.uv[1], w as f32, h as f32];
        s.uv = [region[0] as f32 * inv, region[1] as f32 * inv, (region[0] + region[2]) as f32 * inv, (region[1] + region[3]) as f32 * inv];
        s.color0 = [1.0, 1.0, 1.0, inst.color0[3]];
        s.params[0] = 3.0;
        s.clip = inst.clip;
        s.extra[0] = inst.extra[0];
        s.extra[1] = 1.0;
        Some(s)
    }

    /// Рисует кадр на GPU и показывает его на экране.
    ///
    /// Принимает: устройство, кадр и атлас глифов, на который ссылается кадр.
    pub fn render(
        &mut self,
        dev: &mut dyn GpuDevice,
        frame: &Frame,
        atlas: &mut Atlas,
    ) -> Result<(), String> {
        self.stats = GpuStats::default();
        let clk = self.clock;
        let t = || clk.map(|f| f()).unwrap_or(0.0);
        let t_wall = t();
        let full = [0.0, 0.0, self.w as f32, self.h as f32];

        // 1. Статичный пакет (обои) → текстура, только при смене ключа.
        let mut wall_changed = false;
        for b in &frame.batches {
            if b.cache_key != 0 {
                if b.cache_key != self.wall_key {
                    let fading = self.wall_key != 0 && !frame.fresh_background
                        && frame.background_fraction.is_some();
                    // The host has pinned the current texture's guest pages.
                    // Interpolate in place, rasterizing only the destination.
                    let mut target = if fading { alloc::vec![0; self.wall.len()] } else { Vec::new() };
                    rasterize_range(
                        frame,
                        atlas,
                        b.start as usize,
                        b.end as usize,
                        if fading { &mut target } else { &mut self.wall },
                        self.w,
                        self.h,
                    );
                    if fading {
                        self.wall_fade.begin(target);
                    } else {
                        self.wall_fade.discard();
                        wall_changed = true;
                    }
                    self.wall_key = b.cache_key;
                }
                wall_changed |= self.wall_fade.advance(&mut self.wall,frame.background_fraction);
                break;
            }
        }
        self.stats.wall_ms = ((t() - t_wall) * 1000.0) as f32;

        // 2. Атлас глифов: только грязная область.
        let gen_changed = atlas.generation != self.atlas_gen;
        let dirty = atlas.take_dirty();
        let glyph_dirty = if gen_changed {
            self.atlas_gen = atlas.generation;
            Some([0, 0, ATLAS_SIZE, ATLAS_SIZE])
        } else {
            dirty
        };

        // 3. Список примитивов для GPU (пути → спрайты, обои → картинка).
        let mut insts = core::mem::take(&mut self.insts);
        insts.clear();
        let t_bake = t();
        self.sprites.stream_count = frame
            .previews
            .iter()
            .filter(|photo| media::needs_slot(photo))
            .count();
        // Never invalidate UVs assigned earlier in this pass. If a shelf
        // overflows, compact the atlas once and rebuild the whole command
        // list before the first upload. A truly oversized frame uses the
        // original fallback for any item that did not fit on the second pass.
        for attempt in 0..2 {
            self.sprites.exhausted = false;
            for slot in &mut self.sprites.streams {
                slot.used = false;
            }
            self.ranges.clear();
            for b in &frame.batches {
                let start = insts.len();
                if b.cache_key != 0 {
                    let mut img = Instance::default();
                    img.rect = full;
                    img.uv = [0.0, 0.0, 1.0, 1.0];
                    img.color0 = [1.0; 4];
                    img.params[0] = 6.0;
                    img.clip = [0.0, 0.0, self.w as f32, self.h as f32];
                    img.extra[1] = 1.0;
                    insts.push(img);
                } else {
                    for (i, inst) in frame.instances[b.start as usize..b.end as usize]
                        .iter()
                        .enumerate()
                    {
                        if insts.len() >= MAX_INSTANCES {
                            break;
                        }
                        if let Ok(index) = frame
                            .previews
                            .binary_search_by_key(&(b.start as usize + i), |p| p.position)
                        {
                            insts.push(self.preview_sprite(inst, &frame.previews[index]).unwrap_or(*inst));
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
                self.ranges.push((start, insts.len(), b.capture != 0));
            }
            if !self.sprites.exhausted || attempt == 1 {
                break;
            }
            self.sprites.reset();
            self.sprites.dirty = None;
            insts.clear();
        }
        self.insts = insts;
        self.stats.bake_ms = ((t() - t_bake) * 1000.0) as f32;
        let sprite_dirty = self.sprites.dirty.take();
        let composed = t();
        let scene = compute::Scene {
            size: [self.w, self.h],
            clear: frame.clear,
            instances: &self.insts,
            batches: &self.ranges,
            blur: self.blur,
            images: compute::Images {
                wallpaper: &self.wall,
                changed: wall_changed,
                glyphs: &atlas.pixels,
                glyph_dirty,
                sprites: &self.sprites.pixels,
                sprite_dirty,
            },
        };
        let outcome = dev.compose(self.res_scene, scene)?;
        if outcome != compute::Outcome::Fallback {
            self.compute_last = true;
            self.stats.computed = true;
            self.stats.instances = self.insts.len();
            self.stats.captures = self.ranges.iter().filter(|r| r.2 && self.blur).count();
            if outcome == compute::Outcome::Unchanged {
                self.stats.unchanged = true;
                return Ok(());
            }
            dev.present(self.res_scene, self.w, self.h)?;
            let submitted = t();
            dev.finish()?;
            let finished = t();
            self.stats.queue_ms = ((submitted - composed) * 1000.0) as f32;
            self.stats.finish_ms = ((finished - submitted) * 1000.0) as f32;
            self.stats.submit_ms = ((finished - composed) * 1000.0) as f32;
            return Ok(());
        }
        // A backend switch invalidates every GL texture. Never mix a newer
        // cached atlas on the guest with stale texels on the device.
        let refresh = core::mem::take(&mut self.compute_last);
        if wall_changed || refresh {
            dev.upload(self.res_wall, 0, 0, self.w, self.h, 0, self.w * 4)?;
        }
        if let Some(d) = if refresh {
            Some([0, 0, ATLAS_SIZE, ATLAS_SIZE])
        } else {
            glyph_dirty
        } {
            dev.upload(
                self.res_atlas,
                d[0],
                d[1],
                d[2] - d[0],
                d[3] - d[1],
                (d[1] * ATLAS_SIZE + d[0]) as u64,
                ATLAS_SIZE,
            )?;
        }
        if let Some(d) = if refresh {
            Some([0, 0, SPRITE_ATLAS, SPRITE_ATLAS])
        } else {
            sprite_dirty
        } {
            dev.upload(
                self.res_sprites,
                d[0],
                d[1],
                d[2] - d[0],
                d[3] - d[1],
                ((d[1] * SPRITE_ATLAS + d[0]) * 4) as u64,
                SPRITE_ATLAS * 4,
            )?;
        }

        let t_encode = t();
        // 4. Четыре угла на примитив; спрайты используют уже сглаженный растр.
        let n = self.insts.len();
        let off = n * QUAD_WORDS;
        for (inst, quad) in self
            .insts
            .iter()
            .zip(self.vbuf[..off].chunks_exact_mut(QUAD_WORDS))
        {
            pack_quad(inst, quad);
        }
        self.stats.instances = n;
        self.stats.vertex_bytes = off * 4;

        // 5. Команды: очистка, пакеты (со снимками стекла), показ.
        self.enc.clear();
        self.ui_state();
        self.enc.clear_color(frame.clear);
        let mut chunk = 0usize;
        for index in 0..self.ranges.len() {
            let (start, end, capture) = self.ranges[index];
            if capture && self.blur {
                self.capture();
                self.ui_state();
            }
            // Вершины — прямо в потоке команд (RESOURCE_INLINE_WRITE) порциями
            // по 32 КиБ в начало буфера: под QEMU/Windows до GPU доходят только
            // первые 32 КиБ вершинного буфера (проверено снимками экрана).
            // Команды исполняются по порядку, поэтому «запись → draw»
            // порциями даёт любое число примитивов в кадре.
            let mut at = start;
            while at < end {
                let k = (end - at).min(CHUNK_INSTANCES);
                if chunk >= self.res_vbufs.len() {
                    break; // кадр больше пула — остаток не рисуем
                }
                let vb = self.res_vbufs[chunk];
                chunk += 1;
                let words = &self.vbuf[at * QUAD_WORDS..(at + k) * QUAD_WORDS];
                self.enc.inline_write_words(vb, 0, words);
                self.enc.vertex_buffer(VERTEX_BYTES as u32, 0, vb);
                self.enc.draw(0, (k * 6) as u32, true);
                at += k;
            }
        }
        let t_sub = t();
        self.stats.encode_ms = ((t_sub - t_encode) * 1000.0) as f32;
        dev.submit(&self.enc.buf)?;
        dev.present(self.res_scene, self.w, self.h)?;
        let _ = (&self.ibuf, &self.blit, self.res_cap);
        let t_finish = t();
        self.stats.queue_ms = ((t_finish - t_sub) * 1000.0) as f32;
        let r = dev.finish();
        let finished = t();
        self.stats.finish_ms = ((finished - t_finish) * 1000.0) as f32;
        self.stats.submit_ms = ((finished - t_sub) * 1000.0) as f32;
        r
    }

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
    struct Recorder {
        next: u32,
        submits: usize,
        uploads: usize,
        words: usize,
        presents: usize,
    }

    impl GpuDevice for Recorder {
        fn create_resource(&mut self, _d: ResourceDesc) -> Result<u32, String> {
            self.next += 1;
            Ok(self.next)
        }
        fn destroy_resource(&mut self, _r: u32) -> Result<(), String> {
            Ok(())
        }
        fn attach_backing(&mut self, _r: u32, addr: u64, len: u32) -> Result<(), String> {
            assert!(addr != 0 && len > 0);
            Ok(())
        }
        fn upload(&mut self, _r: u32, _x: u32, _y: u32, w: u32, h: u32, _o: u64, _s: u32) -> Result<(), String> {
            assert!(w > 0 && h > 0);
            self.uploads += 1;
            Ok(())
        }
        fn submit(&mut self, cmds: &[u32]) -> Result<(), String> {
            // Заголовки должны точно покрывать поток.
            let mut i = 0;
            while i < cmds.len() {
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
            Ok(())
        }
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
        let mut dev = Recorder { next: 0, submits: 0, uploads: 0, words: 0, presents: 0 };
        let d = Desktop::new(orbita_ui::system::DemoSystem::boxed());
        let mut r = GpuRenderer::new(&mut dev, 640, 400, &d.ui.p.fonts.atlas).unwrap();
        let data = orbita_ui::shell::Wallpaper::ALL.iter().find_map(|w| w.preview_png()).unwrap();
        let mut photo = orbita_ui::gfx::PreviewDraw {
            position: 0, identity: 99, stream:None, card: [0,0,64,48], radius: 5,
            image: alloc::sync::Arc::new(orbita_ui::gfx::bitmap::BitmapWallpaper::decode_png(data).unwrap()),
        };
        let first = r.preview_sprite(&Instance::default(), &photo).unwrap();
        photo.card[0] += 42;
        let faded = Instance { color0: [1.,1.,1.,0.42], ..Instance::default() };
        let second = r.preview_sprite(&faded, &photo).unwrap();
        assert_eq!(second.color0[3], 0.42);
        assert_eq!(second.uv, first.uv);
        assert_eq!(second.rect[0],42.);
        let drift = Instance { uv: [0.25, -0.75, 0., 0.], ..faded };
        let lifted = r.preview_sprite(&drift, &photo).unwrap();
        assert_eq!(lifted.rect, [42.25, -0.75, 64., 48.]);
        assert_eq!(lifted.uv, first.uv);
        assert_eq!(r.stats.baked,1);
    }

    #[test]
    fn scaling_a_movie_keeps_one_atlas_slot_and_replicates_the_edge() {
        let mut dev = Recorder { next: 0, submits: 0, uploads: 0, words: 0, presents: 0 };
        let d = Desktop::new(orbita_ui::system::DemoSystem::boxed());
        let mut r = GpuRenderer::new(&mut dev, 640, 400, &d.ui.p.fonts.atlas).unwrap();
        let data = orbita_ui::shell::Wallpaper::ALL.iter().find_map(|w| w.preview_png()).unwrap();
        let image=orbita_ui::gfx::bitmap::BitmapWallpaper::decode_png(data).unwrap();
        let (w,h)=image.dimensions();
        let mut p=orbita_ui::gfx::PreviewDraw{
            position:0,identity:123,stream:Some(7),card:[-33,27,1920,1080],radius:0,
            image:alloc::sync::Arc::new(image),
        };
        let first=r.preview_sprite(&Instance::default(),&p).unwrap();
        assert_eq!(first.rect,[-33.,27.,1920.,1080.]);
        assert_eq!(r.sprites.dirty.take(),Some([0,0,w as u32+2,h as u32+2]));
        let stride=SPRITE_ATLAS as usize;
        let at=|x:usize,y:usize|r.sprites.pixels[y*stride+x];
        assert_ne!(at(1,1),0);
        assert_eq!(at(0,0),at(1,1));
        assert_eq!(at(w+1,h+1),at(w,h));
        p.card=[3,8,3840,2160];
        let moved=r.preview_sprite(&Instance::default(),&p).unwrap();
        assert_eq!(first.uv,moved.uv);
        assert!(r.sprites.dirty.is_none());
        for i in 0..100 {
            r.sprites.streams[0].used=false;
            p.identity+=1;
            let frame=r.preview_sprite(&Instance::default(),&p).unwrap();
            assert_eq!(frame.uv,first.uv,"frame {i}");
        }
        assert_eq!(r.sprites.streams.len(),1);
        assert_eq!(r.sprites.resets,0);
        p.identity+=1;
        let independent=r.preview_sprite(&Instance::default(),&p).unwrap();
        assert_ne!(independent.uv,first.uv);
    }

    #[test]
    fn scanout_area_is_bounded_before_resource_creation() {
        assert_eq!(checked_pixels(4096, 2160), Ok(8_847_360));
        assert_eq!(checked_pixels(2160, 3840), Ok(8_294_400));
        for (w, h) in [(0, 0), (u32::MAX, 2), (8193, 1), (1, 8193), (4096, 4096)] {
            let mut dev = Recorder { next: 0, submits: 0, uploads: 0, words: 0, presents: 0 };
            assert!(GpuRenderer::create_targets(&mut dev, w, h).is_err());
            assert_eq!(dev.next, 0);
        }
    }

    #[test]
    fn renders_desktop_frame() {
        let mut dev = Recorder { next: 0, submits: 0, uploads: 0, words: 0, presents: 0 };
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
        assert_eq!(dev.presents, 3);
        assert!((r.stats.encode_ms - 10.0).abs() < 0.001);
        assert!((r.stats.queue_ms - 10.0).abs() < 0.001);
        assert!((r.stats.finish_ms - 10.0).abs() < 0.001);
        assert!((r.stats.submit_ms - 20.0).abs() < 0.001);
        // Иконки запекаются в первом кадре и потом берутся из кэша.
        assert_eq!(r.stats.baked, 0, "в установившемся кадре нет новых спрайтов");
    }
}
