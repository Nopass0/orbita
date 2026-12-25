//! Time software media scaling independently from the decoder and display.
//! With `--decode`, time complete PNG decoding of all nine image wallpapers.
//! With `--prepare`, time cache and glass initialization after decoding.
use orbita_ui::gfx::bitmap::BitmapWallpaper;
use std::{hint::black_box, time::Instant};

fn digest(pixels: &[u32]) -> u64 {
    pixels.iter().fold(0u64, |v, p| {
        (v ^ u64::from(*p)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn decode() {
    for preset in orbita_ui::shell::Wallpaper::ALL {
        let Some(png) = preset.png() else { continue };
        let mut times = [0.; 21];
        let mut hash = 0;
        for (i, sample) in times.iter_mut().enumerate() {
            let start = Instant::now();
            let image = BitmapWallpaper::decode_png(black_box(png)).unwrap();
            *sample = start.elapsed().as_secs_f64() * 1000.;
            if i == 0 {
                let (w, h) = image.dimensions();
                let mut pixels = vec![0; w * h];
                let area = [0, 0, w as i32, h as i32];
                assert!(image.blit_rounded_preview(&mut pixels, (w, h, w), area, area, 0));
                hash = digest(&pixels);
            }
            black_box(image);
        }
        times.sort_by(f64::total_cmp);
        println!(
            "{} {} bytes p50={:.3} p95={:.3} worst={:.3} ms, hash={hash:016x}",
            preset.key(),
            png.len(),
            times[10],
            times[19],
            times[20]
        );
    }
}

fn prepare() {
    use orbita_ui::{gfx::soft::SoftRenderer, shell::Wallpaper};
    for preset in [Wallpaper::Lagoon, Wallpaper::Alpine] {
        let image = BitmapWallpaper::decode_png(preset.png().unwrap()).unwrap();
        for (width, height) in [(1280, 720), (1920, 1080)] {
            let mut times = [0.; 31];
            for sample in &mut times {
                let start = Instant::now();
                let renderer = SoftRenderer::prepare_image(width, height, 42, black_box(&image))
                    .expect("valid dimensions and wallpaper");
                *sample = start.elapsed().as_secs_f64() * 1000.;
                assert_eq!(black_box(renderer).background_key(), 42);
            }
            times.sort_by(f64::total_cmp);
            println!(
                "{} -> {width}x{height} p50={:.3} p95={:.3} worst={:.3} ms",
                preset.key(),
                times[15],
                times[29],
                times[30]
            );
        }
    }
}

fn main() {
    if std::env::args().any(|arg| arg == "--prepare") {
        prepare();
        return;
    }
    if std::env::args().any(|arg| arg == "--decode") {
        decode();
        return;
    }
    let samples = 61;
    for (source, dest, radius) in [
        ((1280, 720), (1280, 720), 16),
        ((1280, 720), (1080, 720), 16),
        ((1280, 720), (800, 450), 16),
        ((320, 180), (640, 360), 12),
        ((320, 180), (1920, 1080), 0),
    ] {
        let (sw, sh) = source;
        let (w, h) = dest;
        let rgb: Vec<_> = (0..sw * sh * 3)
            .map(|p| ((p * 971) ^ (p >> 3)) as u8)
            .collect();
        let image = BitmapWallpaper::from_rgb24(sw, sh, &rgb).unwrap();
        let mut pixels = vec![0xff_17202a; w * h];
        let bounds = [0, 0, w as i32, h as i32];
        let mut times = Vec::with_capacity(samples);
        for i in 0..samples + 4 {
            pixels.fill(0xff_17202a);
            let start = Instant::now();
            // Mirror the six horizontal worker bands of the four-vCPU guest,
            // using a single host thread so scheduling doesn't dominate.
            for band in 0..6 {
                let clip = [
                    0,
                    (h * band / 6) as i32,
                    w as i32,
                    (h * (band + 1) / 6) as i32,
                ];
                assert!(image.blit_rounded_preview(
                    black_box(&mut pixels),
                    (w, h, w),
                    bounds,
                    clip,
                    radius
                ));
            }
            if i >= 4 {
                times.push(start.elapsed().as_secs_f64() * 1000.);
            }
        }
        let hash = digest(&pixels);
        times.sort_by(f64::total_cmp);
        println!(
            "{sw}x{sh} -> {w}x{h}, r={radius}, p50={:.3} p95={:.3} worst={:.3} ms, hash={hash:016x}",
            times[samples / 2],
            times[(samples * 95).div_ceil(100) - 1],
            times[samples - 1],
        );
    }
}
