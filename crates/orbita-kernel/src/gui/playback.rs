//! Poll outside the frame pacer: the audio clock continues while the UI is idle.
use orbita_hw::audio::{self, ac97::Ac97};
use orbita_std::println;
use orbita_ui::Desktop;

pub(super) struct Output {
    card: Option<Ac97>,
    last_poll: u64,
    speaker: audio::Player,
    audible: Option<bool>,
    active: bool,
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
        }
    }
    pub(super) fn poll(&mut self, desktop: &mut Desktop, now: u64) {
        if now.saturating_sub(self.last_poll) < 5 {
            return;
        }
        self.last_poll = now;
        let settings = &mut desktop.settings;
        if let Some(card) = &mut self.card {
            let producing = desktop.audio.prepare(settings);
            if (producing || card.running() || crate::drivers::pcm_active())
                && let Err(error) = card.pump(|samples| {
                    let native = desktop.audio.render(settings, samples);
                    let gain = settings.mixer.gain(orbita_ui::shell::sound::Source::Video);
                    crate::drivers::pcm_mix(samples, settings.volume * f32::from(gain) / 100., native)
                })
            {
                println!("Orbita OS: {}. Falling back to PC speaker", error);
                self.card = None;
                crate::drivers::pcm_enable(false);
                settings.mixer.pcm = false;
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
