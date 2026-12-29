//! Choose the first supported <source> before opening the network ticket.
//! This is a hint. Metadata and received bytes still pass the decoder.
use super::super::{
    css::{self, Viewport},
    dom::Tree,
};
const ACCELERATED: bool = cfg!(any(not(target_os = "uefi"), target_feature = "sse2"));

// Media type hints are deliberately narrower than the generic MIME names.
// AV1 Main and VP9 Profile 0 here are 8-bit 4:2:0 SDR; the container and
// decoder still check their own configuration, frame sizes and byte limits.
fn av1(label: &str) -> bool {
    let mut fields = label.split('.');
    if fields.next() != Some("av01") || fields.next() != Some("0") {
        return false;
    }
    let Some(level) = fields.next().and_then(|n| n.strip_suffix('m')) else {
        return false;
    };
    if level.len() != 2
        || !level.bytes().all(|b| b.is_ascii_digit())
        || !level.parse::<u8>().is_ok_and(|n| n <= 23)
        || fields.next() != Some("08")
    {
        return false;
    }
    match fields.next() {
        None => true,
        Some("0") if matches!(fields.next(), Some("110" | "111" | "112")) => {
            sdr(&mut fields) && matches!(fields.next(), Some("0" | "1")) && fields.next().is_none()
        }
        _ => false,
    }
}

fn vp9(label: &str) -> bool {
    let mut fields = label.split('.');
    if fields.next() != Some("vp09")
        || fields.next() != Some("00")
        || !matches!(
            fields.next(),
            Some(
                "10" | "11"
                    | "20"
                    | "21"
                    | "30"
                    | "31"
                    | "40"
                    | "41"
                    | "50"
                    | "51"
                    | "52"
                    | "60"
                    | "61"
                    | "62"
            )
        )
        || fields.next() != Some("08")
    {
        return false;
    }
    match fields.next() {
        None => true,
        Some("00" | "01") => {
            sdr(&mut fields)
                && matches!(fields.next(), Some("00" | "01"))
                && fields.next().is_none()
        }
        _ => false,
    }
}

fn sdr<'a>(fields: &mut impl Iterator<Item = &'a str>) -> bool {
    (0..3).all(|_| matches!(fields.next(), Some("01" | "02" | "05" | "06")))
}

// Suffixes on file formats are meaningful. A family hint such as mp4a
// cannot turn a declared non-LC object type into AAC-LC.
fn file_family(label: &str) -> Option<&str> {
    let Some((name, suffix)) = label.split_once('.') else {
        return Some(label);
    };
    match name {
        "mp4a" if suffix == "40.2" => Some(name),
        "avc1" | "avc3" if suffix.len() == 6 && suffix.bytes().all(|b| b.is_ascii_hexdigit()) => {
            Some(name)
        }
        _ => None,
    }
}

fn direct_video(mime: &str, declared: &str) -> bool {
    let webm = mime == "video/webm";
    let mut video = false;
    let mut audio = false;
    for label in declared.split(',').map(str::trim) {
        let audio_track = match file_family(label) {
            None if av1(label) || vp9(label) => false,
            Some("vp8" | "vp9") if webm => false,
            Some("opus") if webm && ACCELERATED => true,
            Some("jpeg" | "mjpeg" | "mjpg") if !webm => false,
            Some("pcm") if !webm => true,
            Some("avc1") if !webm && ACCELERATED => false,
            Some("mp4a") if !webm && ACCELERATED => true,
            _ => return false,
        };
        let present = if audio_track { &mut audio } else { &mut video };
        if *present {
            return false;
        }
        *present = true;
    }
    true
}
fn supported(raw: &str) -> bool {
    if raw.is_empty() {
        return true;
    }
    if raw.len() > 256 {
        return false;
    }
    let descriptor = raw.to_ascii_lowercase();
    let mut parts = descriptor.split(';').map(str::trim);
    let mime = parts.next().unwrap_or("");
    // Keep in sync with filePlayType. Spaces around '=' do not make
    // a declared profile optional. Do not concatenate broken quoted labels.
    let mut declared = None;
    for part in parts {
        let (name, value) = part.split_once('=').unwrap_or((part, ""));
        if name.trim() != "codecs" {
            continue;
        }
        let value = value.trim();
        let label = match value.as_bytes().first() {
            Some(b'"') => value[1..].strip_suffix('"'),
            Some(b'\'') => value[1..].strip_suffix('\''),
            _ => Some(value),
        };
        let Some(label) = label else { return false };
        if declared.is_some() || label.trim().is_empty() || label.contains(['\'', '"']) {
            return false;
        }
        declared = Some(label);
    }
    if matches!(mime, "video/mp4" | "video/webm") {
        return declared.is_none_or(|labels| direct_video(mime, labels));
    }
    let codecs: &[&str] = match mime {
        "video/avi" | "video/x-msvideo" => &["jpeg", "mjpeg", "mjpg", "pcm"],
        "video/quicktime" if ACCELERATED => &["jpeg", "mjpeg", "mjpg", "pcm", "avc1", "mp4a"],
        "video/quicktime" => &["jpeg", "mjpeg", "mjpg", "pcm"],
        "audio/wav" | "audio/wave" | "audio/x-wav" => &["1", "pcm"],
        "audio/mpeg" | "audio/mp3" if ACCELERATED => &["mp3"],
        "audio/flac" | "audio/x-flac" if ACCELERATED => &["flac"],
        "audio/ogg" | "audio/opus" | "audio/webm" if ACCELERATED => &["opus"],
        "audio/mp4" | "audio/x-m4a" | "audio/aac" | "audio/aacp" if ACCELERATED => &["mp4a", "aac"],
        "application/dash+xml" if ACCELERATED => &["avc1", "avc3", "mp4a"],
        "application/vnd.apple.mpegurl" | "application/x-mpegurl" if ACCELERATED => {
            &["avc1", "mp4a"]
        }
        _ => return false,
    };
    let Some(declared) = declared else {
        return true;
    };
    declared
        .split(',')
        .all(|v| file_family(v.trim()).is_some_and(|name| codecs.contains(&name)))
}

pub(super) fn responsive(t: &Tree, i: usize) -> bool {
    let n = &t.nodes[i];
    matches!(n.tag.as_str(), "video" | "audio")
        && !n.has("src")
        && t.children(i)
            .take(16)
            .any(|i| t.nodes[i].tag == "source" && t.nodes[i].has("media"))
}

pub(super) fn url(t: &Tree, i: usize, view: Option<Viewport>) -> Option<&str> {
    if let Some(url) = t.media_provider(t.nodes[i].key) {
        return Some(url);
    }
    if let Some(source) = t.nodes[i].attr("src") {
        return (!source.trim().is_empty()).then_some(source);
    }
    for id in t.children(i).take(16) {
        let source = &t.nodes[id];
        if source.tag != "source" || !supported(source.get("type")) {
            continue;
        }
        let media = source.get("media").trim();
        if !media.is_empty()
            && (media.len() > 512 || !css::media(&media.to_ascii_lowercase(), view?))
        {
            continue;
        }
        if let Some(url) = source.attr("src").filter(|s| !s.trim().is_empty()) {
            return Some(url);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_codec_parameters_cannot_hide_unsupported_profiles() {
        for hint in [
            "video/webm; CoDeCs \t= \"vp9\"",
            "video/mp4; width=96; codecs = av01.0.04M.08",
            "video/webm; codecs = 'vp8'",
            "audio/wav; codecs = 1",
        ] {
            assert!(supported(hint), "{hint}");
        }
        for hint in [
            "video/mp4; CoDeCs = \"av01.0.04M.10\"",
            "video/webm; codecs = vp09.02.10.10",
            "video/webm; codecs = \"vp9",
            "video/webm; codecs=vp\"9",
            "video/webm; codecs='vp9\"",
            "video/webm; codecs",
            "video/webm; codecs=",
            "video/webm; codecs=vp9; codecs = vp8",
            "audio/wav; codecs=\"\"",
            "audio/wav; codecs=pcm.bad",
            "audio/mp4; codecs = mp4a.40.5",
            "video/mp4; codecs=avc1.nothex",
            "application/dash+xml; codecs = \"avc1.640020,mp4a.40.5\"",
        ] {
            assert!(!supported(hint), "{hint}");
        }
        assert_eq!(supported("audio/mp4; codecs = mp4a.40.2"), ACCELERATED);
    }

    #[test]
    fn first_usable_file_wins_even_with_whitespace_around_equals() {
        let tree = Tree::parse(
            r#"<video>
            <source src="ten.mp4" type='video/mp4; codecs = "av01.0.04M.10"'>
            <source src="eight.webm" type='video/webm; CoDeCs = "vp9"'>
        </video>"#,
        )
        .unwrap();
        let node = tree.nodes.iter().position(|n| n.tag == "video").unwrap();
        assert_eq!(url(&tree, node, None), Some("eight.webm"));
    }

    #[test]
    fn no_unsupported_ticket_or_speculative_wide_screen_download() {
        let t = Tree::parse(
            r#"<video>
            <source src="av1-10bit.mp4" type='video/mp4; codecs="av01.0.04M.10"'>
            <source src="wide.mov" type="video/quicktime" media="(min-width: 720px)">
            <source src="small.avi" type="video/x-msvideo">
        </video>"#,
        )
        .unwrap();
        let i = t.nodes.iter().position(|n| n.tag == "video").unwrap();
        assert!(responsive(&t, i));
        assert_eq!(url(&t, i, None), None);
        let pick = |width| {
            url(
                &t,
                i,
                Some(Viewport {
                    width,
                    ..Default::default()
                }),
            )
        };
        assert_eq!(pick(390.), Some("small.avi"));
        assert_eq!(pick(900.), Some("wide.mov"));
        assert!(!supported("video/webm; codecs=avc1"));
        for valid in [
            "video/webm; codecs=av01.0.00M.08",
            "video/mp4; codecs=av01.0.04M.08.0.110.01.01.01.0",
            "video/webm; codecs=vp9",
            "video/mp4; codecs=vp09.00.10.08",
            "video/mp4; codecs=vp09.00.51.08.01.01.02.01.00",
            "video/mp4; codecs=vp09.00.41.08,pcm",
        ] {
            assert!(supported(valid), "{valid}");
        }
        for invalid in [
            "video/webm; codecs=av01.0.00H.08",
            "video/webm; codecs=av01.1.10M.08",
            "video/mp4; codecs=av01.0.24M.08",
            "video/mp4; codecs=av01.0.04M.10",
            "video/mp4; codecs=av01.0.04M.08.0.110.01.16.01.0",
            "video/mp4; codecs=av01.0.04M.08.0.110.01.18.01.0",
            "video/mp4; codecs=av01.0.04M.08,opus",
            "video/mp4; codecs=vp09.00.10.08,mp4a.40.5",
            "video/mp4; codecs=vp09.02.10.10",
            "video/mp4; codecs=vp09.00.10.08,av01.0.00M.08",
            "video/webm; codecs=vp09.00.12.08",
            "video/mp4; codecs=vp9",
            "video/quicktime; codecs=vp09.00.10.08",
            "application/dash+xml; codecs=av01.0.00M.08",
        ] {
            assert!(!supported(invalid), "{invalid}");
        }
        assert_eq!(
            supported("video/mp4; codecs=vp09.00.41.08,mp4a.40.2"),
            ACCELERATED
        );
        assert_eq!(
            supported("video/webm; codecs=av01.0.00M.08,opus"),
            ACCELERATED
        );
        assert!(supported("audio/wav; codecs=1"));
        assert_eq!(supported("audio/flac"), ACCELERATED);
        assert_eq!(supported("audio/x-flac; codecs=fLaC"), ACCELERATED);
        assert!(!supported("audio/flac; codecs=opus"));
        assert_eq!(
            supported("application/dash+xml; codecs=\"avc1.640020,mp4a.40.2\""),
            ACCELERATED
        );
        assert_eq!(supported("application/dash+xml; codecs=avc3"), ACCELERATED);
        assert!(!supported("application/dash+xml; codecs=vp09"));
        assert_eq!(
            supported("video/mp4; codecs=\"avc1.42E01E, mp4a.40.2\""),
            ACCELERATED
        );
        assert_eq!(supported("audio/ogg; codecs=\"opus\""), ACCELERATED);
    }
}
