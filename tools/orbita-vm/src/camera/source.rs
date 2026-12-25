//! A read-only, explicitly chosen virtual sensor. The host validates and
//! indexes complete JPEG frames once. No process, camera device, network
//! request, or file lookup can be initiated by the guest.
use orbita_mobile::camera::FRAME_LIMIT;
use std::{borrow::Cow, fs, io::Read, ops::Range, path::Path};

const DEMO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/orbita-ui/src/apps/video/spiral.avi"
));
const INPUT_LIMIT: usize = 16 * 1024 * 1024;
const FRAME_COUNT: usize = 4096;
const FORMAT: &str = "camera expects raw Motion JPEG, one JPEG, or an MJPEG AVI";

pub(super) struct Source {
    bytes: Cow<'static, [u8]>,
    index: Vec<Range<usize>>,
    current: usize,
}

impl Source {
    pub(super) fn load(path: Option<&Path>) -> Result<Self, String> {
        let data = if let Some(path) = path {
            if !fs::metadata(path)
                .map_err(|e| format!("camera input: {e}"))?
                .is_file()
            {
                return Err("camera input must be a regular file".into());
            }
            let file = fs::File::open(path).map_err(|e| format!("camera input: {e}"))?;
            let info = file.metadata().map_err(|e| e.to_string())?;
            if !info.is_file() || info.len() > INPUT_LIMIT as u64 {
                return Err("camera input exceeds 16 MiB or is not a file".into());
            }
            let mut bytes = Vec::with_capacity(info.len() as usize);
            file.take(INPUT_LIMIT as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| e.to_string())?;
            Cow::Owned(bytes)
        } else {
            Cow::Borrowed(DEMO)
        };
        Self::parse(data).ok_or_else(|| FORMAT.to_string())
    }

    fn parse(bytes: Cow<'static, [u8]>) -> Option<Self> {
        if bytes.len() > INPUT_LIMIT {
            return None;
        }
        let mut index = Vec::new();
        if bytes.starts_with(b"RIFF") {
            let size = word(&bytes, 4)?;
            if size.checked_add(8)? != bytes.len() || bytes.get(8..12)? != b"AVI " {
                return None;
            }
            let mut at = 12;
            while at < bytes.len() {
                let (tag, body) = chunk(&bytes, &mut at, bytes.len())?;
                if tag == b"LIST" && bytes[body.clone()].starts_with(b"movi") {
                    movie(&bytes, body.start + 4..body.end, &mut index, false)?;
                }
            }
        } else {
            let mut at = 0;
            while at < bytes.len() {
                if index.len() >= FRAME_COUNT {
                    return None;
                }
                let len = jpeg(&bytes[at..])?;
                index.push(at..at + len);
                at += len;
            }
        }
        (!index.is_empty()).then_some(Self {
            bytes,
            index,
            current: 0,
        })
    }

    pub(super) fn frame(&mut self) -> &[u8] {
        let here = self.current;
        self.current = (self.current + 1) % self.index.len();
        &self.bytes[self.index[here].clone()]
    }
}

fn word(bytes: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize)
}

fn chunk<'a>(bytes: &'a [u8], at: &mut usize, end: usize) -> Option<(&'a [u8], Range<usize>)> {
    let tag = bytes.get(*at..*at + 4)?;
    let len = word(bytes, *at + 4)?;
    let start = *at + 8;
    let stop = start.checked_add(len)?;
    *at = stop.checked_add(len & 1)?;
    (*at <= end).then_some((tag, start..stop))
}

fn movie(
    bytes: &[u8],
    range: Range<usize>,
    index: &mut Vec<Range<usize>>,
    nested: bool,
) -> Option<()> {
    let mut at = range.start;
    while at < range.end {
        let (tag, body) = chunk(bytes, &mut at, range.end)?;
        if tag == b"LIST" && !nested && bytes[body.clone()].starts_with(b"rec ") {
            movie(bytes, body.start + 4..body.end, index, true)?;
        } else if matches!(&tag[2..], b"dc" | b"db") {
            if index.len() >= FRAME_COUNT || body.len() > FRAME_LIMIT {
                return None;
            }
            if body.is_empty() {
                // The guest's AVI recorder uses these chunks to keep a
                // static or dropped frame on screen for another tick.
                index.push(index.last()?.clone());
                continue;
            }
            let len = jpeg(&bytes[body.clone()])?;
            if len != body.len() {
                return None;
            }
            index.push(body);
        }
    }
    Some(())
}

fn short(bytes: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?) as usize)
}

/// Find the true end marker, ignoring embedded thumbnails, stuffed FF
/// data bytes and restart markers. Never scan past a single frame budget.
fn jpeg(bytes: &[u8]) -> Option<usize> {
    let bytes = &bytes[..bytes.len().min(FRAME_LIMIT)];
    if !bytes.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    let mut pos = 2;
    let mut dimensions = false;
    let mut entropy = false;
    let mut has_scan = false;
    loop {
        if entropy {
            pos += bytes.get(pos..)?.iter().position(|&v| v == 0xff)?;
        }
        if *bytes.get(pos)? != 0xff {
            return None;
        }
        while *bytes.get(pos)? == 0xff {
            pos += 1;
        }
        let marker = *bytes.get(pos)?;
        pos += 1;
        match marker {
            0 | 0xd0..=0xd7 if entropy => continue,
            0xd9 => return (dimensions && has_scan).then_some(pos),
            0 | 1 | 0xd0..=0xd8 => return None,
            _ => {}
        }
        entropy = false;
        let length = short(bytes, pos)?;
        let body = bytes.get(pos + 2..pos + length)?;
        if matches!(marker, 0xc0..=0xc2) {
            let h = short(body, 1)?;
            let w = short(body, 3)?;
            if dimensions
                || body.first() != Some(&8)
                || !(1..=1920).contains(&w)
                || !(1..=1920).contains(&h)
                || w * h > orbita_mobile::camera::PIXEL_LIMIT
            {
                return None;
            }
            dimensions = true;
        } else if marker == 0xda {
            if !dimensions || body.len() < 6 {
                return None;
            }
            entropy = true;
            has_scan = true;
        }
        pos += length;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_contains_exactly_the_avi_jpegs_and_loops() {
        let mut source = Source::load(None).unwrap();
        assert_eq!(source.index.len(), 48);
        let first = source.frame().to_vec();
        for _ in 1..48 {
            let bytes = source.frame();
            assert_eq!(bytes.len(), jpeg(bytes).unwrap());
        }
        assert_eq!(source.frame(), first);
        let mut copy = Vec::new();
        copy.extend_from_slice(&first);
        copy.extend_from_slice(source.frame());
        let mut raw = Source::parse(Cow::Owned(copy)).unwrap();
        assert_eq!(raw.frame(), first);
        assert_ne!(raw.frame(), first);
        assert_eq!(raw.frame(), first);
    }

    #[test]
    fn avi_hold_chunks_reuse_the_last_frame_without_copying() {
        let mut source = Source::load(None).unwrap();
        let jpeg = source.frame();
        let hold = b"00dc\0\0\0\0";
        let mut chunks = b"00dc".to_vec();
        chunks.extend_from_slice(&(jpeg.len() as u32).to_le_bytes());
        chunks.extend_from_slice(jpeg);
        if jpeg.len() & 1 != 0 {
            chunks.push(0);
        }
        chunks.extend_from_slice(hold);
        let mut index = Vec::new();
        movie(&chunks, 0..chunks.len(), &mut index, false).unwrap();
        assert_eq!(index.len(), 2);
        assert_eq!(index[0], index[1]);
        assert_eq!(&chunks[index[0].clone()], jpeg);
        assert!(movie(hold, 0..hold.len(), &mut Vec::new(), false).is_none());
    }

    #[test]
    fn app_segments_containing_jpegs_cannot_split_frames() {
        let mut source = Source::load(None).unwrap();
        let first = source.frame().to_vec();
        let mut nested = vec![0xff, 0xd8, 0xff, 0xe1];
        nested.extend_from_slice(&((first.len() + 2) as u16).to_be_bytes());
        nested.extend_from_slice(&first);
        nested.extend_from_slice(&first[2..]);
        let mut p = Source::parse(Cow::Owned([&nested[..], &first[..]].concat())).unwrap();
        assert_eq!(p.frame(), nested);
        assert_eq!(p.frame(), first);
    }

    #[test]
    fn invalid_or_truncated_sources_have_no_usable_prefix() {
        let mut file = DEMO.to_vec();
        let body = file.windows(4).position(|w| w == b"movi").unwrap() + 4;
        file[body + 4..body + 8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Source::parse(Cow::Owned(file)).is_none());
        let mut source = Source::load(None).unwrap();
        let jpeg = source.frame().to_vec();
        for length in [0, 2, 100, jpeg.len() - 2, jpeg.len() - 1] {
            assert!(Source::parse(Cow::Owned(jpeg[..length].to_vec())).is_none());
        }
        assert!(Source::parse(Cow::Owned([&jpeg[..], b"\xff\xd8"].concat())).is_none());
        let mut huge = jpeg.clone();
        let start = huge.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
        huge[start + 5..start + 9].fill(0xff);
        assert!(Source::parse(Cow::Owned(huge)).is_none());
        let mut over = jpeg;
        over.splice(over.len() - 2..over.len() - 2, vec![0; FRAME_LIMIT]);
        assert!(Source::parse(Cow::Owned(over)).is_none());
    }

    #[test]
    fn selected_regular_file_is_read_once_and_never_modified() {
        let dir = std::env::temp_dir();
        assert!(Source::load(Some(&dir)).is_err());
        let path = dir.join(format!("orbita-vm-camera-test-{}.mjpg", std::process::id()));
        let first = Source::load(None).unwrap().frame().to_vec();
        {
            use std::io::Write;
            let mut file = fs::File::create_new(&path).unwrap();
            file.write_all(&first).unwrap();
        }
        let result = Source::load(Some(&path));
        let reread = fs::read(&path);
        fs::remove_file(&path).unwrap();
        assert_eq!(result.unwrap().frame(), first);
        assert_eq!(reread.unwrap(), first);
    }
}
