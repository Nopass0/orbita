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
    offsets: Range<usize>,
    single_line: Option<f32>,
    min_content: f32,
}

pub(super) struct Lines<'a> {
    spans: &'a [Span],
    metrics: Vec<Run>,
    advances: Vec<f32>,
    budget: usize,
}

impl<'a> Lines<'a> {
    pub fn new(spans: &'a [Span], fonts: &mut Fonts) -> Result<Self, Problem> {
        // Each UTF-8 byte contributes at most one advance. Bound the
        // whole allocation before requesting storage for a page.
        let bytes = spans
            .iter()
            .try_fold(0usize, |n, span| n.checked_add(span.content.len()))
            .filter(|&n| n <= ADVANCES)
            .ok_or(Problem::Limit)?;
        let mut advances = Vec::with_capacity(bytes + spans.len());
        let mut metrics = Vec::with_capacity(spans.len());
        for span in spans {
            let begin = advances.len();
            if span.style.symbol.is_some() {
                advances.extend_from_slice(&[0., span.style.text.size * 1.25]);
            } else {
                fonts.append_caret_positions(&span.style.text, &span.content, &mut advances);
                if span.style.alt_text {
                    let advance = super::alt_width(span.style.text.size);
                    for x in &mut advances[begin + 1..] {
                        *x += advance;
                    }
                }
            }
            let offsets = &advances[begin..];
            // Negative tracking can put the final caret before an earlier
            // glyph. Use the widest prefix to decide if wrapping is needed.
            let mut single_line = Some(0_f32);
            let mut first = 0;
            let mut min_content = 0_f32;
            for (idx, c) in span.content.chars().enumerate() {
                if c == '\n' {
                    single_line = None;
                } else if let Some(peak) = &mut single_line {
                    *peak = peak.max(offsets[idx + 1]);
                }
                if c.is_ascii_whitespace() {
                    min_content = min_content.max(offsets[idx + 1] - offsets[first]);
                    first = idx + 1;
                }
            }
            min_content = min_content.max(offsets[offsets.len() - 1] - offsets[first]);
            metrics.push(Run {
                offsets: begin..advances.len(),
                single_line,
                min_content,
            });
        }
        Ok(Self {
            spans,
            metrics,
            advances,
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
        let standalone = range.len() == 1;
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
            let metric = &self.metrics[idx];
            let offsets = &self.advances[metric.offsets.clone()];
            // A small logo link can fit its entire label but not the
            // fallback icon beside it. Use the same two rows a broken word
            // would have occupied, putting the icon above the intact label.
            if standalone
                && span.style.alt_text
                && span.style.link.is_some()
                && !span.style.nowrap
                && let Some(peak) = metric.single_line
                && peak > width + 0.99
                && peak - super::alt_width(text.size) <= width + 0.99
            {
                let label = (peak - super::alt_width(text.size)).max(0.);
                if let Some(out) = &mut output {
                    if out.len() >= FRAGMENTS {
                        return Err(Problem::Limit);
                    }
                    let dx = (width - label).max(0.) * 0.5;
                    out.push(Fragment {
                        span: idx,
                        range: 0..span.content.len(),
                        bounds: Rect::new(dx, 0., label, text.line * 2.),
                        text,
                    });
                    finish(out, row, width, 0., text.line * 2.);
                }
                return Ok(Size {
                    width,
                    height: text.line * 2.,
                });
            }
            let fits = metric
                .single_line
                .is_some_and(|peak| span.style.nowrap || x + peak <= width + 0.99);
            let (mut start, mut byte) = (0, 0);
            while byte < span.content.len() {
                let (mut end, mut next) = (start, byte);
                let mut space = None;
                let mut newline = false;
                if fits {
                    end = offsets.len() - 1;
                    next = span.content.len();
                } else {
                    for ch in span.content[byte..].chars() {
                        if ch == '\n' {
                            newline = true;
                            break;
                        }
                        // Taffy rounds the left and right edges independently.
                        // Keep the last glyph on its measured line across that
                        // subpixel rounding, including adjacent icon runs.
                        if !span.style.nowrap
                            && x + offsets[end + 1] - offsets[start] > width + 0.99
                        {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::browser::css::Ink;
    use alloc::string::String;

    fn span(content: &str) -> Span {
        Span {
            content: String::from(content),
            style: Ink::default(),
            break_before: None,
        }
    }

    #[test]
    fn pooled_offsets_match_independent_unicode_and_kerning_runs() {
        let mut fonts = Fonts::new();
        let mut spans = [
            span("AV"),
            span("Вкладки"),
            span("ábc"),
            span(""),
            span("µ Ω"),
            span("V"),
        ];
        spans[2].style.text.tracking = 1.;
        spans[4].style.alt_text = true;
        let lines = Lines::new(&spans, &mut fonts).unwrap();
        let mut offset = 0;
        for (s, m) in spans.iter().zip(&lines.metrics) {
            let mut expected = fonts.caret_positions(&s.style.text, &s.content);
            if s.style.alt_text {
                for x in &mut expected[1..] {
                    *x += super::super::alt_width(s.style.text.size);
                }
            }
            assert_eq!(m.offsets.start, offset);
            assert_eq!(lines.advances[m.offsets.clone()], expected);
            offset += expected.len();
        }
        assert_eq!(offset, lines.advances.len());
    }

    #[test]
    fn skipping_unbroken_runs_preserves_ranges_positions_and_work_budget() {
        let mut spans = [
            span("AV"),
            span(" "),
            span("Привет - страна"),
            span("\n"),
            span("iiWWii"),
            span("nowrap text"),
        ];
        spans[2].style.alt_text = true;
        spans[4].style.text.tracking = -7.;
        spans[5].style.nowrap = true;
        let mut fonts = Fonts::new();
        let mut linear = Lines::new(&spans, &mut fonts).unwrap();
        for metric in &mut linear.metrics {
            metric.single_line = None;
        }
        let mut fast = Lines::new(&spans, &mut fonts).unwrap();
        for width in [1., 7., 22., 61., 127., 640.] {
            let mut reference = Vec::new();
            let mut current = Vec::new();
            let measure = |lines: &mut Lines<'_>, out: &mut Vec<Fragment>| {
                lines
                    .flow(0..spans.len(), width, Vec2::ZERO, 1.2, Some(out))
                    .unwrap()
            };
            assert_eq!(
                measure(&mut fast, &mut current),
                measure(&mut linear, &mut reference)
            );
            assert_eq!(current.len(), reference.len());
            for (a, b) in current.iter().zip(&reference) {
                assert_eq!(a.span, b.span);
                assert_eq!(a.range, b.range);
                assert_eq!(a.bounds, b.bounds);
            }
            assert_eq!(fast.budget, linear.budget);
        }
    }

    #[test]
    fn text_byte_budget_is_checked_before_the_shared_buffer_is_reserved() {
        let mut s = span("");
        s.content = "z".repeat(ADVANCES + 1);
        assert!(matches!(
            Lines::new(&[s], &mut Fonts::new()),
            Err(Problem::Limit)
        ));
    }
}
