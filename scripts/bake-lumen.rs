//! Offline analytic wallpaper generator for Orbita's Lumen pair.
//! Each plane is colored by radial light sources, then the next lens
//! refracts the already composed scene. Only JPEGs and thumbnails ship.
//! rustc --edition 2024 -O scripts/bake-lumen.rs -o /tmp/lumen
//! /tmp/lumen assets/wallpapers
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

#[derive(Clone, Copy)]
struct Color([f64; 3]);
fn rgb(value: u32) -> Color {
    Color([16, 8, 0].map(|n| ((value >> n) & 255) as f64))
}
fn ease(input: f64) -> f64 {
    let a = input.clamp(0., 1.);
    a * a * (3. - 2. * a)
}
fn halo(x: f64, y: f64, r: f64, h: f64) -> f64 {
    (-((x / r).powi(2) + (y / h).powi(2))).exp()
}

impl Color {
    fn mix(self, tone: Self, t: f64) -> Self {
        Color(std::array::from_fn(|n| {
            self.0[n] + (tone.0[n] - self.0[n]) * t.clamp(0., 1.)
        }))
    }
    fn wash(self, color: u32, t: f64) -> Self {
        self.mix(rgb(color), t)
    }
    fn light(self, t: f64) -> Self {
        Color(self.0.map(|x| x * t))
    }
}

#[derive(Clone, Copy)]
struct Lens {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    angle: f64,
    cyan: u32,
    blue: u32,
    tint: f64,
}
impl Lens {
    fn apply(&self, x: f64, y: f64, below: &dyn Fn(f64, f64) -> Color) -> Color {
        let (s, c) = self.angle.sin_cos();
        let px = x - self.x;
        let py = y - self.y;
        let u = (c * px + s * py) / self.width;
        let v = (c * py - s * px) / self.height;
        let dist = (u * u + v * v).sqrt();
        let h = self.width.min(self.height) * (dist - 1.);
        if h > 0.31 {
            return below(x, y);
        }
        let edge = 1. - ease((h + 0.00065) / 0.0013);
        let ray = (1. - dist).max(0.);
        let depth = ray.sqrt();
        let k = (-ray * 18.).exp();
        let rot = (x * 0.71 + y * 0.46).sin();
        let x1 = x - (0.032 + 0.111 * k + 0.035 * depth) * px + 0.052 * py;
        let y1 = y - (0.024 + 0.124 * k) * py - 0.017 * px;
        let walk = (u * 0.85 + v * 0.48).clamp(-1., 1.);
        let light = ease(walk.abs());
        let glint = (-h.abs() * 1250.).exp();
        let fringe = (-h.abs() * 142.).exp();
        let halo = (-h.abs() * 22.).exp();
        let falloff = ease((0.65 - walk) * 0.66);
        let out = below(x, y).light(1. - halo * (0.087 + 0.086 * (1. - light)));
        if edge <= 0. {
            return out;
        }
        let color = rgb(self.cyan).mix(
            rgb(self.blue),
            ease(0.32 + ray * 0.78 + 0.31 * walk + rot * 0.34),
        );
        let pigment = (self.tint + 0.138 * depth - 0.105 * k).clamp(0., 1.);
        let layer = below(x1, y1)
            .mix(color, pigment)
            .light(0.90 + 0.14 * falloff + 0.063 * light + 0.07 * rot)
            .wash(self.blue, 0.13 * halo)
            .wash(0x98e9ff, fringe * (0.15 * light + 0.1))
            .wash(0xf4ffff, glint * (0.60 * light + 0.40));
        out.mix(layer, edge)
    }
}

fn field(x: f64, y: f64, day: bool) -> Color {
    let base = |x: f64, y: f64| {
        let diagonal = 0.57 * x + 0.93 * y;
        let ramp = ease(diagonal + 0.52);
        if day {
            rgb(0xc9e7fb)
                .wash(0xfbf3dd, ramp)
                .wash(0x68f4d6, 0.84 * halo(x + 0.64, y - 0.26, 0.68, 0.41))
                .wash(0x738efe, 0.72 * halo(x - 0.61, y + 0.43, 0.69, 0.37))
                .wash(0xb8c8fd, 0.66 * halo(x + 0.13, y + 0.39, 0.36, 0.44))
                .wash(0x39bedc, halo(x - 0.41, y - 0.47, 0.48, 0.34))
        } else {
            rgb(0x15264a)
                .wash(0x07132c, ramp)
                .wash(0x0ac0ac, 0.87 * halo(x + 0.51, y - 0.31, 0.51, 0.26))
                .wash(0x2072cf, 0.97 * halo(x - 0.38, y + 0.32, 0.53, 0.42))
                .wash(0x7545c9, 0.85 * halo(x + 0.44, y + 0.43, 0.54, 0.47))
                .wash(0x224ed0, halo(x - 0.41, y - 0.46, 0.44, 0.28))
        }
    };
    let sky = Lens {
        x: 0.46,
        y: -0.37,
        width: 0.56,
        height: 0.62,
        angle: 0.63,
        cyan: if day { 0x7ca6ff } else { 0x2369e6 },
        blue: if day { 0x264aae } else { 0x130839 },
        tint: 0.84,
    };
    let sea = Lens {
        x: -0.51,
        y: 0.484,
        width: 0.73,
        height: 0.43,
        angle: 0.25,
        cyan: if day { 0x95f6ef } else { 0x09d8be },
        blue: if day { 0x42c1c0 } else { 0x156b9a },
        tint: 0.59,
    };
    let wind = Lens {
        x: -0.32,
        y: -0.24,
        width: 0.59,
        height: 0.81,
        angle: 0.5,
        cyan: if day { 0xffffff } else { 0x82bbff },
        blue: if day { 0xbdd2ff } else { 0x0f275d },
        tint: 0.065,
    };
    let under = |x, y| sky.apply(x, y, &base);
    let over = |x, y| sea.apply(x, y, &under);
    let streak =
        |dx: f64, dy: f64, rx, ry| halo(dx * 0.737 - dy * 0.676, dx * 0.676 + dy * 0.737, rx, ry);
    let caustic = 0.22 * streak(x - 0.083, y + 0.084, 0.22, 0.042)
        + 0.12 * streak(x - 0.092, y + 0.09, 0.25, 0.013)
        + 0.08 * streak(x - 0.127, y + 0.16, 0.119, 0.013);
    let glass = wind.apply(x, y, &over).wash(0x99cfff, caustic).wash(
        if day { 0xeafff3 } else { 0x75daff },
        0.19 * streak(x + 0.23, y - 0.38, 0.13, 0.078),
    );
    if day {
        glass
            // The softbox spans the central portrait crop. Keep the
            // daylight grid readable without outlining individual glyphs.
            .wash(0xbce7ff, 0.38 * halo(x - 0.152, y + 0.060, 0.235, 0.286))
            .wash(0xebdaff, 0.15 * halo(x + 0.047, y + 0.135, 0.234, 0.228))
            .wash(0xfffae5, 0.41 * halo(x - 0.065, y - 0.172, 0.148, 0.13))
            .wash(0xc5ffec, 0.42 * halo(x + 0.17, y - 0.31, 0.17, 0.106))
            .light(1.02 + 0.1 * halo(x + 0.41, y + 0.06, 0.5, 0.45))
    } else {
        glass
            .wash(0x9080ff, 0.4 * halo(x + 0.08, y - 0.04, 0.14, 0.19))
            .wash(0x179ffc, 0.58 * halo(x - 0.1, y - 0.16, 0.25, 0.115))
            .wash(0xc8fbff, 0.2 * halo(x + 0.16, y - 0.214, 0.15, 0.08))
    }
}

fn image(path: &Path, width: u32, height: u32, day: bool, thumb: bool) {
    let mut buf = Vec::new();
    let mut random = 42u32;
    let samples = if thumb { 6 } else { 2 };
    for y in 0..height {
        for x in 0..width {
            let mut color = [0.; 3];
            for j in 0..samples {
                for i in 0..samples {
                    let sample = |p: u32, sample: u32, size: u32| {
                        (p as f64 - size as f64 * 0.5 + (sample as f64 + 0.5) / samples as f64)
                            / height as f64
                    };
                    let value = field(sample(x, i, width), sample(y, j, height), day);
                    for (c, v) in color.iter_mut().zip(value.0) {
                        *c += v;
                    }
                }
            }
            random = random.wrapping_mul(1664525).wrapping_add(1013904223);
            let dither = ((random >> 9) as f64 / 8388608. - 0.5) * if thumb { 0.6 } else { 3.4 };
            buf.extend(color.map(|v| (v / (samples * samples) as f64 + dither).round() as u8));
        }
    }
    let mut encoder = Command::new("convert")
        .args([
            "-size",
            &format!("{width}x{height}"),
            "-depth",
            "8",
            "rgb:-",
            "-sampling-factor",
            "4:4:4",
            "-quality",
            "94",
            "-strip",
        ])
        .arg(if thumb {
            format!("PNG24:{}", path.display())
        } else {
            path.display().to_string()
        })
        .stdin(Stdio::piped())
        .spawn()
        .expect("ImageMagick");
    encoder.stdin.take().unwrap().write_all(&buf).unwrap();
    assert!(encoder.wait().unwrap().success());
}
fn main() {
    let dir = std::env::args().nth(1).expect("path to assets/wallpapers");
    let dir = Path::new(&dir);
    std::fs::create_dir_all(dir.join("previews")).unwrap();
    for (day, key) in [(true, "lumen-day"), (false, "lumen")] {
        image(&dir.join(format!("{key}.jpg")), 1920, 1080, day, false);
        image(&dir.join(format!("previews/{key}.png")), 96, 60, day, true);
    }
}
