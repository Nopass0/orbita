//! BSP publishes immutable commands and a private atlas. Only the BSP touches GOP.
use alloc::{sync::Arc, vec::Vec};
use orbita_arch_x86_64::smp_ap;
use orbita_ui::{
    Rect,
    gfx::{
        Frame,
        soft::{RasterScratch, SoftRenderer},
        text::Atlas,
    },
};
use spin::Mutex;

struct Scene {
    renderer: SoftRenderer,
    atlas: Option<Atlas>,
    frame: Frame,
    damage: Vec<Rect>,
}

struct Band {
    start: usize,
    pixels: Vec<u32>,
    scratch: RasterScratch,
    painted_by: u32,
}

impl Band {
    fn draw(&mut self, scene: &Scene) {
        self.painted_by = smp_ap::apic_id();
        scene.renderer.compose_rows(
            &scene.frame,
            scene.atlas.as_ref().unwrap(),
            &scene.damage,
            self.start,
            &mut self.pixels,
            scene.frame.width as usize,
            &mut self.scratch,
        );
    }
}

struct Work {
    scene: Arc<Scene>,
    bands: Vec<Band>,
    elapsed: f32,
}

// The owner takes work from the same queue as its helpers. A worker busy
// decoding a wallpaper never blocks its assigned band. A completion returns
// exclusive ownership of the backing memory after dropping the scene ref.
static PENDING: Mutex<Vec<(Band, Arc<Scene>)>> = Mutex::new(Vec::new());
static PAINTED: Mutex<Vec<Band>> = Mutex::new(Vec::new());

fn paint_available() {
    loop {
        let Some((mut band, scene)) = PENDING.lock().pop() else {
            break;
        };
        band.draw(&scene);
        drop(scene);
        PAINTED.lock().push(band);
    }
}

impl Work {
    fn compose(&mut self) {
        let count = self.bands.len();
        let area: f32 = self.scene.damage.iter().map(|r| r.w * r.h).sum();
        if area <= 0. {
            return;
        }
        if count < 2 || area < 90_000. {
            for band in &mut self.bands {
                band.draw(&self.scene);
            }
            return;
        }
        {
            let mut jobs = PENDING.lock();
            for band in self.bands.drain(..) {
                jobs.push((band, self.scene.clone()));
            }
        }
        let helpers = (smp_ap::online_workers() as usize).min(count);
        for cpu in 1..helpers {
            let _ = smp_ap::submit_to(cpu, paint_available);
        }
        paint_available();
        loop {
            {
                let mut done = PAINTED.lock();
                if done.len() == count {
                    core::mem::swap(&mut self.bands, &mut done);
                    break;
                }
            }
            core::hint::spin_loop();
        }
        self.bands.sort_unstable_by_key(|b| b.start);
    }
}

static QUEUED: Mutex<Option<Work>> = Mutex::new(None);
static DONE: Mutex<Option<Work>> = Mutex::new(None);

enum Background {
    Idle,
    Queued(Frame, Atlas),
    Building,
    Ready(SoftRenderer),
}
static BACKGROUND: Mutex<Background> = Mutex::new(Background::Idle);

fn build_background() {
    let job = core::mem::replace(&mut *BACKGROUND.lock(), Background::Building);
    let Background::Queued(frame, atlas) = job else {
        unreachable!()
    };
    let next = SoftRenderer::prepare_background(&frame, &atlas).unwrap();
    *BACKGROUND.lock() = Background::Ready(next);
}

// Keep the previous cache and its blur as one unit. Only the private frame
// snapshot is patched, so a newer preference can supersede an in-flight job.
fn background(work: &mut Scene) {
    if smp_ap::online_workers() < 2 || work.frame.fresh_background {
        return;
    }
    let Some(i) = work.frame.batches.iter().position(|b| b.cache_key != 0) else {
        return;
    };
    let desired = work.frame.batches[i].cache_key;
    let mut slot = BACKGROUND.lock();
    if matches!(*slot, Background::Ready(_)) {
        if let Background::Ready(next) = core::mem::replace(&mut *slot, Background::Idle) {
            if next.background_key() == desired {
                work.renderer.accept_background(next, &work.frame);
            }
        }
    }
    let current = work.renderer.background_key();
    if current == 0 || desired == current {
        return;
    }
    if matches!(*slot, Background::Idle) {
        let mut atlas = None;
        work.atlas.as_mut().unwrap().sync_raster(&mut atlas);
        *slot = Background::Queued(work.frame.clone(), atlas.unwrap());
        if !smp_ap::submit_to(1, build_background) {
            *slot = Background::Idle;
        }
    }
    work.frame.batches[i].cache_key = current;
}

fn render() {
    let mut work = QUEUED.lock().take().expect("one job per submission");
    let start = super::now_s();
    let scene = Arc::get_mut(&mut work.scene).expect("previous bands returned");
    background(scene);
    scene.damage = scene
        .renderer
        .plan(&scene.frame, scene.atlas.as_ref().unwrap(), |_| {});
    work.compose();
    work.elapsed = ((super::now_s() - start) * 1000.) as f32;
    *DONE.lock() = Some(work);
}

pub(super) struct Pipeline {
    idle: Option<Work>,
    logged_parallel: bool,
}

impl Pipeline {
    pub(super) fn start(
        renderer: &mut SoftRenderer,
        pixels: &mut Vec<u32>,
        width: u32,
    ) -> Option<Self> {
        if pixels.is_empty()
            || smp_ap::online_workers() == 0
            || cfg!(any(
                feature = "screenshot-preview",
                feature = "wallpaper-timing"
            ))
        {
            return None;
        }
        let width = width as usize;
        let height = pixels.len() / width;
        let cores = smp_ap::online_workers() as usize;
        let count = if cores < 2 {
            1
        } else {
            (cores * 4).min((height / 64).max(1))
        };
        let mut bands = Vec::with_capacity(count);
        // Split the existing back buffer once. No full-frame copies on submit
        // or present, and no mutable slice is ever shared between APs.
        for i in (1..count).rev() {
            let start = i * height / count;
            bands.push(Band {
                start,
                pixels: pixels.split_off(start * width),
                scratch: RasterScratch::default(),
                painted_by: 0,
            });
        }
        pixels.shrink_to_fit();
        bands.push(Band {
            start: 0,
            pixels: core::mem::take(pixels),
            scratch: RasterScratch::default(),
            painted_by: 0,
        });
        bands.reverse();
        let scene = Arc::new(Scene {
            renderer: core::mem::replace(renderer, SoftRenderer::new(0, 0)),
            atlas: None,
            frame: Frame::default(),
            damage: Vec::new(),
        });
        let work = Work {
            scene,
            bands,
            elapsed: 0.,
        };
        Some(Self { idle: Some(work), logged_parallel: false })
    }

    pub(super) fn ready(&self) -> bool {
        self.idle.is_some()
    }

    pub(super) fn present(
        &mut self,
        fb: &mut super::Framebuffer,
        mut displays: Option<&mut super::monitors::Monitors>,
    ) -> Option<(bool, f32)> {
        let work = DONE.lock().take()?;
        for (i, band) in work.bands.iter().enumerate() {
            let stride = work.scene.frame.width;
            if let Some(heads) = displays.as_deref_mut() {
                let next = work.bands.get(i+1).map_or(&[][..], |b| b.pixels.as_slice());
                heads.rows(&band.pixels, stride, band.start, next, &work.scene.damage);
            } else {
                super::present_rows(fb, &band.pixels, stride, band.start, &work.scene.damage);
            }
        }
        if !self.logged_parallel && !work.scene.damage.is_empty() {
            let distinct = work.bands.iter().enumerate().filter(|(i, band)|
                !work.bands[..*i].iter().any(|prior| prior.painted_by == band.painted_by)
            ).count();
            if distinct > 1 {
                crate::println!("Orbita OS: parallel composition bands={} cpus={}", work.bands.len(), distinct);
                self.logged_parallel = true;
            }
        }
        let updated = (!work.scene.damage.is_empty(), work.elapsed);
        self.idle = Some(work);
        Some(updated)
    }

    pub(super) fn submit(&mut self, painter: &mut orbita_ui::gfx::Painter) {
        let Some(mut work) = self.idle.take() else {
            return;
        };
        let scene = Arc::get_mut(&mut work.scene).expect("idle scene");
        painter.fonts.atlas.sync_raster(&mut scene.atlas);
        scene.frame.clone_from(painter.frame());
        *QUEUED.lock() = Some(work);
        if !smp_ap::submit_to(0, render) {
            render();
        }
    }
}

use orbita_ui::{Desktop, gfx::bitmap::BitmapWallpaper, shell::Wallpaper};

enum Decode {
    Idle,
    Requested(Wallpaper),
    Ready(Wallpaper, Option<BitmapWallpaper>),
}
static WALL: Mutex<Decode> = Mutex::new(Decode::Idle);

fn decode() {
    let Decode::Requested(preset) = *WALL.lock() else {
        return;
    };
    let image = preset.decode();
    *WALL.lock() = Decode::Ready(preset, image);
}

/// Coalesce rapid selections. Stale results never replace a newer choice.
pub(super) fn prepare_wallpaper(desktop: &mut Desktop) -> Option<Wallpaper> {
    if smp_ap::online_workers() == 0 {
        return None;
    }
    let mut slot = WALL.lock();
    if matches!(*slot, Decode::Ready(..)) {
        if let Decode::Ready(preset, image) = core::mem::replace(&mut *slot, Decode::Idle) {
            desktop.install_wallpaper(preset, image);
        }
    }
    let desired = desktop.settings.wallpaper;
    if !desktop.wallpaper_needs_decode() {
        return None;
    }
    if matches!(*slot, Decode::Idle) {
        *slot = Decode::Requested(desired);
        if !smp_ap::submit_to((smp_ap::online_workers() - 1) as usize, decode) {
            *slot = Decode::Idle;
        }
    }
    Some(desired)
}
