//! Reproducible desktop screenshots through the production CPU renderer.
//!
//! `cargo run --locked -p orbita-ui --example window_controls -- target/chrome dark max window caption bottom hidden dock hover`
//! Each state starts with a separate in-memory profile and deterministic clock.
use orbita_ui::{
    Desktop, FrameInput, Vec2, apps::AppKind, gfx::soft::SoftRenderer, tokens::ThemeMode,
};
use std::{fs, io::BufWriter, path::Path};

const LAYOUT: &str = include_str!("../../../assets/ui/shell/layout.html");
const CSS: &str = include_str!("../../../assets/ui/shell/style.css");
const W: u32 = 1280;
const H: u32 = 800;

#[cfg(feature = "system")]
fn new_desktop() -> Desktop {
    use orbita_ui::system::{ShellPort, WallClock};
    let mut system = ShellPort::demo("Orbita", "Software");
    system.set_clock(|| {
        Some(WallClock {
            year: 2026,
            month: 12,
            day: 24,
            weekday: 3,
            hour: 9,
            minute: 41,
            second: 22,
        })
    });
    Desktop::new(Box::new(system))
}

#[cfg(not(feature = "system"))]
fn new_desktop() -> Desktop {
    Desktop::new(orbita_ui::system::DemoSystem::boxed())
}

fn render(dir: &Path, mode: ThemeMode, name: &str) {
    let mut d = new_desktop();
    d.settings.mode = mode;
    d.settings.auto_hide = false;
    d.settings.bottom = name == "bottom";
    d.settings.magnify = true;
    let mut input = FrameInput {
        width: W,
        height: H,
        time: 1.,
        scale: 1.,
        fps: 60.,
        ..Default::default()
    };
    d.frame_without_cursor(&input);
    let kind = match name {
        "editor" => AppKind::Editor,
        "settings" => AppKind::Settings,
        "browser" => AppKind::Browser,
        "max" | "window" | "caption" | "bottom" | "hidden" | "hover" | "dock" | "menu" => {
            AppKind::Files
        }
        _ => panic!("unknown state {name}"),
    };
    if name == "hidden" {
        assert!(d.replace_shell_design(
            LAYOUT,
            &CSS.replace("#panel { display: flex", "#panel { display: none")
        ));
    }
    if name == "caption" {
        assert!(d.replace_shell_design(
            LAYOUT,
            &CSS.replace(".caption { display: none", ".caption { display: flex")
        ));
    }
    let win = d.open(kind, None);
    if !matches!(name, "window" | "dock") {
        d.toggle_maximize(win);
    }
    for time in [1.2, 1.7, 4.5, 8., 9.] {
        input.time = time;
        d.frame_without_cursor(&input);
    }
    if name == "menu" {
        d.toggle_launcher();
    }
    input.mouse = match name {
        "dock" => Some(Vec2::new(483., 753.)),
        "hover" => Some(Vec2::new(1249., 20.)),
        _ => None,
    };
    for time in [9.1, 9.14, 9.20, 9.30] {
        input.time = time;
        d.frame_without_cursor(&input);
    }
    if name == "menu" {
        input.time = 10.0;
        d.frame_without_cursor(&input);
    }
    let mut painter = SoftRenderer::new(W, H);
    let mut pixels = vec![0; (W * H) as usize];
    let p = &d.ui.p;
    painter.render(p.frame(), &p.fonts.atlas, &mut pixels, W as usize);
    let path = dir.join(format!("{name}.png"));
    let rgb: Vec<u8> = pixels
        .into_iter()
        .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, p as u8])
        .collect();
    let mut out = png::Encoder::new(BufWriter::new(fs::File::create(&path).unwrap()), W, H);
    out.set_color(png::ColorType::Rgb);
    out.set_depth(png::BitDepth::Eight);
    out.write_header().unwrap().write_image_data(&rgb).unwrap();
    println!("{}", path.display());
}

fn main() {
    let mut args = std::env::args().skip(1);
    let folder = args.next().expect("output directory");
    let dir = Path::new(&folder);
    fs::create_dir_all(dir).unwrap();
    let mode = match args.next().as_deref() {
        Some("light") => ThemeMode::Light,
        Some("dark") => ThemeMode::Dark,
        _ => panic!("choose light or dark"),
    };
    for state in args {
        render(dir, mode, &state);
    }
}
