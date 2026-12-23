//! Non-blocking system cues. PIT channel 2 is independent of the scheduler timer.
pub mod ac97;
use orbita_arch_x86_64::io::Port;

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
