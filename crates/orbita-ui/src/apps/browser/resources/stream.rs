//! Direct videos and HLS share the document's network permissions. The AP
//! gets immutable bytes only. Dropping a playlist also drops its work slot,
//! so a late reply cannot replace a newer source in the same DOM element.
use super::{Document, Embedded, MAX_VIDEO, Request, Resources, Role, Surface, SystemPort, Work};
use crate::apps::video::hls::{Manifest, Prefix, Variants};
use alloc::{boxed::Box, collections::VecDeque, string::String, sync::Arc, vec::Vec};
use core::task::Poll;

pub(super) struct Playlist {
    pub(super) key: u32,
    pub(super) urls: VecDeque<String>,
    variants: Option<Variants>,
    mapped: bool,
    seconds: f64,
    chunks: Vec<Arc<Vec<u8>>>,
    bytes: usize,
    pending: Option<(Request, Work<Option<Prefix>>)>,
}

impl Playlist {
    /// A single complete response uses the same revocable worker slot
    /// as the last part of a segmented stream. It cannot enqueue a URL.
    pub(super) fn single(request: Request, bytes: Vec<u8>) -> Self {
        Self {
            key: request.key,
            urls: VecDeque::new(),
            mapped: false,
            variants: None,
            seconds: 0.,
            chunks: Vec::new(),
            bytes: bytes.len(),
            pending: Some((request, Work::new(move |_| Prefix::complete(bytes)))),
        }
    }

    pub(super) fn new(key: u32, urls: VecDeque<String>, manifest: &Manifest) -> Self {
        Self {
            key,
            urls,
            mapped: manifest.mapped,
            variants: None,
            seconds: manifest.seconds,
            chunks: Vec::new(),
            bytes: 0,
            pending: None,
        }
    }

    fn master(key: u32, variants: Variants) -> Self {
        Self {
            key,
            urls: VecDeque::from([variants.first()]),
            variants: Some(variants),
            mapped: false,
            seconds: 0.,
            chunks: Vec::new(),
            bytes: 0,
            pending: None,
        }
    }

    pub(super) fn selecting(&self) -> bool {
        self.variants.is_some()
    }

    pub(super) fn indexing(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn accept(&mut self, request: &Request, bytes: Vec<u8>) -> bool {
        if bytes.is_empty() || bytes.len() > MAX_VIDEO - self.bytes || self.indexing() {
            return false;
        }
        self.bytes += bytes.len();
        self.chunks.push(Arc::new(bytes));
        let mapped = self.mapped;
        if mapped && self.chunks.len() == 1 {
            return true;
        }
        let parts = self.chunks.clone();
        let token = Request::local(request.key, Role::Part, request.url.clone());
        self.pending = Some((token, Work::new(move |_| Prefix::read(&parts, mapped))));
        true
    }
}

impl Resources {
    /// Master and child addresses are resolved relative to the final
    /// origin-checked response URL. Only one rendition level is allowed.
    pub(super) fn begin_playlist(&mut self, key: u32, url: &str, body: &[u8]) -> bool {
        let page = self.viewport.unwrap_or_default();
        let physical = |css: f32| (css * page.ratio.clamp(0.5, 4.)).clamp(1., 8192.) as u32;
        let size = (physical(page.width), physical(page.height));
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
        let Some(manifest) = Manifest::parse(body) else {
            return false;
        };
        let Some(urls) = manifest
            .parts
            .iter()
            .map(|s| super::same_origin(url, s))
            .collect::<Option<VecDeque<_>>>()
        else {
            return false;
        };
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
        self.playlist = Some(Playlist::new(key, urls, &manifest));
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
        let key = stream.key;
        if !self.current(doc, &request) {
            self.playlist = None;
            return;
        }
        let valid = match index {
            Ok(Some(prefix)) => match self.surfaces.get_mut(&key) {
                Some(Surface::Movie(clip)) => clip.extend(prefix, last),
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
            Ok(None) => !last,
            Err(_) => false,
        };
        if !valid || !last && !self.next_part() {
            if request.role == Role::Movie {
                self.playlist = None;
            }
            self.failed(request);
        } else if last {
            self.seen.remove(&(Role::Part, key));
            self.playlist = None;
        }
    }
}
