//! Android complex dimensions. The current viewport exposes one density
//! for dp and sp and a font scale of 1. Physical units require more data.
use super::*;

#[derive(Clone, Copy)]
pub(crate) struct Dimension(u32);

impl Dimension {
    pub(super) fn new(raw: u32) -> Result<Self> {
        // Bits 6 and 7 are reserved. Units 0, 1, 2 are px, dp, sp.
        if raw & 0xcf > 2 {
            return Err(Bad);
        }
        Ok(Self(raw))
    }

    pub(super) fn raw(self) -> u32 {
        self.0
    }

    pub(super) fn logical(self) -> f32 {
        let mantissa = (self.0 as i32) >> 8;
        let shift = [0, 7, 15, 23][((self.0 >> 4) & 3) as usize];
        mantissa as f32 / (1u32 << shift) as f32
    }

    pub(crate) fn pixels(self, density: f32) -> f32 {
        let scale = if self.0 & 15 == 0 { 1. } else { density };
        self.logical() * scale
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dimension_decodes_signed_typed_values_and_all_radices() {
        for (raw, expected) in [
            (0x0000_1001, 16.),
            (0x0000_4801, 72.),
            (0x0000_c011, 1.5),
            (0x0040_0022, 0.5),
            (0x2000_0031, 0.25),
            (0xffff_ff01, -1.),
        ] {
            let value = Dimension::new(raw).unwrap();
            assert_eq!(value.logical(), expected);
            assert_eq!(value.pixels(1.5), expected * 1.5);
        }
        assert_eq!(Dimension::new(0x0100).unwrap().pixels(3.), 1.);
        for invalid in [3, 4, 5, 6, 15, 0x41, 0x82, 0xc0] {
            assert!(Dimension::new(invalid).is_err());
        }
    }
}
