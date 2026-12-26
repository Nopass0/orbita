//! Keep a pointer crossing between adjacent rectangles. During a drag,
//! park the other heads first and attach the dragged one last.
use super::*;

#[derive(Clone, Copy)]
struct Box2 {
    id: u8,
    x: i64,
    y: i64,
    w: i64,
    h: i64,
}

impl Box2 {
    fn from(s: Screen) -> Self {
        let r = s.rect();
        Self {
            id: s.id,
            x: r.x as i64,
            y: r.y as i64,
            w: r.width as i64,
            h: r.height as i64,
        }
    }
    fn overlaps(self, b: Self) -> (i64, i64) {
        let w = (self.x + self.w).min(b.x + b.w) - self.x.max(b.x);
        let h = (self.y + self.h).min(b.y + b.h) - self.y.max(b.y);
        (w, h)
    }
    fn meets(self, b: Self) -> bool {
        let (dx, dy) = self.overlaps(b);
        (dx == 0 && dy >= MIN_SEAM) || (dy == 0 && dx >= MIN_SEAM)
    }
    fn collides(self, b: Self) -> bool {
        let (dx, dy) = self.overlaps(b);
        dx > 0 && dy > 0
    }
}

const MIN_SEAM: i64 = 32;

fn align(pos: i64, size: i64, start: i64, len: i64) -> i64 {
    let others = [start, start + len - size, start + (len - size) / 2];
    let nearest = others.into_iter().min_by_key(|&p| pos.abs_diff(p)).unwrap();
    if pos.abs_diff(nearest) < 24 {
        nearest
    } else {
        pos.clamp(start + MIN_SEAM - size, start + len - MIN_SEAM)
    }
}

/// Find a legal edge near the cursor. The outer edge is unobstructed
/// even for L and T shaped arrangements.
fn best(desired: Box2, fixed: &[Box2]) -> Box2 {
    let mut winner = None;
    let mut cost = i64::MAX;
    for b in fixed {
        let ax = align(desired.x, desired.w, b.x, b.w);
        let ay = align(desired.y, desired.h, b.y, b.h);
        for (x, y) in [
            (b.x + b.w, ay),
            (b.x - desired.w, ay),
            (ax, b.y + b.h),
            (ax, b.y - desired.h),
        ] {
            let proposed = Box2 { x, y, ..desired };
            let distance = (desired.x - x).pow(2) + (desired.y - y).pow(2);
            if distance < cost && fixed.iter().all(|&f| !proposed.collides(f)) {
                cost = distance;
                winner = Some(proposed);
            }
        }
    }
    winner.unwrap_or(desired)
}

impl Layout {
    /// Default to a row of enabled outputs. If native modes would exhaust the
    /// budget, reduce the largest area in steps before disabling an output.
    pub fn initial(sinks: &[Sink]) -> Result<Self, Invalid> {
        let primary = sinks.first().ok_or(Invalid::Connector)?.id;
        if sinks.len() > MAX_HEADS {
            return Err(Invalid::Connector);
        }
        let mut layout = Self {
            primary,
            screens: sinks
                .iter()
                .map(|s| Screen {
                    id: s.id,
                    role: Role::Extend,
                    mode: s.native,
                    x: 0,
                    y: 0,
                    scale: 100,
                    aspect: s.aspect,
                    rotation: 0,
                    fps: 0,
                    hdr: false,
                })
                .collect(),
        };
        loop {
            let mut right = 0u32;
            for s in &mut layout.screens {
                if s.role == Role::Off {
                    continue;
                }
                s.x = right;
                right = right.saturating_add(s.rect().width as u32);
            }
            match layout.validate(sinks) {
                Ok(()) => return Ok(layout),
                Err(Invalid::Budget) => {}
                Err(e) => return Err(e),
            }
            let mut reduce = None;
            let mut area = 0u64;
            for (i, s) in layout.screens.iter().enumerate() {
                if s.role == Role::Off {
                    continue;
                }
                let previous = u64::from(s.mode.width) * u64::from(s.mode.height);
                if previous >= area
                    && let Some(next) = sinks[i]
                        .modes
                        .iter()
                        .copied()
                        .filter(|m| {
                            safe_mode(*m)
                                && u64::from(m.width) * u64::from(m.height) < previous
                                && m.width <= s.mode.width
                                && m.height <= s.mode.height
                        })
                        .max_by_key(|m| m.width * m.height)
                {
                    reduce = Some((i, next));
                    area = previous;
                }
            }
            if let Some((i, next)) = reduce {
                layout.screens[i].mode = next;
            } else if let Some(s) = layout
                .screens
                .iter_mut()
                .rev()
                .find(|s| s.role == Role::Extend && s.id != primary)
            {
                s.role = Role::Off;
                s.x = 0;
            } else {
                return Err(Invalid::Budget);
            }
        }
    }

    pub(super) fn connected(&self) -> bool {
        let mut joined = 1u16 << self.primary;
        for _ in 0..self.screens.len() {
            for a in self.extended() {
                let b = Box2::from(a);
                for c in self.extended().filter(|c| c.id != a.id) {
                    let other = Box2::from(c);
                    if b.collides(other) {
                        return false;
                    }
                    if joined & (1 << a.id) != 0 && b.meets(other) {
                        joined |= 1 << c.id;
                    }
                }
            }
        }
        self.extended().all(|s| joined & (1 << s.id) != 0)
    }

    fn pack(&mut self, moved: Option<(u8, i32, i32)>) {
        let mut todo: Vec<_> = self.extended().map(Box2::from).collect();
        let mut fixed = Vec::new();
        if let Some((id, x, y)) = moved
            && let Some(b) = todo.iter_mut().find(|b| b.id == id)
        {
            b.x = i64::from(x.clamp(-65536, 65536));
            b.y = i64::from(y.clamp(-65536, 65536));
        }
        while !todo.is_empty() {
            let next = todo
                .iter()
                .enumerate()
                .map(|(i, &b)| {
                    let candidate = if fixed.is_empty() { b } else { best(b, &fixed) };
                    let score = (
                        moved.is_some_and(|m| m.0 == b.id),
                        fixed.is_empty() && self.primary != b.id,
                        (candidate.x - b.x).pow(2) + (candidate.y - b.y).pow(2),
                    );
                    (i, candidate, score)
                })
                .min_by_key(|&(_, _, score)| score)
                .unwrap();
            fixed.push(next.1);
            todo.remove(next.0);
        }
        let x0 = fixed.iter().map(|b| b.x).min().unwrap_or(0);
        let y0 = fixed.iter().map(|b| b.y).min().unwrap_or(0);
        for screen in &mut self.screens {
            (screen.x, screen.y) = fixed
                .iter()
                .find(|b| b.id == screen.id)
                .map_or((0, 0), |b| ((b.x - x0) as u32, (b.y - y0) as u32));
        }
    }

    /// Apply one configuration edit and close gaps left by a change of size.
    /// The active layout stays untouched if validation fails.
    pub fn edit(
        &self,
        sinks: &[Sink],
        id: u8,
        change: impl FnOnce(&mut Screen),
    ) -> Result<Self, Invalid> {
        self.validate(sinks)?;
        let mut next = self.clone();
        let s = next
            .screens
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or(Invalid::Connector)?;
        let prev = *s;
        change(s);
        if s.id != id {
            return Err(Invalid::Connector);
        }
        if s.role != Role::Extend && id == next.primary {
            next.primary = next
                .screens
                .iter()
                .find(|s| s.role == Role::Extend)
                .ok_or(Invalid::Placement)?
                .id;
        }
        let updated = next.screen(id).unwrap();
        if updated.role != prev.role || updated.rect() != prev.rect() {
            if !safe_mode(updated.mode)
                || !SCALES.contains(&updated.scale)
                || updated.x > 16384
                || updated.y > 16384
            {
                return Err(Invalid::Mode);
            }
            let moved = if prev.role != Role::Extend && updated.role == Role::Extend {
                Some((id, self.size().0 as i32, 0))
            } else {
                None
            };
            next.pack(moved);
        }
        next.validate(sinks)?;
        Ok(next)
    }

    /// Choose the monitor carrying system controls without moving its pixels.
    pub fn with_primary(&self, sinks: &[Sink], id: u8) -> Result<Self, Invalid> {
        let mut next = self.clone();
        next.primary = id;
        next.validate(sinks)?;
        Ok(next)
    }

    /// Position a screen at the closest free adjacent edge, allowing negative
    /// drag coordinates for a monitor to the left or above the primary.
    pub fn moved(&self, sinks: &[Sink], id: u8, x: i32, y: i32) -> Result<Self, Invalid> {
        self.validate(sinks)?;
        if self.screen(id).is_none_or(|s| s.role != Role::Extend) {
            return Err(Invalid::Placement);
        }
        let mut next = self.clone();
        next.pack(Some((id, x, y)));
        next.validate(sinks)?;
        Ok(next)
    }

    /// Preserve old modes and coordinates for unchanged monitors during
    /// hotplug. If all surviving screens were off, restore the first.
    pub fn reconnect(&self, previous: &[Sink], sinks: &[Sink]) -> Result<Self, Invalid> {
        let mut next = Self::initial(sinks)?;
        if self.validate(previous).is_err() {
            return Ok(next);
        }
        for s in &mut next.screens {
            if previous.iter().find(|d| d.id == s.id) == sinks.iter().find(|d| d.id == s.id)
                && let Some(old) = self.screen(s.id)
            {
                *s = old;
            }
        }
        if !next.screens.iter().any(|s| s.role == Role::Extend) {
            next.screens[0].role = Role::Extend;
        }
        next.primary = if next
            .screen(self.primary)
            .is_some_and(|s| s.role == Role::Extend)
        {
            self.primary
        } else {
            next.screens
                .iter()
                .find(|s| s.role == Role::Extend)
                .unwrap()
                .id
        };
        next.pack(None);
        match next.validate(sinks) {
            Ok(()) => Ok(next),
            Err(_) => Self::initial(sinks),
        }
    }
}
