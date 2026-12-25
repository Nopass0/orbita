//! Allocation-free parsing of an optional desktop GOP resolution request.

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
    ((1024..=1920).contains(&width) && (720..=1080).contains(&height)).then_some((width, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_both_line_endings_and_inclusive_limits() {
        assert_eq!(parse(b"1024x720"), Some((1024, 720)));
        assert_eq!(parse(b"1280x720\n"), Some((1280, 720)));
        assert_eq!(parse(b"1600x900"), Some((1600, 900)));
        assert_eq!(parse(b"1920x1080\r\n"), Some((1920, 1080)));
    }

    #[test]
    fn rejects_partial_extra_non_ascii_and_out_of_bounds_input() {
        for bytes in [
            b"".as_slice(),
            b"1024x",
            b"x720",
            b"1023x768",
            b"1921x1080",
            b"1280x719",
            b"1280x1081",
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
