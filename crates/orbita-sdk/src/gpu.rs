//! GPU layer composition shared by applications and hardware backend tests.
//! Pixels are straight-alpha RGBA8, red in the low byte. Bind the background,
//! foreground, persistent result and rectangle uniform in that order.

/// WGSL kernel for updating a rectangular part of a cached composition.
pub const COMPOSE_WGSL: &str = include_str!("compose.wgsl");

/// A bounded 2D compute dispatch over equally sized, tightly packed layers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Composition {
    surface: [u32; 2],
    origin: [u32; 2],
    size: [u32; 2],
}

impl Composition {
    /// Validate the dirty rectangle, shader indexing and dispatch limits.
    pub fn new(surface: [u32; 2], origin: [u32; 2], size: [u32; 2]) -> Option<Self> {
        surface[0].checked_mul(surface[1])?;
        for axis in 0..2 {
            if size[axis] == 0
                || size[axis].div_ceil(8) > 65535
                || origin[axis].checked_add(size[axis])? > surface[axis]
            {
                return None;
            }
        }
        Some(Self {
            surface,
            origin,
            size,
        })
    }

    /// Required storage in bytes for each of the three layers.
    pub fn layer_bytes(self) -> u64 {
        u64::from(self.surface[0]) * u64::from(self.surface[1]) * 4
    }

    /// Padded uniform words for binding 3, in native little-endian order.
    pub fn uniform(self) -> [u32; 8] {
        [
            self.surface[0],
            self.surface[1],
            self.origin[0],
            self.origin[1],
            self.size[0],
            self.size[1],
            0,
            0,
        ]
    }

    /// Dispatch dimensions for the compiled 8×8 workgroup.
    pub fn groups(self) -> [u32; 3] {
        [self.size[0].div_ceil(8), self.size[1].div_ceil(8), 1]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partial_workgroup_at_bottom_edge() {
        let job = Composition::new([1920, 1080], [1903, 1079], [17, 1]).unwrap();
        assert_eq!(job.groups(), [3, 1, 1]);
        assert_eq!(job.layer_bytes(), 8_294_400);
        assert_eq!(job.uniform(), [1920, 1080, 1903, 1079, 17, 1, 0, 0]);
    }

    #[test]
    fn reject_empty_out_of_bounds_and_overflow() {
        assert!(Composition::new([8, 8], [0, 0], [0, 8]).is_none());
        assert!(Composition::new([8, 8], [1, 0], [8, 1]).is_none());
        assert!(Composition::new([8, 8], [0, u32::MAX], [1, 1]).is_none());
        assert!(Composition::new([65536, 65536], [0, 0], [1, 1]).is_none());
        assert!(Composition::new([524288, 1], [0, 0], [524288, 1]).is_none());
    }
}
