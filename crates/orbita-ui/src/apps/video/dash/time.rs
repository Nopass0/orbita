//! Convert media times to finite segment boundaries. Keep template times
//! in integer ticks until substitution, even for fractional frame rates.
use super::{LIMIT, decimal, one};
use alloc::vec::Vec;
use roxmltree::Node;

pub(super) fn duration(input: &str) -> Option<f64> {
    if input.len() > 36 {
        return None;
    }
    let mut value = input.strip_prefix("PT")?;
    if value.is_empty() {
        return None;
    }
    let mut seconds = 0.;
    for (unit, factor) in [('H', 3600.), ('M', 60.), ('S', 1.)] {
        if let Some((digits, rest)) = value.split_once(unit) {
            if digits.is_empty()
                || !digits
                    .bytes()
                    .all(|b| b.is_ascii_digit() || unit == 'S' && b == b'.')
                || digits.starts_with('.')
                || digits.ends_with('.')
            {
                return None;
            }
            seconds += digits.parse::<f64>().ok()? * factor;
            value = rest;
        }
    }
    (value.is_empty() && seconds <= 600.).then_some(seconds)
}

#[derive(Clone, Copy)]
pub(super) struct Point {
    pub(super) start: u64,
    pub(super) end: f64,
}

struct Clock {
    scale: u64,
    limit: u64,
    tick: u64,
    points: Vec<Point>,
}

impl Clock {
    fn append(&mut self, length: u64, count: u64) -> Option<()> {
        if length == 0 || count == 0 || count > (LIMIT - self.points.len()) as u64 {
            return None;
        }
        for _ in 0..count {
            if self.tick >= self.limit {
                return None;
            }
            let start = self.tick;
            self.tick = start.checked_add(length)?;
            self.points.push(Point {
                start,
                end: self.tick.min(self.limit) as f64 / self.scale as f64,
            });
        }
        Some(())
    }
}

pub(super) fn boundaries(node: Node<'_, '_>, seconds: f64) -> Option<Vec<Point>> {
    let scale = decimal(node.attribute("timescale"), 1)?;
    if !(1..=1_000_000_000).contains(&scale)
        || decimal(node.attribute("presentationTimeOffset"), 0)? != 0
    {
        return None;
    }
    let ticks = seconds * scale as f64;
    let limit = ticks as u64 + u64::from(ticks - (ticks as u64) as f64 > 0.000_001);
    let mut clock = Clock {
        scale,
        limit,
        tick: 0,
        points: Vec::new(),
    };
    if let Some(timeline) = one(node, "SegmentTimeline")? {
        if node.attribute("duration").is_some() {
            return None;
        }
        let mut items = timeline.children().filter(Node::is_element).peekable();
        while let Some(item) = items.next() {
            if item.tag_name().name() != "S"
                || decimal(item.attribute("t"), clock.tick)? != clock.tick
            {
                return None;
            }
            let length = decimal(item.attribute("d"), 0)?;
            let count = if item.attribute("r") == Some("-1") {
                if items.peek().is_some() || length == 0 || clock.tick >= limit {
                    return None;
                }
                (limit - clock.tick).div_ceil(length)
            } else {
                decimal(item.attribute("r"), 0)?.checked_add(1)?
            };
            clock.append(length, count)?;
        }
    } else {
        let length = decimal(node.attribute("duration"), 0)?;
        if length == 0 {
            return None;
        }
        clock.append(length, limit.div_ceil(length))?;
    }
    // Millisecond MPD rounding can differ from the container clock by
    // several frames. A truncated presentation must not turn into EOF.
    let end = clock.points.last()?.end;
    ((end - seconds).abs() <= 0.080).then_some(clock.points)
}
