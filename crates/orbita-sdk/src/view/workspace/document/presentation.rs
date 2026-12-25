//! Numeric, capability-free presentation hints. No document stylesheet, asset
//! URL, expression or untrusted markup is interpreted by the window server.
use super::{LIMIT, MAX_RUNS};
use alloc::{string::String, vec::Vec};
use core::fmt::Write;

/// Text properties inherited by a range of document runs. Zero selects the
/// corresponding theme default. Colors are sRGB in 0xRRGGBBAA order.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextAppearance {
    /// Foreground color.
    pub ink: u32,
    /// Background of each inline text fragment.
    pub background: u32,
    /// Font size in CSS pixels (8..96).
    pub size: u8,
    /// Minimum line height in CSS pixels (8..192).
    pub line: u8,
    /// Normal (1) or bold (2).
    pub weight: u8,
    /// Proportional (1) or monospaced (2).
    pub face: u8,
    /// Start (1), center (2) or end (3).
    pub align: u8,
    /// None (1), underline (2) or line through (3).
    pub decoration: u8,
}

/// A disjoint, half-open range of runs with the same typography.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    /// Index of the first run in the range.
    pub start: u16,
    /// Index immediately after the range.
    pub end: u16,
    /// User document text style.
    pub text: TextAppearance,
}

/// One flow container, ordered before its children. All dimensions are
/// bounded CSS pixels. Widths use negative numbers for percentages and
/// zero for automatic sizing. Coordinates are always computed by the view.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    /// Index of the first contained run.
    pub start: u16,
    /// First following run, exclusive.
    pub end: u16,
    /// Fill in 0xRRGGBBAA order.
    pub background: u32,
    /// Outline in 0xRRGGBBAA order.
    pub border: u32,
    /// Outline width.
    pub stroke: u8,
    /// Corner radius.
    pub radius: u8,
    /// Inner spacing, top, right, bottom, left.
    pub padding: [u16; 4],
    /// Outer spacing, top, right, bottom, left.
    pub margin: [u16; 4],
    /// Preferred width in CSS pixels or negative percent.
    pub width: i16,
    /// Maximum width in CSS pixels or negative percent.
    pub max_width: i16,
    /// Preferred minimum height.
    pub height: u16,
    /// Center horizontally within the parent.
    pub center: bool,
    /// Child columns, 0 for normal flow and 1 for automatic distribution.
    pub columns: u8,
    /// Spacing between columns and rows.
    pub gap: u16,
}

/// Size and preferences of a visible document in CSS pixels, after zoom.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Viewport {
    /// Available width, excluding window controls.
    pub width: u16,
    /// Available height, excluding an open inspector.
    pub height: u16,
    /// Whether the desktop prefers dark colors.
    pub dark: bool,
    /// Whether the user disabled desktop animations.
    pub reduced_motion: bool,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            width: 1024,
            height: 768,
            dark: false,
            reduced_motion: false,
        }
    }
}

impl Viewport {
    fn valid(self) -> bool {
        (1..=32768).contains(&self.width) && (1..=32768).contains(&self.height)
    }

    /// Validate the numeric payload of a `viewport` notification.
    pub fn decode(value: &str) -> Option<Self> {
        let mut parts = value.split(',');
        let flag = |v| match v {
            "0" => Some(false),
            "1" => Some(true),
            _ => None,
        };
        let viewport = Self {
            width: parts.next()?.parse().ok()?,
            height: parts.next()?.parse().ok()?,
            dark: flag(parts.next()?)?,
            reduced_motion: flag(parts.next()?)?,
        };
        (viewport.valid() && parts.next().is_none()).then_some(viewport)
    }
}

impl core::fmt::Display for Viewport {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "{},{},{},{}",
            self.width, self.height, self.dark as u8, self.reduced_motion as u8
        )
    }
}

/// Optional page appearance for a document surface. Ranges refer only to
/// entries in the associated page. A viewer may ignore all these hints.
#[derive(Default, Debug, PartialEq, Eq)]
pub struct Presentation {
    /// When present, notify the process if the display conditions change.
    pub viewport: Option<Viewport>,
    /// Viewport background in 0xRRGGBBAA order.
    pub canvas: u32,
    /// Sorted, non-overlapping text ranges.
    pub spans: Vec<Span>,
    /// Preorder list of disjoint or nested flow containers.
    pub blocks: Vec<Block>,
}

impl Presentation {
    /// True when this document uses only theme styles.
    pub fn is_empty(&self) -> bool {
        self.canvas == 0 && self.spans.is_empty() && self.blocks.is_empty()
    }

    /// Heap space occupied by hints, excluding the structure itself.
    pub fn allocated(&self) -> usize {
        self.spans.capacity() * size_of::<Span>() + self.blocks.capacity() * size_of::<Block>()
    }

    /// Look up the appearance of one run. Missing ranges inherit the theme.
    pub fn text(&self, run: usize) -> TextAppearance {
        let i = self.spans.partition_point(|span| span.end as usize <= run);
        self.spans
            .get(i)
            .filter(|s| s.start as usize <= run)
            .map_or_else(Default::default, |s| s.text)
    }

    fn valid(&self, runs: usize) -> bool {
        if self.viewport.is_some_and(|v| !v.valid()) {
            return false;
        }
        if self.spans.len() > runs || self.blocks.len() > MAX_RUNS {
            return false;
        }
        let mut end = 0;
        for span in &self.spans {
            let s = span.text;
            if span.start < end
                || span.start >= span.end
                || span.end as usize > runs
                || !matches!(s.size, 0 | 8..=96)
                || !matches!(s.line, 0 | 8..=192)
                || s.weight > 2
                || s.face > 2
                || s.align > 3
                || s.decoration > 3
            {
                return false;
            }
            end = span.end;
        }
        // Validate nesting iteratively. The view can now walk this hierarchy
        // in one bounded pass, without chasing arbitrary parent pointers.
        let mut ends = [0_u16; 32];
        let mut depth = 0;
        let mut previous = 0;
        for b in &self.blocks {
            while depth > 0 && b.start >= ends[depth - 1] {
                depth -= 1;
            }
            if b.start < previous
                || b.start >= b.end
                || b.end as usize > runs
                || depth >= ends.len()
                || (depth > 0 && b.end > ends[depth - 1])
                || b.stroke > 16
                || b.columns > 16
                || b.gap > 256
                || !(-100..=4096).contains(&b.width)
                || !(-100..=4096).contains(&b.max_width)
                || b.height > 2048
                || b.padding.iter().chain(&b.margin).any(|n| *n > 512)
            {
                return false;
            }
            previous = b.start;
            ends[depth] = b.end;
            depth += 1;
        }
        true
    }

    pub(super) fn encode(&self, runs: usize, tick: Option<u32>) -> Option<String> {
        if !self.valid(runs) {
            return None;
        }
        let mut data = alloc::format!("{},{}", self.canvas, tick.unwrap_or(0));
        if let Some(viewport) = self.viewport {
            write!(data, ";v,{viewport}").ok()?;
        }
        if tick == Some(0) {
            return None;
        }
        for span in &self.spans {
            let t = span.text;
            write!(
                data,
                ";t,{},{},{},{},{},{},{},{},{},{}",
                span.start,
                span.end,
                t.ink,
                t.background,
                t.size,
                t.line,
                t.weight,
                t.face,
                t.align,
                t.decoration
            )
            .ok()?;
            if data.len() > LIMIT {
                return None;
            }
        }
        for b in &self.blocks {
            write!(
                data,
                ";b,{},{},{},{},{},{},{},{},{},{},{},{}",
                b.start,
                b.end,
                b.background,
                b.border,
                b.stroke,
                b.radius,
                b.width,
                b.max_width,
                b.height,
                b.center as u8,
                b.columns,
                b.gap
            )
            .ok()?;
            for value in b.padding.iter().chain(&b.margin) {
                write!(data, ",{value}").ok()?;
            }
            if data.len() > LIMIT {
                return None;
            }
        }
        Some(data)
    }

    pub(super) fn decode(data: &str, runs: usize) -> Option<(Self, Option<u32>)> {
        let mut records = data.split(';');
        let (canvas, tick) = records.next()?.split_once(',')?;
        let mut out = Self {
            canvas: canvas.parse().ok()?,
            ..Self::default()
        };
        let tick = tick.parse::<u32>().ok()?;
        for record in records {
            if let Some(v) = record.strip_prefix("v,") {
                if out.viewport.replace(Viewport::decode(v)?).is_some() {
                    return None;
                }
                continue;
            }
            let mut fields = record.split(',');
            match fields.next()? {
                "t" if out.spans.len() < runs => out.spans.push(Span {
                    start: fields.next()?.parse().ok()?,
                    end: fields.next()?.parse().ok()?,
                    text: TextAppearance {
                        ink: fields.next()?.parse().ok()?,
                        background: fields.next()?.parse().ok()?,
                        size: fields.next()?.parse().ok()?,
                        line: fields.next()?.parse().ok()?,
                        weight: fields.next()?.parse().ok()?,
                        face: fields.next()?.parse().ok()?,
                        align: fields.next()?.parse().ok()?,
                        decoration: fields.next()?.parse().ok()?,
                    },
                }),
                "b" if out.blocks.len() < MAX_RUNS => {
                    let mut b = Block {
                        start: fields.next()?.parse().ok()?,
                        end: fields.next()?.parse().ok()?,
                        background: fields.next()?.parse().ok()?,
                        border: fields.next()?.parse().ok()?,
                        stroke: fields.next()?.parse().ok()?,
                        radius: fields.next()?.parse().ok()?,
                        width: fields.next()?.parse().ok()?,
                        max_width: fields.next()?.parse().ok()?,
                        height: fields.next()?.parse().ok()?,
                        center: match fields.next()? {
                            "0" => false,
                            "1" => true,
                            _ => return None,
                        },
                        columns: fields.next()?.parse().ok()?,
                        gap: fields.next()?.parse().ok()?,
                        ..Default::default()
                    };
                    for value in b.padding.iter_mut().chain(&mut b.margin) {
                        *value = fields.next()?.parse().ok()?;
                    }
                    out.blocks.push(b);
                }
                _ => return None,
            }
            if fields.next().is_some() {
                return None;
            }
        }
        out.valid(runs)
            .then_some((out, (tick != 0).then_some(tick)))
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Page, Role, Run};
    use super::*;

    fn sample() -> Page {
        let span = Span {
            start: 1,
            end: 3,
            text: TextAppearance {
                ink: 0xaabbccff,
                size: 18,
                ..Default::default()
            },
        };
        let outer = Block {
            start: 0,
            end: 3,
            background: 0x123456ff,
            width: -80,
            padding: [12, 5, 12, 5],
            ..Default::default()
        };
        let child = Block {
            start: 1,
            end: 2,
            columns: 3,
            gap: 16,
            ..Default::default()
        };
        Page {
            runs: (0..4)
                .map(|_| Run {
                    role: Role::Paragraph,
                    text: "hello".into(),
                    target: String::new(),
                })
                .collect(),
            next_tick: Some(800),
            appearance: Presentation {
                viewport: Some(Viewport::default()),
                canvas: 0xeeeeeeff,
                spans: alloc::vec![span],
                blocks: alloc::vec![outer, child],
            },
            ..Default::default()
        }
    }

    #[test]
    fn styled_page_roundtrip_ignores_gaps_and_preserves_od1() {
        let page = sample();
        let encoded = page.encode().unwrap();
        assert!(encoded.starts_with("OD2"));
        assert_eq!(page.appearance.text(0), TextAppearance::default());
        assert_eq!(page.appearance.text(2).size, 18);
        assert_eq!(page.appearance.text(3), TextAppearance::default());
        assert_eq!(Page::decode(&encoded), Some(page));
        assert!(Page::default().encode().unwrap().starts_with("OD1"));
    }

    #[test]
    fn unstyled_live_pages_track_their_viewport_without_enabling_author_styles() {
        let mut page = Page::default();
        for bad in [
            "0,400,0,0",
            "100,65535,1,1",
            "100,400,2,0",
            "100,400,0",
            "100,400,0,0,0",
        ] {
            assert!(Viewport::decode(bad).is_none());
        }
        page.appearance.viewport = Viewport::decode("640,360,1,1");
        let value = page.encode().unwrap();
        assert!(page.appearance.is_empty() && value.starts_with("OD2"));
        assert_eq!(Page::decode(&value), Some(page));
    }

    #[test]
    fn malformed_ranges_dimensions_and_tags_never_enter_the_view() {
        let mut page = sample();
        let data = page.encode().unwrap();
        for bad in [
            data.replace(";b,1,2,", ";b,1,4,"),
            data.replace(";b,1,2,", ";b,2,1,"),
            data.replace(";b,1,2,", ";b,7,8,"),
            data.replace(";b,1,2,", ";?,1,2,"),
            data.replace(";t,1,3,", ";t,1,3,0,"),
            data.replace(",18,0,", ",2,0,"),
            data.replace(",-80,", ",-215,"),
        ] {
            assert!(Page::decode(&bad).is_none(), "{bad:?}");
        }
        page.appearance.spans.push(page.appearance.spans[0]);
        assert!(page.encode().is_none());
        page.appearance.spans.pop();
        page.appearance.blocks = alloc::vec![page.appearance.blocks[0];33];
        assert!(page.encode().is_none());
    }
}
