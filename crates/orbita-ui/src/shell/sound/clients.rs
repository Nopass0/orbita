//! Per-window PCM levels. The desktop owns these temporary controls. The
//! client can queue and clear samples but cannot choose the mixer identity.
use super::{Mixer, Source};
use alloc::{format, string::String};
use orbita_abi::appearance::Language;

/// Maximum number of simultaneous process-backed PCM producers.
pub const PCM_CLIENTS: usize = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Bus {
    // The original media channel applies until the window is mounted.
    Waiting,
    Video,
    Browser,
    Telegram,
    Other,
}

impl Bus {
    fn of(package: &str) -> Self {
        match package {
            "video" => Self::Video,
            "browser" => Self::Browser,
            "telegram" => Self::Telegram,
            _ => Self::Other,
        }
    }

    fn channel(self) -> Option<Source> {
        match self {
            Self::Browser => Some(Source::Browser),
            Self::Video | Self::Waiting => Some(Source::Video),
            Self::Telegram | Self::Other => None,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Video => "video",
            Self::Browser => "browser",
            Self::Telegram => "telegram",
            Self::Waiting | Self::Other => "app",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Client {
    pub(crate) window: u64,
    pub(crate) pid: u32,
    pub(crate) peak: u16,
    pub(crate) raw: u8,
    bus: Bus,
}

impl Client {
    pub(crate) fn title(self, lang: Language) -> &'static str {
        match self.bus {
            Bus::Video => Source::Video.title(lang),
            Bus::Browser => Source::Browser.title(lang),
            Bus::Telegram => "Telegram",
            _ => lang.text("Приложение", "App"),
        }
    }

    pub(crate) fn source(self) -> Option<Source> {
        self.bus.channel()
    }

    /// Changes to one row must not apply to the next window in that row.
    pub(crate) fn updated(self, mixer: &mut Mixer, raw: u8) {
        if raw & 127 <= 100
            && let Some(slot) = mixer
                .clients
                .slots
                .iter_mut()
                .flatten()
                .find(|c| (c.pid, c.window) == (self.pid, self.window))
        {
            slot.raw = raw;
        }
    }
}

#[derive(Default, Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Clients {
    slots: [Option<Client>; PCM_CLIENTS],
    active: u16,
}

impl Clients {
    pub(super) fn playing(&self) -> u8 {
        self.active.count_ones() as u8
    }

    fn find(&self, pid: u32) -> Option<Client> {
        self.slots.iter().flatten().find(|c| c.pid == pid).copied()
    }
}

impl Mixer {
    pub(crate) fn clients(&self) -> impl Iterator<Item = (Client, bool)> + '_ {
        self.clients
            .slots
            .iter()
            .enumerate()
            .filter_map(|(i, slot)| {
                slot.map(|client| (client, self.clients.active & (1 << i) != 0))
            })
    }

    /// Refresh process identities from the driver queue and registered
    /// windows. Volumes survive a queue reset or a paused player. Retire
    /// them when the window exits, even when a later PID is reused.
    pub fn sync_clients<'a>(
        &mut self,
        queues: &[(u32, bool)],
        mut owner: impl FnMut(u32) -> Option<(u64, &'a str)>,
    ) {
        if !self.pcm {
            self.clients = Clients::default();
            return;
        }
        let clients = &mut self.clients;
        clients.active = 0;
        let mut queued = 0u16;
        for (i, slot) in clients.slots.iter_mut().enumerate() {
            let Some(client) = slot else { continue };
            let pending = queues.iter().find(|(pid, _)| *pid == client.pid);
            match owner(client.pid) {
                Some((window, package)) if client.window == 0 || client.window == window => {
                    client.window = window;
                    client.bus = Bus::of(package);
                }
                None if pending.is_some() => {}
                _ => {
                    *slot = None;
                    continue;
                }
            }
            if let Some((_, active)) = pending {
                queued |= 1 << i;
                if *active {
                    clients.active |= 1 << i;
                    continue;
                }
            }
            client.peak = 0;
        }
        for &(pid, active) in queues {
            if pid == 0 || clients.find(pid).is_some() {
                continue;
            }
            // Active queues take priority over an old paused window when
            // all slots are occupied. Never evict another queued producer.
            let Some(i) = clients
                .slots
                .iter()
                .position(Option::is_none)
                .or_else(|| (0..PCM_CLIENTS).find(|i| queued & (1 << i) == 0))
            else {
                break;
            };
            let (window, bus) = owner(pid)
                .map(|(id, name)| (id, Bus::of(name)))
                .unwrap_or((0, Bus::Waiting));
            clients.slots[i] = Some(Client {
                pid,
                window,
                bus,
                raw: 100,
                peak: 0,
            });
            queued |= 1 << i;
            if active {
                clients.active |= 1 << i;
            }
        }
    }

    /// Return the master, application and process percentage product for
    /// one driver voice. It is sampled once per block, not once per sample.
    pub fn client_gain(&self, pid: u32, volume: f32) -> u32 {
        if !self.pcm || self.muted {
            return 0;
        }
        let Some(client) = self.clients.find(pid) else {
            return 0;
        };
        if client.raw & 128 != 0 {
            return 0;
        }
        let group = client.source().map_or(100, |source| self.gain(source));
        let master = libm::roundf(volume.clamp(0., 1.) * 100.) as u32;
        master * u32::from(group) * u32::from(client.raw)
    }

    /// Sample before the desktop renderer consumes this block's meter request.
    pub fn monitoring_clients(&self) -> bool {
        self.watch > 0
    }

    /// Current block, after process attenuation and final stereo saturation.
    pub fn observe_clients(&mut self, peaks: &[(u32, u16)], stereo: &[i16]) {
        for client in self.clients.slots.iter_mut().flatten() {
            client.peak = peaks
                .iter()
                .find(|(pid, _)| *pid == client.pid)
                .map_or(0, |(_, value)| (*value).min(32_768));
        }
        // Include cancellation between streams on the same physical output.
        self.peaks[super::CHANNELS] = stereo.iter().map(|v| v.unsigned_abs()).max().unwrap_or(0);
    }

    pub(super) fn client_command(
        &mut self,
        key: &str,
        value: &str,
        lang: Language,
    ) -> Option<String> {
        let help = "mixer apps | mixer pid<N> [0..100|mute|unmute|reset]";
        if key == "apps" {
            if !value.is_empty() {
                return Some(help.into());
            }
            let mut list = String::new();
            for (client, active) in self.clients() {
                use core::fmt::Write;
                if !list.is_empty() {
                    list.push_str(" · ");
                }
                let _ = write!(
                    list,
                    "pid{} {} {}% {}",
                    client.pid,
                    client.bus.key(),
                    client.raw & 127,
                    match (client.raw & 128 != 0, active) {
                        (true, _) => "muted",
                        (_, true) => "playing",
                        _ => "idle",
                    }
                );
            }
            if list.is_empty() {
                list = lang
                    .text("Нет потоков приложений", "No application streams")
                    .into();
            }
            return Some(list);
        }
        let id = key.strip_prefix("pid")?;
        let Ok(pid) = id.parse::<u32>() else {
            return Some(help.into());
        };
        if pid == 0 || !id.bytes().all(|v| v.is_ascii_digit()) {
            return Some(help.into());
        }
        let Some(client) = self.clients.find(pid) else {
            return Some(format!(
                "pid{pid} · {}",
                lang.text("нет потока", "no stream")
            ));
        };
        let raw = match value {
            "" => client.raw,
            "mute" => client.raw | 128,
            "unmute" => client.raw & 127,
            "reset" => 100,
            _ => match value.parse::<u8>() {
                Ok(n @ 0..=100) if value.bytes().all(|v| v.is_ascii_digit()) => {
                    n | (client.raw & 128)
                }
                _ => return Some(help.into()),
            },
        };
        client.updated(self, raw);
        let state = if raw & 128 != 0 { "muted" } else { "on" };
        Some(format!(
            "pid{pid} {} {}% · {state}",
            client.bus.key(),
            raw & 127
        ))
    }
}

#[cfg(test)]
mod tests;
