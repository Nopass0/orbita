//! Local CPU time for a key event up to composed pixels on the same host.
//!
//! cargo run --release -p orbita-ui --example app_input_probe -- calculator editor editor-lines editor-long terminal terminal-log
//!
//! The optional calculator-style sample applies a real CSS draft through
//! the terminal. This is a demo filesystem. Guest I/O and scanout are excluded.
//! Set ORBITA_PROBE_VERIFY=1 to check a subset of frames against full rasterization
//! and print their damage rectangles. Use a separate run when collecting timings.
use orbita_ui::{
    Desktop, FrameInput, Key, KeyEvent, Modifiers, apps::AppKind, gfx::soft::SoftRenderer,
    system::ShellPort,
};
use std::{hint::black_box, time::Instant};

const W: u32 = 1920;
const H: u32 = 1080;
const SAMPLES: usize = 100;

struct Probe {
    verify: bool,
    desktop: Desktop,
    frame: FrameInput,
    raster: SoftRenderer,
    pixels: Vec<u32>,
}

impl Probe {
    fn new() -> Self {
        let mut desktop = Desktop::new(Box::new(ShellPort::demo("Orbita", "Software")));
        desktop.prepare_initial_background();
        let frame = FrameInput {
            width: W,
            height: H,
            scale: 1.,
            ..Default::default()
        };
        let mut p = Self {
            verify: std::env::var_os("ORBITA_PROBE_VERIFY").is_some(),
            desktop,
            frame,
            raster: SoftRenderer::new(W, H),
            pixels: vec![0; (W * H) as usize],
        };
        p.draw("", None);
        p.frame.time = 9.;
        p.draw("", None);
        p
    }

    fn draw(&mut self, text: &str, key: Option<Key>) -> (u128, u128, bool) {
        self.frame.time += 0.05;
        self.frame.text.clear();
        self.frame.text.push_str(text);
        self.frame.keys.clear();
        if let Some(key) = key {
            self.frame.keys.push(KeyEvent {
                key,
                mods: Modifiers::default(),
                down: true,
            });
        }
        let start = Instant::now();
        self.desktop.frame_without_cursor(&self.frame);
        let ui = start.elapsed().as_nanos();
        let p = &self.desktop.ui.p;
        let damage = self
            .raster
            .render(p.frame(), &p.fonts.atlas, &mut self.pixels, W as usize);
        let duration = start.elapsed().as_nanos();
        if self.verify && (self.frame.time * 20.).round() as usize % 19 == 0 {
            let mut full = vec![0; (W * H) as usize];
            let mut check = SoftRenderer::new(W, H);
            check.render(p.frame(), &p.fonts.atlas, &mut full, W as usize);
            eprintln!(
                "t={:.2} cpu={:.2} ms damage={:?}",
                self.frame.time,
                duration as f64 / 1e6,
                damage
            );
            if let Some(i) = full.iter().zip(&self.pixels).position(|(x, y)| x != y) {
                panic!(
                    "pixel mismatch at ({}, {}) expected={:08x} actual={:08x}",
                    i % W as usize,
                    i / W as usize,
                    full[i],
                    self.pixels[i]
                );
            }
        }
        (ui, duration, !black_box(damage).is_empty())
    }

    fn settle(&mut self) {
        for _ in 0..12 {
            self.draw("", None);
        }
    }
}

fn main() {
    let mut apps: Vec<_> = std::env::args().skip(1).collect();
    if apps.is_empty() {
        apps.push("calculator".into());
    }
    for app in &apps {
        let mut p = Probe::new();
        let skin = app == "calculator-style";
        let mut css = String::new();
        let path = "/home/user/Interface/calculator.css";
        if skin {
            p.desktop.open(AppKind::Terminal, None);
            p.settle();
            p.draw("ui calculator edit", Some(Key::Enter));
            p.settle();
            css = String::from_utf8(p.desktop.sys.read_file(path).expect("export CSS")).unwrap();
            assert!(css.contains("--key-radius: 7px;"));
            p.desktop.open_at(
                AppKind::Calculator,
                None,
                orbita_ui::Rect::new(120., 180., 384., 566.),
                false,
            );
            p.settle();
            p.desktop.open_at(
                AppKind::Terminal,
                None,
                orbita_ui::Rect::new(1010., 160., 760., 506.),
                false,
            );
        } else if app == "terminal-log" {
            use orbita_ui::apps::{
                App,
                terminal::{Line, Tone},
            };
            p.desktop.open(AppKind::Terminal, None);
            p.settle();
            let App::Terminal(session) = &mut p.desktop.windows.last_mut().unwrap().app else {
                unreachable!()
            };
            for i in 0..1980 {
                let text = format!(
                    "{i:04} [check] {}",
                    "Список каталогов в /home/user — ok   ".repeat(5)
                );
                session.lines.push(Line {
                    text,
                    tone: Tone::Normal,
                    cwd: String::new(),
                });
            }
        } else if matches!(app.as_str(), "editor-lines" | "editor-long") {
            p.desktop.open(AppKind::Editor, None);
            p.settle();
            let sample = if app == "editor-lines" {
                "Пример документа в Orbita OS\n".repeat(8_000)
            } else {
                "Хранение и ввод Ω ".repeat(12_000)
            };
            p.draw(&sample, None);
            assert!(matches!(&p.desktop.windows.last().unwrap().app,
                orbita_ui::apps::App::Editor(e) if e.cur.0 == 8000 || e.cur.1 > 200_000));
        } else {
            let kind = AppKind::from_key(app).expect("known application");
            p.desktop.open(kind, None);
        }
        p.settle();
        let (mut input, mut total) = (Vec::with_capacity(SAMPLES), Vec::with_capacity(SAMPLES));
        for n in 0..(SAMPLES + 10) {
            let (ui, pixels, dirty) = if skin {
                let radius = if n % 2 == 0 { "24px" } else { "7px" };
                let content =
                    css.replace("--key-radius: 7px;", &format!("--key-radius: {radius};"));
                p.desktop.sys.write_file(path, content.as_bytes()).unwrap();
                let old = p
                    .desktop
                    .sys
                    .read_file("/home/user/Interface/.calculator-v1")
                    .ok();
                // App requests are committed after painting. Include the next
                // composition, and independently check a corner of the first key.
                let corner = |pixels: &[u32]| {
                    (390..460)
                        .flat_map(|y| &pixels[y * W as usize + 128..y * W as usize + 150])
                        .fold(0u64, |hash, &pixel| hash.rotate_left(1) ^ u64::from(pixel))
                };
                let before = corner(&p.pixels);
                let a = p.draw("ui calculator reload", Some(Key::Enter));
                let b = p.draw("", None);
                let timing = (a.0 + b.0, a.1 + b.1, a.2 && b.2);
                assert_ne!(before, corner(&p.pixels), "unchanged visible keypad");
                let applied = p
                    .desktop
                    .sys
                    .read_file("/home/user/Interface/.calculator-v1")
                    .expect("applied CSS");
                assert_ne!(old.as_ref(), Some(&applied));
                timing
            } else if n % 2 == 0 {
                p.draw("7", None)
            } else {
                p.draw("", Some(Key::Backspace))
            };
            assert!(dirty, "{app} event {n} did not change the frame");
            if n >= 10 {
                input.push(ui);
                total.push(pixels);
            }
        }
        input.sort_unstable();
        total.sort_unstable();
        let format = |v: &[u128]| {
            format!(
                "p50={:.3} p95={:.3}",
                v[49] as f64 / 1e6,
                v[94] as f64 / 1e6
            )
        };
        println!(
            "{app} samples={SAMPLES} ui_ms {} with_pixels_ms {}",
            format(&input),
            format(&total)
        );
    }
}
