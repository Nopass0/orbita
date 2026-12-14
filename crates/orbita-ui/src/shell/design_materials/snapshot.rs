//! A single bounded snapshot keeps all three last-good sources consistent.
use alloc::{string::String, vec::Vec};
use crate::design::{MAX_DOCUMENT, Sources};

const MAGIC: &[u8; 4] = b"ODS1";
const HEADER: usize = 10;
const _: () = assert!(MAX_DOCUMENT <= u16::MAX as usize);
pub(super) const MAX_SNAPSHOT: usize = HEADER + 3 * MAX_DOCUMENT;

pub(super) struct Snapshot([String; 3]);

impl Snapshot {
    /// Establish the same byte limit as decode before any owned copies.
    pub(super) fn from_sources(sources: Sources<'_>) -> Option<Self> {
        let parts = [sources.html, sources.dark_css, sources.light_css];
        if parts.iter().any(|part| part.len() > MAX_DOCUMENT) {
            return None;
        }
        Some(Self(parts.map(String::from)))
    }

    pub(super) fn sources(&self) -> Sources<'_> {
        let [html, dark_css, light_css] = &self.0;
        Sources { html, dark_css, light_css }
    }

    pub(super) fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER + self.0.iter().map(String::len).sum::<usize>());
        out.extend_from_slice(MAGIC);
        for source in &self.0 {
            out.extend_from_slice(&(source.len() as u16).to_le_bytes());
        }
        for source in &self.0 {
            out.extend_from_slice(source.as_bytes());
        }
        out
    }

    pub(super) fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > MAX_SNAPSHOT || bytes.get(..4)? != MAGIC {
            return None;
        }
        let mut payload = bytes.get(HEADER..)?;
        let mut sources = [String::new(), String::new(), String::new()];
        for (i, source) in sources.iter_mut().enumerate() {
            let len = usize::from(u16::from_le_bytes([bytes[4 + i * 2], bytes[5 + i * 2]]));
            if len > MAX_DOCUMENT {
                return None;
            }
            let (part, tail) = payload.split_at_checked(len)?;
            *source = String::from(core::str::from_utf8(part).ok()?);
            payload = tail;
        }
        payload.is_empty().then_some(Self(sources))
    }

    pub(super) fn parts(&self) -> [&str; 3] {
        [&self.0[0], &self.0[1], &self.0[2]]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owned_snapshot_enforces_exact_byte_limit_for_every_source() {
        let at_limit = "я".repeat(MAX_DOCUMENT / 2);
        assert_eq!(at_limit.len(), MAX_DOCUMENT);
        let sources = Sources {
            html: &at_limit,
            dark_css: &at_limit,
            light_css: &at_limit,
        };
        let encoded = Snapshot::from_sources(sources).unwrap().encode();
        assert_eq!(encoded.len(), MAX_SNAPSHOT);
        assert_eq!(Snapshot::decode(&encoded).unwrap().parts(), [at_limit.as_str(); 3]);

        let mut oversized = at_limit;
        oversized.push('x');
        let ordinary = Sources { html: "", dark_css: "", light_css: "" };
        for sources in [
            Sources { html: &oversized, ..ordinary },
            Sources { dark_css: &oversized, ..ordinary },
            Sources { light_css: &oversized, ..ordinary },
        ] {
            assert!(Snapshot::from_sources(sources).is_none());
        }
    }

    #[test]
    fn rejects_wrong_version_utf8_size_and_trailing_data() {
        let sources = Sources { html: "Орбита", dark_css: "dark", light_css: "light" };
        let encoded = Snapshot::from_sources(sources).unwrap().encode();
        assert_eq!(Snapshot::decode(&encoded).unwrap().parts(), ["Орбита", "dark", "light"]);
        for n in 0..encoded.len() {
            assert!(Snapshot::decode(&encoded[..n]).is_none());
        }
        for (i, value) in [(0, b'X'), (5, 33), (HEADER, 0xff)] {
            let mut corrupt = encoded.clone();
            corrupt[i] = value;
            assert!(Snapshot::decode(&corrupt).is_none());
        }
        let mut oversized = encoded;
        oversized.push(0);
        assert!(Snapshot::decode(&oversized).is_none());
    }
}
