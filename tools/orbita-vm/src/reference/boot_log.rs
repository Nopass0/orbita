//! Incremental recognition of the boot marker in a session-owned log.

use super::Guest;
use std::io::{self, Read, Seek, SeekFrom};

const CHUNK: usize = 4096;
pub(super) const GUI_MARKER: &str = "Orbita OS: gui first frame (software)";
pub(super) const PHONE_MARKER: &str = "Orbita OS: phone scanout=480x1040 presented";
pub(super) const VULKAN_MARKER: &str = "Orbita OS: display compositor=Vulkan/Venus scanout=virtio-gpu";
pub(super) const VIRGL_MARKER: &str = "Orbita OS: display compositor=VirGL scanout=virtio-gpu";
pub(super) const PCM: &str = "Orbita OS: audio output = AC97 PCM 48000 Hz stereo";
pub(super) const SAMPLE: &str = "Orbita OS: sensor samples available=true";
const GPU_FRAME: &str = "Orbita OS: gui first frame on GPU";
const OVERLAP: usize = VULKAN_MARKER.len() - 1;

#[derive(Default)]
pub(super) struct BootLog {
    guest: Guest,
    saw_frame: bool,
    saw_profile: bool,
    need_sample: bool,
    need_pcm: bool,
    consumed: u64,
    tail: Option<([u8; OVERLAP], usize)>,
}

impl BootLog {
    pub(super) fn new(guest: Guest) -> Self {
        Self { guest, ..Self::default() }
    }

    pub(super) fn with_sensors(mut self, attached: bool) -> Self {
        self.need_sample = attached;
        self
    }

    pub(super) fn with_audio(mut self, attached: bool) -> Self {
        self.need_pcm = attached;
        self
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
            let frame = match self.guest {
                Guest::Virgl | Guest::Vulkan => GPU_FRAME,
                _ => GUI_MARKER,
            };
            let profile = self.guest.marker();
            self.saw_frame |= buf[..end].windows(frame.len()).any(|text| text == frame.as_bytes());
            self.saw_profile |= buf[..end].windows(profile.len()).any(|text| text == profile.as_bytes());
            if self.need_sample {
                self.need_sample = !buf[..end].windows(SAMPLE.len()).any(|text| text == SAMPLE.as_bytes());
            }
            if self.need_pcm {
                self.need_pcm = !buf[..end].windows(PCM.len()).any(|text| text == PCM.as_bytes());
            }
            carried = OVERLAP.min(end);
            buf.copy_within(end - carried..end, 0);
            self.consumed += incoming as u64;
        }
        let mut tail = [0; OVERLAP];
        tail[..carried].copy_from_slice(&buf[..carried]);
        self.tail = Some((tail, carried));
        Ok(self.saw_frame && self.saw_profile && !self.need_sample && !self.need_pcm)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn requested_output_needs_a_real_ac97_marker() {
        let mut scan=BootLog::new(Guest::Desktop).with_audio(true);
        let mut log=format!("{GUI_MARKER}\nOrbita OS: audio output = PC speaker\n");
        let seen=log.len();
        log.push_str(PCM);
        let mut reader=Cursor::new(log.as_bytes());
        assert!(!scan.poll(&mut reader, seen as u64+7, 8192).unwrap());
        assert!(scan.poll(&mut reader, log.len() as u64, 8192).unwrap());
    }

    #[test]
    fn compute_readback_and_gl_fallback_do_not_count_as_a_vulkan_frame(){
        let mut data=format!("{GUI_MARKER}\nVenus vkCmdDispatch compose RGBA8 65536/65536 readback=exact\n{VIRGL_MARKER}\n{GPU_FRAME}");
        let mut scan=BootLog::new(Guest::Vulkan);
        data.push_str(&VULKAN_MARKER[..16]);
        assert!(!scan.poll(&mut Cursor::new(data.as_bytes()),data.len()as u64,8192).unwrap());
        data.push_str(&VULKAN_MARKER[16..]);
        assert!(scan.poll(&mut Cursor::new(data.as_bytes()),data.len()as u64,8192).unwrap());
        assert!(!BootLog::new(Guest::Virgl).poll(&mut Cursor::new(GPU_FRAME),GPU_FRAME.len()as u64,8192).unwrap());
    }

    #[test]
    fn sensor_smoke_requires_a_real_sample_and_a_frame_in_either_order() {
        let first = format!("{GUI_MARKER}\n{PHONE_MARKER}\nOrbita OS: sensor port connected=true\n");
        for log in [format!("{first}{SAMPLE}"), format!("{SAMPLE}\n{first}")] {
            let mut scan = BootLog::new(Guest::Phone).with_sensors(true);
            let mut reader = Cursor::new(log.as_bytes());
            let split = if log.starts_with(SAMPLE) { SAMPLE.len() + 5 } else { first.len() + 12 };
            assert!(!scan.poll(&mut reader, split as u64, 8192).unwrap());
            assert!(scan.poll(&mut reader, log.len() as u64, 8192).unwrap());
        }
        let mut scan = BootLog::new(Guest::Phone).with_sensors(true);
        let stale = format!("{first}Orbita OS: sensor samples available=false");
        assert!(!scan.poll(&mut Cursor::new(stale.as_bytes()), stale.len() as u64, 8192).unwrap());
    }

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
    fn a_gop_fallback_is_not_a_phone_scanout() {
        let log = format!("{GUI_MARKER}\nOrbita OS: phone shell ready\nOrbita OS: phone scanout=600x1024 presented");
        assert!(!BootLog::new(Guest::Phone)
            .poll(&mut Cursor::new(log.as_bytes()), log.len() as u64, 8192).unwrap());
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
