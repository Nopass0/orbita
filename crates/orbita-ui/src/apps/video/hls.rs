//! Finite and rolling fMP4 and MPEG-TS HLS playlists. The browser resolves references relative to
//! the playlist and applies its usual origin and byte limits to each GET.
//! Parsing never performs I/O or grants access to the local filesystem.
mod master;
mod prefix;
mod program;
mod ranges;
use alloc::{string::String, vec::Vec};
pub(crate) use master::Variants;
pub(crate) use prefix::Prefix;
pub(crate) use ranges::SingleFile;

const SEGMENTS: usize = 16;
const MAX_SECONDS: f64 = 600.;

/// Concatenate the entries, including the initialization section when
/// present, then validate the whole movie. MPEG-TS has in-band headers.
pub(crate) struct Manifest {
    pub(crate) parts: Vec<String>,
    pub(crate) mapped: bool,
    pub(crate) seconds: f64,
    pub(crate) durations: Vec<f64>,
    pub(crate) sequence: u64,
    pub(crate) independent: bool,
    pub(crate) target: u32,
    pub(crate) ended: bool,
    program: program::ProgramTimes,
    pub(crate) single: Option<SingleFile>,
}

fn reference(value: &str) -> Option<String> {
    if value.is_empty()
        || value.len() > 2048
        || value.contains(['\\', '"', '#', '{', '}'])
        || value.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    Some(String::from(value))
}

fn seconds(extinf: &str) -> Option<f64> {
    let (n, _) = extinf.split_once(',')?;
    if n.len() > 16 || !n.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let value: f64 = n.parse().ok()?;
    (value > 0. && value <= MAX_SECONDS).then_some(value)
}

impl Manifest {
    pub(crate) fn aligned(&self, other: &Self) -> bool {
        self.mapped == other.mapped
            && self.sequence == other.sequence
            && self.program.agrees(&other.program)
            && self.durations.len() == other.durations.len()
            && self
                .durations
                .iter()
                .zip(&other.durations)
                .all(|(a, b)| (a - b).abs() <= 0.001)
    }

    /// Carry forward program dates of overlapping segments after the
    /// browser has matched their sequence numbers, URLs and durations.
    pub(crate) fn retain_program_times(&mut self, previous: &Self) -> Option<()> {
        let skip = self.sequence.checked_sub(previous.sequence)?;
        let skip = usize::try_from(skip).ok()?;
        self.program
            .retain(&previous.program, skip, self.durations.len())
    }

    /// Accept a complete media playlist with an optional initialization
    /// section. Reject unknown EXT directives, including any encryption,
    /// discontinuity and alternate rendition directives. Byte ranges
    /// must cover a single complete file with no gaps or overlaps.
    pub(crate) fn parse(input: &[u8]) -> Option<Self> {
        Self::read(input, false, false)
    }

    /// A rolling list must explicitly declare a sequence and independent
    /// segments. Never promote an incomplete VOD response to live playback.
    pub(crate) fn rolling(input: &[u8], independent: bool) -> Option<Self> {
        Self::read(input, true, independent)
    }

    fn read(input: &[u8], rolling: bool, inherited: bool) -> Option<Self> {
        if input.len() > 32 * 1024 {
            return None;
        }
        let mut lines = core::str::from_utf8(input).ok()?.lines();
        if lines.next()? != "#EXTM3U" {
            return None;
        }
        let mut parts = Vec::new();
        let mut total = 0.;
        let mut durations = Vec::new();
        let mut sequence = None;
        let mut independent = false;
        let mut ended = false;
        let mut playlist = None;
        let mut pending = false;
        let mut single: Option<SingleFile> = None;
        let mut program = program::ProgramTimes::default();
        let mut mapped = false;
        let mut target = None;
        for line in lines {
            if line.is_empty() || (line.starts_with('#') && !line.starts_with("#EXT")) {
                continue;
            }
            if ended || line.len() > 2304 || line.chars().any(char::is_control) {
                return None;
            }
            if let Some(map) = line.strip_prefix("#EXT-X-MAP:") {
                if !parts.is_empty() || pending {
                    return None;
                }
                let mut uri = None;
                for (key, value) in master::fields(map)? {
                    match key {
                        "URI" => uri = Some(reference(value)?),
                        "BYTERANGE" if !rolling => {
                            single.get_or_insert_default().add(0, true, value)?
                        }
                        _ => return None,
                    }
                }
                mapped = true;
                parts.push(uri?);
            } else if let Some(value) = line.strip_prefix("#EXT-X-BYTERANGE:") {
                if rolling || !pending {
                    return None;
                }
                single
                    .get_or_insert_default()
                    .add(parts.len(), mapped, value)?;
            } else if let Some(value) = line.strip_prefix("#EXT-X-PROGRAM-DATE-TIME:") {
                // The tag may occur before EXTINF or between EXTINF and the URI.
                program.attach(parts.len() - usize::from(mapped), value)?;
            } else if let Some(time) = line.strip_prefix("#EXTINF:") {
                if pending || parts.len() >= SEGMENTS + usize::from(mapped) {
                    return None;
                }
                let duration = seconds(time)?;
                if duration >= target? as f64 + 0.5 {
                    return None;
                }
                durations.push(duration);
                total += duration;
                if total > MAX_SECONDS {
                    return None;
                }
                pending = true;
            } else if line == "#EXT-X-ENDLIST" {
                if pending || parts.len() <= usize::from(mapped) {
                    return None;
                }
                ended = true;
            } else if let Some(value) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
                let n = value.parse::<u32>().ok()?;
                if !(1..=600).contains(&n) || target.replace(n).is_some() {
                    return None;
                }
            } else if let Some(version) = line.strip_prefix("#EXT-X-VERSION:") {
                version.parse::<u16>().ok()?;
            } else if let Some(value) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
                if !durations.is_empty() || sequence.replace(value.parse::<u64>().ok()?).is_some() {
                    return None;
                }
            } else if line == "#EXT-X-INDEPENDENT-SEGMENTS" && !independent {
                independent = true;
            } else if line == "#EXT-X-PLAYLIST-TYPE:VOD"
                || rolling && line == "#EXT-X-PLAYLIST-TYPE:EVENT"
            {
                if playlist.replace(line).is_some() {
                    return None;
                }
            } else if !line.starts_with('#') && pending {
                if !mapped {
                    let path = line.split('?').next()?;
                    if path.rsplit_once('.').is_some_and(|(_, ext)| {
                        ["m4s", "mp4", "m4v", "mov"]
                            .iter()
                            .any(|suffix| ext.eq_ignore_ascii_case(suffix))
                    }) {
                        return None;
                    }
                }
                parts.push(reference(line)?);
                pending = false;
            } else {
                return None;
            }
        }
        let independent = independent || inherited;
        let target = target?;
        if !program.valid(durations.len())
            || single.as_ref().is_some_and(|file| !file.covers(&parts))
        {
            return None;
        }
        if rolling {
            if !independent
                || sequence.is_none()
                || target > 10
                || pending
                || durations.is_empty()
                || durations.iter().any(|&t| !(0.25..=10.).contains(&t))
                || !ended && playlist == Some("#EXT-X-PLAYLIST-TYPE:VOD")
            {
                return None;
            }
            sequence?.checked_add(durations.len() as u64)?;
        } else if !ended {
            return None;
        }
        let sequence = sequence.unwrap_or(0);
        sequence.checked_add(durations.len().saturating_sub(1) as u64)?;
        Some(Self {
            target,
            ended,
            sequence,
            independent,
            durations,
            parts,
            mapped,
            seconds: total,
            program,
            single,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = include_str!("fixtures/hls/chart.m3u8");

    #[test]
    fn preserves_order_and_query_without_fetching() {
        let list = LIST
            .replace('\n', "\r\n")
            .replace("part1.m4s", "/v/part1.m4s?p=1");
        let parsed = Manifest::parse(list.as_bytes()).unwrap();
        assert_eq!(parsed.parts, ["init.mp4", "part0.m4s", "/v/part1.m4s?p=1"]);
    }

    #[test]
    fn unsupported_streams_and_bad_orders_are_rejected_as_a_whole() {
        for directive in [
            "#EXT-X-KEY:METHOD=AES-128,URI=\"k\"",
            "#EXT-X-SESSION-KEY:METHOD=NONE",
            "#EXT-X-MAP:URI=\"init2\"",
            "#EXT-X-DISCONTINUITY",
            "#EXT-X-BYTERANGE:200@0",
            "#EXT-X-STREAM-INF:BANDWIDTH=1",
            "#EXT-X-PART:DURATION=1,URI=\"x\"",
            "#EXT-X-ENDLIST",
            "orphan.m4s",
        ] {
            let list = LIST.replace("part1.m4s", &alloc::format!("{directive}\npart1.m4s"));
            assert!(Manifest::parse(list.as_bytes()).is_none(), "{directive}");
        }
        for (before, after) in [
            ("#EXT-X-ENDLIST", ""),
            ("#EXT-X-MAP:URI=\"init.mp4\"", ""),
            ("init.mp4\"", "init.mp4\",BYTERANGE=\"1@0\""),
            ("part1.m4s", ""),
            ("part1.m4s", "a\\b"),
            ("part1.m4s", "a\nb"),
            ("1.000000,", "NaN,"),
            ("1.000000,", "0,"),
            ("1.000000,", "1.6,"),
        ] {
            assert!(Manifest::parse(LIST.replace(before, after).as_bytes()).is_none());
        }
    }

    #[test]
    fn ts_uses_its_own_headers_and_keeps_the_same_segment_budget() {
        let list = include_str!("fixtures/hls/chart-ts.m3u8");
        assert_eq!(
            Manifest::parse(list.as_bytes()).unwrap().parts,
            ["ts0.ts", "ts1.ts"]
        );
        assert!(
            Manifest::parse(list.replace("#EXTINF:1.000000,\nts1.ts\n", "").as_bytes()).is_some()
        );
        for n in [SEGMENTS - 2, SEGMENTS - 1] {
            let input = list.replace(
                "#EXT-X-ENDLIST",
                &("#EXTINF:1,\nx.ts\n".repeat(n) + "#EXT-X-ENDLIST"),
            );
            assert_eq!(
                Manifest::parse(input.as_bytes()).is_some(),
                n == SEGMENTS - 2
            );
        }
    }

    #[test]
    fn segment_and_text_budgets_are_hard_limits() {
        for count in [SEGMENTS - 2, SEGMENTS - 1] {
            let list = LIST.replace(
                "#EXT-X-ENDLIST",
                &("#EXTINF:1,\nx\n".repeat(count) + "#EXT-X-ENDLIST"),
            );
            assert_eq!(
                Manifest::parse(list.as_bytes()).is_some(),
                count == SEGMENTS - 2
            );
        }
        assert!(
            Manifest::parse(&(String::from(LIST) + "#" + &"x".repeat(32768)).into_bytes())
                .is_none()
        );
    }

    #[test]
    fn program_dates_attach_before_or_after_extinf_without_becoming_urls_or_durations() {
        for (playlist, name) in [
            (LIST, "part0.m4s"),
            (include_str!("fixtures/hls/chart-ts.m3u8"), "ts0.ts"),
        ] {
            let tag = "#EXT-X-PROGRAM-DATE-TIME:2026-12-28T19:00:59.125+0500\n";
            let old = Manifest::parse(playlist.as_bytes()).unwrap();
            let timed = playlist.replacen("#EXTINF", &alloc::format!("{tag}#EXTINF"), 1);
            let before = Manifest::parse(timed.as_bytes()).unwrap();
            let after = playlist.replace(name, &alloc::format!("{tag}{name}"));
            let after = Manifest::parse(after.as_bytes()).unwrap();
            assert!(old.aligned(&before) && before.aligned(&after));
            assert_eq!(after.parts, old.parts);
            assert_eq!(before.durations, old.durations);
            assert_eq!(after.seconds, old.seconds);
            let changed = timed.replace("59.125", "59.124");
            let changed = Manifest::parse(changed.as_bytes()).unwrap();
            assert!(!changed.aligned(&after));
            for bad in [
                timed.replace(name, &alloc::format!("{tag}{name}")),
                timed.replace("#EXT-X-ENDLIST", &alloc::format!("{tag}#EXT-X-ENDLIST")),
                timed.replace(name, &alloc::format!("{name}\n{tag}")),
                timed.replace(
                    name,
                    &alloc::format!("#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\n{name}"),
                ),
                timed.replace(name, &alloc::format!("#EXT-X-DISCONTINUITY\n{name}")),
                timed.replace("59.125", "60.125"),
            ] {
                assert!(Manifest::parse(bad.as_bytes()).is_none(), "{bad}");
            }
        }
    }
}
