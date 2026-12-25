//! One-at-a-time requests over the named Orbit camera virtio-serial port.
//! The receiver handles arbitrary descriptor boundaries. A closed or hidden
//! camera cannot issue requests, and unsolicited data never creates a frame.
use alloc::vec::Vec;

/// Maximum encoded length of a single JPEG. Pixel bounds are independent.
pub const FRAME_LIMIT: usize = 512 * 1024;
/// Decoding is limited to the pixel area of a single 1080p image.
pub const PIXEL_LIMIT: usize = 1920 * 1080;
/// Time allowed for delivery, including fragmented VirtIO transfers.
pub const TIMEOUT_MS: u64 = 3000;
/// Number of bytes in a guest request (magic and sequence number).
pub const REQUEST_SIZE: usize = 8;
/// Number of bytes immediately preceding a JPEG in a reply.
pub const HEADER_SIZE: usize = 12;

/// An individual camera read has no side effects on other devices.
#[derive(Debug, Default, PartialEq, Eq)]
pub enum Capture {
    /// No named port with a connected host was found.
    #[default]
    Offline,
    /// A request is in flight or waiting for transport space.
    Pending,
    /// An incomplete reply expired. The next read starts a new request.
    TimedOut,
    /// The length or JPEG delimiters were invalid.
    Invalid,
    /// A complete compressed picture for the active view.
    Jpeg(Vec<u8>),
}

/// A bounded camera request. Request zero is reserved for idle state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request(u32);

impl Request {
    fn encode(self) -> [u8; REQUEST_SIZE] {
        let mut bytes = *b"OCR1\0\0\0\0";
        bytes[4..].copy_from_slice(&self.0.to_le_bytes());
        bytes
    }

    /// Parse one complete request. No paths or other host options are
    /// accepted over this channel.
    pub fn parse(bytes: [u8; REQUEST_SIZE]) -> Option<Self> {
        let sequence = u32::from_le_bytes(bytes[4..].try_into().ok()?);
        (&bytes[..4] == b"OCR1" && sequence != 0).then_some(Self(sequence))
    }

    /// Prefix for one JPEG response of the indicated compressed byte size.
    pub fn header(self, length: usize) -> Option<[u8; HEADER_SIZE]> {
        if !(4..=FRAME_LIMIT).contains(&length) {
            return None;
        }
        let mut result = *b"OCF1\0\0\0\0\0\0\0\0";
        result[4..8].copy_from_slice(&self.0.to_le_bytes());
        result[8..].copy_from_slice(&(length as u32).to_le_bytes());
        Some(result)
    }
}

/// Receiver for one port generation. Keep the sequence across reconnects.
/// No outstanding operation is implicitly repeated after a timeout.
#[derive(Default)]
pub struct Receiver {
    sequence: u32,
    active: Option<(u64, u64)>,
    prefix: [u8; HEADER_SIZE],
    received: usize,
    target: usize,
    buffer: Vec<u8>,
    done: Option<Capture>,
}

impl Receiver {
    /// Discard any outstanding request and release the compressed frame.
    pub fn reset(&mut self) {
        *self = Self {
            sequence: self.sequence,
            ..Self::default()
        };
    }

    /// Supply received bytes without initiating another read. A stale reply
    /// is discarded without allocating its advertised payload length.
    pub fn input(&mut self, mut bytes: &[u8]) {
        if self.active.is_none() || self.done.is_some() {
            return;
        }
        while self.received < HEADER_SIZE {
            let Some((&b, rest)) = bytes.split_first() else {
                return;
            };
            bytes = rest;
            if self.received < 8 && self.prefix[self.received] != b {
                // The expected prefix is OCF1 followed by the sequence.
                // Remember an incomplete magic header at a packet boundary.
                self.received = usize::from(b == b'O');
                continue;
            }
            if self.received >= 8 {
                self.prefix[self.received] = b;
            }
            self.received += 1;
            if self.received == HEADER_SIZE {
                let n = u32::from_le_bytes([
                    self.prefix[8],
                    self.prefix[9],
                    self.prefix[10],
                    self.prefix[11],
                ]) as usize;
                if !(4..=FRAME_LIMIT).contains(&n) || self.buffer.try_reserve_exact(n).is_err() {
                    self.done = Some(Capture::Invalid);
                    return;
                }
                self.target = n;
            }
        }
        let n = bytes.len().min(self.target - self.buffer.len());
        self.buffer.extend_from_slice(&bytes[..n]);
        if self.buffer.len() == self.target {
            let data = core::mem::take(&mut self.buffer);
            self.done = Some(
                if data.starts_with(&[0xff, 0xd8]) && data.ends_with(&[0xff, 0xd9]) {
                    Capture::Jpeg(data)
                } else {
                    Capture::Invalid
                },
            );
        }
    }

    /// Poll the active view. A different owner cannot receive a previous
    /// owner's exposure. A failed submission leaves no phantom transaction.
    pub fn poll(&mut self, owner: u64, ms: u64, submit: impl FnOnce(&[u8]) -> bool) -> Capture {
        if let Some((current, since)) = self.active {
            if current != owner {
                self.reset();
            } else if ms.saturating_sub(since) > TIMEOUT_MS {
                self.reset();
                return Capture::TimedOut;
            } else if let Some(result) = self.done.take() {
                self.reset();
                return result;
            } else {
                return Capture::Pending;
            }
        }
        let request = Request(self.sequence.wrapping_add(1).max(1));
        if submit(&request.encode()) {
            self.sequence = request.0;
            self.active = Some((owner, ms));
            self.prefix[..4].copy_from_slice(b"OCF1");
            self.prefix[4..8].copy_from_slice(&self.sequence.to_le_bytes());
        }
        Capture::Pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn begin(r: &mut Receiver, owner: u64, ms: u64) -> Request {
        let mut id = None;
        assert_eq!(
            r.poll(owner, ms, |data| {
                id = Request::parse(data.try_into().unwrap());
                true
            }),
            Capture::Pending
        );
        id.unwrap()
    }

    fn reply(request: Request, jpeg: &[u8]) -> Vec<u8> {
        [&request.header(jpeg.len()).unwrap()[..], jpeg].concat()
    }

    #[test]
    fn every_descriptor_boundary_and_oversized_last_chunk() {
        let jpeg = [0xff, 0xd8, 0, 1, 2, 3, 0xff, 0xd9];
        for split in 0..=HEADER_SIZE + jpeg.len() {
            let mut r = Receiver::default();
            let answer = reply(begin(&mut r, 4, 1), &jpeg);
            r.input(&answer[..split]);
            r.input(&answer[split..]);
            r.input(&answer);
            assert_eq!(r.poll(4, 2, |_| panic!()), Capture::Jpeg(jpeg.to_vec()));
        }
    }

    #[test]
    fn max_sized_picture_is_bounded_and_a_second_request_requires_demand() {
        let mut r = Receiver::default();
        let req = begin(&mut r, 7, 22);
        let mut jpeg = vec![10; FRAME_LIMIT];
        jpeg[..2].copy_from_slice(&[0xff, 0xd8]);
        jpeg[FRAME_LIMIT - 2..].copy_from_slice(&[0xff, 0xd9]);
        let data = reply(req, &jpeg);
        for part in data.chunks(2048) {
            r.input(part);
        }
        assert_eq!(r.poll(7, 40, |_| panic!()), Capture::Jpeg(jpeg));
        assert_eq!(r.buffer.capacity(), 0);
        r.input(&data);
        assert!(r.done.is_none());
        assert_eq!(r.buffer.capacity(), 0);
    }

    #[test]
    fn busy_timeout_stale_reply_and_switching_views() {
        let mut r = Receiver::default();
        assert_eq!(r.poll(4, 1, |_| false), Capture::Pending);
        let first = begin(&mut r, 4, 2);
        assert_eq!(r.poll(4, 5, |_| panic!()), Capture::Pending);
        let jpeg = [0xff, 0xd8, 0xff, 0xd9];
        let before = reply(first, &jpeg);
        r.input(&before[..13]);
        assert_eq!(r.poll(4, TIMEOUT_MS + 3, |_| panic!()), Capture::TimedOut);
        let next = begin(&mut r, 4, 4002);
        assert_ne!(first, next);
        r.input(&before[13..]);
        r.input(&before);
        assert_eq!(r.poll(4, 4003, |_| panic!()), Capture::Pending);
        r.input(&reply(next, &jpeg));
        let after = begin(&mut r, 5, 4004);
        assert_ne!(next, after);
        r.input(&reply(next, &jpeg));
        assert_eq!(r.poll(5, 4005, |_| panic!()), Capture::Pending);
        r.input(&reply(after, &jpeg));
        assert_eq!(r.poll(5, 4006, |_| panic!()), Capture::Jpeg(jpeg.to_vec()));
    }

    #[test]
    fn rejects_invalid_lengths_and_framing_before_decode() {
        for field in [0, 1, 3, FRAME_LIMIT as u32 + 1, u32::MAX] {
            let mut r = Receiver::default();
            let request = begin(&mut r, 5, 4);
            assert!(request.header(field as usize).is_none());
            let mut data = request.header(4).unwrap();
            data[8..].copy_from_slice(&field.to_le_bytes());
            r.input(&data);
            assert_eq!(r.buffer.capacity(), 0);
            assert_eq!(r.poll(5, 5, |_| panic!()), Capture::Invalid);
        }
        let mut r = Receiver::default();
        let request = begin(&mut r, 5, 7);
        r.input(&reply(request, b"png-data"));
        assert_eq!(r.poll(5, 8, |_| panic!()), Capture::Invalid);
        assert!(Request::parse(*b"OCR1\0\0\0\0").is_none());
        assert!(Request::parse(*b"OCR2\0\0\0\x01").is_none());
    }
}
