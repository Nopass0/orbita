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

pub(in crate::apps::browser) struct Command {
    pub generation: u32,
    pub key: u32,
    pub sequence: u32,
    pub separate: bool,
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
    Discard(Option<(f64, Prefix)>),
}

struct ResultSlot {
    source: MediaSource,
    result: Result<Update, Fault>,
}

pub(super) struct Binding {
    key: u32,
    generation: u32,
    sequence: u32,
    separate: bool,
    duration: Option<f64>,
    base: f64,
    source: Option<MediaSource>,
    worker: Option<Work<ResultSlot>>,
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
            separate: false,
            duration: None,
            base: 0.,
            source: Some(MediaSource::new()),
            worker: None,
        }
    }

    fn run(&mut self, cmd: Command, position: f64) -> bool {
        if self.key != cmd.key
            || self.generation != cmd.generation
            || self.sequence >= MAX_ACTIONS
            || self.sequence + 1 != cmd.sequence
            || self.worker.is_some()
            || self.separate && !cmd.separate
        {
            return false;
        }
        let Some(mut source) = self.source.take() else {
            return false;
        };
        let add_audio = cmd.separate && !self.separate;
        if add_audio && source.len() != 0 {
            self.source = Some(source);
            return false;
        }
        self.separate = cmd.separate;
        self.sequence = cmd.sequence;
        self.duration = cmd.duration;
        self.worker = Some(Work::new(move |_| {
            let result = (|| {
                if add_audio {
                    source.separate_audio()?;
                }
                match cmd.action {
                    Action::Append(_, ref bytes) if bytes.is_empty() => {
                        Ok(Update::Append(Append::More))
                    }
                    Action::Append(track, bytes) => {
                        source.append(track, &bytes).map(Update::Append)
                    }
                    Action::End => source.close().map(Update::Append),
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
        let slot = r.surfaces.get_mut(&self.key);
        match (slot, update) {
            (_, Update::Append(Append::More)) | (_, Update::Discard(None)) => true,
            (Some(Surface::Movie(movie)), Update::Append(Append::Ready(prefix))) => {
                movie.media_extend(prefix, self.duration)
            }
            (None, Update::Append(Append::Ready(prefix))) => {
                let player = Embedded::media_start(prefix, self.duration);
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
    fn attach_source(&mut self, cmd: &Command, doc: &Document, page: &str) -> bool {
        if !cfg!(any(not(target_os = "uefi"), target_feature = "sse2"))
            || self.source.is_some()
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
        let src = element.get("src");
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
                    let src = doc.tree.nodes[i].get("src");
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
                if self.source.as_mut().is_some_and(|s| s.run(cmd, position)) {
                    return;
                }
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
