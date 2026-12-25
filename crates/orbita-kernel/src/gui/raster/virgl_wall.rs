//! Prepare only a missing procedural variant while input and animation are
//! quiet. No AP borrows the active frame, touches virtio or owns mapped DMA.

use super::{Alternate, Desktop, Mutex, ThemeMode, smp_ap, wallpaper};
use orbita_ui::gfx::soft::PreparedWallpaper;
use orbita_virgl::{GpuDevice, GpuRenderer};

enum Job {
    Idle,
    Requested(Alternate),
    Painting,
    Complete(Option<PreparedWallpaper>),
}

static JOB: Mutex<Job> = Mutex::new(Job::Idle);

fn paint() {
    let Job::Requested(next) = core::mem::replace(&mut *JOB.lock(), Job::Painting) else {
        unreachable!();
    };
    let surface = PreparedWallpaper::build(
        next.width,
        next.height,
        crate::ALLOCATOR.stats().free_bytes,
        |p| next.record(p),
    );
    *JOB.lock() = Job::Complete(surface);
}

#[derive(Default)]
pub(in crate::gui) struct IdleWallpaper {
    next_check: f64,
    unsupported: Option<(u32, u32)>,
}

impl IdleWallpaper {
    pub(in crate::gui) fn poll(
        &mut self,
        desktop: &Desktop,
        dev: &mut dyn GpuDevice,
        renderer: &mut GpuRenderer,
        now: f64,
    ) {
        if now < self.next_check || smp_ap::online_workers() < 2 {
            return;
        }
        self.next_check = now + 0.125;
        let Some(mut slot) = JOB.try_lock() else {
            return;
        };
        if matches!(*slot, Job::Painting | Job::Requested(_)) {
            return;
        }
        // Consume late completions even after resize, changing wallpaper
        // or switching back before the helper finished.
        let previous = core::mem::replace(&mut *slot, Job::Idle);
        let preset = desktop.committed_wallpaper();
        if preset != desktop.settings.wallpaper
            || preset.png().is_some()
            || desktop.ui.theme.mode != desktop.settings.mode
        {
            return;
        }
        let (width, height) = renderer.size();
        let noise = desktop.settings.look.noise;
        let active = wallpaper::cache_key(&desktop.ui.theme, preset, width, height, noise);
        if !renderer.can_prepare_wallpaper(active) {
            return;
        }
        let alternate = Alternate {
            preset,
            width,
            height,
            noise,
            mode: match desktop.settings.mode {
                ThemeMode::Dark => ThemeMode::Light,
                ThemeMode::Light => ThemeMode::Dark,
            },
            accent: desktop.settings.accent,
            scale: desktop.ui.p.scale,
        };
        let key = alternate.key();
        if key == 0 || key == active || self.unsupported == Some((active, key)) {
            return;
        }
        match previous {
            Job::Idle => {
                *slot = Job::Requested(alternate);
                for worker in (1..smp_ap::online_workers() as usize).rev() {
                    if smp_ap::submit_if_idle(worker, paint) {
                        return;
                    }
                }
                *slot = Job::Idle;
            }
            Job::Complete(Some(pixels)) if pixels.key() == key => {
                drop(slot);
                if crate::ALLOCATOR.stats().free_bytes < 16 * 1024 * 1024 {
                    self.next_check = now + 2.;
                    return;
                }
                let start = super::super::now_s();
                match renderer.prepare_wallpaper(dev, active, pixels) {
                    Ok(true) => {
                        let elapsed = (super::super::now_s() - start) * 1000.;
                        orbita_std::println!(
                            "Orbita OS: virgl alternate ready upload_ms={elapsed:.2}"
                        );
                    }
                    Ok(false) => self.unsupported = Some((active, key)),
                    Err(error) => {
                        self.unsupported = Some((active, key));
                        orbita_std::println!("Orbita OS: virgl alternate skipped {error}");
                    }
                }
            }
            Job::Complete(None) => self.next_check = now + 2.,
            _ => {}
        }
    }
}
