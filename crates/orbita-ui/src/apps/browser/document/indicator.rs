//! HTML gauges are replaced elements. Their children remain in the DOM
//! for fallback text but neither paint nor accept pointer input.
use super::Node;
use crate::{geom::Rect, gfx::Paint, ui::Ui};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Progress,
    Pending,
    Good,
    Warning,
    Critical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::apps::browser) struct Indicator {
    state: State,
    fill: u16,
}

// Parse the leading HTML floating point number as in elements.js, including
// unfinished exponents. Rust's parser alone also accepts non-finite values.
fn number(raw: &str) -> Option<f64> {
    let s = raw.trim_start_matches([' ', '\t', '\r', '\n', '\u{c}']);
    let bytes = s.as_bytes();
    let mut end = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let digits = |start| {
        let mut i = start;
        while bytes.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        i
    };
    end = digits(end);
    if bytes.get(end) == Some(&b'.') {
        end = digits(end + 1);
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
        let start = end + 1 + sign;
        let exp = digits(start);
        if exp != start {
            end = exp;
        }
    }
    s[..end].parse::<f64>().ok().filter(|n| n.is_finite())
}

fn region(value: f64, low: f64, high: f64) -> i8 {
    if value < low {
        -1
    } else if value > high {
        1
    } else {
        0
    }
}

impl Indicator {
    pub(super) fn new(node: &Node) -> Self {
        let read = |attr, fallback| node.attr(attr).and_then(number).unwrap_or(fallback);
        let limit = read("max", 1.);
        let raw = read("value", 0.);
        let (state, ratio) = if node.tag == "progress" {
            let max = if limit > 0. { limit } else { 1. };
            let state = if node.has("value") {
                State::Progress
            } else {
                State::Pending
            };
            (state, raw.clamp(0., max) / max)
        } else {
            let min = read("min", 0.);
            let max = limit.max(min);
            let value = raw.clamp(min, max);
            let low = read("low", min).clamp(min, max);
            let high = read("high", max).clamp(low, max);
            let optimum = read("optimum", min.midpoint(max)).clamp(min, max);
            let state = match region(value, low, high).abs_diff(region(optimum, low, high)) {
                0 => State::Good,
                1 => State::Warning,
                _ => State::Critical,
            };
            // Finite endpoints can still overflow when the scale spans zero.
            let ratio = if max == min {
                0.
            } else if (max - min).is_finite() {
                (value - min) / (max - min)
            } else {
                (value * 0.5 - min * 0.5) / (max * 0.5 - min * 0.5)
            };
            (state, ratio)
        };
        Self {
            state,
            fill: (ratio * f64::from(u16::MAX) + 0.5) as u16,
        }
    }

    fn segment(self, track: Rect, phase: f32) -> Rect {
        let mut r = track;
        if self.state == State::Pending {
            r.w *= 0.3;
            r.x += (track.w - r.w) * phase;
        } else {
            r.w *= f32::from(self.fill) / f32::from(u16::MAX);
        }
        r
    }

    pub(in crate::apps::browser) fn draw(self, ui: &mut Ui, bounds: Rect, live: bool) {
        if bounds.is_empty() {
            return;
        }
        let t = ui.theme;
        let accent = match self.state {
            State::Pending | State::Progress => t.accent,
            State::Good => t.success,
            State::Warning => t.warning,
            State::Critical => t.danger,
        };
        let track = bounds.center_box(bounds.w, bounds.h * 0.56);
        let rail = t.surface_raised.mix(t.ink_muted, 0.28);
        ui.p.rect(track, track.h.min(track.w) * 0.5, Paint::Solid(rail));
        let pace = ui.look.motion_factor();
        let phase = if live && self.state == State::Pending && pace > 0. {
            ui.anims.mark_active();
            0.5 + 0.5 * libm::sin(ui.now * 4. / f64::from(pace)) as f32
        } else {
            0.5
        };
        let bar = self.segment(track, phase);
        if !bar.is_empty() {
            ui.p.rect(bar, bar.h.min(bar.w) * 0.5, Paint::Solid(accent));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gauge(tag: &str, attrs: &[(&str, &str)]) -> Indicator {
        let mut node = Node::default();
        node.tag = tag.into();
        node.attrs = attrs.iter().map(|&(a, b)| (a.into(), b.into())).collect();
        Indicator::new(&node)
    }

    #[test]
    fn finite_prefixes_follow_the_dom_even_for_bad_exponents() {
        for (raw, value) in [
            ("\n+1.3e-1rem", Some(0.13)),
            ("\u{c}-.25", Some(-0.25)),
            ("1.e+3", Some(1000.)),
            ("1e+xx", Some(1.)),
            ("-2漢", Some(-2.)),
            ("0x3", Some(0.)),
            ("\u{a0}1", None),
            ("e1", None),
            (".", None),
            ("-", None),
            ("1e309", None),
            ("Infinity", None),
            ("NaN", None),
        ] {
            assert_eq!(number(raw), value, "{raw:?}");
        }
    }

    #[test]
    fn only_missing_values_are_indeterminate() {
        let track = Rect::new(7., 4., 100., 6.);
        let pending = gauge("progress", &[]);
        assert_eq!(pending.state, State::Pending);
        for phase in [0., 0.5, 1.] {
            let r = pending.segment(track, phase);
            assert!(r.x >= track.x && r.x + r.w <= track.x + track.w);
            assert!((r.w - 30.).abs() < 0.001);
        }
        for value in ["", "-1", "bad"] {
            let zero = gauge("progress", &[("value", value)]);
            assert_eq!(zero.state, State::Progress);
            assert!(zero.segment(track, 0.).is_empty());
        }
        let half = gauge("progress", &[("max", "-1"), ("value", ".5")]);
        assert_eq!(half.fill, 32768);
        assert!((half.segment(track, 1.).w - 50.).abs() < 0.001);
        assert_eq!(gauge("progress", &[("value", "20")]).fill, u16::MAX);
    }

    #[test]
    fn only_the_live_indeterminate_bar_schedules_motion() {
        let mut ui = Ui::new();
        let pending = gauge("progress", &[]);
        let half = gauge("progress", &[("value", ".5")]);
        let mut paint = |bar: Indicator, animate, live, time| {
            ui.p.begin_frame(240, 32, 1., ui.theme.surface_base);
            ui.now = time;
            ui.look.animations = animate;
            bar.draw(&mut ui, Rect::new(0., 0., 200., 24.), live);
            let commands = &ui.p.end_frame().instances;
            assert_eq!(commands.len(), 2);
            (ui.anims.take_active(), commands[1].rect)
        };
        let still = paint(pending, false, true, 1.);
        assert!(!still.0);
        assert_eq!(paint(pending, true, false, 2.), still);
        let next = paint(pending, true, true, 0.25);
        assert!(next.0);
        assert_ne!(next.1[0], still.1[0]);
        let fixed = paint(half, true, true, 1.);
        assert!(!fixed.0);
        assert_eq!(fixed, paint(half, true, true, 2.));
        assert!((fixed.1[2] - 100.).abs() < 0.002);
    }

    #[test]
    fn meter_status_uses_the_optimal_region_and_distinct_exterior_ranges() {
        let m = |value, optimum| {
            gauge(
                "meter",
                &[
                    ("min", "-5"),
                    ("max", "5"),
                    ("low", "-2"),
                    ("high", "2"),
                    ("optimum", optimum),
                    ("value", value),
                ],
            )
        };
        assert_eq!(m("-20", "-4").state, State::Good);
        assert_eq!(m("-20", "-4").fill, 0);
        assert_eq!(m("-2", "2").state, State::Good);
        assert_eq!(m("-2", "4").state, State::Warning);
        assert_eq!(m("-4", "0").state, State::Warning);
        assert_eq!(m("4", "-3").state, State::Critical);
        assert_eq!(m("-4", "5").state, State::Critical);
        assert_eq!(m("100", "4").fill, u16::MAX);
        assert_eq!(gauge("meter", &[("min", "8"), ("max", "5")]).fill, 0);
        assert_eq!(
            gauge("meter", &[("min", "-1e308"), ("max", "1e308")]).fill,
            32768
        );
    }
}
