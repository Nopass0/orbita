//! Direct videos, HLS and DASH share the document's network permissions. The AP
//! gets immutable bytes only. Dropping a playlist also drops its work slot,
//! so a late reply cannot replace a newer source in the same DOM element.
mod adapt;
mod options;
#[cfg(all(test, any(not(target_os = "uefi"), target_feature = "sse2")))]
mod single_file;
use super::{Document, Embedded, MAX_VIDEO, Request, Resources, Role, Surface, SystemPort, Work};
use crate::apps::video::{
    DecodeReply,
    dash::Plan,
    hls::{Manifest, Prefix, SingleFile, Variants},
};
use alloc::{boxed::Box, collections::VecDeque, string::String, sync::Arc, vec::Vec};
use core::task::Poll;
pub(in crate::apps::browser) use options::Quality;

enum Indexed {
    Stream(Prefix),
    Preview(Box<DecodeReply>),
}

#[derive(Default)]
pub(super) struct Playlist {
    pub(super) key: u32,
    pub(super) urls: VecDeque<String>,
    dash: Option<Plan>,
    file: Option<SingleFile>,
    variants: Option<Variants>,
    quality: adapt::Adapt,
    selection: options::Selection,
    mapped: bool,
    seconds: f64,
    chunks: Vec<Arc<Vec<u8>>>,
    bytes: usize,
    pending: Option<(Request, Work<Option<Indexed>>)>,
}

impl Playlist {
    /// A single complete response uses the same revocable worker slot
    /// as the last part of a segmented stream. It cannot enqueue a URL.
    pub(super) fn single(request: Request, bytes: Vec<u8>, direct: bool) -> Self {
        Self {
            key: request.key,
            bytes: bytes.len(),
            pending: Some((
                request,
                Work::new(move |worker| {
                    let prefix = Prefix::complete(bytes)?;
                    if direct
                        && worker
                        && let Some(reply) = DecodeReply::prime_preview(&prefix)
                    {
                        return Some(Indexed::Preview(reply));
                    }
                    Some(Indexed::Stream(prefix))
                }),
            )),
            ..Self::default()
        }
    }

    pub(super) fn new(key: u32, urls: VecDeque<String>, manifest: &Manifest) -> Self {
        Self {
            key,
            urls,
            mapped: manifest.mapped,
            seconds: manifest.seconds,
            ..Self::default()
        }
    }

    fn master(key: u32, variants: Variants) -> Self {
        Self {
            key,
            urls: VecDeque::from([variants.first()]),
            variants: Some(variants),
            ..Self::default()
        }
    }

    pub(super) fn direct_index(&self) -> Option<&Request> {
        let (request, _) = self.pending.as_ref()?;
        (request.role == Role::Movie).then_some(request)
    }

    pub(super) fn indexing(&self) -> bool {
        self.pending.is_some()
    }

    // The dedicated HLS single-file plan requests a whole object,
    // never an HTTP range. A partial response cannot satisfy the plan.
    pub(super) fn accepts_reply(&self, request: &Request, response: &super::HttpProgress) -> bool {
        self.file.is_none()
            || request.role != Role::Part
            || request.key != self.key
            || matches!(
                response,
                super::HttpProgress::Complete {
                    status: 200,
                    content_range: None,
                    ..
                }
            )
    }

    pub(super) fn accept(&mut self, request: &Request, bytes: Vec<u8>) -> bool {
        if bytes.is_empty() || bytes.len() > MAX_VIDEO - self.bytes || self.indexing() {
            return false;
        }
        if let Some(file) = &self.file
            && (!self.urls.is_empty() || bytes.len() != file.size())
        {
            return false;
        }
        self.bytes += bytes.len();
        if let Some(file) = self.file.take() {
            let mapped = self.mapped;
            self.pending = Some((
                Request::local(request.key, Role::Part, request.url.clone()),
                Work::new(move |_| file.index(bytes, mapped).map(Indexed::Stream)),
            ));
            return true;
        }
        self.chunks.push(Arc::new(bytes));
        if let Some(plan) = &self.dash {
            let Some(window) = plan.ready(self.chunks.len()) else {
                return !self.urls.is_empty();
            };
            let parts = self.chunks.clone();
            let token = Request::local(request.key, Role::Part, request.url.clone());
            self.pending = Some((
                token,
                Work::new(move |_| window.index(&parts).map(Indexed::Stream)),
            ));
            return true;
        }
        let mapped = self.mapped;
        if mapped && self.chunks.len() == 1 || self.replacing() && !self.urls.is_empty() {
            return true;
        }
        let parts = self.chunks.clone();
        let token = Request::local(request.key, Role::Part, request.url.clone());
        self.pending = Some((
            token,
            Work::new(move |_| Prefix::read(&parts, mapped).map(Indexed::Stream)),
        ));
        true
    }
}

impl Resources {
    fn media_viewport(&self) -> (u32, u32) {
        let page = self.viewport.unwrap_or_default();
        let physical = |css: f32| (css * page.ratio.clamp(0.5, 4.)).clamp(1., 8192.) as u32;
        (physical(page.width), physical(page.height))
    }

    pub(super) fn begin_dash(&mut self, key: u32, url: &str, body: &[u8]) -> bool {
        let budget = MAX_VIDEO.min(super::TOTAL.saturating_sub(self.used));
        let Some(mut plan) = Plan::parse(
            body,
            url,
            self.media_viewport(),
            budget,
            &super::same_origin,
        ) else {
            return false;
        };
        if self.attempts + plan.urls.len() > super::REQUESTS {
            return false;
        }
        self.attempts += plan.urls.len();
        self.playlist = Some(Playlist {
            key,
            urls: core::mem::take(&mut plan.urls),
            seconds: plan.seconds,
            dash: Some(plan),
            ..Playlist::default()
        });
        self.next_part()
    }

    /// Master and child addresses are resolved relative to the final
    /// origin-checked response URL. Only one rendition level is allowed.
    pub(super) fn begin_playlist(&mut self, key: u32, url: &str, body: &[u8]) -> bool {
        let size = self.media_viewport();
        if self.playlist.is_none()
            && let Some(variants) = Variants::parse(body, size, |s| super::same_origin(url, s))
        {
            if self.attempts >= super::REQUESTS {
                return false;
            }
            self.attempts += 1;
            self.playlist = Some(Playlist::master(key, variants));
            return self.next_part();
        }
        // Only an original media list or the first selected child
        // may establish a live feed or a complete single-file source.
        let retry = self.playlist.as_ref().is_some_and(|active| {
            active.key != key || active.quality.timeline.is_some() || !active.selecting()
        });
        let Some(mut manifest) = Manifest::parse(body) else {
            if retry {
                return false;
            }
            let inherited = self
                .playlist
                .as_ref()
                .and_then(|p| p.variants.as_ref())
                .is_some_and(|m| m.independent);
            return self.register_live(key, url, body, inherited);
        };
        if let Some(file) = manifest.single.take() {
            // Every URI has already been checked for exact equality.
            // Resolve it once and charge one request before enqueueing.
            let remaining = super::TOTAL.saturating_sub(self.used);
            if retry
                || self.attempts >= super::REQUESTS
                || file.size() > remaining.min(MAX_VIDEO).min(orbita_web::HTTP_BODY_BYTES)
            {
                return false;
            }
            let Some(address) = manifest
                .parts
                .first()
                .and_then(|part| super::same_origin(url, part))
            else {
                return false;
            };
            self.attempts += 1;
            let mut stream = Playlist::new(key, VecDeque::from([address]), &manifest);
            stream.file = Some(file);
            self.playlist = Some(stream);
            return self.next_part();
        }
        let Some(urls) = manifest
            .parts
            .iter()
            .map(|s| super::same_origin(url, s))
            .collect::<Option<VecDeque<_>>>()
        else {
            return false;
        };
        if let Some(stream) = self
            .playlist
            .as_mut()
            .filter(|p| p.key == key && p.switching())
        {
            return stream.match_trial(manifest, urls) && self.next_part();
        }
        if let Some(stream) = self
            .playlist
            .as_mut()
            .filter(|p| p.key == key && p.matching())
        {
            return stream.replacement(manifest, urls) && self.next_part();
        }
        let remaining = MAX_VIDEO.min(super::TOTAL.saturating_sub(self.used));
        if let Some(stream) = self.playlist.as_mut()
            && let Some(variants) = &mut stream.variants
            && let Some(lower) = variants.smaller(manifest.seconds, remaining)
        {
            if self.attempts >= super::REQUESTS {
                return false;
            }
            self.attempts += 1;
            stream.urls.push_back(lower);
            return self.next_part();
        }
        if self.attempts + urls.len() > super::REQUESTS {
            return false;
        }
        self.attempts += urls.len();
        let mut stream = Playlist::new(key, urls, &manifest);
        if let Some(master) = self.playlist.take() {
            stream.variants = master.variants;
            stream.quality.timeline = Some(manifest);
        }
        self.playlist = Some(stream);
        self.next_part()
    }

    pub(super) fn poll_prefix(&mut self, sys: &mut dyn SystemPort, doc: &mut Document) {
        let Some(stream) = self.playlist.as_mut() else {
            return;
        };
        let Some((_, index)) = stream.pending.as_mut() else {
            return;
        };
        let Poll::Ready(index) = index.poll(sys) else {
            return;
        };
        let Some((request, _)) = stream.pending.take() else {
            return;
        };
        let last = stream.urls.is_empty();
        let seconds = stream.seconds;
        let trial = stream.switching_at();
        let replacing = stream.replacing();
        let key = stream.key;
        if !self.current(doc, &request) {
            self.playlist = None;
            return;
        }
        let indexed = matches!(index, Ok(Some(_)));
        let valid = match index {
            Ok(Some(Indexed::Preview(reply))) => {
                if last
                    && !self.surfaces.contains_key(&key)
                    && let Some(clip) = Embedded::from_preview(*reply)
                {
                    doc.resize_media(key, clip.size());
                    self.surfaces.insert(key, Surface::Movie(Box::new(clip)));
                    true
                } else {
                    false
                }
            }
            Ok(Some(Indexed::Stream(prefix))) => match self.surfaces.get_mut(&key) {
                Some(Surface::Movie(clip)) if replacing => last && clip.replace_rendition(prefix),
                Some(Surface::Movie(clip)) => match trial {
                    Some((at, len)) => clip.switch_rendition(prefix, at, len, last),
                    None => clip.extend(prefix, last),
                },
                Some(Surface::Picture(_)) => false,
                None => {
                    let clip = Embedded::initial(prefix, seconds, last);
                    doc.resize_media(key, clip.size());
                    self.surfaces.insert(key, Surface::Movie(Box::new(clip)));
                    true
                }
            },
            // An access unit may end in the following segment. Only an
            // index accepted by the full parser is exposed to the player.
            Ok(None) => {
                !last && trial.is_none() && self.playlist.as_ref().is_some_and(|s| s.dash.is_none())
            }
            Err(_) => false,
        };
        if valid
            && indexed
            && !last
            && let Some(stream) = self.playlist.as_mut()
        {
            if trial.is_some() {
                stream.commit_trial();
            } else if request.role == Role::Part && !stream.queued() {
                let remaining =
                    (MAX_VIDEO - stream.bytes).min(super::TOTAL.saturating_sub(self.used));
                stream.propose(remaining, &mut self.attempts);
            }
        }
        if !valid || !last && !self.next_part() {
            if request.role == Role::Movie {
                self.playlist = None;
            }
            self.failed(request);
        } else if last {
            self.finished(key);
        }
    }
}
