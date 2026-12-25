//! Reproduce desktop drag and theme composition on the host. Use real OV01
//! layouts or `--workspaces` for the six desktop windows used by QMP.
//! DemoSystem provides local data. No guest workers or display transfers run.
use orbita_ui::{
    apps::{App, AppKind, native::NativeView},
    gfx::{
        Painter,
        soft::{RasterScratch, SoftRenderer, parallel_damage},
    },
    input::FrameInput,
    shell::Desktop,
    system::DemoSystem,
    tokens::ThemeMode,
};
use std::{path::Path, time::Instant};

fn field(packet: &mut Vec<u8>, contents: &[u8]) {
    packet.extend_from_slice(&(contents.len() as u32).to_le_bytes());
    packet.extend_from_slice(contents);
}

fn view(name: &str) -> NativeView {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let demo = root.join("examples/sdk-demos").join(name);
    let app = if demo.is_dir() {
        demo
    } else {
        root.join("apps").join(name)
    };
    let photo = name == "images" && std::env::args().any(|arg| arg == "--photo");
    let html = if name == "images" && !photo {
        "ui/error.html"
    } else {
        "ui/layout.html"
    };
    let layout = std::fs::read_to_string(app.join(html)).unwrap();
    let mut packet = b"OV01".to_vec();
    field(&mut packet, name.as_bytes());
    field(&mut packet, layout.as_bytes());
    let css = if name == "images" && !photo {
        "ui/error.css"
    } else {
        "ui/style.css"
    };
    field(&mut packet, &std::fs::read(app.join(css)).unwrap());
    // Synthetic event IDs are never dispatched. The real parser checks
    // registered controls and loads the same font, image and CSS resources.
    let mut actions = Vec::new();
    for element in layout.split('<').skip(1) {
        let Some(button) = element.strip_prefix("button ").or_else(|| {
            let media = element.strip_prefix("video ")?;
            media.contains("data-action=").then_some(media)
        }) else { continue; };
        let tag = button.split_once('>').unwrap().0;
        let (_, value) = tag
            .split_once("data-action=\"")
            .or_else(|| tag.split_once("id=\""))
            .unwrap();
        let action = value.split_once('"').unwrap().0;
        if !actions.contains(&action) {
            actions.push(action);
        }
    }
    packet.push(actions.len() as u8);
    for name in actions {
        field(&mut packet, name.as_bytes());
    }
    if name == "about" {
        field(&mut packet, b"logo");
        field(
            &mut packet,
            &std::fs::read(app.join("assets/logo.png")).unwrap(),
        );
    }
    let mut view = NativeView::parse(&packet).unwrap_or_else(|| panic!("invalid fixture {name}"));
    if photo {
        let bytes = orbita_ui::shell::Wallpaper::Alpine.png().unwrap();
        let picture = orbita_ui::gfx::bitmap::BitmapWallpaper::decode_png(bytes).unwrap();
        assert!(view.present_frame(std::sync::Arc::new(picture)));
    }
    view
}

fn main() {
    if std::env::args().any(|arg| arg == "--ultrawide") {
        probe::<3440, 1440>(1.5);
    } else {
        probe::<1920, 1080>(1.);
    }
}

fn probe<const WIDTH: usize, const HEIGHT: usize>(scale: f32) {
    println!("software {WIDTH}x{HEIGHT} scale={scale}");
    let mut desktop = Desktop::new(DemoSystem::boxed());
    desktop.settings.look.animations = false;
    if std::env::args().any(|arg| arg == "--image") {
        desktop.settings.wallpaper = orbita_ui::shell::Wallpaper::Lagoon;
    }
    let input = |time| FrameInput {
        width: WIDTH as u32,
        height: HEIGHT as u32,
        scale,
        time,
        ..Default::default()
    };
    desktop.frame(&input(0.0));
    if std::env::args().any(|arg| arg == "--image") {
        assert!(desktop.ui.p.frame().bitmap_background.is_some());
    }
    let workspaces = std::env::args().any(|arg| arg == "--workspaces");
    if workspaces {
        desktop.open(AppKind::Terminal, None);
        desktop.open(AppKind::Files, None);
        desktop.open(AppKind::Editor, None);
        for name in ["calculator", "images"] {
            desktop.open_native(name);
            desktop.windows.last_mut().unwrap().app = App::Native(view(name));
        }
        desktop.open(AppKind::Settings, Some("appearance"));
    } else {
        for name in ["monitor", "about", "images", "files", "calculator", "settings"] {
            desktop.open_native(name);
            desktop.windows.last_mut().unwrap().app = App::Native(view(name));
        }
    }
    if workspaces || std::env::args().any(|arg| arg == "--bands") {
        return measure_bands::<WIDTH, HEIGHT>(desktop, scale, workspaces);
    }
    let mut target = vec![0; WIDTH * HEIGHT];
    let mut upper = RasterScratch::for_desktop(256 << 20);
    let mut lower = RasterScratch::for_desktop(256 << 20);
    let mut paint = |p: &Painter, renderer: &mut SoftRenderer| {
        let (frame, atlas) = (p.frame(), &p.fonts.atlas);
        let damage = renderer.prepare_frame(frame, atlas);
        let (a, b) = target.split_at_mut(WIDTH * (HEIGHT / 2));
        let mut top = || renderer.paint_rows(frame, atlas, &damage, 0, a, WIDTH, &mut upper);
        let mut bottom =
            || renderer.paint_rows(frame, atlas, &damage, HEIGHT / 2, b, WIDTH, &mut lower);
        if parallel_damage(&damage, HEIGHT / 2) {
            std::thread::scope(|scope| {
                scope.spawn(bottom);
                top();
            });
        } else {
            top();
            bottom();
        }
    };
    let mut renderers = [ThemeMode::Dark, ThemeMode::Light].map(|theme| {
        desktop.settings.mode = theme;
        desktop.frame(&input(40.0));
        let p = &desktop.ui.p;
        let start = Instant::now();
        let renderer = SoftRenderer::prepare_background(p.frame(), &p.fonts.atlas).unwrap();
        println!(
            "cold wallpaper {:?} {:.2} ms",
            theme,
            start.elapsed().as_secs_f64() * 1000.
        );
        renderer
    });
    for scenario in ["drag", "theme"] {
        let mut times = Vec::new();
        for i in 0..=32 {
            let theme = if scenario == "theme" { i % 2 } else { 0 };
            desktop.settings.mode = [ThemeMode::Dark, ThemeMode::Light][theme];
            let renderer = &mut renderers[theme];
            if scenario == "theme" {
                renderer.force_full = true;
                for (j, window) in desktop.windows.iter_mut().enumerate() {
                    window.rect.x = [360., 780., 1200.][j % 3];
                    window.rect.y = if j < 3 { 68. } else { 533. };
                }
            } else {
                desktop.windows.last_mut().unwrap().rect.x = 880. + i as f32 * 3.25;
            }
            desktop.frame(&input(45. + i as f64 / 60.));
            let start = Instant::now();
            paint(&desktop.ui.p, renderer);
            if i > 0 {
                times.push(start.elapsed().as_secs_f64() * 1000.);
            }
        }
        times.sort_by(f64::total_cmp);
        println!(
            "{scenario} n={} p50={:.3} p95={:.3} ms",
            times.len(),
            times[15],
            times[30]
        );
    }
    let hash = target
        .iter()
        .fold(0u64, |h, &p| (h ^ p as u64).wrapping_mul(0x0100_0000_01b3));
    println!("final frame={hash:x}");
}

// Exercise the same work queue as a four-vCPU guest, including changes
// outside the moving window and theme switches with both wallpapers ready.
fn measure_bands<const WIDTH: usize, const HEIGHT: usize>(mut desktop: Desktop, scale: f32, workspaces: bool) {
    use orbita_ui::{Vec2, gfx::bands::Bands};
    use std::sync::Mutex;
    let input = |time, x| FrameInput {
        width: WIDTH as u32,
        height: HEIGHT as u32,
        scale,
        time,
        mouse: Some(Vec2::new(x, 89.)),
        ..Default::default()
    };
    let mut plan = Bands::new(HEIGHT, 3);
    let available = if std::env::args().any(|arg| arg == "--serial") {
        1
    } else {
        3
    };
    let mut bands: Vec<_> = (0..plan.count())
        .map(|i| {
            Mutex::new((
                vec![0; WIDTH * plan.rows(i).len()],
                RasterScratch::for_desktop(256 << 20),
            ))
        })
        .collect();
    let mut front = vec![0; WIDTH * HEIGHT];
    let full = orbita_ui::Rect::new(0., 0., WIDTH as f32, HEIGHT as f32);
    let height = HEIGHT as f32 / scale;
    let positions = if workspaces {
        [
            (1100., height - 474.),
            (550., height - 560.),
            (520., height - 540.),
            (860., height - 440.),
            (1264., 56.),
            (272., 68.),
        ]
    } else {
        let lower = 533f32.min(height - 436.);
        [
            (780., lower),
            (780., 68.),
            (1200., 68.),
            (360., lower),
            (1200., lower),
            (360., 68.),
        ]
    };
    assert_eq!(desktop.windows.len(), positions.len());
    let origin = positions.last().unwrap().0;
    for (window, (x, y)) in desktop.windows.iter_mut().zip(positions) {
        window.rect.x = x;
        window.rect.y = y;
    }
    use orbita_ui::gfx::soft::SavedScene;
    desktop.settings.mode = ThemeMode::Dark;
    desktop.frame(&input(10., origin + 96.));
    let p = &desktop.ui.p;
    let mut current = SoftRenderer::prepare_background(p.frame(), &p.fonts.atlas).unwrap();
    let (alternate_key, mut other) = if p.frame().bitmap_background.is_some() {
        let target = orbita_ui::tokens::LIGHT.with_accent(desktop.settings.accent);
        let scene = SavedScene::for_bitmap(&current, p.frame(), target).unwrap();
        (current.background_key(), scene)
    } else {
        desktop.settings.mode = ThemeMode::Light;
        desktop.frame(&input(10., origin + 96.));
        let p = &desktop.ui.p;
        let renderer = SoftRenderer::prepare_background(p.frame(), &p.fonts.atlas).unwrap();
        (renderer.background_key(), SavedScene::new(renderer))
    };
    let mut last_clear = None;
    let diagonal = std::env::args().any(|arg| arg == "--diagonal");
    let mixed = std::env::args().any(|arg| arg == "--switch-during-drag");
    let prewarm = mixed || std::env::args().any(|arg| arg == "--prewarm");
    let verify = std::env::args().any(|arg| arg == "--verify");
    let tablet = diagonal || mixed || std::env::args().any(|arg| arg == "--tablet");
    let capture = tablet || std::env::args().any(|arg| arg == "--capture");
    let updates = std::env::args().any(|arg| arg == "--updates");
    let mut reference =
        [ThemeMode::Dark, ThemeMode::Light].map(|_| SoftRenderer::new(WIDTH as u32, HEIGHT as u32));
    let mut expected = if verify {
        vec![0; front.len()]
    } else {
        Vec::new()
    };
    let mut time = 20.;
    let mut cursor = orbita_ui::gfx::soft::CursorLayer::default();
    let mut snapshot = orbita_ui::gfx::Frame::default();
    let mut display_damage = Vec::new();
    let inline = std::env::args().any(|arg| arg == "--inline-cursor");
    let share_rows = !std::env::args().any(|arg| arg == "--independent-bands");
    let mut runs = vec![("drag", 120, 1. / 60.), ("theme", 40, 0.18)];
    if std::env::args().any(|arg| arg == "--pointer") {
        runs.push(("pointer", 120, 1. / 120.));
    }
    for (name, frames, period) in runs {
        let mut times = Vec::new();
        let mut stages = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        let mut switched = 0;
        let mut switch_pixels = 0;
        let mut cursor_only = 0;
        let mut shared_rows = 0;
        for i in 0..=frames {
            let x = if tablet && name == "drag" {
                origin + (60 - (i % 120 - 60i32).abs()) as f32 * 2.
            } else if name == "drag" {
                origin + (30 - (i % 60 - 30i32).abs()) as f32 * 4.
            } else {
                origin
            };
            let mut event = input(time, x + 96.);
            let dy = if name == "drag" && diagonal {
                (30 - (i % 60 - 30i32).abs()) as f32 * 2.
            } else { 0. };
            if tablet {
                // QMP abs axis -> virtio tablet -> logical screen coordinates.
                let abs = |v: f32, size: usize| {
                    (v * scale * 32767. / size as f32).round() / 32767. * size as f32 / scale
                };
                event.mouse = Some(Vec2::new(abs(x + 96., WIDTH), abs(89. + dy, HEIGHT)));
            }
            if name == "pointer" {
                event.mouse = Some(Vec2::new(305. + i as f32 * 8., 190. + i as f32 * 4.));
            }
            if capture {
                if name == "drag" {
                    event.buttons = orbita_ui::MouseButtons(orbita_ui::MouseButtons::LEFT);
                }
            } else {
                desktop.windows.last_mut().unwrap().rect.x = x;
            }
            if mixed && name == "drag" && i > 0 {
                if i % 15 == 0 {
                    let mods = orbita_ui::Modifiers { ctrl: true, alt: true, ..Default::default() };
                    for down in [true, false] {
                        event.keys.push(orbita_ui::KeyEvent { key: orbita_ui::Key::Char('m'), down, mods });
                    }
                }
            } else {
                desktop.settings.mode = if name == "theme" && i % 2 != 0 {
                    ThemeMode::Light
                } else { ThemeMode::Dark };
            }
            if name != "pointer"
                && let App::Native(monitor) = &mut desktop.windows[0].app
            {
                let counter = if updates { i as u32 } else { time as u32 };
                monitor.text("updates", format!("Обновлений · {counter}"));
            }
            let start = Instant::now();
            desktop.frame(&event);
            let recorded = Instant::now();
            if capture {
                let rect = desktop.windows.last().unwrap().rect;
                assert!((rect.x - x).abs() <= 0.06 && (rect.y - 68. - dy).abs() <= 0.06,
                        "pointer capture lost on frame {i}, window at {rect:?}");
            }
            time += period;
            let p = &desktop.ui.p;
            snapshot.clone_from(p.frame());
            cursor.extract(&mut snapshot, if inline { None } else { p.cursor_start() });
            let (frame, atlas) = (&snapshot, &p.fonts.atlas);
            let desired = frame
                .batches
                .iter()
                .find(|b| b.cache_key != 0)
                .unwrap()
                .cache_key;
            let changed = current.background_key() != desired
                || (frame.bitmap_background.is_some()
                    && last_clear.is_some_and(|v| v != frame.clear)
                    && other.ready_for(desired, frame.clear));
            last_clear = Some(frame.clear);
            if changed {
                assert!(other.exchange(
                    desired,
                    &mut current,
                    &mut bands,
                    |band| &mut band.get_mut().unwrap().0,
                    usize::MAX
                ));
                if frame.bitmap_background.is_some() {
                    other.exchange_layers(&mut bands, |band| &mut band.get_mut().unwrap().1, || usize::MAX);
                }
                switched += 1;
            }
            let damage = current.prepare_frame(frame, atlas);
            let workers = plan.prepare(&damage).min(available);
            if share_rows {
                shared_rows += current.share_window_rows(&plan, &mut bands, |b| &mut b.get_mut().unwrap().1);
            }
            let prepared = Instant::now();
            let draw = || {
                while let Some(j) = plan.claim() {
                    let mut band = bands[j].lock().unwrap();
                    let (pixels, scratch) = &mut *band;
                    current.paint_rows(
                        frame,
                        atlas,
                        &damage,
                        plan.rows(j).start,
                        pixels,
                        WIDTH,
                        scratch,
                    );
                }
            };
            std::thread::scope(|scope| {
                for _ in 1..workers {
                    scope.spawn(draw);
                }
                draw();
            });
            if changed {
                display_damage = other.photo_display_regions(&current).unwrap_or_else(|| vec![full]);
                switch_pixels += display_damage.iter().map(|r| (r.w * r.h) as usize).sum::<usize>();
            } else {
                display_damage.clone_from(&damage);
            }
            cursor.prepare_display(&mut display_damage);
            if damage.is_empty() && !changed && !display_damage.is_empty() {
                cursor_only += 1;
            }
            for (j, b) in bands.iter_mut().enumerate() {
                cursor.draw_band(
                    frame,
                    atlas,
                    plan.rows(j).start,
                    &mut b.get_mut().unwrap().0,
                    WIDTH,
                );
            }
            let painted = Instant::now();
            // Account for writes to a RAM target, including unchanged
            // regions restored from another theme. No guest GOP is touched.
            for (j, b) in bands.iter_mut().enumerate() {
                let (src, _) = b.get_mut().unwrap();
                let rows = plan.rows(j);
                let dst = &mut front[rows.start * WIDTH..rows.end * WIDTH];
                if display_damage == [full] {
                    dst.copy_from_slice(src);
                } else {
                    for rect in &display_damage {
                        for y in
                            rows.start.max(rect.y as usize)..rows.end.min(rect.bottom() as usize)
                        {
                            let o = (y - rows.start) * WIDTH;
                            let span = o + rect.x as usize..o + rect.right() as usize;
                            dst[span.clone()].copy_from_slice(&src[span]);
                        }
                    }
                }
                cursor.restore_band(rows.start, src, WIDTH);
            }
            let done = Instant::now();
            let ms = (done - start).as_secs_f64() * 1000.;
            if prewarm && name == "theme" && i == 1 {
                println!("first switch damage={damage:?}");
            }
            if prewarm && name == "drag" && i == 0 {
                // An idle AP gets the pre-drag frame. The subsequent theme
                // switch still needs to reconcile any changed application data.
                let started = Instant::now();
                let target = orbita_ui::tokens::LIGHT.with_accent(desktop.settings.accent);
                let snapshot = other
                    .preview(
                        frame,
                        atlas,
                        desktop.ui.theme,
                        target,
                        alternate_key,
                        usize::MAX,
                    )
                    .unwrap();
                let capture = started.elapsed().as_secs_f64() * 1000.;
                assert!(other.precompose(snapshot, 3, usize::MAX, || false));
                println!(
                    "preview capture={capture:.3} total={:.3} ms",
                    started.elapsed().as_secs_f64() * 1000.
                );
            }
            if verify {
                let oracle = &mut reference[usize::from(desktop.settings.mode == ThemeMode::Light)];
                oracle.force_full = true;
                oracle.render(p.frame(), atlas, &mut expected, WIDTH);
                if let Some(j) = expected.iter().zip(&front).position(|(a, b)| a != b) {
                    panic!(
                        "{name} frame {i} at ({}, {}) got {:x}, expected {:x}",
                        j % WIDTH,
                        j / WIDTH,
                        front[j],
                        expected[j]
                    );
                }
            }
            if i > 0 {
                times.push(ms);
                for (s, dt) in stages.iter_mut().zip([
                    recorded - start,
                    prepared - recorded,
                    painted - prepared,
                    done - painted,
                ]) {
                    s.push(dt.as_secs_f64() * 1000.);
                }
            }
        }
        if name == "theme" && prewarm {
            assert_eq!(switched, frames, "each warm switch must reuse its scene");
            println!("exchange_pixels_avg={}", switch_pixels / switched as usize);
        }
        if name == "drag" && mixed {
            assert_eq!(switched, frames / 15, "every theme chord should switch the active scene");
            let samples: Vec<_> = (14..times.len()).step_by(15)
                .map(|i| (times[i], stages[2][i])).collect();
            println!("drag switches (total, paint) ms={samples:.2?}");
        }
        let (mut hits, mut misses) = (0, 0);
        for b in &mut bands {
            let (h, m) = b.get_mut().unwrap().1.take_window_stats();
            hits += h;
            misses += m;
        }
        println!("foreground_hits={hits} misses={misses} shared_rows={shared_rows}");
        if name == "pointer" {
            println!("cursor_only={cursor_only} inline={inline}");
            if !inline {
                assert!(cursor_only > frames / 2);
            }
        }
        let first = times[0];
        times.sort_by(f64::total_cmp);
        let n = times.len();
        let over = times.iter().filter(|&&v| v > 1000. / 60.).count();
        let hash = front
            .iter()
            .fold(0u64, |h, &p| (h ^ p as u64).wrapping_mul(0x0100_0000_01b3));
        println!(
            "{name} n={n} switches={switched} first={first:.3} p50={:.3} p95={:.3} worst={:.3} ms misses={over} hash={hash:x}",
            times[n / 2 - 1],
            times[(n * 95).div_ceil(100) - 1],
            times[n - 1]
        );
        for (phase, mut samples) in ["ui", "prepare", "paint", "copy"].into_iter().zip(stages) {
            samples.sort_by(f64::total_cmp);
            println!(
                "  {phase} p50={:.3} p95={:.3} ms",
                samples[n / 2 - 1],
                samples[(n * 95).div_ceil(100) - 1]
            );
        }
    }
}
