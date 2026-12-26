//! Correct non-square output pixels when a panel stretches the GOP signal.
//! The framebuffer timing and pitch are immutable after ExitBootServices.
//! Only the desktop's coordinate space and the blit's sampling change.

use crate::ModeInfo;

/// Shape of the physical panel, before any user-selected rotation.
/// Values are part of the display profile format. Keep zero for legacy rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum Aspect {
    /// Square pixels. Also use this when the panel adds its own black bars.
    #[default]
    Native = 0,
    /// Conventional widescreen.
    Wide = 1,
    /// Widescreen with additional vertical space.
    Tall = 2,
    /// 3440×1440. Also within 1% of 2560×1080 and 3840×1600.
    Ultra = 3,
    /// 3840×1080 or 5120×1440.
    Super = 4,
    /// Classic 4:3.
    Classic = 5,
    /// 3840×1200.
    Dual = 6,
}

impl Aspect {
    /// Native first so that a user can always undo a correction.
    pub const CHOICES: [Self; 7] = [
        Self::Native,
        Self::Wide,
        Self::Tall,
        Self::Ultra,
        Self::Super,
        Self::Dual,
        Self::Classic,
    ];

    /// Stable wire format. Unknown values must not affect the layout.
    pub fn from_id(n: u8) -> Option<Self> {
        Self::CHOICES.into_iter().find(|&v| v as u8 == n)
    }

    /// Common label for the display settings.
    pub const fn label(self, ru: bool) -> &'static str {
        match self {
            Self::Native if ru => "Без коррекции",
            Self::Native => "No correction",
            Self::Wide => "16:9",
            Self::Tall => "16:10",
            Self::Ultra => "21:9",
            Self::Super => "32:9",
            Self::Dual => "32:10",
            Self::Classic => "4:3",
        }
    }

    fn ratio(self) -> Option<(u64, u64)> {
        Some(match self {
            Self::Native => return None,
            Self::Wide => (16, 9),
            Self::Tall => (16, 10),
            Self::Ultra => (43, 18),
            Self::Super => (32, 9),
            Self::Classic => (4, 3),
            Self::Dual => (32, 10),
        })
    }

    /// Default to a correction only for a known ultrawide panel whose
    /// active signal has substantially different proportions. Most monitors
    /// use square pixels or already letterbox a standard 4:3 input.
    pub fn recommended(mode: ModeInfo, width: u32, height: u32) -> Self {
        if !(640..=16384).contains(&width)
            || !(480..=16384).contains(&height)
            || mode.width < mode.height
            || mode.height < 480
        {
            return Self::Native;
        }
        let (w, h) = (u64::from(width), u64::from(height));
        let a = w * u64::from(mode.height);
        let b = h * u64::from(mode.width);
        if a.abs_diff(b) * 100 <= a.max(b) * 3 {
            return Self::Native;
        }
        for candidate in [Self::Super, Self::Dual, Self::Ultra] {
            if let Some((x, y)) = candidate.ratio()
                && (w * y).abs_diff(h * x) * 100 <= (w * y).max(h * x)
            {
                return candidate;
            }
        }
        Self::Native
    }

    /// Match the physical aspect with one unscaled axis if possible.
    /// On a short fallback mode keep enough height for dialog controls.
    /// Bounded arithmetic is also required while validating a saved profile.
    pub(super) fn logical(self, mode: ModeInfo) -> ModeInfo {
        let Some((x, y)) = self.ratio() else {
            return mode;
        };
        let w = u64::from(mode.width);
        let h = u64::from(mode.height);
        let target_h = (w * y + x / 2) / x;
        let height = target_h.max(h.min(720)).min(h);
        let width = if target_h == height {
            w
        } else {
            (height * x + y / 2) / y
        };
        ModeInfo::new(
            width.min(u32::MAX as u64) as u32,
            height as u32,
            mode.refresh_hz,
        )
    }
}
