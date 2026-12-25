//! GPU layer composition shared by applications and hardware backend tests.
//! Pixels are straight-alpha RGBA8, red in the low byte. Bind the background,
//! foreground, persistent result and rectangle uniform in that order.

/// WGSL kernel for updating a rectangular part of a cached composition.
pub const COMPOSE_WGSL: &str = include_str!("compose.wgsl");

/// Source-over for two straight RGBA8 pixels. The CPU reference rounds
/// once per channel and canonicalizes a fully transparent result to black.
pub fn compose_pixel(background: [u8; 4], foreground: [u8; 4]) -> [u8; 4] {
    let alpha = u32::from(foreground[3]);
    let a = alpha * 255;
    let b = u32::from(background[3]) * (255 - alpha);
    let total = a + b;
    if total == 0 {
        return [0; 4];
    }
    let mut result = [0; 4];
    for i in 0..3 {
        result[i] = ((u32::from(foreground[i]) * a + u32::from(background[i]) * b + total / 2)
            / total) as u8;
    }
    result[3] = ((total + 127) / 255) as u8;
    result
}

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
    fn straight_alpha_includes_both_layer_coverages() {
        assert_eq!(compose_pixel([204, 12, 65, 0], [8, 128, 199, 0]), [0; 4]);
        assert_eq!(
            compose_pixel([204, 12, 65, 0], [8, 128, 199, 1]),
            [8, 128, 199, 1]
        );
        assert_eq!(
            compose_pixel([0, 0, 255, 128], [255, 0, 0, 128]),
            [170, 0, 85, 192]
        );
        assert_eq!(
            compose_pixel([0, 0, 255, 255], [255, 0, 0, 128]),
            [128, 0, 127, 255]
        );
        for a in 0..=255 {
            for b in 0..=255 {
                let mixed = compose_pixel([45, 159, 180, a], [45, 159, 180, b]);
                let alpha = 255. - ((255 - a) as f64 / 255.) * (255 - b) as f64;
                assert_eq!(mixed[3], (alpha + 0.5) as u8);
                if a != 0 || b != 0 {
                    assert_eq!(&mixed[..3], &[45, 159, 180]);
                }
            }
        }
    }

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
