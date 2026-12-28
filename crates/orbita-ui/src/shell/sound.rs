//! Desktop sound: one channel for system cues, five built-in app channels.
//! Volume changes affect the next PCM block. Pausing a producer is distinct
//! from muting its output: muted voices continue to advance their clocks.
mod wave;
mod clients;
pub use clients::PCM_CLIENTS;
pub(crate) use clients::Client;
mod media;

use super::{AppKind, Desktop, Notice, Settings, Status};
use crate::{apps::video::AudioTrack, system::parent_path};
use alloc::{format, string::String, vec::Vec};
use orbita_abi::appearance::Language;
use wave::Wave;

const RATE: u64 = 48_000;
const CHANNELS: usize = 6;

/// Audio sources owned by the desktop. Other apps cannot impersonate them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    /// Startup and system sounds.
    System,
    /// File playback and Explorer notices.
    Files,
    /// Terminal commands and notices.
    Terminal,
    /// Document saves and errors.
    Editor,
    /// Audio and video elements, browser downloads and alerts.
    Browser,
    /// Local recordings and the soundtracks of native movies.
    Video,
}

impl Source {
    pub(crate) const ALL: [Self; CHANNELS] = [
        Self::System,
        Self::Files,
        Self::Terminal,
        Self::Editor,
        Self::Browser,
        Self::Video,
    ];

    pub(super) fn app(kind: AppKind) -> Self {
        match kind {
            AppKind::Files => Self::Files,
            AppKind::Terminal => Self::Terminal,
            AppKind::Editor => Self::Editor,
            AppKind::Browser => Self::Browser,
            AppKind::Video => Self::Video,
            _ => Self::System,
        }
    }

    pub(crate) fn title(self, lang: Language) -> &'static str {
        match self {
            Self::System => lang.text("Система", "System"),
            Self::Files => AppKind::Files.title_in(lang),
            Self::Terminal => AppKind::Terminal.title_in(lang),
            Self::Editor => AppKind::Editor.title_in(lang),
            Self::Browser => AppKind::Browser.title_in(lang),
            Self::Video => AppKind::Video.title_in(lang),
        }
    }
    fn key(self) -> &'static str {
        ["system", "files", "terminal", "editor", "browser", "video"][self as usize]
    }
}

/// Persisted percentage and mute bit for each source. Output availability and
/// playing bits are supplied by the current machine and are never serialized.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mixer {
    /// True only while an actual PCM sink is attached.
    pub pcm: bool,
    // Physical output profile. The handset has no fallback PIT speaker.
    // Hardware detection always wins over the saved user preferences.
    virtio: bool,
    /// Mute without overwriting the master slider.
    pub muted: bool,
    pub(crate) levels: [u8; CHANNELS],
    pub(crate) playing: u8,
    pending_test: u8,
    // Transient monitor data stays outside the on-disk profile.
    streams: [u8; CHANNELS],
    peaks: [u16; CHANNELS + 1],
    watch: u8,
    clients: clients::Clients,
}

impl Default for Mixer {
    fn default() -> Self {
        Self {
            pcm: false,
            virtio: false,
            muted: false,
            levels: [100; CHANNELS],
            playing: 0,
            pending_test: 0,
            streams: [0; CHANNELS],
            peaks: [0; CHANNELS + 1],
            watch: 0,
            clients: Default::default(),
        }
    }
}

impl Settings {
    /// The preferred master state, including on a disconnected handset.
    /// The PC speaker only has a single on/off channel.
    pub fn output_enabled(&self) -> bool {
        !self.mixer.muted
            && self.volume > 0.
            && (self.mixer.volume_supported() || (self.sounds && self.mixer.gain(Source::System) > 0))
    }

    pub(crate) fn set_output_enabled(&mut self, on: bool) {
        self.mixer.muted = !on;
        if on && self.volume == 0. {
            self.volume = 0.62;
        }
        if on && !self.mixer.volume_supported() {
            self.sounds = true;
            let level = &mut self.mixer.levels[Source::System as usize];
            *level &= 127;
            if *level == 0 {
                *level = 100;
            }
        }
    }
}

impl Mixer {
    /// Select the VirtIO Sound output profile on a handset. Keep only
    /// preferences when the device disappears, never stale stream state.
    pub fn set_virtio_sound(&mut self, attached: bool) {
        if !self.virtio || self.pcm != attached {
            self.virtio = true;
            self.pcm = attached;
            self.playing = 0;
            self.pending_test = 0;
            self.streams.fill(0);
            self.peaks.fill(0);
            self.watch = 0;
            self.clients = Default::default();
        }
    }

    /// A real attached PCM sink or the legacy PC speaker.
    pub(crate) fn available(&self) -> bool {
        !self.virtio || self.pcm
    }

    /// A handset can save its preferred levels before attaching a device.
    pub(crate) fn volume_supported(&self) -> bool {
        self.virtio || self.pcm
    }

    /// Hardware-specific caption. The fallback supports only on/off cues.
    pub fn device(&self, lang: Language) -> &'static str {
        match (self.virtio, self.pcm) {
            (true, true) => "VirtIO Sound · 48 kHz",
            (true, false) => lang.text("Нет аудиовыхода", "No audio output"),
            (false, true) => "AC’97 · 48 kHz",
            (false, false) => lang.text("Динамик ПК", "PC speaker"),
        }
    }
    /// Current channel gain in percent, zero while muted.
    pub fn gain(&self, source: Source) -> u8 {
        let value = self.levels[source as usize];
        if self.muted || value & 128 != 0 {
            0
        } else {
            value
        }
    }
    /// Request metering only for a short time after drawing Mixer.
    pub(crate) fn monitor(&mut self) {
        self.watch = 32;
    }

    /// Exclude one-shot notification sounds from the stream count.
    pub(crate) fn streams(&self, source: Option<Source>) -> u8 {
        match source {
            Some(source) => self.streams[source as usize],
            None => self.streams.into_iter().fold(self.clients.playing(), u8::saturating_add),
        }
    }

    /// Peak of either channel after per-source and master attenuation.
    pub(crate) fn peak(&self, source: Option<Source>) -> u16 {
        self.peaks[source.map_or(CHANNELS, |s| s as usize)]
    }

    pub(crate) fn test(&mut self, source: Source) {
        self.pending_test |= 1 << source as usize;
    }
}

pub(super) fn command(settings: &mut Settings, key: &str, value: &str) -> String {
    let lang = settings.language;
    let mixer = &mut settings.mixer;
    let help = "mixer master|system|files|terminal|editor|browser|video [0..100|mute|unmute|test] · mixer apps";
    if let Some(result) = mixer.client_command(key, value, lang) {
        return result;
    }
    if key.is_empty() {
        return format!("{} · {help}", mixer.device(lang));
    }
    let master = key == "master";
    if !mixer.available() && value == "test" {
        return mixer.device(lang).into();
    }
    if !mixer.volume_supported() && (!master || !matches!(value, "" | "mute" | "unmute")) {
        return lang
            .text(
                "Динамик ПК · mixer master mute|unmute",
                "PC speaker · mixer master mute|unmute",
            )
            .into();
    }
    if !mixer.volume_supported() {
        if !value.is_empty() {
            settings.set_output_enabled(value == "unmute");
        }
        return format!(
            "master {}",
            if settings.output_enabled() {
                "on"
            } else {
                "muted"
            }
        );
    }
    let source = if master {
        Source::System
    } else {
        let Some(s) = Source::ALL.into_iter().find(|s| s.key() == key) else {
            return help.into();
        };
        s
    };
    let raw = mixer.levels[source as usize];
    let mut volume = if master {
        libm::roundf(settings.volume * 100.) as u8
    } else {
        raw & 127
    };
    let mut muted = if master { mixer.muted } else { raw & 128 != 0 };
    match value {
        "" => {}
        "test" => mixer.test(source),
        "mute" => muted = true,
        "unmute" => muted = false,
        _ => {
            let Ok(n @ 0..=100) = value.parse::<u8>() else {
                return help.into();
            };
            volume = n;
        }
    }
    if master {
        settings.volume = volume as f32 / 100.;
        mixer.muted = muted;
    } else {
        mixer.levels[source as usize] = volume | (u8::from(muted) << 7);
    }
    let state = if muted { "muted" } else if !mixer.available() {
        lang.text("сохранено", "saved")
    } else { "on" };
    format!("{key} {volume}% · {state}")
}

const STARTUP: &[(u16, u64)] = &[(523, 84), (659, 166), (784, 266), (1047, 422)];
const CONFIRM: &[(u16, u64)] = &[(784, 55), (1047, 135)];
const ALERT: &[(u16, u64)] = &[(659, 85), (494, 180)];

struct Cue {
    notes: &'static [(u16, u64)],
    frame: u64,
}

impl Cue {
    fn next(&mut self) -> Option<i32> {
        let mut start = 0;
        for &(hz, end_ms) in self.notes {
            let end = end_ms * (RATE / 1000);
            if self.frame < end {
                let age = self.frame - start;
                let ramp = age.min(end - self.frame).min(240) as i32;
                self.frame += 1;
                // Triangle, five milliseconds of attack and release per note.
                let phase = (age * hz as u64 % RATE) as i32;
                return Some(((phase - 24000).abs() - 12000) * ramp / 480);
            }
            start = end;
        }
        None
    }
}

#[derive(Default)]
struct Voice {
    clip: Option<Wave>,
    cue: Option<Cue>,
}

/// PCM producer owned by the desktop. File reads occur only on explicit
/// requests, never in the refill callback.
#[derive(Default)]
pub struct Audio {
    voices: [Voice; CHANNELS],
    audible: Option<bool>,
    // One stream per native player or visible, unmuted browser element.
    // Only UI requests can grow this list, never a mixer refill.
    video: Vec<(u64, AudioTrack)>,
}

impl Audio {
    pub(super) fn video(&mut self, owner: u64, track: Option<AudioTrack>) {
        let Some(track) = track else {
            self.video.retain(|(key, stream)| {
                if *key != owner { return true; }
                stream.disconnect();
                false
            });
            return;
        };
        // A browser surface owns a revocable gate. Several visible media
        // elements can share a window. A tab switch invalidates its streams
        // immediately, including requests waiting in the current UI frame.
        self.video.retain(|(_, stream)| stream.live());
        if !track.live() { return; }
        if !track.from_browser() && let Some((_, slot)) = self.video.iter_mut()
            .find(|(id, stream)| *id == owner && !stream.from_browser())
        {
            *slot = track;
        } else {
            self.video.push((owner, track));
        }
    }

    fn cue(&mut self, source: Source, notes: &'static [(u16, u64)]) {
        self.voices[source as usize].cue = Some(Cue { notes, frame: 0 });
    }

    pub(super) fn notice(&mut self, settings: &Settings, notice: &Notice) {
        if settings.mixer.pcm && settings.sounds && !settings.dnd && notice.progress.is_none() {
            if let Some(kind) = notice.sender {
                let notes = if matches!(notice.status, Status::Warning | Status::Danger) {
                    ALERT
                } else {
                    CONFIRM
                };
                self.cue(Source::app(kind), notes);
            }
        }
    }

    /// Poll before refilling the PCM sink. Detects changes to the system
    /// sounds switch, and plays explicit tests even when notifications are off.
    pub fn prepare(&mut self, settings: &mut Settings) -> bool {
        if !settings.mixer.pcm {
            settings.mixer.peaks.fill(0);
            settings.mixer.streams.fill(0);
            settings.mixer.watch = 0;
            settings.mixer.clients = Default::default();
            return false;
        }
        self.video.retain(|(_, stream)| stream.live());
        if self.audible != Some(settings.sounds) {
            if settings.sounds {
                self.cue(
                    Source::System,
                    if self.audible.is_none() {
                        STARTUP
                    } else {
                        CONFIRM
                    },
                );
            } else {
                for voice in &mut self.voices {
                    voice.cue = None;
                }
            }
            self.audible = Some(settings.sounds);
        }
        let tests = core::mem::take(&mut settings.mixer.pending_test);
        for source in Source::ALL {
            if tests & (1 << source as usize) != 0 {
                self.cue(source, STARTUP);
            }
        }
        for (count, voice) in settings.mixer.streams.iter_mut().zip(&self.voices) {
            *count = u8::from(voice.clip.is_some());
        }
        for (_, track) in &self.video {
            let source = if track.from_browser() { Source::Browser } else { Source::Video };
            let count = &mut settings.mixer.streams[source as usize];
            *count = count.saturating_add(1);
        }
        let active = !self.video.is_empty()
            || self.voices.iter().any(|v| v.clip.is_some() || v.cue.is_some());
        if !active {
            settings.mixer.peaks[..CHANNELS].fill(0);
            if settings.mixer.clients.playing() == 0 {
                settings.mixer.peaks[CHANNELS] = 0;
            }
        }
        active
    }

    /// Fill signed 16-bit interleaved stereo at 48 kHz. Saturate once after
    /// summing channels. Returns false without writing when no source is live.
    pub fn render(&mut self, settings: &mut Settings, out: &mut [i16]) -> bool {
        if out.is_empty() || out.len() % 2 != 0 || !settings.mixer.pcm {
            return false;
        }
        if settings.mixer.watch > 0 {
            settings.mixer.watch -= 1;
            self.render_block::<true>(settings, out)
        } else {
            self.render_block::<false>(settings, out)
        }
    }

    // With the mixer hidden the compiler removes all per-sample metering.
    fn render_block<const WATCH: bool>(&mut self, settings: &mut Settings, out: &mut [i16]) -> bool {
        let mut peaks = [0u64; CHANNELS + 1];
        let master = libm::roundf(settings.volume.clamp(0., 1.) * 100.) as i64;
        let gain = Source::ALL.map(|s| i64::from(settings.mixer.gain(s)) * master);
        let mut started = false;
        for pair in out.chunks_exact_mut(2) {
            let mut mix = [0i64; 2];
            let mut buses = [[0i64; 2]; CHANNELS];
            let mut add = |i: usize, l: i64, r: i64| {
                let left = l * gain[i];
                let right = r * gain[i];
                mix[0] += left;
                mix[1] += right;
                if WATCH {
                    buses[i][0] += left;
                    buses[i][1] += right;
                }
            };
            if !self.video.is_empty() {
                self.video.retain_mut(|(_, track)| {
                    let source = if track.from_browser() { Source::Browser } else { Source::Video };
                    let Some([l, r]) = track.next_sample() else { return false };
                    add(source as usize, i64::from(l), i64::from(r));
                    started = true;
                    true
                });
            }
            for (i, voice) in self.voices.iter_mut().enumerate() {
                if let Some(clip) = &mut voice.clip {
                    if let Some([l, r]) = clip.next() {
                        add(i, i64::from(l), i64::from(r));
                        started = true;
                    } else {
                        voice.clip = None;
                        settings.mixer.playing &= !(1 << i);
                    }
                }
                if let Some(cue) = &mut voice.cue {
                    if let Some(value) = cue.next() {
                        add(i, i64::from(value), i64::from(value));
                        started = true;
                    } else {
                        voice.cue = None;
                    }
                }
            }
            if !started {
                return false;
            }
            if WATCH {
                for (slot, [l, r]) in peaks.iter_mut().zip(buses.into_iter().chain([mix])) {
                    *slot = (*slot).max(l.unsigned_abs()).max(r.unsigned_abs());
                }
            }
            for (sample, value) in pair.iter_mut().zip(mix) {
                *sample = (value / 10000).clamp(i16::MIN as i64, i16::MAX as i64) as i16;
            }
        }
        if WATCH {
            settings.mixer.peaks = peaks.map(|p| (p / 10_000).min(32_768) as u16);
        }
        true
    }
}

impl Desktop {
    /// Return to a recording after browsing the library, preserving
    /// the playhead and the existing decoder in either opening order.
    pub(super) fn library_player(&self, path: &str) -> Option<u64> {
        self.windows.iter().rev().find_map(|w| match &w.app {
            super::App::Video(v) if !w.closing && v.recording_matches(path) => Some(w.id),
            _ => None,
        })
    }

    /// Only a visible, originating media library can attach files. A
    /// terminal command or browser link does not inherit its queue.
    pub(super) fn recording_order(&self, viewer: u64, path: &str) -> Vec<String> {
        self.windows
            .iter()
            .find_map(|w| match w.app.photos() {
                Some(p) if w.id == viewer && !w.closing && !w.minimized => {
                    Some(p.recording_order(path))
                }
                _ => None,
            })
            .unwrap_or_default()
    }

    pub(super) fn library_queue(&self, viewer: u64, path: &str) -> crate::apps::video::LibraryQueue {
        let paths = self.recording_order(viewer, path);
        let labels = self.windows.iter().find_map(|w| match w.app.photos() {
            Some(p) if w.id == viewer && !w.closing && paths.len() > 1 =>
                Some(p.recording_details(&paths)),
            _ => None,
        }).unwrap_or_default();
        crate::apps::video::LibraryQueue { paths, labels }
    }

    pub(super) fn attach_queue(&mut self, target: u64, path: &str, order: crate::apps::video::LibraryQueue) {
        if order.paths.len() > 1
            && let Some(window) = self.windows.iter_mut().find(|w| w.id == target && !w.closing)
            && let super::App::Video(v) = &mut window.app
        {
            v.set_library_queue(path, order);
        }
    }

    /// The trailing control in a library row can audition a recording
    /// without taking focus away from Photos. Reuse one minimized player.
    /// A different file must never replace a user's visible video window.
    pub(super) fn play_recording(&mut self, owner: u64, path: &str) {
        // AppCx uses the window's UI scope. Resolve it to the window id
        // before testing actual focus or deciding which window to restore.
        let Some(viewer) = self.windows.iter().find(|w| super::win_key(w.id, 0) == owner).map(|w| w.id)
            else { return; };
        if !self.settings.mixer.pcm || self.sign_in_active()
            || ((self.phone.is_some() || self.ui.fullscreen.is_some()) && self.focused != Some(viewer))
            || !self.windows.iter().any(|w| w.id == viewer && !w.closing && !w.minimized
                && w.app.photos().is_some_and(|p| p.contains_recording(path)))
        {
            return;
        }
        let order = self.library_queue(viewer, path);
        let field = self.ui.focus.filter(|_| self.focused == Some(viewer));
        let same = self.windows.iter().rposition(|w| !w.closing
            && matches!(&w.app, super::App::Video(v) if v.recording_matches(path)));
        let target = if let Some(index) = same {
            let window = &mut self.windows[index];
            if let super::App::Video(v) = &mut window.app {
                v.suspend(false);
                v.toggle_playback();
            }
            window.id
        } else if let Some(window) = self.windows.iter_mut().find(|w| w.id == viewer
            && matches!(w.app, super::App::Video(_)) && w.app.photos().is_some())
        {
            let player = crate::apps::video::VideoApp::new(Some(path), self.sys.as_mut());
            if !player.standalone() {
                return;
            }
            self.audio.video(super::win_key(viewer, 0), None);
            window.app.present_media(player, true);
            viewer
        } else {
            let free = self.windows.iter().rposition(|w| !w.closing && w.minimized
                && matches!(&w.app, super::App::Video(v) if v.library_preview));
            let id = if let Some(index) = free {
                let window = &mut self.windows[index];
                let id = window.id;
                self.audio.video(super::win_key(id, 0), None);
                window.app = super::App::new(AppKind::Video, Some(path), self.sys.as_mut());
                id
            } else {
                self.open_window(AppKind::Video, Some(path))
            };
            let Some(window) = self.windows.iter_mut().find(|w| w.id == id) else { return };
            window.minimized = true;
            self.ui.anims.start(super::win_key(id, 3), 1., 1., 0., super::Ease::Out, self.ui.now);
            if let super::App::Video(v) = &mut window.app && v.standalone() {
                v.library_preview = true;
            } else {
                self.close(id);
                self.focus(viewer);
                self.ui.focus = field;
                let l = self.settings.language;
                self.notify(Notice::new(
                    AppKind::Photos.title_in(l),
                    l.text("Запись недоступна", "Recording unavailable"),
                    Status::Warning,
                ));
                return;
            }
            id
        };
        self.attach_queue(target, path, order);
        // Keep the most recently used transport first among the media
        // windows, while retaining the library as the actual foreground.
        self.focus(target);
        self.focus(viewer);
        self.ui.focus = field;
        self.ui.anims.mark_active();
    }

    /// Reconcile after gestures, app requests and dock transitions. A phone
    /// keeps windows alive on Home. Only explicit audio files keep playing.
    pub(super) fn sync_video_visibility(&mut self) {
        if self.sign_in_active() {
            return;
        }
        if !self.settings.mixer.pcm {
            for (_, track) in self.audio.video.drain(..) { track.disconnect(); }
        }
        // Progress each visible import exactly once before the mixer elects
        // its owner. An unverified file never takes over an active stream.
        let mut pending = None;
        let mut newer_recording = false;
        for w in self.windows.iter_mut().rev() {
            if w.closing { continue; }
            let super::App::Video(v) = &mut w.app else { continue; };
            if newer_recording && v.importing_recording().is_some() {
                v.cancel_open();
            }
            if v.poll_open(self.sys.as_mut(), self.ui.now) {
                self.ui.anims.mark_active();
            }
            if let Some(id) = v.importing_recording() {
                pending = Some(id);
            }
            newer_recording |= pending.is_some()
                || (v.standalone() && v.playing_item().is_some_and(|(_, on)| on));
        }
        // A newly opened recording takes over the background transport.
        // Older recordings keep their playhead but never resume on close.
        let recording = self.windows.iter().rev().find_map(|w| match &w.app {
            super::App::Video(v) if !w.closing && v.standalone()
                && v.playing_item().is_some_and(|(_, playing)| playing) => Some(w.id),
            _ => None,
        });
        let state = self.windows.iter().rev().find_map(|w| match &w.app {
            super::App::Video(v) if !w.closing && recording.is_none_or(|id| id == w.id) => v.library_position(),
            _ => None,
        });
        let mut failed = None;
        for window in &mut self.windows {
            let hidden = window.minimized
                || window.closing
                || ((self.phone.is_some() || self.ui.fullscreen.is_some()) && self.focused != Some(window.id));
            let browsing = window.app.photos().is_some();
            if let Some(photos) = window.app.photos_mut() {
                photos.set_recording(state, pending);
                if hidden { photos.cancel_contacts(); photos.suspend_camera(); }
            }
            if let super::App::Browser(browser) = &mut window.app {
                if hidden && (window.closing || !browser.keep_picture_only(super::win_key(window.id, 0))) {
                    browser.freeze_media();
                    self.audio.video(super::win_key(window.id, 0), None);
                }
                continue;
            }
            let super::App::Video(video) = &mut window.app else { continue; };
            if let Some(name) = video.take_queue_failure() {
                failed = Some(name);
            }
            if !window.closing && video.standalone() {
                video.suspend(false);
                if recording != Some(window.id) && video.playing_item().is_some_and(|(_, on)| on) {
                    video.toggle_playback();
                }
                let (active, update) = video.service_audio(
                    self.sys.as_mut(), self.ui.now, self.settings.mixer.pcm, hidden || browsing,
                );
                if let Some(name) = video.take_queue_failure() {
                    failed = Some(name);
                }
                if active { self.ui.anims.mark_active(); }
                if let Some(track) = update {
                    self.audio.video(super::win_key(window.id, 0), track);
                }
                continue;
            }
            let changed = video.suspend(hidden);
            if hidden {
                self.audio.video(super::win_key(window.id, 0), None);
            } else if changed {
                self.ui.anims.mark_active();
            }
        }
        if let Some(name) = failed {
            let lang = self.settings.language;
            self.notify(
                Notice::new(
                    lang.text("Запись недоступна", "Recording unavailable"),
                    &name,
                    Status::Warning,
                )
                .from_app(AppKind::Video),
            );
        }
    }

    fn read_wave(&mut self, path: &str) -> Result<Wave, String> {
        let lang = self.settings.language;
        if !self.settings.mixer.pcm {
            return Err(lang
                .text("Для WAV нужен выход PCM", "WAV requires PCM output")
                .into());
        }
        let error = lang.text(
            "Нужен WAV PCM 16 бит, моно или стерео до 4 МиБ",
            "Choose a 16-bit mono or stereo PCM WAV up to 4 MiB",
        );
        if path.len() > 1024
            || !path.starts_with('/')
            || path.chars().any(char::is_control)
            || path
                .split('/')
                .skip(1)
                .any(|s| matches!(s, "" | "." | ".."))
        {
            return Err(error.into());
        }
        let name = path.rsplit('/').next().unwrap_or_default();
        if !self
            .sys
            .list_dir(&parent_path(path))?
            .iter()
            .any(|e| e.name == name && !e.is_dir && e.size <= wave::LIMIT as u64)
        {
            return Err(error.into());
        }
        Wave::parse(self.sys.read_file(path)?).ok_or_else(|| error.into())
    }

    pub(super) fn play(&mut self, source: Source, path: Option<String>) {
        let clip = if let Some(path) = path {
            match self.read_wave(&path) {
                Ok(clip) => Some(clip),
                Err(error) => {
                    self.notify(Notice::new(
                        source.title(self.settings.language),
                        &error,
                        Status::Warning,
                    ));
                    return;
                }
            }
        } else {
            None
        };
        let mask = 1 << source as usize;
        if clip.is_some() {
            self.settings.mixer.playing |= mask;
        } else {
            self.settings.mixer.playing &= !mask;
        }
        self.audio.voices[source as usize].clip = clip;
    }
}

#[cfg(test)]
mod tests;
