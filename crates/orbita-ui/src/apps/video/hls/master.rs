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

// Quoted URIs, codec lists and rendition names may contain commas.
// Reject duplicate keys and invalid quoting before interpreting the tag.
pub(super) fn fields(mut s: &str) -> Option<Vec<(&str, &str)>> {
    let mut fields = Vec::new();
    while !s.is_empty() {
        let (key, rest) = s.split_once('=')?;
        if fields.len() >= 12 || fields.iter().any(|&(k, _)| k == key) {
            return None;
        }
        let quoted = rest.starts_with('"');
        let (value, next) = if let Some(q) = rest.strip_prefix('"') {
            q.split_once('"')?
        } else {
            rest.split_at(rest.find(',').unwrap_or(rest.len()))
        };
        if quoted
            != matches!(
                key,
                "CODECS" | "VIDEO" | "GROUP-ID" | "NAME" | "URI" | "BYTERANGE"
            )
            || value.is_empty()
        {
            return None;
        }
        fields.push((key, value));
        if next.is_empty() {
            break;
        }
        s = next.strip_prefix(',').filter(|s| !s.is_empty())?;
    }
    Some(fields)
}

// RFC 8216 §4.3.4.1. A VIDEO rendition without URI is carried by the
// stream itself. Reject alternate playlists and ambiguous group members.
fn video_group(s: &str) -> Option<&str> {
    let mut group = None;
    let (mut video, mut named) = (false, false);
    let (mut default, mut manual_only) = (false, false);
    for (key, value) in fields(s)? {
        match key {
            "TYPE" if value == "VIDEO" => video = true,
            "GROUP-ID" if !value.contains(['{', '}']) => group = Some(value),
            "NAME" => named = true,
            "DEFAULT" if matches!(value, "YES" | "NO") => default = value == "YES",
            "AUTOSELECT" if matches!(value, "YES" | "NO") => manual_only = value == "NO",
            _ => return None,
        }
    }
    if !video || !named || default && manual_only {
        return None;
    }
    group
}

fn variant(s: &str) -> Option<(Variant, Option<&str>)> {
    let (mut peak, mut average, mut size, mut group) = (None, None, None, None);
    let mut playable = true;
    for (key, value) in fields(s)? {
        match key {
            "VIDEO" => group = Some(value),
            "BANDWIDTH" => peak = Some(integer(value)?),
            "AVERAGE-BANDWIDTH" => average = Some(integer(value)?),
            "CODECS" => playable &= codecs(value),
            "RESOLUTION" => {
                let (w, h) = value.split_once('x')?;
                let (w, h) = (integer(w)?, integer(h)?);
                if w > 1920 || h > 1080 {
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
    }
    let peak = peak?;
    let rate = average.unwrap_or(peak);
    if rate > peak {
        return None;
    }
    Some((
        Variant {
            url: String::new(),
            rate,
            size,
            playable,
        },
        group,
    ))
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
        let mut groups = Vec::new();
        let mut referenced = Vec::new();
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
                let (stream, group) = variant(info)?;
                if let Some(id) = group {
                    referenced.push(id);
                }
                header = Some(stream);
            } else if let Some(info) = line.strip_prefix("#EXT-X-MEDIA:") {
                let id = video_group(info)?;
                if groups.len() >= MAX || groups.contains(&id) {
                    return None;
                }
                groups.push(id);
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
        // Declarations can follow their references. Check all of them,
        // including those on unsupported streams, before choosing a size.
        if header.is_some() || referenced.iter().any(|id| !groups.contains(id)) {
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

    const GROUP: &str =
        r#"#EXT-X-MEDIA:TYPE=VIDEO,GROUP-ID="main",NAME="Camera, A",AUTOSELECT=YES,DEFAULT=YES"#;
    const STREAM: &str = r#"#EXT-X-STREAM-INF:BANDWIDTH=420000,VIDEO="main",RESOLUTION=96x64"#;

    #[test]
    fn full_hd_avc_variants_obey_the_viewport_and_size_limits() {
        let full = MASTER.replace("320x180", "1920x1080");
        assert_eq!(parse(&full, (1920, 1080)).unwrap().first(), "large.m3u8");
        assert_eq!(parse(&full, (1280, 720)).unwrap().first(), "chart.m3u8");
        for size in ["1922x1080", "1920x1082", "4294967295x4294967295"] {
            let over = full.replace("1920x1080", size);
            assert_eq!(parse(&over, (3840, 2160)).unwrap().first(), "chart.m3u8");
        }
    }

    #[test]
    fn in_band_video_keeps_quality_selection_and_live_timing() {
        let text = alloc::format!(
            "#EXTM3U\n#EXT-X-INDEPENDENT-SEGMENTS\n{STREAM}\nlive.m3u8\n{GROUP}\n\
             #EXT-X-STREAM-INF:BANDWIDTH=2000000,RESOLUTION=640x360,VIDEO=\"main\"\nlarge.m3u8\n"
        );
        let menu = parse(&text, (160, 120)).unwrap();
        assert_eq!(menu.count(), 2);
        assert_eq!(menu.first(), "live.m3u8");
        assert_eq!(parse(&text, (1280, 720)).unwrap().first(), "large.m3u8");
        let live = include_str!("../fixtures/hls/live-first.m3u8")
            .replace("#EXT-X-INDEPENDENT-SEGMENTS\n", "");
        let list = super::super::Manifest::rolling(live.as_bytes(), menu.independent).unwrap();
        assert_eq!(list.sequence, 7);
        assert_eq!(list.parts, ["init.mp4", "part0.m4s"]);
        assert!(!list.ended);
    }

    #[test]
    fn video_groups_never_authorize_other_addresses_or_unresolved_references() {
        let master = alloc::format!("#EXTM3U\n{GROUP}\n{STREAM}\na.m3u8\n");
        assert!(parse(&master, (96, 64)).is_some());
        for invalid in [
            master.replace(GROUP, ""),
            master.replace("TYPE=VIDEO", "TYPE=AUDIO"),
            master.replace("TYPE=VIDEO,", ""),
            master.replace("GROUP-ID=\"main\",", ""),
            master.replace("NAME=\"Camera, A\",", ""),
            master.replace("Camera, A", ""),
            master.replace("AUTOSELECT=YES", "AUTOSELECT=NO"),
            master.replace("DEFAULT=YES", "DEFAULT=MAYBE"),
            master.replace("DEFAULT=YES", "DEFAULT=YES,DEFAULT=YES"),
            master.replace("DEFAULT=YES", "URI=\"other.m3u8\""),
            master.replace("VIDEO=\"main\"", "VIDEO=main"),
            master.replace("main", "{$group}"),
            alloc::format!("{master}{GROUP}\n"),
            alloc::format!(
                "{master}#EXT-X-STREAM-INF:BANDWIDTH=1,CODECS=\"hvc1\",VIDEO=\"absent\"\nb.m3u8\n"
            ),
        ] {
            assert!(parse(&invalid, (96, 64)).is_none(), "{invalid}");
        }
        let other = alloc::format!("{master}{STREAM},CODECS=\"hvc1\"\nb.m3u8\n");
        assert!(
            Variants::parse(other.as_bytes(), (96, 64), |s| {
                (s == "a.m3u8").then(|| String::from(s))
            })
            .is_none()
        );
    }

    #[test]
    fn in_band_declarations_are_bounded_and_group_ids_are_exact() {
        let mut master = String::from("#EXTM3U\n");
        for n in 0..MAX {
            let group = GROUP.replace("main", &alloc::format!("camera{n}"));
            let stream = STREAM.replace("main", &alloc::format!("camera{n}"));
            master.push_str(&alloc::format!("{group}\n{stream}\n{n}.m3u8\n"));
        }
        assert_eq!(parse(&master, (96, 64)).unwrap().count(), MAX);
        let wrong = master.replacen("camera1", "Camera1", 1);
        assert!(parse(&wrong, (96, 64)).is_none());
        master.push_str(GROUP);
        assert!(parse(&master, (96, 64)).is_none());
    }

    #[test]
    fn in_band_ladder_keeps_the_same_uris_without_a_fourth_playlist() {
        let text = include_str!("../fixtures/hls/master-inband.m3u8");
        let requests = core::cell::RefCell::new(Vec::new());
        let mut variants = Variants::parse(text.as_bytes(), (1040, 480), |uri| {
            requests.borrow_mut().push(String::from(uri));
            Some(String::from(uri))
        })
        .unwrap();
        assert_eq!(
            requests.into_inner(),
            ["ultra.m3u8", "large.m3u8", "chart.m3u8"]
        );
        assert_eq!(variants.count(), 2);
        assert_eq!(variants.first(), "large.m3u8");
        assert_eq!(variants.smaller(2., 4 * 1024 * 1024).unwrap(), "chart.m3u8");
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
