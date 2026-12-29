//! An append is an isolated, revocable job. Only the native player owns
//! decoded frames. Object URLs never enter the HTTP or file dispatchers.
use super::{Address, Document, Embedded, Preferences, Resources, Role, Surface, SystemPort, Work};
use crate::apps::video::{Append, Fault, MediaSource, hls::Prefix};
use alloc::{boxed::Box, string::String, vec::Vec};
use core::task::Poll;

const MAX_ACTIONS: u32 = 1024;
const QUOTA: u32 = 1;
const DECODE: u32 = 2;
const CLOSED: u32 = 3;

pub(in crate::apps::browser) enum Action {
    Open,
    Append(u8, Vec<u8>),
    End,
    Remove(u32),
    Fail,
}

/// A page attaches its buffer before it knows which tracks will be
/// appended. An empty attachment may select one of the two containers.
/// Once bytes have been accepted, only the same container's video-only
/// initialization may acquire a separate audio track before its first frame.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::apps::browser) enum Tracks {
    Mp4,
    Separate,
    Webm,
    WebmSeparate,
}

pub(in crate::apps::browser) struct Command {
    pub generation: u32,
    pub key: u32,
    pub sequence: u32,
    pub tracks: Tracks,
    pub duration: Option<f64>,
    pub action: Action,
}

impl Command {
    pub(in crate::apps::browser) fn binding(&self) -> Option<u32> {
        matches!(self.action, Action::Open).then_some(self.key)
    }
}

// generation, sequence, status, bytes held, visible interval in ms
pub(in crate::apps::browser) type Reply = [u32; 6];

enum Update {
    Append(Append),
    Close(Append),
    Discard(Option<(f64, Prefix)>),
}

struct ResultSlot {
    source: MediaSource,
    result: Result<Update, Fault>,
}

// Held by this exact MSE attachment until its first verified prefix.
// Dropping the binding also revokes any authorization to start it.
#[derive(Clone, Copy)]
pub(in crate::apps::browser) struct Start {
    pub muted: bool,
    pub volume: u8,
    #[cfg(feature = "web-timing")]
    pub from_script: bool,
}

pub(super) struct Binding {
    key: u32,
    generation: u32,
    sequence: u32,
    tracks: Tracks,
    duration: Option<f64>,
    base: f64,
    source: Option<MediaSource>,
    worker: Option<Work<ResultSlot>>,
    start: Option<Start>,
}

fn milliseconds(value: f64) -> u32 {
    (value.max(0.) * 1000. + 0.5) as u32
}

fn object_url(value: &str, page: &str) -> bool {
    let Some(base) = Address::parse(page).and_then(|address| address.resolve("/")) else {
        return false;
    };
    value
        .strip_prefix("blob:")
        .and_then(|s| s.strip_prefix(base.as_str()))
        .is_some_and(|token| token.len() == 32 && token.bytes().all(|b| b.is_ascii_hexdigit()))
}

impl Binding {
    pub(super) fn busy(&self) -> bool {
        self.worker.is_some()
    }

    fn new(cmd: &Command) -> Self {
        Self {
            key: cmd.key,
            generation: cmd.generation,
            sequence: 1,
            tracks: Tracks::Mp4,
            duration: None,
            base: 0.,
            source: Some(MediaSource::new()),
            worker: None,
            start: None,
        }
    }

    fn run(&mut self, cmd: Command, position: f64) -> bool {
        if self.key != cmd.key
            || (!cfg!(any(not(target_os = "uefi"), target_feature = "sse2"))
                && !matches!(cmd.tracks, Tracks::Webm))
            || self.generation != cmd.generation
            || self.sequence >= MAX_ACTIONS
            || self.sequence + 1 != cmd.sequence
            || self.worker.is_some()
        {
            return false;
        }
        let Some(mut source) = self.source.take() else {
            return false;
        };
        let change = self.tracks != cmd.tracks;
        let replace = change && source.len() == 0;
        if change {
            // Only the original native parser knows whether its retained
            // initialization is video-only. Its constant-time check rejects
            // a muxed header or an already committed media segment. Never
            // replace a populated parser or replay its untrusted input.
            let pair = matches!(
                (self.tracks, cmd.tracks),
                (Tracks::Mp4, Tracks::Separate) | (Tracks::Webm, Tracks::WebmSeparate)
            );
            if !matches!(cmd.action, Action::Append(..))
                || (!replace && (!pair || source.separate_audio().is_err()))
            {
                self.source = Some(source);
                return false;
            }
        }
        self.tracks = cmd.tracks;
        self.sequence = cmd.sequence;
        self.duration = cmd.duration;
        self.worker = Some(Work::new(move |_| {
            let result = (|| {
                if replace {
                    source = match cmd.tracks {
                        Tracks::Mp4 => MediaSource::new(),
                        Tracks::Separate => {
                            let mut pair = MediaSource::new();
                            pair.separate_audio()?;
                            pair
                        }
                        Tracks::Webm => MediaSource::webm(),
                        Tracks::WebmSeparate => {
                            let mut pair = MediaSource::webm();
                            pair.separate_audio()?;
                            pair
                        }
                    };
                }
                match cmd.action {
                    Action::Append(_, ref bytes) if bytes.is_empty() => {
                        Ok(Update::Append(Append::More))
                    }
                    Action::Append(track, bytes) => {
                        source.append(track, &bytes).map(Update::Append)
                    }
                    Action::End => source.close().map(Update::Close),
                    Action::Remove(end) if end <= milliseconds(position) => source
                        .remove_before(f64::from(end) / 1000.)
                        .map(Update::Discard),
                    _ => Err(Fault::Invalid),
                }
            })();
            ResultSlot { source, result }
        }));
        true
    }

    fn present(&mut self, r: &mut Resources, doc: &mut Document, update: Update) -> bool {
        // The last unknown-length WebM Cluster may only be complete
        // at endOfStream. Publish and seal it as a single media update.
        let seal = matches!(update, Update::Close(Append::Ready(_)));
        let update = match update {
            Update::Close(Append::More) => return false,
            Update::Close(data) => Update::Append(data),
            other => other,
        };
        let slot = r.surfaces.get_mut(&self.key);
        match (slot, update) {
            (_, Update::Append(Append::More)) | (_, Update::Discard(None)) => true,
            (Some(Surface::Movie(movie)), Update::Append(Append::Ready(prefix))) => {
                movie.media_extend(prefix, self.duration) && (!seal || movie.media_end())
            }
            (None, Update::Append(Append::Ready(prefix))) => {
                let mut player = Embedded::media_start(prefix, self.duration);
                if seal && !player.media_end() {
                    return false;
                }
                if let Some(start) = self.start.take() {
                    player.set_volume(start.volume);
                    player.set_muted(start.muted);
                    player.play();
                    #[cfg(feature = "web-timing")]
                    if start.from_script {
                        r.note_surface_play();
                    }
                }
                doc.resize_media(self.key, player.size());
                r.surfaces
                    .insert(self.key, Surface::Movie(Box::new(player)));
                true
            }
            (Some(Surface::Movie(movie)), Update::Append(Append::End)) => movie.media_end(),
            (Some(Surface::Movie(movie)), Update::Discard(Some((origin, prefix)))) => {
                if !movie.media_remove(origin, prefix) {
                    return false;
                }
                self.base = origin;
                true
            }
            _ => false,
        }
    }

    fn reply(&self, r: &Resources, status: u32) -> Reply {
        let end = match r.surfaces.get(&self.key) {
            Some(Surface::Movie(clip)) => milliseconds(clip.buffered()),
            _ => 0,
        };
        let held = self.source.as_ref().map_or(0, MediaSource::len);
        [
            self.generation,
            self.sequence,
            status,
            held as u32,
            milliseconds(self.base),
            end,
        ]
    }
}

impl Resources {
    pub(in crate::apps::browser) fn pending_source_start(
        &mut self,
        key: u32,
    ) -> Option<&mut Option<Start>> {
        let binding = self.source.as_mut().filter(|s| s.key == key)?;
        Some(&mut binding.start)
    }

    // An unvalidated blob attribute has no native binding. A replacement,
    // a queued Play or the first real picture also ends eligibility here.
    pub(in crate::apps::browser) fn unloaded_source(&self) -> Option<u32> {
        let binding = self.source.as_ref()?;
        let key = binding.key;
        (!self.cancelled
            && binding.start.is_none()
            && !self.surfaces.contains_key(&key)
            && self.seen.contains_key(&(Role::Movie, key)))
        .then_some(key)
    }

    // Authoritative acknowledgement of a Play waiting for its first prefix.
    // Dropping the binding or cancelling Play removes this notice.
    pub(in crate::apps::browser) fn pending_source_notice(&self) -> Option<(u32, &str, Start)> {
        let binding = self.source.as_ref()?;
        let start = binding.start?;
        let url = self.seen.get(&(Role::Movie, binding.key))?;
        Some((binding.key, url, start))
    }

    fn attach_source(&mut self, cmd: &Command, doc: &Document, page: &str) -> bool {
        if self.source.is_some()
            || self.playlist.is_some()
            || self.live_key().is_some()
            || self.loaded_movie().is_some()
            || self.cancelled
        {
            return false;
        }
        let Some(index) = doc.tree.index(cmd.key) else {
            return false;
        };
        let element = &doc.tree.nodes[index];
        let src = doc
            .tree
            .media_provider(cmd.key)
            .unwrap_or_else(|| element.get("src"));
        if element.tag != "video" || !object_url(src, page) {
            return false;
        }
        self.denied.remove(&(Role::Movie, cmd.key));
        self.images
            .retain(|e| e.kind != "mediaerror" || e.target != cmd.key);
        self.seen.insert((Role::Movie, cmd.key), String::from(src));
        self.source = Some(Binding::new(cmd));
        true
    }

    pub(in crate::apps::browser) fn source_command(
        &mut self,
        cmd: Command,
        doc: &Document,
        page: &str,
        prefs: Preferences,
    ) {
        let mut reply = [cmd.generation, cmd.sequence, CLOSED, 0, 0, 0];
        if prefs.scripts && prefs.images && !self.cancelled {
            if matches!(cmd.action, Action::Open) {
                if self.attach_source(&cmd, doc, page) {
                    reply[2] = 0;
                } else if let Some(i) = doc.tree.index(cmd.key) {
                    let src = doc
                        .tree
                        .media_provider(cmd.key)
                        .unwrap_or_else(|| doc.tree.nodes[i].get("src"));
                    if src.starts_with("blob:")
                        && src.len() <= super::location::LIMIT
                        && self.denied.len() < super::REQUESTS
                    {
                        self.denied
                            .insert((Role::Movie, cmd.key), String::from(src));
                    }
                }
            } else {
                let position = match self.surfaces.get(&cmd.key) {
                    Some(Surface::Movie(clip)) => clip.position(),
                    _ => 0.,
                };
                #[cfg(feature = "web-timing")]
                let append = matches!(cmd.action, Action::Append(..));
                if self.source.as_mut().is_some_and(|s| s.run(cmd, position)) {
                    #[cfg(feature = "web-timing")]
                    if append {
                        let m = &mut self.diagnostics.media;
                        m.appends = m.appends.saturating_add(1);
                    }
                    return;
                }
            }
        }
        #[cfg(feature = "web-timing")]
        {
            let m = &mut self.diagnostics.media;
            if reply[2] == 0 {
                m.opens = m.opens.saturating_add(1);
            } else {
                m.rejected = m.rejected.saturating_add(1);
            }
        }
        self.source_reply = Some(reply);
    }

    pub(super) fn reconcile_source(&mut self) {
        if self
            .source
            .as_ref()
            .is_some_and(|s| !self.seen.contains_key(&(Role::Movie, s.key)))
        {
            self.drop_source(false);
        }
    }

    pub(in crate::apps::browser) fn drop_source(&mut self, notify: bool) {
        self.source_reply = None;
        if let Some(stream) = self.source.take() {
            if notify {
                self.source_reply = Some(stream.reply(self, CLOSED));
            }
            self.seen.remove(&(Role::Movie, stream.key));
            self.surfaces.remove(&stream.key);
        }
    }

    pub(super) fn poll_source(&mut self, sys: &mut dyn SystemPort, doc: &mut Document) {
        let Some(source) = self.source.as_mut() else {
            return;
        };
        let Some(work) = source.worker.as_mut() else {
            return;
        };
        let Poll::Ready(result) = work.poll(sys) else {
            return;
        };
        let Some(mut source) = self.source.take() else {
            return;
        };
        source.worker = None;
        let status = match result {
            Ok(ResultSlot {
                source: owner,
                result,
            }) => {
                source.source = Some(owner);
                match result {
                    Ok(update) => {
                        if source.present(self, doc, update) {
                            0
                        } else {
                            DECODE
                        }
                    }
                    Err(Fault::Limit) => QUOTA,
                    Err(Fault::Closed) => CLOSED,
                    Err(Fault::Invalid) => DECODE,
                }
            }
            Err(_) => CLOSED,
        };
        #[cfg(feature = "web-timing")]
        if status != 0 {
            let m = &mut self.diagnostics.media;
            match status {
                QUOTA => m.quota = m.quota.saturating_add(1),
                DECODE => m.decode = m.decode.saturating_add(1),
                _ => m.rejected = m.rejected.saturating_add(1),
            }
        }
        self.source_reply = Some(source.reply(self, status));
        if status == 0 || status == QUOTA {
            self.source = Some(source);
        } else {
            self.failures += 1;
            self.surfaces.remove(&source.key);
            // Retain the URL as already attempted until src changes.
            // A handler updating e.g. the title must not generate a
            // second error event for this same object URL.
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    #[test]
    fn partial_webm_cannot_be_retyped_and_a_final_cluster_seals_playback() {
        let mut page = Document::html("<video></video>", true).unwrap();
        let key = page
            .tree
            .nodes
            .iter()
            .find(|n| n.tag == "video")
            .unwrap()
            .key;
        let cmd = |sequence, tracks, action| Command {
            generation: 2,
            key,
            sequence,
            tracks,
            duration: None,
            action,
        };
        let mut binding = Binding::new(&cmd(1, Tracks::Mp4, Action::Open));
        let bytes = include_bytes!("../../video/fixtures/chart-vp9.webm");
        let mut webm = MediaSource::webm();
        assert!(matches!(webm.append(0, &bytes[..598]), Ok(Append::More)));
        binding.source = Some(webm);
        binding.tracks = Tracks::Webm;
        for replacement in [Tracks::Mp4, Tracks::Separate, Tracks::WebmSeparate] {
            assert!(!binding.run(cmd(2, replacement, Action::Append(0, Vec::new())), 0.));
            assert_eq!(binding.source.as_ref().unwrap().len(), 598);
            assert_eq!(binding.sequence, 1);
        }
        let clip = binding
            .source
            .as_mut()
            .unwrap()
            .append(0, &bytes[598..])
            .unwrap();
        assert!(matches!(clip, Append::Ready(_)));
        let mut resources = Resources::default();
        assert!(binding.present(&mut resources, &mut page, Update::Close(clip)));
        let Some(Surface::Movie(movie)) = resources.surfaces.get(&key) else {
            panic!()
        };
        assert!(!movie.playing() && !movie.loading() && movie.muted());
        assert_eq!(movie.duration(), 2.);
        assert_eq!(movie.buffered(), 2.);
    }

    #[test]
    fn video_provider_precedes_src_but_never_crosses_origins() {
        use serde_json::json;
        let local = "blob:https://example.test/0123456789abcdef0123456789abcdef";
        let rows = json!([
            [1, 0, "html", [], ""],
            [2, 1, "head", [], ""],
            [3, 1, "body", [], ""],
            [4, 3, "video", [["src", "/fallback.webm"]], "", 0, local]
        ]);
        let mut page = Document::html("<video></video>", true).unwrap();
        page.tree = super::super::Tree::replace(rows.as_array().unwrap()).unwrap();
        let cmd = Command {
            key: 4,
            generation: 8,
            sequence: 1,
            duration: None,
            tracks: Tracks::Mp4,
            action: Action::Open,
        };
        for (origin, allowed) in [
            ("https://example.test/lesson", true),
            ("http://example.test/lesson", false),
            ("https://other.test/lesson", false),
            ("https://example.test:8443/lesson", false),
        ] {
            let mut r = Resources::default();
            r.scan_with_source(&mut page, origin, Preferences::default(), Some(4));
            assert!(r.queue.is_empty());
            assert_eq!(r.attach_source(&cmd, &page, origin), allowed);
            r.scan(&mut page, origin, Preferences::default());
            assert!(r.queue.is_empty());
            assert_eq!(r.source.is_some(), allowed);
        }
    }

    #[test]
    fn blob_references_are_attached_to_one_exact_origin_and_never_dereferenced() {
        let page = "https://example.test:8443/orbit.html";
        let local = "blob:https://example.test:8443/12345678123456781234567812345678";
        assert!(object_url(local, page));
        assert!(!object_url(local, "https://example.test/orbit.html"));
        assert!(!object_url(local, "http://example.test:8443/"));
        assert!(!object_url(local, "file:///volume/page.html"));
        assert!(!object_url(
            "blob:null/12345678123456781234567812345678",
            page
        ));
        assert!(!object_url(&alloc::format!("{local}?page"), page));
        assert!(!object_url("blob:https://example.test:8443/../../a", page));
    }
}
