//! Record the real phone compositor in a repeatable interaction at 60 Hz.
//! With --bgra, pipe stdout to a video encoder (480x1040 BGRA rawvideo).
//! Otherwise, only run the gestures and check state. This uses virtual time,
//! not a measurement of wall-clock frame rate.
use orbita_mobile::{Access, Battery, Devices, Direction, Radio, Registration, Sim, Source};
use orbita_ui::{
    Desktop, FrameInput, Vec2,
    gfx::soft::SoftRenderer,
    input::MouseButtons,
    system::{ShellPort, WallClock},
    tokens::ThemeMode,
};
use std::io::{self, Write};

const W: u32 = 480;
const H: u32 = 1040;
const FPS: usize = 60;

struct Recording<W> {
    desktop: Desktop,
    output: W,
    input: FrameInput,
    renderer: SoftRenderer,
    pixels: Vec<u32>,
    bgra: Vec<u8>,
    frame: usize,
    write_pixels: bool,
}

impl<T: Write> Recording<T> {
    fn new(output: T, write_pixels: bool) -> Self {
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
        system.set_devices(Devices {
            battery: Some(Battery {
                percent: 87,
                direction: Direction::Discharging,
                millivolts: None,
                capacity_mah: None,
                source: Source::Simulated,
            }),
            radio: Some(Radio {
                simulated: true,
                sim: Sim::Ready,
                registration: Registration::Home,
                access: Access::Lte,
                dbm: Some(-81),
                ..Default::default()
            }),
            ..Default::default()
        });
        let mut desktop = Desktop::new(Box::new(system));
        desktop.settings.mode = ThemeMode::Light;
        desktop.enable_phone();
        desktop.prepare_initial_background();
        let input = FrameInput {
            width: W,
            height: H,
            scale: 1.,
            ..Default::default()
        };
        desktop.frame_without_cursor(&input);
        Self {
            desktop,
            input,
            output,
            frame: 0,
            write_pixels,
            renderer: SoftRenderer::new(W, H),
            pixels: vec![0; (W * H) as usize],
            bgra: vec![0; (W * H * 4) as usize],
        }
    }

    fn advance(&mut self, frames: usize) -> io::Result<()> {
        for _ in 0..frames {
            self.input.time = 9. + self.frame as f64 / FPS as f64;
            self.desktop.frame_without_cursor(&self.input);
            let painter = &self.desktop.ui.p;
            let changed = self.renderer.render(
                painter.frame(),
                &painter.fonts.atlas,
                &mut self.pixels,
                W as usize,
            );
            if self.write_pixels {
                if self.frame == 0 || !changed.is_empty() {
                    for (dst, pixel) in self.bgra.chunks_exact_mut(4).zip(&self.pixels) {
                        dst.copy_from_slice(&(*pixel | 0xff000000).to_le_bytes());
                    }
                }
                self.output.write_all(&self.bgra)?;
            }
            self.frame += 1;
        }
        Ok(())
    }

    fn press(&mut self, x: f32, y: f32, frames: usize) -> io::Result<()> {
        self.input.mouse = Some(Vec2::new(x, y));
        self.input.buttons = MouseButtons(0);
        self.advance(1)?;
        self.input.buttons = MouseButtons(MouseButtons::LEFT);
        self.advance(frames)
    }

    fn lift(&mut self, wait: usize) -> io::Result<()> {
        self.input.buttons = MouseButtons(0);
        self.advance(1)?;
        self.input.mouse = None;
        self.advance(wait)
    }

    fn slide(&mut self, x: f32, y: f32, frames: usize) -> io::Result<()> {
        let from = self.input.mouse.unwrap();
        for n in 1..=frames {
            let u = n as f32 / frames as f32;
            let t = u * u * (3. - 2. * u);
            self.input.mouse = Some(Vec2::new(
                from.x + t * (x - from.x),
                from.y + t * (y - from.y),
            ));
            self.advance(1)?;
        }
        Ok(())
    }
}

fn main() -> io::Result<()> {
    let mut r = Recording::new(io::stdout().lock(), std::env::args().any(|s| s == "--bgra"));
    r.advance(50)?;
    r.press(441., 17., 3)?;
    r.slide(386., 820., 32)?;
    r.lift(46)?;
    assert!(r.desktop.center_open);
    r.press(103., 385., 8)?;
    r.lift(46)?;
    assert_eq!(r.desktop.settings.mode, ThemeMode::Dark);
    r.press(244., 1023., 4)?;
    r.slide(244., 351., 22)?;
    r.lift(62)?;
    assert!(!r.desktop.center_open);
    r.press(237., 706., 51)?;
    r.lift(34)?;
    r.press(188., 670., 7)?;
    r.lift(54)?;
    assert_eq!(r.desktop.settings.look.icon_style, 5);
    r.press(88., 760., 4)?;
    r.slide(390., 760., 27)?;
    r.lift(27)?;
    r.press(296., 670., 7)?;
    r.lift(45)?;
    assert_eq!(r.desktop.settings.look.icon_style, 1);
    let old = r.desktop.settings.accent;
    r.press(51., 505., 7)?;
    r.lift(34)?;
    r.press(324., 243., 15)?;
    r.slide(207., 471., 26)?;
    r.slide(122., 773., 28)?;
    r.lift(52)?;
    assert_ne!(r.desktop.settings.accent, old);
    r.press(195., 773., 5)?;
    r.slide(383., 773., 41)?;
    r.lift(26)?;
    r.press(428., 507., 5)?;
    r.lift(70)?;
    r.press(78., 360., 9)?;
    r.lift(64)?;
    r.press(226., 1028., 5)?;
    r.slide(236., 512., 19)?;
    r.lift(63)?;
    r.press(62., 13., 4)?;
    r.slide(102., 647., 27)?;
    r.lift(39)?;
    assert!(r.desktop.center_open);
    r.press(237., 1027., 3)?;
    r.slide(239., 377., 23)?;
    r.lift(58)?;
    assert!(!r.desktop.center_open);
    eprintln!(
        "{} frames at {} Hz, 480x1040, scale 1, host CPU renderer",
        r.frame, FPS
    );
    Ok(())
}
