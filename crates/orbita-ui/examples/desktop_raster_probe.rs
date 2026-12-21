//! Reproduce desktop drag and theme composition on the host. Use real OV01
//! layouts with their default labels, no guest execution or display transfer.
use orbita_ui::{
    apps::{App, native::NativeView},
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

const WIDTH: usize = 1920;
const HEIGHT: usize = 1080;

fn field(packet: &mut Vec<u8>, contents: &[u8]) {
    packet.extend_from_slice(&(contents.len() as u32).to_le_bytes());
    packet.extend_from_slice(contents);
}

fn view(name: &str) -> NativeView {
    let app = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../apps")
        .join(name);
    let html = if name == "images" {
        "ui/error.html"
    } else {
        "ui/layout.html"
    };
    let layout = std::fs::read_to_string(app.join(html)).unwrap();
    let mut packet = b"OV01".to_vec();
    field(&mut packet, name.as_bytes());
    field(&mut packet, layout.as_bytes());
    field(
        &mut packet,
        &std::fs::read(app.join("ui/style.css")).unwrap(),
    );
    // Synthetic event IDs are never dispatched. The real parser checks
    // registered controls and loads the same font, image and CSS resources.
    let mut actions = Vec::new();
    for button in layout.split("<button ").skip(1) {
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
    NativeView::parse(&packet).unwrap_or_else(|| panic!("invalid fixture {name}"))
}

fn main() {
    let mut desktop = Desktop::new(DemoSystem::boxed());
    desktop.settings.look.animations = false;
    let input = |time| FrameInput {
        width: WIDTH as u32,
        height: HEIGHT as u32,
        scale: 1.0,
        time,
        ..Default::default()
    };
    desktop.frame(&input(0.0));
    for name in [
        "monitor",
        "about",
        "images",
        "files",
        "calculator",
        "settings",
    ] {
        desktop.open_native(name);
        desktop.windows.last_mut().unwrap().app = App::Native(view(name));
    }
    let mut target = vec![0; WIDTH * HEIGHT];
    let mut upper = RasterScratch::default();
    let mut lower = RasterScratch::default();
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
