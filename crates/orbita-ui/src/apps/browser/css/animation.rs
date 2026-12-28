//! Parse animation names and stops once, then resolve their visual values
//! against each element's own cascade. The paint loop receives numbers and
//! colors only, even when a stop uses local CSS custom properties.
use super::{
    Cascade, Computed, Decoration, Sheet,
    curve::{Curve, seconds},
    expand,
    syntax::{pairs, split, unquote},
    values::number,
};
use crate::Color;
use alloc::{string::String, vec::Vec};

const TRACKS: usize = 4;
const DEFINITIONS: usize = 128;
const OFFSETS: usize = 64;
const ACTIVE_STOPS: usize = 1024;

pub(crate) const FILL: u16 = 1;
pub(crate) const TEXT: u16 = 2;
pub(crate) const BORDER: u16 = 4;
pub(crate) const SHADOW: u16 = 8;
pub(crate) const OPACITY: u16 = 16;
pub(crate) const TRANSFORM: u16 = 32;
pub(crate) const TOP_LEFT: u16 = 64;
pub(crate) const TOP_RIGHT: u16 = 128;
pub(crate) const BOTTOM_RIGHT: u16 = 256;
pub(crate) const BOTTOM_LEFT: u16 = 512;
const CORNERS: u16 = TOP_LEFT | TOP_RIGHT | BOTTOM_RIGHT | BOTTOM_LEFT;
pub(crate) const ALL: u16 = FILL | TEXT | BORDER | SHADOW | OPACITY | TRANSFORM | CORNERS;

pub(super) fn property(name: &str) -> u16 {
    match name {
        "background" | "background-color" => FILL,
        "color" => TEXT,
        "border-color" => BORDER,
        "border-radius" => CORNERS,
        "border-top-left-radius" => TOP_LEFT,
        "border-top-right-radius" => TOP_RIGHT,
        "border-bottom-right-radius" => BOTTOM_RIGHT,
        "border-bottom-left-radius" => BOTTOM_LEFT,
        "box-shadow" => SHADOW,
        "opacity" => OPACITY,
        "transform" | "translate" | "scale" => TRANSFORM,
        _ => 0,
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
enum Direction {
    #[default]
    Normal,
    Reverse,
    Alternate,
    AlternateReverse,
}
impl Direction {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "normal" => Self::Normal,
            "reverse" => Self::Reverse,
            "alternate" => Self::Alternate,
            "alternate-reverse" => Self::AlternateReverse,
            _ => return None,
        })
    }
    fn reversed(self, odd: bool) -> bool {
        match self {
            Self::Normal => false,
            Self::Reverse => true,
            Self::Alternate => odd,
            Self::AlternateReverse => !odd,
        }
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
enum FillMode {
    #[default]
    None,
    Forwards,
    Backwards,
    Both,
}
impl FillMode {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "none" => Self::None,
            "forwards" => Self::Forwards,
            "backwards" => Self::Backwards,
            "both" => Self::Both,
            _ => return None,
        })
    }
}

fn iterations(s: &str) -> Option<f32> {
    if s == "infinite" {
        return Some(f32::INFINITY);
    }
    number(s).filter(|n| *n >= 0.).map(|n| n.min(1_000_000.))
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Spec {
    pub name: String,
    pub curve: Curve,
    pub duration: f32,
    pub delay: f32,
    iterations: f32,
    direction: Direction,
    fill: FillMode,
    pub paused: bool,
}

impl Default for Spec {
    fn default() -> Self {
        Self {
            name: String::new(),
            curve: Curve::Ease,
            duration: 0.,
            delay: 0.,
            iterations: 1.,
            direction: Direction::Normal,
            fill: FillMode::None,
            paused: false,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Sample {
    pub progress: Option<f32>,
    pub active: bool,
}

fn name(raw: &str) -> Option<String> {
    let s = unquote(raw);
    if s.is_empty() || s.len() > 128 {
        return None;
    }
    if s == raw
        && !s
            .chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    Some(if raw == "none" {
        String::new()
    } else {
        s.into()
    })
}

impl Spec {
    fn shorthand(raw: &str) -> Option<Self> {
        let mut spec = Self::default();
        let mut times = 0;
        for word in split(raw, b' ') {
            if let Some(v) = seconds(word) {
                match times {
                    0 if v >= 0. => spec.duration = v,
                    1 => spec.delay = v,
                    _ => return None,
                }
                times += 1;
            } else if let Some(v) = Curve::parse(word) {
                spec.curve = v;
            } else if let Some(v) = iterations(word) {
                spec.iterations = v;
            } else if let Some(v) = Direction::parse(word) {
                spec.direction = v;
            } else if let Some(v) = FillMode::parse(word) {
                spec.fill = v;
            } else if matches!(word, "running" | "paused") {
                spec.paused = word == "paused";
            } else if spec.name.is_empty() {
                spec.name = name(word)?;
            } else {
                return None;
            }
        }
        Some(spec)
    }

    /// Return the directed, pre-easing iteration progress. At the exact end
    /// of a finite run the final sample belongs to the preceding iteration.
    pub fn sample(&self, elapsed: f64) -> Sample {
        let elapsed = elapsed - f64::from(self.delay);
        let duration = f64::from(self.duration);
        let total = if duration <= 0. {
            0.
        } else {
            duration * f64::from(self.iterations)
        };
        let before = elapsed < 0.;
        let after = elapsed >= total;
        let active = !after && !self.paused;
        if (before && !matches!(self.fill, FillMode::Backwards | FillMode::Both))
            || (after && !matches!(self.fill, FillMode::Forwards | FillMode::Both))
        {
            return Sample {
                progress: None,
                active,
            };
        }
        let progress = if before {
            0.
        } else if after {
            if self.iterations.is_finite() {
                f64::from(self.iterations)
            } else {
                1.
            }
        } else {
            elapsed / duration
        };
        let mut index = libm::floor(progress);
        let mut fraction = (progress - index) as f32;
        if after && progress > 0. && fraction == 0. {
            index -= 1.;
            fraction = 1.;
        }
        if self.direction.reversed(index as u64 % 2 == 1) {
            fraction = 1. - fraction;
        }
        Sample {
            progress: Some(fraction),
            active,
        }
    }
}

#[derive(Default)]
pub(super) struct Specs(Vec<Spec>);
impl Specs {
    pub(super) fn apply(&mut self, key: &str, raw: &str) {
        if key == "animation" {
            let mut value = Vec::new();
            for entry in split(raw, b',').take(TRACKS) {
                let Some(item) = Spec::shorthand(entry) else {
                    return;
                };
                value.push(item);
            }
            self.0 = value;
            return;
        }
        if !matches!(
            key,
            "animation-name"
                | "animation-duration"
                | "animation-delay"
                | "animation-timing-function"
                | "animation-iteration-count"
                | "animation-direction"
                | "animation-fill-mode"
                | "animation-play-state"
        ) {
            return;
        }
        let parts: Vec<_> = split(raw, b',').take(TRACKS).collect();
        if parts.is_empty() {
            return;
        }
        self.0.resize_with(TRACKS, Spec::default);
        for (index, spec) in self.0.iter_mut().enumerate() {
            let v = parts[index % parts.len()];
            match key {
                "animation-name" if index >= parts.len() => spec.name.clear(),
                "animation-name" => {
                    if let Some(value) = name(v) {
                        spec.name = value;
                    }
                }
                "animation-duration" => {
                    if let Some(n) = seconds(v).filter(|n| *n >= 0.) {
                        spec.duration = n;
                    }
                }
                "animation-delay" => {
                    if let Some(n) = seconds(v) {
                        spec.delay = n;
                    }
                }
                "animation-iteration-count" => {
                    if let Some(n) = iterations(v) {
                        spec.iterations = n;
                    }
                }
                "animation-direction" => {
                    if let Some(n) = Direction::parse(v) {
                        spec.direction = n;
                    }
                }
                "animation-fill-mode" => {
                    if let Some(n) = FillMode::parse(v) {
                        spec.fill = n;
                    }
                }
                "animation-timing-function" => {
                    if let Some(n) = Curve::parse(v) {
                        spec.curve = n;
                    }
                }
                "animation-play-state" if matches!(v, "paused" | "running") => {
                    spec.paused = v == "paused"
                }
                _ => {}
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Values {
    pub d: Decoration,
    pub foreground: Option<Color>,
    pub opacity: f32,
}

#[derive(Clone, Copy)]
pub(crate) struct Stop {
    pub at: f32,
    pub mask: u16,
    pub curve: Option<Curve>,
    pub value: Values,
}
pub(crate) struct Track {
    pub spec: Spec,
    pub stops: Vec<Stop>,
    pub mask: u16,
}

pub(super) struct Definition {
    scope: u16,
    name: String,
    query: Option<usize>,
    offsets: Vec<(f32, usize)>,
}

fn offset(s: &str) -> Option<f32> {
    match s {
        "from" => Some(0.),
        "to" => Some(1.),
        _ => number(s.strip_suffix('%')?)
            .filter(|v| (0.0..=100.).contains(v))
            .map(|v| v / 100.),
    }
}

impl Sheet {
    pub(super) fn keyframes(&mut self, raw: &str, body: &str, query: Option<usize>) {
        if self.frames.len() >= DEFINITIONS {
            return;
        }
        let Some(name) = name(raw.trim()).filter(|s| !s.is_empty()) else {
            return;
        };
        let mut offsets = Vec::new();
        for (selector, content) in pairs(body).take(OFFSETS) {
            let Some(block) = self.block(content, query) else {
                continue;
            };
            for at in split(selector, b',').take(OFFSETS).filter_map(offset) {
                if offsets.len() >= OFFSETS {
                    return;
                }
                offsets.push((at, block));
            }
        }
        offsets.sort_by(|a, b| a.0.total_cmp(&b.0));
        if !offsets.is_empty() {
            self.responsive = true;
            self.frames.push(Definition {
                scope: self.scope,
                name,
                query,
                offsets,
            });
        }
    }
}

impl Cascade<'_> {
    pub(crate) fn animations(
        &mut self,
        style: &Computed,
        parent: super::Ink,
        root: f32,
    ) -> Vec<Track> {
        let mut tracks = Vec::new();
        if style.animation.0.is_empty() || self.sheet.frames.is_empty() || self.view.reduced_motion
        {
            return tracks;
        }
        let locked = self.declarations.iter().fold(0u16, |bits, (_, id)| {
            let declaration = &self.sheet.declarations[*id];
            if declaration.important {
                bits | property(&declaration.name)
            } else {
                bits
            }
        });
        let scope = self
            .declarations
            .iter()
            .rev()
            .map(|(_, i)| &self.sheet.declarations[*i])
            .find(|d| matches!(d.name.as_ref(), "animation" | "animation-name"))
            .map_or(self.scope, |d| d.scope);
        for spec in &style.animation.0 {
            if spec.name.is_empty() {
                continue;
            }
            let Some(definition) = self.sheet.frames.iter().rev().find(|entry| {
                entry.scope == scope
                    && entry.name == spec.name
                    && entry.query.is_none_or(|i| self.matches[i])
            }) else {
                continue;
            };
            if definition.offsets.len() + self.animated > ACTIVE_STOPS {
                break;
            }
            self.animated += definition.offsets.len();
            let mut stops = Vec::new();
            let mut mask = 0u16;
            let mut at = 0;
            while at < definition.offsets.len() {
                let offset = definition.offsets[at].0;
                let mut sample = style.visual();
                let mut timing = None;
                let mut props = 0;
                while at < definition.offsets.len() && definition.offsets[at].0 == offset {
                    let block = &self.sheet.blocks[definition.offsets[at].1];
                    at += 1;
                    for decl in &self.sheet.declarations[block.start..block.end] {
                        if self.budget == 0 {
                            return tracks;
                        }
                        self.budget -= 1;
                        if decl.important {
                            continue;
                        }
                        // One !important corner does not lock the other
                        // three when a keyframe uses the shorthand.
                        let bit = property(&decl.name) & !locked;
                        if bit == 0 && decl.name.as_ref() != "animation-timing-function" {
                            continue;
                        }
                        let mut expanded = String::new();
                        let value: &str = if decl.expands {
                            if !expand(&self.vars, &decl.value, &mut expanded, &mut 32, 0) {
                                continue;
                            }
                            &expanded
                        } else {
                            &decl.value
                        };
                        if bit == 0 {
                            timing = Curve::parse(value);
                        } else {
                            sample.apply(&decl.name, value, parent, root, self.view);
                            props |= bit;
                        }
                    }
                }
                if props != 0 || timing.is_some() {
                    mask |= props;
                    stops.push(Stop {
                        at: offset,
                        mask: props,
                        curve: timing,
                        value: Values {
                            d: sample.decor,
                            foreground: sample.ink.color,
                            opacity: sample.ink.local_alpha,
                        },
                    });
                }
            }
            if mask != 0 {
                tracks.push(Track {
                    spec: spec.clone(),
                    mask,
                    stops,
                });
            }
        }
        tracks
    }
}

pub(super) fn transition(style: &mut Decoration, key: &str, value: &str) {
    let first = split(value, b',').next().unwrap_or("");
    match key {
        "transition-duration" => {
            if let Some(v) = seconds(first).filter(|t| *t >= 0.) {
                style.transition = v;
            }
        }
        "transition-delay" => {
            if let Some(v) = seconds(first) {
                style.delay = v;
            }
        }
        "transition-timing-function" => {
            if let Some(v) = Curve::parse(first) {
                style.curve = v;
            }
        }
        "transition-property" => {
            style.properties = split(value, b',').take(16).fold(0, |mask, s| {
                mask | if s == "all" { ALL } else { property(s) }
            });
        }
        "transition" => {
            let mut properties = 0;
            let mut duration = 0.;
            let mut delay = 0.;
            let mut curve = Curve::Ease;
            for (index, entry) in split(value, b',').take(16).enumerate() {
                let mut times = 0;
                let mut mask = ALL;
                for token in split(entry, b' ') {
                    if let Some(v) = seconds(token) {
                        if index == 0 {
                            if times == 0 {
                                duration = v.max(0.);
                            } else {
                                delay = v;
                            }
                        }
                        times += 1;
                    } else if let Some(shape) = Curve::parse(token) {
                        if index == 0 {
                            curve = shape;
                        }
                    } else {
                        mask = if token == "all" { ALL } else { property(token) };
                    }
                }
                properties |= mask;
            }
            style.transition = duration;
            style.delay = delay;
            style.curve = curve;
            style.properties = properties;
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn directed_fractional_iterations_fill_and_negative_delay() {
        let s = Spec::shorthand("2s linear 1s 2.5 alternate both move").unwrap();
        assert_eq!(s.sample(0.).progress, Some(0.));
        assert_eq!(s.sample(2.).progress, Some(0.5));
        assert_eq!(s.sample(3.).progress, Some(1.));
        assert_eq!(s.sample(4.).progress, Some(0.5));
        assert_eq!(s.sample(5.).progress, Some(0.));
        assert_eq!(s.sample(6.).progress, Some(0.5));
        assert!(!s.sample(6.).active);
        let s = Spec::shorthand("move 1s -250ms reverse infinite linear").unwrap();
        assert_eq!(s.sample(0.).progress, Some(0.75));
        assert_eq!(s.sample(1001.5).progress, Some(0.25));
        let s = Spec::shorthand("fade 0s 1s").unwrap();
        assert_eq!(s.sample(0.).progress, None);
        assert!(!s.sample(1.).active);
        let s = Spec::shorthand("show 0s forwards").unwrap();
        assert_eq!(s.sample(0.).progress, Some(1.));
        let s = Spec::shorthand("pulse 3s paused").unwrap();
        assert!(!s.sample(0.).active);
    }
    #[test]
    fn longhand_lists_repeat_without_introducing_extra_named_tracks() {
        let mut s = Specs::default();
        s.apply("animation-duration", "250ms, 1s");
        s.apply("animation-name", "a,b,c");
        s.apply("animation-delay", "-1s");
        s.apply("animation-fill-mode", "both");
        assert_eq!(s.0[0].duration, 0.25);
        assert_eq!(s.0[1].duration, 1.);
        assert_eq!(s.0[2].duration, 0.25);
        assert_eq!(s.0[2].delay, -1.);
        assert!(s.0[3].name.is_empty());
        s.apply("animation", "none");
        assert!(s.0[0].name.is_empty());
    }
}
