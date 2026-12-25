//! Unitless CSS timing curves. The Bézier input is elapsed time (x), so
//! sampling first inverts x(t), then evaluates y(t) at the same parameter.
use super::{
    syntax::{arg, split},
    values::number,
};

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub(crate) enum Curve {
    #[default]
    Ease,
    Linear,
    Cubic([f32; 4]),
    Steps {
        count: u16,
        before: bool,
        after: bool,
    },
}

fn bezier(a: f32, b: f32, t: f32) -> f32 {
    let inv = 1. - t;
    ((3. * a * inv + 3. * b * t) * inv + t * t) * t
}
fn cubic(x: f32, points: [f32; 4]) -> f32 {
    if x <= 0. || x >= 1. {
        return x.clamp(0., 1.);
    }
    let [x1, y1, x2, y2] = points;
    let (mut lo, mut hi, mut t) = (0., 1., x);
    for _ in 0..12 {
        let value = bezier(x1, x2, t);
        if (value - x).abs() < 0.00001 {
            break;
        }
        if value < x {
            lo = t;
        } else {
            hi = t;
        }
        let inv = 1. - t;
        let rate = 3. * (inv * inv * x1 + 2. * inv * t * (x2 - x1) + t * t * (1. - x2));
        let probe = t - (value - x) / rate;
        t = if probe > lo && probe < hi {
            probe
        } else {
            (lo + hi) * 0.5
        };
    }
    bezier(y1, y2, t)
}
impl Curve {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.trim() {
            "ease" => Self::Ease,
            "linear" => Self::Linear,
            "ease-in" => Self::Cubic([0.42, 0., 1., 1.]),
            "ease-out" => Self::Cubic([0., 0., 0.58, 1.]),
            "ease-in-out" => Self::Cubic([0.42, 0., 0.58, 1.]),
            "step-start" => Self::Steps {
                count: 1,
                before: true,
                after: false,
            },
            "step-end" => Self::Steps {
                count: 1,
                before: false,
                after: true,
            },
            s if s.starts_with("cubic-bezier(") => {
                let mut args = split(arg(s, "cubic-bezier")?, b',');
                let mut p = [0.; 4];
                for v in &mut p {
                    *v = number(args.next()?)?;
                }
                if args.next().is_some()
                    || !(0.0..=1.).contains(&p[0])
                    || !(0.0..=1.).contains(&p[2])
                    || p[1].abs() > 4.
                    || p[3].abs() > 4.
                {
                    return None;
                }
                Self::Cubic(p)
            }
            s => {
                let mut args = split(arg(s, "steps")?, b',');
                let count = args.next()?.parse::<u16>().ok()?;
                if !(1..=4096).contains(&count) {
                    return None;
                }
                let (before, after) = match args.next().unwrap_or("end") {
                    "start" | "jump-start" => (true, false),
                    "end" | "jump-end" => (false, true),
                    "jump-both" => (true, true),
                    "jump-none" if count > 1 => (false, false),
                    _ => return None,
                };
                if args.next().is_some() {
                    return None;
                }
                Self::Steps {
                    count,
                    before,
                    after,
                }
            }
        })
    }
    pub fn sample(self, t: f32) -> f32 {
        let t = t.clamp(0., 1.);
        match self {
            Self::Linear => t,
            Self::Ease => cubic(t, [0.25, 0.1, 0.25, 1.]),
            Self::Cubic(points) => cubic(t, points),
            Self::Steps {
                count,
                before,
                after,
            } => {
                let total = count - 1 + u16::from(before) + u16::from(after);
                let index = (f32::from(count) * t) as u16 + u16::from(before);
                f32::from(index.min(total)) / f32::from(total)
            }
        }
    }
}

pub(super) fn seconds(value: &str) -> Option<f32> {
    let seconds = if let Some(v) = value.strip_suffix("ms") {
        number(v)? * 0.001
    } else {
        number(value.strip_suffix('s')?)?
    };
    Some(seconds.clamp(-3600., 3600.))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bezier_inverts_time_including_flat_endpoints_and_steps() {
        let ease = Curve::parse("cubic-bezier(.25, .1, .25, 1)").unwrap();
        assert!((ease.sample(0.5) - 0.8024).abs() < 0.0002);
        assert_eq!(Curve::parse("step-start").unwrap().sample(0.), 1.);
        assert_eq!(
            Curve::parse("steps(3,jump-none)").unwrap().sample(0.35),
            0.5
        );
        assert_eq!(
            Curve::parse("steps(4, jump-both)").unwrap().sample(0.5),
            0.6
        );
        for bad in [
            "steps(0)",
            "steps(1,jump-none)",
            "steps(-1,start)",
            "cubic-bezier(-2,0,0,1)",
            "cubic-bezier(0,NaN,1,1)",
        ] {
            assert!(Curve::parse(bad).is_none(), "{bad}");
        }
        let bounce = Curve::parse("cubic-bezier(0.5,1.5,0.5,1.5)").unwrap();
        assert!(bounce.sample(0.65) > 1.);
        assert_eq!(seconds("250ms"), Some(0.25));
        assert_eq!(seconds("-0.5s"), Some(-0.5));
    }
}
