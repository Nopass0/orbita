//! UTF-8 WebVTT and SubRip. This reader never executes HTML/CSS,
//! fetches subresources or follows links from caption files.
use alloc::{borrow::Cow, string::String, vec::Vec};

mod display;
mod local;
pub(in crate::apps) use display::{CaptionChoice, SubtitleStyle, caption_menu, language_label};
pub(super) use local::Local;

pub(in crate::apps) const LIMIT: usize = 256 * 1024;
const CUES: usize = 2048;
const LINE_LIMIT: usize = 1024;

#[derive(Default)]
struct Placement {
    align: Option<f32>,
    line: Option<f32>,
    position: Option<f32>,
    size: Option<f32>,
}

struct Cue {
    start: u32,
    end: u32,
    latest_end: u32,
    lines: String,
    place: Placement,
}

#[derive(Default)]
pub(in crate::apps) struct Track(Vec<Cue>);

fn decimal(value: &str, count: core::ops::RangeInclusive<usize>) -> Option<u32> {
    if !count.contains(&value.len()) || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

fn timestamp(value: &str, web: bool) -> Option<u32> {
    let (clock, ms) = if web {
        value.split_once('.')?
    } else {
        value.split_once([',', '.'])?
    };
    let mut parts = clock.rsplit(':');
    let seconds = decimal(parts.next()?, 2..=2)?;
    let minutes = decimal(parts.next()?, 2..=2)?;
    let hours = match parts.next() {
        Some(h) => decimal(h, 2..=6)?,
        None if web => 0,
        _ => return None,
    };
    if minutes > 59 || seconds > 59 || parts.next().is_some() {
        return None;
    }
    let base = hours
        .checked_mul(3600)?
        .checked_add(minutes * 60 + seconds)?;
    base.checked_mul(1000)?.checked_add(decimal(ms, 3..=3)?)
}

fn percent(value: &str) -> Option<f32> {
    let v = value.split(',').next()?.strip_suffix('%')?;
    let (whole, fraction) = v.split_once('.').unwrap_or((v, ""));
    let mut n = decimal(whole, 1..=3)? as f32;
    if !fraction.is_empty() {
        let denom = [1., 10., 100., 1000.].get(fraction.len()).copied()?;
        n += decimal(fraction, 1..=3)? as f32 / denom;
    }
    (n <= 100.).then_some(n / 100.)
}

impl Placement {
    fn parse<'a>(settings: impl Iterator<Item = &'a str>) -> Self {
        let mut style = Self::default();
        for attr in settings.take(16) {
            let Some((key, value)) = attr.split_once(':') else {
                continue;
            };
            match key {
                "line" => style.line = percent(value),
                "position" => style.position = percent(value),
                "size" => style.size = percent(value).filter(|n| *n > 0.),
                "align" => {
                    style.align = match value {
                        "left" | "start" => Some(0.),
                        "middle" | "center" => Some(0.5),
                        "right" | "end" => Some(1.),
                        _ => None,
                    }
                }
                _ => {}
            }
        }
        style
    }
}

fn plain(out: &mut String, data: &str) {
    out.extend(data.chars().filter(|c| {
        !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    }));
}

fn entities(out: &mut String, data: &str) {
    let mut pieces = data.split('&');
    plain(out, pieces.next().unwrap_or_default());
    for item in pieces {
        let symbol = item.split_once(';').and_then(|(key, rest)| {
            let c = match key {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "nbsp" => '\u{a0}',
                "lrm" => '\u{200e}',
                "rlm" => '\u{200f}',
                "quot" => '"',
                "apos" | "#39" => '\'',
                _ => return None,
            };
            Some((c, rest))
        });
        if let Some((symbol, rest)) = symbol {
            out.push(symbol);
            plain(out, rest);
        } else {
            out.push('&');
            plain(out, item);
        }
    }
}

fn strip(out: &mut String, line: &str) {
    for part in line.split_inclusive('>') {
        if part.ends_with('>')
            && let Some((text, tag)) = part.split_once('<')
        {
            entities(out, text);
            if matches!(tag, "br>" | "br/>" | "br />") {
                out.push('\n');
            }
        } else {
            entities(out, part);
        }
    }
}

impl Track {
    pub(in crate::apps) fn web(data: &[u8]) -> Option<Self> {
        if data.len() > LIMIT {
            return None;
        }
        let raw = core::str::from_utf8(data).ok()?;
        let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        raw.starts_with("WEBVTT").then(|| Self::parse(raw))?
    }

    pub(super) fn parse(data: &str) -> Option<Self> {
        if data.len() > LIMIT || data.contains('\0') {
            return None;
        }
        let content = if data.contains('\r') {
            Cow::Owned(data.replace("\r\n", "\n").replace('\r', "\n"))
        } else {
            Cow::Borrowed(data)
        };
        let source = content.strip_prefix('\u{feff}').unwrap_or(&content);
        let web = source.starts_with("WEBVTT");
        let mut lines = source.lines().map(str::trim);
        if web {
            let head = lines.next()?;
            if !(head == "WEBVTT" || head.starts_with("WEBVTT ") || head.starts_with("WEBVTT\t"))
                || head.contains("-->")
            {
                return None;
            }
            for line in lines.by_ref().take_while(|s| !s.is_empty()) {
                if line.contains("-->") {
                    return None;
                }
            }
        }
        let mut cues = Vec::new();
        let mut seen = 0;
        while let Some(first) = lines.find(|line| !line.is_empty()) {
            if web
                && (matches!(first, "NOTE" | "STYLE" | "REGION")
                    || first.starts_with("NOTE ")
                    || first.starts_with("NOTE\t"))
            {
                for _ in lines.by_ref().take_while(|s| !s.is_empty()) {}
                continue;
            }
            let timing =
                if !first.contains("-->") && (web || first.bytes().all(|c| c.is_ascii_digit())) {
                    lines.next()?
                } else {
                    first
                };
            let (start, after) = timing.split_once("-->")?;
            let start = timestamp(start.trim(), web)?;
            let mut attrs = after.split_whitespace();
            let end = timestamp(attrs.next()?, web)?;
            seen += 1;
            if start >= end || seen > CUES || cues.last().is_some_and(|c: &Cue| c.start > start) {
                return None;
            }
            let place = Placement::parse(attrs);
            let mut caption = String::new();
            let mut bytes = 0usize;
            for line in lines.by_ref().take_while(|s| !s.is_empty()) {
                bytes = bytes.checked_add(line.len() + usize::from(!caption.is_empty()))?;
                if bytes > LINE_LIMIT || (web && line.contains("-->")) {
                    return None;
                }
                if !caption.is_empty() {
                    caption.push('\n');
                }
                strip(&mut caption, line);
                if caption.len() > LINE_LIMIT {
                    return None;
                }
            }
            if !caption.trim().is_empty() {
                let latest_end = cues.last().map_or(end, |c| c.latest_end.max(end));
                cues.push(Cue {
                    latest_end,
                    start,
                    end,
                    lines: caption,
                    place,
                });
            }
        }
        (!cues.is_empty()).then_some(Self(cues))
    }

    /// Timestamps use exact milliseconds. The script bridge enforces
    /// its own serialization budget independently of file acceptance.
    pub(in crate::apps) fn iter(&self) -> impl ExactSizeIterator<Item = (u32, u32, &str)> {
        self.0.iter().map(|c| (c.start, c.end, c.lines.as_str()))
    }

    fn active(&self, seconds: f64) -> Option<&Cue> {
        if !seconds.is_finite() || seconds < 0. {
            return None;
        }
        let time = (seconds * 1000. + 1e-6) as u32;
        let next = self.0.partition_point(|c| c.start <= time);
        let first = self.0[..next].partition_point(|c| c.latest_end <= time);
        self.0[first..next].iter().rev().find(|c| c.end > time)
    }

    #[cfg(test)]
    pub(super) fn at(&self, seconds: f64) -> Option<&str> {
        self.active(seconds).map(|c| c.lines.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;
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

    #[test]
    fn webvtt_header_identifiers_and_position_do_not_execute_css_or_markup() {
        let text = "\u{feff}WEBVTT - test\r\nKind: captions\r\n\r\nNOTE ignored\r\nnot a cue\r\n\r\nSTYLE\r\n::cue { background: url(https://invalid/) }\r\n\r\nREGION\r\nid:test\r\n\r\nописание\r\n00:01.200 --> 00:04.810 align:start line:42.5% position:37%,line-left size:55%\r\n<v Alex><i>Тест</i> &amp; &lt;фото&gt;</v>\r\n再见\r\n\r\n01:20:01.200 --> 01:20:04.810\r\nEnd\r\n";
        let track = Track::web(text.as_bytes()).unwrap();
        assert_eq!(track.iter().len(), 2);
        assert_eq!(track.at(1.199), None);
        assert_eq!(track.at(1.2), Some("Тест & <фото>\n再见"));
        assert_eq!(track.at(4.81), None);
        assert_eq!(track.at(4801.2), Some("End"));
        let cue = track.active(2.).unwrap();
        assert_eq!(cue.place.align, Some(0.));
        assert_eq!(cue.place.line, Some(0.425));
        assert_eq!(cue.place.position, Some(0.37));
        assert_eq!(cue.place.size, Some(0.55));
        assert_eq!(track.iter().next().unwrap().1, 4810);
    }

    #[test]
    fn webvtt_rejects_overflow_bad_encodings_and_unbounded_cue_text() {
        for text in [
            "WEBVTT00\n\n00:00.000 --> 00:02.002\nX",
            "WEBVTT\n00:00.000 --> 00:02.002\nX",
            "WEBVTT\n\n00:00,000 --> 00:02,000\nX",
            "WEBVTT\n\n999999:00:00.000 --> 999999:00:01.000\nX",
            "WEBVTT\n\n00:00.000 --> 00:02.000\nX\0Y",
            "00:00:00,000 --> 00:00:01,000\nX\n",
            "<script>alert(1)</script>",
        ] {
            assert!(Track::web(text.as_bytes()).is_none(), "{text}");
        }
        assert!(Track::web(b"WEBVTT\n\n00:00.000 --> 00:02.000\n\xff").is_none());
        let large = format!(
            "WEBVTT\n\n00:00.000 --> 00:01.000\n{}",
            "A".repeat(LINE_LIMIT + 1)
        );
        assert!(Track::web(large.as_bytes()).is_none());
        for v in ["1e3%", "100.1%", "NaN%", "50", "-0.2%", "0.0001%"] {
            assert_eq!(percent(v), None);
        }
    }
}
