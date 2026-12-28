//! Poll outside the frame pacer: the audio clock continues while the UI is idle.
use orbita_hw::audio::{self, ac97::Ac97};
use orbita_std::println;
use orbita_ui::{Desktop, shell::sound::PCM_CLIENTS};

const _: () = assert!(PCM_CLIENTS == orbita_hw::ac97::MAX_CLIENTS);

pub(super) struct Output {
    card: Option<Ac97>,
    last_poll: u64,
    speaker: audio::Player,
    audible: Option<bool>,
    active: bool,
    #[cfg(feature = "test-kit")]
    levels: [(u32, u32); PCM_CLIENTS],
}

impl Output {
    pub(super) fn new(card: Option<Ac97>, desktop: &mut Desktop) -> Self {
        desktop.settings.mixer.pcm = card.is_some();
        crate::drivers::pcm_enable(card.is_some());
        println!(
            "Orbita OS: audio output = {}",
            if card.is_some() {
                "AC97 PCM 48000 Hz stereo"
            } else {
                "PC speaker"
            }
        );
        Self {
            card,
            last_poll: 0,
            speaker: audio::Player::default(),
            audible: None,
            active: false,
            #[cfg(feature = "test-kit")]
            levels: [(0, 0); PCM_CLIENTS],
        }
    }
    pub(super) fn poll(&mut self, desktop: &mut Desktop, now: u64) {
        if now.saturating_sub(self.last_poll) < 5 {
            return;
        }
        self.last_poll = now;
        let settings = &mut desktop.settings;
        if let Some(card) = &mut self.card {
            let mut clients = [(0, false); PCM_CLIENTS];
            let n = crate::drivers::pcm_clients(&mut clients);
            // Use the owner assigned by the launcher, never an app-supplied
            // title or PCM data. Window lookup runs outside the driver lock.
            settings.mixer.sync_clients(&clients[..n], |pid| {
                let w = desktop.windows.iter().find(|w| w.owner == Some(pid) && !w.closing)?;
                Some((w.id, w.package.as_deref().unwrap_or("")))
            });
            let producing = desktop.audio.prepare(settings);
            if (producing || card.running() || clients[..n].iter().any(|c| c.1))
                && let Err(error) = card.pump(|samples| {
                    let watch = settings.mixer.monitoring_clients();
                    let native = desktop.audio.render(settings, samples);
                    let mut peaks = [(0, 0); PCM_CLIENTS];
                    #[cfg(feature = "test-kit")]
                    let mut gains = [(0, 0); PCM_CLIENTS];
                    #[cfg(feature = "test-kit")]
                    let mut next = gains.iter_mut();
                    let mixed = n != 0 && crate::drivers::pcm_mix(
                        samples, native, |pid| {
                            let gain = settings.mixer.client_gain(pid, settings.volume);
                            #[cfg(feature = "test-kit")]
                            if let Some(slot) = next.next() {
                                *slot = (pid, gain);
                            }
                            gain
                        },
                        watch.then_some(&mut peaks),
                    );
                    // The lab fixture checks the exact gains consumed by the
                    // hardware mixer. Never write to serial under the PCM lock.
                    #[cfg(feature = "test-kit")]
                    if mixed {
                        for &(pid, gain) in &gains {
                            if pid != 0 && !self.levels.contains(&(pid, gain)) {
                                println!("Orbita OS: ac97 client pid={} gain={}", pid, gain);
                            }
                        }
                        self.levels = gains;
                    }
                    if watch && mixed {
                        settings.mixer.observe_clients(&peaks, samples);
                    }
                    native || mixed
                })
            {
                println!("Orbita OS: {}. Falling back to PC speaker", error);
                self.card = None;
                crate::drivers::pcm_enable(false);
                settings.mixer.pcm = false;
                settings.mixer.sync_clients(&[], |_| None);
                desktop.audio = Default::default();
            }
            return;
        }
        let enabled = settings.output_enabled();
        if self.audible != Some(enabled) || self.active {
            if enabled && self.audible != Some(true) {
                self.speaker.play(
                    now,
                    if self.audible.is_none() {
                        audio::STARTUP
                    } else {
                        audio::CONFIRM
                    },
                );
            }
            self.audible = Some(enabled);
            if let Some(hz) = self.speaker.tick(now, enabled) {
                self.active = hz != 0;
                // SAFETY: the BSP desktop loop exclusively owns PIT channel 2.
                unsafe {
                    audio::speaker(hz);
                }
            }
        }
    }
}
