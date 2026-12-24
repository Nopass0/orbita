//! Observation and control of the document's single active native player.
//! No handles to mixer streams, no URL or decoder commands from the realm.
use super::{DefaultAction, Resources};
use crate::apps::video::Embedded;
use alloc::{string::String, vec::Vec};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Snapshot {
    key: u32,
    width: usize,
    height: usize,
    duration: u32,
    buffered: u32,
    flags: u8,
    rate: u8,
    volume: u8,
}
impl Snapshot {
    fn read(key: u32, clip: &Embedded) -> Self {
        let (width, height) = clip.size();
        Self {
            key,
            width,
            height,
            duration: milliseconds(clip.duration()),
            buffered: milliseconds(clip.buffered()),
            flags: u8::from(clip.playing())
                | (u8::from(clip.buffering()) << 1)
                | (u8::from(clip.loading()) << 2)
                | (u8::from(clip.muted()) << 3)
                | (u8::from(clip.has_audio()) << 4)
                | (u8::from(!clip.preserves_pitch()) << 7),
            rate: (clip.rate() * 100.) as u8,
            volume: clip.volume(),
        }
    }
}

fn milliseconds(seconds: f64) -> u32 {
    (seconds * 1000. + 0.5) as u32
}

type Report = (u32, String, usize, usize, u32, u32, u32, u8, u8, u8);

/// A ready, paused video does not wake the interpreter. Playback submits
/// time updates at most four times per second, with immediate updates for
/// scrubbing, control changes, stalls and the end of a clip.
#[derive(Default)]
pub(super) struct Monitor {
    previous: Option<Snapshot>,
    url: String,
    position: u32,
    at: u64,
    // Attached to already-scheduled cycles only. Querying quality must
    // not turn a page into a subscriber to every submitted frame.
    pub(super) quality: Option<(u32, u32, u32)>,
    watching: Vec<u32>,
    last_frame: Option<(u32, u32, u64, u64)>,
}
impl Monitor {
    // Only an explicit subscription wakes JS for an uploaded frame. Observe
    // the current counter when first subscribing so a late request cannot
    // replay a paused frame. Coalesce slow pages to the latest submission.
    pub fn subscribe(&mut self, r: &Resources, targets: Vec<u32>) {
        if targets.is_empty() {
            self.last_frame = None;
        } else if let Some((key, _, clip)) = r.loaded_movie()
            && targets.contains(&key)
            && !self.watching.contains(&key)
        {
            self.last_frame = clip
                .presented_frame()
                .map(|(count, stamp, pts)| (key, count, stamp, pts));
        }
        self.watching = targets;
    }

    pub fn video_frame(&mut self, r: &Resources) -> Option<(u32, u32, u64, u64, usize, usize)> {
        if self.watching.is_empty() {
            return None;
        }
        let (key, _, clip) = r.loaded_movie()?;
        if !self.watching.contains(&key) {
            return None;
        }
        let (count, stamp, pts) = clip.presented_frame()?;
        let frame = (key, count, stamp, pts);
        if self.last_frame == Some(frame) {
            return None;
        }
        self.last_frame = Some(frame);
        let (width, height) = clip.size();
        Some((key, count, stamp, pts, width, height))
    }

    pub fn refresh(&mut self) {
        self.previous = None;
    }
    pub fn report(&mut self, r: &Resources, now: u64) -> Option<[Report; 1]> {
        self.quality = None;
        let (key, url, state, position) = if let Some((key, url, clip)) = r.loaded_movie() {
            if !clip.audio_only() {
                let (shown, dropped) = clip.playback_quality();
                self.quality = Some((key, shown, dropped));
            }
            (
                key,
                url,
                Snapshot::read(key, clip),
                milliseconds(clip.position()),
            )
        } else if let Some((key, url, requested)) = r.live_notice() {
            // A live playlist is available, but no bytes have been
            // requested for playback yet. Metadata follows the gesture.
            (
                key,
                url,
                Snapshot {
                    key,
                    width: 0,
                    height: 0,
                    duration: 0,
                    buffered: 0,
                    flags: 64 | u8::from(requested),
                    rate: 100,
                    volume: 100,
                },
                0,
            )
        } else {
            self.previous = None;
            return None;
        };
        if self.previous == Some(state) && self.url == url {
            if self.position == position {
                return None;
            }
            let elapsed = now.saturating_sub(self.at);
            if state.flags & 1 != 0
                && elapsed < 250
                && position >= self.position
                && position - self.position < 300
            {
                return None;
            }
        }
        self.previous = Some(state);
        if self.url != url {
            self.url.clear();
            self.url.push_str(url);
        }
        self.position = position;
        self.at = now;
        Some([(
            key,
            self.url.clone(),
            state.width,
            state.height,
            position,
            state.duration,
            state.buffered,
            state.flags,
            state.volume,
            state.rate,
        )])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum Playback {
    Unchanged,
    Play,
    Pause,
}

#[derive(Debug, Clone, Copy)]
pub(in super::super) struct Control {
    pub key: u32,
    pub state: Playback,
    pub seek: Option<u32>,
    pub volume: Option<u8>,
    pub muted: Option<bool>,
    pub rate: Option<u8>,
    pub preserve_pitch: Option<bool>,
    pub caption: Option<Option<u32>>,
}

impl Control {
    pub fn apply(self, r: &mut Resources, action: DefaultAction) {
        use super::super::resources::Surface;
        if let Some(track) = self.caption {
            r.select_caption(self.key, track);
        }
        let Some(Surface::Movie(clip)) = r.surfaces.get_mut(&self.key) else {
            if self.state == Playback::Pause {
                r.start_live(self.key, false);
            } else if self.state == Playback::Play && matches!(action, DefaultAction::Click(_)) {
                r.play_live_script(self.key, self.muted == Some(false));
            }
            return;
        };
        // JavaScript can forge any field of a message, including a synthetic
        // click. Only native hit testing can set this independent action.
        let gesture = matches!(action, DefaultAction::Click(_));
        if let Some(muted) = self.muted
            && (muted || gesture)
        {
            clip.set_muted(muted);
        }
        if let Some(volume) = self.volume
            && (gesture || clip.muted() || volume <= clip.volume())
        {
            clip.set_volume(volume);
        }
        if self.state == Playback::Pause {
            clip.pause();
        }
        if let Some(rate) = self.rate {
            clip.set_rate(f64::from(rate) / 100.);
        }
        if let Some(preserve) = self.preserve_pitch {
            clip.set_preserves_pitch(preserve);
        }
        if let Some(t) = self.seek {
            clip.seek((f64::from(t) / 1000.).min(clip.duration()));
        }
        if self.state == Playback::Play && gesture {
            clip.play();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::resources::Surface;
    use super::super::{Change, DefaultAction, Resources};
    use crate::apps::video::Embedded;
    use alloc::{boxed::Box, format};

    #[test]
    fn frame_watches_are_bounded_and_rate_packets_use_quarter_steps() {
        let decode = |targets: &str| {
            Change::decode(&format!(
                "[null,[],[],null,false,null,null,0,[false,null,[],false,[],null,{targets}]]"
            ))
        };
        assert_eq!(decode("[1,4]").unwrap().video_watch, [1, 4]);
        for invalid in ["[-1]", "[0]", "[1,1]", "[2.5]", "[1,2,3,4,5,6,7,8,9]"] {
            assert!(decode(invalid).is_err());
        }
        for speed in 0..=250 {
            let message = format!(
                "[null,[],[],null,false,null,null,0,[false,null,[[4,0,null,null,null,{speed}]]]]"
            );
            assert_eq!(
                Change::decode(&message).is_ok(),
                (1..=8).any(|n| speed == n * 25)
            );
        }
    }

    #[test]
    fn media_packets_cannot_start_or_amplify_a_stream_without_native_activation() {
        let mut r = Resources::default();
        let clip =
            Embedded::parse(include_bytes!("../../video/fixtures/spiral.mov").to_vec()).unwrap();
        r.surfaces.insert(4, Surface::Movie(Box::new(clip)));
        let decode = |rows: &str| {
            Change::decode(&format!(
                "[null,[],[],null,false,null,null,0,[false,null,{rows}]]"
            ))
        };
        for invalid in [
            r#"[[0,1,null,null,false]]"#,
            r#"[[4,2,-1,null,false]]"#,
            r#"[[4,3,null,null,false]]"#,
            r#"[[4,1,"/file",null,false]]"#,
            r#"[[4,1,0,101,false]]"#,
            r#"[[4,0,500,68,0]]"#,
            r#"[[4,1,0,68,false,151]]"#,
            r#"[[4,0,null,null,null,125,null,1]]"#,
            r#"[[4,0,null,null,null,125,-1,false]]"#,
            r#"[[4,0,null,null,null,125,null]]"#,
            r#"[[4,0,null,null,null,125,null,false,true]]"#,
            r#"[[4,1,500,68,false],[4,2,0,50,true]]"#,
        ] {
            assert!(decode(invalid).is_err(), "{invalid}");
        }
        let both = decode("[[4,0,null,null,null,null,9,true]]").unwrap();
        assert_eq!(both.media[0].caption, Some(Some(9)));
        assert_eq!(both.media[0].preserve_pitch, Some(true));
        let controls = decode("[[4,1,120,70,false,150,null,false]]").unwrap();
        assert_eq!(controls.media[0].caption, None);
        controls.media[0].apply(&mut r, DefaultAction::None);
        let Some(Surface::Movie(clip)) = r.surfaces.get(&4) else {
            panic!()
        };
        assert!(!clip.playing() && clip.muted());
        assert!((clip.position() - 0.12).abs() < 0.01);
        controls.media[0].apply(&mut r, DefaultAction::Click(8));
        let Some(Surface::Movie(clip)) = r.surfaces.get(&4) else {
            panic!()
        };
        assert!(clip.playing() && !clip.muted());
        assert!(!clip.preserves_pitch());
        let louder = decode("[[4,2,null,95,null]]").unwrap();
        louder.media[0].apply(&mut r, DefaultAction::None);
        let Some(Surface::Movie(clip)) = r.surfaces.get(&4) else {
            panic!()
        };
        assert!(!clip.playing());
        assert_eq!(clip.volume(), 70);
        assert_eq!(clip.rate(), 1.5);
    }
}
