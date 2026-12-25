//! Non-blocking system cues. PIT channel 2 is independent of the scheduler timer.
pub mod ac97;
use orbita_arch_x86_64::io::Port;

/// Mono PCM rate for system cues. AC'97 resamples to the device rate.
pub const CUE_RATE: u32 = 16_000;

/// A quiet pair of overlapping rounded tones with smooth attack and release.
/// No sample exceeds 1440 (about -27 dBFS) even before master volume.
pub fn cue(startup: bool) -> alloc::vec::Vec<u8> {
    fn tone(i: usize, duration: usize, hz: usize) -> f32 {
        if i >= duration { return 0.; }
        let x = ((i * hz) % CUE_RATE as usize) as f32 / CUE_RATE as f32;
        let y = 4. * x * (1. - x);
        let wave = if x < 0.5 { 4. * y * (1. - y) } else { -4. * y * (1. - y) };
        let attack = (i as f32 / 380.).min(1.);
        let release = 1. - i as f32 / duration as f32;
        wave * attack * attack * (3. - 2. * attack) * release * release
    }
    let (length, delay) = if startup { (8256, 2080) } else { (3520, 832) };
    let mut bytes = alloc::vec::Vec::with_capacity(length * 2);
    for i in 0..length {
        let a = tone(i, length, if startup { 330 } else { 392 });
        let b = if i >= delay { tone(i - delay, length - delay, 494) } else { 0. };
        bytes.extend_from_slice(&((a * 760. + b * 680.) as i16).to_le_bytes());
    }
    bytes
}

/// Frequencies in Hz paired with exclusive end times in milliseconds.
pub const STARTUP: &[(u16, u64)] = &[(523, 84), (659, 166), (784, 266), (1047, 422)];
/// A brief confirmation when sound is enabled.
pub const CONFIRM: &[(u16, u64)] = &[(784, 55), (1047, 135)];

/// One voice. Late ticks skip expired notes instead of prolonging the sound.
#[derive(Default)]
pub struct Player {
    start: u64,
    notes: &'static [(u16, u64)],
    last: u16,
}

impl Player {
    /// Replace the active cue, using a monotonic clock in milliseconds.
    pub fn play(&mut self, now: u64, notes: &'static [(u16, u64)]) {
        self.start = now;
        self.notes = notes;
    }

    /// Return a changed frequency only. Zero disconnects the speaker.
    pub fn tick(&mut self, now: u64, enabled: bool) -> Option<u16> {
        if !enabled {
            self.notes = &[];
        }
        let elapsed = now.saturating_sub(self.start);
        let hz = self.notes.iter().find(|n| elapsed < n.1).map_or(0, |n| n.0);
        if hz == self.last {
            return None;
        }
        self.last = hz;
        Some(hz)
    }
}

/// Set the PIT2 square wave, preserving unrelated bits of port 0x61.
///
/// # Safety
/// Requires privileged port access and exclusive ownership of PIT channel 2.
pub unsafe fn speaker(hz: u16) {
    let mut gate = Port::<u8>::new(0x61);
    unsafe {
        let value = gate.read();
        if hz == 0 {
            gate.write(value & !3);
            return;
        }
        let div = (1193182 / u32::from(hz)).min(65535) as u16;
        Port::<u8>::new(0x43).write(0xb6);
        let mut data = Port::<u8>::new(0x42);
        data.write(div as u8);
        data.write((div >> 8) as u8);
        gate.write(value | 3);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pcm_cues_are_quiet_and_start_and_end_at_silence() {
        for startup in [false, true] {
            let pcm = cue(startup);
            let levels = pcm.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect::<alloc::vec::Vec<_>>();
            assert_eq!(levels[0], 0);
            assert_eq!(levels.last(), Some(&0));
            assert!(levels.iter().all(|v| v.unsigned_abs() <= 1440));
            assert!(levels.iter().any(|v| *v > 400));
            assert!(levels.len() < 16384);
        }
    }
    #[test]
    fn late_ticks_skip_notes_and_silence_is_sent_once() {
        let mut p = Player::default();
        p.play(10, STARTUP);
        assert_eq!(p.tick(10, true), Some(523));
        assert_eq!(p.tick(20, true), None);
        assert_eq!(p.tick(176, true), Some(784));
        assert_eq!(p.tick(432, true), Some(0));
        assert_eq!(p.tick(500, true), None);
    }

    #[test]
    fn mute_cancels_instead_of_resuming() {
        let mut p = Player::default();
        p.play(0, STARTUP);
        p.tick(0, true);
        assert_eq!(p.tick(5, false), Some(0));
        assert_eq!(p.tick(6, true), None);
        p.play(9, CONFIRM);
        assert_eq!(p.tick(9, true), Some(784));
    }
}
