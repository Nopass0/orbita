//! Immutable line geometry measured once per document, width or font change.
//! Scrolling visits only the visible pieces. No URL or HTML parsing here.
mod containers;
use super::*;
use crate::gfx::text::Face;
use crate::{
    Color,
    tokens::{self, TextStyle, Theme, text},
    ui::Ui,
};
use containers::{Containers, Decoration};
use core::ops::Range;
use document::TextAppearance;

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
    pub scale: f32,
    pub author: bool,
    web_padding: f32,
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
        Self {
            metrics,
            ink,
            scale,
            author: false,
            web_padding: 0.,
        }
    }
    /// Switch only the document layer to web styles. The toolbar, search
    /// controls and inspector never inherit untrusted page colors.
    pub fn web(
        &mut self,
        panel: &Panel<Action>,
        ui: &Ui,
        page: &Page,
        reader: bool,
    ) -> Option<Color> {
        if reader || page.appearance.is_empty() {
            return None;
        }
        let (_, ink, pad, _) = panel.document_style("webpage", &ui.theme)?;
        let (default, _, _, _, _) = panel.document_box("webpage", &ui.theme)?;
        self.web_padding = pad * self.scale;
        self.author = true;
        for (n, color) in self.ink.iter_mut().enumerate() {
            if n != index(Role::Link) {
                *color = ink;
            }
        }
        let bg = page.appearance.canvas;
        let bg = if bg == 0 {
            default
        } else {
            let fill = Color::hex(bg);
            default.mix(fill.with_alpha(1.), fill.a)
        };
        let theme = self.document_theme(ui.theme, bg);
        if let Some((_, link, _, _)) = panel.document_style("link", &theme) {
            self.ink[index(Role::Link)] = link;
        }
        Some(bg)
    }

    pub fn document_theme(&self, shell: Theme, background: Color) -> Theme {
        if !self.author {
            shell
        } else if background.luma() > 0.5 {
            tokens::LIGHT
        } else {
            tokens::DARK
        }
    }

    pub fn hint(&self, page: &Page, run: usize) -> TextAppearance {
        if self.author {
            page.appearance.text(run)
        } else {
            TextAppearance::default()
        }
    }
    fn metrics(&self, role: Role, hint: TextAppearance) -> Metrics {
        let mut m = self.metrics[index(role)];
        if hint.size != 0 {
            let old = m.style.size;
            m.style.size = (hint.size as f32 * self.scale).clamp(6., 128.);
            m.style.line *= m.style.size / old.max(1.);
        }
        if hint.line != 0 {
            m.style.line = (hint.line as f32 * self.scale).max(m.style.size);
        }
        if hint.weight != 0 || hint.face != 0 {
            let mono = hint.face == 2
                || (hint.face == 0 && matches!(m.style.face, Face::Mono400 | Face::Mono700));
            let bold = hint.weight == 2
                || (hint.weight == 0
                    && matches!(m.style.face, Face::Sans600 | Face::Sans700 | Face::Mono700));
            m.style.face = match (mono, bold) {
                (false, false) => Face::Sans400,
                (false, true) => Face::Sans700,
                (true, false) => Face::Mono400,
                (true, true) => Face::Mono700,
            };
        }
        m
    }
    pub fn styled(&self, role: Role, hint: TextAppearance) -> (TextStyle, Color) {
        let m = self.metrics(role, hint);
        (
            m.style,
            if hint.ink == 0 {
                self.ink[index(role)]
            } else {
                Color::hex(hint.ink)
            },
        )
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
    pub decorations: Vec<Decoration>,
    key: Option<(f32, [Metrics; 11], bool, f32)>,
    line_start: usize,
    align: u8,
    width: f32,
    left: f32,
    top: f32,
    x: f32,
    line: f32,
}

impl Flow {
    pub fn image_changed(&mut self) {
        if matches!(self.key, Some((_, _, true, _))) {
            self.key = None;
        }
    }

    pub fn measure(
        &mut self,
        page: &Page,
        styles: &Styles,
        ui: &mut Ui,
        width: f32,
        pictures: Option<&Pictures>,
    ) {
        let key = Some((width, styles.metrics, styles.author, styles.web_padding));
        if key == self.key {
            return;
        }
        let paragraph = styles.metrics[0];
        let padding = if styles.author {
            styles.web_padding
        } else {
            paragraph.padding
        }
        .min(width * 0.15);
        let available = (width - 2. * padding - 8.).max(1.);
        // Limit line length in reading mode. The inspector uses zero padding
        // and can consume the entire viewport, including on a wide screen.
        let column = if !styles.author && padding > 0. {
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
        let mut boxes = Containers::new(page, styles);
        for (i, run) in page.runs.iter().enumerate() {
            boxes.advance(self, i);
            self.y.push(self.top);
            let hint = styles.hint(page, i);
            if self.line == 0. {
                self.align = hint.align;
            }
            let metrics = styles.metrics(run.role, hint);
            match run.role {
                Role::Break => self.next(0.),
                Role::Gap => self.next(default_line * 0.65),
                Role::Anchor => {}
                Role::Image if styles.author => {
                    // Text and icons share the line when possible. Fall back
                    // to one line of alt text until native dimensions arrive.
                    let image = pictures
                        .and_then(|images| images.get(&i))
                        .and_then(Option::as_ref);
                    let (w, h) = if let Some(image) = image {
                        let (w, h) = image.dimensions();
                        let scale = styles.scale.min(self.width / w as f32);
                        (w as f32 * scale, h as f32 * scale)
                    } else {
                        let line = metrics.style.line;
                        (
                            ui.p.measure(&metrics.style, &run.text)
                                .max(line)
                                .min(self.width),
                            line,
                        )
                    };
                    if self.x > 0. && self.x + w > self.width {
                        self.next(0.);
                        self.align = hint.align;
                    }
                    self.push(i, 0..run.text.len(), w, h);
                }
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
                    if !boxes.ends(i + 1)
                        && let Some(submit) =
                            page.runs.get(i + 1).filter(|r| r.role == Role::Submit)
                    {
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
                    let attached = i != 0 && self.x > 0. && page.runs[i - 1].role == Role::Field;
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
        boxes.advance(self, page.runs.len());
        self.next(0.);
        self.height = self.top + padding;
        if boxes.parallel {
            // Culling is by Y, while selection and navigation use the run
            // index. Equal-Y fragments retain their original paint order.
            self.pieces.sort_by(|a, b| a.rect.y.total_cmp(&b.rect.y));
        }
    }

    fn next(&mut self, gap: f32) {
        if self.align >= 2 && self.x > 0. && self.x < self.width {
            let shift = (self.width - self.x) * if self.align == 2 { 0.5 } else { 1. };
            for piece in &mut self.pieces[self.line_start..] {
                piece.rect.x += shift;
            }
        }
        self.line_start = self.pieces.len();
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
