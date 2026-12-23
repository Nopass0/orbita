//! Local SVG and data-image payloads stay in the browser process. Only a
//! bounded opaque identifier crosses the workspace and may request pixels.
use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
};
use percent_encoding::percent_decode_str;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use url::Url;

const MAX_ITEM: usize = 128 * 1024;
const MAX_TOTAL: usize = 384 * 1024;
const MAX_ITEMS: usize = 32;

/// Encode renderer-owned pixels only. There is no filesystem or URL lookup
/// and no drawImage from a foreign origin. The result must also fit inside
/// the same per-item budget as a page's embedded raster.
pub(super) fn canvas(size: &str, data: &str) -> Option<String> {
    use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
    let (w, h) = size.split_once('x')?;
    let (w, h) = (w.parse::<u32>().ok()?, h.parse::<u32>().ok()?);
    if !(1..=2048).contains(&w) || !(1..=2048).contains(&h) || w * h > 65536 {
        return None;
    }
    let len = (w * h * 4) as usize;
    if data.len() != len.div_ceil(3) * 4 {
        return None;
    }
    let rgba = STANDARD.decode(data).ok()?;
    if rgba.len() != len {
        return None;
    }
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(&rgba, w, h, ExtendedColorType::Rgba8)
        .ok()?;
    if png.len() > MAX_ITEM {
        return None;
    }
    Some(format!("data:image/png;base64,{}", STANDARD.encode(png)))
}

/// Read dimensions only after the shared decoder has accepted the file.
pub(super) fn svg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    use resvg::usvg::roxmltree::{Document, ParsingOptions};
    let doc = Document::parse_with_options(
        std::str::from_utf8(bytes).ok()?,
        ParsingOptions {
            nodes_limit: 1024,
            allow_dtd: false,
            ..Default::default()
        },
    )
    .ok()?;
    let dimension = |name: &str| {
        let s = doc.root_element().attribute(name)?.trim();
        let n = s
            .strip_suffix("px")
            .unwrap_or(s)
            .trim()
            .parse::<f32>()
            .ok()?;
        (n > 0.0 && n.is_finite()).then_some(n.round().max(1.0) as u32)
    };
    Some((dimension("width")?, dimension("height")?))
}

#[derive(Default)]
pub(super) struct Embedded {
    bytes: usize,
    items: BTreeMap<String, (Vec<u8>, bool)>,
}

impl Embedded {
    pub(super) fn allocated(&self) -> usize {
        self.bytes + self.items.len() * 128
    }
    pub(super) fn preview(&self, id: &str) -> Option<String> {
        self.raster(id).map(|r| r.encoded)
    }
    pub(super) fn raster(&self, id: &str) -> Option<crate::Raster> {
        let (bytes, svg) = self.items.get(id)?;
        super::raster(bytes, if *svg { "image/svg+xml" } else { "" })
    }
    fn keep(&mut self, bytes: Vec<u8>, svg: bool) -> Option<String> {
        if bytes.is_empty() || bytes.len() > MAX_ITEM {
            return None;
        }
        let sum = Sha256::digest(&bytes);
        let id = format!(
            "embedded:{}:{}",
            if svg { 'v' } else { 'r' },
            STANDARD_NO_PAD.encode(&sum[..16])
        );
        if !self.items.contains_key(&id) {
            if self.items.len() >= MAX_ITEMS || self.bytes + bytes.capacity() > MAX_TOTAL {
                return None;
            }
            self.bytes += bytes.capacity();
            self.items.insert(id.clone(), (bytes, svg));
        }
        Some(id)
    }
    pub(super) fn data(&mut self, url: &str) -> Option<String> {
        if url.len() > 2 * MAX_ITEM || !url.get(..5)?.eq_ignore_ascii_case("data:") {
            return None;
        }
        let (meta, body) = url[5..].split_once(',')?;
        let meta = meta.to_ascii_lowercase();
        let mime = meta.split(';').next()?;
        if !matches!(
            mime,
            "image/svg+xml"
                | "image/png"
                | "image/jpeg"
                | "image/gif"
                | "image/webp"
                | "image/bmp"
                | "image/x-icon"
                | "image/vnd.microsoft.icon"
        ) {
            return None;
        }
        let mut bytes: Vec<_> = percent_decode_str(body).collect();
        if meta.ends_with(";base64") {
            bytes.retain(|v| !v.is_ascii_whitespace());
            bytes = STANDARD
                .decode(&bytes)
                .or_else(|_| STANDARD_NO_PAD.decode(&bytes))
                .ok()?;
        }
        self.keep(bytes, mime == "image/svg+xml")
    }
    pub(super) fn svg(&mut self, element: scraper::ElementRef<'_>) -> Option<String> {
        if self.items.len() >= MAX_ITEMS || self.bytes >= MAX_TOTAL {
            return None;
        }
        let mut markup = element.html();
        if markup.len() > MAX_ITEM || !markup.starts_with("<svg") {
            return None;
        }
        if !markup.split('>').next()?.contains("xmlns=") {
            markup.insert_str(4, " xmlns=\"http://www.w3.org/2000/svg\"");
        }
        self.keep(markup.into_bytes(), true)
    }
}

/// Pick an available image near the 384 CSS pixel preview budget. Ignore
/// malformed descriptors and never let a srcset bypass the origin check.
pub(super) fn candidate(page: &Url, base: &Url, src: &str, set: &str) -> Option<Url> {
    let mut best = None;
    let mut score = u32::MAX;
    if !set.to_ascii_lowercase().contains("data:") {
        for part in set.split(',').take(32) {
            let mut fields = part.split_ascii_whitespace();
            let Some(name) = fields.next() else {
                continue;
            };
            let Some(url) = crate::net::link(base, name).filter(|u| u.origin() == page.origin())
            else {
                continue;
            };
            let target = match fields.next() {
                None => 384,
                Some(s) if s.ends_with('w') => s[..s.len() - 1].parse::<u32>().unwrap_or(0),
                Some(s) if s.ends_with('x') => {
                    (s[..s.len() - 1].parse::<f32>().unwrap_or(0.) * 384.) as u32
                }
                Some(_) => continue,
            };
            if fields.next().is_some() || !(1..=16384).contains(&target) {
                continue;
            }
            let rank = if target >= 384 {
                target - 384
            } else {
                16384 - target
            };
            if rank < score {
                best = Some(url);
                score = rank;
            }
        }
    }
    best.or_else(|| {
        if src.is_empty() {
            return None;
        }
        crate::net::link(base, src).filter(|u| u.origin() == page.origin())
    })
}
