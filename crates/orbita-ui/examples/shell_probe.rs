//! Reproduce CPU composition costs on real 1920x1080 shell display lists.
//! Run with cargo run --release --example shell_probe -p orbita-ui.
//! Pass --phone for the portrait home screen and Control Center. --swipe
//! replays a 56-point drag with real damage tracking and includes list building.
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

fn sample<const W: u32, const H: u32>(frame: &Frame, atlas: &Atlas, label: &str, count: usize) {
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

fn swipe() {
    use orbita_ui::{Vec2, input::MouseButtons};
    let (w, h) = (480, 1040);
    let mut d = Desktop::new(Box::new(ShellPort::demo("Orbita", "CPU")));
    d.enable_phone();
    d.prepare_initial_background();
    let mut input = FrameInput {
        width: w,
        height: h,
        scale: 1.,
        ..Default::default()
    };
    let mut renderer = SoftRenderer::new(w, h);
    let mut pixels = vec![0u32; (w * h) as usize];
    let workers = std::env::var("ORBITA_RASTER_THREADS")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(1)
        .clamp(1, 7);
    let mut cache = (0..workers)
        .map(|_| RasterScratch::default())
        .collect::<Vec<_>>();
    let mut frame = |x: f32, y: f32, pressed: bool, dt: f64| {
        input.time += dt;
        input.mouse = Some(Vec2::new(x, y));
        input.buttons = MouseButtons(if pressed { MouseButtons::LEFT } else { 0 });
        let clock = Instant::now();
        d.frame_without_cursor(&input);
        let list = d.ui.p.frame();
        let atlas = &d.ui.p.fonts.atlas;
        let damage = renderer.plan(list, atlas, |_| {});
        if workers == 1 {
            renderer.compose_rows(
                list,
                atlas,
                &damage,
                0,
                &mut pixels,
                w as usize,
                &mut cache[0],
            );
        } else {
            let band = (h as usize).div_ceil(workers);
            std::thread::scope(|scope| {
                let renderer = &renderer;
                let damage = &damage;
                for (i, (worker, rows)) in cache
                    .iter_mut()
                    .zip(pixels.chunks_mut(band * w as usize))
                    .enumerate()
                {
                    scope.spawn(move || {
                        renderer.compose_rows(
                            list,
                            atlas,
                            damage,
                            i * band,
                            rows,
                            w as usize,
                            worker,
                        )
                    });
                }
            });
        }
        black_box((&pixels, &damage));
        let ms = clock.elapsed().as_secs_f64() * 1e3;
        let checksum = pixels
            .iter()
            .step_by(161)
            .fold(0u64, |v, &c| v.rotate_left(7).wrapping_add(c as u64));
        (ms, checksum)
    };
    let mut times = Vec::new();
    let mut hash = 0u64;
    for _ in 0..6 {
        frame(435., 11., false, 0.33);
    }
    for rep in 0..3 {
        for i in 0..=56 {
            let y = 11. + i as f32 * 17.8;
            let (ms, crc) = frame(435., y, true, 1. / 90.);
            if i > 0 && rep > 0 {
                times.push(ms);
                hash = hash.rotate_left(3) ^ crc;
            }
        }
        frame(435., 1020., false, 1. / 90.);
        for _ in 0..3 {
            frame(434., 1025., false, 0.3);
        }
        frame(430., 1028., true, 0.05);
        frame(430., 100., true, 0.08);
        frame(430., 55., false, 0.02);
        for _ in 0..5 {
            frame(435., 11., false, 0.3);
        }
    }
    times.sort_by(f64::total_cmp);
    println!(
        "swipe {workers} workers, {} frames, p50 {:.2} ms p95 {:.2} ms {hash:016x}",
        times.len(),
        times[times.len() / 2],
        times[times.len() * 95 / 100]
    );
}

fn main() {
    if std::env::args().any(|a| a == "--swipe") {
        return swipe();
    }
    if std::env::args().any(|a| a == "--phone") {
        let mut d = Desktop::new(Box::new(ShellPort::demo("Orbita", "CPU")));
        d.enable_phone();
        d.prepare_initial_background();
        let mut input = FrameInput {
            width: 480,
            height: 1040,
            scale: 1.,
            ..Default::default()
        };
        d.frame_without_cursor(&input);
        input.time = 8.;
        for scene in ["home", "phone-center", "phone-notices"] {
            if scene != "home" {
                d.show_center(scene == "phone-center");
            }
            for _ in 0..14 {
                input.time += 1. / 12.;
                d.frame_without_cursor(&input);
            }
            let p = &d.ui.p;
            sample::<480, 1040>(p.frame(), &p.fonts.atlas, scene, 60);
        }
        return;
    }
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
        sample::<W, H>(frame, &p.fonts.atlas, scene, 20);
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
            sample::<W, H>(&pass, &p.fonts.atlas, &format!("  {name}"), 10);
        }
    }
}
