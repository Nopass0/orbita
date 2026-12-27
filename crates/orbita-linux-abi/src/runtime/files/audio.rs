//! Output-only Linux OSS subset for Servo's GStreamer osssink. Only the
//! active browser workspace has a PCM queue. The virtual node is never
//! inserted into the ELF file overlay, even on a failed O_CREAT.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use super::{Descriptor, Machine, Rc, RefCell, Result};
use crate::memory::Memory;
#[cfg(feature = "tools")]
use orbita_sdk::view::media;
#[cfg(not(feature = "tools"))]
use crate::kernel::media;
use core::sync::atomic::{AtomicUsize, Ordering};

pub(super) const PATH: &str = "/dev/dsp";
const PLUGIN: &str = "/usr/lib/orbita/gstreamer-1.0/libgstossaudio.so";
const QUEUE_FRAMES: usize = 16384;
const BATCH_FRAMES: usize = 4096;
const S16_LE: i32 = 0x10;
static NEXT_ID: AtomicUsize = AtomicUsize::new(1);

fn pending() -> Result<usize> {
    if cfg!(any(target_os = "orbita", target_os = "uefi")) {
        media::browser_audio_pending()
            .filter(|n| *n <= QUEUE_FRAMES)
            .ok_or(13)
    } else {
        Err(13)
    }
}

impl Machine<'_> {
    pub(super) fn audio_permission(&self) -> Result<()> {
        if !self.fs.files.contains_key(PLUGIN) {
            return Err(13);
        }
        pending().map(|_| ())
    }

    pub(super) fn open_audio(&mut self, flags: u64) -> Result<u64> {
        // Sinks may add O_CLOEXEC, O_LARGEFILE, O_NOCTTY or O_NONBLOCK.
        if flags & !(super::CLOEXEC | 0x8000 | 0x100 | 0x800) != 1 {
            return Err(13);
        }
        self.audio_permission()?;
        if self.fds.values().any(|d| d.audio.is_some()) {
            return Err(16);
        }
        let mut desc = Descriptor::new(PATH.to_owned(), 0, flags);
        desc.audio = Some(Rc::new(RefCell::new(Output::new())));
        self.add(desc, 0)
    }
}

pub(super) struct Output {
    id: usize,
    rate: u32,
    channels: usize,
    shift: u32,
    fragments: usize,
    started: bool,
}

impl Output {
    fn new() -> Self {
        Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            rate: 48000,
            channels: 2,
            shift: 11,
            fragments: 6,
            started: false,
        }
    }

    pub(super) fn id(&self) -> usize {
        self.id
    }

    fn frame_bytes(&self) -> usize {
        2 * self.channels
    }

    fn space(&self, queued: usize) -> [usize; 4] {
        let block = 1 << self.shift;
        let capacity = self
            .fragments
            .min((QUEUE_FRAMES * self.frame_bytes()) / block);
        let free = (capacity * block).saturating_sub(queued.saturating_mul(self.frame_bytes()));
        [free / block, capacity, block, free]
    }

    fn clear(&mut self) {
        if self.started && cfg!(any(target_os = "orbita", target_os = "uefi")) {
            media::audio_clear();
        }
        self.started = false;
    }

    fn configure(&mut self, request: u32, arg: i32) -> Result<i32> {
        match request {
            0xc0045002 => {
                if arg > 0 {
                    self.rate = arg.clamp(8000, 48000) as u32;
                }
                Ok(self.rate as i32)
            }
            0xc0045003 => {
                self.channels = if arg == 0 { 1 } else { 2 };
                Ok(self.channels as i32 - 1)
            }
            0xc0045005 => Ok(S16_LE),
            0xc0045006 => {
                if arg > 0 {
                    self.channels = arg.min(2) as usize;
                }
                Ok(self.channels as i32)
            }
            0xc004500a => {
                self.shift = (arg as u32 & 0xffff).clamp(8, 12);
                self.fragments = ((arg as u32 >> 16) as usize).max(2);
                Ok(arg)
            }
            _ => Err(25),
        }
    }

    pub(super) fn ioctl(&mut self, vm: &mut Memory, request: u32, ptr: u64) -> Result<u64> {
        let value = match request {
            0x5000 => {
                self.clear();
                return Ok(0);
            }
            0x5008 => return Ok(0), // Writes already start playback.
            0xc0045004 => 1 << self.shift,
            0x8004500b => S16_LE,
            0x8004500f => 0, // No mapped buffers, triggers or capture.
            0x80045017 => (pending()? * self.frame_bytes()) as i32,
            0x8010500c => {
                let mut bytes = [0; 16];
                for (field, n) in bytes.chunks_exact_mut(4).zip(self.space(pending()?)) {
                    field.copy_from_slice(&(n as i32).to_le_bytes());
                }
                vm.write(ptr, &bytes)?;
                return Ok(0);
            }
            0xc0045002 | 0xc0045003 | 0xc0045005 | 0xc0045006 | 0xc004500a => {
                let mut bytes = [0; 4];
                vm.copy_out(ptr, &mut bytes)?;
                self.configure(request, i32::from_le_bytes(bytes))?
            }
            _ => return Err(25),
        };
        vm.write(ptr, &value.to_le_bytes())?;
        Ok(0)
    }

    pub(super) fn writable(&self) -> Result<bool> {
        Ok(self.space(pending()?)[3] >= self.frame_bytes())
    }

    fn write_len(&self, want: u64, queued: usize) -> Result<usize> {
        let width = self.frame_bytes();
        if want < width as u64 {
            return if want == 0 { Ok(0) } else { Err(22) };
        }
        let take = (want as usize / width)
            .min(self.space(queued)[3] / width)
            .min(BATCH_FRAMES);
        if take == 0 { Err(11) } else { Ok(take * width) }
    }

    fn downmix(&self, bytes: &[u8]) -> Vec<i16> {
        bytes
            .chunks_exact(self.frame_bytes())
            .map(|frame| {
                let left = i16::from_le_bytes([frame[0], frame[1]]);
                if self.channels == 1 {
                    left
                } else {
                    let right = i16::from_le_bytes([frame[2], frame[3]]);
                    ((i32::from(left) + i32::from(right)) / 2) as i16
                }
            })
            .collect()
    }

    pub(super) fn write(&mut self, vm: &Memory, at: u64, want: u64) -> Result<u64> {
        let count = self.write_len(want, pending()?)?;
        if count != 0 {
            let samples = self.downmix(&vm.read(at, count)?);
            if !media::audio(&samples, self.rate) {
                return Err(5);
            }
            self.started = true;
        }
        Ok(count as u64)
    }
}

// dup/fork share one stream and only the last descriptor flushes the queue.
impl Drop for Output {
    fn drop(&mut self) {
        self.clear()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    #[test]
    fn unprivileged_overlay_cannot_create_open_or_rebind_the_device() {
        let mut fs = Store::new();
        fs.insert(PLUGIN, vec![1]);
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"/dev/../dev/dsp\0").unwrap();
        m.vm.write(p + 32, b"/dev/null\0").unwrap();
        for flags in [0, 1, 2, 0x41, 0x201, 0x801, 0x20_0000] {
            assert_eq!(m.files(2, [p, flags, 0, 0, 0, 0]), Err(13));
        }
        assert_eq!(m.files(83, [p, 0o700, 0, 0, 0, 0]), Err(13));
        assert_eq!(m.files(88, [p + 32, p, 0, 0, 0, 0]), Err(13));
        assert!(!m.fs.files.contains_key(PATH));
        assert!(!m.fs.dirs.contains(PATH));
        assert!(!m.fs.links.contains_key(PATH));
    }

    #[test]
    fn oss_negotiation_limits_audio_memory_and_preserves_whole_frames() {
        let mut output = Output::new();
        assert_eq!(output.configure(0xc0045005, 0), Ok(16));
        assert_eq!(output.configure(0xc0045002, i32::MAX), Ok(48000));
        assert_eq!(output.configure(0xc0045002, 4000), Ok(8000));
        assert_eq!(output.configure(0xc0045006, 8), Ok(2));
        output.configure(0xc004500a, -1).unwrap();
        assert_eq!(output.space(0), [16, 16, 4096, 65536]);
        assert_eq!(output.write_len(u64::MAX, 0), Ok(16384));
        assert_eq!(output.write_len(981, 0), Ok(980));
        assert_eq!(output.write_len(3, 0), Err(22));
        assert_eq!(output.write_len(4, QUEUE_FRAMES), Err(11));
        assert_eq!(output.write_len(8, QUEUE_FRAMES - 1), Ok(4));
        let input = [i16::MIN, i16::MIN, i16::MAX, i16::MAX, 4567, -4567];
        let bytes: Vec<_> = input.iter().flat_map(|x| x.to_le_bytes()).collect();
        assert_eq!(output.downmix(&bytes), [i16::MIN, i16::MAX, 0]);
        assert_eq!(output.configure(0xc0045003, 0), Ok(0));
        assert_eq!(output.downmix(&bytes), input);
        assert_eq!(output.write_len(u64::MAX, 0), Ok(8192));
    }

    #[test]
    fn oss_descriptors_share_format_refuse_capture_and_do_not_accept_invalid_pointers() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let mut d = Descriptor::new(PATH.to_owned(), 0, 1);
        d.audio = Some(Rc::new(RefCell::new(Output::new())));
        #[cfg(not(target_os = "orbita"))]
        assert_eq!(d.poll_file(), crate::runtime::events::ERR);
        let fd = m.add(d, 0).unwrap();
        let alias = m.files(32, [fd, 0, 0, 0, 0, 0]).unwrap();
        let p = m.vm.allocate(4096, 4096, 3).unwrap() + 4092;
        assert_eq!(m.files(0, [alias, p, 4, 0, 0, 0]), Err(9));
        assert_eq!(m.file_data(alias as i32), Err(9));
        assert_eq!(m.files(16, [fd, 0x8010500d, p, 0, 0, 0]), Err(25));
        assert_eq!(m.files(16, [fd, 0xc0045002, p + 1, 0, 0, 0]), Err(14));
        m.vm.write(p, &24000i32.to_le_bytes()).unwrap();
        assert_eq!(m.files(16, [fd, 0xc0045002, p, 0, 0, 0]), Ok(0));
        m.vm.write(p, &[0; 4]).unwrap();
        assert_eq!(m.files(16, [alias, 0xc0045002, p, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.read(p, 4).unwrap(), 24000i32.to_le_bytes());
        assert_eq!(m.files(72, [fd, 4, 0x800, 0, 0, 0]), Ok(0));
        assert!(!m.defer_local_io(1, [alias, p, 4, 0, 0, 0]));
        assert_eq!(m.files(72, [alias, 4, 0, 0, 0, 0]), Ok(0));
        assert!(m.defer_local_io(1, [fd, p, 4, 0, 0, 0]));
    }
}
