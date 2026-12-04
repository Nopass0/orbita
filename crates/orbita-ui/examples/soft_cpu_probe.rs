//! Small reproducible CPU-raster timing probe. Run it in release mode.
//! Measures raster work only, not input latency, system FPS, or display present.
use orbita_ui::gfx::{Paint, Painter, soft::SoftRenderer};
use orbita_ui::shell::wallpaper::{self, Wallpaper};
use orbita_ui::{Color, Rect, tokens};
use std::{hint::black_box, time::Instant};

const WIDTH: u32 = 1920;
const HEIGHT: u32 = 1080;
const SAMPLES: usize = 24;

fn draw(p: &mut Painter, sequence: usize) {
    p.begin_frame(WIDTH, HEIGHT, 1.0, Color::BLACK);
    let screen = Rect::new(0.0, 0.0, WIDTH as f32, HEIGHT as f32);
    p.begin_cached(1);
    p.rect(screen, 0.0, Paint::Solid(Color::rgb_hex(0x273955)));
    p.rect(Rect::new(200.0, 160.0, 810.0, 620.0), 18.0,
        Paint::Solid(Color::rgb_hex(0x6387ad)));
    p.end_cached();
    if sequence % 2 == 0 {
        p.backdrop(screen, 0.0, 20.0, 1.5);
        p.rect(screen, 0.0, Paint::Solid(Color::hex(0x0b0f1c99)));
        p.noise(screen, 0.0, 0.05);
    }
    p.end_frame();
}

/// Cold raster of the real default desktop wallpaper in the GOP profile.
fn wallpaper_probe() {
    let theme = &tokens::DARK;
    let mut p = Painter::new();
    p.begin_frame(WIDTH, HEIGHT, 1.0, theme.surface_base);
    p.begin_cached(1);
    let screen = p.screen;
    wallpaper::draw(&mut p, theme, Wallpaper::WallA, screen, true);
    p.end_cached();
    p.end_frame();
    let mut target = vec![0; WIDTH as usize * HEIGHT as usize];
    let mut samples = [0.0; SAMPLES];
    for ms in &mut samples {
        let mut renderer = SoftRenderer::with_half_res_wallpaper(WIDTH, HEIGHT);
        let start = Instant::now();
        renderer.render(p.frame(), &p.fonts.atlas, &mut target, WIDTH as usize);
        *ms = start.elapsed().as_secs_f64() * 1000.0;
        black_box(&target);
    }
    report("cold wallpaper", &mut samples);
    let checksum = target.iter().fold(0xcbf2_9ce4_8422_2325_u64, |acc, &pixel| {
        (acc ^ u64::from(pixel)).wrapping_mul(0x0100_0000_01b3)
    });
    println!("software wallpaper {WIDTH}x{HEIGHT}, {SAMPLES} samples, checksum={checksum:x}");
}

fn report(name: &str, values: &mut [f64]) {
    values.sort_by(f64::total_cmp);
    println!(
        "{name}: p50={:.3}ms p95={:.3}ms",
        values[values.len() / 2],
        values[(values.len() * 95).div_ceil(100) - 1]
    );
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--wallpaper") {
        wallpaper_probe();
        return;
    }
    let mut p = Painter::new();
    let mut r = SoftRenderer::new(WIDTH, HEIGHT);
    let mut target = vec![0; WIDTH as usize * HEIGHT as usize];
    draw(&mut p, 1);
    let before = Instant::now();
    r.render(p.frame(), &p.fonts.atlas, &mut target, WIDTH as usize);
    let cold = before.elapsed();
    let mut opening = Vec::with_capacity(SAMPLES);
    let mut closing = Vec::with_capacity(SAMPLES);
    let mut checksum = 0u64;
    for k in 0..SAMPLES * 2 {
        draw(&mut p, k);
        let start = Instant::now();
        r.render(p.frame(), &p.fonts.atlas, &mut target, WIDTH as usize);
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        if k % 2 == 0 { opening.push(ms); } else { closing.push(ms); }
        checksum = checksum.wrapping_add(black_box(target[(k * 4099) % target.len()]) as u64);
    }
    println!("software raster {WIDTH}x{HEIGHT}, {SAMPLES} samples per direction, cold {:.3}ms",
        cold.as_secs_f64() * 1000.0);
    report("open", &mut opening);
    report("close", &mut closing);
    println!("pixel checksum={checksum:x}");
}
