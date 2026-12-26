//! Allocation-free parsing of an optional desktop GOP resolution request.

/// Pixel ceiling for a single desktop GOP surface. The heap budget is
/// applied additionally, including for an explicitly requested mode.
pub const MAX_PIXELS: usize = 16 * 1024 * 1024;

/// Validate a physical desktop before reserving its compositor buffers.
pub fn fits((w, h): (usize, usize), heap: usize) -> bool {
    (480..=7680).contains(&w)
        && (480..=7680).contains(&h)
        && w.max(h) >= 640
        && w * h <= MAX_PIXELS.min(heap / 48)
}

/// Validate the three animation surfaces for the UEFI installer.
/// A pixel limit avoids accepting arbitrary products of two large axes.
pub fn setup_fits((w, h): (usize, usize)) -> bool {
    (640..=7680).contains(&w) && (480..=4320).contains(&h) && w >= h && w * h <= MAX_PIXELS
}

/// Rank a GOP mode using ownership of the EDID, active firmware mode
/// and the available heap. Exact native size wins. Otherwise choose a
/// mode of similar proportions before a conventional letterboxed format.
/// Keep the established virtual-machine defaults for a missing EDID.
pub fn rank(
    mode: (usize, usize),
    current: (usize, usize),
    preferred: Option<(usize, usize)>,
    heap: usize,
) -> impl Ord {
    let fallback = crate::boot_mode_key(mode, current, heap);
    let (w, h) = mode;
    let valid = fits(mode, heap);
    let native = preferred.filter(|&(x, y)| (1..=16384).contains(&x) && (1..=16384).contains(&y));
    // A preselected ultrawide desktop remains evidence of the aspect
    // even when the memory budget cannot accommodate its full resolution.
    let target = native.or_else(|| {
        (current.0 > current.1.saturating_mul(2) && current.0 <= 16384 && current.1 > 0)
            .then_some(current)
    });
    let score = target.filter(|_| valid).map(|(x, y)| {
        let a = w * y;
        let b = h * x;
        let error = a.abs_diff(b) as u64 * 10_000 / a.max(b) as u64;
        // 2560x1080, 3440x1440 and 3840x1600 are all marketed as
        // 21:9. Do not trade most pixels for a <2% change in ratio.
        let area = w * h;
        (
            mode == (x, y),
            error <= 200,
            w <= x && h <= y,
            if error <= 200 { 0 } else { 10_000 - error },
            usize::MAX - area.abs_diff(x * y),
            current == mode,
        )
    });
    (valid, score, fallback)
}

/// Cycle down through unique screen sizes regardless of firmware mode
/// order and duplicate pixel formats. Wrap to the largest mode at the end.
pub fn cycle(mode: (usize, usize), current: (usize, usize)) -> impl Ord {
    let key = |(w, h): (usize, usize)| (w.saturating_mul(h), w, h);
    (key(mode) < key(current), key(mode))
}

/// Longest allowed record including a trailing CRLF.
pub const MAX_BYTES: usize = b"1920x1080\r\n".len();

/// Read one canonical ASCII `WIDTHxHEIGHT` line without a BOM or padding.
/// Firmware must still advertise the requested mode with a direct framebuffer.
/// Invalid input leaves the automatic selection unchanged.
pub fn parse(bytes: &[u8]) -> Option<(usize, usize)> {
    if bytes.len() > MAX_BYTES {
        return None;
    }
    let bytes = bytes
        .strip_suffix(b"\r\n")
        .or_else(|| bytes.strip_suffix(b"\n"))
        .unwrap_or(bytes);
    let (w, h) = core::str::from_utf8(bytes).ok()?.split_once('x')?;
    let decimal = |s: &str| {
        if s.starts_with('0') || !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        s.parse::<usize>().ok()
    };
    let (width, height) = (decimal(w)?, decimal(h)?);
    ((1024..=7680).contains(&width)
        && (720..=4320).contains(&height)
        && width * height <= MAX_PIXELS)
        .then_some((width, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ultrawide_panel_beats_legacy_defaults_and_respects_budget() {
        let hd = (1920, 1080);
        let modes = [
            hd,
            (2560, 1080),
            (3440, 1440),
            (3840, 1080),
            (3840, 2160),
            (5120, 1440),
        ];
        let best = |native, mb| {
            modes
                .into_iter()
                .max_by_key(|&m| rank(m, hd, native, mb << 20))
                .unwrap()
        };
        assert_eq!(best(Some((5120, 1440)), 512usize), (5120, 1440));
        assert_eq!(best(Some((5120, 1440)), 256), (3840, 1080));
        assert_eq!(best(Some((3440, 1440)), 512), (3440, 1440));
        assert_eq!(best(Some((3840, 1600)), 256), (3440, 1440));
        assert_eq!(best(Some((3840, 2160)), 512), (3840, 2160));
        assert_eq!(best(None, 512), hd);
        assert_eq!(best(Some((0, 65535)), 512), hd);
        assert!(!fits((usize::MAX, 1), usize::MAX));
        assert!(!setup_fits((usize::MAX, usize::MAX)));
        assert!(setup_fits((7680, 2160)));
        assert!(fits((5120, 1440), 384 << 20));
        assert!(!fits((5120, 1440), 256 << 20));
    }

    #[test]
    fn next_size_cycles_past_duplicates_and_wraps() {
        let choices = [(2560, 1080), (1920, 1080), (1024, 768), (1920, 1080)];
        let next = |current| {
            choices
                .into_iter()
                .filter(|m| *m != current)
                .max_by_key(|&m| cycle(m, current))
                .unwrap()
        };
        assert_eq!(next((2560, 1080)), (1920, 1080));
        assert_eq!(next((1920, 1080)), (1024, 768));
        assert_eq!(next((1024, 768)), (2560, 1080));
    }

    #[test]
    fn accepts_both_line_endings_and_inclusive_limits() {
        assert_eq!(parse(b"1024x720"), Some((1024, 720)));
        assert_eq!(parse(b"1280x720\n"), Some((1280, 720)));
        assert_eq!(parse(b"1600x900"), Some((1600, 900)));
        assert_eq!(parse(b"1920x1080\r\n"), Some((1920, 1080)));
        assert_eq!(parse(b"3440x1440"), Some((3440, 1440)));
        assert_eq!(parse(b"5120x1440\r\n"), Some((5120, 1440)));
        assert_eq!(parse(b"3840x2160\n"), Some((3840, 2160)));
    }

    #[test]
    fn rejects_partial_extra_non_ascii_and_out_of_bounds_input() {
        for bytes in [
            b"".as_slice(),
            b"1024x",
            b"x720",
            b"1023x768",
            b"7681x1080",
            b"7680x4320",
            b"1280x719",
            b"1280x4321",
            b"1280x720\r",
            b"1280x720\n\n",
            b"1280x720\0",
            b"1280x720\xff",
            b"01280x720",
            b"+1280x720",
            b"1280x0720",
            b"1280X720",
            b"1920x1080\r\nX",
            b"1280x720 ",
        ] {
            assert_eq!(parse(bytes), None, "{bytes:?}");
        }
    }
}
