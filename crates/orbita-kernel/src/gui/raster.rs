//! BSP publishes immutable commands and a private atlas. Only the BSP touches GOP.
use alloc::{sync::Arc, vec, vec::Vec};
use orbita_arch_x86_64::smp_ap;
use orbita_ui::{
    Rect,
    gfx::{Frame, soft::{RasterScratch, SoftRenderer, parallel_damage}, text::Atlas, timing::FrameStamp},
};
use spin::Mutex;

struct Band {
    pixels: Vec<u32>,
    scratch: RasterScratch,
}

impl Band {
    fn new(len: usize) -> Self {
        Self { pixels: vec![0; len], scratch: RasterScratch::default() }
    }
}

struct Work {
    renderer: SoftRenderer,
    split: usize,
    bands: [Mutex<Band>; 2],
    atlas: Option<Atlas>,
    frame: Frame,
    damage: Vec<Rect>,
    start: f64,
    stamp: FrameStamp,
    elapsed: f32,
    clear: Option<[f32; 4]>,
    parallel: bool,
}

static QUEUED: Mutex<Option<Work>> = Mutex::new(None);
static SECOND: Mutex<Option<Arc<Work>>> = Mutex::new(None);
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
fn background(work: &mut Work) {
    if smp_ap::online_workers() < 2 {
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
                work.renderer = next;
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
            return;
        }
    }
    work.frame.batches[i].cache_key = current;
    // Keep the matching clear colour as well, or a theme transition would
    // build the new background synchronously under the old key on AP1.
    if let Some(clear) = work.clear {
        work.frame.clear = clear;
    }
}

fn paint(work: &Work, index: usize) {
    let mut band = work.bands[index].lock();
    let Band { pixels, scratch } = &mut *band;
    if pixels.is_empty() { return; }
    work.renderer.paint_rows(
        &work.frame, work.atlas.as_ref().unwrap(), &work.damage,
        if index == 0 { 0 } else { work.split },
        pixels, work.frame.width as usize, scratch,
    );
}

fn publish(mut work: Work) {
    work.elapsed = ((super::now_s() - work.start) * 1000.) as f32;
    *DONE.lock() = Some(work);
}

fn paint_parallel(work: Arc<Work>, index: usize) {
    paint(&work, index);
    // Both workers relinquish their one strong reference here. Exactly the
    // last one publishes the complete frame. No worker waits on another CPU.
    if let Some(work) = Arc::into_inner(work) {
        publish(work);
    }
}

fn paint_second() {
    let work = SECOND.lock().take().expect("one band per submission");
    paint_parallel(work, 1);
}

fn render() {
    let mut work = QUEUED.lock().take().expect("one job per submission");
    work.start = super::now_s();
    background(&mut work);
    work.clear = Some(work.frame.clear);
    work.damage = work.renderer.prepare_frame(&work.frame, work.atlas.as_ref().unwrap());
    let workers = smp_ap::online_workers();
    work.parallel = workers >= 2 && parallel_damage(&work.damage, work.split)
        && !matches!(*BACKGROUND.lock(), Background::Queued(..) | Background::Building)
        && (workers > 2 || !matches!(*WALL.lock(), Decode::Requested(_)));
    if work.parallel {
        let work = Arc::new(work);
        *SECOND.lock() = Some(Arc::clone(&work));
        if !smp_ap::submit_to(1, paint_second) {
            // Queue full. Retain exclusive ownership and paint both bands here.
            drop(SECOND.lock().take());
            let mut work = Arc::into_inner(work).unwrap();
            work.parallel = false;
            paint(&work, 0);
            paint(&work, 1);
            publish(work);
        } else {
            paint_parallel(work, 0);
        }
    } else {
        if !work.damage.is_empty() {
            paint(&work, 0);
            paint(&work, 1);
        }
        publish(work);
    }
}

pub(super) struct Pipeline {
    idle: Option<Work>,
    pending: Option<FrameStamp>,
    logged_parallel: bool,
}

impl Pipeline {
    pub(super) fn start(renderer: &mut SoftRenderer, width: usize, height: usize) -> Option<Self> {
        let workers = smp_ap::online_workers();
        if workers == 0
            || cfg!(any(
                feature = "screenshot-preview",
                feature = "wallpaper-timing"
            ))
        {
            return None;
        }
        let split = if workers >= 2 { height / 2 } else { height };
        let work = Work {
            renderer: core::mem::replace(renderer, SoftRenderer::new(0, 0)),
            split,
            bands: [
                Mutex::new(Band::new(width * split)),
                Mutex::new(Band::new(width * (height - split))),
            ],
            atlas: None,
            frame: Frame::default(),
            damage: Vec::new(),
            start: 0.,
            stamp: FrameStamp::default(),
            elapsed: 0.,
            clear: None,
            parallel: false,
        };
        Some(Self { idle: Some(work), pending: None, logged_parallel: false })
    }

    pub(super) fn present(&mut self, fb: &mut super::Framebuffer) -> Option<(bool, f32, FrameStamp)> {
        let mut work = DONE.lock().take()?;
        if work.parallel && !self.logged_parallel {
            self.logged_parallel = true;
            orbita_std::println!("Orbita OS: gui parallel raster complete (2 AP bands)");
        }
        for (index, band) in work.bands.iter_mut().enumerate() {
            let pixels = &band.get_mut().pixels;
            if !pixels.is_empty() {
                super::present_gop_rows(fb, pixels, work.frame.width, index * work.split, &work.damage);
            }
        }
        let updated = (!work.damage.is_empty(), work.elapsed, work.stamp);
        self.idle = Some(work);
        Some(updated)
    }

    pub(super) fn submit(&mut self, painter: &mut orbita_ui::gfx::Painter, stamp: FrameStamp) {
        self.pending = Some(stamp.replacing(self.pending));
        self.flush_pending(painter);
    }

    // The BSP owns the latest painter. Leave it untouched while busy and
    // sample it immediately after completion, even if no new input arrives.
    pub(super) fn flush_pending(&mut self, painter: &mut orbita_ui::gfx::Painter) {
        let Some(stamp) = self.pending else { return };
        let Some(mut work) = self.idle.take() else {
            return;
        };
        painter.fonts.atlas.sync_raster(&mut work.atlas);
        work.frame.clone_from(painter.frame());
        work.stamp = stamp;
        *QUEUED.lock() = Some(work);
        if smp_ap::submit_to(0, render) {
            self.pending = None;
        } else {
            self.idle = QUEUED.lock().take();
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
    let image = preset
        .png()
        .and_then(|data| BitmapWallpaper::decode_png(data).ok());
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
    if desired == desktop.committed_wallpaper() || desired.png().is_none() {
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
