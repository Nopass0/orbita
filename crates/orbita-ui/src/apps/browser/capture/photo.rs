//! Return just the decoded camera exposure's JPEG image segments. The
//! sensor can add EXIF coordinates, timestamps, comments or extra thumbnails.
//! Even an approved page must not get those bytes as a side effect.
use alloc::{format, string::String, vec::Vec};
use base64ct::{Base64, Encoding};

const SLICE: usize = 144 * 1024;

pub(super) struct Transfer {
    id: u32,
    bytes: Vec<u8>,
    offset: usize,
}

impl Transfer {
    pub(super) fn new(id: u32, data: &[u8]) -> Option<Self> {
        Some(Self {
            id,
            bytes: image(data)?,
            offset: 0,
        })
    }

    pub(super) fn next(&mut self, session: u32) -> (String, bool) {
        let end = (self.offset + SLICE).min(self.bytes.len());
        let chunk = Base64::encode_string(&self.bytes[self.offset..end]);
        self.offset = end;
        let done = end == self.bytes.len();
        let op = if done { 2 } else { 1 };
        (format!("[11,{session},{op},{},\"{chunk}\"]", self.id), done)
    }
}

fn image(data: &[u8]) -> Option<Vec<u8>> {
    if !data.starts_with(&[0xff, 0xd8]) || data.len() > orbita_mobile::camera::FRAME_LIMIT {
        return None;
    }
    let mut out = Vec::with_capacity(data.len());
    out.extend_from_slice(&data[..2]);
    let mut at = 2;
    let mut scan = false;
    while at < data.len() {
        if data[at] != 0xff {
            return None;
        }
        while *data.get(at)? == 0xff {
            at += 1;
        }
        let marker = data[at];
        at += 1;
        if marker == 0xd9 && scan {
            out.extend_from_slice(&[0xff, 0xd9]);
            return Some(out);
        }
        let length = u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?) as usize;
        if length < 2 {
            return None;
        }
        let bytes = data.get(at..at + length)?;
        match marker {
            // APP0..APP15 and COM may appear even between progressive scans.
            0xe0..=0xef | 0xfe => {}
            0xc0..=0xc2 | 0xc4 | 0xda | 0xdb | 0xdd => {
                out.extend_from_slice(&[0xff, marker]);
                out.extend_from_slice(bytes);
            }
            _ => return None,
        }
        at += length;
        if marker == 0xda {
            scan = true;
            let start = at;
            // A stuffed FF byte and restart markers belong to the entropy
            // data. A different marker begins another header or the EOI.
            loop {
                at += data.get(at..)?.iter().position(|&b| b == 0xff)?;
                if !matches!(*data.get(at + 1)?, 0 | 0xd0..=0xd7) {
                    break;
                }
                at += 2;
            }
            out.extend_from_slice(&data[start..at]);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strips_metadata_between_scans_and_at_both_ends_without_changing_image_bytes() {
        let input=b"\xff\xd8\xff\xe1\0\x08secret\xff\xda\0\x02\x11\xff\0\xff\xd2\x22\xff\xfe\0\x06date\xff\xda\0\x02\x43\xff\xd9private";
        let expected = b"\xff\xd8\xff\xda\0\x02\x11\xff\0\xff\xd2\x22\xff\xda\0\x02\x43\xff\xd9";
        assert_eq!(image(input).unwrap(), expected);
        for end in 0..input.len() - 7 {
            assert!(image(&input[..end]).is_none());
        }
        for bad in [
            &b"\xff\xd8\xff\xe0\0\0"[..],
            b"\xff\xd8\xff\xd9",
            b"\xff\xd8\xff\xff",
            b"\xff\xd8\xff\xe3\xff\xff",
        ] {
            assert!(image(bad).is_none());
        }
    }
    #[test]
    fn maximum_exposure_fits_four_bounded_messages() {
        let mut data = Vec::from(&b"\xff\xd8\xff\xda\0\x02"[..]);
        data.resize(orbita_mobile::camera::FRAME_LIMIT - 2, 42);
        data.extend_from_slice(&[0xff, 0xd9]);
        let mut job = Transfer::new(17, &data).unwrap();
        let mut result = Vec::new();
        for n in 0..4 {
            let (msg, done) = job.next(3);
            assert!(msg.len() < orbita_js::MESSAGE_BYTES);
            assert_eq!(done, n == 3);
            let row: serde_json::Value = serde_json::from_str(&msg).unwrap();
            assert_eq!((row[1].as_u64(), row[3].as_u64()), (Some(3), Some(17)));
            assert_eq!(row[2], if done { 2 } else { 1 });
            result.extend_from_slice(&Base64::decode_vec(row[4].as_str().unwrap()).unwrap());
        }
        assert_eq!(result, data);
    }
}
