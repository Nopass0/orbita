//! Record the real phone compositor in a repeatable interaction at 60 Hz.
//! With --bgra, pipe stdout to a video encoder (480x1040 BGRA rawvideo).
//! --timings reports measured host work per changed frame, without encoding.
//! --thread-time on Linux measures only the rendering thread's CPU time.
//! Compare it with --timings (elapsed time). Neither includes video encoding.
//! --tasks selects the app switcher, including dismissal and resuming a live window.
//! --check exercises input and state only when no pixels/timings are needed.
//! Gesture positions use virtual time. No refresh-rate claim is made.
use orbita_mobile::{Access, Battery, Devices, Direction, Radio, Registration, Sim, Source};
use orbita_ui::{
    Desktop, FrameInput, Vec2,
    gfx::soft::SoftRenderer,
    input::MouseButtons,
    system::{ShellPort, WallClock},
    tokens::ThemeMode,
};
use std::io::{self, Write};
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
enum Clock {
    Elapsed(Instant),
    #[cfg(target_os = "linux")]
    Thread,
}

impl Clock {
    fn selected() -> Self {
        if std::env::args().any(|arg| arg == "--thread-time") {
            #[cfg(target_os = "linux")]
            {
                eprintln!("clock=thread-cpu (excludes descheduling)");
                return Self::Thread;
            }
            #[cfg(not(target_os = "linux"))]
            panic!("--thread-time requires Linux, use --timings for elapsed time");
        }
        if std::env::args().any(|arg| arg == "--timings") {
            eprintln!("clock=elapsed");
        }
        Self::Elapsed(Instant::now())
    }

    fn now(self) -> Duration {
        match self {
            Self::Elapsed(origin) => origin.elapsed(),
            #[cfg(target_os = "linux")]
            Self::Thread => {
                let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
                // SAFETY: t is valid writable storage for the host libc ABI.
                // This call is confined to the Linux benchmark binary.
                let code = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
                assert_eq!(code, 0, "thread clock unavailable");
                Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
            }
        }
    }
}

#[derive(Default)]
struct Timings {
    samples: Vec<[Duration; 2]>,
    stage: &'static str,
    still: usize,
}

impl Timings {
    fn report(&mut self, end: usize) {
        let count = self.samples.len();
        if count == 0 {
            self.still = 0;
            return;
        }
        let first = end - count - self.still;
        let mut ui = self.samples.iter().map(|[ui, _]| *ui).collect::<Vec<_>>();
        let mut cpu = self.samples.iter().map(|[_, cpu]| *cpu).collect::<Vec<_>>();
        let mut total = self
            .samples
            .iter()
            .map(|[ui, cpu]| *ui + *cpu)
            .collect::<Vec<_>>();
        let slow = total
            .iter()
            .filter(|t| t.as_secs_f64() * FPS as f64 > 1.)
            .count();
        let stats = |values: &mut [Duration]| {
            values.sort_unstable();
            let ms = |p: usize| values[(count * p).div_ceil(100) - 1].as_secs_f64() * 1000.;
            format!("{:.3}/{:.3}/{:.3}", ms(50), ms(95), ms(100))
        };
        eprintln!(
            "{} frames={first}..{end} changed={count} still={} over16.67={slow} ms p50/p95/max ui={} raster={} total={}",
            self.stage,
            self.still,
            stats(&mut ui),
            stats(&mut cpu),
            stats(&mut total)
        );
        self.samples.clear();
        self.still = 0;
    }
}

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
    clock: Clock,
    timings: Option<Timings>,
    check_only: bool,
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
            check_only: !write_pixels && std::env::args().any(|arg| arg == "--check"),
            clock: Clock::selected(),
            timings: std::env::args()
                .any(|arg| matches!(arg.as_str(), "--thread-time" | "--timings"))
                .then(|| Timings {
                    stage: "first-home",
                    samples: Vec::with_capacity(1024),
                    ..Default::default()
                }),
            renderer: SoftRenderer::new(W, H),
            pixels: vec![0; (W * H) as usize],
            bgra: vec![0; (W * H * 4) as usize],
        }
    }

    fn stage(&mut self, next: &'static str) {
        if let Some(timings) = self.timings.as_mut() {
            timings.report(self.frame);
            timings.stage = next;
        }
    }

    fn advance(&mut self, frames: usize) -> io::Result<()> {
        for _ in 0..frames {
            self.input.time = 9. + self.frame as f64 / FPS as f64;
            let start = self.timings.as_ref().map(|_| self.clock.now());
            self.desktop.frame_without_cursor(&self.input);
            if self.check_only && self.timings.is_none() {
                self.frame += 1;
                continue;
            }
            let raster = start.map(|_| self.clock.now());
            let painter = &self.desktop.ui.p;
            let changed = self.renderer.render(
                painter.frame(),
                &painter.fonts.atlas,
                &mut self.pixels,
                W as usize,
            );
            if let (Some(stats), Some(start), Some(raster)) = (&mut self.timings, start, raster) {
                let done = self.clock.now();
                if changed.is_empty() {
                    stats.still += 1;
                } else {
                    stats.samples.push([raster - start, done - raster]);
                }
            }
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

fn tasks(r: &mut Recording<impl Write>) -> io::Result<()> {
    use orbita_ui::apps::AppKind;
    r.advance(33)?;
    let mut prior = Vec::new();
    for (kind, x, y) in [
        (AppKind::Browser, 77., 357.),
        (AppKind::Calculator, 76., 474.),
        (AppKind::About, 398., 921.),
    ] {
        r.stage("tasks-launch");
        r.press(x, y, 5)?;
        r.lift(43)?;
        let top = r.desktop.windows.last().expect("foreground app");
        assert_eq!(top.kind(), kind);
        assert_eq!(r.desktop.focused, Some(top.id));
        prior.push(top.id);
        if kind != AppKind::About {
            r.stage("tasks-home");
            r.press(240., 1026., 3)?;
            r.slide(240., 735., 13)?;
            r.lift(28)?;
            assert!(r.desktop.focused.is_none());
        }
    }
    r.stage("tasks-lift");
    r.press(240., 1026., 4)?;
    r.slide(240., 698., 19)?;
    r.advance(20)?;
    r.lift(38)?;
    assert!(r.desktop.focused.is_none());
    r.stage("tasks-pan");
    r.press(85., 503., 4)?;
    r.slide(343., 508., 19)?;
    r.lift(35)?;
    r.stage("tasks-close");
    r.press(236., 608., 5)?;
    r.slide(239., 337., 17)?;
    r.lift(47)?;
    assert_eq!(r.desktop.windows.iter().map(|w| w.id).collect::<Vec<_>>(), [prior[0], prior[2]]);
    r.stage("tasks-resume");
    r.press(231., 486., 6)?;
    r.lift(47)?;
    assert_eq!(r.desktop.focused, Some(prior[0]));
    r.stage("end");
    eprintln!("{} steps at {} Hz, 480x1040, scale 1, three windows, middle closed, first resumed", r.frame, FPS);
    Ok(())
}

fn main() -> io::Result<()> {
    let mut r = Recording::new(io::stdout().lock(), std::env::args().any(|s| s == "--bgra"));
    if std::env::args().any(|s| s == "--tasks") {
        return tasks(&mut r);
    }
    r.advance(50)?;
    r.stage("find-open");
    r.press(240., 845., 6)?;
    r.lift(45)?;
    r.stage("find-query");
    // Feed the localized keyboard text through the same editor as a
    // hardware keyboard, then close search with the circular control.
    for c in "бра".chars() {
        r.input.text.push(c);
        r.advance(1)?;
        r.input.text.clear();
        r.advance(10)?;
    }
    r.advance(26)?;
    r.stage("find-close");
    r.press(438., 704., 6)?;
    r.lift(43)?;
    assert!(r.desktop.windows.is_empty());
    r.stage("controls-theme");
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
    r.stage("style-glass");
    r.press(237., 706., 51)?;
    r.lift(34)?;
    // Slide the selection through the samples without applying intermediate
    // settings. Lift on Clear, cancel a second drag beyond the selector.
    let initial = r.desktop.settings.look.icon_style;
    r.press(88., 670., 7)?;
    r.slide(188., 670., 21)?;
    assert_eq!(r.desktop.settings.look.icon_style, initial);
    r.lift(54)?;
    assert_eq!(r.desktop.settings.look.icon_style, 5);
    r.press(88., 760., 4)?;
    r.slide(390., 760., 27)?;
    r.lift(27)?;
    r.press(188., 670., 5)?;
    r.slide(296., 670., 21)?;
    r.slide(343., 749., 8)?;
    r.lift(25)?;
    assert_eq!(r.desktop.settings.look.icon_style, 5);
    r.press(188., 670., 5)?;
    r.slide(296., 670., 20)?;
    r.lift(45)?;
    assert_eq!(r.desktop.settings.look.icon_style, 1);
    r.stage("wallpaper-picker");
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
    r.stage("labels");
    r.press(95., 507., 6)?;
    r.lift(40)?;
    assert!(r.desktop.settings.look.hide_phone_labels);
    r.press(428., 507., 5)?;
    r.lift(70)?;
    r.stage("browser");
    r.press(78., 360., 9)?;
    r.lift(64)?;
    r.press(226., 1028., 5)?;
    r.slide(236., 512., 19)?;
    r.lift(63)?;
    r.stage("notifications");
    r.press(62., 13., 4)?;
    r.slide(102., 647., 27)?;
    r.lift(39)?;
    assert!(r.desktop.center_open);
    r.press(237., 1027., 3)?;
    r.slide(239., 377., 23)?;
    r.lift(58)?;
    assert!(!r.desktop.center_open);
    r.stage("end");
    eprintln!(
        "{} steps at {} Hz, 480x1040, scale 1, {}",
        r.frame,
        FPS,
        if r.check_only && r.timings.is_none() {
            "UI state only"
        } else {
            "host CPU renderer"
        }
    );
    Ok(())
}
