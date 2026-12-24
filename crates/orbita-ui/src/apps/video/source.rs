//! The browser picks a container when constructing the first SourceBuffer.
//! No MIME sniffing or decoder fallback is allowed after that choice.
use super::{Append, Fault, hls::Prefix, mp4::media_source as iso, webm::media_source as ebml};
type Result<T> = core::result::Result<T, Fault>;

pub(crate) struct MediaSource(Container);

enum Container {
    Iso(iso::MediaSource),
    WebM(ebml::Source),
}

impl MediaSource {
    pub(crate) fn new() -> Self {
        Self(Container::Iso(iso::MediaSource::new()))
    }

    pub(crate) fn webm() -> Self {
        Self(Container::WebM(ebml::Source::default()))
    }

    pub(crate) fn len(&self) -> usize {
        match &self.0 {
            Container::Iso(s) => s.len(),
            Container::WebM(s) => s.len(),
        }
    }

    pub(crate) fn separate_audio(&mut self) -> Result<()> {
        match &mut self.0 {
            Container::Iso(s) => s.separate_audio(),
            Container::WebM(s) => s.separate_audio(),
        }
    }

    pub(crate) fn append(&mut self, input: u8, data: &[u8]) -> Result<Append> {
        match &mut self.0 {
            Container::Iso(s) => s.append(input, data),
            Container::WebM(s) => s.append(input, data),
        }
    }

    pub(crate) fn remove_before(&mut self, seconds: f64) -> Result<Option<(f64, Prefix)>> {
        match &mut self.0 {
            Container::Iso(s) => s.remove_before(seconds),
            Container::WebM(s) => s.remove_before(seconds),
        }
    }

    pub(crate) fn close(&mut self) -> Result<Append> {
        match &mut self.0 {
            Container::Iso(s) => s.close(),
            Container::WebM(s) => s.close(),
        }
    }
}
