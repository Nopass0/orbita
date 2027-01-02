//! Choose an APK's own layout using the same public dp size, orientation
//! and night mode that Resources.getConfiguration() reports to its Activity.
use super::*;

// Field order is significant. More specific smallest width precedes
// available width and height, which precede orientation and then night mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Qualifiers {
    smallest: u16,
    width: u16,
    height: u16,
    orientation: u8,
    night: u8,
}

impl Qualifiers {
    pub(super) fn read(config: &[u8]) -> Result<Self> {
        if config.iter().all(|byte| *byte == 0) {
            return Ok(Self::default());
        }
        // ResTable_config without its four-byte size prefix. Do not
        // interpret unknown qualifiers as the default configuration.
        if config.len() < 22
            || config
                .iter()
                .enumerate()
                .any(|(offset, byte)| *byte != 0 && !matches!(offset, 8 | 20 | 21 | 25..=31))
        {
            return Err(Bad);
        }
        let pair = |i: usize| match config.get(i..) {
            Some([lo, hi, ..]) => Ok(u16::from_le_bytes([*lo, *hi])),
            Some([_]) => Err(Bad),
            _ => Ok(0),
        };
        let q = Self {
            smallest: pair(26)?,
            width: pair(28)?,
            height: pair(30)?,
            orientation: config[8],
            night: config.get(25).copied().unwrap_or(0),
        };
        // AAPT2 adds v8 to night resources and v13 to dp resources.
        // If minSdk already covers those versions the SDK word can be
        // stripped while the original folder suffix is retained.
        // Other platform-specific overrides must not take precedence.
        if !matches!(q.orientation, 0..=2)
            || !matches!(q.night, 0 | 0x10 | 0x20)
            || (pair(20)? != 0 && pair(20)? != q.implied_sdk())
        {
            return Err(Bad);
        }
        Ok(q)
    }

    fn implied_sdk(self) -> u16 {
        if self.smallest | self.width | self.height != 0 {
            13
        } else if self.night != 0 {
            8
        } else {
            0
        }
    }

    pub(super) fn folder(self) -> String {
        use core::fmt::Write;
        let mut name = String::from("layout");
        for (prefix, value) in [("sw", self.smallest), ("w", self.width), ("h", self.height)] {
            if value != 0 {
                let _ = write!(name, "-{prefix}{value}dp");
            }
        }
        match self.orientation {
            1 => name.push_str("-port"),
            2 => name.push_str("-land"),
            _ => {}
        }
        match self.night {
            0x10 => name.push_str("-notnight"),
            0x20 => name.push_str("-night"),
            _ => {}
        }
        let sdk = self.implied_sdk();
        if sdk != 0 {
            let _ = write!(name, "-v{sdk}");
        }
        name
    }

    pub(super) fn matches(self, [w, h]: [i32; 2], dark: bool) -> bool {
        i32::from(self.smallest) <= w.min(h)
            && i32::from(self.width) <= w
            && i32::from(self.height) <= h
            && (self.orientation == 0 || self.orientation == if w > h { 2 } else { 1 })
            && (self.night == 0 || self.night == if dark { 0x20 } else { 0x10 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qualified_folders_are_canonical_and_do_not_swallow_unknown_bits() {
        let mut config = [0; 60];
        config[8] = 2;
        config[20] = 13;
        config[25] = 0x10;
        config[26..28].copy_from_slice(&600u16.to_le_bytes());
        config[28..30].copy_from_slice(&900u16.to_le_bytes());
        config[30..32].copy_from_slice(&640u16.to_le_bytes());
        let q = Qualifiers::read(&config).unwrap();
        assert_eq!(q.folder(), "layout-sw600dp-w900dp-h640dp-land-notnight-v13");
        assert!(q.matches([900, 640], false));
        for size in [[900, 639], [899, 640], [900, 900]] {
            assert!(!q.matches(size, false));
        }
        assert!(!q.matches([900, 640], true));
        for (i, v) in [
            (3, 1),
            (8, 3),
            (20, 14),
            (21, 1),
            (25, 0x21),
            (32, 1),
            (59, 1),
        ] {
            let mut bad = config;
            bad[i] = v;
            assert!(Qualifiers::read(&bad).is_err());
        }
        assert!(Qualifiers::read(&config[..31]).is_err());
        config[20] = 0;
        assert_eq!(Qualifiers::read(&config).unwrap(), q);
    }
}
