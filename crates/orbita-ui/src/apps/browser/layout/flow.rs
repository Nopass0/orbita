//! A line box is shared by adjacent styled text runs. The exact same line
//! breaker supplies intrinsic measurements and final fragment positions.
use super::{Fragment, Problem, Rect, Vec2};
use crate::{apps::browser::document::Span, gfx::text::Fonts};
use alloc::vec::Vec;
use core::ops::Range;
use taffy::{geometry::Size, style::AvailableSpace};

const FRAGMENTS: usize = 8192;
const ADVANCES: usize = 512 * 1024;
const MEASURE_WORK: usize = 8 * 1024 * 1024;

struct Run {
    offsets: Vec<f32>,
    min_content: f32,
}

pub(super) struct Lines<'a> {
    spans: &'a [Span],
    metrics: Vec<Run>,
    budget: usize,
}

impl<'a> Lines<'a> {
    pub fn new(spans: &'a [Span], fonts: &mut Fonts) -> Result<Self, Problem> {
        let mut metrics = Vec::with_capacity(spans.len());
        let mut remaining = ADVANCES;
        for span in spans {
            remaining = remaining
                .checked_sub(span.content.len())
                .ok_or(Problem::Limit)?;
            let offsets = if span.style.symbol.is_some() {
                // A native icon occupies its own em box. Measuring the
                // missing private glyph would use a question mark's width.
                alloc::vec![0., span.style.text.size * 1.25]
            } else {
                let mut offsets = fonts.caret_positions(&span.style.text, &span.content);
                if span.style.alt_text {
                    let advance = super::alt_width(span.style.text.size);
                    for x in offsets.iter_mut().skip(1) {
                        *x += advance;
                    }
                }
                offsets
            };
            let mut first = 0;
            let mut min_content = 0_f32;
            for (idx, c) in span.content.chars().enumerate() {
                if c.is_ascii_whitespace() {
                    min_content = min_content.max(offsets[idx + 1] - offsets[first]);
                    first = idx + 1;
                }
            }
            min_content = min_content.max(offsets[offsets.len() - 1] - offsets[first]);
            metrics.push(Run {
                offsets,
                min_content,
            });
        }
        Ok(Self {
            spans,
            metrics,
            budget: MEASURE_WORK,
        })
    }

    pub fn measure(
        &mut self,
        range: Range<usize>,
        known: Size<Option<f32>>,
        available: Size<AvailableSpace>,
    ) -> Result<Size<f32>, Problem> {
        if let Size {
            width: Some(width),
            height: Some(height),
        } = known
        {
            return Ok(Size { width, height });
        }
        let room = known.width.unwrap_or_else(|| match available.width {
            AvailableSpace::Definite(w) => w.max(1.),
            AvailableSpace::MaxContent => f32::MAX,
            AvailableSpace::MinContent => self.metrics[range.clone()]
                .iter()
                .fold(1_f32, |w, m| w.max(m.min_content)),
        });
        let measured = self.flow(range, room, Vec2::ZERO, 1., None)?;
        Ok(Size {
            width: known.width.unwrap_or(measured.width),
            height: known.height.unwrap_or(measured.height),
        })
    }

    pub fn compose(
        &mut self,
        range: Range<usize>,
        content: Rect,
        scale: f32,
        out: &mut Vec<Fragment>,
    ) -> Result<(), Problem> {
        self.flow(
            range,
            content.w,
            Vec2::new(content.x, content.y),
            scale,
            Some(out),
        )?;
        Ok(())
    }

    fn flow(
        &mut self,
        range: Range<usize>,
        width: f32,
        origin: Vec2,
        scale: f32,
        mut output: Option<&mut Vec<Fragment>>,
    ) -> Result<Size<f32>, Problem> {
        let width = width.max(1.);
        let align = self.spans[range.start].style.align;
        let mut longest = 0_f32;
        let (mut x, mut y, mut height) = (0., 0., 0_f32);
        let mut row = output.as_ref().map_or(0, |o| o.len());
        let finish = |out: &mut Vec<Fragment>, start: usize, x: f32, y: f32, height: f32| {
            let dx = origin.x + (width - x).max(0.) * align;
            for f in &mut out[start..] {
                f.bounds.x = (dx + f.bounds.x) * scale;
                f.bounds.y = (origin.y + y + (height - f.bounds.h) * 0.5) * scale;
                f.bounds.w *= scale;
                f.bounds.h *= scale;
                f.text.size *= scale;
                f.text.line *= scale;
                f.text.tracking *= scale;
            }
        };
        for idx in range {
            let span = &self.spans[idx];
            self.budget = self
                .budget
                .checked_sub(span.content.len())
                .ok_or(Problem::Limit)?;
            let text = span.style.text;
            let offsets = &self.metrics[idx].offsets;
            let (mut start, mut byte) = (0, 0);
            while byte < span.content.len() {
                let (mut end, mut next) = (start, byte);
                let mut space = None;
                let mut newline = false;
                for ch in span.content[byte..].chars() {
                    if ch == '\n' {
                        newline = true;
                        break;
                    }
                    // Taffy rounds the left and right edges independently.
                    // Keep the last glyph on its measured line across that
                    // subpixel rounding, including adjacent icon runs.
                    if !span.style.nowrap && x + offsets[end + 1] - offsets[start] > width + 0.99 {
                        if let Some(cut) = space {
                            (end, next) = cut;
                        } else if x > 0. {
                            end = start;
                            next = byte;
                        } else if end == start {
                            end += 1;
                            next += ch.len_utf8();
                        }
                        break;
                    }
                    end += 1;
                    next += ch.len_utf8();
                    if ch == ' ' || ch == '\t' || ch == '-' || ch == '\u{200b}' {
                        space = Some((end, next));
                    }
                }
                height = height.max(text.line);
                if end > start {
                    let w = (offsets[end] - offsets[start]).max(0.);
                    if let Some(out) = &mut output {
                        if out.len() >= FRAGMENTS {
                            return Err(Problem::Limit);
                        }
                        out.push(Fragment {
                            span: idx,
                            range: byte..next,
                            bounds: Rect::new(x, 0., w, text.line),
                            text,
                        });
                    }
                    x += w;
                }
                start = end + usize::from(newline);
                byte = next + usize::from(newline);
                if next < span.content.len() {
                    if let Some(out) = &mut output {
                        finish(out, row, x, y, height);
                        row = out.len();
                    }
                    longest = longest.max(x);
                    x = 0.;
                    y += height;
                    height = 0.;
                    if !span.style.pre {
                        while span.content.as_bytes().get(byte) == Some(&b' ') {
                            byte += 1;
                            start += 1;
                        }
                    }
                }
            }
        }
        if let Some(out) = output {
            finish(out, row, x, y, height);
        }
        Ok(Size {
            width: longest.max(x),
            height: y + height,
        })
    }
}
