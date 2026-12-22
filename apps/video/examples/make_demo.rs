//! Rebuild the bundled original loop using `cargo run --release --example make_demo`.
//! The encoder is a development dependency and is never linked into the player.
use image::codecs::jpeg::JpegEncoder;
use std::f32::consts::TAU;
use std::io::{self, Write};
use std::path::Path;

const W: u32 = 320;
const H: u32 = 180;
const FPS: u32 = 15;
const COUNT: u32 = FPS * 8;
type Rgb = [f32; 3];

fn mix(a: Rgb, b: Rgb, ratio: f32) -> Rgb {
    let t = ratio.clamp(0., 1.);
    std::array::from_fn(|i| a[i] + t * (b[i] - a[i]))
}

fn hash(x: i32, y: i32) -> f32 {
    let mut n = (x as u32).wrapping_mul(0x1b873593) ^ (y as u32).wrapping_mul(0x5bd1e995);
    n ^= n >> 16;
    n = n.wrapping_mul(0x7feb352d);
    (n ^ (n >> 15)) as f32 / u32::MAX as f32
}

fn light(c: Rgb, glow: Rgb, gain: f32) -> Rgb {
    std::array::from_fn(|i| c[i] + glow[i] * gain)
}

// The orbit is projected from a tilted circular plane. Both moon and rings
// pass behind the planet on the far half and occlude it on the near half.
fn sky(x: f32, y: f32, t: f32) -> Rgb {
    let mut c = mix([8., 12., 53.], [83., 62., 151.], y / 105.);
    c = mix(c, [255., 140., 154.], (y - 72.) / 56.);
    let n = hash(x as i32, y as i32);
    if n > 0.995 {
        c = light(c, [135., 155., 180.], 0.6 + 0.4 * (t * 2. + n * 4000.).cos());
    }
    let px = x - 178.;
    let py = y - 69.;
    let u = 0.949 * px - 0.315 * py;
    let v = 0.315 * px + 0.949 * py;
    let d = u.hypot(v);
    let z = (42. * 42. - d * d).max(0.).sqrt();
    c = light(c, [40., 115., 168.], (-0.055 * (d - 42.).abs()).exp());
    if d < 42. {
        let lat = (v * 0.958 + z * 0.287) / 42.;
        let longitude = u.atan2(z) + t;
        let a = lat * 29. + 0.36 * (5. * longitude + 3. * lat).sin();
        let clouds = 0.54 + 0.27 * a.sin() + 0.15 * (a * 2.7).sin();
        let surface = mix([43., 95., 216.], [111., 255., 240.], clouds);
        let diffuse = ((-0.76 * u - 0.55 * v + 0.31 * z) / 42.).max(0.);
        c = mix([20., 22., 82.], surface, 0.09 + diffuse);
        c = light(c, [97., 178., 248.], (1. - z / 42.).powi(4));
    }
    let ring = u.hypot(v / 0.287);
    if (52.0..=76.0).contains(&ring) && (v > 0. || d > 42.) {
        let band = if ring < 64. { 0.91 } else if ring < 66. { 0.10 } else { 0.49 };
        c = mix(c, [255., 211., 181.], band + 0.12 * (ring * 2.).sin());
    }
    for (radius, phase, size) in [(87., t, 6.5), (99., t * 2. + 2.4, 3.5)] {
        let du = u - radius * phase.cos();
        let dv = v - radius * phase.sin() * 0.287;
        if du.hypot(dv) < size && (d > 42. || phase.sin() > 0.) {
            let l = ((size * size - du * du - dv * dv).sqrt() * 0.4 - du * 0.8 - dv * 0.5) / size;
            c = mix([36., 37., 102.], [255., 223., 193.], 0.2 + l);
        }
    }
    c
}

fn pixel(x: f32, y: f32, t: f32) -> Rgb {
    let water = (y - 134.).max(0.);
    let phase = (water * 4.6 + t * 4.).sin() + (x / 8. + water * 3. + t * 3.).sin();
    let h = if water > 0. { 134. - water * 1.8 + phase * 2.7 } else { y };
    let mut c = sky(x + water * 0.015 * phase, h, t);
    for i in 0..3 {
        let f = i as f32;
        let a = x + f * 143. + 2. * (1. + f) * t.sin();
        let edge = ((x - 162.) / 160.).abs();
        let ridge = 129. + f * 4. - edge * (45. - f * 5.)
            + (a * 0.085).sin() * 7. + (a * 0.31).cos() * 2. + hash(a as i32, i) * 2.;
        if h >= ridge {
            c = mix([97., 67., 140.], [13., 18., 57.], f / 2.);
        }
    }
    if water > 0. {
        c = mix(c, [13., 22., 69.], 0.21 + water / 87.);
        c = light(c, [23., 47., 60.], phase.max(0.) * 0.55);
    }
    c
}

fn jpeg(frame: u32) -> Vec<u8> {
    let t = TAU * frame as f32 / COUNT as f32;
    let mut rgb = Vec::with_capacity((W * H * 3) as usize);
    for y in 0..H {
        for x in 0..W {
            let a = pixel(x as f32 + 0.25, y as f32 + 0.25, t);
            let b = pixel(x as f32 + 0.75, y as f32 + 0.75, t);
            rgb.extend(mix(a, b, 0.5).map(|c| c as u8));
        }
    }
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, 77)
        .encode(&rgb, W, H, image::ExtendedColorType::Rgb8)
        .unwrap();
    bytes
}

// Feed the original scene to the MP4 encoder without a lossy JPEG pass.
// All rays are traced in the same logical coordinates as the AVI fixture.
// A frame at a time keeps higher resolutions and frame rates inexpensive
// in memory even on a small development machine.
fn render_rgb(mut out: impl Write, width: u32, fps: u32) -> io::Result<()> {
    assert!(width % 32 == 0 && (160..=1280).contains(&width));
    assert!((1..=60).contains(&fps));
    let height = width * 9 / 16;
    let scale = W as f32 / width as f32;
    let mut rgb = Vec::with_capacity((width * height * 3) as usize);
    for n in 0..fps * 8 {
        let t = TAU * n as f32 / (fps * 8) as f32;
        rgb.clear();
        for y in 0..height {
            for x in 0..width {
                let (x, y) = (x as f32, y as f32);
                let a = pixel((x + 0.25) * scale, (y + 0.25) * scale, t);
                let b = pixel((x + 0.75) * scale, (y + 0.75) * scale, t);
                rgb.extend(mix(a, b, 0.5).map(|c| c as u8));
            }
        }
        out.write_all(&rgb)?;
    }
    out.flush()
}

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|n| n.to_le_bytes()).collect()
}

fn chunk(id: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut result = Vec::from(*id);
    result.extend((data.len() as u32).to_le_bytes());
    result.extend_from_slice(data);
    if data.len() % 2 != 0 { result.push(0); }
    result
}

fn main() {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some("--rgb") {
        let width = args.next().unwrap().parse().unwrap();
        let fps = args.next().unwrap().parse().unwrap();
        render_rgb(io::stdout().lock(), width, fps).unwrap();
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut movie = Vec::from(*b"movi");
    let mut index = Vec::new();
    let mut max_len = 0;
    for n in 0..COUNT {
        let bytes = jpeg(n);
        if n == 6 && std::env::args().any(|s| s == "--preview") {
            std::fs::write(root.join("target/preview.jpg"), &bytes).unwrap();
        }
        let size = bytes.len() as u32;
        max_len = max_len.max(size);
        index.extend(words(&[u32::from_le_bytes(*b"00dc"), 0x10, movie.len() as u32, size]));
        movie.extend(chunk(b"00dc", &bytes));
    }
    let mjpg = u32::from_le_bytes(*b"MJPG");
    let mut stream = Vec::from(*b"strl");
    stream.extend(chunk(b"strh", &words(&[
        u32::from_le_bytes(*b"vids"), mjpg, 0, 0, 0, 1, FPS, 0, COUNT, max_len, u32::MAX, 0, 0, W | H << 16,
    ])));
    stream.extend(chunk(b"strf", &words(&[
        40, W, H, 1 | 24 << 16, mjpg, W * H * 3, 0, 0, 0, 0,
    ])));
    let mut header = Vec::from(*b"hdrl");
    header.extend(chunk(b"avih", &words(&[
        1_000_000 / FPS, max_len * FPS, 0, 0x10, COUNT, 0, 1, max_len, W, H, 0, 0, 0, 0,
    ])));
    header.extend(chunk(b"LIST", &stream));
    let mut file = Vec::from(*b"AVI ");
    file.extend(chunk(b"LIST", &header));
    file.extend(chunk(b"LIST", &movie));
    file.extend(chunk(b"idx1", &index));
    let path = root.join("assets/orbit.avi");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, chunk(b"RIFF", &file)).unwrap();
}
