//! BSP publishes immutable commands and a private atlas. Only the BSP touches GOP.
use alloc::vec::Vec;
use orbita_arch_x86_64::smp_ap;
use orbita_ui::{
    Rect,
    gfx::{Frame, soft::SoftRenderer, text::Atlas},
};
use spin::Mutex;

struct Work {
    renderer: SoftRenderer,
    pixels: Vec<u32>,
    atlas: Option<Atlas>,
    frame: Frame,
    damage: Vec<Rect>,
    elapsed: f32,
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
        }
    }
    work.frame.batches[i].cache_key = current;
}

fn render() {
    let mut work = QUEUED.lock().take().expect("one job per submission");
    let start = super::now_s();
    background(&mut work);
    work.damage = work.renderer.render(
        &work.frame,
        work.atlas.as_ref().unwrap(),
        &mut work.pixels,
        work.frame.width as usize,
    );
    work.elapsed = ((super::now_s() - start) * 1000.) as f32;
    *DONE.lock() = Some(work);
}

pub(super) struct Pipeline {
    idle: Option<Work>,
}

impl Pipeline {
    pub(super) fn start(renderer: &mut SoftRenderer, pixels: &mut Vec<u32>) -> Option<Self> {
        if pixels.is_empty()
            || smp_ap::online_workers() == 0
            || cfg!(any(
                feature = "screenshot-preview",
                feature = "wallpaper-timing"
            ))
        {
            return None;
        }
        let work = Work {
            renderer: core::mem::replace(renderer, SoftRenderer::new(0, 0)),
            pixels: core::mem::take(pixels),
            atlas: None,
            frame: Frame::default(),
            damage: Vec::new(),
            elapsed: 0.,
        };
        Some(Self { idle: Some(work) })
    }

    pub(super) fn present(&mut self, fb: &mut super::Framebuffer) -> Option<(bool, f32)> {
        let work = DONE.lock().take()?;
        super::present_gop(fb, &work.pixels, work.frame.width, &work.damage);
        let updated = (!work.damage.is_empty(), work.elapsed);
        self.idle = Some(work);
        Some(updated)
    }

    pub(super) fn submit(&mut self, painter: &mut orbita_ui::gfx::Painter) {
        let Some(mut work) = self.idle.take() else {
            return;
        };
        painter.fonts.atlas.sync_raster(&mut work.atlas);
        work.frame.clone_from(painter.frame());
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
