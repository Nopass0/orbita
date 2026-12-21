//! File associations and the fixed-size RGB thumbnail wire format.
//! The desktop checks the worker's choice against the original path.
use alloc::{string::String, vec::Vec};

/// Width of a file card thumbnail.
pub const WIDTH: u32 = 96;
/// Height of a file card thumbnail.
pub const HEIGHT: u32 = 60;
const BYTES: usize = (WIDTH * HEIGHT * 3) as usize;

/// Registered viewer for a literal file name. Scripts always open as text
/// unless the user explicitly invokes the separate run action.
pub fn viewer(path: &str) -> &'static str {
    let ext = path.rsplit_once('.').map_or("", |(_, ext)| ext);
    let matches = |types: &[&str]| types.iter().any(|x| ext.eq_ignore_ascii_case(x));
    if matches(&["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "svg", "pnm", "ppm", "pgm", "pbm", "tga", "qoi"]) {
        "images"
    } else if matches(&["avi", "mjpg", "mjpeg", "y4m", "mp4", "m4v", "h264", "264"]) {
        "video"
    } else { "editor" }
}

/// Encode exactly one RGB24 card into an ASCII workspace reply. Each three
/// bytes map to four characters. The card has no padding or length field.
pub fn thumbnail(rgb: &[u8]) -> Option<String> {
    if rgb.len() != BYTES { return None; }
    let mut msg = String::with_capacity(4 + BYTES / 3 * 4);
    msg.push_str("rgb\n");
    for p in rgb.chunks_exact(3) {
        for digit in [p[0] >> 2, (p[0] << 4 | p[1] >> 4) & 63, (p[1] << 2 | p[2] >> 6) & 63, p[2] & 63] {
            msg.push((48 + digit) as char);
        }
    }
    Some(msg)
}

/// Check a card before publishing any pixels. The caller has already split
/// the `rgb` reply code from the text body with [`super::split`].
pub fn pixels(body: &str) -> Option<Vec<u8>> {
    if body.len() != BYTES / 3 * 4 || !body.bytes().all(|b| (48..112).contains(&b)) { return None; }
    let mut out = Vec::with_capacity(BYTES);
    for q in body.as_bytes().chunks_exact(4) {
        let (a, b, c, d) = (q[0] - 48, q[1] - 48, q[2] - 48, q[3] - 48);
        out.extend([a << 2 | b >> 4, b << 4 | c >> 2, c << 6 | d]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixed_card_roundtrips_and_cannot_encode_more_than_one_image() {
        let rgb: Vec<_> = (0..BYTES).map(|n| n as u8).collect();
        assert!(thumbnail(&rgb[1..]).is_none());
        let msg = thumbnail(&rgb).unwrap();
        let (kind, body) = super::super::split(&msg);
        assert_eq!(kind, "rgb");
        assert_eq!(pixels(body).unwrap(), rgb);
        assert!(pixels(&body[1..]).is_none());
        assert!(pixels(&"p".repeat(body.len())).is_none());
        assert_eq!(viewer("/x.y/a.MP4"), "video");
        assert_eq!(viewer("/a.png.txt"), "editor");
        assert_eq!(viewer("/a.PNG"), "images");
        assert_eq!(viewer("/a.svg"), "images");
        assert_eq!(viewer("/a.IcO"), "images");
        assert_eq!(viewer("/a.svg.sh"), "editor");
    }
}
