//! Read-only desktop data. Only a visible meter samples host data. Updating
//! its watched label invalidates the snapshot, so a paused app keeps its chart.
use super::{AppCx, Color, Rect};
use crate::{
    gfx::Paint,
    shell::Stats,
    tokens::{TextStyle, text},
};
use alloc::{boxed::Box, format, string::String};
use orbita_abi::appearance::Language;

pub(super) struct Meter {
    frames: bool,
    pub watch: String,
    sample: Option<Box<Sample>>,
}

struct Sample {
    stats: Stats,
    gpu: String,
    language: Option<Language>,
    details: String,
    caption: String,
}

impl Sample {
    fn localize_frames(&mut self, language: Language) {
        if self.language == Some(language) {
            return;
        }
        let s = &self.stats;
        let ms = language.text("мс", "ms");
        self.caption = format!(
            "{:.0} {} · CPU {:.2} {ms} · {} {:.2} {ms}",
            s.fps,
            language.text("обн/с", "FPS"),
            s.cpu_ms,
            language.text("Рендер", "Render"),
            s.gpu_ms
        );
        self.details = format!(
            "{} · {} {} · {} {}",
            self.gpu,
            language.text("примитивы", "primitives"),
            s.instances,
            language.text("размытия", "blur"),
            s.batches
        );
        self.language = Some(language);
    }
}

impl Meter {
    pub fn new(kind: &str, watch: &str) -> Option<Self> {
        let frames = match kind {
            "frames" => true,
            "display" => false,
            _ => return None,
        };
        Some(Self {
            frames,
            watch: watch.into(),
            sample: None,
        })
    }

    pub fn invalidate(&mut self, id: &str) {
        if self.watch == id {
            self.sample = None;
        }
    }

    pub fn draw(&mut self, cx: &mut AppCx, r: Rect, color: Color, size: f32) {
        if r.is_empty() {
            return;
        }
        let frame = self.frames;
        let sample = self.sample.get_or_insert_with(|| {
            let info = cx.sys.info();
            let caption = if frame {
                String::new()
            } else {
                format!("{} · {}", info.machine, info.gpu)
            };
            Box::new(Sample {
                stats: cx.stats.clone(),
                gpu: info.gpu,
                language: None,
                caption,
                details: String::new(),
            })
        });
        let line_h = (size + 3.).min(r.h * 0.5);
        let size = size.min(if frame { line_h } else { r.h });
        let style = TextStyle {
            size,
            line: size + 2.,
            ..text::LABEL_SM
        };
        // The view already clips to the scrolling window. A second clip here
        // would inherit the window radius on the meter's own narrow rectangle,
        // cropping both the first digit and the beginning of the adapter name.
        if frame {
            sample.localize_frames(cx.settings.language);
            let (top, rest) = r.split_top(line_h);
            let (graph, bottom) = rest.split_bottom(line_h);
            cx.ui.p.text_in(top, &style, &sample.caption, color, 0.);
            cx.ui.p.text_in(bottom, &style, &sample.details, color, 0.);
            let stats = &sample.stats;
            let n = stats.history.len();
            let max = stats.history.iter().copied().fold(1.0_f32, f32::max);
            let step = graph.w / n as f32;
            for i in 0..n {
                let h = graph.h * (stats.history[(stats.head + i) % n] / max).clamp(0., 1.);
                if h > 0. {
                    let x = graph.x + step * i as f32;
                    let bar = Rect::new(x, graph.bottom() - h, step.max(1.).min(graph.right() - x), h);
                    cx.ui.p.rect(bar, 0., Paint::Solid(cx.ui.theme.accent_text));
                }
            }
        } else {
            cx.ui.p.text_in(r, &style, &sample.caption, color, 0.);
        }
        if cx.ui.hovering(r) {
            cx.ui
                .show_tooltip(if frame { &sample.details } else { &sample.caption }, r);
        }
    }
}

#[cfg(all(test, feature = "system"))]
#[test]
fn monitor_graph_keeps_complete_labels_in_a_rounded_guest_window() {
    use crate::{FrameInput, gfx::soft::SoftRenderer, shell::Settings, system::ShellPort, ui::Ui};
    use alloc::{vec, vec::Vec};

    let mut meter = Meter::new("frames", "updates").unwrap();
    let mut ui = Ui::new();
    let mut sys = ShellPort::demo("x86_64 UEFI", "UEFI GOP");
    let mut stats = Stats {
        fps: 2.,
        cpu_ms: 0.96,
        gpu_ms: 102.29,
        instances: 2030,
        batches: 3,
        ..Default::default()
    };
    stats.history.fill(2.);
    // The 360 x 420 desktop window leaves a 312px line after root and meter padding.
    let rect = Rect::new(24., 36., 312., 46.);
    for language in [Language::Russian, Language::English] {
        let mut settings = Settings {
            language,
            ..Default::default()
        };
        for scale in [1, 2] {
            let (width, height) = (360 * scale, 102 * scale);
            let mut render = |radius| {
                ui.begin(&FrameInput {
                    width,
                    height,
                    scale: scale as f32,
                    ..Default::default()
                });
                ui.push_clip(ui.screen(), radius);
                meter.draw(
                    &mut AppCx {
                        ui: &mut ui,
                        sys: &mut sys,
                        focused: true,
                        wid: 42,
                        requests: &mut Vec::new(),
                        settings: &mut settings,
                        stats: &stats,
                    },
                    rect,
                    Color::WHITE,
                    11.,
                );
                ui.pop_clip();
                ui.end();
                ui.p.end_frame();
                let mut pixels = vec![0; (width * height) as usize];
                SoftRenderer::new(width, height).render(
                    ui.p.frame(),
                    &ui.p.fonts.atlas,
                    &mut pixels,
                    width as usize,
                );
                pixels
            };
            let plain = render(0.);
            let rounded = render(20.);
            let lost = plain.iter().zip(&rounded).filter(|(a, b)| a != b).count();
            assert_eq!(lost, 0, "{language:?}, {scale}x");
            let sample = meter.sample.as_ref().unwrap();
            assert!(sample.caption.starts_with(language.text("2 обн/с", "2 FPS")));
            assert!(sample.caption.contains("0.96") && sample.caption.contains("102.29"));
            assert!(sample.details.starts_with("UEFI GOP"));
            assert!(sample.details.contains("2030") && sample.details.ends_with(" 3"));
            let style = TextStyle {
                size: 11.,
                line: 13.,
                ..text::LABEL_SM
            };
            for line in [&sample.caption, &sample.details] {
                assert!(ui.p.measure(&style, line) <= rect.w, "{line}");
            }
        }
    }
}
