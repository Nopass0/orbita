//! BSP publishes immutable commands and a private atlas. Only the BSP touches GOP.
use alloc::{sync::Arc, vec, vec::Vec};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use orbita_arch_x86_64::smp_ap;
use orbita_ui::{
    Rect,
    gfx::{Frame, bands::Bands, soft::{RasterScratch, SavedScene, SoftRenderer, ThemePreview}, text::Atlas, timing::FrameStamp},
    shell::wallpaper,
    tokens::{AccentChoice, Theme, ThemeMode},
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
    plan: Bands,
    bands: Vec<Mutex<Band>>,
    atlas: Option<Atlas>,
    frame: Frame,
    damage: Vec<Rect>,
    switched: bool,
    start: f64,
    stamp: FrameStamp,
    elapsed: f32,
    clear: Option<[f32; 4]>,
    painters: AtomicUsize,
}

static QUEUED: Mutex<Option<Work>> = Mutex::new(None);
static HELPERS: Mutex<Vec<Arc<Work>>> = Mutex::new(Vec::new());
static DONE: Mutex<Option<Work>> = Mutex::new(None);

enum Background {
    Idle,
    Queued(Frame, Atlas),
    Warmup(Alternate),
    Preview(SavedScene, ThemePreview),
    Building,
    Ready(SavedScene),
}
static BACKGROUND: Mutex<Background> = Mutex::new(Background::Idle);
static REDRAW: AtomicBool = AtomicBool::new(false);
static CANCEL_PREVIEW: AtomicBool = AtomicBool::new(false);

// Wake the BSP without waiting for the next idle frame. Only repaint the
// current selection, even if it changed while a worker was preparing it.
pub(super) fn take_redraw() -> bool {
    REDRAW.load(Ordering::Acquire) && REDRAW.swap(false, Ordering::AcqRel)
}

struct Alternate {
    preset: Wallpaper,
    mode: ThemeMode,
    accent: AccentChoice,
    noise: bool,
    width: u32,
    height: u32,
    scale: f32,
}

impl Alternate {
    fn prepare(self) -> Option<SoftRenderer> {
        let (w, h) = (self.width, self.height);
        let theme = Theme::for_mode(self.mode).with_accent(self.accent);
        SoftRenderer::prewarm_background(w, h, crate::ALLOCATOR.stats().free_bytes, |p| {
            p.begin_frame(w, h, self.scale, theme.surface_base);
            p.begin_cached(wallpaper::cache_key(&theme, self.preset, w, h, self.noise));
            wallpaper::draw(p, &theme, self.preset, p.screen, self.noise);
            p.end_cached();
            p.end_frame();
        })
    }
}

fn build_background() {
    let job = core::mem::replace(&mut *BACKGROUND.lock(), Background::Building);
    let next = match job {
        Background::Queued(frame, atlas) => SoftRenderer::prepare_background(&frame, &atlas),
        Background::Warmup(alt) => {
            let result = alt.prepare();
            if result.is_some() {
                orbita_std::println!("Orbita OS: gui alternate wallpaper ready");
            }
            result
        }
        _ => unreachable!(),
    };
    *BACKGROUND.lock() = next.map_or(Background::Idle, |s| Background::Ready(SavedScene::new(s)));
    REDRAW.store(true, Ordering::Release);
}

// The standby renderer and every input are privately owned. No locks are
// held while rasterizing. A concurrent edit is handled by the usual damage
// comparison on the next real frame, never by displaying the preview as-is.
fn prepare_scene() {
    let job = core::mem::replace(&mut *BACKGROUND.lock(), Background::Building);
    let Background::Preview(mut scene, input) = job else { unreachable!() };
    let ready = scene.precompose(input, smp_ap::online_workers() as usize,
        crate::ALLOCATOR.stats().free_bytes, || CANCEL_PREVIEW.load(Ordering::Acquire));
    *BACKGROUND.lock() = Background::Ready(scene);
    if ready {
        orbita_std::println!("Orbita OS: gui alternate scene ready");
    }
    REDRAW.store(true, Ordering::Release);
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
    let current = work.renderer.background_key();
    if current == 0 || desired == current {
        return;
    }
    let mut slot = BACKGROUND.lock();
    if let Background::Ready(next) = &mut *slot {
        if next.exchange(desired, &mut work.renderer, &mut work.bands,
            |band| &mut band.get_mut().pixels, crate::ALLOCATOR.stats().free_bytes)
        {
            work.switched = true;
            return;
        }
        // Release the spare pair before allocating another one. A third
        // selection never retains three full wallpaper surfaces at once.
        *slot = Background::Idle;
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
        work.plan.rows(index).start,
        pixels, work.frame.width as usize, scratch,
    );
}

fn publish(mut work: Work) {
    // Raster damage is relative to the saved theme. The display still
    // contains the other theme, including when the saved frame was exact.
    if work.switched {
        work.damage.clear();
        work.damage.push(Rect::new(0., 0., work.frame.width as f32, work.frame.height as f32));
        work.switched = false;
    }
    work.elapsed = ((super::now_s() - work.start) * 1000.) as f32;
    *DONE.lock() = Some(work);
}

fn paint_available(work: &Work) {
    if let Some(first) = work.plan.claim() {
        work.painters.fetch_add(1, Ordering::Relaxed);
        paint(work, first);
        while let Some(index) = work.plan.claim() {
            paint(work, index);
        }
    }
}

fn finish(work: Arc<Work>) {
    paint_available(&work);
    // Each admitted worker has one strong reference. The last one owns
    // the frame and publishes all completed rows without a spin barrier.
    if let Some(work) = Arc::into_inner(work) {
        publish(work);
    }
}

fn assist() {
    let work = HELPERS.lock().pop().expect("one frame per admitted painter");
    finish(work);
}

fn render() {
    let mut work = QUEUED.lock().take().expect("one job per submission");
    work.start = super::now_s();
    background(&mut work);
    work.clear = Some(work.frame.clear);
    work.damage = work.renderer.prepare_frame(&work.frame, work.atlas.as_ref().unwrap());
    if !work.damage.is_empty() {
        CANCEL_PREVIEW.store(true, Ordering::Release);
    }
    *work.painters.get_mut() = 0;
    let painters = work.plan.prepare(&work.damage);
    if painters < 2 {
        paint_available(&work);
        publish(work);
        return;
    }
    let work = Arc::new(work);
    {
        // Never queue a band behind an app quantum or wallpaper decode.
        // If all helpers are busy the primary drains the list on its own.
        let mut slots = HELPERS.lock();
        debug_assert!(slots.is_empty());
        for cpu in 1..smp_ap::online_workers() as usize {
            if slots.len() + 1 == painters { break; }
            if smp_ap::submit_if_idle(cpu, assist) {
                slots.push(Arc::clone(&work));
            }
        }
    }
    finish(work);
}

pub(super) struct Pipeline {
    idle: Option<Work>,
    pending: Option<FrameStamp>,
    logged_parallel: usize,
    warmed: bool,
    settled: Option<u64>,
    predicted: Option<u64>,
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
        let plan = Bands::new(height, workers as usize);
        let bands = (0..plan.count())
            .map(|i| Mutex::new(Band::new(width * plan.rows(i).len())))
            .collect();
        let work = Work {
            renderer: core::mem::replace(renderer, SoftRenderer::new(0, 0)),
            plan,
            bands,
            atlas: None,
            frame: Frame::default(),
            damage: Vec::new(),
            switched: false,
            start: 0.,
            stamp: FrameStamp::default(),
            elapsed: 0.,
            clear: None,
            painters: AtomicUsize::new(0),
        };
        Some(Self { idle: Some(work), pending: None, logged_parallel: 1, warmed: false,
            settled: None, predicted: None })
    }

    // Called on an idle heartbeat after startup animations settle. Leave a
    // busy AP, a pending real request or a previously prepared pair alone.
    pub(super) fn warm_background(&mut self, desktop: &Desktop) {
        if self.pending.is_some() || smp_ap::online_workers() < 2 { return; }
        let Some(work) = &self.idle else { return; };
        let preset = desktop.committed_wallpaper();
        if work.renderer.background_key() == 0 || preset.png().is_some()
            || preset != desktop.settings.wallpaper || !matches!(*WALL.lock(), Decode::Idle)
        {
            return;
        }
        let Some(mut slot) = BACKGROUND.try_lock() else { return; };
        let alternate = Alternate {
            preset,
            mode: match desktop.settings.mode {
                ThemeMode::Dark => ThemeMode::Light,
                ThemeMode::Light => ThemeMode::Dark,
            },
            accent: desktop.settings.accent,
            noise: desktop.settings.look.noise,
            width: work.frame.width,
            height: work.frame.height,
            scale: desktop.ui.p.scale,
        };
        if let Background::Ready(scene) = &*slot {
            if !work.damage.is_empty() { return; }
            let Some(layout) = ThemePreview::layout_key(&work.frame) else { return; };
            // Wait for two quiet heartbeats at the same window positions.
            if self.settled.replace(layout) != Some(layout) || self.predicted == Some(layout) {
                return;
            }
            let target = Theme::for_mode(alternate.mode).with_accent(alternate.accent);
            let key = wallpaper::cache_key(&target, preset, alternate.width, alternate.height, alternate.noise);
            let Some(atlas) = &work.atlas else { return; };
            let Some(input) = scene.preview(&work.frame, atlas, desktop.ui.theme, target,
                key, crate::ALLOCATOR.stats().free_bytes) else { return; };
            if smp_ap::submit_if_idle(1, prepare_scene) {
                let Background::Ready(scene) = core::mem::replace(&mut *slot, Background::Idle)
                    else { unreachable!() };
                CANCEL_PREVIEW.store(false, Ordering::Release);
                *slot = Background::Preview(scene, input);
                self.predicted = Some(layout);
            } else {
                self.settled = None;
            }
            return;
        }
        if self.warmed || !matches!(*slot, Background::Idle) { return; }
        *slot = Background::Warmup(alternate);
        self.warmed = smp_ap::submit_if_idle(1, build_background);
        if !self.warmed { *slot = Background::Idle; }
    }

    pub(super) fn present(&mut self, fb: &mut super::Framebuffer) -> Option<(bool, f32, FrameStamp)> {
        let mut work = DONE.lock().take()?;
        let painters = *work.painters.get_mut();
        if painters > self.logged_parallel {
            self.logged_parallel = painters;
            orbita_std::println!("Orbita OS: gui parallel raster complete ({painters} APs, {} bands)", work.plan.count());
        }
        for (index, band) in work.bands.iter_mut().enumerate() {
            let pixels = &band.get_mut().pixels;
            if !pixels.is_empty() {
                super::present_gop_rows(fb, pixels, work.frame.width, work.plan.rows(index).start, &work.damage);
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
    REDRAW.store(true, Ordering::Release);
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
        // Keep AP3 and later available for application execution.
        let worker = usize::from(smp_ap::online_workers() >= 2);
        if !smp_ap::submit_to(worker, decode) {
            *slot = Decode::Idle;
        }
    }
    Some(desired)
}
