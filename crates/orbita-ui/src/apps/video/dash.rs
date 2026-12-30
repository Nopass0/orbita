//! Single-period, finite ISO-BMFF presentations. Network access stays in
//! browser::resources, which resolves every URL before admitting a plan.
//! No remote schemas, XLink expansion, entity resolvers, or byte ranges.
mod address;
mod time;

use super::hls::Prefix;
use alloc::{collections::VecDeque, string::String, sync::Arc, vec::Vec};
use roxmltree::{Document, Node, ParsingOptions};

const LIMIT: usize = 16;
const MAX_MPD: usize = 32 * 1024;
const SUPPORTED: bool = cfg!(any(not(target_os = "uefi"), target_feature = "sse2"));
type Resolve<'a> = &'a dyn Fn(&str, &str) -> Option<String>;

pub(crate) struct Plan {
    pub(crate) seconds: f64,
    pub(crate) urls: VecDeque<String>,
    parts: Vec<Part>,
    multiplexed: bool,
}

#[derive(Clone, Copy)]
struct Part {
    audio: bool,
    publish: Option<f64>,
}

fn one<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Option<Node<'a, 'i>>> {
    let mut matches = node
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == name);
    let result = matches.next();
    matches.next().is_none().then_some(result)
}

fn decimal(value: Option<&str>, default: u64) -> Option<u64> {
    let Some(input) = value else {
        return Some(default);
    };
    if input.len() > 18 || !input.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    input.parse().ok()
}

fn document(data: &[u8]) -> Option<Document<'_>> {
    if !SUPPORTED || data.len() > MAX_MPD {
        return None;
    }
    let text = core::str::from_utf8(data).ok()?;
    let document = Document::parse_with_options(
        text,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: 512,
            ..Default::default()
        },
    )
    .ok()?;
    let root = document.root_element();
    if root.tag_name().name() != "MPD"
        || !matches!(
            root.tag_name().namespace(),
            None | Some("urn:mpeg:dash:schema:mpd:2011")
        )
        || !matches!(root.attribute("type"), None | Some("static"))
    {
        return None;
    }
    Some(document)
}

pub(crate) fn recognizes(data: &[u8]) -> bool {
    document(data).is_some()
}

fn supported(doc: &Document<'_>) -> bool {
    let ns = doc.root_element().tag_name().namespace();
    doc.descendants().filter(Node::is_element).all(|node| {
        node.tag_name().namespace() == ns
            && !matches!(
                node.tag_name().name(),
                "ContentProtection"
                    | "Location"
                    | "PatchLocation"
                    | "SegmentBase"
                    | "SegmentURLIndex"
                    | "RepresentationIndex"
                    | "SubRepresentation"
                    | "ContentSteering"
                    | "EssentialProperty"
                    | "BitstreamSwitching"
            )
            && !node.attributes().any(|a| {
                a.namespace() == Some("http://www.w3.org/1999/xlink")
                    || matches!(
                        a.name(),
                        "href"
                            | "range"
                            | "mediaRange"
                            | "indexRange"
                            | "dependencyId"
                            | "availabilityTimeOffset"
                            | "availabilityTimeComplete"
                    )
            })
    })
}

struct Choice<'a, 'i> {
    node: Node<'a, 'i>,
    rate: u64,
    score: (bool, u64, u64),
    multiplexed: bool,
}

/// A video representation may carry a single AAC-LC stream. Accept
/// either codec order, verify the actual tracks again when indexing.
fn video_codecs(value: &str) -> Option<bool> {
    if value.is_empty() {
        return Some(false);
    }
    let (mut video, mut audio) = (false, false);
    for codec in value.split(',').map(str::trim) {
        match codec {
            "mp4a" | "mp4a.40.2" if !audio => audio = true,
            v if !video => {
                let (name, profile) = v.split_once('.').unwrap_or((v, ""));
                if !matches!(name, "avc1" | "avc3")
                    || (v.len() != name.len()
                        && (profile.len() != 6
                            || !profile.as_bytes().iter().all(u8::is_ascii_hexdigit)))
                {
                    return None;
                }
                video = true;
            }
            _ => return None,
        }
    }
    video.then_some(audio)
}

fn choices<'a, 'i>(
    set: Node<'a, 'i>,
    audio: bool,
    viewport: (u32, u32),
    max_rate: u64,
) -> Option<Vec<Choice<'a, 'i>>> {
    let mut valid = Vec::new();
    for (i, rep) in set
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "Representation")
        .enumerate()
    {
        if i >= 8 {
            return None;
        }
        let attr = |name: &str| rep.attribute(name).or_else(|| set.attribute(name));
        let rate = decimal(attr("bandwidth"), 0)?;
        if rate == 0 || rate > max_rate {
            continue;
        }
        let codecs = attr("codecs").unwrap_or("");
        let mut multiplexed = false;
        let score = if audio {
            if attr("mimeType") != Some("audio/mp4")
                || !matches!(codecs, "" | "mp4a" | "mp4a.40.2")
                || !(8_000..=96_000).contains(&decimal(attr("audioSamplingRate"), 44_100)?)
            {
                continue;
            }
            // Prefer an ordinary stereo rate without spending the
            // entire shared response budget on the sound track.
            (true, u64::MAX - rate.abs_diff(128_000), u64::MAX - rate)
        } else {
            let Some(inline) = video_codecs(codecs) else {
                continue;
            };
            multiplexed = inline;
            let width = decimal(attr("width"), 1)?;
            let height = decimal(attr("height"), 1)?;
            if attr("mimeType") != Some("video/mp4")
                || !(1..=1920).contains(&width)
                || !(1..=1080).contains(&height)
            {
                continue;
            }
            let fits = width <= u64::from(viewport.0) && height <= u64::from(viewport.1);
            let area = width * height;
            (
                fits,
                if fits { area } else { u64::MAX - area },
                u64::MAX - rate,
            )
        };
        valid.push(Choice {
            node: rep,
            rate,
            score,
            multiplexed,
        });
    }
    (!valid.is_empty()).then_some(valid)
}

impl Plan {
    pub(crate) fn parse(
        data: &[u8],
        url: &str,
        viewport: (u32, u32),
        budget: usize,
        resolve: Resolve<'_>,
    ) -> Option<Self> {
        let doc = document(data)?;
        if !supported(&doc) {
            return None;
        }
        let root = doc.root_element();
        let period = one(root, "Period")??;
        if time::duration(period.attribute("start").unwrap_or("PT0S"))? != 0. {
            return None;
        }
        let seconds = time::duration(
            root.attribute("mediaPresentationDuration")
                .or_else(|| period.attribute("duration"))?,
        )?;
        if seconds < 0.01
            || period
                .attribute("duration")
                .is_some_and(|s| time::duration(s) != Some(seconds))
        {
            return None;
        }
        let base = address::root(resolve, url, root)?;
        let base = address::root(resolve, &base, period)?;
        let (mut video, mut audio) = (None, None);
        for set in period
            .children()
            .filter(|n| n.is_element() && n.tag_name().name() == "AdaptationSet")
        {
            let mime = set.attribute("mimeType").or_else(|| {
                set.children()
                    .find(|n| n.is_element() && n.tag_name().name() == "Representation")
                    .and_then(|n| n.attribute("mimeType"))
            });
            let kind = set
                .attribute("contentType")
                .or_else(|| mime?.split('/').next())?;
            let slot = match kind {
                "video" => &mut video,
                "audio" => &mut audio,
                _ => return None,
            };
            if slot.replace(set).is_some() {
                return None;
            }
        }
        // Reserve the least expensive supported audio rendition before
        // scoring pictures. Selecting 128 kbps first can otherwise rule
        // out an entire presentation despite an affordable AAC alternative.
        let budget = (8. * budget.min(super::embedded::MAX_INLINE) as f64 / seconds) as u64;
        let sounds = match audio {
            Some(set) => choices(set, true, viewport, budget)?,
            None => Vec::new(),
        };
        let reserve = sounds.iter().map(|s| s.rate).min().unwrap_or(0);
        let picture = choices(video?, false, viewport, budget.checked_sub(reserve)?)?
            .into_iter()
            .filter(|v| !v.multiplexed || sounds.is_empty())
            .max_by_key(|v| v.score)?;
        let address = |c: &Choice<'_, '_>| {
            let base = address::root(resolve, &base, c.node.parent_element()?)?;
            address::track(resolve, &base, c.node, c.rate, seconds)
        };
        let sound = if sounds.is_empty() {
            None
        } else {
            let available = budget.checked_sub(picture.rate)?;
            let best = sounds
                .iter()
                .filter(|s| s.rate <= available)
                .max_by_key(|s| s.score)?;
            Some(address(best)?)
        };
        Self::schedule(seconds, address(&picture)?, sound, picture.multiplexed)
    }

    fn push(&mut self, url: String, audio: bool) -> Option<()> {
        if self.urls.contains(&url) {
            return None;
        }
        self.urls.push_back(url);
        self.parts.push(Part {
            audio,
            publish: None,
        });
        Some(())
    }

    /// Align independent boundaries. For instance, a 1 s video segment
    /// can need two AAC segments before it can be played, and the next
    /// picture can share the second audio fragment with the first.
    fn schedule(
        seconds: f64,
        picture: address::Track,
        sound: Option<address::Track>,
        multiplexed: bool,
    ) -> Option<Self> {
        let mut plan = Self {
            seconds,
            urls: VecDeque::new(),
            parts: Vec::new(),
            multiplexed,
        };
        plan.push(picture.init, false)?;
        let mut heard = seconds;
        let mut audio = Vec::new();
        if let Some(track) = sound {
            plan.push(track.init, true)?;
            heard = 0.;
            audio = track.segments;
        }
        let mut audio = audio.into_iter().peekable();
        let length = picture.segments.len();
        for (i, (url, end)) in picture.segments.into_iter().enumerate() {
            plan.push(url, false)?;
            while (heard + 0.000_001 < end || i + 1 == length) && audio.peek().is_some() {
                let (part, until) = audio.next()?;
                plan.push(part, true)?;
                heard = until;
            }
            if heard + 0.080 < end {
                return None;
            }
            plan.parts.last_mut()?.publish = Some(end);
        }
        Some(plan)
    }

    pub(crate) fn ready(&self, count: usize) -> Option<Window> {
        let parts = self.parts.get(..count)?;
        Some(Window {
            expected: parts.last()?.publish?,
            final_window: count == self.parts.len(),
            seconds: self.seconds,
            audio: parts.iter().map(|p| p.audio).collect(),
            multiplexed: self.multiplexed,
        })
    }
}

pub(crate) struct Window {
    expected: f64,
    seconds: f64,
    final_window: bool,
    audio: Vec<bool>,
    multiplexed: bool,
}

impl Window {
    /// Build a single immutable video + audio backing allocation on a
    /// worker. Nothing is committed before the packet and clock checks.
    pub(crate) fn index(&self, chunks: &[Arc<Vec<u8>>]) -> Option<Prefix> {
        if chunks.len() != self.audio.len() {
            return None;
        }
        let size = chunks
            .iter()
            .try_fold(0usize, |sum, b| sum.checked_add(b.len()))?;
        if size > super::embedded::MAX_INLINE || chunks.iter().any(|v| v.is_empty()) {
            return None;
        }
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(size).ok()?;
        let mut append = |audio: bool| {
            let start = bytes.len();
            for (part, &is_audio) in chunks.iter().zip(&self.audio) {
                if is_audio == audio {
                    bytes.extend_from_slice(part);
                }
            }
            bytes.len() - start
        };
        let at = append(false);
        let sound = append(true);
        let mut movie = if sound == 0 {
            super::mp4::parse(alloc::borrow::Cow::Owned(bytes)).ok()?
        } else {
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            {
                super::mp4::split_tracks(bytes, at).ok()?
            }
            #[cfg(all(target_os = "uefi", not(target_feature = "sse2")))]
            {
                let _ = at;
                return None;
            }
        };
        if movie.codec() != "H.264"
            || (movie.duration() - self.expected).abs() > 0.080
            || (self.multiplexed || sound != 0) != movie.audio.is_some()
        {
            return None;
        }
        if let Some(recording) = &movie.audio {
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            if !matches!(recording, super::pcm::Sound::Aac(_)) {
                return None;
            }
            let (rate, _, samples) = recording.format();
            let audible = samples as f64 / rate as f64;
            if !audible.is_finite()
                || audible <= 0.
                || audible > self.seconds + 0.080
                || !self.multiplexed && audible + 0.080 < movie.duration()
                || self.final_window && (audible - movie.duration()).abs() > 0.080
            {
                return None;
            }
            // A multiplexed moof can end at the decode boundary rather
            // than at the end of the last displayed B-frame. The next
            // moof supplies the missing AAC. Never present a silent gap.
            if !self.final_window && audible < movie.duration() {
                movie.playable_until = Some(audible);
            }
        }
        Some(Prefix(movie))
    }
}

#[cfg(test)]
mod tests;
