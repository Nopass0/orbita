//! Shared UEFI pointer policy. No firmware or disk I/O in this module.
use crate::wizard::Key;

pub mod devices;
pub mod hid;
#[cfg(test)]
mod tests;

/// Position in pixels. Wheel is a signed list step.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Point {
    /// Clipped screen X.
    pub x: usize,
    /// Clipped screen Y.
    pub y: usize,
    /// Primary button or active touch.
    pub down: bool,
    /// Negative to scroll up, positive to scroll down.
    pub wheel: isize,
}

/// Tracks fractional motion and captures a drag to its originating protocol.
/// A release reported by a second device must never activate a button.
pub struct Cursor {
    position: [f64; 2],
    extent: [usize; 2],
    owner: Option<usize>,
    keyboard_armed: bool,
}

impl Cursor {
    /// Center the pointer on the current graphics mode.
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            position: [(width / 2) as f64, (height / 2) as f64],
            extent: [width.max(1), height.max(1)],
            owner: None,
            keyboard_armed: false,
        }
    }
    /// Cancel a pending press without synthesizing a release.
    pub fn cancel(&mut self) {
        self.owner = None;
        self.keyboard_armed = false;
    }
    /// Current position without a button event.
    pub fn point(&self) -> Point {
        Point {
            x: self.position[0] as usize,
            y: self.position[1] as usize,
            ..Point::default()
        }
    }
    /// Check whether an unplugged interface was holding the button.
    pub fn held_by(&self, source: usize) -> bool {
        self.owner == Some(source)
    }
    /// Avoid consuming the capture owner's release through a second
    /// firmware protocol that represents the same physical mouse.
    pub fn can_sample(&self, source: usize) -> bool {
        self.owner.is_none_or(|i| i == source)
    }
    fn submit(
        &mut self,
        source: usize,
        position: [f64; 2],
        down: bool,
        wheel: isize,
    ) -> Option<Point> {
        if self.owner.is_some_and(|held| held != source) {
            return None;
        }
        let changed = self.owner.is_some() != down;
        self.owner = down.then_some(source);
        let before = self.point();
        for (i, p) in position.into_iter().enumerate() {
            self.position[i] = p.clamp(0., (self.extent[i] - 1) as f64);
        }
        let point = self.point();
        if before == point && !changed && wheel == 0 {
            return None;
        }
        Some(Point {
            down,
            wheel,
            ..point
        })
    }
    /// Convert reported counts/mm to a consistent travel distance. Some
    /// firmware supplies zero resolution even while delivering valid deltas.
    pub fn relative(
        &mut self,
        source: usize,
        delta: [i32; 3],
        resolution: [u64; 3],
        down: bool,
    ) -> Option<Point> {
        let mut position = self.position;
        for i in 0..2 {
            let counts = match resolution[i] {
                0 => 8,
                n => n.clamp(2, 96),
            };
            let gain = (self.extent[0] as f64 / (210. * counts as f64)).clamp(0.15, 3.5);
            position[i] += delta[i] as f64 * gain;
        }
        let wheel = if resolution[2] == 0 {
            0
        } else {
            -(delta[2].signum() as isize)
        };
        self.submit(source, position, down, wheel)
    }
    /// Map a tablet with nonzero minima without overflowing at u64::MAX.
    pub fn absolute(&mut self, source: usize, axis: [[u64; 3]; 2], down: bool) -> Option<Point> {
        let mut position = [0.; 2];
        for (i, [min, current, max]) in axis.into_iter().enumerate() {
            if min >= max {
                return None;
            }
            let fraction = (current.clamp(min, max) - min) as f64 / (max - min) as f64;
            position[i] = fraction * (self.extent[i] - 1) as f64 + 0.5;
        }
        self.submit(source, position, down, 0)
    }
    /// Arrow keys in explicit keyboard-pointer mode. A second Enter after
    /// clicking cannot reach a new page without further movement.
    pub fn step(&mut self, key: Key) -> Option<Point> {
        let (axis, sign) = match key {
            Key::Left => (0, -1.),
            Key::Right => (0, 1.),
            Key::Up => (1, -1.),
            Key::Down => (1, 1.),
            _ => return None,
        };
        let step = (self.extent[1] / 46).clamp(6, 30);
        self.position[axis] =
            (self.position[axis] + sign * step as f64).clamp(0., (self.extent[axis] - 1) as f64);
        self.keyboard_armed = true;
        Some(self.point())
    }
    /// Emit a single click only after the user has positioned the pointer.
    pub fn click(&mut self) -> Option<[Point; 2]> {
        if !core::mem::take(&mut self.keyboard_armed) || self.owner.is_some() {
            return None;
        }
        let up = self.point();
        Some([Point { down: true, ..up }, up])
    }
}
