//! Reproduce CPU composition costs on real 1920x1080 shell display lists.
//! Run with cargo run --release --example shell_probe -p orbita-ui.
//! Samples exclude the display, guest, wallpaper decode and UI list construction.
//! Set ORBITA_RASTER_THREADS=3 to measure parallel composition with the
//! same stripe size as the 4-vCPU guest. Includes thread creation and join.
//! Isolated layer medians include a fresh copy of the cached background, so
//! they are not additive. Pixel checksums allow comparing identical scenes.
use orbita_ui::{
    Desktop, FrameInput,
    apps::AppKind,
    gfx::{
        Frame, Kind,
        soft::{RasterScratch, SoftRenderer},
        text::Atlas,
    },
    system::ShellPort,
};
use std::{hint::black_box, time::Instant};

const W: u32 = 1920;
const H: u32 = 1080;

fn sample(frame: &Frame, atlas: &Atlas, label: &str, count: usize) {
    let mut renderer = SoftRenderer::new(W, H);
    let mut pixels = vec![0u32; (W * H) as usize];
    let mut times = Vec::new();
    let workers = std::env::var("ORBITA_RASTER_THREADS")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(1)
        .clamp(1, 7);
    let rows = H as usize / ((workers * 4).min(H as usize / 64));
    let mut cache = (0..workers)
        .map(|_| RasterScratch::default())
        .collect::<Vec<_>>();
    for i in 0..count + 3 {
        renderer.force_full = true;
        let start = Instant::now();
        let damage = if workers == 1 {
            renderer.render(frame, atlas, &mut pixels, W as usize)
        } else {
            let damage = renderer.plan(frame, atlas, |_| {});
            let pending = std::sync::Mutex::new(pixels.chunks_mut(rows * W as usize).enumerate());
            std::thread::scope(|scope| {
                let pending = &pending;
                let renderer = &renderer;
                let dirty = &damage;
                for scratch in &mut cache {
                    scope.spawn(move || {
                        loop {
                            let Some((i, buffer)) = pending.lock().unwrap().next() else {
                                break;
                            };
                            renderer.compose_rows(
                                frame,
                                atlas,
                                dirty,
                                i * rows,
                                buffer,
                                W as usize,
                                scratch,
                            );
                        }
                    });
                }
            });
            damage
        };
        black_box((&pixels, &damage));
        if i >= 3 {
            times.push(start.elapsed().as_secs_f64() * 1e3);
        }
    }
    times.sort_by(f64::total_cmp);
    let hash = pixels
        .iter()
        .fold(0_u64, |v, &c| v.rotate_left(7).wrapping_add(c as u64));
    println!(
        "{label:24} median {:7.2} ms   p95 {:7.2} ms   {hash:016x}",
        times[count / 2],
        times[count * 95 / 100]
    );
}

fn main() {
    let mut desktop = Desktop::new(Box::new(ShellPort::demo("Orbita", "CPU")));
    desktop.prepare_initial_background();
    let mut input = FrameInput {
        width: W,
        height: H,
        scale: 1.,
        ..Default::default()
    };
    desktop.frame_without_cursor(&input);
    input.time = 8.;
    desktop.frame_without_cursor(&input);
    for scene in ["desktop", "launcher", "settings"] {
        if scene == "launcher" {
            desktop.toggle_launcher();
        }
        if scene == "settings" {
            desktop.toggle_launcher();
            desktop.open(AppKind::Settings, Some("desktop"));
        }
        for i in 1..=14 {
            input.time += 1. / 12.;
            let _ = black_box((desktop.frame_without_cursor(&input), i));
        }
        let p = &desktop.ui.p;
        let frame = p.frame();
        sample(frame, &p.fonts.atlas, scene, 20);
        if scene != "launcher" {
            continue;
        }
        let photos = frame
            .previews
            .iter()
            .map(|p| p.position)
            .collect::<Vec<_>>();
        for name in [
            "copy", "shadow", "glass", "noise", "flat", "edge", "photo", "glyph", "other",
        ] {
            let mut pass = frame.clone();
            for (i, item) in pass.instances.iter_mut().enumerate() {
                let class = match item.params[0] as u32 {
                    n if n == Kind::Shadow as u32 => "shadow",
                    n if n == Kind::Backdrop as u32 => "glass",
                    n if n == Kind::Noise as u32 => "noise",
                    n if n == Kind::Glyph as u32 => "glyph",
                    _ if photos.contains(&i) => "photo",
                    n if n == Kind::Rect as u32
                        && (item.params[1] != 0. || item.extra[3] != 0.) =>
                    {
                        "edge"
                    }
                    n if n == Kind::Rect as u32 => "flat",
                    _ => "other",
                };
                if class != name {
                    item.clip = [0.; 4];
                }
            }
            sample(&pass, &p.fonts.atlas, &format!("  {name}"), 10);
        }
    }
}
