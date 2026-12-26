//! Size checks and wire format for process-owned notifications.
//! No action strings, paths, urgency levels or source identities cross the ABI.

/// Maximum UTF-8 bytes in the summary and optional message.
pub const TITLE_MAX: usize = 160;
/// Maximum UTF-8 bytes in the message.
pub const BODY_MAX: usize = 1024;
/// Successful replies include this tag. Older kernels may return zero or
/// an error code for a new call, neither of which identifies a notice.
pub const ACK: u64 = 0x4f4e_3100_0000_0000;

/// For POST the second argument carries the replacement and summary size.
pub fn unpack(word: u64, bytes: u64) -> Option<(u32, usize, usize)> {
    let title = word as u32 as usize;
    if (1..=TITLE_MAX).contains(&title) && bytes <= BODY_MAX as u64 {
        Some(((word >> 32) as u32, title, bytes as usize))
    } else {
        None
    }
}

/// Applications may send plain text with line breaks in the body. Do not
/// let an embedded paragraph direction override obscure the system label.
pub fn valid(title: &str, body: &str) -> bool {
    let safe = |ch: char| {
        !ch.is_control()
            && !matches!(ch,
        '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    title.len() <= TITLE_MAX
        && body.len() <= BODY_MAX
        && !title.trim().is_empty()
        && title.chars().all(safe)
        && body.chars().all(|ch| ch == '\n' || safe(ch))
}

#[test]
fn bounds_are_utf8_bytes_and_source_text_is_not_markup() {
    assert_eq!(unpack((13 << 32) | 160, 1024), Some((13, 160, 1024)));
    for (width, len) in [(0, 0), (161, 0), (1, 1025), (2, u64::MAX), (u64::MAX, 8)] {
        assert_eq!(unpack(width, len), None);
    }
    assert!(valid("Иван", "<b>plain</b>\nПривет"));
    assert!(valid(&"я".repeat(80), &"б".repeat(512)));
    assert!(!valid(&"я".repeat(81), ""));
    assert!(!valid("Анна", &"б".repeat(513)));
    for text in ["\r", "\0", "\u{202e}", "\u{2066}", "\u{85}"] {
        assert!(!valid(text, ""));
        assert!(!valid("ok", text));
    }
    assert!(!valid("A\nB", ""));
    assert!(!valid("  ", ""));
}
