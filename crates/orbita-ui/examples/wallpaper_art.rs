//! Generate the original widescreen desktop illustrations and picker resources.
//! Run at the repository root with cargo run -p orbita-ui --release --example wallpaper_art.
use orbita_ui::{
    gfx::{Painter, soft::rasterize_range},
    shell::{
        logo,
        wallpaper::{self, Wallpaper},
    },
    tokens::{DARK, LIGHT},
};
use std::{f64::consts::PI, fs};

type Rgb = [f64; 3];
const W: usize = 1920;
const H: usize = 1080;

fn mix(a: Rgb, b: Rgb, amount: f64) -> Rgb {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * amount.clamp(0., 1.))
}

fn ramp(y: f64, colors: &[(f64, Rgb)]) -> Rgb {
    for pair in colors.windows(2) {
        let [(a, ca), (b, cb)] = pair else {
            unreachable!()
        };
        if y < *b {
            return mix(*ca, *cb, (y - a) / (b - a));
        }
    }
    colors.last().unwrap().1
}

fn hash(x: i32, y: i32) -> f64 {
    let a = (x as u32).wrapping_mul(2654435761) ^ (y as u32).wrapping_mul(2246822519);
    let b = (a ^ (a >> 16)).wrapping_mul(3266489917);
    f64::from(b ^ (b >> 16)) / f64::from(u32::MAX)
}

fn coast(x: f64, layer: i32) -> f64 {
    let mut value = 0.;
    for power in 0..10 {
        let t = (1 << power) as f64;
        let q = x * t * 4. + 0.23 * layer as f64;
        let k = q.floor() as i32;
        let a = hash(k, layer);
        let b = hash(k + 1, layer);
        value += (a + (b - a) * q.fract() - 0.5) * 0.24 / t.powf(0.82);
    }
    value
}

// Mist catches the light between six receding ridgelines above a mountain lake.
fn dawn(x: f64, y: f64) -> Rgb {
    let mut c = ramp(
        y,
        &[
            (0., [86., 74., 156.]),
            (0.28, [244., 137., 143.]),
            (0.5, [255., 202., 135.]),
            (0.74, [255., 235., 180.]),
            (0.742, [242., 153., 145.]),
            (1., [85., 71., 134.]),
        ],
    );
    let dx = (x - 0.64) * 16. / 9.;
    let d = dx.hypot(y - 0.416);
    let gold = [255., 244., 190.];
    c = mix(c, [255., 194., 107.], 0.82 * (-3.8 * d).exp());
    c = mix(
        c,
        gold,
        ((0.109 - d) * 1100.).max(0.33 * (-35. * (d - 0.109)).exp()),
    );
    if y > 0.74 {
        let flicker = hash((x * 75.) as i32, (y * 550.) as i32);
        c = mix(c, gold, (0.09 - dx.abs() + flicker * 0.15) * 4.);
    }
    let ridges = [
        [228., 124., 126.],
        [187., 94., 131.],
        [125., 72., 132.],
        [78., 58., 123.],
        [42., 42., 94.],
        [16., 25., 62.],
    ];
    for (i, hue) in ridges.into_iter().enumerate() {
        let n = i as f64;
        let side = if i % 2 == 0 { x } else { 1. - x };
        let crest = 0.28 + n * 0.087 + side * 0.39 + coast(x, i as i32);
        let base = 0.711 + n * 0.016 + (side * 33. + n).sin() * 0.001;
        if y >= crest && (y < base || i >= 4) {
            let haze = ((y - crest) * 2.8).min(0.34) * (1. - n * 0.2);
            c = mix(
                hue,
                [255., 194., 160.],
                haze + (0.5 - n * 0.1) * (-d * 4.).exp(),
            );
        }
    }
    c
}

fn orbit(x: f64, y: f64) -> Rgb {
    let dx = (x - 0.656) * 16. / 9.;
    let dy = y - 0.46;
    let d = dx.hypot(dy);
    let a = dx * 0.938 - dy * 0.347;
    let b = dx * 0.347 + dy * 0.938;
    let mut c = ramp(
        y,
        &[
            (0., [8., 11., 42.]),
            (0.62, [56., 37., 99.]),
            (1., [8., 17., 49.]),
        ],
    );
    c = mix(c, [227., 98., 161.], 0.66 * (-3. * d).exp());
    let star = hash((x * 1920.) as i32, (y * 1080.) as i32);
    if star > 0.9985 {
        c = mix(c, [238., 240., 255.], (star - 0.9985) * 620.);
    }
    let radius = 0.247;
    let glow = [255., 191., 162.];
    c = mix(
        c,
        glow,
        ((-42. * (d - radius)).exp() * (0.51 - dy - dx)).min(1.),
    );
    if d < radius {
        let z = (radius * radius - d * d).sqrt();
        let light = (-dx * 0.66 - dy * 0.67 - z * 0.33) / radius;
        let stripe = (b * 97. + z * 12. + (b * 22.).sin() * 2.).sin();
        let surface = ramp(
            light,
            &[
                (-1., [19., 17., 58.]),
                (-0.1, [59., 31., 89.]),
                (0.2, [173., 62., 126.]),
                (0.55, [248., 116., 107.]),
                (1., [255., 227., 174.]),
            ],
        );
        c = mix(
            surface,
            glow,
            0.055 * (stripe + 1.) * light.max(0.) + 0.48 * (-175. * (radius - d)).exp(),
        );
    }
    let ring = a.hypot(b * 4.85);
    if (d >= radius || b > 0.) && (0.326..0.59).contains(&ring) {
        let opacity = match ring {
            r if r < 0.356 => 0.29,
            r if r < 0.36 => 0.,
            r if r < 0.435 => 0.84,
            r if r < 0.455 => 0.,
            r if r < 0.483 => 0.66,
            r if r < 0.55 => 0.27,
            r if r < 0.584 => 0.,
            _ => 0.65,
        };
        let shadow = if a > 0. && b < 0. { 0.33 } else { 1. };
        c = mix(
            c,
            mix([255., 213., 163.], [155., 150., 252.], a + 0.47),
            shadow * opacity * (0.9 + 0.1 * (ring * 880.).sin()),
        );
    }
    let satellite = (dx + 0.61).hypot(dy + 0.16);
    if satellite < 0.046 {
        c = mix(
            [42., 28., 86.],
            [255., 145., 120.],
            (satellite - 0.04) * 160. - (dy + 0.16) * 7.,
        );
    }
    c
}

fn lagoon(x: f64, y: f64) -> Rgb {
    let mut c = ramp(
        y,
        &[
            (0., [7., 19., 55.]),
            (0.62, [12., 78., 114.]),
            (1., [0., 180., 173.]),
        ],
    );
    let foam = [175., 255., 228.];
    for i in 0..6 {
        let n = i as f64;
        let phase = (x * 1.34 + n * 0.138) * PI;
        let crest = 0.18 + n * 0.14 + (phase + 0.42).sin() * 0.21 + (phase * 1.6).sin() * 0.045;
        let v = y - crest;
        let intensity = 0.43 + 0.34 * (phase + 0.65).cos();
        c = mix(c, foam, 0.22 * intensity * (-v.abs() * 35.).exp());
        if v > 0. {
            let color = mix([9., 79., 164.], [0., 225., 178.], 0.5 + 0.48 * phase.cos());
            let shade = mix(color, [5., 14., 52.], 1. - (-v * (5. + n)).exp());
            c = mix(c, shade, 0.86);
            c = mix(
                c,
                foam,
                intensity * ((-v * 30.).exp() + 0.3 * (-v * 555.).exp()),
            );
        }
    }
    c
}

fn png(name: &str, width: usize, height: usize, pixels: &[u8]) {
    let file = fs::File::create(format!("assets/wallpapers/{name}.png")).unwrap();
    let mut encoder = png::Encoder::new(file, width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_compression(png::Compression::Best);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(pixels)
        .unwrap();
}

fn assets() {
    let mut cards = Vec::new();
    for theme in [DARK, LIGHT] {
        for preset in Wallpaper::ALL.into_iter().filter(|w| w.png().is_none()) {
            let mut p = Painter::new();
            p.begin_frame(96, 60, 1., theme.surface_base);
            let screen = p.screen;
            wallpaper::draw(&mut p, &theme, preset, screen, false);
            p.end_frame();
            let mut buf = vec![0; 96 * 60];
            rasterize_range(
                p.frame(),
                &p.fonts.atlas,
                0,
                p.frame().instances.len(),
                &mut buf,
                96,
                60,
            );
            for px in buf {
                cards.extend_from_slice(&px.to_be_bytes()[1..]);
            }
        }
    }
    fs::write("assets/wallpapers/previews/procedural.rgb", cards).unwrap();

    // A single 32-bit, bottom-up DIB in an ICO directory.
    let mut p = Painter::new();
    p.begin_frame(64, 64, 1., DARK.surface_base);
    let center = p.screen.center();
    logo::draw(&mut p, center, 44., &DARK, -0.45, 1.);
    p.end_frame();
    let mut buf = vec![0; 64 * 64];
    rasterize_range(
        p.frame(),
        &p.fonts.atlas,
        0,
        p.frame().instances.len(),
        &mut buf,
        64,
        64,
    );
    let mut ico = vec![0, 0, 1, 0, 1, 0, 64, 64, 0, 0, 1, 0, 32, 0];
    for word in [
        40u32 + 64 * 64 * 4 + 64 * 8,
        22,
        40,
        64,
        128,
        0x00200001,
        0,
        64 * 64 * 4,
        0,
        0,
        0,
        0,
    ] {
        ico.extend(word.to_le_bytes());
    }
    for row in buf.chunks_exact(64).rev() {
        for px in row {
            ico.extend((0xff000000 | px).to_le_bytes());
        }
    }
    ico.resize(ico.len() + 64 * 8, 0);
    fs::write("assets/icons/orbita.ico", ico).unwrap();
}

fn main() {
    assets();
    for (name, scene) in [
        ("dawn", dawn as fn(f64, f64) -> Rgb),
        ("orbit", orbit),
        ("lagoon", lagoon),
    ] {
        let mut out = Vec::with_capacity(W * H * 3);
        let mut bins = vec![[0u32; 3]; 96 * 60];
        for y in 0..H {
            for x in 0..W {
                let rgb = scene((x as f64 + 0.5) / W as f64, (y as f64 + 0.5) / H as f64);
                for (i, value) in rgb.into_iter().enumerate() {
                    let component = value.round() as u8;
                    out.push(component);
                    bins[y / 18 * 96 + x / 20][i] += u32::from(component);
                }
            }
        }
        png(name, W, H, &out);
        let thumb: Vec<_> = bins
            .into_iter()
            .flatten()
            .map(|n| ((n + 180) / 360) as u8)
            .collect();
        png(&format!("previews/{name}"), 96, 60, &thumb);
    }
}
