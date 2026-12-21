//! Immutable line geometry measured once per document, width or font change.
//! Scrolling visits only the visible pieces. No URL or HTML parsing here.
use super::*;
use crate::{
    Color,
    tokens::{TextStyle, text},
    ui::Ui,
};
use core::ops::Range;

const STYLES: [&str; 11] = [
    "paragraph",
    "heading",
    "section",
    "strong",
    "quote",
    "code",
    "link",
    "note",
    "field",
    "submit",
    "picture",
];

fn index(role: Role) -> usize {
    match role {
        Role::Field => 8,
        Role::Submit => 9,
        Role::Image => 10,
        Role::Break | Role::Gap | Role::Anchor => 0,
        _ => role as usize,
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Metrics {
    style: TextStyle,
    padding: f32,
    height: f32,
}

pub(super) struct Styles {
    metrics: [Metrics; 11],
    ink: [Color; 11],
}

impl Styles {
    pub fn inspector(panel: &Panel<Action>, ui: &Ui) -> Self {
        let mut styles = Self::new(panel, ui, 100);
        if let Some((style, ink, _, _)) = panel.document_style("source-line", &ui.theme) {
            for entry in &mut styles.metrics {
                entry.style = style;
                entry.padding = 0.;
            }
            styles.ink[index(Role::Code)] = ink;
        }
        styles
    }

    pub fn new(panel: &Panel<Action>, ui: &Ui, zoom: i32) -> Self {
        let mut ink = [ui.theme.ink; 11];
        let scale = zoom as f32 * 0.01;
        let metrics = core::array::from_fn(|i| {
            let (mut style, color, padding, height) = panel
                .document_style(STYLES[i], &ui.theme)
                .unwrap_or((text::BODY_MD, ui.theme.ink, 0., 36.));
            style.size *= scale;
            style.line *= scale;
            ink[i] = color;
            Metrics {
                style,
                padding,
                height,
            }
        });
        Self { metrics, ink }
    }
    pub fn get(&self, role: Role) -> (TextStyle, Color) {
        let i = index(role);
        (self.metrics[i].style, self.ink[i])
    }
}

pub(super) struct Piece {
    pub run: usize,
    pub bytes: Range<usize>,
    pub rect: Rect,
}

#[derive(Default)]
pub(super) struct Flow {
    pub pieces: Vec<Piece>,
    pub height: f32,
    pub y: Vec<f32>,
    key: Option<(f32, [Metrics; 11])>,
    width: f32,
    left: f32,
    top: f32,
    x: f32,
    line: f32,
}

impl Flow {
    pub fn measure(&mut self, page: &Page, styles: &Styles, ui: &mut Ui, width: f32) {
        let key = Some((width, styles.metrics));
        if key == self.key {
            return;
        }
        let paragraph = styles.metrics[0];
        let padding = paragraph.padding.min(width * 0.15);
        let available = (width - 2. * padding - 8.).max(1.);
        // Limit line length in reading mode. The inspector uses zero padding
        // and can consume the entire viewport, including on a wide screen.
        let column = if padding > 0. {
            available.min(54. * paragraph.style.size)
        } else {
            available
        };
        let default_line = styles.metrics[0].style.line;
        *self = Self {
            key,
            width: column,
            left: padding + (available - column) * 0.5,
            top: padding,
            ..Self::default()
        };
        for (i, run) in page.runs.iter().enumerate() {
            self.y.push(self.top);
            let metrics = styles.metrics[index(run.role)];
            match run.role {
                Role::Break => self.next(0.),
                Role::Gap => self.next(default_line * 0.65),
                Role::Anchor => {}
                Role::Image => {
                    self.next(0.);
                    self.push(
                        i,
                        0..run.text.len(),
                        self.width,
                        metrics.height.min(self.width * 0.7),
                    );
                    self.next(default_line * 0.35);
                }
                Role::Field => {
                    self.next(0.);
                    let mut width = self.width;
                    if let Some(submit) = page.runs.get(i + 1).filter(|r| r.role == Role::Submit) {
                        let m = styles.metrics[index(Role::Submit)];
                        let button = (ui.p.measure(&m.style, &submit.text) + 2. * m.padding)
                            .clamp(self.width * 0.12, self.width * 0.4);
                        width -= button + default_line * 0.4;
                    }
                    self.push(i, 0..run.text.len(), width.max(1.), metrics.height.max(24.));
                    self.x += default_line * 0.4;
                    if width == self.width {
                        self.next(default_line * 0.25);
                    }
                }
                Role::Submit => {
                    let attached = i != 0 && page.runs[i - 1].role == Role::Field;
                    if !attached {
                        self.next(0.);
                    }
                    let mut width = (self.width - self.x).max(1.);
                    if !attached {
                        width = width
                            .min(ui.p.measure(&metrics.style, &run.text) + 2. * metrics.padding);
                    }
                    self.push(i, 0..run.text.len(), width, metrics.height.max(24.));
                    self.next(default_line * 0.35);
                }
                _ => self.text(i, &run.text, &metrics.style, ui, run.role == Role::Code),
            }
        }
        self.height = self.top + self.line + padding;
    }

    fn next(&mut self, gap: f32) {
        self.top += self.line + gap;
        self.x = 0.;
        self.line = 0.;
    }

    fn push(&mut self, run: usize, bytes: Range<usize>, w: f32, h: f32) {
        let rect = Rect::new(self.left + self.x, self.top, w, h);
        self.pieces.push(Piece { run, bytes, rect });
        self.line = self.line.max(h);
        self.x += w;
    }

    fn text(&mut self, run: usize, value: &str, style: &TextStyle, ui: &mut Ui, code: bool) {
        // Measure each glyph once. Keep UTF-8 byte ranges for drawing and
        // caret indices for wrapping, including long CJK strings and URLs.
        let pos = ui.p.fonts.caret_positions(style, value);
        let mut start = (0usize, 0usize);
        let mut last_space = None;
        for (i, (byte, c)) in value.char_indices().enumerate() {
            if c == '\n' {
                if byte > start.1 {
                    self.push(run, start.1..byte, pos[i] - pos[start.0], style.line);
                }
                self.line = self.line.max(style.line);
                self.next(0.);
                start = (i + 1, byte + 1);
                last_space = None;
                continue;
            }
            if self.x == 0. && c == ' ' && !code && i == start.0 {
                start = (i + 1, byte + 1);
                continue;
            }
            if self.x + pos[i + 1] - pos[start.0] > self.width {
                if let Some((col, idx)) = last_space.take() {
                    if col > start.0 {
                        self.push(run, start.1..idx, pos[col] - pos[start.0], style.line);
                    }
                    self.next(0.);
                    start = (col + 1, idx + 1);
                } else if self.x > 0. {
                    self.next(0.);
                }
                if pos[i + 1] - pos[start.0] > self.width && i > start.0 {
                    self.push(run, start.1..byte, pos[i] - pos[start.0], style.line);
                    self.next(0.);
                    start = (i, byte);
                }
            }
            if c == ' ' && !code {
                last_space = Some((i, byte));
            }
        }
        if start.1 < value.len() {
            self.push(
                run,
                start.1..value.len(),
                pos.last().copied().unwrap_or_default() - pos[start.0],
                style.line,
            );
        }
    }
}
