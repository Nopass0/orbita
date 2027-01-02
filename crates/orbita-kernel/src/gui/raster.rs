//! BSP publishes immutable commands and a private atlas. Only the BSP touches GOP.
use alloc::{boxed::Box, sync::{Arc, Weak}, vec, vec::Vec};
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use orbita_arch_x86_64::smp_ap;
use orbita_ui::{
    Rect,
    gfx::{Frame, bands::{Bands, DeferredPainter}, soft::{CursorLayer, RasterScratch, SavedScene, SoftRenderer, ThemePreview}, text::Atlas, timing::{FrameStamp, RasterTimings, SelectionTimer}},
    shell::wallpaper,
    tokens::{AccentChoice, Theme, ThemeMode},
};
use spin::Mutex;

struct Band {
    pixels: Vec<u32>,
    scratch: RasterScratch,
}

impl Band {
    fn new(len: usize, free_bytes: usize) -> Self {
        Self { pixels: vec![0; len], scratch: RasterScratch::for_desktop(free_bytes) }
    }
}

struct Work {
    renderer: SoftRenderer,
    plan: Bands,
    bands: Vec<Mutex<Band>>,
    atlas: Option<Atlas>,
    frame: Frame,
    pointer: CursorLayer,
    pointer_start: Option<usize>,
    pointer_only: bool,
    damage: Vec<Rect>,
    switched: bool,
    switched_photo: bool,
    switched_layers: bool,
    shared_rows: usize,
    pixels: usize,
    recorded: f64,
    #[cfg(feature = "test-win-raster")]
    prepared: f64,
    #[cfg(feature = "test-win-raster")]
    painted: f64,
    #[cfg(feature = "test-win-raster")]
    dirty: Option<super::win_input::Damage>,
    queued: f64,
    start: f64,
    ready: f64,
    stamp: FrameStamp,
    clear: Option<[f32; 4]>,
    painters: AtomicUsize,
    delayed_help: AtomicBool,
}

static QUEUED: Mutex<Option<Work>> = Mutex::new(None);
// Dispatching a callback does not make it a participant in this frame.
// Under host CPU contention an AP can wake up after all bands were painted.
static HELPERS: Mutex<Weak<Work>> = Mutex::new(Weak::new());
static DEFERRED: DeferredPainter = DeferredPainter::new();
static DONE: Mutex<Option<Work>> = Mutex::new(None);

enum Background {
    Idle,
    Selected(u32, ThemePreview),
    Queued(Frame, Atlas),
    Image(u32, u32, u32, Arc<BitmapWallpaper>),
    Warmup(Alternate),
    Preview(SavedScene, ThemePreview),
    Building,
    // Optional full-size surface or blur could not be allocated. Let the
    // foreground renderer reuse its cache once for this selection.
    InPlace(u32),
    Ready(SavedScene),
}
static BACKGROUND: Mutex<Background> = Mutex::new(Background::Idle);
static REQUESTED_KEY: AtomicU32 = AtomicU32::new(0);
// A photo has one wallpaper key across both themes. Keep its alternate
// display list separately so preparing it never evicts the previous choice
// of wallpaper. Only dynamic pixels and history are private to this slot.
static PHOTO_THEME: Mutex<Background> = Mutex::new(Background::Idle);
static REDRAW: AtomicBool = AtomicBool::new(false);
static CANCEL_PREVIEW: AtomicBool = AtomicBool::new(false);

mod virgl_wall;
pub(super) use virgl_wall::IdleWallpaper;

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
    fn key(&self) -> u32 {
        let theme = Theme::for_mode(self.mode).with_accent(self.accent);
        wallpaper::cache_key(&theme, self.preset, self.width, self.height, self.noise)
    }

    fn record(self, p: &mut orbita_ui::gfx::Painter) {
        let theme = Theme::for_mode(self.mode).with_accent(self.accent);
        p.begin_frame(self.width, self.height, self.scale, theme.surface_base);
        p.begin_cached(self.key());
        wallpaper::draw(p, &theme, self.preset, p.screen, self.noise);
        p.end_cached();
        p.end_frame();
    }

    fn prepare(self) -> Option<SoftRenderer> {
        let (w, h) = (self.width, self.height);
        SoftRenderer::prewarm_background(w, h, crate::ALLOCATOR.stats().free_bytes, |p| self.record(p))
    }
}

fn build_background() {
    let job = core::mem::replace(&mut *BACKGROUND.lock(), Background::Building);
    let fallback = match &job {
        Background::Selected(key, _) | Background::Image(_, _, key, _) => Background::InPlace(*key),
        Background::Queued(frame, _) => frame.batches.iter().find(|b| b.cache_key != 0)
            .map_or(Background::Idle, |b| Background::InPlace(b.cache_key)),
        _ => Background::Idle,
    };
    let next = match job {
        Background::Selected(key, input) => input.compose_requested(
            smp_ap::online_workers() as usize, || crate::ALLOCATOR.stats().free_bytes,
            || REQUESTED_KEY.load(Ordering::Acquire) != key,
        ),
        Background::Queued(frame, atlas) => SoftRenderer::prepare_background(&frame, &atlas).map(SavedScene::new),
        Background::Image(w, h, key, image) => SoftRenderer::prepare_image(w, h, key, &image).map(SavedScene::new),
        Background::Warmup(alt) => {
            let result = alt.prepare();
            if result.is_some() {
                orbita_std::println!("Orbita OS: gui alternate wallpaper ready");
            }
            result.map(SavedScene::new)
        }
        _ => unreachable!(),
    };
    *BACKGROUND.lock() = next.map_or(fallback, Background::Ready);
    REDRAW.store(true, Ordering::Release);
}

// The standby renderer and every input are privately owned. No locks are
// held while rasterizing. A concurrent edit is handled by the usual damage
// comparison on the next real frame, never by displaying the preview as-is.
fn prepare_scene() {
    precompose(&BACKGROUND);
}

fn prepare_photo_theme() {
    precompose(&PHOTO_THEME);
}

fn precompose(slot: &Mutex<Background>) {
    let job = core::mem::replace(&mut *slot.lock(), Background::Building);
    let Background::Preview(mut scene, input) = job else { unreachable!() };
    let ready = scene.precompose(input, smp_ap::online_workers() as usize,
        crate::ALLOCATOR.stats().free_bytes, || CANCEL_PREVIEW.load(Ordering::Acquire));
    *slot.lock() = Background::Ready(scene);
    if ready {
        orbita_std::println!("Orbita OS: gui alternate scene ready photo={}", core::ptr::eq(slot, &PHOTO_THEME));
    }
    REDRAW.store(true, Ordering::Release);
}

// Keep the previous cache and its blur as one unit. Only the private frame
// snapshot is patched, so a newer preference can supersede an in-flight job.
fn background(work: &mut Work) {
    if smp_ap::online_workers() < 2 || work.frame.fresh_background {
        return;
    }
    let Some(i) = work.frame.batches.iter().position(|b| b.cache_key != 0) else {
        return;
    };
    let desired = work.frame.batches[i].cache_key;
    REQUESTED_KEY.store(desired, Ordering::Release);
    let current = work.renderer.background_key();
    if desired == current {
        if work.frame.bitmap_background.is_some()
            && work.clear.is_some_and(|clear| clear != work.frame.clear)
            && let Some(mut slot) = PHOTO_THEME.try_lock()
        {
            if let Background::Ready(scene) = &mut *slot && scene.ready_for(desired, work.frame.clear) {
                work.switched = scene.exchange_with_budget(desired, &mut work.renderer, &mut work.bands,
                    |band| &mut band.get_mut().pixels, || crate::ALLOCATOR.stats().free_bytes);
            } else if work.frame.foreground.is_some() && matches!(*slot, Background::Idle | Background::Ready(_)) {
                // Do not depend on a speculative preview having won idle CPU time.
                *slot = Background::Idle;
                if let Some(scene) = SavedScene::switch_bitmap(&mut work.renderer, &work.frame, &mut work.bands,
                    |band| &mut band.get_mut().pixels, crate::ALLOCATOR.stats().free_bytes)
                {
                    *slot = Background::Ready(scene);
                    work.switched = true;
                }
            }
            if work.switched && let Background::Ready(scene) = &mut *slot {
                work.switched_layers = scene.exchange_layers(&mut work.bands, |band| &mut band.get_mut().scratch,
                    || crate::ALLOCATOR.stats().free_bytes);
            }
        }
        work.switched_photo = work.switched;
        // An unavailable photo scene is never awaited. The normal pass
        // reconciles dynamic commands over the existing opaque wallpaper.
        return;
    }
    if let Some(mut slot) = PHOTO_THEME.try_lock() && matches!(*slot, Background::Ready(_)) {
        *slot = Background::Idle;
    }
    if current == 0 {
        return;
    }
    let mut slot = BACKGROUND.lock();
    if let Background::InPlace(key) = *slot {
        *slot = Background::Idle;
        if desired == key {
            // Keep the new key and clear colour. Do not retry the same
            // allocation each frame, or blend from an obsolete wallpaper.
            work.frame.background_fraction = None;
            return;
        }
    }
    if let Background::Ready(next) = &mut *slot {
        if next.exchange_with_budget(desired, &mut work.renderer, &mut work.bands,
            |band| &mut band.get_mut().pixels, || crate::ALLOCATOR.stats().free_bytes)
        {
            work.switched = true;
            return;
        }
        // Release the spare pair before allocating another one. A third
        // selection never retains three full wallpaper surfaces at once.
        *slot = Background::Idle;
    }
    if matches!(*slot, Background::Idle) {
        let batch = work.frame.batches[i];
        // Keep the primary renderer responsive while the helper composes
        // the initial window pixels as well as the wallpaper. The active
        // frame will reconcile any edits when the new scene is exchanged.
        let snapshot = ThemePreview::requested(&work.frame, work.atlas.as_ref().unwrap(),
            crate::ALLOCATOR.stats().free_bytes);
        *slot = if let Some(input) = snapshot {
            Background::Selected(desired, input)
        } else if let Some(image) = &work.frame.bitmap_background && batch.start == batch.end {
            // A bare image needs no display-list copy under memory pressure.
            Background::Image(work.frame.width, work.frame.height, desired, image.clone())
        } else {
            let mut atlas = None;
            work.atlas.as_mut().unwrap().sync_raster(&mut atlas);
            Background::Queued(work.frame.clone(), atlas.unwrap())
        };
        if !smp_ap::submit_to(1, build_background) {
            *slot = Background::Idle;
            // A full AP queue is temporary. Keep displaying the current
            // cache and request a retry rather than blocking the foreground
            // worker on image resampling or a new procedural wallpaper.
            REDRAW.store(true, Ordering::Release);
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
    #[cfg(feature = "test-win-raster")]
    {
        work.painted = super::now_s();
        // Cursor or theme changes may extend the output list below.
        // Measure the regions actually consumed by the painters here.
        work.dirty = super::win_input::Damage::measure(
            [work.frame.width, work.frame.height],
            work.damage.iter().map(|r| [r.x, r.y, r.w, r.h]),
        );
    }
    work.pixels = work.damage.iter().map(|r| (r.w * r.h) as usize).sum();
    let content_changed = work.switched || !work.damage.is_empty();
    // Raster damage is relative to the saved theme. The display contains
    // the other scene, even when no cached pixel required repainting.
    if work.switched {
        let shared = if core::mem::take(&mut work.switched_photo) {
            PHOTO_THEME.try_lock().and_then(|slot| match &*slot {
                Background::Ready(old) => old.photo_display_regions(&work.renderer),
                _ => None,
            })
        } else { None };
        if let Some(regions) = shared {
            work.damage = regions;
        } else {
            work.damage.clear();
            work.damage.push(Rect::new(0., 0., work.frame.width as f32, work.frame.height as f32));
        }
    }
    // The last painter owns every band. Draw the pointer once over the
    // finished pixels. Pointer-only updates never rerasterize the windows
    // underneath it or invalidate an idle theme projection.
    work.pointer.prepare_display(&mut work.damage);
    work.pointer_only = !content_changed && !work.damage.is_empty();
    if !work.damage.is_empty() {
        for (index, band) in work.bands.iter_mut().enumerate() {
            work.pointer.draw_band(&work.frame, work.atlas.as_ref().unwrap(),
                work.plan.rows(index).start, &mut band.get_mut().pixels, work.frame.width as usize);
        }
    }
    work.ready = super::now_s();
    *DONE.lock() = Some(work);
}

fn paint_available(work: &Work, deferred: bool) {
    if let Some(first) = work.plan.claim() {
        if deferred { work.delayed_help.store(true, Ordering::Relaxed); }
        work.painters.fetch_add(1, Ordering::Relaxed);
        paint(work, first);
        while let Some(index) = work.plan.claim() {
            paint(work, index);
        }
    }
}

fn finish(work: Arc<Work>, deferred: bool) {
    paint_available(&work, deferred);
    // Each admitted worker has one strong reference. The last one owns
    // the frame and publishes all completed rows without a spin barrier.
    if let Some(work) = Arc::into_inner(work) {
        publish(work);
    }
}

fn assist() {
    // A delayed callback can join the current frame, never a published
    // one. Release the slot before touching any band or publishing.
    let work = HELPERS.lock().upgrade();
    if let Some(work) = work { finish(work, false); }
}

fn assist_after_quantum() {
    DEFERRED.started();
    let work = HELPERS.lock().upgrade();
    if let Some(work) = work { finish(work, true); }
}

fn render() {
    let mut work = QUEUED.lock().take().expect("one job per submission");
    work.start = super::now_s();
    work.pointer.extract(&mut work.frame, work.pointer_start);
    background(&mut work);
    work.clear = Some(work.frame.clear);
    work.damage = work.renderer.prepare_frame(&work.frame, work.atlas.as_ref().unwrap());
    // A changed label or clock is reconciled on the real frame. Cancelling
    // a long preview for every such update can starve it indefinitely.
    if work.damage.iter().any(|r| r.w * r.h >= 32_768.) {
        CANCEL_PREVIEW.store(true, Ordering::Release);
    }
    *work.painters.get_mut() = 0;
    *work.delayed_help.get_mut() = false;
    let painters = work.plan.prepare(&work.damage);
    work.shared_rows = work.renderer.share_window_rows(
        &work.plan, &mut work.bands, |band| &mut band.get_mut().scratch,
    );
    #[cfg(feature = "test-win-raster")]
    { work.prepared = super::now_s(); }
    if painters < 2 {
        paint_available(&work, false);
        publish(work);
        return;
    }
    let work = Arc::new(work);
    *HELPERS.lock() = Arc::downgrade(&work);
    // Never queue a band behind an app quantum or wallpaper decode. If
    // all helpers are busy the primary drains the list without waiting.
    // One bounded wake-up can borrow a newly idle AP for unclaimed strips.
    let mut admitted = 1;
    let workers = smp_ap::online_workers() as usize;
    for cpu in 1..workers {
        if admitted == painters { break; }
        admitted += usize::from(smp_ap::submit_if_idle(cpu, assist));
    }
    DEFERRED.schedule(workers, painters, admitted, || smp_ap::submit_to(1, assist_after_quantum));
    finish(work, false);
}

#[derive(Default)]
struct RasterStats {
    frames: usize,
    parallel: usize,
    pointer_only: usize,
    exchanges: usize,
    layer_exchanges: usize,
    exchange_pixels: usize,
    full_exchanges: usize,
    preview_checks: usize,
    preview_jobs: usize,
    preview_free_kib: usize,
    hits: usize,
    misses: usize,
    shared_rows: usize,
    delayed_help: usize,
    pixels: usize,
    peak: usize,
}

mod diagnostics;
pub(crate) use diagnostics::log_desktop;
pub(super) use diagnostics::{log_appearance, report};

pub(super) struct Pipeline {
    idle: Option<Work>,
    pending: Option<FrameStamp>,
    recorded: f64,
    timings: Box<RasterTimings>,
    stats: RasterStats,
    logged_parallel: usize,
    warmed: bool,
    settled: Option<u64>,
    last_preview_check: f64,
    last_trim_check: f64,
    wallpaper_timer: SelectionTimer<Wallpaper>,
    theme_timer: SelectionTimer<ThemeMode>,
}

impl Pipeline {
    pub(super) fn start(renderer: &mut SoftRenderer, width: usize, height: usize, desktop: &Desktop) -> Option<Self> {
        let workers = smp_ap::online_workers();
        if workers == 0 || cfg!(feature = "wallpaper-timing") {
            return None;
        }
        let plan = Bands::new(height, workers as usize);
        let free = crate::ALLOCATOR.stats().free_bytes;
        let bands = (0..plan.count())
            .map(|i| Mutex::new(Band::new(width * plan.rows(i).len(), free)))
            .collect();
        let work = Work {
            renderer: core::mem::replace(renderer, SoftRenderer::new(0, 0)),
            plan,
            bands,
            atlas: None,
            frame: Frame::default(),
            pointer: CursorLayer::default(),
            pointer_start: None,
            pointer_only: false,
            damage: Vec::new(),
            switched: false,
            switched_photo: false,
            switched_layers: false,
            shared_rows: 0,
            pixels: 0,
            recorded: 0.,
            #[cfg(feature = "test-win-raster")]
            prepared: 0.,
            #[cfg(feature = "test-win-raster")]
            painted: 0.,
            #[cfg(feature = "test-win-raster")]
            dirty: None,
            queued: 0.,
            start: 0.,
            ready: 0.,
            stamp: FrameStamp::default(),
            clear: None,
            painters: AtomicUsize::new(0),
            delayed_help: AtomicBool::new(false),
        };
        Some(Self { idle: Some(work), pending: None, recorded: 0., timings: Box::default(),
            stats: RasterStats::default(),
            logged_parallel: 1, warmed: false,
            settled: None, last_preview_check: -1., last_trim_check: -1.,
            wallpaper_timer: SelectionTimer::new(desktop.settings.wallpaper),
            theme_timer: SelectionTimer::new(desktop.settings.mode) })
    }

    // Called on an idle heartbeat after startup animations settle. Leave a
    // busy AP, a pending real request or a previously prepared pair alone.
    pub(super) fn warm_background(&mut self, desktop: &Desktop) {
        if self.pending.is_some() || smp_ap::online_workers() < 2 { return; }
        let Some(work) = &self.idle else { return; };
        let now = super::now_s();
        if now - self.last_preview_check < 0.075 { return; }
        self.last_preview_check = now;
        let preset = desktop.committed_wallpaper();
        if work.renderer.background_key() == 0
            || preset != desktop.settings.wallpaper || !matches!(*WALL.lock(), Decode::Idle)
        {
            return;
        }
        let photo = preset.png().is_some();
        // The last speculative photo render can finish after a switch
        // away from the photo. Release its private bands even if we never
        // select a photo again. A worker that is still painting owns them.
        if !photo && let Some(mut slot) = PHOTO_THEME.try_lock()
            && matches!(*slot, Background::Ready(_))
        {
            *slot = Background::Idle;
        }
        let Some(mut slot) = (if photo { &PHOTO_THEME } else { &BACKGROUND }).try_lock() else { return; };
        if photo && now - self.last_trim_check >= 1.
            && let Background::Ready(scene) = &mut *slot
        {
            self.last_trim_check = now;
            scene.trim_layers(|| crate::ALLOCATOR.stats().free_bytes);
        }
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
        if photo || matches!(*slot, Background::Ready(_)) {
            if !matches!(*slot, Background::Ready(_) | Background::Idle) {
                return;
            }
            let Some(layout) = ThemePreview::layout_key(&work.frame) else { return; };
            // Wait for two quiet checks at the same window positions. A
            // changing monitor label in the last frame is safe to snapshot.
            if self.settled.replace(layout) != Some(layout) {
                return;
            }
            let target = Theme::for_mode(alternate.mode).with_accent(alternate.accent);
            let key = wallpaper::cache_key(&target, preset, alternate.width, alternate.height, alternate.noise);
            if photo {
                // A prediction can finish just after a rapid theme or
                // wallpaper change. Discard that stale result on the BSP.
                if let Background::Ready(scene) = &*slot
                    && !scene.ready_for(key, target.surface_base.to_array())
                {
                    *slot = Background::Idle;
                }
                if matches!(*slot, Background::Idle) {
                    let Some(scene) = SavedScene::for_bitmap(&work.renderer, &work.frame, target)
                        else { return; };
                    *slot = Background::Ready(scene);
                }
            }
            let Background::Ready(scene) = &*slot else { return; };
            if !scene.needs_preview(layout) { return; }
            let Some(atlas) = &work.atlas else { return; };
            let free = crate::ALLOCATOR.stats().free_bytes;
            self.stats.preview_checks += 1;
            self.stats.preview_free_kib = free / 1024;
            let Some(input) = scene.preview(&work.frame, atlas, desktop.ui.theme, target,
                key, free) else { return; };
            // Native I/O jobs can reoccupy both helpers on every poll.
            // After two quiet checks, allow one cancellable job behind a
            // running quantum. Never queue it on the foreground renderer.
            let prepare: fn() = if photo { prepare_photo_theme } else { prepare_scene };
            if (1..smp_ap::online_workers() as usize).any(|cpu| smp_ap::submit_if_idle(cpu, prepare))
                || smp_ap::submit_to(1, prepare)
            {
                self.settled = None;
                self.stats.preview_jobs += 1;
                let Background::Ready(scene) = core::mem::replace(&mut *slot, Background::Idle)
                    else { unreachable!() };
                CANCEL_PREVIEW.store(false, Ordering::Release);
                *slot = Background::Preview(scene, input);
            }
            return;
        }
        if self.warmed || !matches!(*slot, Background::Idle) { return; }
        *slot = Background::Warmup(alternate);
        self.warmed = smp_ap::submit_if_idle(1, build_background);
        if !self.warmed { *slot = Background::Idle; }
    }

    pub(super) fn ready(&self) -> bool {
        self.idle.is_some() && self.pending.is_none()
    }

    // present() restores every pointer band before returning ownership
    // to idle. Never sample an older frame ahead of a queued recording.
    #[cfg(feature = "screenshot-preview")]
    pub(super) fn capture(&mut self, width: u32, height: u32) -> Option<Vec<u32>> {
        if !self.ready() { return None; }
        let work = self.idle.as_mut()?;
        if work.frame.width != width || work.frame.height != height { return None; }
        let plan = &work.plan;
        let strips = work.bands.iter_mut().enumerate().map(|(i, band)| {
            (plan.rows(i), band.get_mut().pixels.as_slice())
        });
        orbita_ui::screenshot::collect_bands(width as usize, height as usize, strips).ok()
    }

    pub(super) fn present(&mut self, fb: &mut super::Framebuffer,
        mut displays: Option<&mut super::monitors::Monitors>,
        #[cfg(feature = "test-win-raster")]
        win_cost: &mut Option<super::win_input::Raster>,
    ) -> Option<(bool, f32, FrameStamp)> {
        if self.idle.is_some() { return None; }
        let mut work = DONE.lock().take()?;
        let painters = *work.painters.get_mut();
        if painters > self.logged_parallel {
            self.logged_parallel = painters;
            orbita_std::println!("Orbita OS: gui parallel raster complete ({painters} APs, {} bands)", work.plan.count());
        }
        let displaying = super::now_s();
        for index in 0..work.bands.len() {
            // Read the next scanline before its cursor is restored. A scaled
            // output may interpolate across an AP band boundary.
            let (rows, tail) = work.bands.split_at_mut(index + 1);
            let Band { pixels, scratch } = rows[index].get_mut();
            let (hits, misses) = scratch.take_window_stats();
            self.stats.hits += hits;
            self.stats.misses += misses;
            if !pixels.is_empty() {
                let first = work.plan.rows(index).start;
                if let Some(heads) = displays.as_deref_mut() {
                    let next = tail.first_mut().map_or(&[][..], |band| band.get_mut().pixels.as_slice());
                    heads.rows(pixels, work.frame.width, first, next, &work.damage);
                } else {
                    super::present_gop_rows(fb, pixels, work.frame.width, first, &work.damage);
                }
                work.pointer.restore_band(first, pixels, work.frame.width as usize);
            }
        }
        let displayed = super::now_s();
        // Even a completely empty photo scene can be exchanged. Always
        // consume its flags before returning this work slot to the queue.
        let switched = core::mem::take(&mut work.switched);
        let layers = core::mem::take(&mut work.switched_layers);
        if !work.damage.is_empty() {
            self.stats.frames += 1;
            self.stats.shared_rows += work.shared_rows;
            if switched {
                self.stats.exchanges += 1;
                self.stats.layer_exchanges += usize::from(layers);
                self.stats.exchange_pixels += work.damage.iter().map(|r| (r.w * r.h) as usize).sum::<usize>();
                self.stats.full_exchanges += usize::from(work.pixels >= work.frame.width as usize * work.frame.height as usize);
            }
            self.stats.pointer_only += usize::from(work.pointer_only);
            self.stats.parallel += usize::from(painters > 1);
            self.stats.delayed_help += usize::from(*work.delayed_help.get_mut());
            self.stats.pixels += work.pixels;
            self.stats.peak = self.stats.peak.max(work.pixels);
            self.timings.presented([work.stamp.started(), work.recorded, work.queued,
                work.start, work.ready, displaying, displayed]);
            #[cfg(feature = "test-win-raster")]
            if !switched && !work.pointer_only && let Some(dirty) = work.dirty {
                *win_cost = Some(super::win_input::Raster {
                    frame: work.stamp.started(),
                    marks: [work.recorded, work.queued, work.start, work.prepared, work.painted,
                        work.ready, displaying, displayed],
                    dirty,
                    pixels: work.pixels,
                    copies: work.damage.len(),
                    copy_pixels: work.damage.iter().map(|r| (r.w * r.h) as usize).sum(),
                    workers: painters,
                    items: work.frame.instances.len(),
                });
            }
        }
        let key = work.renderer.background_key();
        let changed = !work.damage.is_empty();
        if let Some((preset, delay)) = self.wallpaper_timer.presented(key, work.stamp, displayed) {
            diagnostics::log_selection("wallpaper", preset.key(), changed, delay);
        }
        if let Some((mode, delay)) = self.theme_timer.presented(key, work.stamp, displayed) {
            let value = match mode { ThemeMode::Dark => "dark", ThemeMode::Light => "light" };
            diagnostics::log_selection("theme", value, changed, delay);
        }
        let updated = (!work.damage.is_empty(), ((work.ready - work.start) * 1000.) as f32, work.stamp);
        self.idle = Some(work);
        Some(updated)
    }

    pub(super) fn submit(&mut self, desktop: &mut Desktop, stamp: FrameStamp) {
        self.pending = Some(stamp.replacing(self.pending));
        self.recorded = super::now_s();
        // The user may already have selected a PNG while its decoder is
        // still busy. Only arm completion for a recording of that choice.
        let preset = desktop.settings.wallpaper;
        let mode = desktop.settings.mode;
        let key = if desktop.committed_wallpaper() == preset && desktop.ui.theme.mode == mode {
            desktop.ui.p.frame().batches.iter().find(|b| b.cache_key != 0).map(|b| b.cache_key)
        } else { None };
        self.wallpaper_timer.record(preset, key, stamp, self.recorded);
        self.theme_timer.record(mode, key, stamp, self.recorded);
        // The pacer has already requested an immediate replacement when
        // Settings selected another palette mid-frame. Keep its pending
        // input timestamp and avoid rasterizing a superseded display list.
        if desktop.ui.theme.mode == mode {
            self.flush_pending(&mut desktop.ui.p);
        }
    }

    // At most one recording can wait behind the active raster. When both
    // slots are in use, ordinary title motion can be combined before layout.
    pub(super) fn backlogged(&self) -> bool {
        self.pending.is_some() && self.idle.is_none()
    }

    // The renderer determines damage before it can claim helpers. A short
    // priority interval prevents continuous file readers from winning every
    // idle slot in that gap. The BSP continues to collect all completions.
    pub(super) fn starting_frame(&self, now: f64) -> bool {
        self.idle.is_none() && now - self.recorded < 0.002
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
        work.pointer_start = painter.cursor_start();
        work.stamp = stamp;
        work.recorded = self.recorded;
        work.queued = super::now_s();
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
    let image = preset.decode();
    *WALL.lock() = Decode::Ready(preset, image);
    REDRAW.store(true, Ordering::Release);
}

/// Coalesce rapid selections. Stale results never replace a newer choice.
pub(super) fn prepare_wallpaper(desktop: &mut Desktop) -> Option<Wallpaper> {
    if smp_ap::online_workers() == 0 {
        return None;
    }
    let mut slot = WALL.lock();
    let updated = matches!(*slot, Decode::Ready(..));
    if updated {
        if let Decode::Ready(preset, image) = core::mem::replace(&mut *slot, Decode::Idle) {
            desktop.install_wallpaper(preset, image);
        }
    }
    let desired = desktop.settings.wallpaper;
    if !updated && desired == desktop.committed_wallpaper() {
        return None;
    }
    let low_memory = crate::ALLOCATOR.stats().free_bytes < 28 * 1024 * 1024;
    if desktop.restore_cached_wallpaper(low_memory) || !desktop.wallpaper_needs_decode() {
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
