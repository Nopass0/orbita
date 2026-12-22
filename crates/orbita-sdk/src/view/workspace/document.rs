//! Bounded text flow exchanged with a document viewer. Text is never fed to
//! the desktop's layout parser. Links refer to actions in the owning process.
mod presentation;

pub use presentation::{Block, Presentation, Span, TextAppearance, Viewport};

use super::LIMIT;
use alloc::{string::String, vec::Vec};

/// Maximum runs in a single document, including line breaks and anchors.
pub const MAX_RUNS: usize = 4096;

/// Upper bound for an in-band RGB24 thumbnail, even if all bytes need
/// two UTF-8 bytes on the workspace's text transport.
pub const MAX_IMAGE_PIXELS: usize = (LIMIT - 32) / 6;

fn size(width: usize, height: usize) -> Option<usize> {
    let n = width.checked_mul(height)?;
    (width > 0 && height > 0 && width <= 512 && height <= 512 && n <= MAX_IMAGE_PIXELS)
        .then_some(n)?
        .checked_mul(3)
}

/// Encode a small, already decoded RGB24 preview as a single message.
/// One Latin-1 scalar per byte keeps all transport strings valid UTF-8.
pub fn picture(width: usize, height: usize, rgb: &[u8]) -> Option<String> {
    if size(width, height)? != rgb.len() {
        return None;
    }
    let mut out = alloc::format!("OP1 {width} {height}\n");
    out.reserve(rgb.len() * 2);
    out.extend(rgb.iter().copied().map(char::from));
    Some(out)
}

/// Validate dimensions, sample count and each byte before allocating a
/// compositor surface. Encoded PNG/JPEG bytes never enter the compositor.
pub fn read_picture(frame: &str) -> Option<(usize, usize, Vec<u8>)> {
    if frame.len() > LIMIT {
        return None;
    }
    let (header, bytes) = frame.strip_prefix("OP1 ")?.split_once('\n')?;
    let (w, h) = header.split_once(' ')?;
    let (w, h) = (w.parse().ok()?, h.parse().ok()?);
    let len = size(w, h)?;
    let mut rgb = Vec::with_capacity(len);
    for c in bytes.chars() {
        if rgb.len() == len {
            return None;
        }
        rgb.push(u8::try_from(c).ok()?);
    }
    (rgb.len() == len).then_some((w, h, rgb))
}

/// The role of a text run. The user's stylesheet chooses typography and colors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Role {
    /// Body text.
    Paragraph,
    /// Main heading.
    Heading,
    /// Lower level heading.
    Section,
    /// Emphasis.
    Strong,
    /// Quoted text.
    Quote,
    /// Preformatted text.
    Code,
    /// Hyperlink, with a target URL.
    Link,
    /// Secondary text.
    Note,
    /// Explicit line break.
    Break,
    /// Paragraph break.
    Gap,
    /// Named destination inside the document.
    Anchor,
    /// Single line editable field with an opaque form ID.
    Field,
    /// A button that submits a form to its owning process.
    Submit,
    /// Lazy image, with alternative text and a web address.
    Image,
}

impl Role {
    const ALL: &[Role] = &[
        Self::Paragraph,
        Self::Heading,
        Self::Section,
        Self::Strong,
        Self::Quote,
        Self::Code,
        Self::Link,
        Self::Note,
        Self::Break,
        Self::Gap,
        Self::Anchor,
        Self::Field,
        Self::Submit,
        Self::Image,
    ];
}

/// A contiguous segment. Only the application can resolve its destination.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    /// Rendering intent.
    pub role: Role,
    /// User-visible UTF-8.
    pub text: String,
    /// Link target, fragment identifier or form control ID.
    pub target: String,
}

/// One immutable document snapshot, sent after navigation completes.
#[derive(Default, Debug, PartialEq, Eq)]
pub struct Page {
    /// Current canonical location.
    pub url: String,
    /// Short page title.
    pub title: String,
    /// Content and transport status.
    pub status: String,
    /// Allow the Back button.
    pub back: bool,
    /// Allow the Forward button.
    pub forward: bool,
    /// The current URL is bookmarked.
    pub saved: bool,
    /// A validated TLS connection was used successfully.
    pub secure: bool,
    /// Run index selected by the URL fragment, when present.
    pub scroll_to: Option<usize>,
    /// Optional, validated presentation data. Empty for plain reading mode.
    pub appearance: Presentation,
    /// Delay before requesting another turn from the owner, in milliseconds.
    /// The view may throttle or suspend these requests when not visible.
    pub next_tick: Option<u32>,
    /// Ordered semantic text runs.
    pub runs: Vec<Run>,
}

impl Page {
    /// Encode one document in a workspace message. Oversized or malformed
    /// content is rejected before it crosses the process boundary.
    pub fn encode(&self) -> Option<String> {
        let flags = self.back as u8
            | (self.forward as u8) << 1
            | (self.saved as u8) << 2
            | (self.secure as u8) << 3;
        let extended = !self.appearance.is_empty()
            || self.appearance.viewport.is_some()
            || self.next_tick.is_some();
        let mut out = String::from(if extended { "OD2" } else { "OD1" });
        out.push((b'A' + flags) as char);
        out.push('\0');
        let mut append = |s: &str, max: usize| {
            if s.contains('\0') || s.len() > max || out.len() + s.len() >= LIMIT {
                return None;
            }
            out.push_str(s);
            out.push('\0');
            Some(())
        };
        append(&self.url, 4096)?;
        append(&self.title, 512)?;
        append(&self.status, 1024)?;
        let position = match self.scroll_to {
            Some(i) if i < self.runs.len() => alloc::format!("{i}"),
            Some(_) => return None,
            None => String::new(),
        };
        append(&position, 8)?;
        if self.runs.len() > MAX_RUNS {
            return None;
        }
        if extended {
            let extra = self.appearance.encode(self.runs.len(), self.next_tick)?;
            append(&extra, LIMIT)?;
        }
        for run in &self.runs {
            append(core::str::from_utf8(&[b'a' + run.role as u8]).ok()?, 1)?;
            append(&run.text, 65536)?;
            append(&run.target, 4096)?;
        }
        Some(out)
    }

    /// Parse a complete snapshot, rejecting unknown tags and incomplete fields.
    pub fn decode(input: &str) -> Option<Self> {
        if input.len() > LIMIT {
            return None;
        }
        let mut fields = input.strip_suffix('\0')?.split('\0');
        let header = fields.next()?;
        let extended = header.starts_with("OD2");
        let header = header
            .strip_prefix(if extended { "OD2" } else { "OD1" })?
            .as_bytes();
        let [flags @ b'A'..=b'P'] = header else {
            return None;
        };
        let flags = *flags - b'A';
        let mut field = |limit| fields.next().filter(|x| x.len() <= limit).map(String::from);
        let mut page = Self {
            url: field(4096)?,
            title: field(512)?,
            status: field(1024)?,
            back: flags & 1 != 0,
            forward: flags & 2 != 0,
            saved: flags & 4 != 0,
            secure: flags & 8 != 0,
            runs: Vec::new(),
            appearance: Presentation::default(),
            next_tick: None,
            scroll_to: None,
        };
        let position = field(8)?;
        if !position.is_empty() {
            page.scroll_to = Some(position.parse().ok()?);
        }
        let extra = if extended { Some(fields.next()?) } else { None };
        while let Some(code) = fields.next() {
            if page.runs.len() >= MAX_RUNS {
                return None;
            }
            let [kind] = code.as_bytes() else { return None };
            let role = *Role::ALL.get(kind.checked_sub(b'a')? as usize)?;
            let text = fields.next().filter(|x| x.len() <= 65536)?;
            let target = fields.next().filter(|x| x.len() <= 4096)?;
            page.runs.push(Run {
                role,
                text: text.into(),
                target: target.into(),
            });
        }
        if let Some(extra) = extra {
            (page.appearance, page.next_tick) = Presentation::decode(extra, page.runs.len())?;
        }
        (!page.scroll_to.is_some_and(|i| i >= page.runs.len())).then_some(page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rgb_picture_preserves_binary_bytes_and_rejects_invalid_payloads() {
        let bytes = [0, 128, 255, 10, 13, 127];
        let encoded = picture(2, 1, &bytes).unwrap();
        assert_eq!(read_picture(&encoded), Some((2, 1, bytes.to_vec())));
        assert!(read_picture("OP1 1 1\nab🌐").is_none());
        assert!(read_picture("OP1 1 1\nabcd").is_none());
        assert!(picture(1, 1, &[1, 2]).is_none());
        assert!(picture(usize::MAX, usize::MAX, &[]).is_none());
    }
    #[test]
    fn untrusted_text_roundtrips_and_malformed_frames_are_rejected() {
        let mut p = Page {
            back: true,
            saved: true,
            url: "https://example.com".into(),
            title: "Образец".into(),
            ..Default::default()
        };
        p.runs.push(Run {
            role: Role::Link,
            text: "<button>\nстрока".into(),
            target: "/a".into(),
        });
        let data = p.encode().unwrap();
        assert_eq!(Page::decode(&data), Some(p));
        assert!(Page::decode(data.trim_end_matches('\0')).is_none());
        assert!(Page::decode(&data.replace("\0g\0", "\0z\0")).is_none());
        assert!(Page::decode("OD1A\0bad\0").is_none());
        assert!(
            Page {
                title: "a\0b".into(),
                ..Default::default()
            }
            .encode()
            .is_none()
        );
    }
}
