//! Validate the full rolling list before making any request. Each window
//! owns a contiguous sequence of independent groups and one immutable
//! initialization URL (or MPEG-TS headers in every group).
use super::{Manifest, String, Vec, same_origin};

pub(super) struct Window {
    pub(super) list: Manifest,
    pub(super) map: Option<String>,
    urls: Vec<String>,
    index: usize,
}

impl Window {
    pub(super) fn new(base: &str, list: Manifest) -> Option<Self> {
        let mut urls = list
            .parts
            .iter()
            .map(|s| same_origin(base, s))
            .collect::<Option<Vec<_>>>()?;
        let map = if list.mapped {
            Some(urls.remove(0))
        } else {
            None
        };
        if urls.is_empty()
            || urls.len() != list.durations.len()
            || urls
                .iter()
                .enumerate()
                .any(|(i, url)| urls[..i].contains(url) || map.as_ref() == Some(url))
        {
            return None;
        }
        let index = urls.len().saturating_sub(2);
        Some(Self {
            list,
            map,
            urls,
            index,
        })
    }

    pub(super) fn current(&self) -> Option<&str> {
        self.urls.get(self.index).map(String::as_str)
    }

    pub(super) fn take(&mut self) -> Option<f64> {
        let time = *self.list.durations.get(self.index)?;
        self.index += 1;
        Some(time)
    }

    pub(super) fn complete(&self) -> bool {
        self.list.ended && self.current().is_none()
    }

    pub(super) fn delay(&self) -> u64 {
        u64::from(self.list.target) * 1000
    }

    /// A hidden tab may legitimately resume beyond the last group we
    /// retained. Only such a resume may skip to a fresh live edge.
    pub(super) fn advance(&self, next: &mut Self, resume: bool) -> Option<bool> {
        if self.map != next.map
            || self.list.target != next.list.target
            || next.list.sequence < self.list.sequence
            || next.list.sequence + (next.urls.len() as u64)
                < self.list.sequence + self.urls.len() as u64
        {
            return None;
        }
        for (i, url) in self.urls.iter().enumerate() {
            let number = self.list.sequence + i as u64;
            if let Some(j) = number.checked_sub(next.list.sequence) {
                let j = usize::try_from(j).ok()?;
                if Some(url) != next.urls.get(j)
                    || (self.list.durations[i] - *next.list.durations.get(j)?).abs() > 0.001
                {
                    return None;
                }
            }
        }
        next.list.retain_program_times(&self.list)?;
        let expected = self.list.sequence + self.index as u64;
        if expected < next.list.sequence {
            return resume.then_some(true);
        }
        next.index = usize::try_from(expected - next.list.sequence).ok()?;
        (next.index <= next.urls.len()).then_some(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: &str = include_str!("../../../video/fixtures/hls/live-first.m3u8");
    const NEXT: &str = include_str!("../../../video/fixtures/hls/live-final.m3u8");

    fn read(text: &str) -> Option<Window> {
        Window::new(
            "https://example.test/hls/live.m3u8",
            Manifest::rolling(text.as_bytes(), false)?,
        )
    }

    #[test]
    fn hls_live_overlaps_are_immutable_and_only_stale_resumes_can_skip() {
        let mut w = read(FIRST).unwrap();
        assert_eq!(w.take(), Some(1.));
        let mut repeated = read(FIRST).unwrap();
        assert_eq!(w.advance(&mut repeated, false), Some(false));
        assert_eq!(repeated.current(), None);
        assert!(!repeated.complete());
        let mut next = read(NEXT).unwrap();
        assert_eq!(w.advance(&mut next, false), Some(false));
        assert_eq!(next.take(), Some(1.));
        assert!(next.complete());
        for invalid in [
            FIRST.replace("part0.m4s", "part7.m4s"),
            FIRST.replace("1.000000", "0.750"),
            FIRST.replace("SEQUENCE:7", "SEQUENCE:6"),
            NEXT.replace("TARGETDURATION:1", "TARGETDURATION:2"),
            NEXT.replace("init.mp4", "other.mp4"),
        ] {
            assert_eq!(w.advance(&mut read(&invalid).unwrap(), true), None);
        }
        let mut stale = read(&NEXT.replace("SEQUENCE:8", "SEQUENCE:18")).unwrap();
        assert_eq!(w.advance(&mut stale, false), None);
        assert_eq!(w.advance(&mut stale, true), Some(true));
        assert_eq!(stale.take(), Some(1.));
        assert!(stale.complete());
    }

    #[test]
    fn hls_live_rejects_unsafe_encrypted_or_unbounded_windows_before_the_first_get() {
        for bad in [
            FIRST.replace("part0.m4s", "https://other.invalid/v.m4s"),
            FIRST.replace("init.mp4", "//other.invalid/i.mp4"),
            FIRST.replace("part0.m4s", "init.mp4"),
            FIRST.replace("SEQUENCE:7", "SEQUENCE:18446744073709551615"),
            FIRST.replace("TARGETDURATION:1", "TARGETDURATION:11"),
            FIRST.replace("1.000000", "0.010"),
            FIRST.replace(
                "#EXTINF:",
                "#EXT-X-KEY:METHOD=AES-128,URI=\"key\"\n#EXTINF:",
            ),
            FIRST.replace("#EXTINF:", "#EXT-X-PLAYLIST-TYPE:VOD\n#EXTINF:"),
            alloc::format!("{}#EXTINF:1,\npart0.m4s\n", FIRST),
        ] {
            assert!(read(&bad).is_none());
        }
    }

    #[test]
    fn live_program_dates_survive_window_slides_and_omitted_tags_until_eviction() {
        let dated = alloc::format!(
            "{FIRST}#EXTINF:1,\n#EXT-X-PROGRAM-DATE-TIME:2024-03-01T00:00:00.125+0200\npart1.m4s\n"
        );
        let mut initial = read(&dated).unwrap();
        assert_eq!(initial.take(), Some(1.));
        let mut middle = read(&NEXT.replace("#EXT-X-ENDLIST", "")).unwrap();
        assert_eq!(initial.advance(&mut middle, false), Some(false));
        assert!(middle.current().unwrap().ends_with("/part1.m4s"));
        let final_list = NEXT.replace(
            "#EXTINF:",
            "#EXT-X-PROGRAM-DATE-TIME:2024-02-29T22:00:00.125Z\n#EXTINF:",
        );
        let mut end = read(&final_list).unwrap();
        assert_eq!(middle.advance(&mut end, false), Some(false));
        assert_eq!(end.take(), Some(1.));
        assert!(end.complete());
        for bad in [
            final_list.replace("00.125Z", "00.126Z"),
            final_list.replace("part1.m4s", "replaced.m4s"),
            final_list.replace("1.000000", "0.9"),
        ] {
            assert_eq!(middle.advance(&mut read(&bad).unwrap(), true), None);
        }
        let next = final_list
            .replace("SEQUENCE:8", "SEQUENCE:9")
            .replace("00.125Z", "01.125Z");
        assert_eq!(end.advance(&mut read(&next).unwrap(), false), Some(false));
    }

    #[test]
    fn program_dates_do_not_authorize_external_or_incomplete_media() {
        let tag = "#EXT-X-PROGRAM-DATE-TIME:2026-02-03T06:05:04Z";
        let valid = FIRST.replace("part0.m4s", &alloc::format!("{tag}\npart0.m4s"));
        assert!(read(&valid).is_some());
        for bad in [
            alloc::format!("{FIRST}{tag}\n"),
            valid.replace("part0.m4s", "https://other.invalid/live.m4s"),
            valid.replace("init.mp4", "//other.invalid/init.mp4"),
            valid.replace("#EXT-X-INDEPENDENT-SEGMENTS\n", ""),
            valid.replace("part0.m4s", "#EXT-X-BYTERANGE:10@0\npart0.m4s"),
            valid.replace(
                "part0.m4s",
                "#EXT-X-KEY:METHOD=AES-128,URI=\"secret\"\npart0.m4s",
            ),
            alloc::format!("{valid}#EXTINF:1,\n{tag}\npart1.m4s\n"),
            alloc::format!(
                "{valid}#EXTINF:1,\n{}\npart1.m4s\n",
                tag.replace("04Z", "03Z")
            ),
        ] {
            assert!(read(&bad).is_none(), "{bad}");
        }
    }
}
