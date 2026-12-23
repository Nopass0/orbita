//! Incremental recognition of the boot marker in a session-owned log.

use super::Guest;
use std::io::{self, Read, Seek, SeekFrom};

const CHUNK: usize = 4096;
pub(super) const GUI_MARKER: &str = "Orbita OS: gui first frame (software)";
pub(super) const PHONE_MARKER: &str = "Orbita OS: phone shell ready";
const _: () = assert!(GUI_MARKER.len() >= PHONE_MARKER.len());
const OVERLAP: usize = GUI_MARKER.len() - 1;

#[derive(Default)]
pub(super) struct BootLog {
    guest: Guest,
    saw_frame: bool,
    saw_phone: bool,
    consumed: u64,
    tail: Option<([u8; OVERLAP], usize)>,
}

impl BootLog {
    pub(super) fn new(guest: Guest) -> Self {
        Self { guest, ..Self::default() }
    }

    /// Scan only new bytes up to this poll's observed file length.
    ///
    /// An incomplete marker may span chunks or writes. Truncation and a
    /// file larger than the budget are errors, even if the prefix matches.
    pub(super) fn poll<R: Read + Seek>(
        &mut self, reader: &mut R, length: u64, limit: u64,
    ) -> io::Result<bool> {
        if length > limit {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData, "QEMU serial log exceeded the smoke budget",
            ));
        }
        if length < self.consumed {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData, "QEMU serial log was truncated during smoke",
            ));
        }
        if length == self.consumed {
            return Ok(false);
        }
        reader.seek(SeekFrom::Start(self.consumed))?;
        let mut buf = [0; CHUNK + OVERLAP];
        let mut carried = 0;
        if let Some((tail, count)) = &self.tail {
            carried = *count;
            buf[..carried].copy_from_slice(&tail[..carried]);
        }
        while self.consumed < length {
            let incoming = (length - self.consumed).min(CHUNK as u64) as usize;
            let end = carried + incoming;
            reader.read_exact(&mut buf[carried..end])?;
            self.saw_frame |= buf[..end].windows(GUI_MARKER.len())
                .any(|text| text == GUI_MARKER.as_bytes());
            if self.guest == Guest::Phone {
                self.saw_phone |= buf[..end].windows(PHONE_MARKER.len())
                    .any(|text| text == PHONE_MARKER.as_bytes());
            }
            carried = OVERLAP.min(end);
            buf.copy_within(end - carried..end, 0);
            self.consumed += incoming as u64;
        }
        let mut tail = [0; OVERLAP];
        tail[..carried].copy_from_slice(&buf[..carried]);
        self.tail = Some((tail, carried));
        Ok(self.saw_frame && (self.guest == Guest::Desktop || self.saw_phone))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn recognizes_the_marker_across_reads_and_polls() {
        let mut source = vec![b'.'; CHUNK - 4];
        source.extend_from_slice(GUI_MARKER.as_bytes());
        let mut reader = Cursor::new(source.as_slice());
        let mut scan = BootLog::default();
        assert!(!scan.poll(&mut reader, CHUNK as u64, 16384).unwrap());
        assert!(!scan.poll(&mut reader, CHUNK as u64, 16384).unwrap());
        assert!(scan.poll(&mut reader, source.len() as u64, 16384).unwrap());
        assert_eq!(scan.consumed, source.len() as u64);
    }

    #[test]
    fn phone_requires_both_frame_and_ready_even_when_split_or_reordered() {
        for (first, second) in [(GUI_MARKER, PHONE_MARKER), (PHONE_MARKER, GUI_MARKER)] {
            let mut log = first.as_bytes().to_vec();
            log.resize(CHUNK - 6, b'.');
            log.extend_from_slice(second.as_bytes());
            let mut reader = Cursor::new(&log);
            let mut scan = BootLog::new(Guest::Phone);
            assert!(!scan.poll(&mut reader, first.len() as u64, 16384).unwrap());
            assert!(!scan.poll(&mut reader, CHUNK as u64, 16384).unwrap());
            assert!(scan.poll(&mut reader, log.len() as u64, 16384).unwrap());
        }
    }

    #[test]
    fn reads_each_byte_once_as_the_log_grows() {
        let source = vec![b'.'; 32 * CHUNK];
        let mut reader = Cursor::new(source);
        let mut scan = BootLog::default();
        let mut prior_whole_file_reads = 0;
        for step in 1..=32u64 {
            let bytes = step * CHUNK as u64;
            assert!(!scan.poll(&mut reader, bytes, 256 * 1024).unwrap());
            prior_whole_file_reads += bytes;
            assert_eq!(reader.position(), bytes);
        }
        assert_eq!(scan.consumed, 131072);
        assert_eq!(prior_whole_file_reads, 2162688);
    }

    #[test]
    fn rejects_growth_past_budget_and_truncation_without_accepting_a_marker() {
        let mut reader = Cursor::new(GUI_MARKER.as_bytes());
        let mut scan = BootLog::default();
        assert_eq!(scan.poll(&mut reader, GUI_MARKER.len() as u64, 8).unwrap_err().kind(),
                   io::ErrorKind::InvalidData);
        assert_eq!(reader.position(), 0);
        assert!(!scan.poll(&mut reader, 8, 8).unwrap());
        assert_eq!(scan.poll(&mut reader, 7, 8).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }
}
