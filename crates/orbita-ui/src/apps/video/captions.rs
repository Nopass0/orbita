//! Optional UTF-8 SubRip sidecars. No markup or external resources are executed.
use crate::system::{SystemPort, parent_path};
use alloc::{format, string::String, vec::Vec};

const LIMIT: usize = 256 * 1024;
const CUES: usize = 2048;

struct Cue {
    start: u32,
    end: u32,
    latest_end: u32,
    lines: String,
}

#[derive(Default)]
pub(super) struct Track(Vec<Cue>);

fn timestamp(value: &str) -> Option<u32> {
    let (h, ms) = value.split_once([',', '.'])?;
    let mut parts = h.split(':');
    let number = |value: &str, digits: usize| -> Option<u32> {
        if value.len() != digits || !value.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        value.parse().ok()
    };
    let h = number(parts.next()?, 2)?;
    let m = number(parts.next()?, 2)?;
    let s = number(parts.next()?, 2)?;
    if m > 59 || s > 59 || parts.next().is_some() {
        return None;
    }
    Some(((h * 60 + m) * 60 + s) * 1000 + number(ms, 3)?)
}

impl Track {
    pub(super) fn load(path: &str, sys: &mut dyn SystemPort) -> Option<Self> {
        let (stem, _) = path.rsplit_once('.')?;
        let file = format!("{stem}.srt");
        let folder = parent_path(path);
        let name = file.rsplit('/').next()?;
        let dir = sys.list_dir(&folder).ok()?;
        let entry = dir
            .iter()
            .find(|v| !v.is_dir && v.name.eq_ignore_ascii_case(name))?;
        if entry.size > LIMIT as u64 {
            return None;
        }
        let raw = sys
            .read_file(&format!("{}/{}", folder.trim_end_matches('/'), entry.name))
            .ok()?;
        Self::parse(core::str::from_utf8(&raw).ok()?)
    }

    fn parse(data: &str) -> Option<Self> {
        if data.len() > LIMIT {
            return None;
        }
        let mut cues = Vec::new();
        let mut lines = data.trim_start_matches('\u{feff}').lines().map(str::trim);
        while let Some(first) = lines.find(|line| !line.is_empty()) {
            let timing = if first.bytes().all(|c| c.is_ascii_digit()) {
                lines.next()?
            } else {
                first
            };
            let (start, end) = timing.split_once("-->")?;
            let start = timestamp(start.trim())?;
            let end = timestamp(end.split_whitespace().next()?)?;
            if start >= end
                || cues.len() >= CUES
                || cues.last().is_some_and(|c: &Cue| c.start > start)
            {
                return None;
            }
            let mut caption = String::new();
            for line in lines.by_ref().take_while(|s| !s.is_empty()) {
                if caption.len() + line.len() > 1024 {
                    return None;
                }
                if !caption.is_empty() {
                    caption.push('\n');
                }
                for part in line.split_inclusive('>') {
                    let plain = if part.ends_with('>') {
                        part.split_once('<').map_or(part, |(s, _)| s)
                    } else {
                        part
                    };
                    caption.extend(plain.chars().filter(|c| !c.is_control()));
                }
            }
            if !caption.trim().is_empty() {
                let latest_end = cues.last().map_or(end, |c| c.latest_end.max(end));
                cues.push(Cue {
                    latest_end,
                    start,
                    end,
                    lines: caption,
                });
            }
        }
        (!cues.is_empty()).then_some(Self(cues))
    }

    pub(super) fn available(&self) -> bool {
        !self.0.is_empty()
    }

    pub(super) fn at(&self, seconds: f64) -> Option<&str> {
        let time = (seconds * 1000.) as u32;
        let next = self.0.partition_point(|c| c.start <= time);
        // Latest active cue wins, even with partially overlapping timings.
        let first = self.0[..next].partition_point(|c| c.latest_end <= time);
        self.0[first..next]
            .iter()
            .rev()
            .find(|c| c.end > time)
            .map(|c| c.lines.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn utf8_multiline_and_overlapping_subtitles_follow_seek() {
        let track=Track::parse("\u{feff}1\r\n00:00:01,120 --> 00:00:05,234\r\n<i>Река</i>\r\nу гор\r\n\r\n2\n00:00:03.100 --> 00:00:04.000\nClouds").unwrap();
        assert_eq!(track.at(0.), None);
        assert_eq!(track.at(1.12), Some("Река\nу гор"));
        assert_eq!(track.at(3.9), Some("Clouds"));
        assert_eq!(track.at(4.), Some("Река\nу гор"));
        assert_eq!(track.at(5.234), None);
        assert_eq!(track.at(3.14), Some("Clouds"));
    }
    #[test]
    fn invalid_subtitle_does_not_reserve_based_on_untrusted_index() {
        for time in [
            "-1:00:01,002",
            "00:60:00,000",
            "00:00:00,+02",
            "00:00:00,01",
            "00:00:00,000",
        ] {
            assert!(Track::parse(&format!("999999999999\n00:00:00,000 --> {time}\nX")).is_none());
        }
        assert!(Track::parse(&" ".repeat(LIMIT + 1)).is_none());
        assert!(Track::parse(&"00:00:00,000 --> 00:00:00,010\nX\n\n".repeat(CUES + 1)).is_none());
    }
}
