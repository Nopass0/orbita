//! Polled Intel 82801AA AC'97 PCM output. Each client owns bounded mono
//! samples. Only the device owner touches DMA memory or the mixer ports.
use alloc::{boxed::Box, collections::VecDeque, vec, vec::Vec};
use core::sync::atomic::{Ordering, fence};
use orbita_arch_x86_64::io::Port;
use crate::{PciAddress, enable_bus_master, read_config_u32};

const RATE: u32 = 48_000;
const FRAMES: usize = 480;
const SAMPLES: usize = FRAMES * 2;
const QUEUE: usize = 16384;
/// Per-process PCM voices supported by the shared desktop output.
pub const MAX_CLIENTS: usize = 16;
const SLOTS: usize = 32;
const AHEAD: usize = 5;

struct Voice {
    pid: u32,
    rate: u32,
    fraction: u32,
    samples: VecDeque<i16>,
}

impl Voice {
    fn next(&mut self) -> i32 {
        let Some(&a) = self.samples.front() else { return 0 };
        let b = self.samples.get(1).copied().unwrap_or(a);
        let value = i32::from(a) + (((i64::from(b) - i64::from(a)) * i64::from(self.fraction)) / i64::from(RATE)) as i32;
        self.fraction += self.rate;
        if self.fraction >= RATE {
            self.fraction -= RATE;
            self.samples.pop_front();
        }
        value
    }
}

/// Bounded PCM queues shared with the native desktop audio callback.
#[derive(Default)]
pub struct Mixer(Vec<Voice>);

impl Mixer {
    /// Return the queued input samples for one process.
    pub fn pending(&self, pid: u32) -> usize {
        self.0.iter().find(|v| v.pid == pid).map_or(0, |v| v.samples.len())
    }

    /// Queue one little-endian signed 16-bit mono block or refuse it as a whole.
    pub fn enqueue(&mut self, pid: u32, rate: u32, bytes: &[u8]) -> bool {
        if !(8_000..=RATE).contains(&rate) || bytes.is_empty() || bytes.len() % 2 != 0
            || bytes.len() > 8192 { return false; }
        let slot = self.0.iter().position(|v| v.pid == pid).unwrap_or(self.0.len());
        if slot == self.0.len() {
            if slot >= MAX_CLIENTS { return false; }
            self.0.push(Voice { pid, rate, fraction: 0, samples: VecDeque::new() });
        }
        let voice = &mut self.0[slot];
        if voice.rate != rate {
            voice.samples.clear();
            voice.fraction = 0;
            voice.rate = rate;
        }
        let count = bytes.len() / 2;
        if voice.samples.len() + count > QUEUE || voice.samples.try_reserve(count).is_err() {
            return false;
        }
        voice.samples.extend(bytes.chunks_exact(2).map(|p| i16::from_le_bytes([p[0], p[1]])));
        true
    }

    /// Forget unplayed input and the resampling phase of a single process.
    pub fn clear(&mut self, pid: u32) {
        self.0.retain(|v| v.pid != pid);
    }

    /// Whether the audio pump needs to consume more samples.
    pub fn active(&self) -> bool {
        self.0.iter().any(|v| !v.samples.is_empty())
    }

    /// Mix at 48 kHz, writing stereo silence for inactive channels in a
    /// newly acquired buffer. An idle mixer never reads or writes the buffer.
    pub fn mix(&mut self, frame: &mut [i16], volume: f32, existing: bool) -> bool {
        let gain = (volume.clamp(0., 1.) * 256. + 0.5) as i32;
        self.render(frame, gain, existing)
    }

    fn fill(&mut self, frame: &mut [i16; SAMPLES], gain: i32) -> bool {
        self.render(frame, gain, false)
    }

    fn render(&mut self, frame: &mut [i16], gain: i32, existing: bool) -> bool {
        let gain = gain.clamp(0, 256) as u32;
        self.blend::<256, false>(frame, existing, |_| gain, None)
    }

    /// Snapshot the owner and the presence of queued input, never the PCM bytes.
    pub fn clients(&self) -> impl Iterator<Item = (u32, bool)> + '_ {
        self.0.iter().map(|v| (v.pid, !v.samples.is_empty()))
    }

    /// Mix private process queues into one stereo block. Gain is the product
    /// of the master, application and process percentages, in 0..=1_000_000.
    /// Sample it once per owner per block. Muted queues still advance.
    /// If requested, report the linear peak after gain for each voice.
    pub fn mix_clients(
        &mut self,
        frame: &mut [i16],
        existing: bool,
        gain: impl FnMut(u32) -> u32,
        peaks: Option<&mut [(u32, u16); MAX_CLIENTS]>,
    ) -> bool {
        if peaks.is_some() {
            self.blend::<1_000_000, true>(frame, existing, gain, peaks)
        } else {
            self.blend::<1_000_000, false>(frame, existing, gain, None)
        }
    }

    fn blend<const SCALE: i64, const WATCH: bool>(
        &mut self,
        frame: &mut [i16],
        existing: bool,
        mut gain: impl FnMut(u32) -> u32,
        peaks: Option<&mut [(u32, u16); MAX_CLIENTS]>,
    ) -> bool {
        if frame.is_empty() || frame.len() % 2 != 0 || !self.active() {
            return false;
        }
        // 16 * 32768 * 1_000_000 fits in i64, but exceeds i32. Sum
        // unrounded contributions before the final conversion to PCM.
        let mut gains = [0; MAX_CLIENTS];
        let mut high = [0u64; MAX_CLIENTS];
        for (level, voice) in gains.iter_mut().zip(&self.0) {
            if !voice.samples.is_empty() {
                *level = i64::from(gain(voice.pid)).min(SCALE);
            }
        }
        for pair in frame.chunks_exact_mut(2) {
            let mut sum = 0;
            for (i, voice) in self.0.iter_mut().enumerate() {
                let value = i64::from(voice.next()) * gains[i];
                sum += value;
                if WATCH {
                    high[i] = high[i].max(value.unsigned_abs());
                }
            }
            let mixed = sum / SCALE;
            for channel in pair {
                let base = if existing { i64::from(*channel) } else { 0 };
                *channel = (mixed + base).clamp(-32768, 32767) as i16;
            }
        }
        if let Some(peaks) = peaks {
            peaks.fill((0, 0));
            for ((slot, voice), peak) in peaks.iter_mut().zip(&self.0).zip(high) {
                *slot = (voice.pid, (peak / SCALE as u64) as u16);
            }
        }
        true
    }
}

#[repr(C, align(64))]
struct Descriptors([[u32; 2]; SLOTS]);

/// AC'97 output stream backed by a bus-master descriptor ring in low memory.
pub struct Ac97 {
    port: u16,
    _descriptors: Box<Descriptors>,
    buffers: Vec<[i16; SAMPLES]>,
    mixer: Mixer,
    next: usize,
    running: bool,
}

fn io_bar(raw: u32, range: u16) -> Option<u16> {
    let base = u16::try_from(raw & !3).ok()?;
    (raw & 1 == 1 && base >= 0x100 && base.checked_add(range - 1).is_some()).then_some(base)
}

fn slots_available(next: usize, current: usize, halted: bool) -> usize {
    let busy = if halted { 0 } else { (next + SLOTS - current) % SLOTS };
    AHEAD.saturating_sub(busy)
}

impl Ac97 {
    /// Initialise a claimed 8086:2415 controller with firmware-assigned I/O BARs.
    ///
    /// # Safety
    /// Requires exclusive PCI/port access and identity-mapped coherent DMA RAM.
    pub unsafe fn start(address: PciAddress) -> Result<Self, &'static str> {
        if read_config_u32(address, 0) != 0x2415_8086 { return Err("ac97: unsupported device"); }
        let nam = io_bar(read_config_u32(address, 0x10), 256).ok_or("ac97: no mixer")?;
        let bm = io_bar(read_config_u32(address, 0x14), 64).ok_or("ac97: no bus master")?;
        let port = bm + 0x10;
        let mut table = Box::new(Descriptors([[0; 2]; SLOTS]));
        let table_addr = u32::try_from(table.0.as_ptr() as usize).map_err(|_| "ac97: table above 4 GiB")?;
        let buffers = vec![[0i16; SAMPLES]; SLOTS];
        for (descriptor, buf) in table.0.iter_mut().zip(&buffers) {
            let address = u32::try_from(buf.as_ptr() as usize).map_err(|_| "ac97: DMA above 4 GiB")?;
            address.checked_add((SAMPLES * 2 - 1) as u32).ok_or("ac97: DMA range")?;
            *descriptor = [address, SAMPLES as u32];
        }
        enable_bus_master(address);
        // SAFETY: these ports belong to the controller claimed by the caller.
        unsafe {
            Port::<u32>::new(bm + 0x2c).write(2);
            Port::<u8>::new(port + 11).write(0);
            Port::<u8>::new(port + 11).write(2);
            let mut ready = false;
            for _ in 0..4096 {
                if Port::<u8>::new(port + 11).read() & 2 == 0
                    && Port::<u32>::new(bm + 0x30).read() & 0x100 != 0 { ready = true; break; }
                core::hint::spin_loop();
            }
            if !ready { return Err("ac97: codec unavailable"); }
            Port::<u16>::new(nam + 2).write(0);
            Port::<u16>::new(nam + 0x18).write(0x0808);
            Port::<u32>::new(port).write(table_addr);
        }
        Ok(Self { port, _descriptors: table, buffers, mixer: Mixer::default(), next: 0, running: false })
    }

    /// Copy a little-endian signed mono block. Backpressure rejects a whole block.
    pub fn submit(&mut self, pid: u32, rate: u32, bytes: &[u8]) -> bool {
        self.mixer.enqueue(pid, rate, bytes)
    }

    /// Samples owned by this process and not yet mixed into DMA buffers.
    pub fn pending(&self, pid: u32) -> usize {
        self.mixer.pending(pid)
    }

    /// Discard one client's unplayed input. At most 50 ms is already mixed.
    pub fn clear(&mut self, pid: u32) {
        self.mixer.clear(pid);
    }

    /// Refill free descriptors only. Never wait for hardware or overwrite the
    /// currently playing slot. Returns the number of newly queued stereo blocks.
    pub fn pump(&mut self, volume: f32) -> usize {
        if !self.mixer.0.iter().any(|v| !v.samples.is_empty()) { return 0; }
        // SAFETY: the driver owns the bus-master PCM output registers.
        let (current, halted) = unsafe {
            (Port::<u8>::new(self.port + 4).read() as usize,
             Port::<u16>::new(self.port + 6).read() & 1 != 0)
        };
        if current >= SLOTS { return 0; }
        let free = slots_available(self.next, current, !self.running || halted);
        let mut writes = 0;
        for _ in 0..free {
            if !self.mixer.fill(&mut self.buffers[self.next], (volume * 256.) as i32) { break; }
            self.next = (self.next + 1) % SLOTS;
            writes += 1;
        }
        if writes != 0 {
            fence(Ordering::Release);
            // SAFETY: all published samples and descriptors are complete.
            unsafe {
                Port::<u8>::new(self.port + 5).write(((self.next + SLOTS - 1) % SLOTS) as u8);
                if !self.running {
                    Port::<u8>::new(self.port + 11).write(1);
                    self.running = true;
                }
            }
        }
        writes
    }
}

impl Drop for Ac97 {
    fn drop(&mut self) {
        // SAFETY: quiesce bus mastering before releasing DMA storage.
        unsafe {
            Port::<u8>::new(self.port + 11).write(0);
            Port::<u8>::new(self.port + 11).write(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptor_wrap_and_bar_validation() {
        assert_eq!(slots_available(2, 30, false), 1);
        assert_eq!(slots_available(3, 30, false), 0);
        assert_eq!(slots_available(3, 2, true), AHEAD);
        assert_eq!(io_bar(0xc001, 64), Some(0xc000));
        for raw in [0, 1, 0xffff_ff01, 0xfffd, 0x4000] { assert_eq!(io_bar(raw, 64), None); }
    }

    #[test]
    fn fractional_resampling_is_continuous_and_duplicates_channels() {
        let mut m = Mixer::default();
        assert!(m.enqueue(3, 44100, &vec![1; 882 * 2]));
        let mut buf = [0; SAMPLES];
        assert!(m.fill(&mut buf, 256));
        assert_eq!(m.0[0].samples.len(), 441);
        assert!(buf.iter().all(|&v| v == 257));
        assert!(m.fill(&mut buf, 0));
        assert!(buf.iter().all(|&v| v == 0));
        assert!(!m.fill(&mut buf, 256));
    }

    #[test]
    fn output_delay_counts_only_the_requested_clients_remaining_samples() {
        let mut m = Mixer::default();
        assert_eq!(m.pending(1), 0);
        assert!(m.enqueue(1, 48000, &vec![0; 1200]));
        assert!(m.enqueue(2, 24000, &vec![0; 1000]));
        assert_eq!((m.pending(1), m.pending(2), m.pending(3)), (600, 500, 0));
        assert!(m.fill(&mut [0; SAMPLES], 80));
        assert_eq!((m.pending(1), m.pending(2), m.pending(3)), (120, 260, 0));
    }

    #[test]
    fn kernel_audio_shares_one_output_and_preserves_native_stereo() {
        let mut m = Mixer::default();
        let mut out = [30000, -30000, 2, -3];
        assert!(!m.mix(&mut out, 1., true));
        assert!(m.enqueue(9, RATE, &10000_i16.to_le_bytes()));
        assert!(m.mix(&mut out, 0.5, true));
        assert_eq!(out, [i16::MAX, -25000, 2, -3]);
        assert!(!m.active());
        assert!(m.enqueue(22, RATE, &128_i16.to_le_bytes()));
        assert!(m.mix(&mut out, 0., false));
        assert_eq!(out, [0; 4]);
        m.clear(22);
        assert!(!m.active());
    }

    #[test]
    fn per_owner_mute_advances_one_queue_without_changing_the_other() {
        let mut m = Mixer::default();
        let first = [1600_i16, -2000, 4000].map(i16::to_le_bytes);
        let second = [300_i16, -40, 720].map(i16::to_le_bytes);
        assert!(m.enqueue(42, RATE, first.as_flattened()));
        assert!(m.enqueue(31, RATE, second.as_flattened()));
        let mut scan = [(0, 0); MAX_CLIENTS];
        let mut calls = 0;
        let mut out = [1, -1, 5, -5];
        assert!(m.mix_clients(&mut out, true, |pid| {
            calls += 1;
            if pid == 42 { 0 } else { 500_000 }
        }, Some(&mut scan)));
        assert_eq!(calls, 2);
        assert_eq!(out, [151, 149, -15, -25]);
        assert_eq!(&scan[..2], &[(42, 0), (31, 150)]);
        assert_eq!((m.pending(42), m.pending(31)), (1, 1));
        assert!(m.mix_clients(&mut out, false, |pid| {
            if pid == 42 { 125_000 } else { 500_000 }
        }, None));
        assert_eq!(out, [860, 860, 0, 0]);
        assert_eq!(m.clients().collect::<Vec<_>>(), [(42, false), (31, false)]);
        m.clear(42);
        assert_eq!(m.clients().collect::<Vec<_>>(), [(31, false)]);
    }

    #[test]
    fn process_mix_preserves_fractional_sums_and_handles_full_scale_at_capacity() {
        let mut m = Mixer::default();
        let samples = [1_i16, i16::MIN, i16::MAX].map(i16::to_le_bytes);
        for pid in 1..=MAX_CLIENTS as u32 {
            assert!(m.enqueue(pid, RATE, samples.as_flattened()));
        }
        assert!(!m.enqueue(33, RATE, samples.as_flattened()));
        let mut odd = [9; 3];
        assert!(!m.mix_clients(&mut odd, true, |_| unreachable!(), None));
        assert_eq!(odd, [9; 3]);
        let mut out = [0; 2];
        assert!(m.mix_clients(&mut out, false, |_| 62_500, None));
        assert_eq!(out, [1; 2]);
        let mut watch = [(0, 0); MAX_CLIENTS];
        let mut out = [0; 4];
        assert!(m.mix_clients(&mut out, false, |_| u32::MAX, Some(&mut watch)));
        assert_eq!(out, [i16::MIN, i16::MIN, i16::MAX, i16::MAX]);
        assert!(watch.iter().all(|(_, peak)| *peak == 32768));
        assert!(!m.mix_clients(&mut out, true, |_| unreachable!(), None));
    }

    #[test]
    fn blocks_mix_saturate_and_refuse_partial_writes() {
        let mut m = Mixer::default();
        assert!(!m.enqueue(1, 4000, &[0, 1]));
        assert!(!m.enqueue(1, 48000, &[0]));
        for _ in 0..4 { assert!(m.enqueue(1, 48000, &vec![0x70; 8192])); }
        assert!(!m.enqueue(1, 48000, &[0x70; 2]));
        assert!(m.enqueue(2, 8000, &[0, 120]));
        let mut buf = [0; SAMPLES];
        assert!(m.fill(&mut buf, 256));
        assert_eq!(buf[0], i16::MAX);
        assert_eq!(buf[12], 0x7070);
    }
}
