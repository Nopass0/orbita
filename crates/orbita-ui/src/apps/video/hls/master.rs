//! One-level HLS variant selection. Validate every URI, including those
//! not selected. During playback, adaptation only proposes another
//! checked playlist. The decoder and timestamps are verified separately.
use super::reference;
use alloc::{string::String, vec::Vec};

const MAX: usize = 8;
const LIMIT: usize = 32 * 1024;

struct Variant {
    url: String,
    rate: u32,
    size: Option<(u32, u32)>,
    playable: bool,
}

pub(crate) struct Variants {
    streams: Vec<Variant>,
    selected: usize,
    pub(crate) independent: bool,
}

fn integer(s: &str) -> Option<u32> {
    if s.len() > 10 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok().filter(|&n| n > 0)
}

fn codecs(s: &str) -> bool {
    let mut video = false;
    let mut audio = false;
    for entry in s.split(',').map(str::trim) {
        if entry == "mp4a.40.2" && !audio {
            audio = true;
            continue;
        }
        let (name, level) = entry.split_once('.').unwrap_or((entry, ""));
        if video
            || !matches!(name, "avc1" | "avc3")
            || (name != entry
                && (level.len() != 6 || !level.bytes().all(|b| b.is_ascii_hexdigit())))
        {
            return false;
        }
        video = true;
    }
    video
}

// Quoted codec lists may contain commas. Never interpret a quoted
// attribute as an address or silently accept a second value.
fn attributes(mut s: &str) -> Option<Variant> {
    let mut seen = Vec::new();
    let (mut peak, mut average, mut size) = (None, None, None);
    let mut playable = true;
    while !s.is_empty() {
        let (key, rest) = s.split_once('=')?;
        if seen.len() >= 12 || seen.contains(&key) {
            return None;
        }
        seen.push(key);
        let quoted = rest.starts_with('"');
        let (value, next) = if let Some(q) = rest.strip_prefix('"') {
            q.split_once('"')?
        } else {
            rest.split_at(rest.find(',').unwrap_or(rest.len()))
        };
        if quoted != (key == "CODECS") || value.is_empty() {
            return None;
        }
        match key {
            "BANDWIDTH" => peak = Some(integer(value)?),
            "AVERAGE-BANDWIDTH" => average = Some(integer(value)?),
            "CODECS" => playable &= codecs(value),
            "RESOLUTION" => {
                let (w, h) = value.split_once('x')?;
                let (w, h) = (integer(w)?, integer(h)?);
                if w > 1280 || h > 1280 || w * h > 1280 * 720 {
                    playable = false;
                }
                size = Some((w, h));
            }
            "FRAME-RATE" => {
                if value.len() > 10 || !value.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
                    return None;
                }
                let fps: f64 = value.parse().ok()?;
                playable &= (1.0..=60.1).contains(&fps);
            }
            "VIDEO-RANGE" => playable &= value == "SDR",
            "CLOSED-CAPTIONS" | "HDCP-LEVEL" if value == "NONE" => {}
            _ => return None,
        }
        if next.is_empty() {
            break;
        }
        s = next.strip_prefix(',').filter(|s| !s.is_empty())?;
    }
    let peak = peak?;
    let rate = average.unwrap_or(peak);
    if rate > peak {
        return None;
    }
    Some(Variant {
        url: String::new(),
        rate,
        size,
        playable,
    })
}

impl Variants {
    /// Resolve the entire master before admitting one GET. Prefer the
    /// largest fitting image, then a smaller declared average bitrate.
    pub(crate) fn parse(
        body: &[u8],
        viewport: (u32, u32),
        resolve: impl Fn(&str) -> Option<String>,
    ) -> Option<Self> {
        if body.len() > LIMIT {
            return None;
        }
        let mut lines = core::str::from_utf8(body).ok()?.lines();
        if lines.next()? != "#EXTM3U" {
            return None;
        }
        let mut streams = Vec::new();
        let mut header: Option<Variant> = None;
        let mut version = false;
        let mut independent = false;
        for line in lines {
            if line.is_empty() || line.starts_with('#') && !line.starts_with("#EXT") {
                continue;
            }
            if line.len() > 2304 || line.chars().any(char::is_control) {
                return None;
            }
            if let Some(mut stream) = header.take() {
                stream.url = resolve(&reference(line)?)?;
                if streams.iter().any(|s: &Variant| s.url == stream.url) {
                    return None;
                }
                streams.push(stream);
            } else if let Some(info) = line.strip_prefix("#EXT-X-STREAM-INF:") {
                if streams.len() >= MAX {
                    return None;
                }
                header = Some(attributes(info)?);
            } else if let Some(number) = line.strip_prefix("#EXT-X-VERSION:") {
                if version || integer(number)? > 16 {
                    return None;
                }
                version = true;
            } else if line == "#EXT-X-INDEPENDENT-SEGMENTS" && !independent {
                independent = true;
            } else {
                return None;
            }
        }
        if header.is_some() {
            return None;
        }
        streams.retain(|s| s.playable);
        streams.sort_by_key(|s| {
            let (class, rank) = match s.size {
                Some((w, h)) if w <= viewport.0 && h <= viewport.1 => (0, u32::MAX - w * h),
                Some((w, h)) => (1, w * h),
                None => (2, 0),
            };
            (class, rank, s.rate)
        });
        (!streams.is_empty()).then_some(Self {
            streams,
            selected: 0,
            independent,
        })
    }

    pub(crate) fn count(&self) -> usize {
        self.streams.len()
    }

    pub(crate) fn index(&self) -> usize {
        self.selected
    }

    pub(crate) fn describe(&self, index: usize) -> Option<(u32, Option<(u32, u32)>, &str)> {
        let variant = self.streams.get(index)?;
        Some((variant.rate, variant.size, variant.url.as_str()))
    }

    pub(crate) fn first(&self) -> String {
        self.streams[self.selected].url.clone()
    }

    /// The media list supplies the first reliable duration. If the
    /// estimated transfer exceeds the remaining cap, try a lower bitrate
    /// before fetching media. Actual response bytes are checked separately.
    pub(crate) fn smaller(&mut self, seconds: f64, remaining: usize) -> Option<String> {
        let fits = |v: &Variant| seconds * f64::from(v.rate) <= (remaining * 8) as f64;
        let active = &self.streams[self.selected];
        if fits(active) {
            return None;
        }
        let rate = active.rate;
        let lower = || {
            self.streams
                .iter()
                .enumerate()
                .filter(|(_, v)| v.rate < rate)
        };
        self.selected = lower()
            .find(|(_, v)| fits(v))
            .or_else(|| lower().min_by_key(|(_, v)| v.rate))?
            .0;
        Some(self.first())
    }

    pub(crate) fn rate(&self) -> u32 {
        self.streams[self.selected].rate
    }

    /// Retain the initial viewport ranking. Reduce as soon as the
    /// remaining budget or measured bandwidth is too low, and only
    /// climb with a sustained headroom of at least 50 percent.
    pub(crate) fn alternative(
        &self,
        throughput: u64,
        up: bool,
        left: f64,
        bytes: usize,
    ) -> Option<(usize, String)> {
        let rate = self.rate();
        let fits = |v: &Variant| left * f64::from(v.rate) <= (bytes * 8) as f64;
        let lower = || {
            self.streams
                .iter()
                .enumerate()
                .filter(|(_, v)| v.rate < rate && fits(v))
        };
        let (i, v) = if throughput < u64::from(rate) || !fits(&self.streams[self.selected]) {
            lower()
                .find(|(_, v)| u64::from(v.rate) * 5 <= throughput * 4)
                .or_else(|| lower().min_by_key(|(_, v)| v.rate))?
        } else if up {
            self.streams
                .iter()
                .take(self.selected)
                .enumerate()
                .find(|(_, v)| fits(v) && u64::from(v.rate) * 3 <= throughput * 2)?
        } else {
            return None;
        };
        Some((i, v.url.clone()))
    }

    pub(crate) fn select(&mut self, index: usize) {
        self.selected = index;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MASTER: &str = include_str!("../fixtures/hls/master.m3u8");

    fn parse(text: &str, size: (u32, u32)) -> Option<Variants> {
        Variants::parse(text.as_bytes(), size, |s| Some(String::from(s)))
    }

    #[test]
    fn master_prefers_a_visible_size_and_reduces_before_body_download() {
        let mut desktop = parse(MASTER, (1040, 480)).unwrap();
        assert_eq!(desktop.first(), "large.m3u8");
        assert!(desktop.smaller(1., 4 * 1024 * 1024).is_none());
        assert_eq!(desktop.smaller(2., 4 * 1024 * 1024).unwrap(), "chart.m3u8");
        assert!(desktop.smaller(2., 64).is_none());
        for size in [(100, 90), (320, 120), (80, 60)] {
            assert_eq!(parse(MASTER, size).unwrap().first(), "chart.m3u8");
        }
        let unsupported = MASTER.replace("30,CODECS", "120,CODECS");
        assert_eq!(
            parse(&unsupported, (1280, 720)).unwrap().first(),
            "chart.m3u8"
        );
        let unsupported = MASTER.replace("avc1", "av01");
        assert!(parse(&unsupported, (1280, 720)).is_none());
    }

    #[test]
    fn a_master_checks_even_unselected_uris_and_refuses_mixed_directives() {
        assert!(
            Variants::parse(MASTER.as_bytes(), (1040, 480), |s| {
                (s != "ultra.m3u8").then(|| String::from(s))
            })
            .is_none()
        );
        for entry in [
            "BANDWIDTH=100,BANDWIDTH=20",
            "BANDWIDTH=100,AVERAGE-BANDWIDTH=120",
            "BANDWIDTH=1,RESOLUTION=0x500",
            "AVERAGE-BANDWIDTH=1",
            "BANDWIDTH=100,CODECS=\"avc1.64001e",
            "BANDWIDTH=100,AUDIO=\"alternate\"",
            "BANDWIDTH=100,FRAME-RATE=NaN",
            "BANDWIDTH=100,VIDEO=\"external\"",
            "BANDWIDTH=100,",
        ] {
            let text = alloc::format!("{MASTER}#EXT-X-STREAM-INF:{entry}\nnext\n");
            assert!(parse(&text, (720, 480)).is_none(), "{entry}");
        }
        for extra in [
            "#EXTINF:1,\nn.ts",
            "#EXT-X-KEY:METHOD=NONE",
            "#EXT-X-SESSION-KEY:METHOD=NONE",
            "#EXT-X-MEDIA:TYPE=AUDIO,URI=\"secret\"",
            "#EXT-X-STREAM-INF:BANDWIDTH=1",
            "#EXT-X-STREAM-INF:BANDWIDTH=1\nchart.m3u8",
            "#EXT-X-STREAM-INF:BANDWIDTH=1\nfile #1",
        ] {
            assert!(parse(&(String::from(MASTER) + extra), (480, 640)).is_none());
        }
    }
}
