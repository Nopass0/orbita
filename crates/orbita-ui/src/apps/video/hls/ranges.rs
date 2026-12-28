//! A bounded subset of HLS byte ranges for a single complete VOD file.
//! There is no new HTTP range operation. An ordinary GET must cover
//! exactly what the playlist describes, starting at byte zero.
use super::super::embedded::MAX_INLINE;
use alloc::{string::String, vec::Vec};

#[derive(Default)]
pub(crate) struct SingleFile {
    pub(super) ends: Vec<usize>,
}

fn integer(raw: &str) -> Option<usize> {
    if raw.len() > 20 || !raw.as_bytes().iter().all(u8::is_ascii_digit) {
        return None;
    }
    raw.parse().ok()
}

impl SingleFile {
    pub(super) fn add(&mut self, parts: usize, mapped: bool, raw: &str) -> Option<()> {
        // A missing or repeated directive must not silently shift the
        // remaining ranges. Only a previous *media* range implies an
        // offset under RFC 8216 §4.3.2.2.
        if parts != self.ends.len() || parts >= super::SEGMENTS + usize::from(mapped) {
            return None;
        }
        let start = self.size();
        let length = match raw.split_once('@') {
            Some((len, offset)) if integer(offset)? == start => integer(len)?,
            None if parts > usize::from(mapped) => integer(raw)?,
            _ => return None,
        };
        let end = start.checked_add(length)?;
        if length == 0 || end > MAX_INLINE || !mapped && !length.is_multiple_of(188) {
            return None;
        }
        self.ends.push(end);
        Some(())
    }

    pub(super) fn covers(&self, parts: &[String]) -> bool {
        self.ends.len() == parts.len() && parts.windows(2).all(|w| w[0] == w[1])
    }

    /// Exact length of the one permitted response, including any init.
    pub(crate) fn size(&self) -> usize {
        self.ends.last().copied().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::super::Manifest;
    use alloc::format;

    const START: &str =
        "#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXT-X-MEDIA-SEQUENCE:7\n#EXT-X-INDEPENDENT-SEGMENTS\n";
    const TS: &str = "#EXTINF:1,\n#EXT-X-BYTERANGE:376@0\nclip.ts\n#EXTINF:1,\n#EXT-X-BYTERANGE:188@376\nclip.ts\n";
    const MP4: &str = "#EXT-X-MAP:URI=\"clip.m4s?q=1,2\",BYTERANGE=\"123@0\"\n#EXTINF:1,\n#EXT-X-BYTERANGE:64@123\nclip.m4s?q=1,2\n";

    fn list(body: &str) -> Option<Manifest> {
        Manifest::parse(format!("{START}{body}#EXT-X-ENDLIST\n").as_bytes())
    }

    #[test]
    fn complete_file_accepts_only_contiguous_ranges_after_an_explicit_start() {
        for text in [TS.into(), TS.replace("188@376", "188")] {
            let m = list(&text).unwrap();
            assert_eq!(m.single.unwrap().ends, [376, 564]);
            assert_eq!(m.durations, [1., 1.]);
        }
        for text in [
            MP4.into(),
            MP4.replace(
                "URI=\"clip.m4s?q=1,2\",BYTERANGE=\"123@0\"",
                "BYTERANGE=\"123@0\",URI=\"clip.m4s?q=1,2\"",
            ),
        ] {
            let m = list(&text).unwrap();
            assert_eq!(m.single.unwrap().ends, [123, 187]);
            assert!(m.mapped);
        }
        for body in [TS, MP4] {
            for end in ["", "#EXT-X-ENDLIST\n"] {
                assert!(
                    Manifest::rolling(format!("{START}{body}{end}").as_bytes(), true).is_none()
                );
            }
        }
    }

    #[test]
    fn gaps_mixed_references_duplicates_bad_maps_and_invalid_counts_fail_closed() {
        for body in [
            TS.replace("376@0", "376"),
            TS.replace("376@0", "376@188"),
            TS.replace("188@376", "188@375"),
            TS.replace("188@376", "188@377"),
            TS.replace("188@376", "187@376"),
            TS.replace("188@376", "0@376"),
            TS.replace("188@376", "188@+376"),
            TS.replace("188@376", "188@376@376"),
            TS.replace("188@376", "+188@376"),
            TS.replace("188@376", "18446744073709551615@376"),
            TS.replace("188@376", "18446744073709551616@376"),
            TS.replace("188@376", "4194304@376"),
            TS.replacen("clip.ts", "other.ts", 1),
            TS.replacen("clip.ts", "clip.ts?x", 1),
            TS.replace("#EXT-X-BYTERANGE:376@0\n", ""),
            TS.replace("#EXT-X-BYTERANGE:188@376\n", ""),
            TS.replace("376@0", "376@0\n#EXT-X-BYTERANGE:376@0"),
            TS.replace("188@376", "188@376\n#EXT-X-KEY:METHOD=AES-128,URI=\"key\""),
            MP4.replace("64@123", "64"),
            MP4.replace("123@0", "123@1"),
            MP4.replace(",BYTERANGE=\"123@0\"", ""),
            MP4.replace("\"123@0\"", "123@0"),
            MP4.replace("123@0", "123@0\",BYTERANGE=\"123@0"),
            MP4.replace("123@0", "123@0\",URI=\"clip.m4s?q=1,2"),
            MP4.replace("64@123", "4194304@123"),
            MP4.replacen("clip.m4s", "init.mp4", 1),
            MP4.replace("#EXT-X-BYTERANGE:64@123\n", ""),
        ] {
            assert!(list(&body).is_none(), "{body}");
        }
    }
}
