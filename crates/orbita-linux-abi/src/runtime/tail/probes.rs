//! One bit per exact absolute argument shared with the offline reference.
//! Use only strings the syscall already copied. Never retain arguments.
use core::fmt;

#[derive(Clone, Copy)]
enum Call {
    Open,
    Stat,
}

#[derive(Default)]
pub(in crate::runtime) struct Probes {
    masks: [u16; 7],
    call: Option<Call>,
    index: u8,
}

impl Probes {
    pub(in crate::runtime) fn begin(&mut self, number: u64) {
        self.call = match number {
            257 => Some(Call::Open),
            332 => Some(Call::Stat),
            _ => None,
        };
        self.index = 0;
    }

    pub(in crate::runtime) fn select(&mut self, name: &str) {
        if self.call.is_none() {
            return;
        }
        // Order matches scripts/discord_linux/processes.py::PROFILE_FILES.
        self.index = match name {
            "/home/.config/discord/settings.json" => 1,
            "/home/.config/discord/Local State" => 2,
            "/home/.config/discord/logs" => 3,
            "/home/.config/discord/Preferences" => 4,
            "/home/.config/discord/1.0.177" => 5,
            "/home/.config/discord/1.0.177/modules" => 6,
            "/opt/Discord/resources/modules" => 7,
            "/home/.config/discord/blackbox.json" => 8,
            "/home/.config/discord/Crash Reports" => 9,
            "/home/.config/discord/Crashpad" => 10,
            "/home/.config/discord/Cache" => 11,
            _ => 0,
        };
    }

    pub(in crate::runtime) fn complete(&mut self, error: Option<i32>) {
        let Some(call) = self.call.take() else { return };
        let Some(shift) = self.index.checked_sub(1) else { return };
        let mask = 1 << shift;
        self.masks[call as usize] |= mask;
        self.masks[match error {
            None => 2 + call as usize,
            Some(2) => 4,
            Some(1 | 13) => 5,
            Some(_) => 6,
        }] |= mask;
    }

    pub(in crate::runtime) fn write(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [open, stat, opened, found, missing, denied, failed] = self.masks;
        write!(f, " probes={open}/{stat}/{opened}/{found}/{missing}/{denied}/{failed}")
    }
}
